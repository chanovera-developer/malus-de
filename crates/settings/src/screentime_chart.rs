//! Las barras de Tiempo en pantalla: por día o por hora, de una o varias partes, con su promedio y sus marcas a
//! la derecha. Al pasar por una barra las demás se atenúan y sale lo que mide.

use gtk4::cairo::{Context, FontSlant, FontWeight};
use gtk4::prelude::*;
use gtk4::{pango, DrawingArea, EventControllerMotion};
use malus_de_common::i18n::t;
use malus_de_common::usage::duration;
use malus_de_ui::shape::Corners;
use malus_de_ui::tokens::Rgba;
use malus_de_ui::{paint, shape};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// De arriba al cero.
const PLOT: f64 = 94.0;
/// Sitio para la mitad de la marca de arriba.
const HEAD: f64 = 9.0;
const FOOT: f64 = 24.0;
const HEIGHT: i32 = (HEAD + PLOT + FOOT) as i32;
/// Lo que ocupan las marcas de la derecha.
const AXIS: f64 = 44.0;
const BAR: f64 = 34.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ink {
    Accent,
    Teal,
    Orange,
    Red,
    Gray,
}

impl Ink {
    pub(crate) fn color(self, widget: &impl IsA<gtk4::Widget>) -> Rgba {
        match self {
            Self::Accent => paint::theme_accent(widget),
            Self::Teal => Rgba::new(0.05, 0.71, 0.75, 1.0),
            Self::Orange => Rgba::new(0.95, 0.52, 0.16, 1.0),
            Self::Red => Rgba::new(0.96, 0.23, 0.22, 1.0),
            Self::Gray => paint::foreground(widget).with_alpha(0.17),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Bar {
    /// Debajo: el día o la hora. Vacío, nada.
    pub label: String,
    /// De abajo arriba.
    pub parts: Vec<(Ink, u32)>,
    /// La fecha o la hora entera, para el globo.
    pub name: String,
}

impl Bar {
    fn total(&self) -> u32 {
        self.parts.iter().map(|(_, n)| n).sum()
    }
}

/// Lo que cuentan las barras.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Unit {
    /// Segundos.
    #[default]
    Time,
    Count,
}

impl Unit {
    pub(crate) fn text(self, n: u32) -> String {
        match self {
            Self::Time => duration(n),
            Self::Count => n.to_string(),
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Data {
    pub bars: Vec<Bar>,
    pub average: Option<f64>,
    pub unit: Unit,
    /// Redondeadas también por abajo.
    pub loose: bool,
}

/// La marca de arriba: la primera redonda en la que caben todas las barras.
fn top_for(unit: Unit, max: u32) -> u32 {
    const MINUTE: u32 = 60;
    const HOUR: u32 = 3600;
    let steps: &[u32] = match unit {
        Unit::Time => &[MINUTE, 10 * MINUTE, 30 * MINUTE, HOUR, 2 * HOUR, 4 * HOUR, 8 * HOUR, 12 * HOUR, 16 * HOUR, 24 * HOUR],
        Unit::Count => &[10, 20, 30, 50, 100, 200, 300, 500, 1000, 2000, 5000],
    };
    steps.iter().copied().find(|step| *step >= max).unwrap_or(max)
}

fn text(cr: &Context, area: &DrawingArea, text: &str, x: f64, y: f64, align: f64, color: Rgba, bold: bool) {
    let layout = area.create_pango_layout(Some(text));
    let mut font = area.pango_context().font_description().unwrap_or_default();
    font.set_absolute_size(12.0 * f64::from(pango::SCALE));
    if bold {
        font.set_weight(pango::Weight::Semibold);
    }
    layout.set_font_description(Some(&font));
    let (w, h) = layout.pixel_size();
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    cr.move_to((x - f64::from(w) * align).round(), (y - f64::from(h) / 2.0).round());
    pangocairo::functions::show_layout(cr, &layout);
}

fn width_of(area: &DrawingArea, text: &str) -> f64 {
    f64::from(area.create_pango_layout(Some(text)).pixel_size().0)
}

/// Dónde está cada barra: su centro y su ancho.
fn slot(bars: usize, width: f64) -> (f64, f64) {
    let step = (width - AXIS) / bars.max(1) as f64;
    (step, BAR.min(step * 0.62))
}

pub(crate) struct Chart {
    pub area: DrawingArea,
    data: Rc<RefCell<Data>>,
}

impl Chart {
    pub(crate) fn new() -> Self {
        let area = DrawingArea::builder().content_height(HEIGHT).hexpand(true).build();
        let data: Rc<RefCell<Data>> = Rc::default();
        let hovered = Rc::new(Cell::new(None::<usize>));
        let (shown, over) = (data.clone(), hovered.clone());
        area.set_draw_func(move |area, cr, w, _| draw(area, cr, f64::from(w), &shown.borrow(), over.get()));
        paint::repaint_on_accent_change(&area);

        let motion = EventControllerMotion::new();
        let (weak, bars, over) = (area.downgrade(), data.clone(), hovered.clone());
        let set = move |at: Option<usize>| {
            if over.replace(at) != at {
                if let Some(area) = weak.upgrade() {
                    area.queue_draw();
                }
            }
        };
        let set = Rc::new(set);
        let (weak, on) = (area.downgrade(), set.clone());
        motion.connect_motion(move |_, x, _| {
            let Some(area) = weak.upgrade() else { return };
            let bars = bars.borrow();
            let (step, _) = slot(bars.bars.len(), f64::from(area.width()));
            let at = (x / step) as usize;
            on(bars.bars.get(at).filter(|bar| bar.total() > 0).map(|_| at));
        });
        motion.connect_leave(move |_| set(None));
        area.add_controller(motion);
        Self { area, data }
    }

    pub(crate) fn set(&self, data: Data) {
        self.data.replace(data);
        self.area.queue_draw();
    }
}

fn draw(area: &DrawingArea, cr: &Context, w: f64, data: &Data, hovered: Option<usize>) {
    let fg = paint::foreground(area);
    let faint = fg.with_alpha(0.38);
    let zero = HEAD + PLOT;
    let max = data.bars.iter().map(Bar::total).max().unwrap_or(0);
    let top = top_for(data.unit, max.max(data.average.unwrap_or(0.0).ceil() as u32));
    let y_of = |n: f64| zero - PLOT * n / f64::from(top.max(1));
    let plot_end = w - AXIS;
    cr.select_font_face("", FontSlant::Normal, FontWeight::Normal);

    let (step, width) = slot(data.bars.len(), w);
    for (i, bar) in data.bars.iter().enumerate() {
        let x = step * (i as f64 + 0.5);
        if !bar.label.is_empty() {
            text(cr, area, &bar.label, x, zero + 13.0, 0.5, faint, false);
        }
        let total = bar.total();
        if total == 0 {
            continue;
        }
        // Lo poco también se ve.
        let height = (zero - y_of(f64::from(total))).max(2.0);
        let left = (x - width / 2.0).round();
        let _ = cr.save();
        let corners = Corners { top_left: true, top_right: true, bottom_left: data.loose, bottom_right: data.loose };
        shape::squircle_corners(cr, left, zero - height, width.round(), height, (width * 0.2).min(6.0).min(height), corners);
        cr.clip();
        let dim = if hovered.is_some_and(|h| h != i) { 0.35 } else { 1.0 };
        let mut base = zero;
        for (ink, part) in &bar.parts {
            let tall = height * f64::from(*part) / f64::from(total);
            let color = ink.color(area);
            cr.rectangle(left, base - tall, width.round(), tall);
            shape::fill(cr, color.with_alpha(color.a * dim));
            base -= tall;
        }
        let _ = cr.restore();
    }

    let line = |y: f64, color: Rgba| {
        cr.rectangle(0.0, y.round(), plot_end, 1.0);
        shape::fill(cr, color);
    };
    let average = data.average.filter(|a| *a > 0.0).map(y_of);
    if let Some(y) = average {
        line(y, fg.with_alpha(0.22));
    }
    // Las marcas que chocarían con la del promedio no se ponen.
    let mark = plot_end + 6.0;
    let clear = |y: f64, gap: f64| average.is_none_or(|a| (a - y).abs() >= gap);
    text(cr, area, &data.unit.text(0), mark, zero, 0.0, faint, false);
    if clear(HEAD, 11.0) {
        text(cr, area, &data.unit.text(top), mark, HEAD, 0.0, faint, false);
    }
    if clear(y_of(f64::from(top / 2)), 13.0) {
        text(cr, area, &data.unit.text(top / 2), mark, y_of(f64::from(top / 2)), 0.0, faint, false);
    }
    if let Some(y) = average {
        // Pegada al cero se confundiría con él: sube lo justo.
        text(cr, area, t("settings_screentime.chart_avg"), mark, y.min(zero - 12.0), 0.0, faint, false);
    }

    let Some((i, bar)) = hovered.and_then(|i| Some((i, data.bars.get(i)?))) else { return };
    let value = data.unit.text(bar.total());
    let wide = width_of(area, &bar.name).max(width_of(area, &value)) + 20.0;
    let tall = 38.0;
    let x = (step * (i as f64 + 0.5) - wide / 2.0).clamp(0.0, (w - wide).max(0.0)).round();
    let y = (y_of(f64::from(bar.total())) - tall - 5.0).max(0.0).round();
    shape::squircle(cr, x, y, wide, tall, 8.0);
    let tint = bar.parts.iter().map(|(ink, _)| *ink).find(|ink| *ink != Ink::Gray).unwrap_or(Ink::Accent);
    shape::fill(cr, tint.color(area));
    let white = Rgba::new(1.0, 1.0, 1.0, 1.0);
    text(cr, area, &bar.name, x + 10.0, y + 12.0, 0.0, white.with_alpha(0.85), false);
    text(cr, area, &value, x + 10.0, y + 26.0, 0.0, white, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_round() {
        assert_eq!(top_for(Unit::Time, 3 * 3600 + 35 * 60), 4 * 3600);
        assert_eq!(top_for(Unit::Time, 0), 60);
        assert_eq!(top_for(Unit::Time, 90_000), 90_000);
        assert_eq!(top_for(Unit::Count, 23), 30);
        assert_eq!(top_for(Unit::Count, 0), 10);
    }

    #[test]
    fn bars_fit_the_space() {
        assert_eq!(slot(7, 534.0).1, BAR);
        let (step, width) = slot(24, 534.0);
        assert!(width < step && step * 24.0 <= 490.1);
    }
}
