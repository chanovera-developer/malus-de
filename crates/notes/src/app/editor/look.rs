//! Tamaños, márgenes y colores del texto de una nota.

use super::buffer::{Line, NoteBuffer};
use gtk4::prelude::*;
use gtk4::{gdk, glib, pango, Justification, TextTag};
use notes_core::doc::{Align, Highlight, Style};
use std::cell::{Cell, RefCell};

/// Margen a los lados del texto.
pub const MARGIN: i32 = 26;
/// Sitio para la viñeta, el número o la casilla.
pub const MARKER: i32 = 26;
pub const STEP: i32 = 24;
const QUOTE: i32 = 16;
pub const MAX_INDENT: u8 = 8;

/// Tamaño del texto (1 = normal) y tema.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub zoom: f64,
    pub dark: bool,
}

thread_local! {
    static NOW: Cell<Look> = const { Cell::new(Look { zoom: 1.0, dark: false }) };
    static FAMILY: RefCell<String> = RefCell::new("sans-serif".into());
    static BUFFERS: RefCell<Vec<glib::WeakRef<NoteBuffer>>> = const { RefCell::new(Vec::new()) };
    static TAIL: gtk4::CssProvider = gtk4::CssProvider::new();
}

pub fn now() -> Look {
    NOW.with(Cell::get)
}

pub fn accent(dark: bool) -> u32 {
    if dark { 0xdc_a0_30 } else { 0xf0_ae_27 }
}

/// El amarillo de Notas sobre blanco no se lee: para texto, algo más oscuro.
fn ink(dark: bool) -> u32 {
    if dark { 0xe3_ac_45 } else { 0xc9_86_00 }
}

fn rgba(hex: u32, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new((hex >> 16 & 255) as f32 / 255.0, (hex >> 8 & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, alpha)
}

pub fn highlight_name(h: Highlight) -> &'static str {
    match h {
        Highlight::Purple => "purple",
        Highlight::Pink => "pink",
        Highlight::Orange => "orange",
        Highlight::Mint => "mint",
        Highlight::Blue => "blue",
    }
}

/// Color del resaltador: el de la muestra y el del texto resaltado en claro y en oscuro.
pub fn highlight(h: Highlight) -> (u32, u32, u32) {
    match h {
        Highlight::Purple => (0xa0_5b_d6, 0x7c_36_b3, 0xcf_a6_f0),
        Highlight::Pink => (0xe2_5a_8c, 0xb8_2f_63, 0xf5_a5_c1),
        Highlight::Orange => (0xe8_8a_2e, 0xb0_5c_08, 0xf6_bd_82),
        Highlight::Mint => (0x33_b3_9a, 0x0f_7d_68, 0x86_dc_ca),
        Highlight::Blue => (0x3f_8f_e0, 0x1b_64_b0, 0x97_c5_f5),
    }
}

/// Tamaño en puntos, negrita y espacio antes y después.
fn metrics(style: Style) -> (f64, bool, i32, i32) {
    match style {
        Style::Title => (18.0, true, 2, 5),
        Style::Heading => (14.5, true, 9, 3),
        Style::Subheading => (11.5, true, 7, 2),
        Style::Mono => (9.75, false, 1, 1),
        Style::Body => (10.5, false, 2, 2),
        Style::Bullet | Style::Dash | Style::Number => (10.5, false, 2, 3),
        Style::Check => (10.5, false, 3, 4),
    }
}

pub fn points(style: Style, look: &Look) -> f64 {
    metrics(style).0 * look.zoom
}

/// Dónde empieza el texto de una línea.
pub fn left(line: &Line) -> i32 {
    MARGIN + i32::from(line.indent) * STEP + if line.quote { QUOTE } else { 0 } + if line.style.is_list() { MARKER } else { 0 }
}

pub fn justification(align: Align) -> Justification {
    match align {
        Align::Start => Justification::Left,
        Align::Center => Justification::Center,
        Align::End => Justification::Right,
        Align::Fill => Justification::Fill,
    }
}

pub fn spacing(style: Style) -> (i32, i32) {
    let (_, _, above, below) = metrics(style);
    (above, below)
}

pub fn paragraph(tag: &TextTag, line: &Line) {
    paragraph_with(tag, line, &now());
}

pub fn paragraph_with(tag: &TextTag, line: &Line, look: &Look) {
    let (_, bold, above, below) = metrics(line.style);
    tag.set_size_points(points(line.style, look));
    tag.set_weight(if bold { 700 } else { 400 });
    // El de la vista cambia con el estilo de la última línea (`tail_class`): cada una dice el suyo.
    FAMILY.with_borrow(|f| tag.set_family(Some(if line.style == Style::Mono { "monospace" } else { f })));
    tag.set_left_margin(left(line));
    tag.set_pixels_above_lines(above);
    tag.set_pixels_below_lines(below);
    tag.set_justification(justification(line.align));
}

pub fn mark(tag: &TextTag, name: &str) {
    mark_with(tag, name, &now());
}

pub fn mark_with(tag: &TextTag, name: &str, look: &Look) {
    match name.split_once(':') {
        None => match name {
            "bold" => tag.set_weight(700),
            "italic" => tag.set_style(pango::Style::Italic),
            "underline" => tag.set_underline(pango::Underline::Single),
            "strike" => tag.set_strikethrough(true),
            "super" | "sub" => {
                tag.set_scale(0.72);
                let size = points(Style::Body, look) * f64::from(pango::SCALE);
                tag.set_rise((size * if name == "super" { 0.42 } else { -0.18 }) as i32);
            }
            "fold" => tag.set_invisible(true),
            "found" => tag.set_background_rgba(Some(&rgba(accent(look.dark), 0.30))),
            "found-now" => {
                tag.set_background_rgba(Some(&rgba(accent(look.dark), 1.0)));
                tag.set_foreground_rgba(Some(&rgba(0x1d_1d_1f, 1.0)));
            }
            "hash" => tag.set_foreground_rgba(Some(&rgba(ink(look.dark), 1.0))),
            "done" => tag.set_foreground_rgba(Some(&if look.dark { rgba(0xff_ff_ff, 0.45) } else { rgba(0, 0.42) })),
            _ => {}
        },
        Some(("highlight", name)) => {
            if let Some(h) = Highlight::ALL.into_iter().find(|h| highlight_name(*h) == name) {
                let (dot, light, dark) = highlight(h);
                tag.set_background_rgba(Some(&rgba(dot, if look.dark { 0.26 } else { 0.18 })));
                tag.set_foreground_rgba(Some(&rgba(if look.dark { dark } else { light }, 1.0)));
            }
        }
        Some(("size", n)) => tag.set_scale(1.15_f64.powi(n.parse().unwrap_or(0))),
        Some(("color", hex)) => {
            if let Ok(c) = u32::from_str_radix(hex, 16) {
                tag.set_foreground_rgba(Some(&rgba(c, 1.0)));
            }
        }
        Some(("link", _)) => {
            tag.set_foreground_rgba(Some(&rgba(ink(look.dark), 1.0)));
            tag.set_underline(pango::Underline::Single);
        }
        Some(_) => {}
    }
}

/// Clase que da a la vista el aspecto de su última línea: si está vacía no hay dónde poner una etiqueta.
pub fn tail_class(style: Style) -> String {
    format!("nt-tail-{style:?}").to_lowercase()
}

pub fn watch(buffer: &NoteBuffer) {
    BUFFERS.with(|b| {
        let mut b = b.borrow_mut();
        b.retain(|w| w.upgrade().is_some());
        b.push(buffer.downgrade());
    });
}

/// Al abrir, con la letra de la ventana.
pub fn start(widget: &impl IsA<gtk4::Widget>) {
    let family = widget.pango_context().font_description().and_then(|d| d.family().map(|f| f.to_string()));
    if let Some(family) = family {
        FAMILY.with(|f| *f.borrow_mut() = family);
    }
    TAIL.with(|p| {
        gtk4::style_context_add_provider_for_display(&widget.display(), p, gtk4::STYLE_PROVIDER_PRIORITY_USER + 6);
    });
    set(now());
}

/// Cambia el tamaño del texto o el tema en todo lo abierto.
pub fn set(look: Look) {
    NOW.with(|n| n.set(look));
    let css: String = Style::ALL
        .into_iter()
        .map(|s| {
            let family = if s == Style::Mono { "font-family: monospace;" } else { "" };
            let weight = if metrics(s).1 { 700 } else { 400 };
            format!("textview.{} {{ font-size: {:.2}pt; font-weight: {weight}; {family} }}\n", tail_class(s), points(s, &look))
        })
        .collect();
    TAIL.with(|p| p.load_from_string(&css));
    let open: Vec<NoteBuffer> = BUFFERS.with(|b| b.borrow().iter().filter_map(glib::WeakRef::upgrade).collect());
    open.iter().for_each(|b| b.relook(&look));
}
