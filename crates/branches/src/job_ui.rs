use crate::jobs::{apply_undo_entry, spawn_job, JobHandle, JobProgress, JobRequest, UndoEntry, WorkerEvent};
use crate::progress_window::{self, JobRow};
use malus_de_common::i18n::t;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;

struct ActiveJob {
    handle: JobHandle,
    rx: mpsc::Receiver<WorkerEvent>,
    row: Rc<JobRow>,
    done_text: String,
    sound: Option<malus_de_common::alert_sound::Effect>,
}

/// Operaciones de una ventana de Branches y su «Deshacer». Lo que se ve de ellas está en la ventana
/// de progreso, común a todas. Siguen en marcha aunque se cierre la ventana que las empezó.
pub struct JobUiController {
    active_jobs: RefCell<HashMap<u64, ActiveJob>>,
    undo_stack: RefCell<Vec<UndoEntry>>,
    redo_stack: RefCell<Vec<UndoEntry>>,
    polling_active: Cell<bool>,
    on_refresh: Rc<dyn Fn(Option<String>, bool)>,
    on_error: Rc<dyn Fn(String)>,
}

impl JobUiController {
    pub fn new(on_refresh: Rc<dyn Fn(Option<String>, bool)>, on_error: Rc<dyn Fn(String)>) -> Rc<Self> {
        Rc::new(Self {
            active_jobs: RefCell::default(),
            undo_stack: RefCell::default(),
            redo_stack: RefCell::default(),
            polling_active: Cell::new(false),
            on_refresh,
            on_error,
        })
    }

    pub fn push_undo(&self, entry: UndoEntry) {
        self.redo_stack.borrow_mut().clear();
        let mut stack = self.undo_stack.borrow_mut();
        stack.push(entry);
        if stack.len() > 40 {
            stack.remove(0);
        }
    }

    #[allow(dead_code)]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.borrow().is_empty()
    }

    #[allow(dead_code)]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.borrow().is_empty()
    }

    #[allow(dead_code)]
    pub fn top_undo_label(&self, es: bool) -> Option<&'static str> {
        self.undo_stack.borrow().last().map(|e| e.description(es))
    }

    pub fn undo_last(&self) {
        let Some(entry) = self.undo_stack.borrow_mut().pop() else {
            return;
        };
        match apply_undo_entry(entry) {
            Ok((affected, inverse)) => {
                if let Some(redo_entry) = inverse {
                    let mut redo = self.redo_stack.borrow_mut();
                    redo.push(redo_entry);
                    if redo.len() > 40 {
                        redo.remove(0);
                    }
                }
                let select_name = affected
                    .first()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string());
                (self.on_refresh)(select_name, false);
            }
            Err(err) => {
                (self.on_error)(err);
            }
        }
    }

    pub fn redo_last(&self) {
        let Some(entry) = self.redo_stack.borrow_mut().pop() else {
            return;
        };
        match apply_undo_entry(entry) {
            Ok((affected, inverse)) => {
                if let Some(undo_entry) = inverse {
                    let mut undo = self.undo_stack.borrow_mut();
                    undo.push(undo_entry);
                    if undo.len() > 40 {
                        undo.remove(0);
                    }
                }
                let select_name = affected
                    .first()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string());
                (self.on_refresh)(select_name, false);
            }
            Err(err) => {
                (self.on_error)(err);
            }
        }
    }

    pub fn start_job(self: &Rc<Self>, request: JobRequest, clear_cut_clipboard: bool) {
        let es = malus_de_common::is_spanish_locale();
        let done_text = request.done_text(es);
        let sound = request.sound();
        let (handle, rx) = spawn_job(request.clone(), clear_cut_clipboard);
        let row = progress_window::add(&request, handle.cancel_flag.clone());
        self.active_jobs.borrow_mut().insert(handle.id, ActiveJob { handle, rx, row, done_text, sound });
        publish_jobs_state();
        self.ensure_polling();
    }

    fn ensure_polling(self: &Rc<Self>) {
        if self.polling_active.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        glib::timeout_add_local(std::time::Duration::from_millis(45), move || {
            if !this.drain_once() {
                this.polling_active.set(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn drain_once(self: &Rc<Self>) -> bool {
        let mut conflicts = Vec::new();
        let mut completions = Vec::new();

        for job in self.active_jobs.borrow().values() {
            // De los avances solo se pinta el último.
            let mut latest: Option<JobProgress> = None;
            while let Ok(event) = job.rx.try_recv() {
                match event {
                    WorkerEvent::Progress(progress) => latest = Some(progress),
                    WorkerEvent::Conflict { prompt, reply } => conflicts.push((job.row.clone(), prompt, reply)),
                    WorkerEvent::Finished(completion) => {
                        completions.push(completion);
                        break;
                    }
                }
            }
            if let Some(progress) = latest {
                job.row.update(&progress);
            }
        }

        for (row, prompt, reply) in conflicts {
            row.ask(prompt, reply);
        }

        for comp in completions {
            let Some(job) = self.active_jobs.borrow_mut().remove(&comp.id) else { continue };
            // Sin ninguna ventana a la vista, lo dice un aviso.
            let unseen = !progress_window::is_shown() && crate::app_window::active_open_window().is_none();
            if let Some(undo_entry) = comp.undo_entry {
                self.push_undo(undo_entry);
            }
            if comp.cancelled {
                tracing::info!("Operación {} detenida", job.handle.id);
            }
            if comp.changed || comp.clear_cut_clipboard {
                (self.on_refresh)(comp.select_name, comp.clear_cut_clipboard);
            }
            if let Some(err) = comp.error {
                (self.on_error)(err);
            } else if unseen && comp.changed && !comp.cancelled {
                notify(t("branches.jobs.finished"), &job.done_text);
            }
            if let Some(sound) = job.sound.filter(|_| comp.changed && !comp.cancelled) {
                malus_de_common::alert_sound::play_effect(sound);
            }
            // Lo último: puede cerrar la aplicación.
            job.row.finish();
            publish_jobs_state();
        }

        !self.active_jobs.borrow().is_empty()
    }
}

/// Activa o apaga «Mostrar ventana de progreso» en la barra de menús.
fn publish_jobs_state() {
    glib::idle_add_local_once(|| {
        if let Some(window) = crate::app_window::active_open_window() {
            window.publish_menu_state(true);
        }
    });
}

/// Aviso del sistema. Espera la respuesta: la aplicación puede terminar justo después.
pub fn notify(title: &str, body: &str) {
    use glib::prelude::ToVariant;
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let hints = glib::VariantDict::new(None);
    hints.insert("desktop-entry", "dev.malus.Branches");
    hints.insert("category", "transfer.complete");
    let params = glib::Variant::tuple_from_iter([
        "Branches".to_variant(),
        0u32.to_variant(),
        "dev.malus.Branches".to_variant(),
        title.to_variant(),
        body.to_variant(),
        Vec::<String>::new().to_variant(),
        hints.end(),
        5000i32.to_variant(),
    ]);
    let sent = bus.call_sync(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        1500,
        gio::Cancellable::NONE,
    );
    if let Err(err) = sent {
        tracing::warn!("No se pudo avisar del final de la operación: {err}");
    }
}
