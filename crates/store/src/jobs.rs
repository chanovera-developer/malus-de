//! Instalar, actualizar y quitar: una cola que hace las cosas de una en una y va contando cómo van.

use crate::catalog::Package;
use crate::process::{Cancel, Failure, Step};
use crate::{flatpak, system};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Install(Package),
    /// App descrita por un `.flatpakref`.
    InstallFrom(PathBuf),
    /// Varias a la vez; las de paquetes comparten una sola contraseña.
    Update(Vec<Package>),
    Remove { package: Package, delete_data: bool },
    /// Pone al día el sistema o, donde se hace al reiniciar, lo deja descargado.
    UpdateSystem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// Las apps a las que afecta.
    pub keys: Vec<String>,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Waiting,
    Running(Step),
    Done,
    Failed(Failure),
}

#[derive(Debug, Clone)]
pub struct Event {
    pub job: Job,
    pub status: Status,
}

struct State {
    waiting: VecDeque<Job>,
    running: Option<(Job, Cancel)>,
}

/// La cola. Vive lo que la app.
#[derive(Clone)]
pub struct Queue {
    shared: Arc<(Mutex<State>, Condvar)>,
    events: async_channel::Sender<Event>,
}

impl Queue {
    pub fn new() -> (Self, async_channel::Receiver<Event>) {
        let (events, rx) = async_channel::unbounded();
        let shared = Arc::new((Mutex::new(State { waiting: VecDeque::new(), running: None }), Condvar::new()));
        let queue = Self { shared, events };
        let worker = queue.clone();
        std::thread::spawn(move || worker.work());
        (queue, rx)
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.shared.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, job: &Job, status: Status) {
        let _ = self.events.send_blocking(Event { job: job.clone(), status });
    }

    pub fn push(&self, job: Job) {
        {
            let mut state = self.state();
            if state.waiting.contains(&job) || state.running.as_ref().is_some_and(|(r, _)| *r == job) {
                return;
            }
            state.waiting.push_back(job.clone());
        }
        self.send(&job, Status::Waiting);
        self.shared.1.notify_one();
    }

    /// Quita de la cola lo que afecte a `key`, o le pide que pare si ya está en marcha.
    pub fn cancel(&self, key: &str) {
        let dropped: Vec<Job> = {
            let mut state = self.state();
            if let Some((job, cancel)) = &state.running {
                if job.keys.iter().any(|k| k == key) {
                    cancel.cancel();
                }
            }
            let (out, keep) = state.waiting.drain(..).partition(|j| j.keys.iter().any(|k| k == key));
            state.waiting = keep;
            out.into()
        };
        for job in dropped {
            self.send(&job, Status::Failed(Failure::Cancelled));
        }
    }

    pub fn busy(&self) -> bool {
        let state = self.state();
        state.running.is_some() || !state.waiting.is_empty()
    }

    fn work(&self) {
        loop {
            let (job, cancel) = {
                let mut state = self.state();
                loop {
                    if let Some(job) = state.waiting.pop_front() {
                        let cancel = Cancel::default();
                        state.running = Some((job.clone(), cancel.clone()));
                        break (job, cancel);
                    }
                    state = self.shared.1.wait(state).unwrap_or_else(|e| e.into_inner());
                }
            };
            let mut last = Step::Asking;
            self.send(&job, Status::Running(last));
            let result = perform(&job.action, &cancel, &mut |step| {
                if !step.same(last) {
                    last = step;
                    self.send(&job, Status::Running(step));
                }
            });
            self.state().running = None;
            self.send(&job, result.map_or_else(Status::Failed, |()| Status::Done));
        }
    }
}

fn perform(action: &Action, cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    match action {
        Action::Install(Package::System { name }) => system::install(std::slice::from_ref(name), cancel, progress),
        Action::Install(Package::Flatpak { remote, system, reference }) => {
            ensure_flatpak(cancel, progress)?;
            // La ficha pudo salir del catálogo de Flathub sin tener aún el remoto.
            if !flatpak::remotes().iter().any(|r| r.name == *remote) {
                if remote != "flathub" {
                    return Err(Failure::Other(format!("el origen {remote} ya no está")));
                }
                flatpak::add_remote("flathub", flatpak::FLATHUB, true).map_err(Failure::Other)?;
            }
            flatpak::install(remote, *system, reference, cancel, progress)
        }
        Action::InstallFrom(file) => {
            ensure_flatpak(cancel, progress)?;
            flatpak::install_from(file, cancel, progress)
        }
        Action::Remove { package: Package::System { name }, .. } => system::remove(std::slice::from_ref(name), cancel, progress),
        Action::Remove { package: Package::Flatpak { system, reference, .. }, delete_data } => {
            flatpak::uninstall(*system, reference, *delete_data, cancel, progress)
        }
        Action::Update(packages) => {
            let mut names = Vec::new();
            let mut references = [Vec::new(), Vec::new()];
            for p in packages {
                match p {
                    Package::System { name } => names.push(name.clone()),
                    Package::Flatpak { system, reference, .. } => references[usize::from(*system)].push(reference.clone()),
                }
            }
            if !names.is_empty() {
                system::upgrade(&names, cancel, progress)?;
            }
            for (i, list) in references.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
                flatpak::update(i == 1, list, cancel, progress)?;
            }
            Ok(())
        }
        Action::UpdateSystem => system::update_system(cancel, progress),
    }
}

/// Instala Flatpak si falta.
fn ensure_flatpak(cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    if flatpak::available() {
        return Ok(());
    }
    // Su parte del avance no se cuenta: lo largo es la app.
    system::install(&["flatpak".into()], cancel, &mut |step| progress(if step == Step::Asking { step } else { Step::Starting }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(key: &str) -> Job {
        // Un nombre que se rechaza antes de ejecutar nada.
        Job { keys: vec![key.into()], action: Action::Install(Package::System { name: "--no".into() }) }
    }

    #[test]
    fn jobs_run_one_by_one_and_report() {
        let (queue, rx) = Queue::new();
        queue.push(job("a"));
        queue.push(job("b"));
        let mut ends = Vec::new();
        while ends.len() < 2 {
            let e = rx.recv_blocking().unwrap();
            if let Status::Failed(Failure::Other(_)) = e.status {
                ends.push(e.job.keys[0].clone());
            }
        }
        assert_eq!(ends, ["a", "b"]);
        assert!(!queue.busy());
    }

    /// Todo el recorrido con el gestor de paquetes de verdad, **en un contenedor**: instala, quita y
    /// actualiza. `MALUS_STORE_TRY=<paquete>` dice con cuál (ver «Cómo se prueba» en el ADR 0028).
    #[test]
    #[ignore]
    fn real_package_manager() {
        use crate::appstream::Languages;
        use crate::catalog::{loose_packages, refresh_system, Catalog, InstalledState};
        let name = std::env::var("MALUS_STORE_TRY").expect("MALUS_STORE_TRY");
        let package = Package::System { name: name.clone() };
        println!("{} con {:?}", system::distribution(), system::manager());

        assert!(refresh_system(false), "trae el catálogo");
        assert!(!refresh_system(false), "y no lo repite el mismo día");
        let mut c = Catalog::load(&Languages::new("es_ES.UTF-8"));
        let icons = c.apps.iter().filter(|a| a.icon.url.is_some() || a.icon.files.iter().any(|f| f.exists())).count();
        println!("{} apps, {icons} con icono", c.apps.len());
        assert!(c.apps.len() > 1000 && icons * 10 > c.apps.len() * 7);
        let gimp = c.get("org.gimp.GIMP").or(c.get("gimp")).expect("GIMP");
        println!("  {} · {} · {:?}", gimp.info.name, gimp.info.summary, gimp.offers);
        assert_eq!(gimp.offers.len(), 1);
        let loose = loose_packages();
        println!("  sin catálogo: {:?}", loose.iter().map(|(t, p)| (t, p.iter().map(|p| &p.package.name).collect::<Vec<_>>())).collect::<Vec<_>>());
        c.add_packages(&loose);
        for s in crate::sources::list() {
            println!("  origen: {} | {} | firmado {}", s.title, s.url, s.signed);
        }
        println!("  ficha: {:?}", system::info("gimp").expect("ficha"));
        let pending = system::updates();
        println!("  {} actualizaciones: {:?}", pending.len(), pending.iter().take(4).map(|p| (&p.name, &p.version, p.download)).collect::<Vec<_>>());

        let run = |action: Action| {
            let (start, mut steps) = (std::time::Instant::now(), Vec::new());
            let result = perform(&action, &Cancel::default(), &mut |s| {
                if steps.last().is_none_or(|l: &Step| !s.same(*l)) {
                    steps.push(s);
                }
            });
            println!("{action:?}\n  {result:?} en {:?}, {} avisos; primeros {:?}, último {:?}", start.elapsed(), steps.len(), &steps[..steps.len().min(3)], steps.last());
            assert!(steps.windows(2).all(|w| w[1].fraction().unwrap_or(1.0) >= w[0].fraction().unwrap_or(0.0)), "el avance no retrocede");
            result
        };
        // En Arch, con el sistema atrasado, puede pedir que antes se actualice.
        assert_eq!(run(Action::UpdateSystem), Ok(()));
        if !system::updates_on_reboot() {
            assert!(refresh_system(true) || system::updates_all_at_once());
            assert_eq!(system::updates(), [], "queda al día");
        }
        assert_eq!(run(Action::Install(package.clone())), Ok(()));
        let state = InstalledState::read();
        println!("  instalado: {:?}", state.find(&package));
        assert!(state.find(&package).is_some_and(|(v, size)| !v.is_empty() && size > 0));
        assert!(system::files_of(&name).iter().any(|f| f.contains("/bin/") || f.contains("/games/")));
        assert_eq!(run(Action::Update(vec![package.clone()])), Ok(()));
        assert_eq!(run(Action::Remove { package: package.clone(), delete_data: false }), Ok(()));
        assert!(InstalledState::read().find(&package).is_none());
        assert!(matches!(run(Action::Install(Package::System { name: "no-existe-malus".into() })), Err(Failure::Other(_) | Failure::Outdated)));
    }
}
