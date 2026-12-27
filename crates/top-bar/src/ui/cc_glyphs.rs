//! Glifos del Centro de Control, dibujados en vectorial con las formas y medidas de macOS Tahoe.
//!
//! No salen del tema de iconos porque aquí el dibujo importa al detalle (grosor, partes atenuadas,
//! tamaño óptico) y porque las partes atenuadas se pintan en el color clave de los textos vibrantes
//! (ver `cc_dnd::vibrant_rgba`). El color principal es el `color` de CSS del widget.

use gtk4::cairo::{Context, FillRule, LineCap, LineJoin, Operator};
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea};
use std::cell::Cell;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::rc::Rc;

use crate::ui::cc_art::{self, Art};
use crate::ui::cc_dnd::vibrant_rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// Wi-Fi con los arcos encendidos que indica el número (0–3; el resto, atenuados).
    Wifi(u8),
    Bluetooth,
    AirDrop,
    Moon,
    Mirror,
    StageManager,
    DarkMode,
    Desktop,
    SunSmall,
    SunBig,
    Speaker,
    SpeakerMuted,
    /// Altavoz con las ondas encendidas que indica el número (1–3; el resto, atenuadas).
    SpeakerWaves(u8),
    AirPlayAudio,
    Rewind,
    Play,
    Pause,
    /// Reproducir y pausar dentro de un aro: «Ahora suena» en 1×1.
    PlayRing,
    PauseRing,
    Forward,
    Clipboard,
    Chevron,
    ChevronDown,
    Lock,
    NightShift,
    TrueTone,
    Contact,
    People,
    Laptop,
    Display,
    Focus,
    Art(Art),
}

impl Glyph {
    /// Caja que ocupa el dibujo a escala 1, en puntos (ancho, alto).
    fn size(self) -> (f64, f64) {
        match self {
            Glyph::Wifi(_) => (20.0, 15.0),
            Glyph::Bluetooth => (11.0, 18.0),
            Glyph::AirDrop => (19.0, 18.0),
            Glyph::Moon => (18.0, 18.0),
            Glyph::Mirror => (28.0, 23.0),
            Glyph::StageManager => (29.0, 19.0),
            Glyph::DarkMode => (22.6, 22.6),
            Glyph::Desktop => (26.0, 20.4),
            Glyph::SunSmall => (15.4, 15.4),
            Glyph::SunBig => (17.6, 17.6),
            Glyph::Speaker => (10.0, 14.0),
            Glyph::SpeakerMuted => (17.0, 14.0),
            Glyph::SpeakerWaves(_) => (21.4, 14.0),
            Glyph::AirPlayAudio => (14.4, 14.4),
            Glyph::Rewind | Glyph::Forward => (22.6, 13.0),
            Glyph::Play => (18.0, 20.4),
            Glyph::Pause => (15.0, 18.0),
            Glyph::PlayRing | Glyph::PauseRing => (22.6, 22.6),
            Glyph::Clipboard => (14.0, 18.0),
            Glyph::Chevron => (6.4, 11.0),
            Glyph::ChevronDown => (11.0, 6.4),
            Glyph::Lock => (9.0, 13.0),
            Glyph::NightShift | Glyph::TrueTone => (19.0, 19.0),
            Glyph::Contact => (17.0, 17.0),
            Glyph::People => (22.0, 14.0),
            Glyph::Laptop => (21.0, 14.0),
            Glyph::Display => (20.0, 17.0),
            Glyph::Focus => (21.0, 21.0),
            Glyph::Art(_) => (24.0, 24.0),
        }
    }
}

/// Un glifo como widget. Se puede cambiar de dibujo sin recrearlo.
#[derive(Clone)]
pub struct CcGlyph {
    pub area: DrawingArea,
    glyph: Rc<Cell<Glyph>>,
    scale: Rc<Cell<f64>>,
}

impl CcGlyph {
    pub fn new(glyph: Glyph, scale: f64) -> Self {
        Self::with_dims(glyph, scale, true)
    }

    /// Para fuera del cristal del Centro de Control (la galería y la barra), donde el compositor no
    /// sustituye el color clave: las partes atenuadas van solo más transparentes.
    pub fn plain(glyph: Glyph, scale: f64) -> Self {
        Self::with_dims(glyph, scale, false)
    }

    fn with_dims(glyph: Glyph, scale: f64, vibrant: bool) -> Self {
        let cell = Rc::new(Cell::new(glyph));
        let area = DrawingArea::builder()
            .can_target(false)
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["cct-glyph"])
            .build();
        let scale = Rc::new(Cell::new(scale));
        let (g, k) = (cell.clone(), scale.clone());
        area.set_draw_func(move |area, cr, w, h| {
            let c = area.color();
            cr.translate(w as f64 * 0.5, h as f64 * 0.5);
            cr.scale(k.get(), k.get());
            // La transparencia se aplica al glifo entero: así no se notan los solapes de sus trazos.
            cr.push_group();
            draw(cr, g.get(), (c.red() as f64, c.green() as f64, c.blue() as f64, 1.0), vibrant);
            if cr.pop_group_to_source().is_ok() {
                let _ = cr.paint_with_alpha(c.alpha() as f64);
            }
        });
        // Los tonos apagados dependen de si el compositor entiende el color clave.
        crate::ui::cc_dnd::register_cc_glass_area(&area);
        let this = Self { area, glyph: cell, scale };
        this.apply_size();
        this
    }

    pub fn set(&self, glyph: Glyph) {
        if self.glyph.replace(glyph) != glyph {
            self.apply_size();
            self.area.queue_draw();
        }
    }

    /// Cambia de dibujo y de tamaño a la vez.
    pub fn set_scaled(&self, glyph: Glyph, scale: f64) {
        self.scale.set(scale);
        self.glyph.set(glyph);
        self.apply_size();
        self.area.queue_draw();
    }

    fn apply_size(&self) {
        let (w, h) = self.glyph.get().size();
        // Par: así el centro cae en el borde de un píxel y los trazos simétricos quedan nítidos.
        let even = |v: f64| ((v * self.scale.get() / 2.0).ceil() * 2.0) as i32;
        self.area.set_content_width(even(w));
        self.area.set_content_height(even(h));
    }
}

pub type Rgba = (f64, f64, f64, f64);

fn rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    cr.close_path();
}

/// Polígono relleno con las esquinas redondeadas `r` (trazo redondo del mismo color encima).
fn soft_polygon(cr: &Context, pts: &[(f64, f64)], r: f64) {
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    cr.close_path();
    cr.set_line_join(LineJoin::Round);
    cr.set_line_width(r * 2.0);
    let _ = cr.fill_preserve();
    let _ = cr.stroke();
}

fn arc_stroke(cr: &Context, cx: f64, cy: f64, r: f64, a0: f64, a1: f64, lw: f64) {
    cr.new_sub_path();
    cr.arc(cx, cy, r, a0, a1);
    cr.set_line_width(lw);
    let _ = cr.stroke();
}

fn sun(cr: &Context, disc: f64, r0: f64, r1: f64, lw: f64) {
    cr.arc(0.0, 0.0, disc, 0.0, TAU);
    let _ = cr.fill();
    cr.set_line_width(lw);
    for i in 0..8 {
        let a = i as f64 * TAU / 8.0;
        cr.move_to(a.cos() * r0, a.sin() * r0);
        cr.line_to(a.cos() * r1, a.sin() * r1);
        let _ = cr.stroke();
    }
}

fn speaker(cr: &Context, x: f64) {
    // Caja y cono, con las puntas suavizadas.
    soft_polygon(
        cr,
        &[
            (x + 0.6, -2.4),
            (x + 3.2, -2.4),
            (x + 8.6, -6.2),
            (x + 8.6, 6.2),
            (x + 3.2, 2.4),
            (x + 0.6, 2.4),
        ],
        0.6,
    );
}

fn crescent(cr: &Context, r: f64) {
    // Disco menos otro disco desplazado hacia arriba a la derecha.
    cr.push_group();
    cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
    cr.arc(0.0, 0.0, r, 0.0, TAU);
    let _ = cr.fill();
    cr.set_operator(Operator::DestOut);
    cr.arc(r * 0.46, -r * 0.46, r * 0.83, 0.0, TAU);
    let _ = cr.fill();
    let _ = cr.pop_group_to_source();
}

pub fn draw(cr: &Context, glyph: Glyph, fg: Rgba, vibrant: bool) {
    let main = |cr: &Context| cr.set_source_rgba(fg.0, fg.1, fg.2, fg.3);
    // Partes atenuadas: luz aditiva sobre el cristal cuando el glifo es blanco; en los demás
    // colores (azul sobre blanco), el mismo color más transparente.
    let is_light = vibrant && fg.0 > 0.95 && fg.1 > 0.95 && fg.2 > 0.95;
    let dim = |cr: &Context, amount: f64| {
        let c = if is_light {
            vibrant_rgba(amount)
        } else {
            (fg.0, fg.1, fg.2, fg.3 * amount)
        };
        cr.set_source_rgba(c.0, c.1, c.2, c.3);
    };
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    main(cr);
    match glyph {
        Glyph::Art(art) => cc_art::draw(cr, art, &main, &|cr| dim(cr, 0.40)),
        Glyph::Wifi(level) => {
            let (cy, spread) = (6.3, 0.80);
            let a0 = -FRAC_PI_2 - spread;
            let a1 = -FRAC_PI_2 + spread;
            cr.set_line_cap(LineCap::Butt);
            for (i, r) in [(3u8, 12.4), (2, 8.0)] {
                if level >= i {
                    main(cr);
                } else {
                    dim(cr, 0.33);
                }
                arc_stroke(cr, 0.0, cy, r, a0, a1, 2.8);
            }
            if level >= 1 {
                main(cr);
            } else {
                dim(cr, 0.33);
            }
            // Punto en abanico.
            cr.move_to(0.0, cy);
            cr.arc(0.0, cy, 4.5, a0, a1);
            cr.close_path();
            cr.set_line_width(0.8);
            let _ = cr.fill_preserve();
            let _ = cr.stroke();
        }
        Glyph::Bluetooth => {
            cr.set_line_width(1.9);
            cr.move_to(-4.3, -4.0);
            cr.line_to(4.3, 4.0);
            cr.line_to(0.0, 8.0);
            cr.line_to(0.0, -8.0);
            cr.line_to(4.3, -4.0);
            cr.line_to(-4.3, 4.0);
            let _ = cr.stroke();
        }
        Glyph::AirDrop => {
            cr.arc(0.0, 0.7, 1.9, 0.0, TAU);
            let _ = cr.fill();
            for (r, open) in [(4.0, 0.62), (6.3, 0.60), (8.6, 0.58)] {
                arc_stroke(cr, 0.0, 0.7, r, FRAC_PI_2 + open, FRAC_PI_2 - open + TAU, 1.55);
            }
        }
        Glyph::Moon => {
            crescent(cr, 9.0);
            let mask = cr.source();
            main(cr);
            let _ = cr.mask(&mask);
        }
        Glyph::Mirror => {
            // Rectángulo de atrás sin la zona del de delante.
            cr.push_group();
            main(cr);
            cr.set_line_width(2.3);
            rounded_rect(cr, -12.7, -10.2, 20.0, 16.2, 3.6);
            let _ = cr.stroke();
            cr.set_operator(Operator::DestOut);
            cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            rounded_rect(cr, -8.0, -7.0, 22.0, 18.2, 4.8);
            let _ = cr.fill();
            let _ = cr.pop_group_to_source();
            let _ = cr.paint();
            main(cr);
            cr.set_line_width(2.3);
            rounded_rect(cr, -6.9, -5.9, 19.6, 16.0, 3.6);
            let _ = cr.stroke();
        }
        Glyph::StageManager => {
            for y in [-6.9, 0.0, 6.9] {
                rounded_rect(cr, -14.3, y - 2.25, 4.6, 4.5, 1.1);
                let _ = cr.fill();
            }
            dim(cr, 0.33);
            cr.set_line_width(2.4);
            rounded_rect(cr, -5.0, -7.9, 18.0, 15.8, 3.4);
            let _ = cr.stroke();
        }
        Glyph::DarkMode => {
            arc_stroke(cr, 0.0, 0.0, 10.2, 0.0, TAU, 2.0);
            // Mitad derecha rellena con el medio disco interior calado; mitad izquierda al revés.
            cr.set_fill_rule(FillRule::EvenOdd);
            cr.new_path();
            cr.arc(0.0, 0.0, 10.4, -FRAC_PI_2, FRAC_PI_2);
            cr.line_to(0.0, 5.2);
            cr.arc_negative(0.0, 0.0, 5.2, FRAC_PI_2, -FRAC_PI_2);
            cr.close_path();
            let _ = cr.fill();
            cr.arc(0.0, 0.0, 5.2, FRAC_PI_2, FRAC_PI_2 * 3.0);
            cr.close_path();
            let _ = cr.fill();
        }
        Glyph::Desktop => {
            dim(cr, 0.33);
            cr.set_line_width(2.3);
            rounded_rect(cr, -11.8, -9.0, 23.6, 18.0, 4.2);
            let _ = cr.stroke();
            cr.set_line_cap(LineCap::Butt);
            cr.set_line_width(1.6);
            cr.move_to(-10.6, -4.0);
            cr.line_to(10.6, -4.0);
            let _ = cr.stroke();
            main(cr);
            rounded_rect(cr, -7.8, 1.9, 15.6, 4.0, 1.1);
            let _ = cr.fill();
        }
        Glyph::SunSmall => {
            sun(cr, 3.9, 6.9, 6.91, 1.5);
        }
        Glyph::SunBig => {
            sun(cr, 4.3, 6.4, 8.0, 1.4);
        }
        Glyph::Speaker => speaker(cr, -4.7),
        Glyph::SpeakerMuted => {
            speaker(cr, -8.2);
            cr.set_line_width(1.5);
            cr.move_to(4.0, -2.6);
            cr.line_to(8.0, 2.6);
            cr.move_to(8.0, -2.6);
            cr.line_to(4.0, 2.6);
            let _ = cr.stroke();
        }
        Glyph::SpeakerWaves(level) => {
            speaker(cr, -10.3);
            for (i, r, spread) in [(1u8, 4.2, 0.72), (2, 7.2, 0.70), (3, 10.2, 0.68)] {
                if level >= i {
                    main(cr);
                } else {
                    dim(cr, 0.33);
                }
                arc_stroke(cr, -0.4, 0.0, r, -spread, spread, 1.35);
            }
        }
        Glyph::AirPlayAudio => {
            for (r, open) in [(2.0, 0.95), (4.2, 0.86), (6.4, 0.80)] {
                arc_stroke(cr, 0.0, -0.4, r, FRAC_PI_2 + open, FRAC_PI_2 - open + TAU, 1.25);
            }
            soft_polygon(cr, &[(0.0, 1.6), (3.9, 6.2), (-3.9, 6.2)], 0.5);
        }
        Glyph::Rewind | Glyph::Forward => {
            let s = if glyph == Glyph::Rewind { 1.0 } else { -1.0 };
            for x in [-11.0, 0.0] {
                let tri = [(x + 0.9, 0.0), (x + 9.9, -4.9), (x + 9.9, 4.9)];
                let tri: Vec<_> = tri.iter().map(|&(a, b)| (a * s, b)).collect();
                soft_polygon(cr, &tri, 0.9);
            }
        }
        Glyph::Play => {
            soft_polygon(cr, &[(-7.4, -8.6), (7.6, 0.0), (-7.4, 8.6)], 1.4);
        }
        Glyph::Pause => {
            for x in [-6.6, 2.0] {
                rounded_rect(cr, x, -8.6, 4.6, 17.2, 1.4);
                let _ = cr.fill();
            }
        }
        Glyph::PlayRing | Glyph::PauseRing => {
            arc_stroke(cr, 0.0, 0.0, 10.0, 0.0, TAU, 2.0);
            if glyph == Glyph::PlayRing {
                soft_polygon(cr, &[(-2.8, -4.1), (4.4, 0.0), (-2.8, 4.1)], 0.8);
            } else {
                for x in [-3.7, 1.3] {
                    rounded_rect(cr, x, -4.4, 2.4, 8.8, 0.7);
                    let _ = cr.fill();
                }
            }
        }
        Glyph::Clipboard => {
            cr.set_line_width(1.7);
            rounded_rect(cr, -6.0, -6.8, 12.0, 15.0, 2.6);
            let _ = cr.stroke();
            rounded_rect(cr, -3.4, -8.6, 6.8, 3.8, 1.5);
            let _ = cr.fill();
            cr.set_line_width(1.3);
            for (y, w) in [(-1.4, 6.0), (1.6, 6.0), (4.6, 3.6)] {
                cr.move_to(-3.0, y);
                cr.line_to(-3.0 + w, y);
                let _ = cr.stroke();
            }
        }
        Glyph::Chevron => {
            cr.set_line_width(1.5);
            cr.move_to(-2.2, -4.6);
            cr.line_to(2.3, 0.0);
            cr.line_to(-2.2, 4.6);
            let _ = cr.stroke();
        }
        Glyph::ChevronDown => {
            cr.set_line_width(1.5);
            cr.move_to(-4.6, -2.2);
            cr.line_to(0.0, 2.3);
            cr.line_to(4.6, -2.2);
            let _ = cr.stroke();
        }
        Glyph::Lock => {
            rounded_rect(cr, -4.3, -1.0, 8.6, 7.2, 1.5);
            let _ = cr.fill();
            cr.set_line_width(1.35);
            cr.move_to(-2.5, -0.8);
            cr.line_to(-2.5, -3.2);
            cr.arc(0.0, -3.2, 2.5, PI, TAU);
            cr.line_to(2.5, -0.8);
            let _ = cr.stroke();
        }
        Glyph::NightShift => {
            sun_rays(cr);
            crescent(cr, 4.5);
            let mask = cr.source();
            main(cr);
            let _ = cr.mask(&mask);
        }
        Glyph::TrueTone => {
            sun_rays(cr);
            cr.set_line_cap(LineCap::Butt);
            // Disco a franjas.
            let _ = cr.save();
            cr.arc(0.0, 0.0, 4.8, 0.0, TAU);
            cr.clip();
            cr.set_line_width(1.0);
            for y in [-3.9, -2.1, -0.3, 1.5, 3.3] {
                cr.move_to(-5.0, y);
                cr.line_to(5.0, y);
                let _ = cr.stroke();
            }
            let _ = cr.restore();
        }
        Glyph::Contact => {
            arc_stroke(cr, 0.0, 0.0, 7.6, 0.0, TAU, 1.5);
            cr.arc(0.0, -1.9, 2.5, 0.0, TAU);
            let _ = cr.fill();
            let _ = cr.save();
            cr.arc(0.0, 0.0, 6.9, 0.0, TAU);
            cr.clip();
            cr.translate(0.0, 6.2);
            cr.scale(4.8, 4.2);
            cr.arc(0.0, 0.0, 1.0, 0.0, TAU);
            let _ = cr.fill();
            let _ = cr.restore();
        }
        Glyph::People => {
            for x in [-5.1, 5.1] {
                cr.arc(x, -3.6, 2.9, 0.0, TAU);
                let _ = cr.fill();
                let _ = cr.save();
                cr.rectangle(x - 6.0, 0.4, 12.0, 6.2);
                cr.clip();
                cr.translate(x, 6.6);
                cr.scale(4.9, 6.0);
                cr.arc(0.0, 0.0, 1.0, 0.0, TAU);
                let _ = cr.fill();
                let _ = cr.restore();
            }
        }
        Glyph::Laptop => {
            cr.set_line_width(1.4);
            rounded_rect(cr, -7.6, -6.2, 15.2, 10.4, 1.7);
            dim(cr, 0.33);
            let _ = cr.fill_preserve();
            main(cr);
            let _ = cr.stroke();
            rounded_rect(cr, -10.4, 4.6, 20.8, 1.7, 0.85);
            let _ = cr.fill();
        }
        Glyph::Display => {
            cr.set_line_width(1.5);
            rounded_rect(cr, -9.0, -7.4, 18.0, 12.0, 2.0);
            let _ = cr.stroke();
            rounded_rect(cr, -4.2, 6.2, 8.4, 1.5, 0.75);
            let _ = cr.fill();
        }
        Glyph::Focus => {
            // Roseta: seis arcos entrelazados.
            cr.set_line_width(1.35);
            for i in 0..6 {
                let a = i as f64 * TAU / 6.0;
                cr.new_sub_path();
                cr.arc(a.cos() * 4.7, a.sin() * 4.7, 4.7, a - 1.75, a + 1.75);
                let _ = cr.stroke();
            }
        }
    }
}

fn sun_rays(cr: &Context) {
    cr.set_line_width(1.35);
    for i in 0..8 {
        let a = i as f64 * TAU / 8.0;
        cr.move_to(a.cos() * 6.8, a.sin() * 6.8);
        cr.line_to(a.cos() * 8.7, a.sin() * 8.7);
        let _ = cr.stroke();
    }
}
