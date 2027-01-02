//! Teclado de accesibilidad en pantalla dentro de la sesión (`malus-de-shell`).
//!
//! - Construcción bajo demanda (cero RAM en reposo cuando está oculto).
//! - Capa flotante `Layer::Overlay` con `KeyboardMode::None` para no robar nunca el foco de teclado.
//! - Fondo **Liquid Glass** (refracción + esmerilado + sombra + forma squircle real del compositor
//!   vía `SetOnScreenKeyboardGlass`, con respaldo squircle en Cairo si «Reducir transparencia» está
//!   activo), sin bordes cuadrados.
//! - Teclas esculpidas con forma **squircle** real (`shape::squircle`) y profundidad táctil (bisel
//!   superior, degradado sólido, grosor inferior y hundimiento físico al pulsar).
//! - Se puede arrastrar libremente a cualquier posición de la pantalla (con efecto de gelatina GPU
//!   del compositor al moverlo).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{
    cairo, gdk, gio, Align, Application, Box as GtkBox, Button, DrawingArea, GestureDrag, Image,
    Label, Orientation, Overlay, StateFlags, Window,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::accessibility::AccessibilityConfig;
use malus_de_common::config::{
    is_dark_mode_active, load_reduce_transparency, DisplaysConfig, TOP_BAR_HEIGHT,
};
use malus_de_common::ipc::{
    send_ipc_message, GlassMaterial, GlassRegion, IpcMessage, NotificationBannerGlass,
};
use malus_de_ui::surface::{self, Round};
use malus_de_ui::tokens::{accent, radius, Rgba};
use malus_de_ui::{bubble, glass, monitors, paint, shape};

/// Filas de teclas alfanuméricas (códigos evdev).
const ROWS: [&[u32]; 4] = [
    &[41, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
    &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27],
    &[30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 43],
    &[86, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53],
];

const KEY_H: i32 = 38;
const KEY_W: i32 = 38;
const KEY_RADIUS: f64 = 10.5;
const MARGIN: i32 = 10;
const LIFT: f64 = 4.0;
const FADE: f64 = 0.14;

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
    background: none;
    box-shadow: none;
    color: rgba(14, 16, 22, 0.94);
}
window.malus-osk-window.dark {
    color: rgba(255, 255, 255, 0.95);
}
.malus-osk-grip {
    min-width: 40px;
    min-height: 4px;
    border-radius: 2px;
    background: alpha(currentColor, 0.24);
}
label.malus-osk-title {
    font-size: 12px;
    font-weight: 600;
    color: alpha(currentColor, 0.68);
}
button.malus-osk-corner {
    min-width: 22px;
    min-height: 22px;
    padding: 0;
    background: none;
    box-shadow: none;
    border: none;
    border-radius: 0;
}
button.malus-osk-key {
    min-width: 0;
    min-height: 38px;
    padding: 0 4px 2px 4px;
    background: none;
    border: none;
    box-shadow: none;
    border-radius: 0;
    font-size: 14px;
    font-weight: 500;
    color: rgba(14, 16, 22, 0.95);
}
window.malus-osk-window.dark button.malus-osk-key {
    color: rgba(255, 255, 255, 0.96);
}
button.malus-osk-key.fn {
    font-size: 13px;
}
button.malus-osk-key:active {
    padding: 2px 4px 0 4px;
}
button.malus-osk-key.latched {
    color: #004ec2;
    font-weight: 600;
}
window.malus-osk-window.dark button.malus-osk-key.latched {
    color: #ffffff;
    font-weight: 600;
}
button.malus-osk-key.locked,
window.malus-osk-window.dark button.malus-osk-key.locked {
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

    fn toggle(&mut self, code: u32) -> Option<bool> {
        let slot = self.slot_mut(code)?;
        let was_down = slot.is_down();
        *slot = slot.next();
        let now_down = slot.is_down();
        (was_down != now_down).then_some(now_down)
    }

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
    back: DrawingArea,
    monitor: RefCell<Option<gdk::Monitor>>,
    at: Cell<Option<(i32, i32)>>,
    open: Cell<bool>,
    shown: Cell<f64>,
    fading: Cell<bool>,
    grab: Cell<Option<(f64, f64)>>,
    pointer: RefCell<Option<(String, f64, f64)>>,
    glass_ready: Cell<bool>,
    sent: RefCell<Option<NotificationBannerGlass>>,
    mods: Cell<Modifiers>,
    letter_keys: RefCell<Vec<(Button, u32)>>,
    mod_buttons: RefCell<Vec<(Button, DrawingArea, u32)>>,
    caps_button: RefCell<Option<(Button, DrawingArea)>>,
    key_caps: RefCell<Vec<DrawingArea>>,
}

thread_local! {
    static APP_REF: RefCell<Option<Application>> = const { RefCell::new(None) };
    static OSK_UI: RefCell<Option<Rc<KeyboardUi>>> = const { RefCell::new(None) };
    static GLASS_READY: Cell<bool> = const { Cell::new(false) };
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
            ui.show();
        }
    } else {
        OSK_UI.with(|cell| {
            if let Some(ui) = cell.borrow().as_ref() {
                ui.hide();
            }
        });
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

/// Recibe la posición global del puntero mientras el usuario arrastra el teclado.
pub fn follow_pointer(output: String, x: f64, y: f64) {
    OSK_UI.with(|cell| {
        if let Some(ui) = cell.borrow().as_ref() {
            ui.follow(output, x, y);
        }
    });
}

/// Avisa si los shaders de cristal líquido del compositor están disponibles.
pub fn set_glass_ready(ready: bool) {
    GLASS_READY.set(ready);
    OSK_UI.with(|cell| {
        if let Some(ui) = cell.borrow().as_ref() {
            if ui.glass_ready.replace(ready) != ready {
                ui.back.queue_draw();
            }
        }
    });
}

/// Reacciona al cambio de tema claro/oscuro o transparencia.
pub fn notify_theme_changed() {
    OSK_UI.with(|cell| {
        if let Some(ui) = cell.borrow().as_ref() {
            ui.refresh_theme();
            ui.window.queue_draw();
            ui.back.queue_draw();
            for cap in ui.key_caps.borrow().iter() {
                cap.queue_draw();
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
    window.connect_close_request(|_| glib::Propagation::Stop);

    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_namespace("malus-onscreen-keyboard");
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
    }

    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .margin_top(10)
        .margin_bottom(14)
        .margin_start(14)
        .margin_end(14)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_bottom(4)
        .build();
    header.set_cursor_from_name(Some("grab"));

    let close_icon = Image::builder()
        .icon_name("window-close-symbolic")
        .pixel_size(12)
        .build();
    let close_btn = Button::builder()
        .child(&close_icon)
        .tooltip_text("Ocultar teclado en pantalla")
        .has_frame(false)
        .can_focus(false)
        .focusable(false)
        .css_classes(["malus-osk-corner"])
        .build();
    let close_wrap = surface::round(&close_btn, 22, Round::Subtle);

    let grip = GtkBox::builder()
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(true)
        .css_classes(["malus-osk-grip"])
        .build();
    let title = Label::builder()
        .label("Teclado en pantalla")
        .halign(Align::End)
        .css_classes(["malus-osk-title"])
        .build();
    header.append(&close_wrap);
    header.append(&grip);
    header.append(&title);
    body.append(&header);

    let back = DrawingArea::builder().can_target(false).build();
    let root = Overlay::builder().child(&back).build();
    root.add_overlay(&body);
    root.set_measure_overlay(&body, true);
    window.set_child(Some(&root));

    let ui = Rc::new(KeyboardUi {
        window: window.clone(),
        back: back.clone(),
        monitor: RefCell::default(),
        at: Cell::new(None),
        open: Cell::new(false),
        shown: Cell::new(0.0),
        fading: Cell::new(false),
        grab: Cell::new(None),
        pointer: RefCell::default(),
        glass_ready: Cell::new(GLASS_READY.get()),
        sent: RefCell::default(),
        mods: Cell::new(Modifiers::default()),
        letter_keys: RefCell::new(Vec::new()),
        mod_buttons: RefCell::new(Vec::new()),
        caps_button: RefCell::new(None),
        key_caps: RefCell::new(Vec::new()),
    });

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
        let row = GtkBox::builder().spacing(6).build();
        match row_idx {
            0 => row.append(&ui.action_key("Esc", EVDEV_ESC, 46)),
            1 => row.append(&ui.action_key("⇥", EVDEV_TAB, 54)),
            2 => {
                let (wrap, btn, cap) = ui.caps_key();
                *ui.caps_button.borrow_mut() = Some((btn, cap));
                row.append(&wrap);
            }
            3 => row.append(&ui.modifier_key("⇧", EVDEV_LSHIFT, 62)),
            _ => {}
        }
        for &code in *codes {
            let (wrap, btn, cap) = make_squircle_key("", KEY_W, false);
            let u = ui.clone();
            btn.connect_clicked(move |_| u.press_regular_key(code));
            row.append(&wrap);
            ui.letter_keys.borrow_mut().push((btn, code));
            ui.key_caps.borrow_mut().push(cap);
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
        body.append(&row);
    }

    // Fila inferior: modificadores, espacio, AltGr y flechas.
    let bottom = GtkBox::builder().spacing(6).build();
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
    body.append(&bottom);

    ui.connect_interactions(&root);
    ui.refresh_theme();
    ui.refresh_labels();
    ui
}

/// Construye una tecla con cápsula **squircle** real y profundidad 3D esculpida en Cairo.
fn make_squircle_key(label: &str, width: i32, is_fn: bool) -> (Overlay, Button, DrawingArea) {
    let classes: &[&str] = if is_fn { &["malus-osk-key", "fn"] } else { &["malus-osk-key"] };
    let btn = Button::builder()
        .label(label)
        .width_request(width)
        .height_request(KEY_H)
        .has_frame(false)
        .can_focus(false)
        .focusable(false)
        .css_classes(classes)
        .build();

    let cap = DrawingArea::builder().can_target(false).build();
    let btn_ref = btn.downgrade();
    cap.set_draw_func(move |area, cr, w, h| {
        let Some(b) = btn_ref.upgrade() else { return };
        paint_squircle_keycap(area, cr, f64::from(w), f64::from(h), &b, is_fn);
    });

    let cap_ref = cap.downgrade();
    btn.connect_state_flags_changed(move |_, _| {
        if let Some(c) = cap_ref.upgrade() {
            c.queue_draw();
        }
    });

    let wrap = Overlay::builder().child(&cap).build();
    wrap.add_overlay(&btn);
    wrap.set_measure_overlay(&btn, true);
    (wrap, btn, cap)
}

/// Pinta una tecla física squircle con grosor inferior, degradado sólido, bisel superior y estado.
fn paint_squircle_keycap(
    area: &DrawingArea,
    cr: &cairo::Context,
    w: f64,
    h: f64,
    btn: &Button,
    is_fn: bool,
) {
    if w < 4.0 || h < 4.0 {
        return;
    }
    let dark = glass::widget_is_dark(area);
    let flags = btn.state_flags();
    let pressed = flags.contains(StateFlags::ACTIVE);
    let hovered = flags.contains(StateFlags::PRELIGHT);
    let insensitive = flags.contains(StateFlags::INSENSITIVE);
    let locked = btn.has_css_class("locked");
    let latched = btn.has_css_class("latched");

    let alpha_scale = if insensitive { 0.45 } else { 1.0 };
    let r = KEY_RADIUS.min(w * 0.42).min(h * 0.42);
    let lip = 2.4;
    let body_h = (h - lip).max(4.0);
    let top_y = if pressed { 1.8 } else { 0.0 };

    // 1. Base / grosor inferior sólido (sensación de profundidad física de la tecla).
    if !pressed {
        shape::squircle(cr, 0.5, lip, w - 1.0, body_h, r);
        let base_shadow = if locked {
            let a = accent();
            Rgba::new(a.r * 0.55, a.g * 0.55, a.b * 0.55, 0.92 * alpha_scale)
        } else if dark {
            Rgba::new(0.03, 0.04, 0.06, 0.72 * alpha_scale)
        } else {
            Rgba::new(0.18, 0.21, 0.28, 0.36 * alpha_scale)
        };
        shape::fill(cr, base_shadow);
    }

    // 2. Cuerpo esculpido con degradado vertical sólido.
    shape::squircle(cr, 0.5, top_y, w - 1.0, body_h, r);
    let grad = cairo::LinearGradient::new(0.0, top_y, 0.0, top_y + body_h);
    let (top_col, bot_col) = if locked {
        let a = accent();
        let boost = if hovered { 0.08 } else { 0.0 };
        (
            Rgba::new((a.r + 0.08 + boost).min(1.0), (a.g + 0.08 + boost).min(1.0), (a.b + 0.08 + boost).min(1.0), 0.98),
            Rgba::new(a.r * 0.86, a.g * 0.86, a.b * 0.86, 0.98),
        )
    } else if latched {
        let a = accent();
        if dark {
            (
                Rgba::new(a.r * 0.55 + 0.14, a.g * 0.55 + 0.14, a.b * 0.55 + 0.18, 0.92),
                Rgba::new(a.r * 0.42 + 0.08, a.g * 0.42 + 0.08, a.b * 0.42 + 0.12, 0.94),
            )
        } else {
            (
                Rgba::new(0.84 + a.r * 0.12, 0.90 + a.g * 0.08, 0.98, 0.96),
                Rgba::new(0.74 + a.r * 0.14, 0.83 + a.g * 0.10, 0.96, 0.96),
            )
        }
    } else if dark {
        let (t_rgb, b_rgb) = if is_fn {
            ((0.25, 0.27, 0.31), (0.19, 0.20, 0.24))
        } else {
            ((0.33, 0.35, 0.40), (0.24, 0.26, 0.30))
        };
        let delta: f64 = if pressed { -0.04 } else if hovered { 0.06 } else { 0.0 };
        (
            Rgba::new((t_rgb.0 + delta).clamp(0.0, 1.0), (t_rgb.1 + delta).clamp(0.0, 1.0), (t_rgb.2 + delta).clamp(0.0, 1.0), 0.94 * alpha_scale),
            Rgba::new((b_rgb.0 + delta).clamp(0.0, 1.0), (b_rgb.1 + delta).clamp(0.0, 1.0), (b_rgb.2 + delta).clamp(0.0, 1.0), 0.95 * alpha_scale),
        )
    } else {
        let (t_rgb, b_rgb) = if is_fn {
            ((0.91, 0.92, 0.95), (0.83, 0.85, 0.89))
        } else {
            ((0.99, 0.99, 1.00), (0.91, 0.93, 0.96))
        };
        let delta: f64 = if pressed { -0.06 } else if hovered { 0.03 } else { 0.0 };
        (
            Rgba::new((t_rgb.0 + delta).clamp(0.0, 1.0), (t_rgb.1 + delta).clamp(0.0, 1.0), (t_rgb.2 + delta).clamp(0.0, 1.0), 0.96 * alpha_scale),
            Rgba::new((b_rgb.0 + delta).clamp(0.0, 1.0), (b_rgb.1 + delta).clamp(0.0, 1.0), (b_rgb.2 + delta).clamp(0.0, 1.0), 0.96 * alpha_scale),
        )
    };
    grad.add_color_stop_rgba(0.0, top_col.r, top_col.g, top_col.b, top_col.a);
    grad.add_color_stop_rgba(1.0, bot_col.r, bot_col.g, bot_col.b, bot_col.a);
    let _ = cr.set_source(&grad);
    let _ = cr.fill();

    // 3. Bisel superior especular (luz en el canto superior de la tecla).
    let _ = cr.save();
    shape::squircle(cr, 0.5, top_y, w - 1.0, body_h, r);
    cr.clip();
    let rim_grad = cairo::LinearGradient::new(0.0, top_y, 0.0, top_y + 4.5);
    let spec_a = if locked {
        0.34
    } else if dark {
        0.22 * alpha_scale
    } else {
        0.85 * alpha_scale
    };
    rim_grad.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, spec_a);
    rim_grad.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
    let _ = cr.set_source(&rim_grad);
    cr.rectangle(0.0, top_y, w, 4.5);
    let _ = cr.fill();
    let _ = cr.restore();

    // 4. Contorno fino squircle para definición nítida sobre el cristal.
    let border = if locked {
        Rgba::new(1.0, 1.0, 1.0, 0.24)
    } else if latched {
        accent().with_alpha(if dark { 0.85 } else { 0.72 })
    } else if dark {
        Rgba::new(1.0, 1.0, 1.0, 0.14 * alpha_scale)
    } else {
        Rgba::new(0.0, 0.0, 0.0, 0.14 * alpha_scale)
    };
    shape::hairline(cr, 0.5, top_y, w - 1.0, body_h, r, border);

    // 5. Indicador táctil inferior en modificadores bloqueados.
    if locked {
        let bw = 12.0_f64.min(w * 0.35);
        let bh = 2.2;
        shape::squircle(cr, (w - bw) * 0.5, top_y + body_h - 4.8, bw, bh, bh * 0.5);
        shape::fill(cr, Rgba::new(1.0, 1.0, 1.0, 0.88));
    }
}

impl KeyboardUi {
    fn connect_interactions(self: &Rc<Self>, root: &Overlay) {
        let weak = Rc::downgrade(self);
        self.back.set_draw_func(move |area, cr, w, h| {
            if let Some(u) = weak.upgrade() {
                u.paint_back(area, cr, w, h);
            }
        });

        let weak = Rc::downgrade(self);
        self.back.connect_resize(move |_, _, _| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(u) = weak.upgrade() {
                    if let Some(at) = u.at.get() {
                        u.place(at);
                    }
                    u.sync_glass();
                }
            });
        });

        let weak = Rc::downgrade(self);
        self.window.connect_map(move |_| {
            if let Some(u) = weak.upgrade() {
                u.refresh_theme();
                u.refresh_labels();
                u.sync_glass();
            }
        });

        // Arrastre libre desde la cabecera o los huecos entre teclas (igual que `malus-shelf`).
        let mover = GestureDrag::new();
        let start: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
        let (from, area) = (start.clone(), root.downgrade());
        mover.connect_drag_begin(move |g, x, y| {
            let Some(root) = area.upgrade() else { return };
            let under = root.pick(x, y, gtk4::PickFlags::DEFAULT);
            let on_button = under.is_some_and(|w| {
                w.is::<Button>() || w.ancestor(Button::static_type()).is_some()
            });
            from.set((!on_button).then_some((x, y)));
            if on_button {
                g.set_state(gtk4::EventSequenceState::Denied);
            }
        });
        let (from, weak) = (start.clone(), Rc::downgrade(self));
        mover.connect_drag_update(move |g, dx, dy| {
            let Some(u) = weak.upgrade().filter(|u| u.grab.get().is_none()) else { return };
            let Some(grab) = from.get().filter(|_| dx.hypot(dy) >= LIFT) else { return };
            g.set_state(gtk4::EventSequenceState::Claimed);
            u.grab.set(Some(grab));
            let _ = send_ipc_message(&IpcMessage::FollowPointerForShelf { on: true });
        });
        let weak = Rc::downgrade(self);
        mover.connect_drag_end(move |_, _, _| {
            start.set(None);
            if let Some(u) = weak.upgrade() {
                u.let_go();
            }
        });
        root.add_controller(mover);
    }

    fn size(&self) -> (i32, i32) {
        let (w, h) = (self.back.width(), self.back.height());
        if w > 1 && self.window.is_visible() {
            return (w, h);
        }
        let Some(child) = self.window.child() else { return (680, 250) };
        let (_, natural) = child.preferred_size();
        (natural.width().max(1), natural.height().max(1))
    }

    fn set_monitor(&self, monitor: gdk::Monitor) {
        if self.monitor.borrow().as_ref() == Some(&monitor) {
            return;
        }
        monitors::disconnect_layer_shell_invalidate(&monitor);
        if gtk4_layer_shell::is_supported() {
            self.window.set_monitor(&monitor);
        }
        *self.monitor.borrow_mut() = Some(monitor);
    }

    fn place(&self, at: (i32, i32)) {
        let Some(geo) = self.monitor.borrow().as_ref().map(gdk::Monitor::geometry) else { return };
        let (w, h) = self.size();
        let clamped = clamp(at, (w, h), (geo.width(), geo.height()));
        self.at.set(Some(clamped));
        if gtk4_layer_shell::is_supported() {
            self.window.set_margin(Edge::Left, clamped.0);
            self.window.set_margin(Edge::Top, clamped.1);
        }
    }

    fn show(self: &Rc<Self>) {
        if self.monitor.borrow().is_none() {
            if let Some(m) = on_output(None) {
                self.set_monitor(m);
            }
        }
        let target = self.at.get().unwrap_or_else(|| {
            let (w, h) = self.size();
            let geo = self
                .monitor
                .borrow()
                .as_ref()
                .map(gdk::Monitor::geometry)
                .unwrap_or_else(|| gdk::Rectangle::new(0, 0, 1280, 800));
            ((geo.width() - w) / 2, geo.height() - h - 92)
        });
        self.refresh_theme();
        self.refresh_labels();
        self.open.set(true);
        self.place(target);
        if !self.window.is_visible() {
            self.window.set_opacity(0.0);
            self.window.present();
        }
        self.fade();
    }

    fn hide(self: &Rc<Self>) {
        self.release_all_modifiers();
        self.let_go();
        self.open.set(false);
        self.fade();
    }

    fn follow(&self, output: String, x: f64, y: f64) {
        let Some(grab) = self.grab.get() else { return };
        let here = self
            .monitor
            .borrow()
            .as_ref()
            .and_then(|m| m.connector())
            .is_some_and(|c| c == output);
        *self.pointer.borrow_mut() = Some((output, x, y));
        if here {
            self.place(((x - grab.0).round() as i32, (y - grab.1).round() as i32));
        }
    }

    fn let_go(&self) {
        let Some(grab) = self.grab.take() else { return };
        let _ = send_ipc_message(&IpcMessage::FollowPointerForShelf { on: false });
        if let Some((output, x, y)) = self.pointer.take() {
            if let Some(monitor) = on_output(Some(&output)) {
                self.set_monitor(monitor);
                self.place(((x - grab.0).round() as i32, (y - grab.1).round() as i32));
            }
        }
    }

    fn fade(self: &Rc<Self>) {
        if self.fading.replace(true) {
            return;
        }
        let animated = self.window.settings().is_gtk_enable_animations();
        let last = Cell::new(None);
        let weak = Rc::downgrade(self);
        self.window.add_tick_callback(move |window, clock| {
            let Some(u) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            let dt = last
                .replace(Some(now))
                .map_or(0.008, |at: i64| ((now - at) as f64 / 1e6).clamp(0.0, 0.05));
            let goal = f64::from(u8::from(u.open.get()));
            let step = if animated { dt / FADE } else { 1.0 };
            let shown = if goal > u.shown.get() {
                (u.shown.get() + step).min(goal)
            } else {
                (u.shown.get() - step).max(goal)
            };
            u.shown.set(shown);
            window.set_opacity(shown);
            u.sync_glass();
            if shown != goal {
                return glib::ControlFlow::Continue;
            }
            u.fading.set(false);
            if goal == 0.0 {
                window.set_visible(false);
                u.sync_glass();
                gtk4::prelude::WidgetExt::unrealize(window);
                malus_de_common::memory::release_free_heap();
            }
            glib::ControlFlow::Break
        });
    }

    fn has_glass(&self) -> bool {
        self.glass_ready.get() && !load_reduce_transparency()
    }

    fn sync_glass(&self) {
        let (width, height) = (self.back.width(), self.back.height());
        let visible = self.window.is_visible() && width > 4;
        let glass = visible
            .then(|| bubble::wayland_surface_id(&self.window))
            .flatten()
            .map(|surface| NotificationBannerGlass {
                surface,
                regions: vec![GlassRegion {
                    x: 0,
                    y: 0,
                    width,
                    height,
                    radius: radius::PANEL as f32,
                    fade: (1.0 - self.window.opacity()) as f32,
                    material: GlassMaterial::Card,
                    ..Default::default()
                }],
            });
        if *self.sent.borrow() != glass
            && send_ipc_message(&IpcMessage::SetOnScreenKeyboardGlass {
                glass: glass.clone(),
            })
            .is_ok()
        {
            *self.sent.borrow_mut() = glass;
        }
    }

    fn paint_back(&self, area: &DrawingArea, cr: &cairo::Context, w: i32, h: i32) {
        self.sync_glass();
        if !self.has_glass() {
            let (w, h, r) = (f64::from(w), f64::from(h), radius::PANEL);
            let dark = glass::widget_is_dark(area);
            shape::squircle(cr, 0.0, 0.0, w, h, r);
            shape::fill(
                cr,
                if dark {
                    Rgba::hex(0x222329).with_alpha(0.96)
                } else {
                    Rgba::hex(0xebedf2).with_alpha(0.96)
                },
            );
            shape::hairline(cr, 0.0, 0.0, w, h, r, paint::foreground(area).with_alpha(0.14));
        }
    }

    fn action_key(self: &Rc<Self>, label: &str, code: u32, width: i32) -> Overlay {
        let (wrap, btn, cap) = make_squircle_key(label, width, code != EVDEV_SPACE);
        let u = self.clone();
        btn.connect_clicked(move |_| u.press_regular_key(code));
        self.key_caps.borrow_mut().push(cap);
        wrap
    }

    fn modifier_key(self: &Rc<Self>, label: &str, code: u32, width: i32) -> Overlay {
        let (wrap, btn, cap) = make_squircle_key(label, width, true);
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
        self.mod_buttons.borrow_mut().push((btn, cap.clone(), code));
        self.key_caps.borrow_mut().push(cap);
        wrap
    }

    fn caps_key(self: &Rc<Self>) -> (Overlay, Button, DrawingArea) {
        let (wrap, btn, cap) = make_squircle_key("⇪", 56, true);
        let u = self.clone();
        btn.connect_clicked(move |_| {
            tap_key(EVDEV_CAPS);
            let mut mods = u.mods.get();
            mods.caps = !mods.caps;
            u.mods.set(mods);
            u.refresh_labels();
        });
        self.key_caps.borrow_mut().push(cap.clone());
        (wrap, btn, cap)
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
        if is_dark_mode_active() {
            self.window.add_css_class("dark");
        } else {
            self.window.remove_css_class("dark");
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
        for (button, cap, code) in self.mod_buttons.borrow().iter() {
            button.remove_css_class("latched");
            button.remove_css_class("locked");
            match mods.slot(*code).unwrap_or_default() {
                ModState::Off => {}
                ModState::Latched => button.add_css_class("latched"),
                ModState::Locked => button.add_css_class("locked"),
            }
            cap.queue_draw();
        }
        if let Some((caps_btn, cap)) = self.caps_button.borrow().as_ref() {
            if mods.caps {
                caps_btn.add_css_class("locked");
            } else {
                caps_btn.remove_css_class("locked");
            }
            cap.queue_draw();
        }
    }
}

fn on_output(output: Option<&str>) -> Option<gdk::Monitor> {
    let all = monitors::all();
    let named = output.and_then(|o| all.iter().find(|m| m.connector().is_some_and(|c| c == o)).cloned());
    named.or_else(|| {
        let displays = DisplaysConfig::load();
        all.get(monitors::primary_index(&all, &displays)).cloned()
    })
}

fn clamp(at: (i32, i32), (w, h): (i32, i32), (screen_w, screen_h): (i32, i32)) -> (i32, i32) {
    let top = TOP_BAR_HEIGHT + MARGIN;
    (
        at.0.min(screen_w - w - MARGIN).max(MARGIN),
        at.1.min(screen_h - h - MARGIN).max(top),
    )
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
        assert_eq!(m.toggle(EVDEV_RSHIFT), None);
        assert_eq!(m.shift, ModState::Locked);

        assert_eq!(m.toggle(EVDEV_SUPER), Some(true));
        assert_eq!(m.super_key, ModState::Latched);

        assert_eq!(m.release_latched(), vec![EVDEV_SUPER]);
        assert_eq!(m.super_key, ModState::Off);
        assert_eq!(m.shift, ModState::Locked);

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

    #[test]
    fn clamp_keeps_keyboard_inside_screen_below_top_bar() {
        let size = (680, 250);
        let screen = (1280, 800);
        assert_eq!(clamp((-50, 0), size, screen), (MARGIN, TOP_BAR_HEIGHT + MARGIN));
        assert_eq!(clamp((900, 700), size, screen), (1280 - 680 - MARGIN, 800 - 250 - MARGIN));
        assert_eq!(clamp((300, 400), size, screen), (300, 400));
    }
}
