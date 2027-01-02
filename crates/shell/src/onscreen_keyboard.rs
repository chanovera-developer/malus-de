//! Teclado de accesibilidad en pantalla dentro de la sesión (`malus-de-shell`).
//!
//! Se construye bajo demanda (cero RAM en reposo cuando está desactivado) como una capa flotante
//! `Layer::Overlay` con `KeyboardMode::None` para no robar nunca el foco de teclado a la ventana
//! activa. Inyecta códigos evdev reales en el compositor mediante `IpcMessage::InjectVirtualKey`,
//! por lo que funciona en todas las aplicaciones (Wayland, XWayland, GTK, Qt, Electron, Terminal)
//! respetando la distribución XKB activa, tildes/teclas muertas y atajos de teclado.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, gio, Application, Box as GtkBox, Button, Label, Orientation, Window};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::accessibility::AccessibilityConfig;
use malus_de_common::config::{is_dark_mode_active, load_reduce_transparency, TOP_BAR_HEIGHT};
use malus_de_common::ipc::{send_ipc_message, IpcMessage};

/// Filas de teclas alfanuméricas (códigos evdev).
const ROWS: [&[u32]; 4] = [
    &[41, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
    &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27],
    &[30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 43],
    &[86, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53],
];

const KEY_H: i32 = 36;
const KEY_W: i32 = 38;
const EVDEV_ESC: u32 = 1;
const EVDEV_BACKSPACE: u32 = 14;
const EVDEV_TAB: u32 = 15;
const EVDEV_ENTER: u32 = 28;
const EVDEV_LCTRL: u32 = 29;
const EVDEV_LSHIFT: u32 = 42;
const EVDEV_RSHIFT: u32 = 54;
const EVDEV_LALT: u32 = 56;
const EVDEV_SPACE: u32 = 57;
const EVDEV_CAPS: u32 = 58;
const EVDEV_ALTGR: u32 = 100;
const EVDEV_UP: u32 = 103;
const EVDEV_LEFT: u32 = 105;
const EVDEV_RIGHT: u32 = 106;
const EVDEV_DOWN: u32 = 108;
const EVDEV_DELETE: u32 = 111;
const EVDEV_SUPER: u32 = 125;

const CSS: &str = r#"
window.malus-osk-window {
    background: transparent;
}
.malus-osk-panel {
    background: rgba(246, 247, 250, 0.90);
    border: 1px solid rgba(0, 0, 0, 0.12);
    border-radius: 18px;
    padding: 8px 10px 10px 10px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.22);
}
.malus-osk-panel.dark {
    background: rgba(30, 31, 37, 0.92);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.45);
}
.malus-osk-panel.opaque {
    background: rgb(242, 243, 247);
}
.malus-osk-panel.dark.opaque {
    background: rgb(30, 31, 37);
}
.malus-osk-title {
    font-size: 12px;
    font-weight: 600;
    opacity: 0.72;
}
button.malus-osk-bar-btn {
    min-width: 24px;
    min-height: 24px;
    padding: 0 7px;
    border-radius: 12px;
    font-size: 12px;
    background: rgba(128, 128, 136, 0.18);
    border: none;
    box-shadow: none;
}
button.malus-osk-bar-btn:hover {
    background: rgba(128, 128, 136, 0.30);
}
button.malus-osk-key {
    min-width: 0;
    min-height: 36px;
    padding: 0 4px;
    border-radius: 8px;
    font-size: 14px;
    font-weight: 500;
    background: rgba(255, 255, 255, 0.92);
    color: #16171a;
    border: 1px solid rgba(0, 0, 0, 0.10);
    box-shadow: 0 1px 1px rgba(0, 0, 0, 0.08);
}
.malus-osk-panel.dark button.malus-osk-key {
    background: rgba(255, 255, 255, 0.13);
    color: #f4f5f8;
    border: 1px solid rgba(255, 255, 255, 0.09);
    box-shadow: 0 1px 1px rgba(0, 0, 0, 0.28);
}
button.malus-osk-key:hover {
    background: rgba(255, 255, 255, 1.0);
}
.malus-osk-panel.dark button.malus-osk-key:hover {
    background: rgba(255, 255, 255, 0.20);
}
button.malus-osk-key:active {
    background: rgba(0, 122, 255, 0.26);
}
button.malus-osk-key.fn {
    background: rgba(120, 124, 136, 0.16);
    font-size: 13px;
}
.malus-osk-panel.dark button.malus-osk-key.fn {
    background: rgba(255, 255, 255, 0.08);
}
button.malus-osk-key.latched {
    background: rgba(0, 122, 255, 0.26);
    border-color: rgba(0, 122, 255, 0.65);
    color: #0055cc;
}
.malus-osk-panel.dark button.malus-osk-key.latched {
    background: rgba(10, 132, 255, 0.34);
    border-color: rgba(10, 132, 255, 0.80);
    color: #ffffff;
}
button.malus-osk-key.locked {
    background: #007aff;
    border-color: #007aff;
    color: #ffffff;
    font-weight: 700;
}
.malus-osk-panel.dark button.malus-osk-key.locked {
    background: #0a84ff;
    border-color: #0a84ff;
    color: #ffffff;
    font-weight: 700;
}
"#;

/// Estado de un modificador virtual (apagado, retenido una tecla o bloqueado).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ModState {
    #[default]
    Off,
    Latched,
    Locked,
}

impl ModState {
    fn next(self) -> Self {
        match self {
            Self::Off => Self::Latched,
            Self::Latched => Self::Locked,
            Self::Locked => Self::Off,
        }
    }

    fn is_down(self) -> bool {
        !matches!(self, Self::Off)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Modifiers {
    shift: ModState,
    ctrl: ModState,
    alt: ModState,
    super_key: ModState,
    altgr: ModState,
    caps: bool,
}

impl Modifiers {
    fn slot(&self, code: u32) -> Option<ModState> {
        match code {
            EVDEV_LSHIFT | EVDEV_RSHIFT => Some(self.shift),
            EVDEV_LCTRL => Some(self.ctrl),
            EVDEV_LALT => Some(self.alt),
            EVDEV_SUPER => Some(self.super_key),
            EVDEV_ALTGR => Some(self.altgr),
            _ => None,
        }
    }

    fn slot_mut(&mut self, code: u32) -> Option<&mut ModState> {
        match code {
            EVDEV_LSHIFT | EVDEV_RSHIFT => Some(&mut self.shift),
            EVDEV_LCTRL => Some(&mut self.ctrl),
            EVDEV_LALT => Some(&mut self.alt),
            EVDEV_SUPER => Some(&mut self.super_key),
            EVDEV_ALTGR => Some(&mut self.altgr),
            _ => None,
        }
    }

    /// Alterna un modificador y devuelve si cambió su estado físico (`Some(pressed)`).
    fn toggle(&mut self, code: u32) -> Option<bool> {
        let slot = self.slot_mut(code)?;
        let was_down = slot.is_down();
        *slot = slot.next();
        let now_down = slot.is_down();
        (was_down != now_down).then_some(now_down)
    }

    /// Suelta los modificadores en `Latched` tras pulsar una tecla normal y devuelve sus códigos.
    fn release_latched(&mut self) -> Vec<u32> {
        let mut released = Vec::new();
        for (code, slot) in [
            (EVDEV_LSHIFT, &mut self.shift),
            (EVDEV_LCTRL, &mut self.ctrl),
            (EVDEV_LALT, &mut self.alt),
            (EVDEV_SUPER, &mut self.super_key),
            (EVDEV_ALTGR, &mut self.altgr),
        ] {
            if *slot == ModState::Latched {
                *slot = ModState::Off;
                released.push(code);
            }
        }
        released
    }

    /// Suelta todos los modificadores activos (p. ej. al cerrar el teclado) y devuelve sus códigos.
    fn release_all(&mut self) -> Vec<u32> {
        let mut released = Vec::new();
        for (code, slot) in [
            (EVDEV_LSHIFT, &mut self.shift),
            (EVDEV_LCTRL, &mut self.ctrl),
            (EVDEV_LALT, &mut self.alt),
            (EVDEV_SUPER, &mut self.super_key),
            (EVDEV_ALTGR, &mut self.altgr),
        ] {
            if slot.is_down() {
                *slot = ModState::Off;
                released.push(code);
            }
        }
        released
    }
}

type Levels = [Option<gdk::Key>; 4];

struct KeyboardUi {
    window: Window,
    panel: GtkBox,
    dock_btn: Button,
    docked_top: Cell<bool>,
    mods: Cell<Modifiers>,
    letter_keys: RefCell<Vec<(Button, u32)>>,
    mod_buttons: RefCell<Vec<(Button, u32)>>,
    caps_button: RefCell<Option<Button>>,
}

thread_local! {
    static APP_REF: RefCell<Option<Application>> = const { RefCell::new(None) };
    static OSK_UI: RefCell<Option<Rc<KeyboardUi>>> = const { RefCell::new(None) };
}

fn ensure_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    let Some(display) = gdk::Display::default().filter(|_| !DONE.replace(true)) else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn inject_key(keycode: u32, pressed: bool) {
    let _ = send_ipc_message(&IpcMessage::InjectVirtualKey { keycode, pressed });
}

fn tap_key(keycode: u32) {
    inject_key(keycode, true);
    inject_key(keycode, false);
}

/// Registra la aplicación y abre el teclado si estaba habilitado en la configuración.
pub fn attach(app: &Application) {
    APP_REF.with(|cell| *cell.borrow_mut() = Some(app.clone()));
    if AccessibilityConfig::load().onscreen_keyboard {
        set_visible(true);
    }
}

/// Muestra u oculta el teclado en pantalla bajo demanda.
pub fn set_visible(visible: bool) {
    if visible {
        let ui = OSK_UI.with(|cell| {
            if let Some(existing) = cell.borrow().as_ref() {
                return Some(existing.clone());
            }
            let app = APP_REF.with(|a| a.borrow().clone())?;
            let created = build_ui(&app);
            *cell.borrow_mut() = Some(created.clone());
            Some(created)
        });
        if let Some(ui) = ui {
            ui.refresh_theme();
            ui.refresh_labels();
            ui.window.present();
        }
    } else {
        OSK_UI.with(|cell| {
            if let Some(ui) = cell.borrow().as_ref() {
                ui.release_all_modifiers();
                ui.window.set_visible(false);
                gtk4::prelude::WidgetExt::unrealize(&ui.window);
            }
        });
        malus_de_common::memory::release_free_heap();
    }
}

/// Actualiza las etiquetas de las teclas al cambiar la distribución XKB del sistema.
pub fn notify_layout_changed() {
    OSK_UI.with(|cell| {
        if let Some(ui) = cell.borrow().as_ref() {
            if ui.window.is_visible() {
                ui.refresh_labels();
            }
        }
    });
}

fn build_ui(app: &Application) -> Rc<KeyboardUi> {
    ensure_css();

    let window = Window::builder()
        .application(app)
        .decorated(false)
        .resizable(false)
        .focusable(false)
        .can_focus(false)
        .css_classes(["malus-osk-window"])
        .build();

    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_namespace("malus-onscreen-keyboard");
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        apply_anchor(&window, false);
    }

    let panel = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(5)
        .css_classes(["malus-osk-panel"])
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .margin_bottom(2)
        .build();
    let title = Label::builder()
        .label("Teclado en pantalla")
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["malus-osk-title"])
        .build();
    let dock_btn = Button::builder()
        .label("↑")
        .tooltip_text("Mover arriba o abajo")
        .can_focus(false)
        .focusable(false)
        .css_classes(["malus-osk-bar-btn"])
        .build();
    let close_btn = Button::builder()
        .label("×")
        .tooltip_text("Ocultar teclado en pantalla")
        .can_focus(false)
        .focusable(false)
        .css_classes(["malus-osk-bar-btn"])
        .build();
    header.append(&title);
    header.append(&dock_btn);
    header.append(&close_btn);
    panel.append(&header);

    let ui = Rc::new(KeyboardUi {
        window: window.clone(),
        panel: panel.clone(),
        dock_btn: dock_btn.clone(),
        docked_top: Cell::new(false),
        mods: Cell::new(Modifiers::default()),
        letter_keys: RefCell::new(Vec::new()),
        mod_buttons: RefCell::new(Vec::new()),
        caps_button: RefCell::new(None),
    });

    {
        let u = ui.clone();
        dock_btn.connect_clicked(move |_| {
            let next_top = !u.docked_top.get();
            u.docked_top.set(next_top);
            if gtk4_layer_shell::is_supported() {
                apply_anchor(&u.window, next_top);
            }
            u.dock_btn.set_label(if next_top { "↓" } else { "↑" });
        });
    }

    close_btn.connect_clicked(move |_| {
        let mut cfg = AccessibilityConfig::load();
        cfg.onscreen_keyboard = false;
        cfg.save();
        if let Some(source) = gio::SettingsSchemaSource::default() {
            if source.lookup("org.gnome.desktop.a11y.applications", true).is_some() {
                let gs = gio::Settings::new("org.gnome.desktop.a11y.applications");
                let _ = gs.set_boolean("screen-keyboard-enabled", false);
            }
        }
        set_visible(false);
        let _ = send_ipc_message(&IpcMessage::SetOnScreenKeyboard { visible: false });
    });

    for (row_idx, codes) in ROWS.iter().enumerate() {
        let row = GtkBox::builder().spacing(5).build();
        match row_idx {
            0 => row.append(&ui.action_key("Esc", EVDEV_ESC, 46)),
            1 => row.append(&ui.action_key("⇥", EVDEV_TAB, 54)),
            2 => {
                let caps = ui.caps_key();
                *ui.caps_button.borrow_mut() = Some(caps.clone());
                row.append(&caps);
            }
            3 => row.append(&ui.modifier_key("⇧", EVDEV_LSHIFT, 62)),
            _ => {}
        }
        for &code in *codes {
            let btn = make_key("", KEY_W, false);
            let u = ui.clone();
            btn.connect_clicked(move |_| u.press_regular_key(code));
            row.append(&btn);
            ui.letter_keys.borrow_mut().push((btn, code));
        }
        match row_idx {
            0 => row.append(&ui.action_key("⌫", EVDEV_BACKSPACE, 64)),
            1 => row.append(&ui.action_key("⌦", EVDEV_DELETE, 56)),
            2 => row.append(&ui.action_key("↵", EVDEV_ENTER, 62)),
            3 => row.append(&ui.modifier_key("⇧", EVDEV_RSHIFT, 62)),
            _ => {}
        }
        if let Some(last) = row.last_child() {
            last.set_hexpand(true);
        }
        panel.append(&row);
    }

    // Fila inferior: modificadores, espacio, AltGr y flechas.
    let bottom = GtkBox::builder().spacing(5).build();
    bottom.append(&ui.modifier_key("⌃", EVDEV_LCTRL, 52));
    bottom.append(&ui.modifier_key("⌥", EVDEV_LALT, 52));
    bottom.append(&ui.modifier_key("⌘", EVDEV_SUPER, 56));
    let space = ui.action_key("Espacio", EVDEV_SPACE, 230);
    space.set_hexpand(true);
    bottom.append(&space);
    bottom.append(&ui.modifier_key("AltGr", EVDEV_ALTGR, 58));
    bottom.append(&ui.action_key("←", EVDEV_LEFT, 36));
    bottom.append(&ui.action_key("↑", EVDEV_UP, 36));
    bottom.append(&ui.action_key("↓", EVDEV_DOWN, 36));
    bottom.append(&ui.action_key("→", EVDEV_RIGHT, 36));
    panel.append(&bottom);

    window.set_child(Some(&panel));
    let u = ui.clone();
    window.connect_map(move |_| {
        u.refresh_theme();
        u.refresh_labels();
    });

    ui
}

fn apply_anchor(window: &Window, top: bool) {
    window.set_anchor(Edge::Left, false);
    window.set_anchor(Edge::Right, false);
    window.set_anchor(Edge::Top, top);
    window.set_anchor(Edge::Bottom, !top);
    window.set_margin(Edge::Top, if top { TOP_BAR_HEIGHT + 12 } else { 0 });
    window.set_margin(Edge::Bottom, if top { 0 } else { 92 });
}

fn make_key(label: &str, width: i32, is_fn: bool) -> Button {
    let classes: &[&str] = if is_fn { &["malus-osk-key", "fn"] } else { &["malus-osk-key"] };
    Button::builder()
        .label(label)
        .width_request(width)
        .height_request(KEY_H)
        .can_focus(false)
        .focusable(false)
        .css_classes(classes)
        .build()
}

impl KeyboardUi {
    fn action_key(self: &Rc<Self>, label: &str, code: u32, width: i32) -> Button {
        let btn = make_key(label, width, code != EVDEV_SPACE);
        let u = self.clone();
        btn.connect_clicked(move |_| u.press_regular_key(code));
        btn
    }

    fn modifier_key(self: &Rc<Self>, label: &str, code: u32, width: i32) -> Button {
        let btn = make_key(label, width, true);
        let u = self.clone();
        btn.connect_clicked(move |_| {
            let mut mods = u.mods.get();
            if let Some(pressed) = mods.toggle(code) {
                let canonical = if code == EVDEV_RSHIFT { EVDEV_LSHIFT } else { code };
                inject_key(canonical, pressed);
            }
            u.mods.set(mods);
            u.refresh_labels();
        });
        self.mod_buttons.borrow_mut().push((btn.clone(), code));
        btn
    }

    fn caps_key(self: &Rc<Self>) -> Button {
        let btn = make_key("⇪", 56, true);
        let u = self.clone();
        btn.connect_clicked(move |_| {
            tap_key(EVDEV_CAPS);
            let mut mods = u.mods.get();
            mods.caps = !mods.caps;
            u.mods.set(mods);
            u.refresh_labels();
        });
        btn
    }

    fn press_regular_key(&self, code: u32) {
        tap_key(code);
        let mut mods = self.mods.get();
        let released = mods.release_latched();
        if !released.is_empty() {
            self.mods.set(mods);
            for mod_code in released {
                inject_key(mod_code, false);
            }
            self.refresh_labels();
        }
    }

    fn release_all_modifiers(&self) {
        let mut mods = self.mods.get();
        let released = mods.release_all();
        self.mods.set(mods);
        for mod_code in released {
            inject_key(mod_code, false);
        }
        self.refresh_labels();
    }

    fn refresh_theme(&self) {
        let dark = is_dark_mode_active();
        let opaque = load_reduce_transparency();
        if dark {
            self.panel.add_css_class("dark");
        } else {
            self.panel.remove_css_class("dark");
        }
        if opaque {
            self.panel.add_css_class("opaque");
        } else {
            self.panel.remove_css_class("opaque");
        }
    }

    fn refresh_labels(&self) {
        let mods = self.mods.get();
        let shift = mods.shift.is_down();
        let third = mods.altgr.is_down();
        for (button, code) in self.letter_keys.borrow().iter() {
            let shown = levels(&button.display(), *code)
                .and_then(|l| pick_level(&l, shift, mods.caps, third))
                .and_then(key_face);
            button.set_label(&shown.map(|c| c.to_string()).unwrap_or_default());
            button.set_sensitive(shown.is_some());
        }
        for (button, code) in self.mod_buttons.borrow().iter() {
            button.remove_css_class("latched");
            button.remove_css_class("locked");
            match mods.slot(*code).unwrap_or_default() {
                ModState::Off => {}
                ModState::Latched => button.add_css_class("latched"),
                ModState::Locked => button.add_css_class("locked"),
            }
        }
        if let Some(caps_btn) = self.caps_button.borrow().as_ref() {
            if mods.caps {
                caps_btn.add_css_class("locked");
            } else {
                caps_btn.remove_css_class("locked");
            }
        }
    }
}

fn levels(display: &gdk::Display, code: u32) -> Option<Levels> {
    let mut found: Levels = [None; 4];
    for (at, key) in display.map_keycode(code + 8)? {
        if at.group() == 0 {
            if let Some(slot) = found.get_mut(at.level() as usize) {
                *slot = Some(key);
            }
        }
    }
    Some(found)
}

fn pick_level(levels: &Levels, shift: bool, caps: bool, third: bool) -> Option<gdk::Key> {
    let is_letter = levels[0].and_then(|k| k.to_unicode()).is_some_and(char::is_alphabetic);
    let upper = shift != (caps && is_letter);
    levels[usize::from(upper) + if third { 2 } else { 0 }]
}

fn key_face(key: gdk::Key) -> Option<char> {
    let dead = match key {
        gdk::Key::dead_acute => Some('´'),
        gdk::Key::dead_grave => Some('`'),
        gdk::Key::dead_circumflex => Some('^'),
        gdk::Key::dead_tilde => Some('~'),
        gdk::Key::dead_diaeresis => Some('¨'),
        gdk::Key::dead_abovering => Some('°'),
        gdk::Key::dead_cedilla => Some('¸'),
        gdk::Key::dead_caron => Some('ˇ'),
        _ => None,
    };
    dead.or_else(|| key.to_unicode()).filter(|c| !c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_cycle_latched_locked_off_and_release_latched_only() {
        let mut m = Modifiers::default();
        assert_eq!(m.toggle(EVDEV_LSHIFT), Some(true));
        assert_eq!(m.shift, ModState::Latched);
        // Doble clic: bloqueado sin volver a pulsar físicamente.
        assert_eq!(m.toggle(EVDEV_RSHIFT), None);
        assert_eq!(m.shift, ModState::Locked);

        assert_eq!(m.toggle(EVDEV_SUPER), Some(true));
        assert_eq!(m.super_key, ModState::Latched);

        // Una tecla normal suelta Super (Latched), pero mantiene Shift (Locked).
        assert_eq!(m.release_latched(), vec![EVDEV_SUPER]);
        assert_eq!(m.super_key, ModState::Off);
        assert_eq!(m.shift, ModState::Locked);

        // Al ocultar el teclado se sueltan también los bloqueados.
        assert_eq!(m.release_all(), vec![EVDEV_LSHIFT]);
        assert_eq!(m.shift, ModState::Off);
    }

    #[test]
    fn caps_lock_affects_only_letters() {
        let letter = [Some(gdk::Key::a), Some(gdk::Key::A), None, None];
        let digit = [Some(gdk::Key::_1), Some(gdk::Key::exclam), None, None];
        assert_eq!(pick_level(&letter, false, true, false), Some(gdk::Key::A));
        assert_eq!(pick_level(&digit, false, true, false), Some(gdk::Key::_1));
        assert_eq!(pick_level(&letter, true, true, false), Some(gdk::Key::a));
    }
}
