//! Piezas pequeñas que comparten la ventana, las barras y los diálogos.

use gtk4::prelude::*;
use gtk4::{gdk, Align, Box as GtkBox, Button, Label, Orientation};
use malus_de_common::ipc::IpcMessage;
use malus_de_ui::bubble::{self, Bubble};
use preview_core::annot::Color;
use preview_core::raster::Raster;
use std::rc::Rc;

pub fn tell_compositor(message: IpcMessage) {
    if let Err(e) = malus_de_common::ipc::send_ipc_message(&message) {
        tracing::warn!("El compositor no contesta: {e}");
    }
}

/// Nombre de icono de la app.
pub fn icon_name(id: &str) -> String {
    format!("preview-{id}-symbolic")
}

pub fn image(id: &str, size: i32) -> gtk4::Image {
    gtk4::Image::builder().icon_name(icon_name(id)).pixel_size(size).build()
}

/// Botón de la barra, de 38 × 29, con su acción.
pub fn tool(id: &str, tip: &str, action: Option<&str>) -> Button {
    let b = Button::builder().child(&image(id, 16)).tooltip_text(tip).has_frame(false).valign(Align::Center).css_classes(["pv-tool"]).build();
    b.set_focus_on_click(false);
    if let Some(a) = action {
        b.set_action_name(Some(&format!("app.{a}")));
    }
    b
}

/// Flecha ⌄ que abre un menú junto a un botón.
pub fn chevron(tip: &str) -> Button {
    let b = Button::builder().child(&gtk4::Image::builder().icon_name("pan-down-symbolic").pixel_size(11).build()).tooltip_text(tip).has_frame(false).valign(Align::Center).css_classes(["pv-tool", "pv-chevron"]).build();
    b.set_focus_on_click(false);
    b
}

/// Botón con icono y ⌄ a la vez.
pub fn drop_button(id: &str, tip: &str) -> Button {
    let row = GtkBox::builder().spacing(1).halign(Align::Center).build();
    row.append(&image(id, 16));
    row.append(&gtk4::Image::builder().icon_name("pan-down-symbolic").pixel_size(10).build());
    let b = Button::builder().child(&row).tooltip_text(tip).has_frame(false).valign(Align::Center).css_classes(["pv-tool", "pv-drop"]).build();
    b.set_focus_on_click(false);
    b
}

/// Marca un botón de alternar como encendido.
pub fn set_on(b: &impl IsA<gtk4::Widget>, on: bool) {
    if on {
        b.add_css_class("on");
    } else {
        b.remove_css_class("on");
    }
}

pub fn capsule(children: &[&gtk4::Widget]) -> GtkBox {
    let p = malus_de_ui::glass::GlassPill::new_box();
    p.add_css_class("pv-pill");
    p.set_valign(Align::Center);
    children.iter().for_each(|c| p.append(*c));
    p
}

/// Menú que se hace al abrirse.
pub struct Menu {
    pub pop: Bubble,
}

impl Menu {
    pub fn new() -> Self {
        Self { pop: Bubble::menu() }
    }

    pub fn item(&self, text: &str, icon: &str, on: bool, f: impl Fn() + 'static) -> Button {
        let row = GtkBox::new(Orientation::Horizontal, 7);
        row.append(&Label::builder().label(if on { "✓" } else { "" }).width_request(12).build());
        if !icon.is_empty() {
            row.append(&gtk4::Image::builder().icon_name(icon).pixel_size(15).build());
        }
        row.append(&Label::builder().label(text).xalign(0.0).hexpand(true).build());
        self.row(&row, f)
    }

    /// Fila con lo que sea dentro.
    pub fn row(&self, content: &impl IsA<gtk4::Widget>, f: impl Fn() + 'static) -> Button {
        let b = Button::builder().child(content).has_frame(false).build();
        malus_de_ui::button::style_menu_row(&b, 6, 4);
        let p = self.pop.popover.downgrade();
        let f = Rc::new(f);
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            // Ya cerrado: puede abrir un diálogo.
            let f = f.clone();
            glib::idle_add_local_once(move || f());
        });
        self.pop.body.append(&b);
        b
    }

    /// Fila que lanza una acción de la app; sale apagada si no se puede usar.
    pub fn action(&self, app: &gtk4::Application, text: &str, icon: &str, action: &'static str) {
        let a = app.clone();
        let b = self.item(text, icon, false, move || super::menu::activate(&a, action));
        b.set_sensitive(app.lookup_action(action).is_some_and(|a| a.is_enabled()));
    }

    pub fn sep(&self) {
        self.pop.body.append(&bubble::separator());
    }

    pub fn heading(&self, text: &str) {
        self.pop.body.append(&bubble::heading(text));
    }

    pub fn add(&self, w: &impl IsA<gtk4::Widget>) {
        self.pop.body.append(w);
    }

    pub fn popup(self, anchor: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>) {
        popup(&self.pop.popover, anchor, at);
    }
}

/// Abre un popover sobre `anchor` (o en un punto suyo) y lo suelta al cerrarse.
pub fn popup(pop: &gtk4::Popover, anchor: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>) {
    pop.set_parent(anchor);
    pop.set_position(gtk4::PositionType::Bottom);
    if let Some((x, y)) = at {
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.set_offset(0, 0);
        pop.set_halign(Align::Start);
    }
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || {
            if p.parent().is_some() {
                p.unparent();
            }
        });
    });
    pop.popup();
}

/// Colores de la paleta: grises y seis tonos en cinco claridades.
fn palette() -> Vec<Vec<Color>> {
    let mut rows: Vec<Vec<Color>> = vec![(0..9).map(|i| f64::from(i) / 8.0).map(|v| (v, v, v, 1.0)).collect()];
    let hues = [0.0, 0.07, 0.135, 0.33, 0.48, 0.58, 0.68, 0.78, 0.92];
    for (s, v) in [(1.0, 0.45), (0.95, 0.70), (0.88, 0.92), (0.55, 0.96), (0.25, 0.98)] {
        rows.push(
            hues.iter()
                .map(|h| {
                    let (r, g, b) = gtk4::hsv_to_rgb(*h, s, v);
                    (f64::from(r), f64::from(g), f64::from(b), 1.0)
                })
                .collect(),
        );
    }
    rows
}

fn dot(c: Option<Color>, size: i32, on: bool) -> gtk4::DrawingArea {
    let a = gtk4::DrawingArea::builder().content_width(size).content_height(size).can_target(false).build();
    a.set_draw_func(move |a, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let fg = a.color();
        malus_de_ui::shape::squircle(cr, 1.0, 1.0, w - 2.0, h - 2.0, w * 0.3);
        match c {
            Some(c) => {
                cr.set_source_rgba(c.0, c.1, c.2, c.3);
                let _ = cr.fill_preserve();
            }
            None => {
                cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
                let _ = cr.fill_preserve();
                let _ = cr.save();
                cr.clip_preserve();
                cr.new_path();
                cr.move_to(1.0, h - 1.0);
                cr.line_to(w - 1.0, 1.0);
                cr.set_source_rgba(0.88, 0.2, 0.18, 1.0);
                cr.set_line_width(1.6);
                let _ = cr.stroke();
                let _ = cr.restore();
                malus_de_ui::shape::squircle(cr, 1.0, 1.0, w - 2.0, h - 2.0, w * 0.3);
            }
        }
        if on {
            let a = malus_de_ui::tokens::accent();
            cr.set_source_rgba(a.r, a.g, a.b, 1.0);
            cr.set_line_width(2.0);
        } else {
            cr.set_source_rgba(f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), 0.25);
            cr.set_line_width(1.0);
        }
        let _ = cr.stroke();
    });
    a
}

/// Muestra de color suelta.
pub fn swatch(c: Option<Color>, size: i32) -> gtk4::DrawingArea {
    dot(c, size, false)
}

/// Paleta para un menú: la rejilla, «Sin color» si se puede y «Más colores…».
pub fn palette_box(now: Option<Color>, none: Option<&str>, more: &str, window: &gtk4::Window, close: &gtk4::Popover, pick: impl Fn(Option<Color>) + 'static) -> GtkBox {
    let pick = Rc::new(pick);
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).css_classes(["pv-palette"]).build();
    let grid = gtk4::Grid::builder().column_spacing(4).row_spacing(4).build();
    let near = |a: Color, b: Color| (a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs() < 0.02;
    for (y, row) in palette().into_iter().enumerate() {
        for (x, c) in row.into_iter().enumerate() {
            let b = Button::builder().child(&dot(Some(c), 20, now.is_some_and(|n| near(n, c)))).has_frame(false).css_classes(["pv-dot"]).build();
            let (p, pop) = (pick.clone(), close.downgrade());
            b.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                p(Some(c));
            });
            grid.attach(&b, x as i32, y as i32, 1, 1);
        }
    }
    root.append(&grid);
    if let Some(text) = none {
        let row = GtkBox::new(Orientation::Horizontal, 7);
        row.append(&dot(None, 18, now.is_none()));
        row.append(&Label::new(Some(text)));
        let b = Button::builder().child(&row).has_frame(false).build();
        malus_de_ui::button::style_menu_row(&b, 4, 4);
        let (p, pop) = (pick.clone(), close.downgrade());
        b.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            p(None);
        });
        root.append(&b);
    }
    let b = malus_de_ui::button::menu_row(more);
    let (w, pop) = (window.downgrade(), close.downgrade());
    b.connect_clicked(move |_| {
        if let Some(p) = pop.upgrade() {
            p.popdown();
        }
        let c = now.unwrap_or((0.0, 0.0, 0.0, 1.0));
        let p = pick.clone();
        choose_color(w.upgrade().as_ref(), c, move |c| p(Some(c)));
    });
    root.append(&b);
    root
}

/// Selector de color completo del sistema.
pub fn choose_color(parent: Option<&gtk4::Window>, now: Color, then: impl FnOnce(Color) + 'static) {
    let d = gtk4::ColorDialog::builder().with_alpha(true).modal(true).build();
    let c = gdk::RGBA::new(now.0 as f32, now.1 as f32, now.2 as f32, now.3 as f32);
    d.choose_rgba(parent, Some(&c), gtk4::gio::Cancellable::NONE, move |r| {
        if let Ok(c) = r {
            then((f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), f64::from(c.alpha())));
        }
    });
}

pub fn label(text: &str, class: &str) -> Label {
    Label::builder().label(text).xalign(0.0).css_classes([class]).build()
}

/// Texto que se parte en líneas.
pub fn para(text: &str, class: &str, chars: i32) -> Label {
    Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk4::pango::WrapMode::WordChar).max_width_chars(chars).css_classes([class]).build()
}

pub fn one_line(text: &str, class: &str) -> Label {
    let l = label(text, class);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    l
}

/// Fila «Etiqueta: control» de un formulario, con las etiquetas alineadas a la derecha.
pub struct Form {
    pub grid: gtk4::Grid,
    rows: std::cell::Cell<i32>,
}

impl Form {
    pub fn new() -> Self {
        Self { grid: gtk4::Grid::builder().column_spacing(10).row_spacing(9).build(), rows: std::cell::Cell::new(0) }
    }

    pub fn add(&self, text: &str, control: &impl IsA<gtk4::Widget>) -> Label {
        let l = Label::builder().label(text).xalign(1.0).valign(Align::Center).css_classes(["pv-form-label"]).build();
        let y = self.rows.replace(self.rows.get() + 1);
        if !text.is_empty() {
            self.grid.attach(&l, 0, y, 1, 1);
        }
        control.set_halign(Align::Start);
        self.grid.attach(control, 1, y, 1, 1);
        l
    }

    /// Como [`Self::add`], pero el control llena el ancho.
    pub fn wide(&self, text: &str, control: &impl IsA<gtk4::Widget>) {
        self.add(text, control);
        control.set_halign(Align::Fill);
        control.set_hexpand(true);
    }
}

pub fn check(text: &str, on: bool) -> gtk4::CheckButton {
    gtk4::CheckButton::builder().label(text).active(on).build()
}

pub fn entry(text: &str, chars: i32) -> (gtk4::Overlay, gtk4::Entry) {
    let e = gtk4::Entry::builder().text(text).width_chars(chars).css_classes(["pv-entry"]).build();
    (malus_de_ui::field::wrap(&e, Some(7.0)), e)
}

pub fn password_entry() -> (gtk4::Overlay, gtk4::PasswordEntry) {
    let e = gtk4::PasswordEntry::builder().show_peek_icon(true).width_chars(22).css_classes(["pv-entry"]).build();
    (malus_de_ui::field::wrap(&e, Some(7.0)), e)
}

/// Número escrito a mano, con coma o punto. `None` si no lo es.
pub fn number(e: &gtk4::Entry) -> Option<f64> {
    e.text().trim().trim_end_matches('%').trim().replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite())
}

pub fn raster_of(t: &gdk::Texture) -> Raster {
    let (w, h) = (t.width().max(1) as usize, t.height().max(1) as usize);
    let mut px = vec![0u8; w * h * 4];
    // Por defecto baja en BGRA premultiplicado, como un `Raster`.
    t.download(&mut px, w * 4);
    Raster::new(w, h, px)
}

/// «956 KB (956,157 bytes)».
pub fn bytes(n: u64) -> String {
    glib::format_size(n).replace('\u{a0}', " ")
}

pub fn grouped(n: u64) -> String {
    let s = n.to_string();
    let sep = if malus_de_common::i18n::current_language() == malus_de_common::i18n::Language::En { ',' } else { '\u{202f}' };
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// Fecha y hora cortas en el idioma de la interfaz.
pub fn date(secs: i64) -> String {
    glib::DateTime::from_unix_local(secs).ok().and_then(|d| d.format("%-d %b %Y, %H:%M").ok()).map(|s| s.to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn digits_are_grouped_by_thousands() {
        assert_eq!(super::grouped(956_157).chars().filter(char::is_ascii_digit).count(), 6);
        assert_eq!(super::grouped(1).as_str(), "1");
        assert_eq!(super::grouped(1_000_000).chars().count(), 9);
    }
}
