//! Piezas de los paneles de submenú del Centro de Control, con las medidas de macOS Tahoe:
//! cabecera de 42 pt con el título en negrita y, a la derecha, el interruptor; filas de 32 pt con
//! círculo de 26 pt; separadores de 1 pt; y pie de 34 pt que abre la configuración.
//! No hay botón de volver: se vuelve pulsando el icono de la barra de menús o con Escape.

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation, Overlay, Revealer,
    RevealerTransitionType, Window,
};
use std::process::Command;

use crate::ui::cc_canvas::PanelParts;
use crate::ui::cc_dnd::squircle_path;
use crate::ui::cc_glyphs::{CcGlyph, Glyph};
use malus_de_ui::switch::MacSwitch;

/// Sangría del contenido.
const INSET: i32 = 14;
/// Sangría del resalte de las filas.
const ROW_INSET: i32 = 5;
const HEADER_H: i32 = 42;
const ROW_H: i32 = 32;
const FOOTER_H: i32 = 34;
/// Lado de los círculos de las listas.
const LIST_CIRCLE: i32 = 26;

/// Un panel a medio montar: se le van añadiendo cosas a `body`.
pub struct Panel {
    pub root: GtkBox,
    header: GtkBox,
    header_end: Option<gtk4::Widget>,
    footer: Option<gtk4::Widget>,
    pub body: GtkBox,
}

impl Panel {
    pub fn new(title: &str) -> Self {
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["cct-panel"])
            .build();
        let header = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .height_request(HEADER_H)
            .margin_start(INSET)
            .margin_end(INSET)
            .build();
        header.append(
            &Label::builder()
                .label(title)
                .css_classes(["cct-title"])
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        let body = GtkBox::builder().orientation(Orientation::Vertical).build();
        root.append(&header);
        root.append(&body);
        Self { root, header, header_end: None, footer: None, body }
    }

    /// Cabecera más baja que la normal, para los paneles en los que sigue una barra.
    pub fn with_slider_header(self, height: i32, title_top: i32) -> Self {
        self.header.set_height_request(height);
        if let Some(title) = self.header.first_child() {
            title.set_margin_top(title_top);
        }
        self
    }

    /// Pone el interruptor a la derecha del título.
    pub fn with_switch(mut self, switch: &MacSwitch) -> Self {
        switch.set_valign(Align::Center);
        self.header.append(&**switch);
        self.header_end = Some((**switch).clone().upcast());
        self
    }

    /// Segunda línea bajo el título (el «Activado» de Enfoque).
    pub fn with_subtitle(self) -> (Self, Label) {
        let sub = Label::builder().css_classes(["cct-sub"]).xalign(0.0).build();
        if let Some(title) = self.header.first_child() {
            self.header.remove(&title);
            let col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .valign(Align::Center)
                .hexpand(true)
                .build();
            col.append(&title);
            col.append(&sub);
            self.header.append(&col);
        }
        (self, sub)
    }

    /// Separador y fila final que cierra el Centro de Control y hace `action`.
    pub fn footer(&mut self, label: &str, popover: &Window, action: impl Fn() + 'static) {
        let foot = GtkBox::builder().orientation(Orientation::Vertical).build();
        foot.append(&separator());
        let btn = highlight_button(
            &Label::builder()
                .label(label)
                .css_classes(["cct-text"])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .margin_start(INSET - 7)
                .margin_end(INSET - 7)
                .build(),
            22,
            10.0,
        );
        btn.set_margin_start(7);
        btn.set_margin_end(7);
        btn.set_margin_top((FOOTER_H - 1 - 22) / 2);
        btn.set_margin_bottom(FOOTER_H - 1 - 22 - (FOOTER_H - 1 - 22) / 2);
        let pop = popover.clone();
        btn.connect_clicked(move |_| {
            pop.set_visible(false);
            action();
        });
        foot.append(&btn);
        self.root.append(&foot);
        self.footer = Some(foot.upcast());
    }

    /// Pie que abre un apartado de Ajustes.
    pub fn settings_footer(&mut self, label: &str, popover: &Window, section: &'static str) {
        self.footer(label, popover, move || open_settings(section));
    }

    pub fn parts(&self) -> PanelParts {
        PanelParts {
            header: self.header.clone().upcast(),
            header_end: self.header_end.clone(),
            footer: self.footer.clone(),
        }
    }
}

pub fn open_settings(section: &str) {
    let bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from("malus-de-settings"));
    let mut command = Command::new(bin);
    malus_de_common::config::set_cursor_environment(&mut command);
    if let Err(err) = command.args(["--panel", section]).spawn() {
        tracing::error!("No se pudo abrir Ajustes en «{section}»: {err}");
    }
}

/// Línea de 1 pt con la sangría del contenido.
pub fn separator() -> GtkBox {
    GtkBox::builder()
        .css_classes(["cct-sep"])
        .height_request(1)
        .margin_start(INSET)
        .margin_end(INSET)
        .build()
}

/// Caja vertical con el aire que llevan las listas entre separadores.
pub fn list_box() -> GtkBox {
    GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(5)
        .margin_bottom(5)
        .build()
}

/// Rótulo de una sección de la lista.
pub fn section_label(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["cct-section"])
        .xalign(0.0)
        .height_request(22)

        .margin_start(INSET)
        .margin_end(INSET)
        .build()
}

/// Texto suelto dentro de una lista («No hay dispositivos»).
pub fn note(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["cct-sub"])
        .xalign(0.0)
        .height_request(ROW_H)
        .margin_start(INSET)
        .margin_end(INSET)
        .wrap(true)
        .max_width_chars(30)
        .build()
}

/// Círculo con un icono: blanco con el glifo de color si está activo, translúcido si no.
pub fn circle(icon: &impl IsA<gtk4::Widget>, side: i32, active: bool) -> GtkBox {
    let circle = GtkBox::builder()
        .css_classes(["cct-circle"])
        .width_request(side)
        .height_request(side)
        // El icono se expande para centrarse; el círculo, no.
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    if active {
        circle.add_css_class("cct-circle-on");
    }
    icon.set_hexpand(true);
    icon.set_vexpand(true);
    icon.set_halign(Align::Center);
    icon.set_valign(Align::Center);
    circle.append(icon);
    circle
}

/// Icono de lista: un glifo propio o, si no hay, el del tema.
pub enum ListIcon<'a> {
    Glyph(Glyph),
    Named(&'a str),
}

impl ListIcon<'_> {
    fn circle(&self, active: bool) -> GtkBox {
        match self {
            ListIcon::Glyph(g) => circle(&CcGlyph::new(*g, 0.74).area, LIST_CIRCLE, active),
            ListIcon::Named(name) => circle(
                &Image::builder().icon_name(*name).pixel_size(15).build(),
                LIST_CIRCLE,
                active,
            ),
        }
    }
}

/// Una fila de lista ya montada.
pub struct Row {
    pub button: Button,
    pub content: GtkBox,
}

impl Row {
    /// Añade algo a la derecha.
    pub fn trailing(&self, w: &impl IsA<gtk4::Widget>) {
        w.set_valign(Align::Center);
        self.content.append(w);
    }

    pub fn trailing_text(&self, text: &str) -> Label {
        let lbl = Label::builder().label(text).css_classes(["cct-sub"]).build();
        self.trailing(&lbl);
        lbl
    }
}

/// Fila solo con texto.
pub fn text_row(text: &str) -> Button {
    let button = highlight_button(
        &Label::builder()
            .label(text)
            .css_classes(["cct-text"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .margin_start(INSET - 7)
            .margin_end(INSET - 7)
            .build(),
        24,
        10.0,
    );
    button.set_margin_start(7);
    button.set_margin_end(7);
    button
}

pub fn row(icon: ListIcon<'_>, text: &str, active: bool) -> Row {
    let content = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_start(INSET - ROW_INSET)
        .margin_end(INSET - ROW_INSET)
        .build();
    content.append(&icon.circle(active));
    content.append(
        &Label::builder()
            .label(text)
            .css_classes(["cct-text"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build(),
    );
    let button = highlight_button(&content, ROW_H, 12.0);
    button.set_margin_start(ROW_INSET);
    button.set_margin_end(ROW_INSET);
    Row { button, content }
}

/// Botón sin marco con un resalte squircle al pasar el ratón.
pub fn highlight_button(child: &impl IsA<gtk4::Widget>, height: i32, radius: f64) -> Button {
    let button = Button::builder()
        .css_classes(["cct-plain"])
        .has_frame(false)
        .focus_on_click(false)
        .height_request(height)
        .build();
    let bg = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let weak = button.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let flags = weak.upgrade().map(|b| b.state_flags()).unwrap_or(gtk4::StateFlags::NORMAL);
        let alpha = if flags.contains(gtk4::StateFlags::ACTIVE) {
            0.18
        } else if flags.contains(gtk4::StateFlags::PRELIGHT) {
            0.11
        } else {
            return;
        };
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, radius);
        cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
        let _ = cr.fill();
    });
    let bg_state = bg.clone();
    button.connect_state_flags_changed(move |_, _| bg_state.queue_draw());
    let overlay = Overlay::new();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(child);
    overlay.set_measure_overlay(child, true);
    button.set_child(Some(&overlay));
    button
}

/// «Otras redes ›»: rótulo pulsable que despliega `content`. El cristal sigue al panel mientras
/// crece (`CcCanvas::connect_panel_resized`).
pub fn disclosure(
    title: &str,
    content: &impl IsA<gtk4::Widget>,
    expanded: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> GtkBox {
    let root = GtkBox::builder().orientation(Orientation::Vertical).build();
    let line = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .margin_start(INSET - ROW_INSET)
        .margin_end(INSET - ROW_INSET)
        .build();
    line.append(
        &Label::builder()
            .label(title)
            .css_classes(["cct-section"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let glyph_for = |open: bool| if open { Glyph::ChevronDown } else { Glyph::Chevron };
    let chevron = CcGlyph::new(glyph_for(expanded), 0.9);
    chevron.area.add_css_class("cct-chevron");
    let slot = GtkBox::builder().width_request(12).halign(Align::End).valign(Align::Center).build();
    chevron.area.set_hexpand(true);
    slot.append(&chevron.area);
    line.append(&slot);
    let button = highlight_button(&line, 22, 10.0);
    button.set_margin_start(ROW_INSET);
    button.set_margin_end(ROW_INSET);
    button.set_margin_top(5);
    button.set_margin_bottom(5);
    let revealer = Revealer::builder()
        .transition_type(RevealerTransitionType::SlideDown)
        .transition_duration(220)
        .reveal_child(expanded)
        .child(content)
        .build();
    let rev = revealer.clone();
    button.connect_clicked(move |_| {
        let open = !rev.reveals_child();
        rev.set_reveal_child(open);
        chevron.set(glyph_for(open));
        on_toggle(open);
    });
    root.append(&button);
    root.append(&revealer);
    root
}
