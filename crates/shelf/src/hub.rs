//! Lo que hay en la bandeja ahora mismo, con sus miniaturas. Lo escriben varios procesos: se vigila el
//! índice y se avisa a quien lo enseñe.

use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use malus_de_common::shelf::{ShelfConfig, ShelfContent, ShelfItem, ShelfStore};
use malus_de_ui::file_thumb::{changed_at, Cache, Opened, SIDE};

type Listener = (glib::WeakRef<gtk4::Widget>, Rc<dyn Fn()>);

#[derive(Default)]
pub struct Hub {
    items: RefCell<Vec<ShelfItem>>,
    thumbs: RefCell<Cache>,
    listeners: RefCell<Vec<Listener>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    /// Se está leyendo, y si ha cambiado algo mientras.
    loading: Cell<bool>,
    again: Cell<bool>,
    opening: Cell<bool>,
    /// Acciones en marcha.
    busy: Cell<u32>,
    notice: RefCell<Option<String>>,
    notice_timer: RefCell<Option<glib::SourceId>>,
}

thread_local! {
    static HUB: Rc<Hub> = Rc::default();
}

/// La de este proceso. La primera vez empieza a vigilar el índice.
pub fn hub() -> Rc<Hub> {
    let hub = HUB.with(Rc::clone);
    if hub.monitor.borrow().is_none() {
        hub.watch();
    }
    hub
}

impl Hub {
    fn watch(self: &Rc<Self>) {
        let store = ShelfStore::new();
        // La carpeta tiene que existir para poder vigilarla.
        if let Err(err) = store.files_dir() {
            tracing::warn!("No se pudo preparar la carpeta de la bandeja de paso: {err}");
        }
        let index = gio::File::for_path(store.index());
        match index.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
            Ok(monitor) => {
                monitor.connect_changed(|_, _, _, _| hub().reload());
                *self.monitor.borrow_mut() = Some(monitor);
            }
            Err(err) => tracing::warn!("No se pudo vigilar la bandeja de paso: {err}"),
        }
        self.reload();
    }

    pub fn items(&self) -> Ref<'_, Vec<ShelfItem>> {
        self.items.borrow()
    }

    pub fn is_empty(&self) -> bool {
        self.items.borrow().is_empty()
    }

    pub fn thumbs(&self) -> Ref<'_, Cache> {
        self.thumbs.borrow()
    }

    /// Hay alguna acción en marcha.
    pub fn is_busy(&self) -> bool {
        self.busy.get() > 0
    }

    /// El último aviso (algo que no se pudo hacer), durante unos segundos.
    pub fn notice(&self) -> Option<String> {
        self.notice.borrow().clone()
    }

    /// Llama a `f` cada vez que cambie algo, mientras viva `widget`.
    pub fn connect_changed(&self, widget: &impl IsA<gtk4::Widget>, f: impl Fn() + 'static) {
        self.listeners.borrow_mut().push((widget.upcast_ref::<gtk4::Widget>().downgrade(), Rc::new(f)));
    }

    fn notify(&self) {
        self.listeners.borrow_mut().retain(|(w, _)| w.upgrade().is_some());
        // Fuera del préstamo: al enterarse, alguno puede añadir otro.
        let all: Vec<_> = self.listeners.borrow().iter().map(|(_, f)| f.clone()).collect();
        all.iter().for_each(|f| f());
    }

    /// Lee otra vez el índice. Fuera del hilo principal: puede haber archivos en discos lentos.
    pub fn reload(self: &Rc<Self>) {
        if self.loading.replace(true) {
            self.again.set(true);
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            loop {
                this.again.set(false);
                let read = gio::spawn_blocking(|| ShelfStore::new().load().items).await;
                if let Ok(items) = read {
                    if *this.items.borrow() != items {
                        *this.items.borrow_mut() = items;
                        this.notify();
                    }
                }
                if !this.again.get() {
                    break;
                }
            }
            this.loading.set(false);
            this.open_thumbs().await;
        });
    }

    /// Abre las miniaturas que falten, de una en una.
    async fn open_thumbs(&self) {
        if self.opening.replace(true) {
            return;
        }
        loop {
            let files: Vec<_> = self.items.borrow().iter().filter_map(|i| i.path().map(ToOwned::to_owned)).collect();
            let dated = gio::spawn_blocking(move || files.into_iter().map(|p| (p.clone(), changed_at(&p))).collect::<Vec<_>>());
            let Ok(dated) = dated.await else { break };
            let missing = self.thumbs.borrow_mut().missing(&dated);
            if missing.is_empty() {
                break;
            }
            // Los últimos, que son los del montón, primero.
            for (path, at) in missing.into_iter().rev() {
                let source = path.clone();
                let Ok(opened) = gio::spawn_blocking(move || Opened::read(&source, SIDE)).await else { return self.opening.set(false) };
                self.thumbs.borrow_mut().put(path, at, opened);
                self.notify();
            }
        }
        self.opening.set(false);
    }

    /// Hace `job` fuera del hilo principal y vuelve a leer. Si falla, lo dice.
    pub fn run<R: Send + 'static>(
        self: &Rc<Self>,
        job: impl FnOnce(&ShelfStore) -> Result<R, String> + Send + 'static,
        done: impl FnOnce(R) + 'static,
    ) {
        let this = self.clone();
        self.busy.set(self.busy.get() + 1);
        self.notify();
        glib::spawn_future_local(async move {
            let out = gio::spawn_blocking(move || job(&ShelfStore::new())).await;
            this.busy.set(this.busy.get().saturating_sub(1));
            match out {
                Ok(Ok(value)) => done(value),
                Ok(Err(why)) => this.set_notice(why),
                Err(_) => tracing::error!("Una acción de la bandeja de paso ha fallado"),
            }
            this.reload();
            this.notify();
        });
    }

    pub fn set_notice(self: &Rc<Self>, text: String) {
        tracing::warn!("Bandeja de paso: {text}");
        *self.notice.borrow_mut() = Some(text);
        if let Some(old) = self.notice_timer.take() {
            old.remove();
        }
        let this = self.clone();
        let timer = glib::timeout_add_seconds_local_once(5, move || {
            this.notice_timer.take();
            this.notice.take();
            this.notify();
        });
        *self.notice_timer.borrow_mut() = Some(timer);
        self.notify();
    }

    pub fn add(self: &Rc<Self>, contents: Vec<ShelfContent>) {
        self.run(move |s| s.add_all(contents).map_err(|e| e.to_string()), |_| {});
    }

    pub fn remove(self: &Rc<Self>, ids: Vec<u64>) {
        self.run(move |s| s.remove(&ids).map_err(|e| e.to_string()), |_| {});
    }

    /// Si toca vaciarla cada día, quita lo de los días anteriores.
    pub fn drop_yesterday(self: &Rc<Self>) {
        let Some(midnight) = midnight() else { return };
        if self.items.borrow().iter().any(|i| i.added < midnight) && ShelfConfig::load().empty_daily {
            self.run(move |s| s.edit(|shelf| shelf.drop_older(midnight)).map_err(|e| e.to_string()), |_| {});
        }
    }
}

/// Cuándo ha empezado el día de hoy (Unix).
fn midnight() -> Option<i64> {
    let now = glib::DateTime::now_local().ok()?;
    let (y, m, d) = now.ymd();
    Some(glib::DateTime::from_local(y, m, d, 0, 0, 0.0).ok()?.to_unix())
}
