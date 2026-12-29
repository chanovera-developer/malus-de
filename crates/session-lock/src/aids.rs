//! La accesibilidad de estas pantallas: el teclado en pantalla y la voz son suyos; las teclas y el zoom los hace
//! el compositor.
//!
//! En la ventana de inicio de sesión vienen de lo que se eligió para todo el equipo y se pueden cambiar desde su
//! menú, hasta que alguien entra. En la pantalla bloqueada son las de quien la bloqueó.

use gtk4::prelude::*;
use malus_de_common::accessibility::{AccessibilityConfig, InputAids};
use malus_de_common::login_window::{Aid, LoginWindow};
use malus_de_common::speech;
use std::cell::{Cell, RefCell};
use std::process::{Child, Command, Stdio};

pub struct Aids {
    on: RefCell<Vec<Aid>>,
    /// Solo la ventana de inicio de sesión de verdad decide por el compositor.
    owns_input: bool,
    keyboard: RefCell<Option<gtk4::Widget>>,
    orca: RefCell<Option<Child>>,
    /// Orca ya lee la pantalla: esta no tiene que hablar.
    read_by_orca: Cell<bool>,
}

pub fn has_program(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
}

impl Aids {
    pub fn for_login(login: &LoginWindow, demo: bool) -> Self {
        let aids = Self::new(login.aids.clone(), !demo);
        if aids.has(Aid::ScreenReader) {
            aids.start_reader();
        }
        aids
    }

    pub fn for_lock() -> Self {
        let cfg = AccessibilityConfig::load();
        let on = [(Aid::Keyboard, cfg.onscreen_keyboard), (Aid::ScreenReader, cfg.voiceover_enabled)];
        let aids = Self::new(on.into_iter().filter_map(|(aid, on)| on.then_some(aid)).collect(), false);
        // Con la sesión abierta, si hay Orca ya está en marcha.
        aids.read_by_orca.set(has_program("orca"));
        aids
    }

    fn new(on: Vec<Aid>, owns_input: bool) -> Self {
        Self {
            on: RefCell::new(on),
            owns_input,
            keyboard: RefCell::default(),
            orca: RefCell::default(),
            read_by_orca: Cell::new(false),
        }
    }

    pub fn has(&self, aid: Aid) -> bool {
        self.on.borrow().contains(&aid)
    }

    /// Si `aid` se puede usar en este equipo.
    pub fn available(aid: Aid) -> bool {
        aid != Aid::ScreenReader || has_program("orca") || has_program("spd-say")
    }

    /// El teclado de la ventana de ahora, que se enseña o no según se haya pedido.
    pub fn show_keyboard_in(&self, keyboard: &impl IsA<gtk4::Widget>) {
        keyboard.set_visible(self.has(Aid::Keyboard));
        self.keyboard.replace(Some(keyboard.clone().upcast()));
    }

    pub fn forget_window(&self) {
        self.keyboard.take();
    }

    /// Activa o desactiva `aid` y dice cómo queda.
    pub fn flip(&self, aid: Aid) -> bool {
        let on = !self.has(aid);
        if on {
            self.on.borrow_mut().push(aid);
        } else {
            self.on.borrow_mut().retain(|a| *a != aid);
        }
        match aid {
            Aid::Keyboard => {
                if let Some(keyboard) = self.keyboard.borrow().as_ref() {
                    keyboard.set_visible(on);
                }
            }
            Aid::ScreenReader if on => self.start_reader(),
            Aid::ScreenReader => {
                self.stop_reader();
                std::thread::spawn(hush);
            }
            _ if self.owns_input => {
                InputAids::of_login(|aid| self.has(aid)).apply((aid == Aid::Zoom).then_some(on));
            }
            _ => {}
        }
        on
    }

    fn start_reader(&self) {
        let started = Command::new("orca").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        self.read_by_orca.set(started.is_ok());
        self.orca.replace(started.ok());
    }

    fn stop_reader(&self) {
        self.read_by_orca.set(false);
        if let Some(mut orca) = self.orca.take() {
            let _ = orca.kill();
            let _ = orca.wait();
        }
    }

    /// Lee `text` en voz alta si se ha pedido y no hay un lector de pantalla que ya lo haga.
    pub fn say(&self, text: &str) {
        if self.has(Aid::ScreenReader) && !self.read_by_orca.get() && !text.trim().is_empty() {
            let text = text.to_string();
            std::thread::spawn(move || {
                hush();
                if let Err(err) = speech::say(&text, "", 0, 0) {
                    tracing::warn!("No se pudo leer en voz alta: {err}");
                }
            });
        }
    }
}

impl Drop for Aids {
    fn drop(&mut self) {
        self.stop_reader();
    }
}

/// Corta lo que se estuviera diciendo.
fn hush() {
    let _ = Command::new("spd-say").arg("-S").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Cómo se llama lo que tiene el foco.
pub fn describe(widget: &gtk4::Widget) -> Option<String> {
    let mut at = Some(widget.clone());
    // El foco de un campo está en una pieza de dentro.
    for _ in 0..3 {
        let widget = at?;
        let named = match widget.downcast_ref::<gtk4::Text>() {
            Some(text) => text.placeholder_text(),
            None => widget.tooltip_text().or_else(|| widget.downcast_ref::<gtk4::Button>().and_then(|b| b.label().or_else(|| label_in(b.child()?)))),
        };
        if named.as_ref().is_some_and(|name| !name.is_empty()) {
            return named.map(Into::into);
        }
        at = widget.parent();
    }
    None
}

fn label_in(widget: gtk4::Widget) -> Option<glib::GString> {
    if let Some(label) = widget.downcast_ref::<gtk4::Label>() {
        return Some(label.text());
    }
    let mut child = widget.first_child();
    while let Some(at) = child {
        if let Some(found) = label_in(at.clone()) {
            return Some(found);
        }
        child = at.next_sibling();
    }
    None
}
