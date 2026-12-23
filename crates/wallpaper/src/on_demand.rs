//! Ventana del escritorio de cada pantalla, solo mientras hace falta.
//!
//! Una ventana transparente a pantalla completa cuesta dos búferes del tamaño de la pantalla
//! (~32 MB cada uno a 4K) aunque no tenga nada dibujado. La rejilla, sus menús y los vigilantes
//! de la carpeta siguen vivos con la ventana oculta; lo que se libera es la superficie.
//!
//! Se muestra si hay iconos, si el compositor la pide ([`set_requested`]: pulsación sobre el
//! escritorio vacío o arrastre en curso), si tiene el foco del teclado o si hay un menú abierto.

use gtk4::prelude::*;
use gtk4::{gio, glib, ApplicationWindow, Fixed, Overlay};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Margen antes de ocultarla: soltar un archivo termina de copiarlo después de la suelta.
const HIDE_AFTER: Duration = Duration::from_secs(5);
/// Sin noticias del compositor en este tiempo, no sabe pedirla: se queda siempre visible.
const SUPPORT_WAIT: Duration = Duration::from_secs(3);

thread_local! {
    static WINDOWS: RefCell<Vec<Weak<DesktopWindow>>> = const { RefCell::new(Vec::new()) };
    /// Pantallas pedidas por el compositor; `None` son todas.
    static REQUESTED: RefCell<HashSet<Option<String>>> = RefCell::new(HashSet::new());
    static SUPPORTED: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(crate) struct DesktopWindow {
    window: ApplicationWindow,
    monitor: Option<gtk4::gdk::Monitor>,
    /// Hijos de la rejilla de iconos; `None` si la ventana no debe ocultarse nunca.
    icons: RefCell<Option<(Fixed, gio::ListModel)>>,
    last_needed: Cell<Instant>,
    hide_timer: RefCell<Option<glib::SourceId>>,
}

impl DesktopWindow {
    /// Con `on_demand` a `false` se muestra siempre.
    pub(crate) fn new(
        window: &ApplicationWindow,
        monitor: Option<&gtk4::gdk::Monitor>,
        host: &Overlay,
        on_demand: bool,
    ) -> Rc<Self> {
        let this = Rc::new(Self {
            window: window.clone(),
            monitor: monitor.cloned(),
            icons: RefCell::new(None),
            last_needed: Cell::new(Instant::now()),
            hide_timer: RefCell::new(None),
        });
        if on_demand {
            this.track(host);
            let weak = Rc::downgrade(&this);
            window.connect_is_active_notify(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.update();
                }
            });
        }
        WINDOWS.with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|d| d.strong_count() > 0);
            w.push(Rc::downgrade(&this));
        });
        this.update();
        this
    }

    /// Vigila la rejilla de `host` (al crear la ventana y cada vez que se rehace su contenido).
    pub(crate) fn track(self: &Rc<Self>, host: &Overlay) {
        let mut child = host.first_child();
        let mut icons = None;
        while let Some(w) = child {
            child = w.next_sibling();
            if let Ok(fixed) = w.downcast::<Fixed>() {
                icons = Some(fixed);
                break;
            }
        }
        *self.icons.borrow_mut() = icons.map(|fixed| {
            let children = fixed.observe_children();
            let weak = Rc::downgrade(self);
            // Rehacer la rejilla la vacía y la llena seguido: se mira cuando ha terminado.
            let pending = Rc::new(Cell::new(false));
            children.connect_items_changed(move |_, _, _, _| {
                if pending.replace(true) {
                    return;
                }
                let weak = weak.clone();
                let pending = pending.clone();
                glib::idle_add_local_once(move || {
                    pending.set(false);
                    if let Some(this) = weak.upgrade() {
                        this.update();
                    }
                });
            });
            (fixed, children)
        });
    }

    fn has_icons(&self) -> bool {
        let icons = self.icons.borrow();
        let Some((fixed, _)) = icons.as_ref() else {
            return true;
        };
        let mut child = fixed.first_child();
        while let Some(w) = child {
            if !w.has_css_class("desktop-rubberband") {
                return true;
            }
            child = w.next_sibling();
        }
        false
    }

    /// Conector de su monitor. Se consulta cada vez: al conectar una pantalla llega después.
    fn output(&self) -> Option<String> {
        self.monitor
            .as_ref()
            .and_then(|m| m.connector())
            .map(|c| c.to_string())
    }

    fn is_requested(&self) -> bool {
        REQUESTED.with(|r| {
            let r = r.borrow();
            if r.contains(&None) {
                return true;
            }
            let output = self.output();
            output.is_some() && r.contains(&output)
        })
    }

    /// Muestra la ventana si hace falta; si no, programa ocultarla.
    pub(crate) fn update(self: &Rc<Self>) {
        let shown = self.window.is_visible();
        if self.has_icons() || self.is_requested() || SUPPORTED.get() == Some(false) {
            self.last_needed.set(Instant::now());
            if !shown {
                self.window.present();
            }
        }
        if self.window.is_visible() && !self.has_icons() && self.hide_timer.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let source = glib::timeout_add_local(Duration::from_secs(1), move || {
                match weak.upgrade() {
                    Some(this) if this.keep_waiting() => glib::ControlFlow::Continue,
                    Some(this) => {
                        this.hide_timer.borrow_mut().take();
                        glib::ControlFlow::Break
                    }
                    None => glib::ControlFlow::Break,
                }
            });
            *self.hide_timer.borrow_mut() = Some(source);
        }
    }

    /// Una vuelta del temporizador: oculta la ventana si lleva [`HIDE_AFTER`] sin hacer falta.
    fn keep_waiting(&self) -> bool {
        if !self.window.is_visible() || self.has_icons() || SUPPORTED.get() == Some(false) {
            return false;
        }
        if self.is_requested()
            || self.window.is_active()
            || crate::any_registered_popover_visible()
        {
            self.last_needed.set(Instant::now());
            return true;
        }
        if self.last_needed.get().elapsed() < HIDE_AFTER {
            return true;
        }
        tracing::debug!("🖥️ [Desktop] Escritorio vacío en {:?}: ventana oculta", self.output());
        self.window.set_visible(false);
        // Oculta, GTK aún conserva un búfer en caché; sin superficie, ninguno.
        gtk4::prelude::WidgetExt::unrealize(&self.window);
        malus_de_common::memory::release_free_heap();
        false
    }
}

impl Drop for DesktopWindow {
    fn drop(&mut self) {
        if let Some(source) = self.hide_timer.borrow_mut().take() {
            source.remove();
        }
    }
}

fn update_all() {
    let windows: Vec<Rc<DesktopWindow>> =
        WINDOWS.with(|w| w.borrow().iter().filter_map(Weak::upgrade).collect());
    for w in windows {
        w.update();
    }
}

/// El compositor pide la ventana de `output` (todas si es `None`) o deja de necesitarla.
pub(crate) fn set_requested(output: Option<String>, needed: bool) {
    SUPPORTED.set(Some(true));
    REQUESTED.with(|r| {
        let mut r = r.borrow_mut();
        if needed {
            r.insert(output);
        } else {
            r.remove(&output);
        }
    });
    update_all();
}

/// Si el compositor no sabe pedir la ventana (una versión anterior u otro compositor), el
/// escritorio vacío no recibiría ningún clic: en ese caso se queda siempre visible.
pub(crate) fn watch_compositor_support() {
    glib::timeout_add_local_once(SUPPORT_WAIT, || {
        if SUPPORTED.get().is_none() {
            tracing::info!("🖥️ [Desktop] Sin ventana a demanda en este compositor; se deja fija");
            SUPPORTED.set(Some(false));
            update_all();
        }
    });
}
