//! Piezas pequeñas de la interfaz: mosaicos, filas, monogramas, estados vacíos y la tarjeta de
//! Grupos compartidos.

use super::glyphs::{self, Glyph, Rgb};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Overlay, StateFlags};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::button::Look;
use malus_de_ui::tokens::{radius, Rgba};
use malus_de_ui::{paint, shape};
use passwords_core::model::{Item, WifiSecurity};
use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;

/// Mosaico de la barra lateral.
pub struct Tile {
    /// Lo que se coloca en la rejilla: el fondo squircle con el botón encima.
    pub root: Overlay,
    pub button: Button,
    pub count: Label,
    selected: Rc<Cell<bool>>,
    badge: DrawingArea,
    backdrop: DrawingArea,
}

impl Tile {
    /// `color` es el del glifo; `fill`, el relleno del mosaico seleccionado.
    pub fn new(title: &str, glyph: Glyph, color: Rgb, fill: Rgb) -> Self {
        let selected = Rc::new(Cell::new(false));
        // Holgura en márgenes del contenido y no en el `padding` del botón, que otras hojas
        // (con más prioridad o más específicas para algún estado) pueden pisar: el texto no
        // debe tocar la curva de la esquina (radio 32, n = 4.2) en ningún mosaico.
        let col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_top(10)
            .margin_bottom(11)
            .build();
        let top = GtkBox::builder().orientation(Orientation::Horizontal).build();
        let badge = DrawingArea::builder().content_width(26).content_height(26).valign(Align::Start).build();
        {
            let selected = selected.clone();
            badge.set_draw_func(move |_, cr, w, _| {
                let white = (1.0, 1.0, 1.0);
                if selected.get() {
                    glyphs::badge(cr, glyph, w as f64, white, color);
                } else {
                    glyphs::badge(cr, glyph, w as f64, color, white);
                }
            });
        }
        top.append(&badge);
        let count = Label::builder()
            .label("0")
            .hexpand(true)
            .xalign(1.0)
            .valign(Align::Start)
            .css_classes(["pw-tile-count"])
            .build();
        top.append(&count);
        col.append(&top);
        col.append(
            &Label::builder()
                .label(title)
                .xalign(0.0)
                // Solo se parte en espacios («Llaves de acceso»): Pango también corta tras un
                // guion, y «Wi-Fi» se medía con el alto de dos líneas («Wi-» / «Fi») aunque se
                // pintaba en una, así que quedaba desplazada hacia abajo y fuera del mosaico.
                .wrap(title.contains(' '))
                .lines(2)
                .max_width_chars(8)
                .vexpand(true)
                .valign(Align::End)
                .css_classes(["pw-tile-title"])
                .build(),
        );
        let button = Button::builder()
            .child(&col)
            .has_frame(false)
            // El título se estira dentro del mosaico, no hacia la barra lateral.
            .vexpand(false)
            .css_classes(["pw-tile"])
            .build();
        let (root, backdrop) = {
            let selected = selected.clone();
            let btn = button.downgrade();
            malus_de_ui::surface::backdrop(&button, radius::TILE, move |area| {
                if selected.get() {
                    return Rgba::new(fill.0, fill.1, fill.2, 1.0);
                }
                let flags = btn.upgrade().map(|b| b.state_flags()).unwrap_or(StateFlags::NORMAL);
                let alpha = if flags.contains(StateFlags::ACTIVE) {
                    0.13
                } else if flags.contains(StateFlags::PRELIGHT) {
                    0.09
                } else {
                    0.055
                };
                paint::foreground(area).with_alpha(alpha)
            })
        };
        Self { root, button, count, selected, badge, backdrop }
    }

    pub fn set_selected(&self, selected: bool) {
        if self.selected.replace(selected) != selected {
            self.badge.queue_draw();
            self.backdrop.queue_draw();
        }
        if selected {
            self.button.add_css_class("selected");
        } else {
            self.button.remove_css_class("selected");
        }
    }
}

/// Estado vacío: glifo, título, texto y un botón opcional.
pub struct Empty {
    pub root: GtkBox,
    pub glyph: DrawingArea,
    pub glyph_kind: Rc<Cell<Glyph>>,
    /// Llave del tema de iconos para `Glyph::Keys` (en lugar del glifo de Cairo).
    icon: gtk4::Image,
    with_glyph: bool,
    pub title: Label,
    pub body: Label,
    pub button: Button,
}

pub fn empty_state(with_glyph: bool) -> Empty {
    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Center)
        .halign(Align::Center)
        .margin_start(28)
        .margin_end(28)
        .vexpand(true)
        .build();
    let glyph_kind = Rc::new(Cell::new(Glyph::Keys));
    let glyph = DrawingArea::builder()
        .content_width(54)
        .content_height(54)
        .halign(Align::Center)
        .margin_bottom(14)
        .css_classes(["pw-empty-glyph"])
        .visible(with_glyph)
        .build();
    {
        let kind = glyph_kind.clone();
        glyph.set_draw_func(move |a, cr, w, h| {
            let c = a.color();
            let fg = (c.red() as f64, c.green() as f64, c.blue() as f64);
            // El hueco de la llave se pinta con el fondo de la vista.
            let bg = if fg.0 > 0.5 { (0.12, 0.12, 0.12) } else { (1.0, 1.0, 1.0) };
            cr.push_group();
            glyphs::draw(cr, kind.get(), w as f64 / 2.0, h as f64 / 2.0, w as f64, fg, bg);
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(c.alpha() as f64);
        });
    }
    let icon = gtk4::Image::builder()
        .icon_name(KEY_ICON)
        .pixel_size(54)
        .halign(Align::Center)
        .margin_bottom(14)
        .css_classes(["pw-empty-glyph"])
        .visible(false)
        .build();
    let title = Label::builder().css_classes(["pw-empty-title"]).wrap(true).justify(gtk4::Justification::Center).build();
    let body = Label::builder()
        .css_classes(["pw-empty-body"])
        .wrap(true)
        .max_width_chars(38)
        .justify(gtk4::Justification::Center)
        .build();
    let button = Button::builder().halign(Align::Center).margin_top(10).visible(false).css_classes(["pw-soft-button"]).build();
    malus_de_ui::button::style(&button, Look::Soft, 14, 3);
    root.append(&glyph);
    root.append(&icon);
    root.append(&title);
    root.append(&body);
    root.append(&button);
    let empty = Empty { root, glyph, glyph_kind, icon, with_glyph, title, body, button };
    empty.show_glyph();
    empty
}

/// Llave simbólica del tema de iconos (Malus la hereda de Colloid).
const KEY_ICON: &str = "workspacelistentryicon-key-symbolic";

impl Empty {
    /// Llave del tema si es `Glyph::Keys` y el tema la tiene; si no, el glifo de Cairo.
    fn show_glyph(&self) {
        let themed = self.glyph_kind.get() == Glyph::Keys
            && gtk4::gdk::Display::default()
                .is_some_and(|d| gtk4::IconTheme::for_display(&d).has_icon(KEY_ICON));
        self.icon.set_visible(self.with_glyph && themed);
        self.glyph.set_visible(self.with_glyph && !themed);
    }

    pub fn set(&self, glyph: Option<Glyph>, title: &str, body: &str) {
        if let Some(g) = glyph {
            self.glyph_kind.set(g);
            self.glyph.queue_draw();
            self.show_glyph();
        }
        self.title.set_label(title);
        self.body.set_label(body);
        self.body.set_visible(!body.is_empty());
    }
}

/// Monograma gris con la inicial (los iconos de los sitios llegarán en la fase 4).
pub fn monogram(item: &Item, size: i32) -> DrawingArea {
    let title = item.display_title();
    let letter = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
    // Las redes Wi-Fi llevan el glifo en vez de la inicial: en el azul de su mosaico la
    // conectada, en gris las demás.
    let wifi = item.is_wifi();
    let connected = item.wifi.as_ref().is_some_and(|w| w.connected);
    let area = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .valign(Align::Center)
        .css_classes(["pw-monogram"])
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let r = w * 0.2;
        cr.new_sub_path();
        cr.arc(w - r, r, r, -PI / 2.0, 0.0);
        cr.arc(w - r, h - r, r, 0.0, PI / 2.0);
        cr.arc(r, h - r, r, PI / 2.0, PI);
        cr.arc(r, r, r, PI, 1.5 * PI);
        cr.close_path();
        let bg = match (wifi, connected) {
            (true, true) => glyphs::hex(0x5ac8fa),
            (true, false) => glyphs::hex(0xe9e9eb),
            _ => (0.56, 0.56, 0.58),
        };
        cr.set_source_rgb(bg.0, bg.1, bg.2);
        let _ = cr.fill();
        if wifi {
            let fg = if connected { (1.0, 1.0, 1.0) } else { glyphs::hex(0xa1a1a6) };
            glyphs::draw(cr, Glyph::Wifi, w / 2.0, h / 2.0 + h * 0.04, w * 0.72, fg, bg);
            return;
        }
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.select_font_face("Sans", gtk4::cairo::FontSlant::Normal, gtk4::cairo::FontWeight::Normal);
        cr.set_font_size(h * 0.62);
        if let Ok(ext) = cr.text_extents(&letter) {
            cr.move_to(w / 2.0 - ext.width() / 2.0 - ext.x_bearing(), h / 2.0 - ext.height() / 2.0 - ext.y_bearing());
            let _ = cr.show_text(&letter);
        }
    });
    area
}

/// Nombre de la seguridad de una red Wi-Fi, como en Ajustes.
pub fn wifi_security_label(security: WifiSecurity) -> &'static str {
    t(match security {
        WifiSecurity::Open => "passwords.wifi_open",
        WifiSecurity::Wep => "passwords.wifi_wep",
        WifiSecurity::WpaPersonal => "passwords.wifi_wpa",
        WifiSecurity::Wpa3Personal => "passwords.wifi_wpa3",
        WifiSecurity::Wpa2Wpa3Personal => "passwords.wifi_wpa2_wpa3",
        WifiSecurity::Owe => "passwords.wifi_owe",
        WifiSecurity::Enterprise => "passwords.wifi_enterprise",
    })
}

/// Qué muestra la segunda línea de una fila.
pub enum RowSubtitle {
    Username,
    /// Aviso de Seguridad: texto y si va en rojo.
    Warning(&'static str, bool),
}

/// Fila de la lista: monograma, título y nombre de usuario (o aviso), con separador.
pub fn list_row(item: &Item, subtitle: RowSubtitle) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["pw-row"])
        .build();
    row.append(&monogram(item, 31));
    let col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Fill)
        .hexpand(true)
        .css_classes(["pw-row-text"])
        .build();
    col.append(
        &Label::builder()
            .label(item.display_title())
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["pw-row-title"])
            .build(),
    );
    let (text, red) = match subtitle {
        RowSubtitle::Username if item.is_wifi() => {
            let info = item.wifi.clone().unwrap_or_default();
            let security = wifi_security_label(info.security);
            let text = if info.connected { tf("passwords.wifi_connected", &[("security", security)]) } else { security.to_string() };
            (text, false)
        }
        RowSubtitle::Username => {
            let text = if !item.username.is_empty() {
                item.username.clone()
            } else {
                t("passwords.no_username").to_string()
            };
            (text, false)
        }
        RowSubtitle::Warning(text, red) => (text.to_string(), red),
    };
    let sub = Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["pw-row-subtitle"])
        .build();
    if red {
        sub.add_css_class("pw-red");
    }
    col.append(&sub);
    row.append(&col);
    row
}

/// Tarjeta «Compartir contraseñas y llaves de acceso» de la barra lateral. Los grupos
/// compartidos llegarán con Graft (ADR 0018): «Empezar» queda desactivado.
pub fn share_card(on_close: impl Fn() + 'static) -> Overlay {
    let card = GtkBox::builder().orientation(Orientation::Horizontal).spacing(10).css_classes(["pw-share-card"]).build();
    let icon_box = GtkBox::builder().css_classes(["pw-share-icon"]).valign(Align::Start).build();
    let icon = DrawingArea::builder().content_width(30).content_height(30).build();
    icon.set_draw_func(|_, cr, w, h| {
        shape::squircle(cr, 0.0, 0.0, w as f64, h as f64, radius::BUTTON);
        shape::fill(cr, Rgba::new(1.0, 1.0, 1.0, 0.9));
        glyphs::draw(cr, Glyph::People, w as f64 / 2.0, h as f64 / 2.0, w as f64 * 0.8, glyphs::hex(0x0a84ff), (1.0, 1.0, 1.0));
    });
    icon_box.append(&icon);
    card.append(&icon_box);
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).hexpand(true).build();
    let head = GtkBox::builder().spacing(4).build();
    head.append(
        &Label::builder()
            .label(t("passwords.share_title"))
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(14)
            .hexpand(true)
            .css_classes(["pw-share-title"])
            .build(),
    );
    let close = Button::builder().icon_name("window-close-symbolic").has_frame(false).valign(Align::Start).css_classes(["pw-share-close"]).build();
    close.connect_clicked(move |_| on_close());
    head.append(&close);
    col.append(&head);
    col.append(&Label::builder().label(t("passwords.share_body")).xalign(0.0).wrap(true).max_width_chars(16).css_classes(["pw-share-body"]).build());
    col.append(&gtk4::Separator::builder().css_classes(["pw-share-sep"]).margin_top(6).margin_bottom(6).build());
    col.append(
        &Button::builder()
            .label(t("passwords.share_start"))
            .halign(Align::Start)
            .sensitive(false)
            .tooltip_text(t("passwords.share_later"))
            .css_classes(["pw-soft-button"])
            .build(),
    );
    if let Some(start) = col.last_child().and_downcast::<Button>() {
        malus_de_ui::button::style(&start, Look::Soft, 14, 3);
    }
    card.append(&col);
    malus_de_ui::surface::backdrop(&card, radius::TILE, |area| paint::foreground(area).with_alpha(0.055)).0
}

/// Formato corto de fecha local («20 dic 2026, 14:05»).
pub fn format_date(unix: i64) -> String {
    glib::DateTime::from_unix_local(unix)
        .and_then(|d| d.format("%e %b %Y, %H:%M"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}
