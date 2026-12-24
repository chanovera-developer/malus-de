//! Lo que se hace con Flatpak, por su orden de terminal.

use crate::process::{self, announced, plain, Cancel, Failure, Step};
use crate::text::parse_bytes;
use std::path::PathBuf;

pub const FLATHUB: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

/// `flatpak`, o el de `MALUS_STORE_FLATPAK` para las pruebas.
pub fn binary() -> String {
    std::env::var("MALUS_STORE_FLATPAK").unwrap_or_else(|_| "flatpak".into())
}

pub fn available() -> bool {
    process::find(&binary()).is_some()
}

pub fn arch() -> &'static str {
    std::env::consts::ARCH
}

fn query(args: &[&str]) -> Result<String, String> {
    process::output(&binary(), args)
}

/// Instalación del usuario (sin contraseña) o de todo el equipo.
fn scope(system: bool) -> &'static str {
    if system { "--system" } else { "--user" }
}

/// Carpeta de una instalación.
pub fn root(system: bool) -> PathBuf {
    let var = if system { "FLATPAK_SYSTEM_DIR" } else { "FLATPAK_USER_DIR" };
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| {
        if system { "/var/lib/flatpak".into() } else { glib::user_data_dir().join("flatpak") }
    })
}

/// Nombre o referencia que puede ir en una orden: nada que parezca una opción.
pub fn is_safe(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-/+".contains(c))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub title: String,
    pub url: String,
    pub system: bool,
    pub enabled: bool,
    pub signed: bool,
}

impl Remote {
    pub fn is_flathub(&self) -> bool {
        self.url.trim_end_matches('/') == "https://dl.flathub.org/repo"
    }

    /// Carpeta de su catálogo AppStream.
    pub fn appstream_dir(&self) -> PathBuf {
        root(self.system).join("appstream").join(&self.name).join(arch()).join("active")
    }
}

fn columns(line: &str) -> Vec<&str> {
    line.split('\t').map(str::trim).collect()
}

fn parse_remotes(text: &str) -> Vec<Remote> {
    text.lines()
        .filter_map(|line| {
            let [name, title, url, options, ..] = columns(line)[..] else { return None };
            let options: Vec<&str> = options.split(',').collect();
            // Los que Flatpak crea para una sola app no son un origen.
            if options.contains(&"no-enumerate") {
                return None;
            }
            Some(Remote {
                name: name.into(),
                title: if title.is_empty() || title == "-" { name.into() } else { title.into() },
                url: url.into(),
                system: !options.contains(&"user"),
                enabled: !options.contains(&"disabled"),
                signed: !options.contains(&"no-gpg-verify"),
            })
        })
        .collect()
}

pub fn remotes() -> Vec<Remote> {
    query(&["remotes", "--show-disabled", "--columns=name,title,url,options"]).map_or_else(|_| Vec::new(), |t| parse_remotes(&t))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    /// `id/arquitectura/rama`.
    pub reference: String,
    pub remote: String,
    pub system: bool,
    pub version: String,
    pub size: u64,
    pub name: String,
}

fn parse_installed(text: &str) -> Vec<Installed> {
    text.lines()
        .filter_map(|line| {
            let [id, reference, remote, installation, version, size, name, ..] = columns(line)[..] else { return None };
            Some(Installed {
                id: id.into(),
                reference: reference.into(),
                remote: remote.into(),
                system: installation != "user",
                version: version.into(),
                size: parse_bytes(size).unwrap_or(0),
                name: name.into(),
            })
        })
        .collect()
}

pub fn installed() -> Vec<Installed> {
    query(&["list", "--app", "--columns=application,ref,origin,installation,version,size,name"])
        .map_or_else(|_| Vec::new(), |t| parse_installed(&t))
}

/// Algo instalado de lo que hay una versión nueva.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub id: String,
    pub reference: String,
    pub version: String,
    pub size: u64,
    pub system: bool,
    pub app: bool,
}

pub fn updates() -> Vec<Update> {
    let list = |system: bool, app: bool| {
        let kind = if app { "--app" } else { "--runtime" };
        let text = query(&["remote-ls", "--updates", scope(system), kind, "--columns=application,ref,version,download-size"]);
        text.unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let [id, reference, version, size, ..] = columns(line)[..] else { return None };
                Some(Update {
                    id: id.into(),
                    reference: reference.into(),
                    version: version.into(),
                    size: parse_bytes(size).unwrap_or(0),
                    system,
                    app,
                })
            })
            .collect::<Vec<_>>()
    };
    std::thread::scope(|s| {
        let parts = [(false, true), (false, false), (true, true), (true, false)].map(|(system, app)| s.spawn(move || list(system, app)));
        parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect()
    })
}

/// Trae el catálogo de los remotos.
pub fn refresh_catalogs() {
    for system in [false, true] {
        if remotes().iter().any(|r| r.system == system && r.enabled) {
            if let Err(e) = query(&["update", "--appstream", scope(system), "--noninteractive"]) {
                tracing::warn!("No se pudo refrescar el catálogo de Flatpak: {e}");
            }
        }
    }
}

/// Descarga y tamaño en disco de una app de un remoto.
pub fn remote_sizes(remote: &str, system: bool, reference: &str) -> Option<(u64, u64)> {
    if !is_safe(remote) || !is_safe(reference) {
        return None;
    }
    let text = query(&["remote-info", scope(system), remote, reference]).ok()?;
    let field = |name: &str| {
        text.lines().find_map(|l| l.trim().strip_prefix(name)?.trim_start().strip_prefix(':').and_then(parse_bytes))
    };
    Some((field("Download Size")?, field("Installed Size")?))
}

/// Permisos de una app, en el formato de metadatos de Flatpak.
pub fn metadata(remote: &str, system: bool, reference: &str) -> Option<String> {
    if !is_safe(remote) || !is_safe(reference) {
        return None;
    }
    // Con `--cached` puede contestar en blanco y sin error: se le pregunta al servidor.
    query(&["info", "--show-metadata", scope(system), reference])
        .or_else(|_| query(&["remote-info", scope(system), "--show-metadata", remote, reference]))
        .ok()
        .filter(|m| !m.trim().is_empty())
}

/// Avance de una operación de Flatpak: pondera cada descarga por su tamaño.
#[derive(Default)]
pub struct Progress {
    sizes: Vec<u64>,
    step: usize,
    steps: usize,
    table: String,
    best: f64,
    removing: bool,
}

impl Progress {
    /// En qué va tras leer `text`; nunca retrocede.
    pub fn feed(&mut self, text: &str) -> Step {
        if self.steps == 0 {
            self.table.push_str(text);
            if self.table.len() > 256 << 10 {
                self.table.clear();
            }
        }
        // Cada trozo lleva su «Installing 2/5…» y detrás el porcentaje.
        for part in text.split('\r') {
            if let Some((step, steps)) = counter(&plain(part)) {
                if self.steps == 0 {
                    self.read_table();
                }
                self.step = step;
                self.steps = steps;
            }
            if let Some(percent) = announced(part).last() {
                if self.steps == 0 {
                    // Una sola operación no lleva contador.
                    self.read_table();
                    (self.step, self.steps) = (1, 1);
                }
                let total: u64 = self.sizes.iter().sum();
                let done = if self.sizes.len() == self.steps && total > 0 {
                    let before: u64 = self.sizes[..self.step - 1].iter().sum();
                    (before as f64 + self.sizes[self.step - 1] as f64 * percent / 100.0) / total as f64
                } else {
                    ((self.step - 1) as f64 + percent / 100.0) / self.steps as f64
                };
                self.best = self.best.max(done.clamp(0.0, 1.0));
            }
        }
        self.removing |= plain(text).contains("Uninstalling");
        // Flatpak no separa descargar de instalar: con todo bajado, solo le queda colocarlo.
        match self.steps {
            0 => Step::Starting,
            _ if self.removing || self.best >= 1.0 => Step::Installing(self.best),
            _ => Step::Downloading(self.best),
        }
    }

    /// Líneas ` 1.     ref  rama  i  remoto  < 13.3 kB`.
    fn read_table(&mut self) {
        let table = std::mem::take(&mut self.table);
        self.sizes = plain(&table)
            .lines()
            .filter_map(|l| {
                let (n, rest) = l.trim().split_once('.')?;
                n.parse::<usize>().ok()?;
                let size = rest.rsplit("  ").next()?.rsplit('<').next()?;
                let size = size.split('(').next()?;
                Some(parse_bytes(size).unwrap_or(0).max(1))
            })
            .collect();
    }
}

/// `Installing 2/5…` da (2, 5).
fn counter(text: &str) -> Option<(usize, usize)> {
    let line = text.trim_start();
    if !["Installing", "Updating", "Uninstalling"].iter().any(|w| line.starts_with(w)) {
        return None;
    }
    let (n, m) = line.split_whitespace().nth(1)?.trim_end_matches('…').split_once('/')?;
    let (n, m) = (n.parse().ok()?, m.parse().ok()?);
    (1..=m).contains(&n).then_some((n, m))
}

fn run(args: Vec<String>, cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    let mut state = Progress::default();
    process::run(&binary(), &args, cancel, |text| progress(state.feed(text)))
}

fn unsafe_name(name: &str) -> Failure {
    Failure::Other(format!("nombre no válido: {name}"))
}

pub fn install(remote: &str, system: bool, reference: &str, cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    for name in [remote, reference] {
        if !is_safe(name) {
            return Err(unsafe_name(name));
        }
    }
    run(["install", "-y", "--or-update", scope(system), remote, reference].map(String::from).to_vec(), cancel, progress)
}

/// Instala lo que describe un `.flatpakref`, con su remoto si hace falta.
pub fn install_from(file: &std::path::Path, cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    let file = file.to_string_lossy().into_owned();
    if !file.starts_with('/') {
        return Err(unsafe_name(&file));
    }
    run(vec!["install".into(), "-y".into(), "--user".into(), "--from".into(), file], cancel, progress)
}

pub fn uninstall(system: bool, reference: &str, delete_data: bool, cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    if !is_safe(reference) {
        return Err(unsafe_name(reference));
    }
    let mut args = ["uninstall", "-y", scope(system)].map(String::from).to_vec();
    if delete_data {
        args.push("--delete-data".into());
    }
    args.push(reference.into());
    run(args, cancel, progress)
}

pub fn update(system: bool, references: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    if let Some(bad) = references.iter().find(|r| !is_safe(r)) {
        return Err(unsafe_name(bad));
    }
    let mut args = ["update", "-y", scope(system)].map(String::from).to_vec();
    args.extend(references.iter().cloned());
    run(args, cancel, progress)
}

/// Añade un remoto desde un `.flatpakrepo` (archivo o dirección) o desde un repositorio.
pub fn add_remote(name: &str, from: &str, signed: bool) -> Result<(), String> {
    if !is_safe(name) || from.starts_with('-') {
        return Err(format!("nombre no válido: {name}"));
    }
    let mut args = vec!["remote-add", "--user", "--if-not-exists"];
    if !signed {
        args.push("--no-gpg-verify");
    }
    args.extend([name, from]);
    query(&args).map(|_| ())
}

pub fn set_remote_enabled(remote: &Remote, enabled: bool) -> Result<(), String> {
    query(&["remote-modify", scope(remote.system), if enabled { "--enable" } else { "--disable" }, &remote.name]).map(|_| ())
}

pub fn remove_remote(remote: &Remote) -> Result<(), String> {
    query(&["remote-delete", scope(remote.system), &remote.name]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_lists() {
        let r = parse_remotes("flathub\tFlathub\thttps://dl.flathub.org/repo/\tuser\nx-origin\t-\thttps://x\tsystem,no-enumerate\nmio\t-\tfile:///r\tsystem,disabled,no-gpg-verify\n");
        assert_eq!(r.len(), 2);
        assert!(r[0].is_flathub() && !r[0].system && r[0].enabled && r[0].signed);
        assert_eq!(r[1].title, "mio");
        assert!(r[1].system && !r[1].enabled && !r[1].signed);
        let i = parse_installed("org.gnome.Calculator\torg.gnome.Calculator/x86_64/stable\tflathub\tuser\t51.1\t5.1\u{a0}MB\tCalculadora\n");
        assert_eq!((i[0].size, i[0].system), (5_100_000, false));
    }

    #[test]
    fn progress_weighs_each_download() {
        let mut p = Progress::default();
        assert_eq!(p.feed("Looking for matches…\r\n 1.  \ta.Locale stable i  flathub  < 10.0\u{a0}MB (partial)\r\n 2.  \ta stable i  flathub < 30.0\u{a0}MB\r\n"), Step::Starting);
        assert_eq!(p.feed("\rInstalling 1/2… \x1b[2m\x1b[22m  50%\x1b]9;4;1;50\x1b\\"), Step::Downloading(0.125));
        assert_eq!(p.feed("\rInstalling 2/2… 0%\x1b]9;4;1;0\x1b\\"), Step::Downloading(0.25));
        assert_eq!(p.feed("\rInstalling 2/2… 100%\x1b]9;4;1;100\x1b\\"), Step::Installing(1.0));
        assert_eq!(p.feed("\rInstalling 2/2… 10%\x1b]9;4;1;10\x1b\\"), Step::Installing(1.0), "no retrocede");
        assert_eq!(Progress::default().feed("\rUninstalling 1/2… 50%\x1b]9;4;1;50\x1b\\"), Step::Installing(0.25));
    }

    #[test]
    fn options_are_not_names() {
        assert!(is_safe("org.gnome.Calculator/x86_64/stable"));
        for bad in ["", "--system", "a b", "a;b", "$(x)"] {
            assert!(!is_safe(bad), "{bad}");
        }
    }
}
