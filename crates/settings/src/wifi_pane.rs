use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, DrawingArea, Entry, Image, Label, MenuButton,
    Orientation, Overlay, PasswordEntry, PolicyType, Popover, ScrolledWindow, Spinner, StateFlags,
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
    /// Redes con «Limitar rastreo de dirección IP» desactivado (activado por defecto).
    #[serde(default)]
    pub ip_tracking_unlimited: Vec<String>,
    /// Avanzado: mostrar redes con seguridad antigua (WEP, WPA) en «Otras redes».
    #[serde(default)]
    pub show_legacy_networks: bool,
}

impl Default for WifiPreferences {
    fn default() -> Self {
        Self {
            ask_to_join: 0,        // Notificar
            ask_before_hotspot: 0, // Preguntar al conectar
            ip_tracking_unlimited: Vec::new(),
            show_legacy_networks: false,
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
    pub ip6_gateway: String,
    pub ip6_dns: Vec<String>,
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
    ask_join_dd.connect_changed(move |sel| {
        let mut p = prefs_c1.borrow_mut();
        p.ask_to_join = sel;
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
    ask_hotspot_dd.connect_changed(move |sel| {
        let mut p = prefs_c2.borrow_mut();
        p.ask_before_hotspot = sel;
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
                // Las redes con seguridad antigua solo se muestran si se pidió en Avanzado.
                let others: Vec<WifiDisplayNetwork> = if WifiPreferences::load().show_legacy_networks {
                    snap.other_networks.clone()
                } else {
                    snap.other_networks
                        .iter()
                        .filter(|n| !is_legacy_wifi_security(&n.security))
                        .cloned()
                        .collect()
                };
                populate_wifi_list_card(
                    &others_c,
                    &others,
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
) -> (GtkBox, Rc<MacSelect>) {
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

    let dd = MacSelect::new(options, selected.min(options.len().saturating_sub(1) as u32));
    dd.widget.set_valign(Align::Start);

    row.append(&text_col);
    row.append(&dd.widget);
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

thread_local! {
    /// Última lista dibujada en cada tarjeta de redes (clave: puntero de la tarjeta).
    static WIFI_LIST_SIGNATURES: RefCell<std::collections::HashMap<usize, String>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Primer `Popover` visible dentro de `widget` (el menú «⋯» de una fila, si está abierto).
fn open_popover_in(widget: &gtk4::Widget) -> Option<Popover> {
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(p) = c.downcast_ref::<Popover>() {
            if p.is_visible() {
                return Some(p.clone());
            }
        }
        if let Some(found) = open_popover_in(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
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
    // El panel se refresca cada 10 s y con cada cambio de NetworkManager. Reconstruir las filas
    // destruiría el menú «⋯» que esté abierto, así que se espera a que se cierre.
    if let Some(open) = open_popover_in(card.upcast_ref()) {
        const PENDING: &str = "wifi-refresh-pending";
        if !open.has_css_class(PENDING) {
            open.add_css_class(PENDING);
            let rel = trigger_reload.clone();
            open.connect_closed(move |p| {
                p.remove_css_class(PENDING);
                let rel = rel.clone();
                // Tras el cierre: si una opción del menú abrió un diálogo, que llegue primero.
                glib::idle_add_local_once(move || rel(false));
            });
        }
        return;
    }
    // Sin cambios no se reconstruye (evita parpadeos y que se pierda el estado del cursor).
    // Las filas guardan el snapshot (IP, interfaz) que usa el modal de Detalles: también cuenta.
    let signature = format!(
        "{is_known_section}|{}|{:?}|{:?}|{:?}|{networks:?}",
        snapshot.radio_enabled, snapshot.interface_name, snapshot.active_connection, snapshot.details
    );
    let key = card.as_ptr() as usize;
    let unchanged = WIFI_LIST_SIGNATURES.with(|m| {
        let mut m = m.borrow_mut();
        let same = m.get(&key) == Some(&signature) && card.first_child().is_some();
        m.insert(key, signature);
        same
    });
    if unchanged {
        return;
    }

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
                .css_classes(["wifi-macos-popover", "mac-menu"])
                .build();
            let menu_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(0)
                .build();

            let (auto_wrap, auto_btn) = make_popover_menu_row(
                if net.autoconnect { Some("✓") } else { None },
                t("settings_wifi.auto_join"),
            );
            let pop_c = popover.clone();
            let ssid_c = net.ssid.clone();
            let next_val = !net.autoconnect;
            let rel_c = trigger_reload.clone();
            auto_btn.connect_clicked(move |_| {
                pop_c.popdown();
                set_wifi_autoconnect_async(ssid_c.clone(), next_val, rel_c.clone());
            });
            auto_wrap.add_css_class("wifi-known-menu-item");
            menu_box.append(&auto_wrap);
            menu_box.append(&GtkBox::builder().css_classes(["wifi-menu-separator"]).build());

            let (copy_pw_wrap, copy_pw_btn) = make_popover_menu_row(None, t("settings_wifi.copy_password"));
            copy_pw_btn.set_sensitive(net.is_secured());
            let pop_c = popover.clone();
            let ssid_c = net.ssid.clone();
            let ban_c = banner.clone();
            copy_pw_btn.connect_clicked(move |_| {
                pop_c.popdown();
                copy_wifi_password_async(ssid_c.clone(), &ban_c);
            });
            copy_pw_wrap.add_css_class("wifi-known-menu-item");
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
            det_wrap.add_css_class("wifi-known-menu-item");
            menu_box.append(&det_wrap);
            menu_box.append(&GtkBox::builder().css_classes(["wifi-menu-separator"]).build());

            let (forget_wrap, forget_item) = make_popover_menu_row(None, t("settings_wifi.forget_network_ellipsis"));
            let pop_c = popover.clone();
            let ssid_c = net.ssid.clone();
            let ban_c = banner.clone();
            let rel_c = trigger_reload.clone();
            forget_item.connect_clicked(move |_| {
                pop_c.popdown();
                forget_wifi_async(ssid_c.clone(), &ban_c, &rel_c);
            });
            forget_wrap.add_css_class("wifi-known-menu-item");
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

    let mode_dd = MacSelect::new(
        &[
            t("settings_wifi.private_mode_fixed"),
            t("settings_wifi.private_mode_off"),
            t("settings_wifi.private_mode_rotating"),
        ],
        0,
    );
    mode_dd.widget.set_valign(Align::Start);
    mode_row.append(&text_col);
    mode_row.append(&mode_dd.widget);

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
    mode_dd.connect_changed(move |sel| match sel {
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

/// Activa o desactiva «Conexión automática» de un perfil y refresca el panel.
fn set_wifi_autoconnect_async(ssid: String, on: bool, reload: Rc<dyn Fn(bool)>) {
    let (tx, rx) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        let value = if on { "yes" } else { "no" };
        let _ = run_nmcli(&["connection", "modify", "id", &ssid, "connection.autoconnect", value]);
        let _ = tx.send_blocking(());
    });
    glib::spawn_future_local(async move {
        let _ = rx.recv().await;
        reload(false);
    });
}

/// Copia al portapapeles la contraseña guardada de una red y lo avisa en el banner.
fn copy_wifi_password_async(ssid: String, banner: &Label) {
    let b = banner.clone();
    let (tx, rx) = async_channel::bounded::<Result<String, String>>(1);
    std::thread::spawn(move || {
        let res = run_nmcli(&[
            "-s",
            "-g",
            "802-11-wireless-security.psk",
            "connection",
            "show",
            "id",
            &ssid,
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
    // Como en macOS Tahoe: tarjeta con encabezado, nombre, seguridad y contraseña; pie con
    // Cancelar y OK (activo solo cuando los datos permiten conectarse).
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_wifi.hidden_dialog_title"))
        .default_width(400)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row", "wifi-details-row", "wifi-hidden-header"])
        .build();
    let badge = make_squircle_wifi_badge(26, 15, WIFI_BADGE_SQUIRCLE_RADIUS * 0.85);
    badge.set_valign(Align::Start);
    header.append(&badge);
    let header_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    header_text.append(
        &Label::builder()
            .label(t("settings_wifi.hidden_dialog_title"))
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .build(),
    );
    header_text.append(
        &Label::builder()
            .label(t("settings_wifi.hidden_dialog_prompt"))
            .css_classes(["wifi-details-sub", "wifi-hidden-prompt"])
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(40)
            .build(),
    );
    header.append(&header_text);

    let field_row = |title: &str, secret: bool| {
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(16)
            .css_classes(["wifi-pref-row", "wifi-details-row"])
            .build();
        row.append(
            &Label::builder()
                .label(title)
                .css_classes(["wifi-details-title"])
                .xalign(0.0)
                .build(),
        );
        let entry = Entry::builder()
            .xalign(1.0)
            .hexpand(true)
            .visibility(!secret)
            .css_classes(["wifi-details-entry", "wifi-details-entry-strong"])
            .build();
        if secret {
            entry.set_input_purpose(gtk4::InputPurpose::Password);
        }
        row.append(&entry);
        (row, entry)
    };
    let (ssid_row, ssid_entry) = field_row(t("settings_wifi.hidden_network_name"), false);
    let sec_dd = MacSelect::new(
        &[t("settings_wifi.security_none_open"), t("settings_wifi.security_wpa_personal")],
        1,
    )
    .with_separator_before(1);
    let sec_row =
        details_control_row(t("settings_wifi.hidden_security"), None, sec_dd.widget.upcast_ref());
    let (pw_row, pw_entry) = field_row(t("settings_wifi.password_label"), true);
    let show_sw = Switch::builder().active(false).css_classes(["macos-switch"]).build();
    let show_row =
        details_control_row(t("settings_wifi.show_password"), None, show_sw.upcast_ref());

    let card = details_card(&[header, ssid_row, sec_row, pw_row.clone(), show_row.clone()]);
    card.set_margin_top(20);
    card.set_margin_start(20);
    card.set_margin_end(20);
    card.set_margin_bottom(20);

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .css_classes(["wifi-details-footer"])
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_wifi.ok_short"), true, None);
    cancel_wrap.set_width_request(78);
    ok_wrap.set_width_request(78);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);

    // OK se activa con un nombre y, si la red es protegida, una contraseña WPA válida (8–63).
    let update_ok: Rc<dyn Fn()> = {
        let (ssid_e, pw_e, sec, ok_b, ok_w) =
            (ssid_entry.clone(), pw_entry.clone(), sec_dd.clone(), ok_btn.clone(), ok_wrap.clone());
        Rc::new(move || {
            let open = sec.selected() == 0;
            let pw_len = pw_e.text().chars().count();
            let ready =
                !ssid_e.text().trim().is_empty() && (open || (8..=63).contains(&pw_len));
            ok_b.set_sensitive(ready);
            ok_w.set_sensitive(ready);
        })
    };
    update_ok();
    for e in [&ssid_entry, &pw_entry] {
        let u = update_ok.clone();
        e.connect_changed(move |_| u());
    }
    {
        let u = update_ok.clone();
        let (pw_r, show_r) = (pw_row.clone(), show_row.clone());
        sec_dd.connect_changed(move |sel| {
            pw_r.set_visible(sel != 0);
            show_r.set_visible(sel != 0);
            u();
        });
    }
    {
        let pw_e = pw_entry.clone();
        show_sw.connect_state_set(move |_, on| {
            pw_e.set_visibility(on);
            glib::Propagation::Proceed
        });
    }

    let d_cancel = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_cancel));

    let d_join = dialog.clone();
    let ssid_e_c = ssid_entry.clone();
    let sec_dd_c = sec_dd.clone();
    let pw_e_c = pw_entry.clone();
    let ban_c = banner.clone();
    let rel_c = trigger_reload.clone();
    ok_btn.connect_clicked(move |_| {
        let ssid = ssid_e_c.text().trim().to_string();
        if ssid.is_empty() {
            return;
        }
        let open = sec_dd_c.selected() == 0;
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

    let vbox = GtkBox::builder().orientation(Orientation::Vertical).build();
    vbox.append(&card);
    vbox.append(&GtkBox::builder().css_classes(["wifi-details-footer-sep"]).build());
    vbox.append(&footer);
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

/// Ancho del modal de Detalles de una red Wi-Fi (px lógicos, medido de macOS Tahoe).
const WIFI_DETAILS_WIDTH: i32 = 783;
/// Alto del modal de Detalles de una red Wi-Fi.
const WIFI_DETAILS_HEIGHT: i32 = 425;
/// Ancho de la barra lateral del modal de Detalles.
const WIFI_DETAILS_SIDEBAR_WIDTH: i32 = 234;

/// Ajustes de un perfil Wi-Fi de NetworkManager que muestra el modal de Detalles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiConnectionSettings {
    pub autoconnect: bool,
    /// `802-11-wireless.cloned-mac-address`: `stable`, `random`, `permanent`, `preserve` o vacío.
    pub cloned_mac: String,
    pub metered: bool,
    pub ipv4_method: String,
    pub ipv6_method: String,
    pub dns_search: Vec<String>,
    pub mtu: String,
    pub dhcp_client_id: String,
    /// `ipv4.addresses` / `ipv6.addresses` tal cual (lista `dir/prefijo` separada por comas).
    pub ipv4_addresses: String,
    pub ipv4_gateway: String,
    pub ipv6_addresses: String,
    pub ipv6_gateway: String,
    /// Servidores DNS propios del perfil (`ipv4.dns` seguidos de `ipv6.dns`).
    pub dns_servers: Vec<String>,
    /// `ipv4.ignore-auto-dns`: usar solo los servidores propios.
    pub ignore_auto_dns: bool,
}

/// Interpreta la salida de `nmcli -g <campos> connection show id <ssid>` (un valor por línea, en
/// el orden de `WIFI_CONNECTION_FIELDS`).
pub fn parse_wifi_connection_settings(raw: &str) -> WifiConnectionSettings {
    let mut lines = raw.lines().map(|l| l.trim().replace("\\:", ":"));
    let mut next = || lines.next().unwrap_or_default();
    let autoconnect = next() != "no";
    let cloned_mac = next();
    let metered = next() == "yes";
    let ipv4_method = next();
    let ipv6_method = next();
    let dns_search = next()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mtu = next();
    let dhcp_client_id = next();
    let ipv4_addresses = next();
    let ipv4_gateway = next();
    let ipv6_addresses = next();
    let ipv6_gateway = next();
    let split_list = |raw: String| -> Vec<String> {
        raw.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };
    let mut dns_servers = split_list(next());
    dns_servers.extend(split_list(next()));
    let ignore_auto_dns = next() == "yes";
    WifiConnectionSettings {
        dns_servers,
        ignore_auto_dns,
        dhcp_client_id,
        ipv4_addresses,
        ipv4_gateway,
        ipv6_addresses,
        ipv6_gateway,
        autoconnect,
        cloned_mac,
        metered,
        ipv4_method,
        ipv6_method,
        dns_search,
        mtu,
    }
}

const WIFI_CONNECTION_FIELDS: &str = "connection.autoconnect,802-11-wireless.cloned-mac-address,connection.metered,ipv4.method,ipv6.method,ipv4.dns-search,802-11-wireless.mtu,ipv4.dhcp-client-id,ipv4.addresses,ipv4.gateway,ipv6.addresses,ipv6.gateway,ipv4.dns,ipv6.dns,ipv4.ignore-auto-dns";

fn read_wifi_connection_settings(ssid: &str) -> Option<WifiConnectionSettings> {
    run_nmcli(&["-g", WIFI_CONNECTION_FIELDS, "connection", "show", "id", ssid])
        .ok()
        .map(|raw| parse_wifi_connection_settings(&raw))
}

/// Índice del desplegable «Dirección Wi-Fi privada» (Fija, Desactivada, Rotatoria) para un
/// valor de `cloned-mac-address`.
fn private_mode_index(cloned_mac: &str) -> u32 {
    match cloned_mac {
        "stable" => 0,
        "random" => 2,
        _ => 1,
    }
}

/// Máscara de subred en notación decimal para un prefijo CIDR (`24` → `255.255.255.0`).
pub fn ipv4_prefix_to_mask(prefix: u8) -> String {
    let bits: u32 = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix.min(32) as u32) };
    let o = bits.to_be_bytes();
    format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3])
}

/// Fila de ajuste estilo macOS: título, subtítulo opcional y un control a la derecha.
pub(crate) fn details_control_row(title: &str, subtitle: Option<&str>, control: &gtk4::Widget) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(16)
        .css_classes(["wifi-pref-row", "wifi-details-row"])
        .build();
    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    text_col.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    if let Some(sub) = subtitle {
        text_col.append(
            &Label::builder()
                .label(sub)
                .css_classes(["wifi-details-sub"])
                .xalign(0.0)
                .wrap(true)
                .max_width_chars(60)
                .build(),
        );
    }
    control.set_valign(if subtitle.is_some() { Align::Start } else { Align::Center });
    row.append(&text_col);
    row.append(control);
    row
}

/// Fila clave–valor del modal de Detalles (valor gris alineado a la derecha y seleccionable).
pub(crate) fn details_value_row(title: &str, value: &str) -> (GtkBox, Label) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(16)
        .css_classes(["wifi-pref-row", "wifi-details-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let val = Label::builder()
        .label(value)
        .css_classes(["wifi-details-value"])
        .xalign(1.0)
        .selectable(true)
        .wrap(true)
        .justify(gtk4::Justification::Right)
        .build();
    row.append(&val);
    (row, val)
}

/// Tarjeta squircle con filas separadas por una línea fina, como en Ajustes de macOS.
pub(crate) fn details_card(rows: &[GtkBox]) -> Overlay {
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .build();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            let sep = GtkBox::builder().css_classes(["wifi-row-separator"]).build();
            // Entre dos filas sangradas la línea empieza en la sangría, como en macOS.
            let sub = "wifi-details-subrow";
            if row.has_css_class(sub) && rows[i - 1].has_css_class(sub) {
                sep.add_css_class("wifi-details-subsep");
            }
            // El separador desaparece con su fila (filas que dependen del modo elegido).
            row.bind_property("visible", &sep, "visible").sync_create().build();
            card.append(&sep);
        }
        card.append(row);
    }
    wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS)
}

/// Mensaje centrado para las secciones sin ajustes en esta red.
fn details_empty_page(text: &str) -> GtkBox {
    let page = details_page_box();
    page.append(&details_card(&[{
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["wifi-pref-row", "wifi-details-row"])
            .build();
        row.append(
            &Label::builder()
                .label(text)
                .css_classes(["wifi-details-sub"])
                .xalign(0.0)
                .hexpand(true)
                .wrap(true)
                .build(),
        );
        row
    }]));
    page
}

fn details_page_box() -> GtkBox {
    GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(20)
        .margin_bottom(20)
        .margin_start(20)
        .margin_end(20)
        .build()
}

/// Elemento de la barra lateral del modal de Detalles: fondo squircle de acento cuando está
/// seleccionado.
fn details_sidebar_item(
    child: &impl IsA<gtk4::Widget>,
    radius: f64,
    index: usize,
    selected: &Rc<Cell<usize>>,
) -> (Overlay, Button, DrawingArea) {
    let btn = Button::builder()
        .child(child)
        .has_frame(false)
        .css_classes(["wifi-details-nav-btn"])
        .build();
    // Sin `hexpand`/`vexpand`: se propagarían a la barra lateral, que se estiraría a lo ancho
    // y repartiría el alto sobrante entre sus elementos. El fondo ocupa igual todo el `Overlay`.
    let bg = DrawingArea::new();
    bg.set_can_target(false);
    crate::register_accent_draw_area(&bg);
    let sel = selected.clone();
    bg.set_draw_func(move |_, cr, w, h| {
        if sel.get() != index || w <= 2 || h <= 2 {
            return;
        }
        let (r, g, b) = crate::accent_color();
        let _ = cr.save();
        crate::squircle_path(cr, w as f64, h as f64, radius);
        cr.set_source_rgb(r, g, b);
        let _ = cr.fill();
        let _ = cr.restore();
    });
    let overlay = Overlay::new();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&btn);
    overlay.set_measure_overlay(&btn, true);
    (overlay, btn, bg)
}

/// Selector emergente estilo macOS (pop-up button): el botón muestra la opción elegida y un
/// círculo con ⌃⌄; el menú se abre encima con la opción elegida justo sobre el botón y una ✓.
pub(crate) struct MacSelect {
    pub widget: Button,
    value: Label,
    popover: Popover,
    items: Vec<String>,
    /// Opciones que solo se muestran como valor actual (no aparecen en el menú).
    hidden: RefCell<Vec<bool>>,
    /// Índices delante de los que el menú dibuja un separador.
    separators_before: RefCell<Vec<usize>>,
    selected: Cell<u32>,
    on_changed: RefCell<Vec<Rc<dyn Fn(u32)>>>,
}

impl MacSelect {
    pub fn new(items: &[&str], selected: u32) -> Rc<Self> {
        let value = Label::builder()
            .label(items.get(selected as usize).copied().unwrap_or(""))
            .css_classes(["mac-select-value"])
            .xalign(1.0)
            .build();
        let chevrons = DrawingArea::new();
        chevrons.set_content_width(20);
        chevrons.set_content_height(20);
        chevrons.set_valign(Align::Center);
        chevrons.set_draw_func(|area, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            let dark = libadwaita::StyleManager::default().is_dark();
            let fg = area.color();
            // Con el cursor encima el fondo lo pone el botón y el círculo desaparece.
            let hovered = area
                .ancestor(Button::static_type())
                .is_some_and(|b| b.is_sensitive() && b.state_flags().contains(StateFlags::PRELIGHT));
            if !hovered {
                cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.06);
                }
                let _ = cr.fill();
            }
            cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.85);
            cr.set_line_width(1.5);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            let (cx, cy) = (w / 2.0, h / 2.0);
            cr.move_to(cx - 3.0, cy - 2.0);
            cr.line_to(cx, cy - 5.0);
            cr.line_to(cx + 3.0, cy - 2.0);
            cr.move_to(cx - 3.0, cy + 2.0);
            cr.line_to(cx, cy + 5.0);
            cr.line_to(cx + 3.0, cy + 2.0);
            let _ = cr.stroke();
        });
        let content = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .build();
        content.append(&value);
        content.append(&chevrons);
        let widget = Button::builder()
            .child(&content)
            .has_frame(false)
            .valign(Align::Center)
            .css_classes(["mac-select"])
            .build();
        let chev_c = chevrons.clone();
        widget.connect_state_flags_changed(move |_, _| chev_c.queue_draw());
        let popover = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .position(gtk4::PositionType::Right)
            .css_classes(["wifi-macos-popover", "mac-select-popover", "mac-menu"])
            .build();
        popover.set_parent(&widget);
        let pop_c = popover.clone();
        widget.connect_destroy(move |_| pop_c.unparent());
        let select = Rc::new(Self {
            widget,
            value,
            popover,
            items: items.iter().map(|s| s.to_string()).collect(),
            hidden: RefCell::new(vec![false; items.len()]),
            separators_before: RefCell::new(Vec::new()),
            selected: Cell::new(selected),
            on_changed: RefCell::new(Vec::new()),
        });
        // El botón mantiene vivo su selector (quien lo crea puede no guardar el `Rc`); el ciclo
        // se rompe al destruir el botón.
        let holder: Rc<RefCell<Option<Rc<MacSelect>>>> = Rc::new(RefCell::new(Some(select.clone())));
        let holder_click = holder.clone();
        select.widget.connect_clicked(move |_| {
            let s = holder_click.borrow().clone();
            if let Some(s) = s {
                s.open_menu();
            }
        });
        select.widget.connect_destroy(move |_| {
            holder.borrow_mut().take();
        });
        select
    }

    /// Oculta del menú la opción `index` (sigue pudiendo mostrarse como valor actual).
    pub fn with_hidden(self: Rc<Self>, index: usize) -> Rc<Self> {
        if let Some(h) = self.hidden.borrow_mut().get_mut(index) {
            *h = true;
        }
        self
    }

    /// Dibuja un separador en el menú antes de la opción `index`.
    pub fn with_separator_before(self: Rc<Self>, index: usize) -> Rc<Self> {
        self.separators_before.borrow_mut().push(index);
        self
    }

    pub fn selected(&self) -> u32 {
        self.selected.get()
    }

    pub fn set_selected(&self, index: u32) {
        if index as usize >= self.items.len() {
            return;
        }
        self.value.set_label(&self.items[index as usize]);
        let changed = self.selected.replace(index) != index;
        if changed {
            let cbs: Vec<_> = self.on_changed.borrow().clone();
            for cb in cbs {
                cb(index);
            }
        }
    }

    pub fn connect_changed(&self, f: impl Fn(u32) + 'static) {
        self.on_changed.borrow_mut().push(Rc::new(f));
    }

    pub fn set_sensitive(&self, sensitive: bool) {
        self.widget.set_sensitive(sensitive);
    }

    fn open_menu(self: &Rc<Self>) {
        let menu = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .css_classes(["mac-select-menu"])
            .build();
        let current = self.selected.get() as usize;
        let mut selected_row: Option<gtk4::Widget> = None;
        for (i, item) in self.items.iter().enumerate() {
            if self.hidden.borrow()[i] {
                continue;
            }
            if self.separators_before.borrow().contains(&i) {
                menu.append(&GtkBox::builder().css_classes(["mac-select-separator"]).build());
            }
            let (row, btn) = make_popover_action_row(item, true, (i == current).then_some("✓"));
            btn.add_css_class("mac-select-item");
            let weak = Rc::downgrade(self);
            btn.connect_clicked(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.popover.popdown();
                    s.set_selected(i as u32);
                }
            });
            if i == current {
                selected_row = Some(row.clone().upcast());
            }
            menu.append(&row);
        }
        self.popover.set_child(Some(&menu));

        // Como en macOS: el texto del menú queda alineado con el del botón y la opción elegida
        // queda sobre el botón (el menú se centra verticalmente en el botón y se desplaza).
        let bh = self.widget.height().max(1);
        let (_, menu_h, _, _) = menu.measure(Orientation::Vertical, -1);
        let mut y_sel = None;
        let mut y = 0;
        let mut child = menu.first_child();
        while let Some(c) = child {
            let (_, h, _, _) = c.measure(Orientation::Vertical, -1);
            if selected_row.as_ref() == Some(&c) {
                y_sel = Some(y + h / 2);
            }
            y += h;
            child = c.next_sibling();
        }
        let text_x = self
            .value
            .compute_point(&self.widget, &gtk4::graphene::Point::new(0.0, 0.0))
            .map(|p| p.x() as i32)
            .unwrap_or(0);
        // Relleno del menú (`.mac-menu`) + relleno de la fila + columna de la ✓ + separación.
        let text_inset = 5 + 8 + 14 + 6;
        self.popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(
            text_x - text_inset - 1,
            bh / 2,
            1,
            1,
        )));
        let dy = y_sel.map(|ys| menu_h / 2 - ys).unwrap_or(0);
        self.popover.set_offset(0, dy);
        self.popover.popup();
    }
}

/// Lista editable estilo macOS (Servidores DNS, Dominios de búsqueda): filas con separadores y
/// una barra inferior con «+» y «−». Sin valores propios muestra en gris los automáticos (DHCP)
/// o un texto vacío centrado.
pub(crate) struct DetailsEditableList {
    pub card: Overlay,
    list: GtkBox,
    minus: Button,
    auto_values: Vec<String>,
    placeholder: String,
    validate: fn(&str) -> bool,
    values: RefCell<Vec<String>>,
    selected: Cell<Option<usize>>,
    editing: Cell<bool>,
}

impl DetailsEditableList {
    pub fn new(
        auto_values: Vec<String>,
        placeholder: &str,
        min_list_height: i32,
        editable: bool,
        validate: fn(&str) -> bool,
    ) -> Rc<Self> {
        let card = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .css_classes(["wifi-card-compact"])
            .build();
        let list = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .height_request(min_list_height)
            .css_classes(["details-list"])
            .build();
        let toolbar = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(0)
            .css_classes(["details-list-toolbar"])
            .build();
        let plus = Button::builder()
            .label("+")
            .has_frame(false)
            .sensitive(editable)
            .css_classes(["details-list-tool"])
            .build();
        let minus = Button::builder()
            .label("−")
            .has_frame(false)
            .sensitive(false)
            .css_classes(["details-list-tool"])
            .build();
        toolbar.append(&plus);
        toolbar.append(&GtkBox::builder().css_classes(["details-list-tool-sep"]).build());
        toolbar.append(&minus);
        card.append(&list);
        card.append(&toolbar);
        let this = Rc::new(Self {
            card: wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS),
            list,
            minus,
            auto_values,
            placeholder: placeholder.to_string(),
            validate,
            values: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            editing: Cell::new(false),
        });
        let w = Rc::downgrade(&this);
        plus.connect_clicked(move |_| {
            if let Some(l) = w.upgrade() {
                l.start_adding();
            }
        });
        let w = Rc::downgrade(&this);
        this.minus.connect_clicked(move |_| {
            if let Some(l) = w.upgrade() {
                if let Some(i) = l.selected.take() {
                    let mut v = l.values.borrow_mut();
                    if i < v.len() {
                        v.remove(i);
                    }
                }
                l.rebuild();
            }
        });
        this.rebuild();
        this
    }

    pub fn values(&self) -> Vec<String> {
        self.values.borrow().clone()
    }

    pub fn set_values(self: &Rc<Self>, values: Vec<String>) {
        *self.values.borrow_mut() = values;
        self.selected.set(None);
        self.rebuild();
    }

    fn row_box() -> GtkBox {
        GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["details-list-row"])
            .build()
    }

    fn append_row(&self, row: &impl IsA<gtk4::Widget>) {
        if self.list.first_child().is_some() {
            self.list
                .append(&GtkBox::builder().css_classes(["wifi-row-separator"]).build());
        }
        self.list.append(row);
    }

    fn rebuild(self: &Rc<Self>) {
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        self.editing.set(false);
        let values = self.values.borrow().clone();
        if values.is_empty() {
            if self.auto_values.is_empty() {
                let row = Self::row_box();
                row.append(
                    &Label::builder()
                        .label(&self.placeholder)
                        .css_classes(["wifi-details-value"])
                        .hexpand(true)
                        .xalign(0.5)
                        .build(),
                );
                self.append_row(&row);
            } else {
                for v in &self.auto_values {
                    let row = Self::row_box();
                    row.append(
                        &Label::builder()
                            .label(v)
                            .css_classes(["wifi-details-value"])
                            .xalign(0.0)
                            .selectable(true)
                            .build(),
                    );
                    self.append_row(&row);
                }
            }
        } else {
            for (i, v) in values.iter().enumerate() {
                let lbl = Label::builder()
                    .label(v)
                    .css_classes(["wifi-details-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .build();
                let btn = Button::builder()
                    .child(&lbl)
                    .has_frame(false)
                    .css_classes(["details-list-item"])
                    .build();
                if self.selected.get() == Some(i) {
                    btn.add_css_class("selected");
                }
                let w = Rc::downgrade(self);
                btn.connect_clicked(move |_| {
                    if let Some(l) = w.upgrade() {
                        l.selected.set(if l.selected.get() == Some(i) { None } else { Some(i) });
                        l.rebuild();
                    }
                });
                self.append_row(&btn);
            }
        }
        self.minus.set_sensitive(self.selected.get().is_some());
    }

    /// «+»: añade una fila con un campo de texto; Intro o perder el foco la confirma.
    fn start_adding(self: &Rc<Self>) {
        if self.editing.get() {
            return;
        }
        // Al empezar la lista propia desaparecen los valores automáticos (como en macOS).
        if self.values.borrow().is_empty() {
            while let Some(c) = self.list.first_child() {
                self.list.remove(&c);
            }
        }
        self.editing.set(true);
        let entry = Entry::builder()
            .hexpand(true)
            .css_classes(["wifi-details-entry", "details-list-entry"])
            .build();
        let row = Self::row_box();
        row.append(&entry);
        self.append_row(&row);
        entry.grab_focus();
        let done = Rc::new(Cell::new(false));
        let commit = {
            let w = Rc::downgrade(self);
            let done = done.clone();
            move |e: &Entry| {
                if done.replace(true) {
                    return;
                }
                let Some(l) = w.upgrade() else { return };
                let text = e.text().trim().to_string();
                if !text.is_empty() && (l.validate)(&text) && !l.values.borrow().contains(&text) {
                    l.values.borrow_mut().push(text);
                }
                let l2 = l.clone();
                // Reconstruir fuera del manejador de la señal del propio campo.
                glib::idle_add_local_once(move || l2.rebuild());
            }
        };
        let commit_a = commit.clone();
        entry.connect_activate(move |e| commit_a(e));
        let focus = gtk4::EventControllerFocus::new();
        let entry_f = entry.clone();
        focus.connect_leave(move |_| commit(&entry_f));
        entry.add_controller(focus);
    }
}

fn is_ip_address(s: &str) -> bool {
    s.parse::<std::net::IpAddr>().is_ok()
}

fn is_search_domain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Encabezado de sección del modal de Detalles (título en negrita y subtítulo opcional).
fn details_section_header(title: &str, subtitle: Option<&str>) -> GtkBox {
    let b = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .css_classes(["wifi-details-section-header"])
        .build();
    b.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-details-section-title"])
            .xalign(0.0)
            .build(),
    );
    if let Some(sub) = subtitle {
        b.append(
            &Label::builder()
                .label(sub)
                .css_classes(["wifi-details-sub"])
                .xalign(0.0)
                .wrap(true)
                .build(),
        );
    }
    b
}

/// Configuración de Samba (`/etc/samba/smb.conf`) que equivale a la página WINS de macOS.
const SMB_CONF_PATH: &str = "/etc/samba/smb.conf";
/// Longitud máxima de un nombre NetBIOS o de un grupo de trabajo.
const NETBIOS_MAX_LEN: usize = 15;

/// Valores de `[global]` de `smb.conf` que edita la página WINS (`None` = no definidos).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmbGlobalSettings {
    pub netbios_name: Option<String>,
    pub workgroup: Option<String>,
    pub wins_servers: Vec<String>,
}

/// Clave de `smb.conf` normalizada (Samba ignora mayúsculas y espacios: `netbios name`
/// = `NetBIOSName`).
fn smb_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn smb_section(line: &str) -> Option<String> {
    let l = line.trim();
    (l.starts_with('[') && l.ends_with(']')).then(|| l[1..l.len() - 1].trim().to_ascii_lowercase())
}

pub fn parse_smb_global(raw: &str) -> SmbGlobalSettings {
    let mut out = SmbGlobalSettings::default();
    let mut in_global = false;
    for line in raw.lines() {
        if let Some(sec) = smb_section(line) {
            in_global = sec == "global";
            continue;
        }
        let l = line.trim();
        if !in_global || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        let v = v.trim().to_string();
        match smb_key(k).as_str() {
            "netbiosname" if !v.is_empty() => out.netbios_name = Some(v),
            "workgroup" if !v.is_empty() => out.workgroup = Some(v),
            "winsserver" => {
                out.wins_servers = v
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            }
            _ => {}
        }
    }
    out
}

/// Devuelve `raw` con `netbios name`, `workgroup` y `wins server` de `[global]` sustituidos por
/// `new` (se eliminan los que quedan vacíos y se añaden los que faltan); el resto no cambia.
pub fn update_smb_global(raw: &str, new: &SmbGlobalSettings) -> String {
    let wanted: [(&str, &str, Option<String>); 3] = [
        ("netbiosname", "netbios name", new.netbios_name.clone()),
        ("workgroup", "workgroup", new.workgroup.clone()),
        (
            "winsserver",
            "wins server",
            (!new.wins_servers.is_empty()).then(|| new.wins_servers.join(" ")),
        ),
    ];
    let mut written = [false; 3];
    let mut out: Vec<String> = Vec::new();
    let mut in_global = false;
    let mut saw_global = false;
    let flush = |out: &mut Vec<String>, written: &mut [bool; 3]| {
        for (i, (_, name, val)) in wanted.iter().enumerate() {
            if !written[i] {
                if let Some(v) = val {
                    out.push(format!("\t{name} = {v}"));
                }
                written[i] = true;
            }
        }
    };
    for line in raw.lines() {
        if let Some(sec) = smb_section(line) {
            if in_global {
                // Las claves que faltan van al final de [global], antes de la línea en blanco.
                let mut trailing = Vec::new();
                while out.last().is_some_and(|l| l.trim().is_empty()) {
                    trailing.push(out.pop().unwrap_or_default());
                }
                flush(&mut out, &mut written);
                out.extend(trailing);
            }
            in_global = sec == "global";
            saw_global |= in_global;
            out.push(line.to_string());
            continue;
        }
        if in_global {
            let l = line.trim();
            if !l.starts_with('#') && !l.starts_with(';') {
                if let Some((k, _)) = l.split_once('=') {
                    let key = smb_key(k);
                    if let Some(i) = wanted.iter().position(|(nk, _, _)| *nk == key) {
                        if !written[i] {
                            if let Some(v) = &wanted[i].2 {
                                let indent: String =
                                    line.chars().take_while(|c| c.is_whitespace()).collect();
                                out.push(format!("{indent}{} = {v}", wanted[i].1));
                            }
                            written[i] = true;
                        }
                        continue;
                    }
                }
            }
        }
        out.push(line.to_string());
    }
    if in_global {
        flush(&mut out, &mut written);
    }
    if !saw_global {
        let mut head = vec!["[global]".to_string()];
        flush(&mut head, &mut written);
        head.push(String::new());
        head.extend(out);
        out = head;
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// Nombre NetBIOS por omisión de Samba: el nombre del equipo en mayúsculas, sin dominio y
/// recortado a 15 caracteres.
fn default_netbios_name() -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .unwrap_or_default();
    host.trim()
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
        .chars()
        .take(NETBIOS_MAX_LEN)
        .collect()
}

fn is_netbios_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= NETBIOS_MAX_LEN
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Escribe `smb.conf` con privilegios (pkexec pide la contraseña). Bloqueante: llamar en un hilo.
fn write_smb_conf_privileged(content: &str) -> Result<(), String> {
    install_file_privileged(SMB_CONF_PATH, content)
}

/// Escribe un archivo de sistema (root, 644) con `pkexec install`.
fn install_file_privileged(path: &str, content: &str) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("malus-priv-{}.tmp", std::process::id()));
    std::fs::write(&tmp, content).map_err(|e| e.to_string())?;
    let status = Command::new("pkexec")
        .args(["install", "-m", "644", "-o", "root", "-g", "root"])
        .arg(&tmp)
        .arg(path)
        .status();
    let _ = std::fs::remove_file(&tmp);
    pkexec_result(status)
}

fn remove_file_privileged(path: &str) -> Result<(), String> {
    pkexec_result(Command::new("pkexec").args(["rm", "-f", path]).status())
}

fn pkexec_result(status: std::io::Result<std::process::ExitStatus>) -> Result<(), String> {
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("pkexec: {s}")),
        Err(e) => Err(e.to_string()),
    }
}

/// Métodos IPv6 de NetworkManager en el orden del menú «Configurar IPv6» (el último,
/// Desactivado, solo se muestra como valor actual: macOS no lo ofrece en el menú).
const IPV6_METHODS: [&str; 4] = ["auto", "manual", "link-local", "disabled"];

/// Opción de «Configurar IPv4»: 0 Usar DHCP, 1 Usar DHCP con dirección manual (DHCP más una
/// dirección fija adicional), 2 Manualmente, 3 Desactivado.
fn ipv4_method_index(method: &str, addresses: &str) -> u32 {
    match method {
        "manual" => 2,
        "disabled" => 3,
        _ if !addresses.trim().is_empty() => 1,
        _ => 0,
    }
}

fn ipv6_method_index(method: &str) -> u32 {
    match method {
        "manual" => 1,
        "link-local" => 2,
        "disabled" | "ignore" => 3,
        _ => 0,
    }
}

/// Prefijo CIDR de una máscara decimal (`255.255.255.0` → `24`); `None` si no es contigua.
pub fn ipv4_mask_to_prefix(mask: &str) -> Option<u8> {
    let bits = u32::from(mask.trim().parse::<std::net::Ipv4Addr>().ok()?);
    let prefix = bits.leading_ones();
    if bits.checked_shl(prefix).unwrap_or(0) != 0 {
        return None;
    }
    Some(prefix as u8)
}

/// Separa `dirección/prefijo` (el primero de una lista separada por comas de nmcli).
fn split_first_cidr(list: &str) -> (String, Option<u8>) {
    let first = list.split(',').next().unwrap_or("").trim();
    match first.split_once('/') {
        Some((a, p)) => (a.to_string(), p.parse().ok()),
        None => (first.to_string(), None),
    }
}

// ---------- Proxies ----------
//
// En macOS los proxies pertenecen al servicio Wi-Fi (no a cada red), así que se guardan en la
// configuración de proxy del sistema (`org.gnome.system.proxy`), la que leen las apps GIO,
// Chromium, Firefox («usar proxy del sistema») y libproxy. Ese esquema solo guarda credenciales
// para HTTP; las de HTTPS y SOCKS van al llavero (Secret Service) mediante `secret-tool`.

const PROXY_SCHEMA: &str = "org.gnome.system.proxy";
const PROXY_SECRET_SERVICE: &str = "malus-de-proxy";
/// Entrada de `ignore-hosts` que Chromium interpreta como «nombres de servidor sin punto».
const PROXY_SIMPLE_HOSTS: &str = "<local>";

/// Servidor proxy manual tal como se muestra en el modal.
#[derive(Clone, Debug, Default, PartialEq)]
struct ProxyServer {
    enabled: bool,
    host: String,
    port: i32,
    auth: bool,
    user: String,
    password: String,
}

/// Ajustes de la página Proxies.
#[derive(Clone, Debug, Default, PartialEq)]
struct ProxySettings {
    auto_discovery: bool,
    auto_config: bool,
    pac_url: String,
    http: ProxyServer,
    https: ProxyServer,
    socks: ProxyServer,
    exclude_simple: bool,
    bypass: Vec<String>,
}

/// Valores de `org.gnome.system.proxy` y sus subesquemas que usa el modal.
#[derive(Clone, Debug, Default, PartialEq)]
struct GnomeProxy {
    mode: String,
    autoconfig_url: String,
    ignore_hosts: Vec<String>,
    http_host: String,
    http_port: i32,
    http_enabled: bool,
    http_use_auth: bool,
    http_user: String,
    http_password: String,
    https_host: String,
    https_port: i32,
    socks_host: String,
    socks_port: i32,
}

impl GnomeProxy {
    fn available() -> bool {
        let Some(source) = gtk4::gio::SettingsSchemaSource::default() else {
            return false;
        };
        ["", ".http", ".https", ".socks"]
            .iter()
            .all(|sub| source.lookup(&format!("{PROXY_SCHEMA}{sub}"), true).is_some())
    }

    fn read() -> Option<Self> {
        if !Self::available() {
            return None;
        }
        use gtk4::gio::Settings;
        let root = Settings::new(PROXY_SCHEMA);
        let http = Settings::new(&format!("{PROXY_SCHEMA}.http"));
        let https = Settings::new(&format!("{PROXY_SCHEMA}.https"));
        let socks = Settings::new(&format!("{PROXY_SCHEMA}.socks"));
        Some(Self {
            mode: root.string("mode").to_string(),
            autoconfig_url: root.string("autoconfig-url").to_string(),
            ignore_hosts: root.strv("ignore-hosts").iter().map(|s| s.to_string()).collect(),
            http_host: http.string("host").to_string(),
            http_port: http.int("port"),
            http_enabled: http.boolean("enabled"),
            http_use_auth: http.boolean("use-authentication"),
            http_user: http.string("authentication-user").to_string(),
            http_password: http.string("authentication-password").to_string(),
            https_host: https.string("host").to_string(),
            https_port: https.int("port"),
            socks_host: socks.string("host").to_string(),
            socks_port: socks.int("port"),
        })
    }

    fn write(&self) -> Result<(), String> {
        use gtk4::gio::Settings;
        let root = Settings::new(PROXY_SCHEMA);
        let http = Settings::new(&format!("{PROXY_SCHEMA}.http"));
        let https = Settings::new(&format!("{PROXY_SCHEMA}.https"));
        let socks = Settings::new(&format!("{PROXY_SCHEMA}.socks"));
        // Los servidores primero y el modo al final: las apps reaccionan al cambio de modo.
        for s in [&http, &https, &socks, &root] {
            s.delay();
        }
        let hosts: Vec<&str> = self.ignore_hosts.iter().map(String::as_str).collect();
        let results = [
            http.set_string("host", &self.http_host),
            http.set_int("port", self.http_port),
            http.set_boolean("enabled", self.http_enabled),
            http.set_boolean("use-authentication", self.http_use_auth),
            http.set_string("authentication-user", &self.http_user),
            http.set_string("authentication-password", &self.http_password),
            https.set_string("host", &self.https_host),
            https.set_int("port", self.https_port),
            socks.set_string("host", &self.socks_host),
            socks.set_int("port", self.socks_port),
            root.set_boolean("use-same-proxy", false),
            root.set_strv("ignore-hosts", hosts.as_slice()),
            root.set_string("autoconfig-url", &self.autoconfig_url),
            root.set_string("mode", &self.mode),
        ];
        let failed = results.iter().find_map(|r| r.as_ref().err().map(|e| e.to_string()));
        if let Some(err) = failed {
            for s in [&http, &https, &socks, &root] {
                s.revert();
            }
            return Err(err);
        }
        for s in [&http, &https, &socks, &root] {
            s.apply();
        }
        Settings::sync();
        Ok(())
    }
}

/// Interpreta la configuración del sistema como los interruptores de macOS.
fn proxy_settings_from_gnome(g: &GnomeProxy) -> ProxySettings {
    let manual = g.mode == "manual";
    let auto = g.mode == "auto";
    let server = |host: &str, port: i32| ProxyServer {
        enabled: manual && !host.is_empty(),
        host: host.to_string(),
        port,
        ..Default::default()
    };
    let mut http = server(&g.http_host, g.http_port);
    http.auth = g.http_use_auth;
    http.user = g.http_user.clone();
    http.password = g.http_password.clone();
    ProxySettings {
        auto_discovery: auto && g.autoconfig_url.is_empty(),
        auto_config: auto && !g.autoconfig_url.is_empty(),
        pac_url: g.autoconfig_url.clone(),
        http,
        https: server(&g.https_host, g.https_port),
        socks: server(&g.socks_host, g.socks_port),
        exclude_simple: g.ignore_hosts.iter().any(|h| h == PROXY_SIMPLE_HOSTS),
        bypass: g
            .ignore_hosts
            .iter()
            .filter(|h| *h != PROXY_SIMPLE_HOSTS)
            .cloned()
            .collect(),
    }
}

/// Lleva los interruptores a la configuración del sistema. GNOME tiene un solo modo: la
/// configuración automática (PAC) gana a la detección (WPAD), y ambas a los proxies manuales.
fn proxy_settings_to_gnome(s: &ProxySettings) -> GnomeProxy {
    let any_manual = [&s.http, &s.https, &s.socks].iter().any(|p| p.enabled);
    let mode = if s.auto_config || s.auto_discovery {
        "auto"
    } else if any_manual {
        "manual"
    } else {
        "none"
    };
    let host = |p: &ProxyServer| if p.enabled { p.host.clone() } else { String::new() };
    let mut ignore_hosts = s.bypass.clone();
    if s.exclude_simple {
        ignore_hosts.push(PROXY_SIMPLE_HOSTS.to_string());
    }
    GnomeProxy {
        mode: mode.to_string(),
        // Solo con la detección: la URL vacía es lo que hace que libproxy use WPAD.
        autoconfig_url: if s.auto_discovery && !s.auto_config { String::new() } else { s.pac_url.clone() },
        ignore_hosts,
        http_host: host(&s.http),
        http_port: s.http.port,
        http_enabled: mode == "manual" && s.http.enabled,
        http_use_auth: s.http.auth,
        http_user: s.http.user.clone(),
        http_password: s.http.password.clone(),
        https_host: host(&s.https),
        https_port: s.https.port,
        socks_host: host(&s.socks),
        socks_port: s.socks.port,
    }
}

/// Lista de servidores y dominios excluidos: separados por comas, espacios o saltos de línea.
fn parse_proxy_bypass(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != PROXY_SIMPLE_HOSTS)
        .map(String::from)
        .collect()
}

fn is_proxy_host(host: &str) -> bool {
    !host.is_empty() && !host.contains(char::is_whitespace) && !host.contains("://")
}

fn is_pac_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    !url.contains(char::is_whitespace)
        && ["http://", "https://", "file://"]
            .iter()
            .any(|p| lower.starts_with(p) && lower.len() > p.len())
}

/// Credenciales de HTTPS o SOCKS guardadas en el llavero (`usuario\ncontraseña`).
fn read_proxy_secret(protocol: &str) -> Option<(String, String)> {
    let out = std::process::Command::new("secret-tool")
        .args(["lookup", "service", PROXY_SECRET_SERVICE, "protocol", protocol])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout).to_string();
    let (user, pass) = raw.split_once('\n')?;
    Some((user.to_string(), pass.to_string()))
}

fn write_proxy_secret(protocol: &str, cred: Option<&(String, String)>) -> Result<(), String> {
    use std::io::Write;
    let mut cmd = std::process::Command::new("secret-tool");
    match cred {
        Some(_) => cmd.args([
            "store",
            "--label",
            &format!("Malus DE proxy ({})", protocol.to_ascii_uppercase()),
            "service",
            PROXY_SECRET_SERVICE,
            "protocol",
            protocol,
        ]),
        None => cmd.args(["clear", "service", PROXY_SECRET_SERVICE, "protocol", protocol]),
    };
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("secret-tool: {e}"))?;
    if let (Some((user, pass)), Some(mut stdin)) = (cred, child.stdin.take()) {
        stdin
            .write_all(format!("{user}\n{pass}").as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    // `clear` sin nada guardado también termina bien; cualquier otro fallo se informa.
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Fila secundaria (sangrada) con un campo de texto alineado a la derecha.
fn details_entry_row(title: &str, placeholder: &str, secret: bool) -> (GtkBox, Entry) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(16)
        .css_classes(["wifi-pref-row", "wifi-details-row", "wifi-details-subrow"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .build(),
    );
    let entry = Entry::builder()
        .placeholder_text(placeholder)
        .xalign(1.0)
        .hexpand(true)
        .visibility(!secret)
        .css_classes(["wifi-details-entry", "wifi-details-entry-strong"])
        .build();
    if secret {
        entry.set_input_purpose(gtk4::InputPurpose::Password);
    }
    entry.connect_changed(|e| e.remove_css_class("error"));
    row.append(&entry);
    (row, entry)
}

/// Tarjeta de un proxy manual: interruptor, servidor, puerto y credenciales opcionales.
struct ProxyServerUi {
    card: Overlay,
    enabled: Switch,
    host: Entry,
    port: Entry,
    auth: Switch,
    user: Entry,
    password: Entry,
    refresh: Rc<dyn Fn()>,
}

impl ProxyServerUi {
    fn new(title: &str, s: &ProxyServer) -> Self {
        let enabled = Switch::builder().active(s.enabled).css_classes(["macos-switch"]).build();
        let header = details_control_row(title, None, enabled.upcast_ref());
        let (host_row, host) =
            details_entry_row(t("settings_wifi.proxy_server"), t("settings_wifi.proxy_server"), false);
        host.set_text(&s.host);
        let (port_row, port) =
            details_entry_row(t("settings_wifi.proxy_port"), t("settings_wifi.proxy_port"), false);
        port.set_input_purpose(gtk4::InputPurpose::Digits);
        port.set_max_length(5);
        if s.port > 0 {
            port.set_text(&s.port.to_string());
        }
        let auth = Switch::builder().active(s.auth).css_classes(["macos-switch"]).build();
        let auth_row = details_control_row(
            t("settings_wifi.proxy_requires_password"),
            Some(t("settings_wifi.proxy_password_warning")),
            auth.upcast_ref(),
        );
        auth_row.add_css_class("wifi-details-subrow");
        let (user_row, user) =
            details_entry_row(t("settings_wifi.proxy_username"), t("settings_wifi.proxy_username"), false);
        user.set_text(&s.user);
        let (pass_row, password) =
            details_entry_row(t("settings_wifi.proxy_password"), t("settings_wifi.proxy_password"), true);
        password.set_text(&s.password);
        let card = details_card(&[
            header,
            host_row.clone(),
            port_row.clone(),
            auth_row.clone(),
            user_row.clone(),
            pass_row.clone(),
        ]);
        let refresh: Rc<dyn Fn()> = {
            let (en, au) = (enabled.clone(), auth.clone());
            Rc::new(move || {
                let on = en.is_active();
                for r in [&host_row, &port_row, &auth_row] {
                    r.set_visible(on);
                }
                for r in [&user_row, &pass_row] {
                    r.set_visible(on && au.is_active());
                }
            })
        };
        refresh();
        for sw in [&enabled, &auth] {
            let r = refresh.clone();
            sw.connect_state_set(move |_, _| {
                r();
                glib::Propagation::Proceed
            });
        }
        Self { card, enabled, host, port, auth, user, password, refresh }
    }

    fn set_credentials(&self, cred: Option<&(String, String)>) {
        self.auth.set_active(cred.is_some());
        if let Some((u, p)) = cred {
            self.user.set_text(u);
            self.password.set_text(p);
        }
        (self.refresh)();
    }

    fn value(&self) -> ProxyServer {
        ProxyServer {
            enabled: self.enabled.is_active(),
            host: self.host.text().trim().to_string(),
            port: self.port.text().trim().parse().unwrap_or(0),
            auth: self.auth.is_active(),
            user: self.user.text().to_string(),
            password: self.password.text().to_string(),
        }
    }

    /// Credenciales para el llavero (solo si el proxy y la contraseña están activados).
    fn credentials(&self) -> Option<(String, String)> {
        let v = self.value();
        (v.enabled && v.auth).then_some((v.user, v.password))
    }

    /// Marca en rojo el servidor o el puerto que no son válidos.
    fn validate(&self) -> bool {
        if !self.enabled.is_active() {
            return true;
        }
        let v = self.value();
        let mut ok = true;
        if !is_proxy_host(&v.host) {
            self.host.add_css_class("error");
            ok = false;
        }
        if !(1..=65535).contains(&v.port) {
            self.port.add_css_class("error");
            ok = false;
        }
        ok
    }
}

/// Página Proxies del modal de Detalles.
struct WifiProxyPage {
    page: GtkBox,
    loaded: GnomeProxy,
    discovery: Switch,
    auto_config: Switch,
    pac_url: Entry,
    http: ProxyServerUi,
    https: ProxyServerUi,
    socks: ProxyServerUi,
    exclude_simple: Switch,
    bypass: gtk4::TextView,
    /// Credenciales de HTTPS y SOCKS tal como estaban en el llavero al abrir el modal.
    secrets: Rc<RefCell<[Option<(String, String)>; 2]>>,
}

impl WifiProxyPage {
    fn new(loaded: GnomeProxy) -> Rc<Self> {
        let s = proxy_settings_from_gnome(&loaded);
        let page = details_page_box();
        let switch = |on: bool| Switch::builder().active(on).css_classes(["macos-switch"]).build();

        let discovery = switch(s.auto_discovery);
        page.append(&details_card(&[details_control_row(
            t("settings_wifi.proxy_auto_discovery"),
            None,
            discovery.upcast_ref(),
        )]));

        // Configuración automática: URL del archivo .pac.
        let auto_config = switch(s.auto_config);
        let file_row = GtkBox::builder()
            .css_classes(["wifi-pref-row", "wifi-details-row", "wifi-details-subrow"])
            .build();
        file_row.append(
            &Label::builder()
                .label(t("settings_wifi.proxy_config_file"))
                .css_classes(["wifi-details-title"])
                .xalign(0.0)
                .build(),
        );
        let (url_row, pac_url) =
            details_entry_row(t("settings_wifi.proxy_url"), t("settings_wifi.proxy_url"), false);
        pac_url.set_input_purpose(gtk4::InputPurpose::Url);
        pac_url.set_text(&s.pac_url);
        let note_row = GtkBox::builder()
            .css_classes(["wifi-pref-row", "wifi-details-row", "wifi-details-subrow"])
            .build();
        note_row.append(
            &Label::builder()
                .label(t("settings_wifi.proxy_pac_note"))
                .css_classes(["wifi-details-sub"])
                .xalign(0.0)
                .hexpand(true)
                .wrap(true)
                .build(),
        );
        page.append(&details_card(&[
            details_control_row(t("settings_wifi.proxy_auto_config"), None, auto_config.upcast_ref()),
            file_row.clone(),
            url_row.clone(),
            note_row.clone(),
        ]));
        let pac_rows = [file_row, url_row, note_row];
        let sync_pac = {
            let sw = auto_config.clone();
            move || {
                for r in &pac_rows {
                    r.set_visible(sw.is_active());
                }
            }
        };
        sync_pac();
        auto_config.connect_state_set(move |_, _| {
            sync_pac();
            glib::Propagation::Proceed
        });

        let http = ProxyServerUi::new(t("settings_wifi.proxy_http"), &s.http);
        let https = ProxyServerUi::new(t("settings_wifi.proxy_https"), &s.https);
        let socks = ProxyServerUi::new(t("settings_wifi.proxy_socks"), &s.socks);
        for p in [&http, &https, &socks] {
            page.append(&p.card);
        }

        let exclude_simple = switch(s.exclude_simple);
        page.append(&details_card(&[details_control_row(
            t("settings_wifi.proxy_exclude_simple"),
            None,
            exclude_simple.upcast_ref(),
        )]));

        let bypass_row = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .css_classes(["wifi-pref-row", "wifi-details-row"])
            .build();
        bypass_row.append(
            &Label::builder()
                .label(t("settings_wifi.proxy_bypass"))
                .css_classes(["wifi-details-title"])
                .xalign(0.0)
                .wrap(true)
                .build(),
        );
        let bypass = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .accepts_tab(false)
            .css_classes(["wifi-details-textview"])
            .build();
        bypass.buffer().set_text(&s.bypass.join(","));
        bypass_row.append(&bypass);
        page.append(&details_card(&[bypass_row]));

        let this = Rc::new(Self {
            page,
            loaded,
            discovery,
            auto_config,
            pac_url,
            http,
            https,
            socks,
            exclude_simple,
            bypass,
            secrets: Rc::new(RefCell::new([None, None])),
        });

        // Las credenciales de HTTPS y SOCKS se leen del llavero sin bloquear la interfaz.
        let (tx, rx) = async_channel::bounded::<[Option<(String, String)>; 2]>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking([read_proxy_secret("https"), read_proxy_secret("socks")]);
        });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            let Ok(found) = rx.recv().await else { return };
            let Some(this) = weak.upgrade() else { return };
            this.https.set_credentials(found[0].as_ref());
            this.socks.set_credentials(found[1].as_ref());
            *this.secrets.borrow_mut() = found;
        });
        this
    }

    fn settings(&self) -> ProxySettings {
        let buf = self.bypass.buffer();
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
        let mut https = self.https.value();
        let mut socks = self.socks.value();
        // GNOME no guarda credenciales para HTTPS ni SOCKS: van al llavero.
        for p in [&mut https, &mut socks] {
            p.auth = false;
            p.user.clear();
            p.password.clear();
        }
        ProxySettings {
            auto_discovery: self.discovery.is_active(),
            auto_config: self.auto_config.is_active(),
            pac_url: self.pac_url.text().trim().to_string(),
            http: self.http.value(),
            https,
            socks,
            exclude_simple: self.exclude_simple.is_active(),
            bypass: parse_proxy_bypass(&text),
        }
    }

    fn validate(&self) -> bool {
        let mut ok = true;
        if self.auto_config.is_active() && !is_pac_url(self.pac_url.text().trim()) {
            self.pac_url.add_css_class("error");
            ok = false;
        }
        for p in [&self.http, &self.https, &self.socks] {
            ok &= p.validate();
        }
        ok
    }

    /// Guarda lo que cambió. La configuración del sistema se escribe al momento; el llavero, en
    /// un hilo, y su resultado llega por el canal devuelto.
    fn apply(&self) -> Result<Option<async_channel::Receiver<Result<(), String>>>, String> {
        let mut new = proxy_settings_to_gnome(&self.settings());
        // Sin proxy HTTP activo se conservan las credenciales guardadas.
        if !self.http.enabled.is_active() {
            new.http_use_auth = self.loaded.http_use_auth;
            new.http_user = self.loaded.http_user.clone();
            new.http_password = self.loaded.http_password.clone();
        }
        if new != self.loaded {
            new.write()?;
        }
        let wanted = [self.https.credentials(), self.socks.credentials()];
        let before = self.secrets.borrow().clone();
        if wanted == before {
            return Ok(None);
        }
        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        std::thread::spawn(move || {
            let mut result = Ok(());
            for ((proto, want), had) in ["https", "socks"].iter().zip(&wanted).zip(&before) {
                if want != had {
                    if let Err(e) = write_proxy_secret(proto, want.as_ref()) {
                        result = Err(e);
                    }
                }
            }
            let _ = tx.send_blocking(result);
        });
        Ok(Some(rx))
    }
}

// ---------- 802.1X ----------

/// Ajustes 802.1X (WPA Empresa) de un perfil de NetworkManager.
#[derive(Clone, Debug, PartialEq)]
struct Dot1xProfile {
    /// Métodos EAP en mayúsculas (`PEAP`, `TTLS`, `TLS`…).
    methods: Vec<String>,
    identity: String,
}

/// Salida de `nmcli -g 802-1x.eap,802-1x.identity`: vacía si el perfil no tiene 802.1X
/// (nmcli omite los campos de ajustes que la conexión no tiene).
fn parse_dot1x_profile(raw: &str) -> Option<Dot1xProfile> {
    let mut lines = raw.lines();
    let eap = lines.next()?.trim();
    if eap.is_empty() {
        return None;
    }
    Some(Dot1xProfile {
        methods: eap
            .split(',')
            .map(|m| m.trim().to_ascii_uppercase())
            .filter(|m| !m.is_empty())
            .collect(),
        identity: split_nmcli_terse(lines.next().unwrap_or("").trim()).join(":"),
    })
}

fn read_dot1x_profile(ssid: &str) -> Option<Dot1xProfile> {
    run_nmcli(&["-g", "802-1x.eap,802-1x.identity", "connection", "show", "id", ssid])
        .ok()
        .and_then(|raw| parse_dot1x_profile(&raw))
}

/// Página 802.1X como en macOS: el aviso sobre los perfiles de configuración y, debajo, la
/// lista de perfiles 802.1X (vacía en las redes personales).
fn build_dot1x_page() -> (GtkBox, GtkBox) {
    let page = details_page_box();
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .build();
    let hint_row = GtkBox::builder()
        .css_classes(["wifi-pref-row", "wifi-details-row", "wifi-details-dot1x-hint"])
        .build();
    hint_row.append(
        &Label::builder()
            .label(t("settings_wifi.dot1x_profile_hint"))
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build(),
    );
    card.append(&hint_row);
    card.append(
        &GtkBox::builder()
            .css_classes(["wifi-row-separator", "wifi-details-fullsep"])
            .build(),
    );
    let list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-details-dot1x-list"])
        .build();
    card.append(&list);
    page.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
    (page, list)
}

/// Muestra el perfil 802.1X de la red: nombre e identidad a la izquierda, métodos EAP a la
/// derecha.
fn fill_dot1x_list(list: &GtkBox, ssid: &str, profile: &Dot1xProfile) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let sub = (!profile.identity.is_empty()).then_some(profile.identity.as_str());
    let methods = Label::builder()
        .label(profile.methods.join(", "))
        .css_classes(["wifi-details-value"])
        .build();
    list.append(&details_control_row(ssid, sub, methods.upcast_ref()));
}

// ---------- Hardware ----------

/// MTU estándar de Ethernet y Wi-Fi, y el rango que acepta macOS para un valor personalizado.
const MTU_STANDARD: u32 = 1500;
const MTU_CUSTOM_RANGE: std::ops::RangeInclusive<u32> = 1280..=1500;

/// Dirección MAC de fábrica en la salida de `ip -o link show`: `permaddr` cuando la interfaz
/// usa otra (dirección privada) y, si no, la actual.
fn parse_ip_link_mac(out: &str) -> Option<String> {
    let toks: Vec<&str> = out.split_whitespace().collect();
    let after = |key: &str| {
        toks.iter()
            .position(|t| *t == key)
            .and_then(|i| toks.get(i + 1))
            .map(|s| s.trim_end_matches('\\').to_lowercase())
    };
    after("permaddr").or_else(|| after("link/ether"))
}

fn read_permanent_mac(iface: &str) -> Option<String> {
    if iface.is_empty() {
        return None;
    }
    let out = std::process::Command::new("ip")
        .args(["-o", "link", "show", "dev", iface])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| parse_ip_link_mac(&String::from_utf8_lossy(&out.stdout)))
        .flatten()
}

/// `802-11-wireless.mtu` como número (`auto`, `0` o vacío → 0, automático).
fn parse_wifi_mtu(raw: &str) -> u32 {
    raw.trim().parse().unwrap_or(0)
}

/// Selectores Configurar y MTU para un MTU guardado: (manual, personalizado).
fn mtu_selection(mtu: u32) -> (bool, bool) {
    match mtu {
        0 => (false, false),
        MTU_STANDARD => (true, false),
        _ => (true, true),
    }
}

/// Página Hardware del modal de Detalles: dirección MAC y MTU.
struct WifiHardwarePage {
    page: GtkBox,
    configure: Rc<MacSelect>,
    mtu: Rc<MacSelect>,
    custom: Entry,
}

impl WifiHardwarePage {
    fn new(mac: &str) -> Rc<Self> {
        let page = details_page_box();
        let configure = MacSelect::new(
            &[t("settings_wifi.config_automatic"), t("settings_wifi.config_manual")],
            0,
        );
        let standard = tf("settings_wifi.mtu_standard", &[("mtu", &MTU_STANDARD.to_string())]);
        let mtu = MacSelect::new(&[&standard, t("settings_wifi.mtu_custom")], 0);
        let range = format!("{}–{}", MTU_CUSTOM_RANGE.start(), MTU_CUSTOM_RANGE.end());
        let (custom_row, custom) =
            details_entry_row(t("settings_wifi.mtu_custom_value"), &range, false);
        custom.set_input_purpose(gtk4::InputPurpose::Digits);
        custom.set_max_length(4);
        page.append(&details_card(&[
            details_value_row(t("settings_wifi.hw_mac_address"), mac).0,
            details_control_row(t("settings_wifi.hw_configure"), None, configure.widget.upcast_ref()),
            details_control_row(t("settings_wifi.field_mtu"), None, mtu.widget.upcast_ref()),
            custom_row.clone(),
        ]));
        let this = Rc::new(Self { page, configure, mtu, custom });
        let sync = {
            let weak = Rc::downgrade(&this);
            move || {
                let Some(this) = weak.upgrade() else { return };
                let manual = this.configure.selected() == 1;
                this.mtu.set_sensitive(manual);
                custom_row.set_visible(manual && this.mtu.selected() == 1);
            }
        };
        sync();
        let sync = Rc::new(sync);
        for sel in [&this.configure, &this.mtu] {
            let s = sync.clone();
            sel.connect_changed(move |_| s());
        }
        this
    }

    fn load(&self, raw_mtu: &str) {
        let mtu = parse_wifi_mtu(raw_mtu);
        let (manual, custom) = mtu_selection(mtu);
        if custom {
            self.custom.set_text(&mtu.to_string());
        }
        self.mtu.set_selected(custom as u32);
        self.configure.set_selected(manual as u32);
    }

    /// MTU elegido (0 = automático); `None` si el valor personalizado no es válido.
    fn value(&self) -> Option<u32> {
        match (self.configure.selected(), self.mtu.selected()) {
            (0, _) => Some(0),
            (_, 0) => Some(MTU_STANDARD),
            _ => self
                .custom
                .text()
                .trim()
                .parse()
                .ok()
                .filter(|v| MTU_CUSTOM_RANGE.contains(v)),
        }
    }

    fn validate(&self) -> bool {
        let ok = self.value().is_some();
        if !ok {
            self.custom.add_css_class("error");
        }
        ok
    }

    fn nmcli_args(&self, cfg: &WifiConnectionSettings) -> Vec<String> {
        match self.value() {
            Some(v) if v != parse_wifi_mtu(&cfg.mtu) => {
                vec!["802-11-wireless.mtu".into(), v.to_string()]
            }
            _ => Vec::new(),
        }
    }
}

/// Fila con un valor de solo lectura que pasa a ser un campo editable en configuración manual.
struct DetailsEditableRow {
    row: GtkBox,
    label: Label,
    entry: Entry,
}

impl DetailsEditableRow {
    fn new(title: &str, value: &str) -> Self {
        let (row, label) = details_value_row(title, value);
        let entry = Entry::builder()
            .xalign(1.0)
            .width_chars(22)
            .css_classes(["wifi-details-entry"])
            .visible(false)
            .build();
        entry.connect_changed(|e| e.remove_css_class("error"));
        row.append(&entry);
        Self { row, label, entry }
    }

    /// Muestra el campo editable (manual) o el valor (automático); en automático la fila se
    /// oculta si no hay valor.
    fn set_mode(&self, editable: bool, visible: bool) {
        self.label.set_visible(!editable);
        self.entry.set_visible(editable);
        let has_value = !self.label.label().is_empty();
        self.row.set_visible(visible && (editable || has_value));
    }
}

/// Página TCP/IP del modal de Detalles (configuración IPv4/IPv6 del perfil de NetworkManager).
struct WifiTcpIpPage {
    page: GtkBox,
    v4_mode: Rc<MacSelect>,
    v4_ip: DetailsEditableRow,
    v4_mask: DetailsEditableRow,
    v4_router: DetailsEditableRow,
    dhcp_card: Overlay,
    client_id: Entry,
    v6_mode: Rc<MacSelect>,
    v6_router: DetailsEditableRow,
    v6_addr: DetailsEditableRow,
    v6_prefix: DetailsEditableRow,
    v6_table: Option<Overlay>,
}

/// Tabla «Dirección IPv6 | Longitud del prefijo» con filas alternas, como en macOS.
fn details_ipv6_table(addrs: &[(String, String)]) -> Overlay {
    const PREFIX_COL_WIDTH: i32 = 90;
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .build();
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(16)
        .css_classes(["wifi-details-table-header"])
        .build();
    header.append(
        &Label::builder()
            .label(t("settings_wifi.field_ipv6_address"))
            .css_classes(["wifi-details-table-head"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    header.append(
        &Label::builder()
            .label(t("settings_wifi.field_prefix_length"))
            .css_classes(["wifi-details-table-head"])
            .xalign(0.0)
            .width_request(PREFIX_COL_WIDTH)
            .max_width_chars(1)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build(),
    );
    card.append(&header);
    card.append(&GtkBox::builder().css_classes(["wifi-details-table-sep"]).build());
    for (i, (addr, prefix)) in addrs.iter().enumerate() {
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(16)
            .css_classes(["wifi-details-table-row"])
            .build();
        if i % 2 == 1 {
            row.add_css_class("odd");
        }
        row.append(
            &Label::builder()
                .label(addr)
                .css_classes(["wifi-details-title"])
                .xalign(0.0)
                .hexpand(true)
                .selectable(true)
                .build(),
        );
        row.append(
            &Label::builder()
                .label(prefix)
                .css_classes(["wifi-details-title"])
                .xalign(0.0)
                .width_request(PREFIX_COL_WIDTH)
                .build(),
        );
        card.append(&row);
    }
    card.append(&GtkBox::builder().height_request(22).build());
    wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS)
}

fn build_tcpip_page(
    snap: &WifiSnapshot,
    connected: bool,
    ssid: &str,
    editable: bool,
    trigger_reload: &Rc<dyn Fn(bool)>,
) -> Rc<WifiTcpIpPage> {
    let page = details_page_box();
    let d = &snap.details;

    // IPv4
    let (ip4, prefix4) = if connected {
        split_first_cidr(&d.ip4_addresses.join(","))
    } else {
        (String::new(), None)
    };
    let v4_mode = MacSelect::new(
        &[
            t("settings_wifi.config_use_dhcp"),
            t("settings_wifi.config_dhcp_manual_address"),
            t("settings_wifi.config_manual"),
            t("settings_wifi.config_off"),
        ],
        0,
    )
    .with_separator_before(3);
    v4_mode.set_sensitive(editable);
    let v4_ip = DetailsEditableRow::new(t("settings_wifi.field_ip_address"), &ip4);
    let v4_mask = DetailsEditableRow::new(
        t("settings_wifi.field_subnet_mask"),
        &prefix4.map(ipv4_prefix_to_mask).unwrap_or_default(),
    );
    let v4_router = DetailsEditableRow::new(
        t("settings_wifi.field_router"),
        if connected { &d.ip4_gateway } else { "" },
    );
    page.append(&details_card(&[
        details_control_row(t("settings_wifi.configure_ipv4"), None, v4_mode.widget.upcast_ref()),
        v4_ip.row.clone(),
        v4_mask.row.clone(),
        v4_router.row.clone(),
    ]));

    // Concesión DHCP
    let (renew_wrap, renew_btn) =
        make_squircle_button(t("settings_wifi.renew_dhcp_lease"), false, None);
    renew_btn.set_sensitive(connected);
    let client_id = Entry::builder()
        .placeholder_text(t("settings_wifi.dhcp_client_id_placeholder"))
        .xalign(1.0)
        .width_chars(22)
        .sensitive(editable)
        .css_classes(["wifi-details-entry"])
        .build();
    let dhcp_card = details_card(&[
        details_control_row(t("settings_wifi.dhcp_lease_title"), None, renew_wrap.upcast_ref()),
        details_control_row(t("settings_wifi.dhcp_client_id_title"), None, client_id.upcast_ref()),
    ]);
    page.append(&dhcp_card);
    {
        // Renovar la concesión: NetworkManager no tiene un «renew»; reactivar el perfil pide una
        // concesión nueva al servidor DHCP.
        let ssid = ssid.to_string();
        let rel = trigger_reload.clone();
        renew_btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            let s = ssid.clone();
            let (tx, rx) = async_channel::bounded::<()>(1);
            std::thread::spawn(move || {
                let _ = run_nmcli(&["connection", "up", "id", &s]);
                let _ = tx.send_blocking(());
            });
            let btn = btn.clone();
            let rel = rel.clone();
            glib::spawn_future_local(async move {
                let _ = rx.recv().await;
                btn.set_sensitive(true);
                rel(false);
            });
        });
    }

    // IPv6
    let v6_mode = MacSelect::new(
        &[
            t("settings_wifi.config_automatic"),
            t("settings_wifi.config_manual"),
            t("settings_wifi.config_link_local"),
            t("settings_wifi.config_off"),
        ],
        0,
    )
    .with_hidden(3);
    v6_mode.set_sensitive(editable);
    let v6_router = DetailsEditableRow::new(
        t("settings_wifi.field_router"),
        if connected { &d.ip6_gateway } else { "" },
    );
    let v6_addr = DetailsEditableRow::new(t("settings_wifi.field_ipv6_address"), "");
    let v6_prefix = DetailsEditableRow::new(t("settings_wifi.field_prefix_length"), "");
    page.append(&details_card(&[
        details_control_row(t("settings_wifi.configure_ipv6"), None, v6_mode.widget.upcast_ref()),
        v6_router.row.clone(),
        v6_addr.row.clone(),
        v6_prefix.row.clone(),
    ]));

    // Direcciones IPv6 globales (sin las de enlace local fe80::).
    let globals: Vec<(String, String)> = if connected {
        d.ip6_addresses
            .iter()
            .filter(|a| !a.to_ascii_lowercase().starts_with("fe80"))
            .map(|a| match a.split_once('/') {
                Some((addr, p)) => (addr.to_string(), p.to_string()),
                None => (a.clone(), String::new()),
            })
            .collect()
    } else {
        Vec::new()
    };
    let v6_table = (!globals.is_empty()).then(|| details_ipv6_table(&globals));
    if let Some(table) = &v6_table {
        page.append(table);
    }

    let tcp = Rc::new(WifiTcpIpPage {
        page,
        v4_mode,
        v4_ip,
        v4_mask,
        v4_router,
        dhcp_card,
        client_id,
        v6_mode,
        v6_router,
        v6_addr,
        v6_prefix,
        v6_table,
    });
    tcp.apply_modes();
    let w = Rc::downgrade(&tcp);
    tcp.v4_mode.connect_changed(move |_| {
        if let Some(t) = w.upgrade() {
            t.apply_modes();
        }
    });
    let w = Rc::downgrade(&tcp);
    tcp.v6_mode.connect_changed(move |_| {
        if let Some(t) = w.upgrade() {
            t.apply_modes();
        }
    });
    tcp
}

impl WifiTcpIpPage {
    /// Muestra u oculta filas según los métodos elegidos (como en macOS).
    fn apply_modes(&self) {
        let v4 = self.v4_mode.selected();
        // DHCP con dirección manual: solo la IP es editable; máscara y router vienen del DHCP.
        self.v4_ip.set_mode(v4 == 1 || v4 == 2, v4 != 3);
        self.v4_mask.set_mode(v4 == 2, v4 != 3);
        self.v4_router.set_mode(v4 == 2, v4 != 3);
        self.dhcp_card.set_visible(v4 <= 1);
        let v6 = self.v6_mode.selected();
        self.v6_router.set_mode(v6 == 1, v6 <= 1);
        self.v6_addr.set_mode(true, v6 == 1);
        self.v6_prefix.set_mode(true, v6 == 1);
        if let Some(table) = &self.v6_table {
            table.set_visible(v6 == 0);
        }
    }

    /// Carga los valores guardados del perfil (también los campos manuales).
    fn load(&self, cfg: &WifiConnectionSettings) {
        let (ip4, p4) = split_first_cidr(&cfg.ipv4_addresses);
        if !ip4.is_empty() {
            self.v4_ip.entry.set_text(&ip4);
            self.v4_mask.entry.set_text(&ipv4_prefix_to_mask(p4.unwrap_or(24)));
        } else {
            self.v4_ip.entry.set_text(&self.v4_ip.label.label());
            self.v4_mask.entry.set_text(&self.v4_mask.label.label());
        }
        self.v4_router.entry.set_text(if cfg.ipv4_gateway.is_empty() {
            self.v4_router.label.label().to_string()
        } else {
            cfg.ipv4_gateway.clone()
        }.as_str());
        self.client_id.set_text(&cfg.dhcp_client_id);
        let (ip6, p6) = split_first_cidr(&cfg.ipv6_addresses);
        self.v6_addr.entry.set_text(&ip6);
        self.v6_prefix.entry.set_text(&p6.map(|p| p.to_string()).unwrap_or_else(|| "64".into()));
        self.v6_router.entry.set_text(&cfg.ipv6_gateway);
        self.v4_mode.set_selected(ipv4_method_index(&cfg.ipv4_method, &cfg.ipv4_addresses));
        self.v6_mode.set_selected(ipv6_method_index(&cfg.ipv6_method));
        self.apply_modes();
    }

    /// Argumentos de `nmcli connection modify` para lo que cambió. `Err` si un campo manual no
    /// es válido (se marca en rojo).
    fn nmcli_args(&self, cfg: &WifiConnectionSettings) -> Result<Vec<String>, ()> {
        let mut args: Vec<String> = Vec::new();
        let mut push = |k: &str, v: &str| {
            args.push(k.to_string());
            args.push(v.to_string());
        };
        let mut invalid = false;
        let mut check = |entry: &Entry, ok: bool| {
            if !ok {
                entry.add_css_class("error");
                invalid = true;
            }
        };

        // IPv4
        let v4 = self.v4_mode.selected();
        let v4_changed = v4 != ipv4_method_index(&cfg.ipv4_method, &cfg.ipv4_addresses);
        if v4 == 1 {
            let ip = self.v4_ip.entry.text().trim().to_string();
            check(&self.v4_ip.entry, ip.parse::<std::net::Ipv4Addr>().is_ok());
            let (old_ip, old_p) = split_first_cidr(&cfg.ipv4_addresses);
            // Prefijo: el guardado, el de la máscara que da el DHCP o /24.
            let prefix = old_p
                .or_else(|| ipv4_mask_to_prefix(&self.v4_mask.label.label()))
                .unwrap_or(24);
            if v4_changed || ip != old_ip {
                push("ipv4.method", "auto");
                push("ipv4.addresses", &format!("{ip}/{prefix}"));
                push("ipv4.gateway", "");
            }
        } else if v4 == 2 {
            let ip = self.v4_ip.entry.text().trim().to_string();
            let mask = self.v4_mask.entry.text().trim().to_string();
            let router = self.v4_router.entry.text().trim().to_string();
            let prefix = ipv4_mask_to_prefix(&mask);
            check(&self.v4_ip.entry, ip.parse::<std::net::Ipv4Addr>().is_ok());
            check(&self.v4_mask.entry, prefix.is_some());
            check(
                &self.v4_router.entry,
                router.is_empty() || router.parse::<std::net::Ipv4Addr>().is_ok(),
            );
            if let Some(p) = prefix {
                let addr = format!("{ip}/{p}");
                let (old_ip, old_p) = split_first_cidr(&cfg.ipv4_addresses);
                let old = format!("{old_ip}/{}", old_p.unwrap_or(0));
                if v4_changed || addr != old || router != cfg.ipv4_gateway {
                    push("ipv4.method", "manual");
                    push("ipv4.addresses", &addr);
                    push("ipv4.gateway", &router);
                }
            }
        } else if v4_changed {
            push("ipv4.method", if v4 == 3 { "disabled" } else { "auto" });
            push("ipv4.addresses", "");
            push("ipv4.gateway", "");
        }
        let client_id = self.client_id.text().trim().to_string();
        if v4 <= 1 && client_id != cfg.dhcp_client_id {
            push("ipv4.dhcp-client-id", &client_id);
        }

        // IPv6
        let v6 = self.v6_mode.selected();
        let v6_changed = v6 != ipv6_method_index(&cfg.ipv6_method);
        if v6 == 1 {
            let ip = self.v6_addr.entry.text().trim().to_string();
            let prefix = self.v6_prefix.entry.text().trim().to_string();
            let router = self.v6_router.entry.text().trim().to_string();
            let prefix_ok = prefix.parse::<u8>().is_ok_and(|p| (1..=128).contains(&p));
            check(&self.v6_addr.entry, ip.parse::<std::net::Ipv6Addr>().is_ok());
            check(&self.v6_prefix.entry, prefix_ok);
            check(
                &self.v6_router.entry,
                router.is_empty() || router.parse::<std::net::Ipv6Addr>().is_ok(),
            );
            let addr = format!("{ip}/{prefix}");
            if prefix_ok && (v6_changed || addr != cfg.ipv6_addresses.split(',').next().unwrap_or("").trim() || router != cfg.ipv6_gateway) {
                push("ipv6.method", "manual");
                push("ipv6.addresses", &addr);
                push("ipv6.gateway", &router);
            }
        } else if v6_changed {
            push("ipv6.method", IPV6_METHODS[v6 as usize]);
            push("ipv6.addresses", "");
            push("ipv6.gateway", "");
        }

        if invalid {
            Err(())
        } else {
            Ok(args)
        }
    }
}

fn show_network_details_dialog(
    parent: &ApplicationWindow,
    snap: &WifiSnapshot,
    net: Option<&WifiDisplayNetwork>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
) {
    let title_ssid = net
        .map(|n| n.ssid.clone())
        .or_else(|| snap.active_connection.clone())
        .unwrap_or_else(|| t("settings_wifi.title").to_string());
    let is_connected = net.is_some_and(|n| n.connected);
    let is_known = net.is_some_and(|n| n.known);

    // Sin barra de título: el modal de macOS no la tiene (la red se ve en la barra lateral).
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(&tf("settings_wifi.details_dialog_title", &[("ssid", &title_ssid)]))
        .default_width(WIFI_DETAILS_WIDTH)
        .build();

    // ---------- Barra lateral ----------
    let selected = Rc::new(Cell::new(0usize));
    let stack = gtk4::Stack::builder()
        .transition_type(gtk4::StackTransitionType::None)
        .hhomogeneous(true)
        .vhomogeneous(false)
        .build();

    let sidebar = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .width_request(WIFI_DETAILS_SIDEBAR_WIDTH)
        .hexpand(false)
        .valign(Align::Start)
        .css_classes(["wifi-details-sidebar"])
        .build();

    let header_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-details-nav-header"])
        .build();
    let badge = make_squircle_wifi_badge(26, 15, WIFI_BADGE_SQUIRCLE_RADIUS * 0.85);
    badge.set_valign(Align::Center);
    header_row.append(&badge);
    let header_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .valign(Align::Center)
        .hexpand(true)
        .width_request(1)
        .build();
    header_text.append(
        &Label::builder()
            .label(&title_ssid)
            .css_classes(["wifi-details-nav-title"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .width_chars(1)
            .build(),
    );
    let status_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .build();
    let dot = Label::builder().label("●").build();
    set_status_dot(&dot, if is_connected { "connected" } else { "disconnected" });
    status_row.append(&dot);
    status_row.append(
        &Label::builder()
            .label(if is_connected {
                t("settings_network.status_connected")
            } else {
                t("settings_network.status_not_connected")
            })
            .css_classes(["wifi-details-nav-status"])
            .xalign(0.0)
            .build(),
    );
    header_text.append(&status_row);
    header_row.append(&header_text);

    let mut nav_items: Vec<(gtk4::Widget, &str)> = vec![(header_row.upcast(), "network")];
    for (key, name) in [
        ("settings_wifi.details_tab_tcp_ip", "tcpip"),
        ("settings_wifi.details_tab_dns", "dns"),
        ("settings_wifi.details_tab_wins", "wins"),
        ("settings_wifi.details_tab_8021x", "8021x"),
        ("settings_wifi.details_tab_proxies", "proxies"),
        ("settings_wifi.details_tab_hardware", "hardware"),
    ] {
        let lbl = Label::builder()
            .label(t(key))
            .css_classes(["wifi-details-nav-label"])
            .xalign(0.0)
            .build();
        nav_items.push((lbl.upcast(), name));
    }

    let nav_areas: Rc<RefCell<Vec<(DrawingArea, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (i, (child, name)) in nav_items.iter().enumerate() {
        let radius = if i == 0 { WIFI_CARD_SQUIRCLE_RADIUS } else { 15.0 };
        let (wrap, btn, bg) = details_sidebar_item(child, radius, i, &selected);
        if i == 0 {
            btn.add_css_class("selected");
        }
        sidebar.append(&wrap);
        nav_areas.borrow_mut().push((bg, btn.clone()));
        let name = name.to_string();
        let sel = selected.clone();
        let stack_c = stack.clone();
        let areas = nav_areas.clone();
        btn.connect_clicked(move |_| {
            sel.set(i);
            stack_c.set_visible_child_name(&name);
            for (j, (area, b)) in areas.borrow().iter().enumerate() {
                if j == i {
                    b.add_css_class("selected");
                } else {
                    b.remove_css_class("selected");
                }
                area.queue_draw();
            }
        });
    }

    // ---------- Página principal (la red) ----------
    let mut net_cards: Vec<Overlay> = Vec::new();
    let auto_sw = Switch::builder()
        .active(net.is_some_and(|n| n.autoconnect))
        .css_classes(["macos-switch"])
        .build();
    if is_known {
        net_cards.push(details_card(&[details_control_row(
            t("settings_wifi.auto_join_network_toggle"),
            None,
            auto_sw.upcast_ref(),
        )]));
    }

    let mode_dd = MacSelect::new(
        &[
            t("settings_wifi.private_mode_fixed"),
            t("settings_wifi.private_mode_off"),
            t("settings_wifi.private_mode_rotating"),
        ],
        1,
    );
    let hw_mac = if snap.details.hwaddr.is_empty() {
        "—".to_string()
    } else {
        snap.details.hwaddr.to_lowercase()
    };
    let (mac_row, mac_val) = details_value_row(t("settings_wifi.wifi_address"), &hw_mac);
    if is_known {
        net_cards.push(details_card(&[
            details_control_row(
                t("settings_wifi.private_address_title"),
                Some(t("settings_wifi.private_address_sub")),
                mode_dd.widget.upcast_ref(),
            ),
            mac_row,
        ]));
    }

    let metered_sw = Switch::builder().active(false).css_classes(["macos-switch"]).build();
    let prefs = WifiPreferences::load();
    let limit_ip_sw = Switch::builder()
        .active(!prefs.ip_tracking_unlimited.contains(&title_ssid))
        .css_classes(["macos-switch"])
        .build();
    if is_known {
        net_cards.push(details_card(&[
            details_control_row(
                t("settings_wifi.low_data_mode_title"),
                Some(t("settings_wifi.low_data_mode_sub")),
                metered_sw.upcast_ref(),
            ),
            details_control_row(
                t("settings_wifi.limit_ip_tracking_title"),
                Some(t("settings_wifi.limit_ip_tracking_sub")),
                limit_ip_sw.upcast_ref(),
            ),
        ]));
    }

    let ip4_with_prefix = snap.details.ip4_addresses.first().cloned().unwrap_or_default();
    let ip4_addr = ip4_with_prefix.split('/').next().unwrap_or_default().to_string();
    if is_connected && !ip4_addr.is_empty() {
        let mut rows = vec![details_value_row(t("settings_wifi.field_ip_address"), &ip4_addr).0];
        if !snap.details.ip4_gateway.is_empty() {
            rows.push(details_value_row(t("settings_wifi.field_router"), &snap.details.ip4_gateway).0);
        }
        net_cards.push(details_card(&rows));
    }
    let net_page = details_page_box();
    for c in &net_cards {
        net_page.append(c);
    }
    stack.add_named(&net_page, Some("network"));

    // ---------- TCP/IP ----------
    let tcp = build_tcpip_page(snap, is_connected, &title_ssid, is_known, trigger_reload);
    stack.add_named(&tcp.page, Some("tcpip"));

    // ---------- DNS ----------
    let dns_page = details_page_box();
    dns_page.set_spacing(22);
    let auto_dns: Vec<String> = if is_connected {
        snap.details
            .ip4_dns
            .iter()
            .chain(snap.details.ip6_dns.iter())
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let dns_list = DetailsEditableList::new(
        auto_dns,
        t("settings_wifi.no_dns_servers"),
        96,
        is_known,
        is_ip_address,
    );
    let search_list = DetailsEditableList::new(
        Vec::new(),
        t("settings_wifi.no_search_domains"),
        0,
        is_known,
        is_search_domain,
    );
    for (header, list) in [
        (
            details_section_header(
                t("settings_wifi.dns_servers_heading"),
                Some(t("settings_wifi.dns_servers_sub")),
            ),
            &dns_list,
        ),
        (details_section_header(t("settings_wifi.search_domains_heading"), None), &search_list),
    ] {
        let section = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .build();
        section.append(&header);
        section.append(&list.card);
        dns_page.append(&section);
    }
    stack.add_named(&dns_page, Some("dns"));

    // ---------- WINS (Samba: [global] de smb.conf) ----------
    let wins_page = details_page_box();
    wins_page.set_spacing(22);
    let smb_raw = std::fs::read_to_string(SMB_CONF_PATH).unwrap_or_default();
    let smb_loaded = parse_smb_global(&smb_raw);
    let netbios_in_use = smb_loaded
        .netbios_name
        .clone()
        .unwrap_or_else(default_netbios_name);
    let workgroup_in_use = smb_loaded
        .workgroup
        .clone()
        .unwrap_or_else(|| "WORKGROUP".to_string());
    let netbios_entry = Entry::builder()
        .text(&netbios_in_use)
        .xalign(1.0)
        .width_chars(16)
        .max_length(NETBIOS_MAX_LEN as i32)
        .css_classes(["wifi-details-entry", "wifi-details-entry-strong"])
        .build();
    let workgroup_entry = Entry::builder()
        .text(&workgroup_in_use)
        .xalign(1.0)
        .width_chars(16)
        .max_length(NETBIOS_MAX_LEN as i32)
        .css_classes(["wifi-details-entry", "wifi-details-entry-strong"])
        .build();
    for e in [&netbios_entry, &workgroup_entry] {
        e.connect_changed(|e| e.remove_css_class("error"));
    }
    let in_use_sub = tf("settings_wifi.netbios_in_use", &[("name", &netbios_in_use)]);
    wins_page.append(&details_card(&[
        details_control_row(
            t("settings_wifi.field_netbios_name"),
            Some(&in_use_sub),
            netbios_entry.upcast_ref(),
        ),
        details_control_row(t("settings_wifi.field_workgroup"), None, workgroup_entry.upcast_ref()),
    ]));
    let wins_list =
        DetailsEditableList::new(Vec::new(), t("settings_wifi.no_wins_servers"), 0, true, is_ip_address);
    wins_list.set_values(smb_loaded.wins_servers.clone());
    {
        let section = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .build();
        section.append(&details_section_header(t("settings_wifi.wins_servers_heading"), None));
        section.append(&wins_list.card);
        wins_page.append(&section);
    }
    stack.add_named(&wins_page, Some("wins"));

    // ---------- 802.1X (perfil empresarial del perfil de NetworkManager) ----------
    let (dot1x_page, dot1x_list) = build_dot1x_page();
    stack.add_named(&dot1x_page, Some("8021x"));
    if is_known {
        let (tx, rx) = async_channel::bounded::<Option<Dot1xProfile>>(1);
        let ssid_d = title_ssid.clone();
        std::thread::spawn(move || {
            let _ = tx.send_blocking(read_dot1x_profile(&ssid_d));
        });
        let ssid_d = title_ssid.clone();
        glib::spawn_future_local(async move {
            if let Ok(Some(profile)) = rx.recv().await {
                fill_dot1x_list(&dot1x_list, &ssid_d, &profile);
            }
        });
    }

    // ---------- Proxies (configuración de proxy del sistema) ----------
    let proxy = GnomeProxy::read().map(WifiProxyPage::new);
    match &proxy {
        Some(p) => stack.add_named(&p.page, Some("proxies")),
        None => stack.add_named(&details_empty_page(t("settings_wifi.proxy_unavailable")), Some("proxies")),
    };

    // ---------- Hardware ----------
    let factory_mac = snap.interface_name.as_deref().and_then(read_permanent_mac).unwrap_or_else(|| hw_mac.clone());
    let hw = WifiHardwarePage::new(&factory_mac);
    stack.add_named(&hw.page, Some("hardware"));

    // ---------- Contenido + pie ----------
    let content_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&stack)
        .build();

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["wifi-details-footer"])
        .build();
    if is_known {
        let (forget_wrap, forget_btn) =
            make_squircle_button(t("settings_wifi.forget_network_ellipsis"), false, None);
        let d_f = dialog.clone();
        let ssid_f = title_ssid.clone();
        let ban_f = banner.clone();
        let rel_f = trigger_reload.clone();
        forget_btn.connect_clicked(move |_| {
            crate::close_attached_modal(&d_f);
            forget_wifi_async(ssid_f.clone(), &ban_f, &rel_f);
        });
        footer.append(&forget_wrap);
    }
    footer.append(&GtkBox::builder().hexpand(true).build());
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_wifi.ok_short"), true, None);
    cancel_wrap.set_width_request(78);
    ok_wrap.set_width_request(78);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);

    let right = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .hexpand(true)
        .build();
    right.append(&content_scroll);
    right.append(&GtkBox::builder().css_classes(["wifi-details-footer-sep"]).build());
    right.append(&footer);

    let columns = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .height_request(WIFI_DETAILS_HEIGHT)
        .build();
    columns.append(&sidebar);
    columns.append(&right);

    // Fondo de la barra lateral recortado a la forma squircle del modal.
    let sidebar_bg = DrawingArea::new();
    sidebar_bg.set_can_target(false);
    sidebar_bg.set_draw_func(|_, cr, w, h| {
        if w <= 2 || h <= 2 {
            return;
        }
        let dark = libadwaita::StyleManager::default().is_dark();
        let radius = malus_de_common::config::DisplaysConfig::current_window_corner_radius();
        let sw = WIFI_DETAILS_SIDEBAR_WIDTH as f64;
        let _ = cr.save();
        cr.translate(0.5, 0.5);
        crate::squircle_path(cr, w as f64 - 1.0, h as f64 - 1.0, radius);
        cr.clip();
        cr.rectangle(-1.0, -1.0, sw + 1.0, h as f64 + 2.0);
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.045);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.055);
        }
        let _ = cr.fill();
        let _ = cr.restore();
        cr.rectangle(sw - 1.0, 0.0, 1.0, h as f64);
        if dark {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.45);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.09);
        }
        let _ = cr.fill();
    });
    let sb_weak = sidebar_bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(a) = sb_weak.upgrade() {
            a.queue_draw();
        }
    });
    let root = Overlay::new();
    root.set_child(Some(&sidebar_bg));
    root.add_overlay(&columns);
    root.set_measure_overlay(&columns, true);

    // ---------- Valores actuales del perfil (NetworkManager) ----------
    let loaded: Rc<RefCell<Option<WifiConnectionSettings>>> = Rc::new(RefCell::new(None));
    if is_known {
        let (tx, rx) = async_channel::bounded::<Option<WifiConnectionSettings>>(1);
        let ssid_r = title_ssid.clone();
        std::thread::spawn(move || {
            let _ = tx.send_blocking(read_wifi_connection_settings(&ssid_r));
        });
        let loaded_c = loaded.clone();
        let auto_c = auto_sw.clone();
        let mode_c = mode_dd.clone();
        let metered_c = metered_sw.clone();
        let dns_c = dns_list.clone();
        let search_c = search_list.clone();
        let hw_c = hw.clone();
        let tcp_c = tcp.clone();
        glib::spawn_future_local(async move {
            let Ok(Some(cfg)) = rx.recv().await else { return };
            auto_c.set_active(cfg.autoconnect);
            mode_c.set_selected(private_mode_index(&cfg.cloned_mac));
            metered_c.set_active(cfg.metered);
            tcp_c.load(&cfg);
            if cfg.ignore_auto_dns || !cfg.dns_servers.is_empty() {
                dns_c.set_values(cfg.dns_servers.clone());
            }
            search_c.set_values(cfg.dns_search.clone());
            hw_c.load(&cfg.mtu);
            *loaded_c.borrow_mut() = Some(cfg);
        });
    }

    // La dirección mostrada sigue al modo elegido (como en macOS).
    {
        let fixed_mac = deterministic_private_mac(&title_ssid);
        let hw_c = hw_mac.clone();
        let loaded_c = loaded.clone();
        let mac_val_c = mac_val.clone();
        let connected = is_connected;
        mode_dd.connect_changed(move |sel| {
            // Conectado con el modo guardado: la dirección real de la interfaz.
            let saved = loaded_c.borrow().as_ref().map(|c| private_mode_index(&c.cloned_mac));
            if connected && saved == Some(sel) {
                mac_val_c.set_label(&hw_c);
                return;
            }
            match sel {
                0 => mac_val_c.set_label(&fixed_mac),
                1 => mac_val_c.set_label(&hw_c),
                _ => mac_val_c.set_label(t("settings_wifi.rotating_random")),
            }
        });
    }

    let d_cancel = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_cancel));

    // OK: aplica solo lo que cambió, en una sola llamada a nmcli.
    let d_ok = dialog.clone();
    let ssid_ok = title_ssid.clone();
    let rel_ok = trigger_reload.clone();
    let tcp_ok = tcp.clone();
    let dns_ok = dns_list.clone();
    let search_ok = search_list.clone();
    let iface_ok = snap.interface_name.clone();
    let nav_ok = nav_areas.clone();
    let ban_ok = banner.clone();
    ok_btn.connect_clicked(move |_| {
        // WINS: nombre NetBIOS, grupo de trabajo y servidores (smb.conf, requiere privilegios).
        let netbios = netbios_entry.text().trim().to_ascii_uppercase();
        let workgroup = workgroup_entry.text().trim().to_ascii_uppercase();
        let mut wins_ok = true;
        for (entry, val) in [(&netbios_entry, &netbios), (&workgroup_entry, &workgroup)] {
            if !is_netbios_name(val) {
                entry.add_css_class("error");
                wins_ok = false;
            }
        }
        if !wins_ok {
            if let Some((_, b)) = nav_ok.borrow().get(3) {
                b.emit_clicked();
            }
            return;
        }
        if !hw.validate() {
            if let Some((_, b)) = nav_ok.borrow().get(6) {
                b.emit_clicked();
            }
            return;
        }
        if proxy.as_ref().is_some_and(|p| !p.validate()) {
            if let Some((_, b)) = nav_ok.borrow().get(5) {
                b.emit_clicked();
            }
            return;
        }
        // Proxies: configuración del sistema al momento y credenciales en el llavero.
        if let Some(p) = &proxy {
            let report = |ban: &Label, err: &str| {
                ban.set_label(&tf("settings_wifi.proxy_save_error", &[("err", err)]));
                ban.set_visible(true);
            };
            match p.apply() {
                Err(err) => report(&ban_ok, &err),
                Ok(Some(rx)) => {
                    let ban = ban_ok.clone();
                    glib::spawn_future_local(async move {
                        if let Ok(Err(err)) = rx.recv().await {
                            report(&ban, &err);
                        }
                    });
                }
                Ok(None) => {}
            }
        }
        // Solo se escriben los valores que cambiaron respecto a lo que se mostró.
        let new_smb = SmbGlobalSettings {
            netbios_name: if netbios == netbios_in_use { smb_loaded.netbios_name.clone() } else { Some(netbios) },
            workgroup: if workgroup == workgroup_in_use { smb_loaded.workgroup.clone() } else { Some(workgroup) },
            wins_servers: wins_list.values(),
        };
        if new_smb != smb_loaded {
            let content = update_smb_global(&smb_raw, &new_smb);
            let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(write_smb_conf_privileged(&content));
            });
            let ban = ban_ok.clone();
            glib::spawn_future_local(async move {
                if let Ok(Err(err)) = rx.recv().await {
                    ban.set_label(&tf("settings_wifi.wins_save_error", &[("err", &err)]));
                    ban.set_visible(true);
                }
            });
        }

        // TCP/IP primero: si un campo manual no es válido, se muestra en rojo y no se cierra.
        let tcp_args = match loaded.borrow().as_ref().map(|cfg| tcp_ok.nmcli_args(cfg)) {
            Some(Ok(a)) => a,
            Some(Err(())) => {
                if let Some((_, b)) = nav_ok.borrow().get(1) {
                    b.emit_clicked();
                }
                return;
            }
            None => Vec::new(),
        };
        // DNS: servidores propios (reemplazan a los del DHCP, como en macOS) y dominios.
        let mut dns_args: Vec<String> = Vec::new();
        if let Some(cfg) = loaded.borrow().as_ref() {
            let servers = dns_ok.values();
            let had_manual = cfg.ignore_auto_dns || !cfg.dns_servers.is_empty();
            if servers != cfg.dns_servers || had_manual != !servers.is_empty() {
                let (v6, v4): (Vec<&String>, Vec<&String>) =
                    servers.iter().partition(|s| s.contains(':'));
                let join = |v: Vec<&String>| v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(",");
                let ignore = if servers.is_empty() { "no" } else { "yes" };
                dns_args.extend(
                    [
                        "ipv4.dns", &join(v4),
                        "ipv6.dns", &join(v6),
                        "ipv4.ignore-auto-dns", ignore,
                        "ipv6.ignore-auto-dns", ignore,
                    ]
                    .map(String::from),
                );
            }
            let domains = search_ok.values();
            if domains != cfg.dns_search {
                dns_args.push("ipv4.dns-search".into());
                dns_args.push(domains.join(","));
            }
        }
        let hw_args = loaded.borrow().as_ref().map(|cfg| hw.nmcli_args(cfg)).unwrap_or_default();
        // Cambiar la configuración IP, DNS o MTU requiere reaplicar el perfil para que surta efecto.
        let reactivate =
            (!tcp_args.is_empty() || !dns_args.is_empty() || !hw_args.is_empty()) && is_connected;
        let mut prefs = WifiPreferences::load();
        let unlimited = !limit_ip_sw.is_active();
        let had = prefs.ip_tracking_unlimited.contains(&ssid_ok);
        if unlimited != had {
            prefs.ip_tracking_unlimited.retain(|s| s != &ssid_ok);
            if unlimited {
                prefs.ip_tracking_unlimited.push(ssid_ok.clone());
            }
            prefs.save();
        }
        let mut args: Vec<String> = Vec::new();
        if let Some(cfg) = loaded.borrow().as_ref() {
            if auto_sw.is_active() != cfg.autoconnect {
                args.push("connection.autoconnect".into());
                args.push(if auto_sw.is_active() { "yes" } else { "no" }.into());
            }
            let mode = mode_dd.selected();
            if mode != private_mode_index(&cfg.cloned_mac) {
                args.push("802-11-wireless.cloned-mac-address".into());
                args.push(
                    match mode {
                        0 => "stable",
                        1 => "permanent",
                        _ => "random",
                    }
                    .into(),
                );
            }
            if metered_sw.is_active() != cfg.metered {
                args.push("connection.metered".into());
                args.push(if metered_sw.is_active() { "yes" } else { "no" }.into());
            }
        }
        args.extend(tcp_args);
        args.extend(dns_args);
        args.extend(hw_args);
        if !args.is_empty() {
            let s = ssid_ok.clone();
            let r = rel_ok.clone();
            let iface = iface_ok.clone();
            let (tx, rx) = async_channel::bounded::<()>(1);
            std::thread::spawn(move || {
                let mut full: Vec<&str> = vec!["connection", "modify", "id", &s];
                full.extend(args.iter().map(String::as_str));
                if run_nmcli(&full).is_ok() && reactivate {
                    // `device reapply` aplica IP y DNS sin desconectar; si no puede (p. ej.
                    // cambió la MAC), se reactiva el perfil.
                    let reapplied = iface
                        .as_deref()
                        .is_some_and(|dev| run_nmcli(&["device", "reapply", dev]).is_ok());
                    if !reapplied {
                        let _ = run_nmcli(&["connection", "up", "id", &s]);
                    }
                }
                let _ = tx.send_blocking(());
            });
            glib::spawn_future_local(async move {
                let _ = rx.recv().await;
                r(false);
            });
        }
        crate::close_attached_modal(&d_ok);
    });

    dialog.set_child(Some(&root));
    crate::present_attached_modal(&dialog, parent);
}

// «Solicitar la autorización del administrador» (Avanzado). La regla de polkit es fija
// (data/polkit, la instala install-session.sh) y cada opción activada es un archivo en una
// carpeta 1777: activarla o desactivarla no pide contraseña, como en macOS.
const WIFI_POLKIT_RULES: &str = include_str!("../../../data/polkit/49-malus-de-wifi.rules");
const WIFI_ADMIN_FLAG_DIR: &str = "/var/lib/malus-de/wifi-admin";
const WIFI_ADMIN_CHANGE_NETWORKS: &str = "change-networks";
const WIFI_ADMIN_TOGGLE_WIFI: &str = "toggle-wifi";

fn wifi_admin_flag(name: &str) -> bool {
    std::path::Path::new(WIFI_ADMIN_FLAG_DIR).join(name).exists()
}

const WIFI_ADMIN_SETUP_SCRIPT: &str = include_str!("../../../data/polkit/setup-wifi-admin.sh");
/// Etiqueta SELinux que polkitd puede leer (la de /var/lib/polkit-1).
const WIFI_ADMIN_SELINUX_TYPE: &str = "policykit_var_lib_t";

/// La carpeta de opciones existe y, con SELinux activo, tiene la etiqueta que polkitd puede
/// leer (sin ella la regla no ve los archivos y nunca pide la contraseña).
fn wifi_admin_support_ready() -> bool {
    if !std::path::Path::new(WIFI_ADMIN_FLAG_DIR).is_dir() {
        return false;
    }
    if !std::path::Path::new("/sys/fs/selinux/enforce").exists() {
        return true;
    }
    Command::new("stat")
        .args(["-c", "%C", WIFI_ADMIN_FLAG_DIR])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(WIFI_ADMIN_SELINUX_TYPE))
        .unwrap_or(false)
}

/// Prepara la regla, la carpeta y su etiqueta SELinux si faltan (instalaciones anteriores):
/// una sola vez, con la contraseña de un administrador. Mismo script que install-session.sh.
fn ensure_wifi_admin_support() -> Result<(), String> {
    if wifi_admin_support_ready() {
        return Ok(());
    }
    let tmp = std::env::temp_dir().join(format!("malus-wifi-rules-{}.tmp", std::process::id()));
    std::fs::write(&tmp, WIFI_POLKIT_RULES).map_err(|e| e.to_string())?;
    let status = Command::new("pkexec")
        .args(["sh", "-c", WIFI_ADMIN_SETUP_SCRIPT, "setup-wifi-admin"])
        .arg(&tmp)
        .status();
    let _ = std::fs::remove_file(&tmp);
    pkexec_result(status)
}

/// Crea o borra el archivo de una opción. Uno creado por otro usuario no se puede borrar en
/// una carpeta 1777: entonces se pide la contraseña de un administrador.
fn set_wifi_admin_flag(name: &str, on: bool) -> Result<(), String> {
    let path = std::path::Path::new(WIFI_ADMIN_FLAG_DIR).join(name);
    match (on, path.exists()) {
        (true, false) => std::fs::write(&path, format!("{}\n", std::env::var("USER").unwrap_or_default()))
            .map_err(|e| e.to_string()),
        (false, true) => match std::fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                remove_file_privileged(&path.to_string_lossy())
            }
            other => other.map_err(|e| e.to_string()),
        },
        _ => Ok(()),
    }
}

fn apply_wifi_admin_flags(change_networks: bool, toggle_wifi: bool) -> Result<(), String> {
    if change_networks || toggle_wifi {
        ensure_wifi_admin_support()?;
    }
    set_wifi_admin_flag(WIFI_ADMIN_CHANGE_NETWORKS, change_networks)?;
    set_wifi_admin_flag(WIFI_ADMIN_TOGGLE_WIFI, toggle_wifi)
}

/// Seguridad antigua que macOS oculta salvo con «Mostrar opciones y redes antiguas».
fn is_legacy_wifi_security(security: &str) -> bool {
    let s = security.to_ascii_uppercase();
    s.contains("WEP") || (s.contains("WPA1") && !s.contains("WPA2") && !s.contains("WPA3"))
}

/// Tipo de seguridad de un perfil guardado a partir de `key-mgmt` y `proto` de NetworkManager.
fn wifi_profile_security_label(key_mgmt: &str, proto: &str) -> &'static str {
    let wpa1_only = proto.split(',').all(|p| p.trim() == "wpa") && !proto.trim().is_empty();
    match key_mgmt.trim() {
        "" => t("settings_wifi.sec_none"),
        "none" | "ieee8021x" => t("settings_wifi.sec_wep"),
        "owe" => t("settings_wifi.sec_enhanced_open"),
        "sae" => t("settings_wifi.sec_wpa3_personal"),
        "wpa-psk" if wpa1_only => t("settings_wifi.sec_wpa_personal"),
        "wpa-psk" => t("settings_wifi.sec_wpa2_personal"),
        "wpa-eap-suite-b-192" => t("settings_wifi.sec_wpa3_enterprise"),
        "wpa-eap" if wpa1_only => t("settings_wifi.sec_wpa_enterprise"),
        "wpa-eap" => t("settings_wifi.sec_wpa2_enterprise"),
        _ => t("settings_wifi.sec_none"),
    }
}

/// (etiqueta, protegida) del perfil guardado `ssid`.
fn read_wifi_profile_security(ssid: &str) -> (String, bool) {
    let raw = run_nmcli(&[
        "-g",
        "802-11-wireless-security.key-mgmt,802-11-wireless-security.proto",
        "connection",
        "show",
        "id",
        ssid,
    ])
    .unwrap_or_default();
    let mut lines = raw.lines();
    let key_mgmt = lines.next().unwrap_or("").to_string();
    let proto = lines.next().unwrap_or("").to_string();
    let secured = !key_mgmt.trim().is_empty() && key_mgmt.trim() != "owe";
    (wifi_profile_security_label(&key_mgmt, &proto).to_string(), secured)
}

/// Ancho de la columna «Nombre de la red» en la tabla de Redes conocidas.
const ADV_NAME_COL_WIDTH: i32 = 228;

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
        .default_width(549)
        .build();
    let prefs = WifiPreferences::load();
    let switch = |on: bool| Switch::builder().active(on).css_classes(["macos-switch"]).build();

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(20)
        .margin_bottom(20)
        .margin_start(20)
        .margin_end(20)
        .build();

    // Autorización del administrador (regla de polkit para NetworkManager).
    let change_was = wifi_admin_flag(WIFI_ADMIN_CHANGE_NETWORKS);
    let toggle_was = wifi_admin_flag(WIFI_ADMIN_TOGGLE_WIFI);
    let change_sw = switch(change_was);
    let toggle_sw = switch(toggle_was);
    let admin_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .build();
    admin_section.append(&details_section_header(t("settings_wifi.admin_auth_heading"), None));
    admin_section.append(&details_card(&[
        details_control_row(t("settings_wifi.admin_change_networks"), None, change_sw.upcast_ref()),
        details_control_row(t("settings_wifi.admin_toggle_wifi"), None, toggle_sw.upcast_ref()),
    ]));
    content.append(&admin_section);

    let legacy_sw = switch(prefs.show_legacy_networks);
    content.append(&details_card(&[details_control_row(
        t("settings_wifi.show_legacy_networks"),
        None,
        legacy_sw.upcast_ref(),
    )]));

    let mac = if snap.details.hwaddr.is_empty() {
        "—".to_string()
    } else {
        snap.details.hwaddr.to_lowercase()
    };
    content.append(&details_card(&[details_value_row(t("settings_wifi.adv_wifi_mac"), &mac).0]));

    // Redes conocidas: tabla con nombre, tipo de seguridad y menú «⋯».
    let known_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(20)
        .build();
    known_section.append(&details_section_header(t("settings_wifi.known_networks"), None));
    let table = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .build();
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(0)
        .css_classes(["wifi-details-table-header", "wifi-adv-table-header"])
        .build();
    header.append(
        &Label::builder()
            .label(t("settings_wifi.col_network_name"))
            .css_classes(["wifi-adv-table-head"])
            .xalign(0.0)
            .width_request(ADV_NAME_COL_WIDTH)
            .build(),
    );
    header.append(
        &Label::builder()
            .label(t("settings_wifi.col_security_type"))
            .css_classes(["wifi-adv-table-head"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    table.append(&header);
    table.append(&GtkBox::builder().css_classes(["wifi-details-table-sep"]).build());
    let rows_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    table.append(&rows_box);
    known_section.append(&wrap_squircle_card(&table, WIFI_CARD_SQUIRCLE_RADIUS));
    content.append(&known_section);

    // Filas alternas: se recalculan al eliminar una red de la lista.
    let restripe = {
        let rb = rows_box.clone();
        move || {
            let mut i = 0;
            let mut child = rb.first_child();
            while let Some(c) = child {
                if c.is_visible() {
                    if i % 2 == 1 {
                        c.add_css_class("odd");
                    } else {
                        c.remove_css_class("odd");
                    }
                    i += 1;
                }
                child = c.next_sibling();
            }
        }
    };
    let restripe: Rc<dyn Fn()> = Rc::new(restripe);
    let mut security_slots: Vec<(String, Image, Label)> = Vec::new();
    if snap.known_networks.is_empty() {
        let row = GtkBox::builder()
            .css_classes(["wifi-details-table-row", "wifi-adv-table-row"])
            .build();
        row.append(
            &Label::builder()
                .label(t("settings_wifi.empty_known"))
                .css_classes(["wifi-details-sub"])
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        rows_box.append(&row);
    }
    for net in &snap.known_networks {
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(0)
            .css_classes(["wifi-details-table-row", "wifi-adv-table-row"])
            .build();
        let name_col = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .width_request(ADV_NAME_COL_WIDTH)
            .build();
        let lock = Image::builder()
            .icon_name("channel-secure-symbolic")
            .pixel_size(13)
            .opacity(0.0)
            .build();
        name_col.append(&lock);
        name_col.append(
            &Label::builder()
                .label(&net.ssid)
                .css_classes(["wifi-details-title"])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(1)
                .hexpand(true)
                .build(),
        );
        row.append(&name_col);
        let sec_lbl = Label::builder()
            .label("")
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .hexpand(true)
            .build();
        row.append(&sec_lbl);
        security_slots.push((net.ssid.clone(), lock, sec_lbl));

        let more_btn = MenuButton::builder()
            .icon_name("view-more-symbolic")
            .css_classes(["wifi-more-btn"])
            .has_frame(false)
            .always_show_arrow(false)
            .valign(Align::Center)
            .tooltip_text(t("settings_wifi.network_options_tooltip"))
            .build();
        row.append(&wrap_squircle_round_control(&more_btn, 18, RoundControlStyle::CircleOutline));
        let popover = Popover::builder()
            .has_arrow(false)
            .css_classes(["wifi-macos-popover", "mac-menu"])
            .build();
        let menu_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .build();
        let separator = || GtkBox::builder().css_classes(["wifi-menu-separator"]).build();

        // «Conexión automática»: la ✓ refleja el estado actual del menú.
        let auto_on = Rc::new(Cell::new(net.autoconnect));
        let (auto_wrap, auto_btn) = make_popover_menu_row(
            if net.autoconnect { Some("✓") } else { None },
            t("settings_wifi.auto_join"),
        );
        {
            let (pop, ssid, rel, on) = (popover.clone(), net.ssid.clone(), trigger_reload.clone(), auto_on.clone());
            let btn = auto_btn.clone();
            auto_btn.connect_clicked(move |_| {
                pop.popdown();
                let next = !on.get();
                on.set(next);
                // La ✓ es la primera etiqueta de la fila.
                if let Some(check) = btn
                    .child()
                    .and_then(|c| c.first_child())
                    .and_then(|c| c.downcast::<Label>().ok())
                {
                    check.set_label(if next { "✓" } else { "" });
                }
                set_wifi_autoconnect_async(ssid.clone(), next, rel.clone());
            });
        }
        auto_wrap.add_css_class("wifi-known-menu-item");
        menu_box.append(&auto_wrap);
        menu_box.append(&separator());

        let (copy_wrap, copy_btn) = make_popover_menu_row(None, t("settings_wifi.copy_password"));
        {
            let (pop, ssid, ban) = (popover.clone(), net.ssid.clone(), banner.clone());
            copy_btn.connect_clicked(move |_| {
                pop.popdown();
                copy_wifi_password_async(ssid.clone(), &ban);
            });
        }
        copy_wrap.add_css_class("wifi-known-menu-item");
        menu_box.append(&copy_wrap);
        menu_box.append(&separator());

        let (remove_wrap, remove_btn) =
            make_popover_menu_row(None, t("settings_wifi.adv_remove_from_list"));
        {
            let (pop, ssid, ban, rel) =
                (popover.clone(), net.ssid.clone(), banner.clone(), trigger_reload.clone());
            let (row_c, restripe_c) = (row.clone(), restripe.clone());
            remove_btn.connect_clicked(move |_| {
                pop.popdown();
                row_c.set_visible(false);
                restripe_c();
                forget_wifi_async(ssid.clone(), &ban, &rel);
            });
        }
        remove_wrap.add_css_class("wifi-known-menu-item");
        menu_box.append(&remove_wrap);
        popover.set_child(Some(&menu_box));
        more_btn.set_popover(Some(&popover));
        rows_box.append(&row);
    }
    restripe();

    // Tipo de seguridad de cada perfil (también los que no están al alcance).
    if !security_slots.is_empty() {
        let ssids: Vec<String> = security_slots.iter().map(|(s, _, _)| s.clone()).collect();
        let (tx, rx) = async_channel::bounded::<Vec<(String, bool)>>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(ssids.iter().map(|s| read_wifi_profile_security(s)).collect());
        });
        glib::spawn_future_local(async move {
            let Ok(found) = rx.recv().await else { return };
            for ((_, lock, lbl), (label, secured)) in security_slots.iter().zip(found) {
                lbl.set_label(&label);
                lock.set_opacity(if secured { 1.0 } else { 0.0 });
            }
        });
    }

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(600)
        .child(&content)
        .build();

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::End)
        .css_classes(["wifi-details-footer"])
        .build();
    let (done_wrap, done_btn) = make_squircle_button(t("settings_wifi.adv_done"), true, None);
    done_wrap.set_width_request(64);
    footer.append(&done_wrap);

    let d_done = dialog.clone();
    let ban_done = banner.clone();
    let rel_done = trigger_reload.clone();
    done_btn.connect_clicked(move |_| {
        let mut prefs = WifiPreferences::load();
        let (change, toggle) = (change_sw.is_active(), toggle_sw.is_active());
        // También si una opción ya activa no funciona aún (carpeta sin preparar o sin la
        // etiqueta SELinux de una versión anterior).
        let admin_changed = change != change_was
            || toggle != toggle_was
            || ((change || toggle) && !wifi_admin_support_ready());
        let legacy_changed = legacy_sw.is_active() != prefs.show_legacy_networks;
        prefs.show_legacy_networks = legacy_sw.is_active();
        crate::close_attached_modal(&d_done);
        if admin_changed {
            let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(apply_wifi_admin_flags(change, toggle));
            });
            let ban = ban_done.clone();
            glib::spawn_future_local(async move {
                if let Ok(Err(err)) = rx.recv().await {
                    ban.set_label(&tf("settings_wifi.admin_save_error", &[("err", &err)]));
                    ban.set_visible(true);
                }
            });
        }
        prefs.save();
        if legacy_changed {
            rel_done(false);
        }
    });

    let vbox = GtkBox::builder().orientation(Orientation::Vertical).build();
    vbox.append(&scroll);
    vbox.append(&GtkBox::builder().css_classes(["wifi-details-footer-sep"]).build());
    vbox.append(&footer);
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
        } else if key == "IP6.GATEWAY" {
            details.ip6_gateway = val;
        } else if key.starts_with("IP6.DNS") {
            details.ip6_dns.push(val);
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
    fn parses_wifi_connection_settings_for_details_modal() {
        let raw = "yes\nstable\nno\nauto\nauto\nlan,home.arpa\nauto\n";
        let cfg = parse_wifi_connection_settings(raw);
        assert!(cfg.autoconnect && !cfg.metered);
        assert_eq!(cfg.cloned_mac, "stable");
        assert_eq!(private_mode_index(&cfg.cloned_mac), 0);
        assert_eq!(cfg.dns_search, vec!["lan".to_string(), "home.arpa".to_string()]);
        let cfg = parse_wifi_connection_settings("no\n\nyes\nmanual\ndisabled\n\n1400\n");
        assert!(!cfg.autoconnect && cfg.metered);
        assert_eq!(private_mode_index(&cfg.cloned_mac), 1);
        assert_eq!(private_mode_index("random"), 2);
        assert!(cfg.dns_search.is_empty());
        assert_eq!(cfg.mtu, "1400");
    }

    #[test]
    fn converts_subnet_mask_to_prefix_and_reads_manual_ip_fields() {
        assert_eq!(ipv4_mask_to_prefix("255.255.255.0"), Some(24));
        assert_eq!(ipv4_mask_to_prefix("255.255.240.0"), Some(20));
        assert_eq!(ipv4_mask_to_prefix("255.0.255.0"), None);
        assert_eq!(ipv4_mask_to_prefix("hola"), None);
        assert_eq!(split_first_cidr("192.168.1.50/24, 10.0.0.2/8"), ("192.168.1.50".to_string(), Some(24)));
        assert_eq!(split_first_cidr(""), (String::new(), None));
        let raw = "yes\n\nunknown\nmanual\nauto\n\nauto\nmi-id\n192.168.1.50/24\n192.168.1.1\n\n\n";
        let cfg = parse_wifi_connection_settings(raw);
        assert_eq!(ipv4_method_index(&cfg.ipv4_method, &cfg.ipv4_addresses), 2);
        assert_eq!(ipv4_method_index("auto", "192.168.1.60/24"), 1);
        assert_eq!(ipv4_method_index("auto", ""), 0);
        assert_eq!(cfg.dhcp_client_id, "mi-id");
        assert_eq!(cfg.ipv4_addresses, "192.168.1.50/24");
        assert_eq!(cfg.ipv4_gateway, "192.168.1.1");
        assert_eq!(ipv6_method_index("ignore"), 3);
        assert_eq!(ipv6_method_index("link-local"), 2);
    }

    #[test]
    fn parses_manual_dns_and_validates_dns_entries() {
        let raw = "yes\n\nno\nauto\nauto\nlan\nauto\n\n\n\n\n\n1.1.1.1,8.8.8.8\n2606:4700::1111\nyes\n";
        let cfg = parse_wifi_connection_settings(raw);
        assert_eq!(cfg.dns_servers, vec!["1.1.1.1", "8.8.8.8", "2606:4700::1111"]);
        assert!(cfg.ignore_auto_dns);
        assert_eq!(cfg.dns_search, vec!["lan"]);
        assert!(is_ip_address("200.52.170.150") && is_ip_address("fe80::1"));
        assert!(!is_ip_address("300.1.1.1") && !is_ip_address("dns.google"));
        assert!(is_search_domain("home.arpa") && is_search_domain("corp-1.example.com"));
        assert!(!is_search_domain("bad domain") && !is_search_domain("a..b") && !is_search_domain(""));
    }

    #[test]
    fn reads_and_updates_samba_global_settings() {
        let raw = "# comentario\n[global]\n\tworkgroup = SAMBA\n\tsecurity = user\n\n[homes]\n\tcomment = Home\n";
        let cfg = parse_smb_global(raw);
        assert_eq!(cfg.workgroup.as_deref(), Some("SAMBA"));
        assert_eq!(cfg.netbios_name, None);
        assert!(cfg.wins_servers.is_empty());

        let new = SmbGlobalSettings {
            netbios_name: Some("FEDORA".into()),
            workgroup: Some("WORKGROUP".into()),
            wins_servers: vec!["192.168.1.2".into(), "10.0.0.3".into()],
        };
        let out = update_smb_global(raw, &new);
        assert_eq!(parse_smb_global(&out), new);
        // El resto del archivo no cambia y las claves nuevas quedan dentro de [global].
        assert!(out.contains("\tsecurity = user") && out.contains("[homes]\n\tcomment = Home"));
        let global_end = out.find("[homes]").unwrap();
        assert!(out.find("netbios name = FEDORA").unwrap() < global_end);
        assert!(out.contains("\tworkgroup = WORKGROUP") && !out.contains("SAMBA"));

        // Quitar los servidores WINS elimina la clave.
        let cleared = update_smb_global(&out, &SmbGlobalSettings { wins_servers: Vec::new(), ..new.clone() });
        assert!(!cleared.contains("wins server"));
        // Sin sección [global] se crea una.
        let fresh = update_smb_global("", &new);
        assert_eq!(parse_smb_global(&fresh), new);
        // Samba ignora mayúsculas y espacios en las claves.
        assert_eq!(parse_smb_global("[Global]\nNetBIOSName = MI-PC\n").netbios_name.as_deref(), Some("MI-PC"));
        assert!(is_netbios_name("MACBOOKAIR-BFD5") && !is_netbios_name("NOMBRE-DEMASIADO-LARGO") && !is_netbios_name("con espacio"));
    }

    #[test]
    fn converts_ipv4_prefix_to_subnet_mask() {
        assert_eq!(ipv4_prefix_to_mask(24), "255.255.255.0");
        assert_eq!(ipv4_prefix_to_mask(20), "255.255.240.0");
        assert_eq!(ipv4_prefix_to_mask(32), "255.255.255.255");
        assert_eq!(ipv4_prefix_to_mask(0), "0.0.0.0");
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

    #[test]
    fn proxy_settings_round_trip_with_gnome_modes() {
        let gnome = GnomeProxy {
            mode: "manual".into(),
            ignore_hosts: vec!["*.local".into(), "169.254/16".into(), "<local>".into()],
            http_host: "proxy.lan".into(),
            http_port: 3128,
            http_enabled: true,
            http_use_auth: true,
            http_user: "ana".into(),
            http_password: "x".into(),
            https_port: 443,
            socks_host: "socks.lan".into(),
            socks_port: 1080,
            ..Default::default()
        };
        let s = proxy_settings_from_gnome(&gnome);
        assert!(s.http.enabled && s.http.auth && s.socks.enabled);
        assert!(!s.https.enabled && !s.auto_config && !s.auto_discovery);
        assert!(s.exclude_simple);
        assert_eq!(s.bypass, vec!["*.local", "169.254/16"]);
        assert_eq!(proxy_settings_to_gnome(&s), gnome);

        // WPAD: modo automático con la URL vacía, aunque haya una URL escrita.
        let mut wpad = s.clone();
        wpad.auto_discovery = true;
        wpad.pac_url = "http://wpad/x.pac".into();
        let g = proxy_settings_to_gnome(&wpad);
        assert_eq!((g.mode.as_str(), g.autoconfig_url.as_str()), ("auto", ""));
        assert!(!g.http_enabled);

        // PAC gana a la detección.
        let mut pac = wpad.clone();
        pac.auto_config = true;
        let g = proxy_settings_to_gnome(&pac);
        assert_eq!((g.mode.as_str(), g.autoconfig_url.as_str()), ("auto", "http://wpad/x.pac"));
        let back = proxy_settings_from_gnome(&g);
        assert!(back.auto_config && !back.auto_discovery && !back.http.enabled);

        // Todo apagado: sin proxy y sin servidores.
        let off = ProxySettings::default();
        let g = proxy_settings_to_gnome(&off);
        assert_eq!(g.mode, "none");
        assert!(g.http_host.is_empty() && g.ignore_hosts.is_empty());
    }

    #[test]
    fn proxy_bypass_and_validators() {
        assert_eq!(
            parse_proxy_bypass("*.local, 169.254/16\nlocalhost,,<local>"),
            vec!["*.local", "169.254/16", "localhost"]
        );
        assert!(is_proxy_host("proxy.example.com") && is_proxy_host("10.0.0.1"));
        assert!(!is_proxy_host("") && !is_proxy_host("http://proxy") && !is_proxy_host("a b"));
        assert!(is_pac_url("http://wpad/proxy.pac") && is_pac_url("FILE:///etc/p.pac"));
        assert!(!is_pac_url("wpad/proxy.pac") && !is_pac_url("https://") && !is_pac_url("http://a b"));
    }

    #[test]
    fn hardware_mac_and_mtu() {
        let private = "3: wlp4s0: <BROADCAST,MULTICAST,UP> mtu 1500 qdisc noqueue state UP \\    link/ether 96:6a:42:e2:cd:5b brd ff:ff:ff:ff:ff:ff permaddr 4C:49:6C:28:66:99\\    altname wlx4c496c286699";
        assert_eq!(parse_ip_link_mac(private).as_deref(), Some("4c:49:6c:28:66:99"));
        let plain = "3: wlp4s0: <UP> mtu 1500 \\    link/ether 74:0e:a4:91:bf:d5 brd ff:ff:ff:ff:ff:ff";
        assert_eq!(parse_ip_link_mac(plain).as_deref(), Some("74:0e:a4:91:bf:d5"));
        assert_eq!(parse_wifi_mtu("auto"), 0);
        assert_eq!(parse_wifi_mtu("1400"), 1400);
        assert_eq!(mtu_selection(0), (false, false));
        assert_eq!(mtu_selection(1500), (true, false));
        assert_eq!(mtu_selection(1400), (true, true));
    }

    #[test]
    fn dot1x_profile_parsing() {
        assert_eq!(parse_dot1x_profile(""), None);
        assert_eq!(parse_dot1x_profile("\n"), None);
        let p = parse_dot1x_profile("peap,ttls\nDOMINIO\\\\ana\\:1\n").unwrap();
        assert_eq!(p.methods, vec!["PEAP", "TTLS"]);
        assert_eq!(p.identity, "DOMINIO\\ana:1");
    }

    #[test]
    fn advanced_polkit_rules_and_security_labels() {
        // La regla instalada consulta los mismos archivos que crea Ajustes.
        for flag in [WIFI_ADMIN_CHANGE_NETWORKS, WIFI_ADMIN_TOGGLE_WIFI] {
            assert!(WIFI_POLKIT_RULES.contains(&format!("\"{flag}\"")));
        }
        assert!(WIFI_POLKIT_RULES.contains(&format!("{WIFI_ADMIN_FLAG_DIR}/")));
        assert!(WIFI_POLKIT_RULES.contains("org.freedesktop.NetworkManager.network-control"));
        assert!(WIFI_POLKIT_RULES.contains("org.freedesktop.NetworkManager.enable-disable-wifi"));
        assert!(WIFI_POLKIT_RULES.contains("AUTH_ADMIN_KEEP"));

        assert!(is_legacy_wifi_security("WEP"));
        assert!(is_legacy_wifi_security("WPA1"));
        assert!(!is_legacy_wifi_security("WPA1 WPA2"));
        assert!(!is_legacy_wifi_security("WPA3") && !is_legacy_wifi_security(""));

        assert_eq!(wifi_profile_security_label("sae", ""), t("settings_wifi.sec_wpa3_personal"));
        assert_eq!(wifi_profile_security_label("wpa-psk", ""), t("settings_wifi.sec_wpa2_personal"));
        assert_eq!(wifi_profile_security_label("wpa-psk", "wpa"), t("settings_wifi.sec_wpa_personal"));
        assert_eq!(wifi_profile_security_label("", ""), t("settings_wifi.sec_none"));
        assert_eq!(wifi_profile_security_label("wpa-eap", "rsn"), t("settings_wifi.sec_wpa2_enterprise"));
    }
}
