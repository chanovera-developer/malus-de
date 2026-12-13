use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, DrawingArea, DropDown, Entry, Image, Label,
    MenuButton, Orientation, Overlay, PasswordEntry, PolicyType, Popover, ScrolledWindow, Spinner,
    StateFlags, StringList,
};
use malus_de_common::i18n::{t, tf};
use malus_de_common::mac_switch::MacSwitch as Switch;

/// Con superelipse n=4.2, r=19.0 px iguala la profundidad visual de esquina (~2.9 px) de `border-radius: 10px` en el sidebar.
pub(crate) const WIFI_CARD_SQUIRCLE_RADIUS: f64 = 19.0;
const WIFI_BUTTON_SQUIRCLE_RADIUS: f64 = 11.5;
pub(crate) const WIFI_BADGE_SQUIRCLE_RADIUS: f64 = 15.0;
const WIFI_MENU_ITEM_SQUIRCLE_RADIUS: f64 = 14.0;

/// Dibuja una insignia cuadrada-squircle azul estilo macOS con el glifo centrado.
pub(crate) fn make_squircle_badge(
    size: i32,
    icon_name: &str,
    icon_px: i32,
    radius: f64,
) -> Overlay {
    // Colores muestreados exactamente de macOS: (66, 144, 249) -> (60, 132, 242)
    make_squircle_colored_badge(
        size,
        icon_name,
        icon_px,
        radius,
        (0.259, 0.565, 0.976),
        (0.235, 0.518, 0.949),
    )
}

/// Dibuja una insignia cuadrada-squircle estilo macOS con gradiente vertical configurable.
pub(crate) fn make_squircle_colored_badge(
    size: i32,
    icon_name: &str,
    icon_px: i32,
    radius: f64,
    top_rgb: (f64, f64, f64),
    bot_rgb: (f64, f64, f64),
) -> Overlay {
    let overlay = Overlay::builder()
        .width_request(size)
        .height_request(size)
        .halign(Align::Center)
        .valign(Align::Start)
        .build();

    let bg = DrawingArea::new();
    bg.set_content_width(size);
    bg.set_content_height(size);
    bg.set_can_target(false);
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, height);
        grad.add_color_stop_rgba(0.0, top_rgb.0, top_rgb.1, top_rgb.2, 1.0);
        grad.add_color_stop_rgba(1.0, bot_rgb.0, bot_rgb.1, bot_rgb.2, 1.0);

        let _ = cr.save();
        cr.translate(0.5, 0.5);
        crate::squircle_path(cr, width - 1.0, height - 1.0, radius);
        let _ = cr.set_source(&grad);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    });

    let icon = Image::builder()
        .icon_name(icon_name)
        .pixel_size(icon_px)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["wifi-badge-glyph"])
        .build();

    overlay.set_child(Some(&bg));
    overlay.add_overlay(&icon);
    overlay
}

/// Dibuja la insignia cuadrada-squircle azul de Wi-Fi estilo macOS con el glifo centrado.
fn make_squircle_wifi_badge(size: i32, icon_px: i32, radius: f64) -> Overlay {
    make_squircle_badge(size, "network-wireless-symbolic", icon_px, radius)
}

/// Envuelve un contenedor tipo tarjeta con fondo gris claro y borde Squircle en Cairo.
/// El radio por defecto es 10.0px (idéntico al radio de las secciones y filas de la barra lateral).
pub(crate) fn wrap_squircle_card(inner: &GtkBox, radius: f64) -> Overlay {
    let overlay = Overlay::builder()
        .hexpand(true)
        .vexpand(false)
        .valign(Align::Start)
        .build();
    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(false);
    bg.set_valign(Align::Fill);
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let dark = libadwaita::StyleManager::default().is_dark();
        let tint_content = malus_de_common::config::load_tint_content_pane();
        let _ = cr.save();
        cr.translate(0.5, 0.5);
        crate::squircle_path(cr, width - 1.0, height - 1.0, radius);
        if tint_content {
            let (r, g, b) = crate::accent_color();
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.042);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.025);
            }
            let _ = cr.fill_preserve();
            cr.set_source_rgba(r, g, b, if dark { 0.088 } else { 0.072 });
            let _ = cr.fill_preserve();
            cr.set_line_width(1.0);
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.070);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.055);
            }
            let _ = cr.stroke_preserve();
            cr.set_source_rgba(r, g, b, if dark { 0.19 } else { 0.155 });
            let _ = cr.stroke();
        } else {
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.055);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.036);
            }
            let _ = cr.fill_preserve();
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.095);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.075);
            }
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    });
    crate::register_accent_draw_area(&bg);

    let bg_weak = bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(area) = bg_weak.upgrade() {
            area.queue_draw();
        }
    });

    inner.set_vexpand(false);
    inner.set_valign(Align::Start);
    overlay.set_child(Some(&bg));
    overlay.add_overlay(inner);
    overlay.set_measure_overlay(inner, true);
    overlay
}

/// Crea un botón estilo macOS compacto y ajustado al texto con forma cápsula/squircle.
pub(crate) fn make_squircle_button(
    label: &str,
    primary: bool,
    tooltip: Option<&str>,
) -> (Overlay, Button) {
    let btn = Button::builder()
        .label(label)
        .has_frame(false)
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes([if primary {
            "wifi-squircle-btn-primary"
        } else {
            "wifi-squircle-btn"
        }])
        .build();
    if let Some(tip) = tooltip {
        btn.set_tooltip_text(Some(tip));
    }

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    crate::register_accent_draw_area(&bg);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let flags = btn_weak
            .upgrade()
            .map(|b| b.state_flags())
            .unwrap_or(StateFlags::empty());
        let hovered = flags.contains(StateFlags::PRELIGHT);
        let active = flags.contains(StateFlags::ACTIVE);
        let insensitive = flags.contains(StateFlags::INSENSITIVE);
        let dark = libadwaita::StyleManager::default().is_dark();

        let _ = cr.save();
        cr.translate(0.5, 0.5);
        let pill_r = ((height - 1.0) * 0.48).max(WIFI_BUTTON_SQUIRCLE_RADIUS);
        crate::squircle_path(cr, width - 1.0, height - 1.0, pill_r);
        if primary {
            let alpha = if insensitive { 0.45 } else { 1.0 };
            let (r, g, b) = crate::accent_color();
            if active {
                cr.set_source_rgba(r * 0.8, g * 0.8, b * 0.8, alpha);
            } else if hovered {
                cr.set_source_rgba(
                    r + (1.0 - r) * 0.08,
                    g + (1.0 - g) * 0.08,
                    b + (1.0 - b) * 0.08,
                    alpha,
                );
            } else {
                cr.set_source_rgba(r, g, b, alpha);
            }
            let _ = cr.fill_preserve();
            cr.set_source_rgba(r * 0.75, g * 0.75, b * 0.75, 0.25 * alpha);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        } else {
            if dark {
                if active {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                } else if hovered {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
                }
            } else if active {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
            } else if hovered {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.11);
            } else {
                // macOS usa gris translúcido rgba(0,0,0,0.075):
                // En fondo blanco (255) genera exactamente (236, 236, 236) [#ECECEC]
                // En fondo de tarjeta (247) genera exactamente (228, 228, 228) [#E4E4E4]
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.075);
            }
            let _ = cr.fill_preserve();
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
            } else if active || hovered {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.09);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.065);
            }
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let bg_theme = bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(area) = bg_theme.upgrade() {
            area.queue_draw();
        }
    });

    let overlay = Overlay::builder()
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&btn);
    overlay.set_measure_overlay(&btn, true);
    (overlay, btn)
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum RoundControlStyle {
    /// Botón redondo sólido estilo macOS (ej. botón '?' con relleno gris #ECECEC / rgba(0,0,0,0.075))
    SolidButton,
    /// Botón circular con contorno (ej. botón '⋯' de fila en macOS: borde circular sutil y fondo al pasar el cursor)
    CircleOutline,
    /// Botón con fondo transparente en reposo que se resalta solo al pasar el cursor (ej. botón '🔄' de refrescar)
    SubtleHover,
}

/// Envuelve botones compactos (`⋯`, `?`, recargar) con un Squircle redondo con los estilos muestreados de macOS.
pub(crate) fn wrap_squircle_round_control<W: gtk4::prelude::IsA<gtk4::Widget>>(
    widget: &W,
    size: i32,
    style: RoundControlStyle,
) -> Overlay {
    let w_ref = widget.as_ref();
    let overlay = Overlay::builder()
        .width_request(size)
        .height_request(size)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();

    let bg = DrawingArea::new();
    bg.set_content_width(size);
    bg.set_content_height(size);
    bg.set_can_target(false);

    let w_weak = w_ref.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let flags = w_weak
            .upgrade()
            .map(|x| x.state_flags())
            .unwrap_or(StateFlags::empty());
        let hovered = flags.contains(StateFlags::PRELIGHT);
        let active = flags.contains(StateFlags::ACTIVE);
        let dark = libadwaita::StyleManager::default().is_dark();
        let _ = cr.save();
        if matches!(
            style,
            RoundControlStyle::CircleOutline | RoundControlStyle::SolidButton
        ) {
            let cx = width * 0.5;
            let cy = height * 0.5;
            let circle_r = (width.min(height) - 1.0) * 0.5;
            cr.new_sub_path();
            cr.arc(cx, cy, circle_r, 0.0, std::f64::consts::TAU);
            cr.close_path();
        } else {
            cr.translate(0.5, 0.5);
            let radius = (width.min(height) - 1.0) * 0.48;
            crate::squircle_path(cr, width - 1.0, height - 1.0, radius);
        }

        match style {
            RoundControlStyle::SolidButton => {
                // Estilo botón '?' de macOS: fondo gris (236, 236, 236) idéntico a Avanzado...
                if dark {
                    if active {
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                    } else if hovered {
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
                    } else {
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
                    }
                } else if active {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
                } else if hovered {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.11);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.075);
                }
                let _ = cr.fill_preserve();
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
                } else if active || hovered {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.09);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.065);
                }
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            }
            RoundControlStyle::CircleOutline => {
                // Estilo botón '⋯' de macOS: contorno circular visible en reposo
                if hovered || active {
                    if dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, if active { 0.20 } else { 0.14 });
                    } else {
                        cr.set_source_rgba(0.0, 0.0, 0.0, if active { 0.14 } else { 0.08 });
                    }
                    let _ = cr.fill_preserve();
                }
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, if active { 0.30 } else { 0.22 });
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, if active { 0.26 } else { 0.18 });
                }
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            }
            RoundControlStyle::SubtleHover => {
                // Estilo botón '🔄': transparente en reposo, resaltado al interactuar
                if hovered || active {
                    if dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, if active { 0.20 } else { 0.14 });
                    } else {
                        cr.set_source_rgba(0.0, 0.0, 0.0, if active { 0.14 } else { 0.075 });
                    }
                    let _ = cr.fill_preserve();
                    if dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
                    } else {
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.09);
                    }
                    cr.set_line_width(1.0);
                    let _ = cr.stroke();
                }
            }
        }
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    w_ref.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let bg_theme = bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(area) = bg_theme.upgrade() {
            area.queue_draw();
        }
    });

    overlay.set_child(Some(&bg));
    overlay.add_overlay(w_ref);
    overlay.set_measure_overlay(w_ref, true);
    overlay
}
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiPreferences {
    pub ask_to_join: u32,
    pub ask_before_hotspot: u32,
}

impl Default for WifiPreferences {
    fn default() -> Self {
        Self {
            ask_to_join: 0,        // Notificar
            ask_before_hotspot: 0, // Preguntar al conectar
        }
    }
}

impl WifiPreferences {
    fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/wifi-settings.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = std::fs::write(path, raw);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWifiProfile {
    pub name: String,
    pub autoconnect: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedWifiAp {
    pub in_use: bool,
    pub ssid: String,
    pub bssid: String,
    pub mode: String,
    pub channel: String,
    pub freq: String,
    pub rate: String,
    pub signal: u8,
    pub security: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiDisplayNetwork {
    pub ssid: String,
    pub known: bool,
    pub connected: bool,
    pub autoconnect: bool,
    pub in_range: bool,
    pub signal: u8,
    pub security: String,
    pub bssid: String,
    pub channel: String,
    pub freq: String,
    pub rate: String,
}

impl WifiDisplayNetwork {
    pub fn is_secured(&self) -> bool {
        let s = self.security.trim();
        !s.is_empty() && s != "--"
    }
}

#[derive(Debug, Clone, Default)]
pub struct WifiInterfaceDetails {
    pub device: String,
    pub hwaddr: String,
    pub state: String,
    pub connection: String,
    pub ip4_addresses: Vec<String>,
    pub ip4_gateway: String,
    pub ip4_dns: Vec<String>,
    pub ip6_addresses: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct WifiSnapshot {
    pub radio_enabled: bool,
    pub interface_name: Option<String>,
    pub interface_state: String,
    pub active_connection: Option<String>,
    pub known_networks: Vec<WifiDisplayNetwork>,
    pub other_networks: Vec<WifiDisplayNetwork>,
    pub details: WifiInterfaceDetails,
    pub nm_available: bool,
}

pub fn create_wifi_pane(parent_window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let status_banner = Label::builder()
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .valign(Align::Start)
        .vexpand(false)
        .build();

    // =========================================================================
    // 1. Tarjeta Superior: Cabecera Wi-Fi + Red conectada actual
    // =========================================================================
    let top_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let header_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-header-section"])
        .build();

    let icon_badge = make_squircle_wifi_badge(34, 18, WIFI_BADGE_SQUIRCLE_RADIUS);

    let header_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();

    let wifi_title = Label::builder()
        .label(t("settings_wifi.title"))
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .build();

    let desc_lbl = Label::builder()
        .label(t("settings_wifi.description"))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .build();

    let get_details_link = Button::builder()
        .label(t("settings_wifi.get_details"))
        .css_classes(["wifi-link-btn"])
        .has_frame(false)
        .halign(Align::Start)
        .build();

    header_text.append(&wifi_title);
    header_text.append(&desc_lbl);
    header_text.append(&get_details_link);

    let wifi_switch = Switch::builder()
        .valign(Align::Start)
        .css_classes(["macos-switch"])
        .build();

    header_row.append(&icon_badge);
    header_row.append(&header_text);
    header_row.append(&*wifi_switch);
    top_card.append(&header_row);

    let top_sep = GtkBox::builder()
        .css_classes(["wifi-row-separator"])
        .build();
    top_card.append(&top_sep);

    // Fila de red conectada actual
    let active_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-active-section"])
        .build();

    let active_info_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .build();

    let active_ssid_lbl = Label::builder()
        .label(t("settings_wifi.searching_network"))
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .build();

    let status_line = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    let status_dot = Label::builder()
        .label("●")
        .css_classes(["wifi-status-dot-disconnected"])
        .build();
    let status_text = Label::builder()
        .label(t("settings_wifi.checking_status"))
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .build();
    status_line.append(&status_dot);
    status_line.append(&status_text);

    let security_warn_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .visible(false)
        .build();
    let warn_icon = Label::builder()
        .label("⚠")
        .css_classes(["wifi-warn-label"])
        .build();
    let warn_lbl = Label::builder()
        .label(t("settings_wifi.security_warning"))
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .build();
    security_warn_row.append(&warn_icon);
    security_warn_row.append(&warn_lbl);

    active_info_col.append(&active_ssid_lbl);
    active_info_col.append(&status_line);
    active_info_col.append(&security_warn_row);

    let active_right_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .valign(Align::Center)
        .build();

    let active_lock_icon = Image::builder()
        .icon_name("channel-secure-symbolic")
        .pixel_size(14)
        .visible(false)
        .build();
    let active_signal_icon = Image::builder()
        .icon_name("network-wireless-signal-excellent-symbolic")
        .pixel_size(15)
        .visible(false)
        .build();
    let (active_details_wrap, active_details_btn) =
        make_squircle_button(t("settings_wifi.details_button"), false, None);

    active_right_box.append(&active_lock_icon);
    active_right_box.append(&active_signal_icon);
    active_right_box.append(&active_details_wrap);

    active_row.append(&active_info_col);
    active_row.append(&active_right_box);
    top_card.append(&active_row);

    pane.append(&wrap_squircle_card(&top_card, WIFI_CARD_SQUIRCLE_RADIUS));
    pane.append(&status_banner);

    // =========================================================================
    // 2. Sección: Redes conocidas
    // =========================================================================
    let known_section_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Start)
        .vexpand(false)
        .build();
    let known_title = Label::builder()
        .label(t("settings_wifi.known_networks"))
        .css_classes(["wifi-section-title"])
        .xalign(0.0)
        .valign(Align::Start)
        .vexpand(false)
        .build();
    let known_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .valign(Align::Start)
        .vexpand(false)
        .build();
    known_section_box.append(&known_title);
    known_section_box.append(&wrap_squircle_card(&known_card, WIFI_CARD_SQUIRCLE_RADIUS));
    pane.append(&known_section_box);

    // =========================================================================
    // 3. Sección: Otras redes + Botón "Otra..."
    // =========================================================================
    let others_section_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Start)
        .vexpand(false)
        .build();
    let others_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .build();
    let others_title = Label::builder()
        .label(t("settings_wifi.other_networks"))
        .css_classes(["wifi-section-title"])
        .hexpand(true)
        .xalign(0.0)
        .valign(Align::Center)
        .build();
    let scan_spinner = Spinner::builder()
        .spinning(false)
        .visible(false)
        .valign(Align::Center)
        .build();
    let rescan_btn = Button::builder()
        .icon_name("view-refresh-symbolic")
        .css_classes(["wifi-more-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("settings_wifi.rescan_tooltip"))
        .build();
    let rescan_wrap = wrap_squircle_round_control(&rescan_btn, 24, RoundControlStyle::SubtleHover);
    others_hdr.append(&others_title);
    others_hdr.append(&scan_spinner);
    others_hdr.append(&rescan_wrap);

    let others_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .valign(Align::Start)
        .vexpand(false)
        .build();
    let other_join_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::End)
        .valign(Align::Start)
        .vexpand(false)
        .margin_top(2)
        .build();
    let (other_network_wrap, other_network_btn) = make_squircle_button(
        t("settings_wifi.other_button"),
        false,
        Some(t("settings_wifi.other_button_tooltip")),
    );
    other_join_row.append(&other_network_wrap);

    others_section_box.append(&others_hdr);
    others_section_box.append(&wrap_squircle_card(&others_card, WIFI_CARD_SQUIRCLE_RADIUS));
    others_section_box.append(&other_join_row);
    pane.append(&others_section_box);

    // =========================================================================
    // 4. Tarjeta Inferior: Preferencias de conexión y Hotspot + Avanzado / ?
    // =========================================================================
    let prefs = Rc::new(RefCell::new(WifiPreferences::load()));
    let prefs_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let ask_join_row = build_preference_dropdown_row(
        t("settings_wifi.ask_to_join_title"),
        t("settings_wifi.ask_to_join_sub"),
        &[t("settings_wifi.ask_join_notify"), t("settings_wifi.ask_to_join_title"), t("settings_wifi.ask_join_off")],
        prefs.borrow().ask_to_join,
    );
    let ask_join_dd = ask_join_row.1;
    let prefs_c1 = prefs.clone();
    ask_join_dd.connect_selected_notify(move |dd| {
        let mut p = prefs_c1.borrow_mut();
        p.ask_to_join = dd.selected();
        p.save();
    });

    let prefs_sep = GtkBox::builder()
        .css_classes(["wifi-row-separator"])
        .build();

    let ask_hotspot_row = build_preference_dropdown_row(
        t("settings_wifi.ask_hotspot_title"),
        t("settings_wifi.ask_hotspot_sub"),
        &[t("settings_wifi.ask_to_join_title"), t("settings_wifi.hotspot_auto"), t("settings_wifi.hotspot_never")],
        prefs.borrow().ask_before_hotspot,
    );
    let ask_hotspot_dd = ask_hotspot_row.1;
    let prefs_c2 = prefs.clone();
    ask_hotspot_dd.connect_selected_notify(move |dd| {
        let mut p = prefs_c2.borrow_mut();
        p.ask_before_hotspot = dd.selected();
        p.save();
    });

    prefs_card.append(&ask_join_row.0);
    prefs_card.append(&prefs_sep);
    prefs_card.append(&ask_hotspot_row.0);
    pane.append(&wrap_squircle_card(&prefs_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer_actions = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let (advanced_wrap, advanced_btn) = make_squircle_button(t("settings_wifi.advanced_button"), false, None);
    let (help_wrap, help_btn) = make_help_circle_button(t("settings_wifi.help_tooltip"));

    footer_actions.append(&advanced_wrap);
    footer_actions.append(&help_wrap);
    pane.append(&footer_actions);

    scrolled.set_child(Some(&pane));

    // =========================================================================
    // Estado compartido y refresco asíncrono vía nmcli
    // =========================================================================
    let latest_snapshot: Rc<RefCell<Option<WifiSnapshot>>> = Rc::new(RefCell::new(None));
    let is_syncing_switch = Rc::new(RefCell::new(false));
    let refresh_gen = Rc::new(Cell::new(0u64));
    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));

    let win_ref = parent_window.clone();
    let snap_ref = latest_snapshot.clone();
    let sync_sw_ref = is_syncing_switch.clone();
    let gen_ref = refresh_gen.clone();
    let sw_ref = wifi_switch.clone();
    let active_ssid_ref = active_ssid_lbl.clone();
    let status_dot_ref = status_dot.clone();
    let status_txt_ref = status_text.clone();
    let warn_row_ref = security_warn_row.clone();
    let warn_lbl_ref = warn_lbl.clone();
    let lock_ico_ref = active_lock_icon.clone();
    let sig_ico_ref = active_signal_icon.clone();
    let det_btn_ref = active_details_btn.clone();
    let known_sec_ref = known_section_box.clone();
    let known_card_ref = known_card.clone();
    let others_sec_ref = others_section_box.clone();
    let others_card_ref = others_card.clone();
    let spinner_ref = scan_spinner.clone();
    let banner_ref = status_banner.clone();
    let refresh_slot_inner = refresh_slot.clone();

    let run_refresh: Rc<dyn Fn(bool)> = Rc::new(move |rescan: bool| {
        let my_gen = gen_ref.get().wrapping_add(1);
        gen_ref.set(my_gen);

        if rescan {
            spinner_ref.set_visible(true);
            spinner_ref.set_spinning(true);
        }

        let (tx, rx) = async_channel::bounded::<(WifiSnapshot, bool)>(2);
        std::thread::spawn(move || {
            // Fase 1 inmediata (<50ms): muestra redes en caché sin esperar bloqueo de hardware
            let fast_snap = collect_wifi_snapshot(false);
            let want_rescan = rescan && fast_snap.nm_available && fast_snap.radio_enabled;
            let _ = tx.send_blocking((fast_snap, !want_rescan));
            // Fase 2 opcional: dispara rescan en vivo y devuelve resultados actualizados
            if want_rescan {
                let _ = run_nmcli(&["device", "wifi", "rescan"]);
                std::thread::sleep(std::time::Duration::from_millis(1800));
                let fresh_snap = collect_wifi_snapshot(false);
                let _ = tx.send_blocking((fresh_snap, true));
            }
        });

        let snap_dest = snap_ref.clone();
        let sync_sw = sync_sw_ref.clone();
        let gen_check = gen_ref.clone();
        let sw = sw_ref.clone();
        let ssid_lbl = active_ssid_ref.clone();
        let dot = status_dot_ref.clone();
        let st_txt = status_txt_ref.clone();
        let warn_row = warn_row_ref.clone();
        let warn_text = warn_lbl_ref.clone();
        let lock_ico = lock_ico_ref.clone();
        let sig_ico = sig_ico_ref.clone();
        let det_btn = det_btn_ref.clone();
        let known_sec = known_sec_ref.clone();
        let known_c = known_card_ref.clone();
        let others_sec = others_sec_ref.clone();
        let others_c = others_card_ref.clone();
        let sp = spinner_ref.clone();
        let banner = banner_ref.clone();
        let win = win_ref.clone();
        let slot = refresh_slot_inner.clone();

        glib::spawn_future_local(async move {
            while let Ok((snap, is_final)) = rx.recv().await {
                if gen_check.get() != my_gen {
                    if is_final {
                        break;
                    }
                    continue;
                }
                if is_final {
                    sp.set_spinning(false);
                    sp.set_visible(false);
                }

                *snap_dest.borrow_mut() = Some(snap.clone());

                *sync_sw.borrow_mut() = true;
                sw.set_active(snap.radio_enabled);
                sw.set_state(snap.radio_enabled);
                *sync_sw.borrow_mut() = false;

                if !snap.nm_available {
                    ssid_lbl.set_label(t("settings_wifi.nm_unavailable"));
                    set_status_dot(&dot, "disconnected");
                    st_txt.set_label(t("settings_wifi.nm_query_failed"));
                    warn_row.set_visible(false);
                    lock_ico.set_visible(false);
                    sig_ico.set_visible(false);
                    det_btn.set_sensitive(false);
                    known_sec.set_visible(false);
                    others_sec.set_visible(false);
                    banner.set_visible(false);
                    sp.set_spinning(false);
                    sp.set_visible(false);
                    break;
                }

                if !snap.radio_enabled {
                    ssid_lbl.set_label(t("settings_wifi.wifi_off"));
                    set_status_dot(&dot, "disconnected");
                    st_txt.set_label(t("settings_wifi.wifi_off_hint"));
                    warn_row.set_visible(false);
                    lock_ico.set_visible(false);
                    sig_ico.set_visible(false);
                    det_btn.set_sensitive(snap.interface_name.is_some());
                    known_sec.set_visible(!snap.known_networks.is_empty());
                    others_sec.set_visible(false);
                } else if let Some(active_net) = snap.known_networks.iter().find(|n| n.connected) {
                    ssid_lbl.set_label(&active_net.ssid);
                    set_status_dot(&dot, "connected");
                    let sub_info = if !active_net.freq.is_empty() && !active_net.rate.is_empty() {
                        tf(
                            "settings_wifi.connected_with_info",
                            &[("freq", &active_net.freq), ("rate", &active_net.rate)],
                        )
                    } else {
                        t("settings_wifi.connected").to_string()
                    };
                    st_txt.set_label(&sub_info);

                    if !active_net.is_secured() && active_net.in_range {
                        warn_text.set_label(t("settings_wifi.open_network_warn"));
                        warn_row.set_visible(true);
                    } else if active_net.security.to_uppercase().contains("WEP") {
                        warn_text.set_label(t("settings_wifi.wep_security_warn"));
                        warn_row.set_visible(true);
                    } else {
                        warn_row.set_visible(false);
                    }

                    lock_ico.set_visible(active_net.is_secured());
                    sig_ico.set_icon_name(Some(wifi_signal_icon_name(active_net.signal)));
                    sig_ico.set_visible(true);
                    det_btn.set_sensitive(true);
                    known_sec.set_visible(true);
                    others_sec.set_visible(true);
                } else {
                    ssid_lbl.set_label(snap.active_connection.as_deref().unwrap_or(t("settings_wifi.not_connected")));
                    let connecting = snap.interface_state.contains("connecting");
                    set_status_dot(
                        &dot,
                        if connecting {
                            "connecting"
                        } else {
                            "disconnected"
                        },
                    );
                    st_txt.set_label(if connecting {
                        t("settings_wifi.connecting")
                    } else {
                        t("settings_wifi.select_network_hint")
                    });
                    warn_row.set_visible(false);
                    lock_ico.set_visible(false);
                    sig_ico.set_visible(false);
                    det_btn.set_sensitive(snap.interface_name.is_some());
                    known_sec.set_visible(!snap.known_networks.is_empty());
                    others_sec.set_visible(true);
                }

                let trigger_reload: Rc<dyn Fn(bool)> = {
                    let slot_c = slot.clone();
                    Rc::new(move |r| {
                        if let Some(ref f) = *slot_c.borrow() {
                            f(r);
                        }
                    })
                };

                populate_wifi_list_card(
                    &known_c,
                    &snap.known_networks,
                    true,
                    &win,
                    &banner,
                    &snap,
                    &trigger_reload,
                );
                populate_wifi_list_card(
                    &others_c,
                    &snap.other_networks,
                    false,
                    &win,
                    &banner,
                    &snap,
                    &trigger_reload,
                );

                if is_final {
                    break;
                }
            }
        });
    });

    *refresh_slot.borrow_mut() = Some(run_refresh.clone());

    let ref_rescan = run_refresh.clone();
    rescan_btn.connect_clicked(move |_| {
        ref_rescan(true);
    });

    // Conectar Switch de Wi-Fi
    let sync_sw_ev = is_syncing_switch.clone();
    let ref_sw = run_refresh.clone();
    let banner_sw = status_banner.clone();
    wifi_switch.connect_state_set(move |_, state| {
        if *sync_sw_ev.borrow() {
            return glib::Propagation::Proceed;
        }
        banner_sw.set_label(if state {
            t("settings_wifi.enabling_adapter")
        } else {
            t("settings_wifi.disabling_adapter")
        });
        banner_sw.set_visible(true);
        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        std::thread::spawn(move || {
            let res = run_nmcli(&["radio", "wifi", if state { "on" } else { "off" }]).map(|_| ());
            let _ = tx.send_blocking(res);
        });
        let ref_after = ref_sw.clone();
        let b_after = banner_sw.clone();
        glib::spawn_future_local(async move {
            if let Ok(Err(err)) = rx.recv().await {
                b_after.set_label(&tf("settings_wifi.toggle_failed", &[("err", &err)]));
                b_after.set_visible(true);
            } else {
                b_after.set_visible(false);
            }
            ref_after(state);
        });
        glib::Propagation::Proceed
    });

    // Enlace "Obtén detalles..." y botón "Detalles..."
    let win_gd = parent_window.clone();
    let snap_gd = latest_snapshot.clone();
    get_details_link.connect_clicked(move |_| {
        if let Some(ref snap) = *snap_gd.borrow() {
            show_adapter_info_dialog(&win_gd, snap);
        }
    });

    let win_det = parent_window.clone();
    let snap_det = latest_snapshot.clone();
    let ref_det = run_refresh.clone();
    let ban_det = status_banner.clone();
    active_details_btn.connect_clicked(move |_| {
        if let Some(ref snap) = *snap_det.borrow() {
            let active_net = snap.known_networks.iter().find(|n| n.connected).cloned();
            show_network_details_dialog(&win_det, snap, active_net.as_ref(), &ban_det, &ref_det);
        }
    });

    // Botón "Otra..." (red oculta)
    let win_other = parent_window.clone();
    let ban_other = status_banner.clone();
    let ref_other = run_refresh.clone();
    other_network_btn.connect_clicked(move |_| {
        show_hidden_network_dialog(&win_other, &ban_other, &ref_other);
    });

    // Botón "Avanzado..."
    let win_adv = parent_window.clone();
    let snap_adv = latest_snapshot.clone();
    let ban_adv = status_banner.clone();
    let ref_adv = run_refresh.clone();
    advanced_btn.connect_clicked(move |_| {
        if let Some(ref snap) = *snap_adv.borrow() {
            show_advanced_dialog(&win_adv, snap, &ban_adv, &ref_adv);
        }
    });

    // Botón "?"
    let help_popover = Popover::builder()
        .has_arrow(false)
        .css_classes(["wifi-macos-popover"])
        .build();
    let help_pop_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    let help_lbl = Label::builder()
        .label(t("settings_wifi.help_body"))
        .wrap(true)
        .max_width_chars(38)
        .xalign(0.0)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    help_pop_box.append(&help_lbl);
    help_popover.set_child(Some(&help_pop_box));
    help_btn.set_popover(Some(&help_popover));

    // Refresco periódico + sincronización instantánea vía D-Bus NetworkManager mientras el panel esté visible
    let timer_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let dbus_sub: Rc<RefCell<Option<(gtk4::gio::DBusConnection, gtk4::gio::SignalSubscriptionId)>>> =
        Rc::new(RefCell::new(None));
    {
        let timer_slot = timer_source.clone();
        let dbus_slot = dbus_sub.clone();
        let ref_timer = run_refresh.clone();
        pane.connect_map(move |p| {
            if timer_slot.borrow().is_none() {
                let p_weak = p.downgrade();
                let ref_cb = ref_timer.clone();
                let slot_clear = timer_slot.clone();
                let id = glib::timeout_add_local(std::time::Duration::from_secs(10), move || {
                    let Some(w) = p_weak.upgrade() else {
                        let _ = slot_clear.borrow_mut().take();
                        return glib::ControlFlow::Break;
                    };
                    if w.is_mapped() {
                        ref_cb(false);
                        glib::ControlFlow::Continue
                    } else {
                        let _ = slot_clear.borrow_mut().take();
                        glib::ControlFlow::Break
                    }
                });
                *timer_slot.borrow_mut() = Some(id);
            }

            if dbus_slot.borrow().is_none() {
                if let Ok(bus) = gtk4::gio::bus_get_sync(
                    gtk4::gio::BusType::System,
                    gtk4::gio::Cancellable::NONE,
                ) {
                    let ref_sig = ref_timer.clone();
                    let p_weak = p.downgrade();
                    let pending = Rc::new(RefCell::new(false));
                    let sub_id = bus.signal_subscribe(
                        Some("org.freedesktop.NetworkManager"),
                        Some("org.freedesktop.DBus.Properties"),
                        Some("PropertiesChanged"),
                        Some("/org/freedesktop/NetworkManager"),
                        None,
                        gtk4::gio::DBusSignalFlags::NONE,
                        move |_conn, _sender, _path, _iface, _signal, params| {
                            let iface_ok = params
                                .try_child_get::<String>(0)
                                .ok()
                                .flatten()
                                .as_deref()
                                == Some("org.freedesktop.NetworkManager");
                            if !iface_ok {
                                return;
                            }
                            let Some(dict) =
                                params.try_child_get::<glib::VariantDict>(1).ok().flatten()
                            else {
                                return;
                            };
                            if !(dict.contains("WirelessEnabled")
                                || dict.contains("PrimaryConnection")
                                || dict.contains("ActiveConnections")
                                || dict.contains("State"))
                            {
                                return;
                            }
                            if *pending.borrow() {
                                return;
                            }
                            *pending.borrow_mut() = true;
                            let pend = pending.clone();
                            let rf = ref_sig.clone();
                            let pw = p_weak.clone();
                            glib::timeout_add_local_once(
                                std::time::Duration::from_millis(180),
                                move || {
                                    *pend.borrow_mut() = false;
                                    if pw.upgrade().is_some_and(|w| w.is_mapped()) {
                                        rf(false);
                                    }
                                },
                            );
                        },
                    );
                    *dbus_slot.borrow_mut() = Some((bus, sub_id));
                }
            }
        });
    }
    {
        let timer_slot = timer_source;
        let dbus_slot = dbus_sub;
        pane.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
            if let Some((bus, sub_id)) = dbus_slot.borrow_mut().take() {
                bus.signal_unsubscribe(sub_id);
            }
        });
    }

    let public_refresh: Rc<dyn Fn()> = Rc::new(move || {
        run_refresh(true);
    });

    (scrolled, public_refresh)
}

fn build_preference_dropdown_row(
    title: &str,
    subtitle: &str,
    options: &[&str],
    selected: u32,
) -> (GtkBox, DropDown) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();

    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();

    let t_lbl = Label::builder()
        .label(title)
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .build();
    let s_lbl = Label::builder()
        .label(subtitle)
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .build();
    text_col.append(&t_lbl);
    text_col.append(&s_lbl);

    let model = StringList::new(options);
    let dd = DropDown::builder()
        .model(&model)
        .selected(selected.min(options.len().saturating_sub(1) as u32))
        .valign(Align::Start)
        .css_classes(["wifi-compact-dropdown"])
        .build();

    row.append(&text_col);
    row.append(&dd);
    (row, dd)
}

fn set_status_dot(dot: &Label, state: &str) {
    dot.remove_css_class("wifi-status-dot-connected");
    dot.remove_css_class("wifi-status-dot-connecting");
    dot.remove_css_class("wifi-status-dot-disconnected");
    match state {
        "connected" => dot.add_css_class("wifi-status-dot-connected"),
        "connecting" => dot.add_css_class("wifi-status-dot-connecting"),
        _ => dot.add_css_class("wifi-status-dot-disconnected"),
    }
}

fn populate_wifi_list_card(
    card: &GtkBox,
    networks: &[WifiDisplayNetwork],
    is_known_section: bool,
    parent_window: &ApplicationWindow,
    banner: &Label,
    snapshot: &WifiSnapshot,
    trigger_reload: &Rc<dyn Fn(bool)>,
) {
    while let Some(child) = card.first_child() {
        card.remove(&child);
    }

    if networks.is_empty() {
        let empty = Label::builder()
            .label(if is_known_section {
                t("settings_wifi.empty_known")
            } else if snapshot.radio_enabled {
                t("settings_wifi.empty_others")
            } else {
                t("settings_wifi.empty_off")
            })
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .margin_top(10)
            .margin_bottom(10)
            .margin_start(14)
            .margin_end(14)
            .build();
        card.append(&empty);
        return;
    }

    for (idx, net) in networks.iter().enumerate() {
        if idx > 0 {
            let sep = GtkBox::builder()
                .css_classes(["wifi-row-separator"])
                .build();
            card.append(&sep);
        }

        let row_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .css_classes(["wifi-network-row"])
            .build();

        let connect_btn = Button::builder()
            .has_frame(false)
            .hexpand(true)
            .css_classes(["wifi-row-btn"])
            .build();
        connect_btn.set_margin_top(0);
        connect_btn.set_margin_bottom(0);

        let left_inner = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .hexpand(true)
            .valign(Align::Center)
            .build();

        let check_lbl = Label::builder()
            .label(if net.connected { "✓" } else { "" })
            .css_classes(["wifi-row-check"])
            .xalign(0.5)
            .build();

        let name_lbl = Label::builder()
            .label(&net.ssid)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        left_inner.append(&check_lbl);
        left_inner.append(&name_lbl);
        connect_btn.set_child(Some(&left_inner));

        let right_icons = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .margin_end(2)
            .valign(Align::Center)
            .build();

        // Botón "Conectar" que aparece al pasar el cursor sobre redes desconectadas (estilo macOS)
        let hover_conn_btn = if !net.connected {
            let (wrap, btn) = make_squircle_button(t("settings_wifi.connect_button"), false, None);
            wrap.set_visible(false);
            right_icons.append(&wrap);

            let motion = gtk4::EventControllerMotion::new();
            let wrap_enter = wrap.clone();
            motion.connect_enter(move |_, _, _| {
                wrap_enter.set_visible(true);
            });
            let wrap_leave = wrap.clone();
            motion.connect_leave(move |_| {
                wrap_leave.set_visible(false);
            });
            row_box.add_controller(motion);
            Some(btn)
        } else {
            None
        };

        if net.is_secured() || (net.known && !net.in_range) {
            let lock_ico = Image::builder()
                .icon_name("channel-secure-symbolic")
                .pixel_size(14)
                .build();
            right_icons.append(&lock_ico);
        }

        if net.in_range || net.connected {
            let sig_ico = Image::builder()
                .icon_name(wifi_signal_icon_name(net.signal))
                .pixel_size(15)
                .build();
            right_icons.append(&sig_ico);
        }

        // Botón "⋯": menú popover en Redes conocidas; diálogo Dirección Wi-Fi privada en Otras redes
        if is_known_section {
            let more_btn = MenuButton::builder()
                .icon_name("view-more-symbolic")
                .css_classes(["wifi-more-btn"])
                .has_frame(false)
                .always_show_arrow(false)
                .valign(Align::Center)
                .tooltip_text(t("settings_wifi.network_options_tooltip"))
                .build();
            let more_wrap =
                wrap_squircle_round_control(&more_btn, 20, RoundControlStyle::CircleOutline);
            right_icons.append(&more_wrap);

            let popover = Popover::builder()
                .has_arrow(false)
                .css_classes(["wifi-macos-popover"])
                .build();
            let menu_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(4)
                .margin_end(4)
                .build();

            let (auto_wrap, auto_btn) = make_popover_menu_row(
                if net.autoconnect { Some("✓") } else { None },
                t("settings_wifi.auto_join"),
            );
            let pop_c = popover.clone();
            let ssid_c = net.ssid.clone();
            let next_val = if net.autoconnect { "no" } else { "yes" };
            let rel_c = trigger_reload.clone();
            auto_btn.connect_clicked(move |_| {
                pop_c.popdown();
                let s = ssid_c.clone();
                let r = rel_c.clone();
                let (tx, rx) = async_channel::bounded::<()>(1);
                std::thread::spawn(move || {
                    let _ = run_nmcli(&[
                        "connection",
                        "modify",
                        "id",
                        &s,
                        "connection.autoconnect",
                        next_val,
                    ]);
                    let _ = tx.send_blocking(());
                });
                glib::spawn_future_local(async move {
                    let _ = rx.recv().await;
                    r(false);
                });
            });
            menu_box.append(&auto_wrap);

            let (copy_pw_wrap, copy_pw_btn) = make_popover_menu_row(None, t("settings_wifi.copy_password"));
            copy_pw_btn.set_sensitive(net.is_secured());
            let pop_c = popover.clone();
            let ssid_c = net.ssid.clone();
            let ban_c = banner.clone();
            copy_pw_btn.connect_clicked(move |_| {
                pop_c.popdown();
                let s = ssid_c.clone();
                let b = ban_c.clone();
                let (tx, rx) = async_channel::bounded::<Result<String, String>>(1);
                std::thread::spawn(move || {
                    let res = run_nmcli(&[
                        "-s",
                        "-g",
                        "802-11-wireless-security.psk",
                        "connection",
                        "show",
                        "id",
                        &s,
                    ]);
                    let _ = tx.send_blocking(res);
                });
                glib::spawn_future_local(async move {
                    match rx.recv().await {
                        Ok(Ok(pw)) if !pw.trim().is_empty() => {
                            if let Some(display) = gtk4::gdk::Display::default() {
                                display.clipboard().set_text(pw.trim());
                                b.set_label(t("settings_wifi.password_copied"));
                            } else {
                                b.set_label(t("settings_wifi.clipboard_unavailable"));
                            }
                            b.set_visible(true);
                        }
                        _ => {
                            b.set_label(t("settings_wifi.password_not_accessible"));
                            b.set_visible(true);
                        }
                    }
                });
            });
            menu_box.append(&copy_pw_wrap);

            let (det_wrap, det_item) = make_popover_menu_row(None, t("settings_wifi.network_settings"));
            let pop_c = popover.clone();
            let win_c = parent_window.clone();
            let snap_c = snapshot.clone();
            let net_c = net.clone();
            let ban_c = banner.clone();
            let rel_c = trigger_reload.clone();
            det_item.connect_clicked(move |_| {
                pop_c.popdown();
                show_network_details_dialog(&win_c, &snap_c, Some(&net_c), &ban_c, &rel_c);
            });
            menu_box.append(&det_wrap);

            let (forget_wrap, forget_item) = make_popover_menu_row(None, t("settings_wifi.forget_network_ellipsis"));
            let pop_c = popover.clone();
            let ssid_c = net.ssid.clone();
            let ban_c = banner.clone();
            let rel_c = trigger_reload.clone();
            forget_item.connect_clicked(move |_| {
                pop_c.popdown();
                forget_wifi_async(ssid_c.clone(), &ban_c, &rel_c);
            });
            menu_box.append(&forget_wrap);

            popover.set_child(Some(&menu_box));
            more_btn.set_popover(Some(&popover));
        } else {
            let more_btn = Button::builder()
                .icon_name("view-more-symbolic")
                .css_classes(["wifi-more-btn"])
                .has_frame(false)
                .valign(Align::Center)
                .tooltip_text(t("settings_wifi.private_address_title"))
                .build();
            let more_wrap =
                wrap_squircle_round_control(&more_btn, 20, RoundControlStyle::CircleOutline);
            right_icons.append(&more_wrap);

            let win_c = parent_window.clone();
            let snap_c = snapshot.clone();
            let net_c = net.clone();
            more_btn.connect_clicked(move |_| {
                show_private_wifi_address_dialog(&win_c, &snap_c, &net_c);
            });
        }

        // Acción al pulsar la fila o el botón flotante "Conectar"
        let trigger_connect: Rc<dyn Fn()> = {
            let net_click = net.clone();
            let win_click = parent_window.clone();
            let ban_click = banner.clone();
            let rel_click = trigger_reload.clone();
            Rc::new(move || {
                if net_click.connected {
                    return;
                }
                if net_click.known || !net_click.is_secured() {
                    connect_wifi_async(
                        net_click.ssid.clone(),
                        None,
                        net_click.known,
                        &ban_click,
                        &rel_click,
                    );
                } else {
                    show_password_prompt_dialog(
                        &win_click,
                        &net_click.ssid,
                        &ban_click,
                        &rel_click,
                    );
                }
            })
        };
        let tc1 = trigger_connect.clone();
        connect_btn.connect_clicked(move |_| tc1());
        if let Some(hbtn) = hover_conn_btn {
            let tc2 = trigger_connect.clone();
            hbtn.connect_clicked(move |_| tc2());
        }

        row_box.set_margin_start(0);
        row_box.set_margin_end(0);
        row_box.set_spacing(4);
        row_box.append(&connect_btn);
        row_box.append(&right_icons);
        card.append(&row_box);
    }
}

/// Botón circular de ayuda `?` centrado (estilo macOS) compartido entre Wi-Fi, Bluetooth, Red y VPN.
pub(crate) fn make_help_circle_button(tooltip: &str) -> (Overlay, MenuButton) {
    let help_lbl = Label::builder()
        .label("?")
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    let help_btn = MenuButton::builder()
        .child(&help_lbl)
        .css_classes(["wifi-help-btn"])
        .has_frame(false)
        .always_show_arrow(false)
        .valign(Align::Center)
        .tooltip_text(tooltip)
        .build();
    let help_wrap = wrap_squircle_round_control(&help_btn, 22, RoundControlStyle::SolidButton);
    (help_wrap, help_btn)
}

/// Botón tipo píldora squircle compacta de 22 px con icono + flecha hacia abajo (`••• ⌄`, `+ ⌄`).
pub(crate) fn build_squircle_chevron_menu_button(
    icon_name: &str,
    tooltip: &str,
) -> (Overlay, MenuButton) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    row.append(&Image::builder().icon_name(icon_name).pixel_size(12).build());
    row.append(
        &Image::builder()
            .icon_name("pan-down-symbolic")
            .pixel_size(10)
            .build(),
    );

    let btn = MenuButton::builder()
        .child(&row)
        .has_frame(false)
        .always_show_arrow(false)
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .height_request(22)
        .css_classes(["wifi-squircle-btn", "net-more-pill-btn"])
        .tooltip_text(tooltip)
        .build();

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    crate::register_accent_draw_area(&bg);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let flags = btn_weak
            .upgrade()
            .map(|b| b.state_flags())
            .unwrap_or(StateFlags::empty());
        let hovered = flags.contains(StateFlags::PRELIGHT);
        let active = flags.contains(StateFlags::ACTIVE);
        let dark = libadwaita::StyleManager::default().is_dark();
        let _ = cr.save();
        cr.translate(0.5, 0.5);
        let r = ((height - 1.0) * 0.48).max(WIFI_BUTTON_SQUIRCLE_RADIUS);
        crate::squircle_path(cr, width - 1.0, height - 1.0, r);
        if dark {
            cr.set_source_rgba(
                1.0,
                1.0,
                1.0,
                if active {
                    0.22
                } else if hovered {
                    0.16
                } else {
                    0.10
                },
            );
        } else {
            cr.set_source_rgba(
                0.0,
                0.0,
                0.0,
                if active {
                    0.16
                } else if hovered {
                    0.11
                } else {
                    0.075
                },
            );
        }
        let _ = cr.fill_preserve();
        cr.set_source_rgba(
            if dark { 1.0 } else { 0.0 },
            if dark { 1.0 } else { 0.0 },
            if dark { 1.0 } else { 0.0 },
            if dark { 0.14 } else { 0.065 },
        );
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| bg_state.queue_draw());

    let overlay = Overlay::builder()
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&btn);
    overlay.set_measure_overlay(&btn, true);
    (overlay, btn)
}

pub(crate) fn make_popover_action_row(
    text: &str,
    reserve_check_col: bool,
    check: Option<&str>,
) -> (Overlay, Button) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(if reserve_check_col { 6 } else { 0 })
        .build();
    if reserve_check_col {
        let check_lbl = Label::builder()
            .label(check.unwrap_or(""))
            .width_request(14)
            .xalign(0.5)
            .build();
        row.append(&check_lbl);
    }
    let text_lbl = Label::builder()
        .label(text)
        .xalign(0.0)
        .hexpand(true)
        .build();
    row.append(&text_lbl);

    let btn = Button::builder()
        .child(&row)
        .css_classes(["wifi-menu-action-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let Some(b) = btn_weak.upgrade() else {
            return;
        };
        let flags = b.state_flags();
        if flags.contains(StateFlags::INSENSITIVE) {
            return;
        }
        let hovered = flags.contains(StateFlags::PRELIGHT);
        let active = flags.contains(StateFlags::ACTIVE);
        if !hovered && !active {
            return;
        }
        let _ = cr.save();
        crate::squircle_path(cr, width, height, WIFI_MENU_ITEM_SQUIRCLE_RADIUS);
        let (r, g, b) = crate::accent_color();
        if active {
            cr.set_source_rgba(r * 0.8, g * 0.8, b * 0.8, 0.86);
        } else {
            cr.set_source_rgba(r, g, b, 0.74);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = Overlay::builder().hexpand(true).build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&btn);
    overlay.set_measure_overlay(&btn, true);
    (overlay, btn)
}

pub(crate) fn make_popover_menu_row(check: Option<&str>, text: &str) -> (Overlay, Button) {
    make_popover_action_row(text, true, check)
}

fn deterministic_private_mac(ssid: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in ssid.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let bytes = hash.to_le_bytes();
    // Byte 0: localmente administrada (bit 1 = 1) y unicast (bit 0 = 0)
    let b0 = (bytes[0] & 0xfc) | 0x02;
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        b0, bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]
    )
}

fn attach_modal_scrim(parent: &ApplicationWindow, dialog: &gtk4::Window) {
    crate::set_modal_scrim_visible(parent, true);
    let p_c1 = parent.clone();
    dialog.connect_close_request(move |_| {
        crate::set_modal_scrim_visible(&p_c1, false);
        glib::Propagation::Proceed
    });
    let p_c2 = parent.clone();
    dialog.connect_hide(move |_| {
        crate::set_modal_scrim_visible(&p_c2, false);
    });
    let p_c3 = parent.clone();
    dialog.connect_destroy(move |_| {
        crate::set_modal_scrim_visible(&p_c3, false);
    });
}

fn show_private_wifi_address_dialog(
    parent: &ApplicationWindow,
    snap: &WifiSnapshot,
    net: &WifiDisplayNetwork,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(&tf("settings_wifi.private_address_dialog_title", &[("ssid", &net.ssid)]))
        .default_width(470)
        .build();
    attach_modal_scrim(parent, &dialog);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(14)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .build();

    let mode_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(14)
        .css_classes(["wifi-pref-row"])
        .build();

    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .build();
    let title_lbl = Label::builder()
        .label(t("settings_wifi.private_address_title"))
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .build();
    let sub_lbl = Label::builder()
        .label(t("settings_wifi.private_address_sub"))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .build();
    text_col.append(&title_lbl);
    text_col.append(&sub_lbl);

    let mode_list = StringList::new(&[t("settings_wifi.private_mode_fixed"), t("settings_wifi.private_mode_off"), t("settings_wifi.private_mode_rotating")]);
    let mode_dd = DropDown::builder()
        .model(&mode_list)
        .selected(0)
        .valign(Align::Start)
        .css_classes(["wifi-compact-dropdown"])
        .build();
    mode_row.append(&text_col);
    mode_row.append(&mode_dd);

    let sep = GtkBox::builder()
        .css_classes(["wifi-row-separator"])
        .build();

    let addr_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let addr_key = Label::builder()
        .label(t("settings_wifi.wifi_address"))
        .css_classes(["card-section-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let hw_mac = if snap.details.hwaddr.is_empty() {
        "—".to_string()
    } else {
        snap.details.hwaddr.to_lowercase()
    };
    let fixed_mac = deterministic_private_mac(&net.ssid);
    let addr_val = Label::builder()
        .label(&fixed_mac)
        .css_classes(["card-section-sub"])
        .xalign(1.0)
        .selectable(true)
        .build();
    addr_row.append(&addr_key);
    addr_row.append(&addr_val);

    let addr_val_c = addr_val.clone();
    let fixed_c = fixed_mac.clone();
    let hw_c = hw_mac.clone();
    mode_dd.connect_selected_notify(move |dd| match dd.selected() {
        0 => addr_val_c.set_label(&fixed_c),
        1 => addr_val_c.set_label(&hw_c),
        _ => addr_val_c.set_label(t("settings_wifi.rotating_random")),
    });

    card.append(&mode_row);
    card.append(&sep);
    card.append(&addr_row);
    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let actions = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_wifi.ok_short"), true, None);
    actions.append(&cancel_wrap);
    actions.append(&ok_wrap);
    vbox.append(&actions);

    let d_cancel = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_cancel));

    let d_ok = dialog.clone();
    let ssid_ok = net.ssid.clone();
    let mode_dd_ok = mode_dd.clone();
    ok_btn.connect_clicked(move |_| {
        let nm_mode = match mode_dd_ok.selected() {
            0 => "stable",
            1 => "permanent",
            _ => "random",
        };
        let s = ssid_ok.clone();
        std::thread::spawn(move || {
            let _ = run_nmcli(&[
                "connection",
                "modify",
                "id",
                &s,
                "wifi.cloned-mac-address",
                nm_mode,
            ]);
        });
        crate::close_attached_modal(&d_ok);
    });

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn wifi_signal_icon_name(signal: u8) -> &'static str {
    if signal >= 75 {
        "network-wireless-signal-excellent-symbolic"
    } else if signal >= 50 {
        "network-wireless-signal-good-symbolic"
    } else if signal >= 25 {
        "network-wireless-signal-ok-symbolic"
    } else {
        "network-wireless-signal-weak-symbolic"
    }
}

/// Conecta a una red Wi-Fi protegida usando D-Bus (`org.freedesktop.NetworkManager`)
/// para evitar exponer la contraseña como argumento CLI en `/proc/<pid>/cmdline`.
fn connect_wifi_protected_dbus(ssid: &str, password: &str, hidden: bool) -> Result<(), String> {
    use std::collections::HashMap;
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, Value};

    if ssid.is_empty() {
        return Err(t("settings_wifi.err_empty_ssid").to_string());
    }

    let conn = zbus::blocking::Connection::system()
        .map_err(|e| tf("settings_wifi.err_dbus_connect", &[("err", &e.to_string())]))?;

    let devices_msg = conn
        .call_method(
            Some("org.freedesktop.NetworkManager"),
            "/org/freedesktop/NetworkManager",
            Some("org.freedesktop.NetworkManager"),
            "GetDevices",
            &(),
        )
        .map_err(|e| tf("settings_wifi.err_nm_get_devices", &[("err", &e.to_string())]))?;
    let devices: Vec<OwnedObjectPath> = devices_msg
        .body()
        .deserialize()
        .map_err(|e| tf("settings_wifi.err_nm_read_devices", &[("err", &e.to_string())]))?;

    let mut wifi_device: Option<OwnedObjectPath> = None;
    for dev in devices {
        let prop_msg = conn.call_method(
            Some("org.freedesktop.NetworkManager"),
            dev.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.NetworkManager.Device", "DeviceType"),
        );
        if let Ok(reply) = prop_msg {
            if let Ok(val) = reply.body().deserialize::<zbus::zvariant::OwnedValue>() {
                if u32::try_from(&val).ok() == Some(2) {
                    wifi_device = Some(dev);
                    break;
                }
            }
        }
    }

    let device_path = wifi_device
        .ok_or_else(|| t("settings_wifi.err_no_wifi_interface").to_string())?;

    let mut connection_section: HashMap<&str, Value<'_>> = HashMap::new();
    connection_section.insert("id", Value::from(ssid));
    connection_section.insert("type", Value::from("802-11-wireless"));
    connection_section.insert("autoconnect", Value::from(true));

    let mut wireless_section: HashMap<&str, Value<'_>> = HashMap::new();
    wireless_section.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
    wireless_section.insert("mode", Value::from("infrastructure"));
    if hidden {
        wireless_section.insert("hidden", Value::from(true));
    }

    let mut security_section: HashMap<&str, Value<'_>> = HashMap::new();
    security_section.insert("key-mgmt", Value::from("wpa-psk"));
    security_section.insert("psk", Value::from(password));

    let mut ipv4_section: HashMap<&str, Value<'_>> = HashMap::new();
    ipv4_section.insert("method", Value::from("auto"));

    let mut ipv6_section: HashMap<&str, Value<'_>> = HashMap::new();
    ipv6_section.insert("method", Value::from("auto"));

    let mut settings: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::new();
    settings.insert("connection", connection_section);
    settings.insert("802-11-wireless", wireless_section);
    settings.insert("802-11-wireless-security", security_section);
    settings.insert("ipv4", ipv4_section);
    settings.insert("ipv6", ipv6_section);

    let specific_object = ObjectPath::try_from("/")
        .map_err(|e| tf("settings_wifi.err_invalid_object_path", &[("err", &e.to_string())]))?;

    conn.call_method(
        Some("org.freedesktop.NetworkManager"),
        "/org/freedesktop/NetworkManager",
        Some("org.freedesktop.NetworkManager"),
        "AddAndActivateConnection",
        &(settings, device_path.as_ref(), specific_object),
    )
    .map_err(|e| tf("settings_wifi.err_nm_rejected", &[("err", &e.to_string())]))?;

    Ok(())
}

fn connect_wifi_async(
    ssid: String,
    password: Option<String>,
    known: bool,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
) {
    banner.set_label(&tf("settings_wifi.connecting_to", &[("ssid", &ssid)]));
    banner.set_visible(true);

    let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let res = if let Some(pw) = password {
            connect_wifi_protected_dbus(&ssid, &pw, false)
        } else if known {
            run_nmcli(&["connection", "up", "id", &ssid])
                .or_else(|_| run_nmcli(&["device", "wifi", "connect", &ssid]))
                .map(|_| ())
        } else {
            run_nmcli(&["device", "wifi", "connect", &ssid]).map(|_| ())
        };
        let _ = tx.send_blocking(res);
    });

    let b = banner.clone();
    let rel = trigger_reload.clone();
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok(())) => b.set_visible(false),
            Ok(Err(err)) => {
                b.set_label(&tf("settings_wifi.connect_error", &[("err", &err)]));
                b.set_visible(true);
            }
            Err(_) => b.set_visible(false),
        }
        rel(true);
    });
}

fn forget_wifi_async(ssid: String, banner: &Label, trigger_reload: &Rc<dyn Fn(bool)>) {
    banner.set_label(&tf("settings_wifi.forgetting_network", &[("ssid", &ssid)]));
    banner.set_visible(true);
    let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let res = run_nmcli(&["connection", "delete", "id", &ssid]).map(|_| ());
        let _ = tx.send_blocking(res);
    });
    let b = banner.clone();
    let rel = trigger_reload.clone();
    glib::spawn_future_local(async move {
        if let Ok(Err(err)) = rx.recv().await {
            b.set_label(&tf("settings_wifi.forget_error", &[("err", &err)]));
            b.set_visible(true);
        } else {
            b.set_visible(false);
        }
        rel(false);
    });
}

fn show_password_prompt_dialog(
    parent: &ApplicationWindow,
    ssid: &str,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(&tf("settings_wifi.password_dialog_title", &[("ssid", &ssid)]))
        .default_width(360)
        .build();

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let title = Label::builder()
        .label(&tf("settings_wifi.password_required_prompt", &[("ssid", &ssid)]))
        .css_classes(["card-section-title"])
        .wrap(true)
        .xalign(0.0)
        .build();

    let pw_entry = PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text(t("settings_wifi.password_placeholder"))
        .hexpand(true)
        .build();

    let actions = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_wifi.connect_button"), true, None);
    actions.append(&cancel_wrap);
    actions.append(&ok_wrap);

    let d_cancel = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_cancel));

    let submit_action = {
        let d_ok = dialog.clone();
        let entry_c = pw_entry.clone();
        let ssid_owned = ssid.to_string();
        let ban_c = banner.clone();
        let rel_c = trigger_reload.clone();
        Rc::new(move || {
            let pw = entry_c.text().to_string();
            crate::close_attached_modal(&d_ok);
            connect_wifi_async(ssid_owned.clone(), Some(pw), false, &ban_c, &rel_c);
        })
    };

    let sub_btn = submit_action.clone();
    ok_btn.connect_clicked(move |_| sub_btn());
    let sub_act = submit_action.clone();
    pw_entry.connect_activate(move |_| sub_act());

    vbox.append(&title);
    vbox.append(&pw_entry);
    vbox.append(&actions);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_hidden_network_dialog(
    parent: &ApplicationWindow,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_wifi.hidden_dialog_title"))
        .default_width(380)
        .build();

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let hdr = Label::builder()
        .label(t("settings_wifi.hidden_dialog_prompt"))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .build();

    let ssid_entry = Entry::builder()
        .placeholder_text(t("settings_wifi.hidden_ssid_placeholder"))
        .hexpand(true)
        .build();

    let sec_list = StringList::new(&[t("settings_wifi.security_wpa_personal"), t("settings_wifi.security_none_open")]);
    let sec_dd = DropDown::builder().model(&sec_list).selected(0).build();

    let pw_entry = PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text(t("settings_wifi.password_placeholder"))
        .hexpand(true)
        .build();

    let pw_c = pw_entry.clone();
    sec_dd.connect_selected_notify(move |dd| {
        pw_c.set_sensitive(dd.selected() == 0);
    });

    let actions = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(6)
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (join_wrap, join_btn) = make_squircle_button(t("settings_wifi.join_button"), true, None);
    actions.append(&cancel_wrap);
    actions.append(&join_wrap);

    let d_cancel = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_cancel));

    let d_join = dialog.clone();
    let ssid_e_c = ssid_entry.clone();
    let sec_dd_c = sec_dd.clone();
    let pw_e_c = pw_entry.clone();
    let ban_c = banner.clone();
    let rel_c = trigger_reload.clone();
    join_btn.connect_clicked(move |_| {
        let ssid = ssid_e_c.text().trim().to_string();
        if ssid.is_empty() {
            return;
        }
        let open = sec_dd_c.selected() == 1;
        let pw = pw_e_c.text().to_string();
        crate::close_attached_modal(&d_join);

        ban_c.set_label(&tf("settings_wifi.connecting_hidden", &[("ssid", &ssid)]));
        ban_c.set_visible(true);
        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        std::thread::spawn(move || {
            let res = if open {
                run_nmcli(&["device", "wifi", "connect", &ssid, "hidden", "yes"]).map(|_| ())
            } else {
                connect_wifi_protected_dbus(&ssid, &pw, true)
            };
            let _ = tx.send_blocking(res);
        });
        let b = ban_c.clone();
        let r = rel_c.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(())) => b.set_visible(false),
                Ok(Err(e)) => {
                    b.set_label(&tf("settings_wifi.connect_error", &[("err", &e)]));
                    b.set_visible(true);
                }
                Err(_) => b.set_visible(false),
            }
            r(true);
        });
    });

    vbox.append(&hdr);
    vbox.append(&ssid_entry);
    vbox.append(&sec_dd);
    vbox.append(&pw_entry);
    vbox.append(&actions);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_adapter_info_dialog(parent: &ApplicationWindow, snap: &WifiSnapshot) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_wifi.adapter_dialog_title"))
        .default_width(380)
        .build();

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let rows = [
        (
            t("settings_wifi.field_interface"),
            snap.interface_name
                .as_deref()
                .unwrap_or(t("settings_wifi.not_detected"))
                .to_string(),
        ),
        (
            t("settings_wifi.field_mac_address"),
            if snap.details.hwaddr.is_empty() {
                "—".to_string()
            } else {
                snap.details.hwaddr.clone()
            },
        ),
        (
            t("settings_wifi.field_radio_state"),
            if snap.radio_enabled {
                t("settings_wifi.state_enabled").to_string()
            } else {
                t("settings_wifi.ask_join_off").to_string()
            },
        ),
        (
            t("settings_wifi.field_state"),
            if snap.details.state.is_empty() {
                snap.interface_state.clone()
            } else {
                snap.details.state.clone()
            },
        ),
        (
            t("settings_wifi.field_ipv4"),
            if snap.details.ip4_addresses.is_empty() {
                "—".to_string()
            } else {
                snap.details.ip4_addresses.join(", ")
            },
        ),
    ];

    let rows_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();
    for (k, v) in rows {
        rows_card.append(&detail_kv_row(k, &v));
    }
    vbox.append(&wrap_squircle_card(&rows_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    ok_wrap.set_halign(Align::End);
    ok_wrap.set_margin_top(6);
    let d_c = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));
    vbox.append(&ok_wrap);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_network_details_dialog(
    parent: &ApplicationWindow,
    snap: &WifiSnapshot,
    net: Option<&WifiDisplayNetwork>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
) {
    let title_ssid = net
        .map(|n| n.ssid.as_str())
        .or(snap.active_connection.as_deref())
        .unwrap_or(t("settings_wifi.title"));

    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(&tf("settings_wifi.details_dialog_title", &[("ssid", &title_ssid)]))
        .default_width(430)
        .build();

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();

    let is_connected = net.is_some_and(|n| n.connected);
    card.append(&detail_kv_row(t("settings_wifi.field_network_ssid"), title_ssid));
    card.append(&detail_kv_row(
        t("settings_wifi.field_security"),
        net.map(|n| {
            if n.is_secured() {
                n.security.as_str()
            } else {
                t("settings_wifi.security_none")
            }
        })
        .unwrap_or("—"),
    ));
    if let Some(n) = net {
        if !n.freq.is_empty() || !n.channel.is_empty() {
            card.append(&detail_kv_row(
                t("settings_wifi.field_channel_freq"),
                &tf(
                    "settings_wifi.channel_freq_value",
                    &[("channel", &n.channel), ("freq", &n.freq)],
                ),
            ));
        }
        if !n.rate.is_empty() {
            card.append(&detail_kv_row(t("settings_wifi.field_tx_rate"), &n.rate));
        }
        if !n.bssid.is_empty() {
            card.append(&detail_kv_row(t("settings_wifi.field_bssid"), &n.bssid));
        }
    }
    if is_connected {
        if !snap.details.ip4_addresses.is_empty() {
            card.append(&detail_kv_row(
                t("settings_wifi.field_ipv4_address"),
                &snap.details.ip4_addresses.join(", "),
            ));
        }
        if !snap.details.ip4_gateway.is_empty() {
            card.append(&detail_kv_row(t("settings_wifi.field_router"), &snap.details.ip4_gateway));
        }
        if !snap.details.ip4_dns.is_empty() {
            card.append(&detail_kv_row(t("settings_wifi.field_dns"), &snap.details.ip4_dns.join(", ")));
        }
        if !snap.details.ip6_addresses.is_empty() {
            card.append(&detail_kv_row(
                t("settings_wifi.field_ipv6_address"),
                &snap.details.ip6_addresses[0],
            ));
        }
    }

    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    if let Some(n) = net.filter(|n| n.known) {
        let auto_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .build();
        let auto_lbl = Label::builder()
            .label(t("settings_wifi.auto_join_network_toggle"))
            .css_classes(["wifi-row-title"])
            .hexpand(true)
            .xalign(0.0)
            .build();
        let auto_sw = Switch::builder()
            .active(n.autoconnect)
            .css_classes(["macos-switch"])
            .build();
        let ssid_auto = n.ssid.clone();
        let rel_auto = trigger_reload.clone();
        auto_sw.connect_state_set(move |_, enabled| {
            let s = ssid_auto.clone();
            let val = if enabled { "yes" } else { "no" };
            let r = rel_auto.clone();
            let (tx, rx) = async_channel::bounded::<()>(1);
            std::thread::spawn(move || {
                let _ = run_nmcli(&[
                    "connection",
                    "modify",
                    "id",
                    &s,
                    "connection.autoconnect",
                    val,
                ]);
                let _ = tx.send_blocking(());
            });
            glib::spawn_future_local(async move {
                let _ = rx.recv().await;
                r(false);
            });
            glib::Propagation::Proceed
        });
        auto_row.append(&auto_lbl);
        auto_row.append(&*auto_sw);
        vbox.append(&auto_row);
    }

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();

    if let Some(n) = net.filter(|n| n.known) {
        let (forget_wrap, forget_btn) = make_squircle_button(t("settings_wifi.forget_network_ellipsis"), false, None);
        let d_f = dialog.clone();
        let ssid_f = n.ssid.clone();
        let ban_f = banner.clone();
        let rel_f = trigger_reload.clone();
        forget_btn.connect_clicked(move |_| {
            crate::close_attached_modal(&d_f);
            forget_wifi_async(ssid_f.clone(), &ban_f, &rel_f);
        });
        footer.append(&forget_wrap);
    }

    let spacer = GtkBox::builder().hexpand(true).build();
    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    let d_ok = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_ok));

    footer.append(&spacer);
    footer.append(&ok_wrap);
    vbox.append(&footer);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_advanced_dialog(
    parent: &ApplicationWindow,
    snap: &WifiSnapshot,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_wifi.advanced_dialog_title"))
        .default_width(450)
        .build();

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let hw_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();
    hw_card.append(&detail_kv_row(
        t("settings_wifi.field_physical_interface"),
        snap.interface_name.as_deref().unwrap_or("—"),
    ));
    hw_card.append(&detail_kv_row(
        t("settings_wifi.field_wifi_mac"),
        if snap.details.hwaddr.is_empty() {
            "—"
        } else {
            &snap.details.hwaddr
        },
    ));
    hw_card.append(&detail_kv_row(
        t("settings_wifi.field_active_dns"),
        &if snap.details.ip4_dns.is_empty() {
            "—".to_string()
        } else {
            snap.details.ip4_dns.join(", ")
        },
    ));
    vbox.append(&wrap_squircle_card(&hw_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let known_lbl = Label::builder()
        .label(t("settings_wifi.known_profiles_heading"))
        .css_classes(["wifi-section-title"])
        .xalign(0.0)
        .build();
    vbox.append(&known_lbl);

    let profiles_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();

    if snap.known_networks.is_empty() {
        profiles_card.append(
            &Label::builder()
                .label(t("settings_wifi.no_saved_profiles"))
                .css_classes(["card-section-sub"])
                .xalign(0.0)
                .build(),
        );
    } else {
        for net in &snap.known_networks {
            let r = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(8)
                .build();
            let lbl = Label::builder()
                .label(&if net.autoconnect {
                    tf("settings_wifi.profile_auto_label", &[("ssid", &net.ssid)])
                } else {
                    net.ssid.clone()
                })
                .css_classes(["wifi-row-title"])
                .hexpand(true)
                .xalign(0.0)
                .build();
            let (forget_wrap, forget) = make_squircle_button(t("settings_wifi.forget_button"), false, None);
            let d_c = dialog.clone();
            let ssid_c = net.ssid.clone();
            let ban_c = banner.clone();
            let rel_c = trigger_reload.clone();
            forget.connect_clicked(move |_| {
                crate::close_attached_modal(&d_c);
                forget_wifi_async(ssid_c.clone(), &ban_c, &rel_c);
            });
            r.append(&lbl);
            r.append(&forget_wrap);
            profiles_card.append(&r);
        }
    }
    vbox.append(&wrap_squircle_card(
        &profiles_card,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    ok_wrap.set_halign(Align::End);
    let d_c = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));
    vbox.append(&ok_wrap);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

pub(crate) fn detail_kv_row(key: &str, val: &str) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .build();
    let k = Label::builder()
        .label(key)
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .hexpand(true)
        .build();
    let v = Label::builder()
        .label(val)
        .css_classes(["card-section-title"])
        .xalign(1.0)
        .selectable(true)
        .build();
    row.append(&k);
    row.append(&v);
    row
}

// =========================================================================
// Backend NetworkManager (nmcli) + Parsers testables
// =========================================================================

fn run_nmcli(args: &[&str]) -> Result<String, String> {
    let output = Command::new("nmcli")
        .args(args)
        .output()
        .map_err(|e| tf("settings_wifi.err_nmcli_exec", &[("err", &e.to_string())]))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            tf("settings_wifi.err_nmcli_status", &[("status", &output.status.to_string())])
        })
    }
}

pub fn collect_wifi_snapshot(rescan: bool) -> WifiSnapshot {
    let Ok(radio_raw) = run_nmcli(&["radio", "wifi"]) else {
        return WifiSnapshot {
            radio_enabled: false,
            interface_name: None,
            interface_state: String::new(),
            active_connection: None,
            known_networks: Vec::new(),
            other_networks: Vec::new(),
            details: WifiInterfaceDetails::default(),
            nm_available: false,
        };
    };
    let radio_enabled = radio_raw.trim().eq_ignore_ascii_case("enabled");

    let dev_raw = run_nmcli(&[
        "-t",
        "-f",
        "DEVICE,TYPE,STATE,CONNECTION",
        "device",
        "status",
    ])
    .unwrap_or_default();
    let (interface_name, interface_state, active_connection) = parse_wifi_device_status(&dev_raw);

    let saved_raw =
        run_nmcli(&["-t", "-f", "NAME,TYPE,AUTOCONNECT", "connection", "show"]).unwrap_or_default();
    let saved_profiles = parse_saved_wifi_profiles(&saved_raw);

    let scanned = if radio_enabled {
        let rescan_arg = if rescan { "yes" } else { "no" };
        let wifi_raw = run_nmcli(&[
            "-t",
            "-f",
            "IN-USE,SSID,BSSID,MODE,CHAN,FREQ,RATE,SIGNAL,SECURITY",
            "device",
            "wifi",
            "list",
            "--rescan",
            rescan_arg,
        ])
        .or_else(|_| {
            run_nmcli(&[
                "-t",
                "-f",
                "IN-USE,SSID,BSSID,MODE,CHAN,FREQ,RATE,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
            ])
        })
        .unwrap_or_default();
        parse_scanned_wifi_aps(&wifi_raw)
    } else {
        Vec::new()
    };

    let details = if let Some(ref dev) = interface_name {
        let dev_detail_raw = run_nmcli(&[
            "-t",
            "-f",
            "GENERAL.DEVICE,GENERAL.HWADDR,GENERAL.STATE,GENERAL.CONNECTION,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS,IP6.ADDRESS",
            "device",
            "show",
            dev,
        ])
        .unwrap_or_default();
        parse_wifi_device_details(&dev_detail_raw)
    } else {
        WifiInterfaceDetails::default()
    };

    let (known_networks, other_networks) =
        classify_wifi_networks(&saved_profiles, &scanned, active_connection.as_deref());

    WifiSnapshot {
        radio_enabled,
        interface_name,
        interface_state,
        active_connection,
        known_networks,
        other_networks,
        details,
        nm_available: true,
    }
}

pub fn split_nmcli_terse(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
            } else {
                cur.push('\\');
            }
        } else if c == ':' {
            fields.push(cur);
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

pub fn parse_wifi_device_status(raw: &str) -> (Option<String>, String, Option<String>) {
    for line in raw.lines() {
        let parts = split_nmcli_terse(line.trim());
        if parts.len() >= 4 && parts[1] == "wifi" {
            let conn = if parts[3].trim().is_empty() {
                None
            } else {
                Some(parts[3].trim().to_string())
            };
            return (
                Some(parts[0].trim().to_string()),
                parts[2].trim().to_string(),
                conn,
            );
        }
    }
    (None, String::new(), None)
}

pub fn parse_saved_wifi_profiles(raw: &str) -> Vec<SavedWifiProfile> {
    let mut list = Vec::new();
    let mut seen = HashSet::new();
    for line in raw.lines() {
        let parts = split_nmcli_terse(line.trim());
        if parts.len() >= 3 && parts[1].contains("wireless") {
            let name = parts[0].trim().to_string();
            if !name.is_empty() && seen.insert(name.clone()) {
                let ac = parts[2].trim().eq_ignore_ascii_case("yes")
                    || parts[2].trim().eq_ignore_ascii_case("sí");
                list.push(SavedWifiProfile {
                    name,
                    autoconnect: ac,
                });
            }
        }
    }
    list
}

pub fn parse_scanned_wifi_aps(raw: &str) -> Vec<ScannedWifiAp> {
    let mut by_ssid: BTreeMap<String, ScannedWifiAp> = BTreeMap::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts = split_nmcli_terse(line);
        if parts.len() < 9 {
            continue;
        }
        let in_use_tok = parts[0].trim().to_lowercase();
        let in_use =
            in_use_tok == "*" || in_use_tok == "yes" || in_use_tok == "sí" || in_use_tok == "si";
        let ssid = parts[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let ap = ScannedWifiAp {
            in_use,
            ssid: ssid.clone(),
            bssid: parts[2].trim().to_string(),
            mode: parts[3].trim().to_string(),
            channel: parts[4].trim().to_string(),
            freq: parts[5].trim().to_string(),
            rate: parts[6].trim().to_string(),
            signal: parts[7].trim().parse::<u8>().unwrap_or(0),
            security: parts[8].trim().to_string(),
        };

        match by_ssid.get(&ssid) {
            Some(existing) if existing.in_use && !ap.in_use => {}
            Some(existing) if existing.in_use == ap.in_use && existing.signal >= ap.signal => {}
            _ => {
                by_ssid.insert(ssid, ap);
            }
        }
    }
    by_ssid.into_values().collect()
}

pub fn parse_wifi_device_details(raw: &str) -> WifiInterfaceDetails {
    let mut details = WifiInterfaceDetails::default();
    for line in raw.lines() {
        let parts = split_nmcli_terse(line.trim());
        if parts.len() < 2 {
            continue;
        }
        let key = parts[0].trim();
        let val = parts[1..].join(":");
        let val = val.trim().to_string();
        if val.is_empty() || val == "--" {
            continue;
        }
        if key == "GENERAL.DEVICE" {
            details.device = val;
        } else if key == "GENERAL.HWADDR" {
            details.hwaddr = val;
        } else if key == "GENERAL.STATE" {
            details.state = val;
        } else if key == "GENERAL.CONNECTION" {
            details.connection = val;
        } else if key.starts_with("IP4.ADDRESS") {
            details.ip4_addresses.push(val);
        } else if key == "IP4.GATEWAY" {
            details.ip4_gateway = val;
        } else if key.starts_with("IP4.DNS") {
            details.ip4_dns.push(val);
        } else if key.starts_with("IP6.ADDRESS") {
            details.ip6_addresses.push(val);
        }
    }
    details
}

pub fn classify_wifi_networks(
    saved: &[SavedWifiProfile],
    scanned: &[ScannedWifiAp],
    active_connection: Option<&str>,
) -> (Vec<WifiDisplayNetwork>, Vec<WifiDisplayNetwork>) {
    let mut scan_map: BTreeMap<String, &ScannedWifiAp> = BTreeMap::new();
    for ap in scanned {
        scan_map.insert(ap.ssid.clone(), ap);
    }

    let mut known_set = HashSet::new();
    let mut known = Vec::new();
    for profile in saved {
        known_set.insert(profile.name.clone());
        let ap = scan_map.get(&profile.name).copied();
        let connected =
            active_connection == Some(profile.name.as_str()) || ap.is_some_and(|a| a.in_use);
        known.push(WifiDisplayNetwork {
            ssid: profile.name.clone(),
            known: true,
            connected,
            autoconnect: profile.autoconnect,
            in_range: ap.is_some(),
            signal: ap.map(|a| a.signal).unwrap_or(0),
            security: ap.map(|a| a.security.clone()).unwrap_or_default(),
            bssid: ap.map(|a| a.bssid.clone()).unwrap_or_default(),
            channel: ap.map(|a| a.channel.clone()).unwrap_or_default(),
            freq: ap.map(|a| a.freq.clone()).unwrap_or_default(),
            rate: ap.map(|a| a.rate.clone()).unwrap_or_default(),
        });
    }

    // Ordenar conocidas: alfabético (como IZZI-6E4C, Mega_5G_B982)
    known.sort_by(|a, b| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()));

    let mut others: Vec<WifiDisplayNetwork> = scanned
        .iter()
        .filter(|ap| !known_set.contains(&ap.ssid))
        .map(|ap| WifiDisplayNetwork {
            ssid: ap.ssid.clone(),
            known: false,
            connected: ap.in_use || active_connection == Some(ap.ssid.as_str()),
            autoconnect: false,
            in_range: true,
            signal: ap.signal,
            security: ap.security.clone(),
            bssid: ap.bssid.clone(),
            channel: ap.channel.clone(),
            freq: ap.freq.clone(),
            rate: ap.rate.clone(),
        })
        .collect();
    others.sort_by(|a, b| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()));

    (known, others)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nmcli_terse_with_escaped_colons_and_classify() {
        let saved_raw = "IZZI-6E4C:802-11-wireless:yes\nMega_5G_B982:802-11-wireless:yes\nWired connection 1:802-3-ethernet:yes\n";
        let saved = parse_saved_wifi_profiles(saved_raw);
        assert_eq!(saved.len(), 2);

        let scan_raw = "\
sí:Mega_5G_B982:18\\:B0\\:A4\\:5F\\:B9\\:83:Infra:52:5260 MHz:270 Mbit/s:82:WPA2
no:INFINITUM63B5_5:AA\\:BB\\:CC\\:DD\\:EE\\:FF:Infra:36:5180 MHz:400 Mbit/s:68:WPA2
no:Red\\:ConDosPuntos:11\\:22\\:33\\:44\\:55\\:66:Infra:6:2437 MHz:130 Mbit/s:45:--
";
        let scanned = parse_scanned_wifi_aps(scan_raw);
        assert_eq!(scanned.len(), 3);
        let custom = scanned
            .iter()
            .find(|s| s.ssid == "Red:ConDosPuntos")
            .unwrap();
        assert_eq!(custom.bssid, "11:22:33:44:55:66");

        let (known, others) = classify_wifi_networks(&saved, &scanned, Some("Mega_5G_B982"));
        assert_eq!(known.len(), 2);
        assert_eq!(known[0].ssid, "IZZI-6E4C");
        assert!(!known[0].connected);
        assert_eq!(known[1].ssid, "Mega_5G_B982");
        assert!(known[1].connected);
        assert_eq!(others.len(), 2);
        assert_eq!(others[0].ssid, "INFINITUM63B5_5");
        assert!(others[0].is_secured());
        assert!(!others[1].is_secured());
    }

    #[test]
    fn parses_wifi_device_status_and_details() {
        let dev_raw = "wlp4s0:wifi:connected:Mega_5G_B982\nenp6s0:ethernet:unavailable:\n";
        let (iface, state, conn) = parse_wifi_device_status(dev_raw);
        assert_eq!(iface.as_deref(), Some("wlp4s0"));
        assert_eq!(state, "connected");
        assert_eq!(conn.as_deref(), Some("Mega_5G_B982"));

        let det_raw = "GENERAL.DEVICE:wlp4s0\nGENERAL.HWADDR:9A\\:61\\:39\\:D9\\:A6\\:9A\nIP4.ADDRESS[1]:192.168.1.8/24\nIP4.GATEWAY:192.168.1.1\nIP4.DNS[1]:192.168.1.1\n";
        let det = parse_wifi_device_details(det_raw);
        assert_eq!(det.hwaddr, "9A:61:39:D9:A6:9A");
        assert_eq!(det.ip4_addresses, vec!["192.168.1.8/24"]);
        assert_eq!(det.ip4_gateway, "192.168.1.1");
    }
}
