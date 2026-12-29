//! Las miniaturas de «Texto más grande» a «Más espacio»: la misma ventana con el texto a cada tamaño.

use std::cell::Cell;
use std::rc::Rc;

use gtk4::cairo::{Context, LinearGradient};
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, EventControllerMotion, Label, Orientation};
use malus_de_common::config::{is_dark_mode_active, DisplayOutputConfig};
use malus_de_common::i18n::t;

use crate::squircle_path;

const PRESETS: [f64; 5] = [2.0, 1.75, 1.5, 1.25, 1.0];
/// Lado de la miniatura, y lo que se deja alrededor para el anillo.
const SIDE: f64 = 46.0;
const RING: f64 = 4.0;
const RADIUS: f64 = 9.0;
/// Cuerpo del texto en la primera miniatura y en la última.
const LARGEST: f64 = 11.8;
const SMALLEST: f64 = 3.8;
/// Con menos de 1 024 puntos de ancho no caben ni las ventanas.
const NARROWEST: f64 = 1024.0;

/// Dos escalas que se ven igual.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

/// Las escalas que se ofrecen, de texto más grande a más espacio. Si la que hay puesta no es una de
/// las de costumbre, se añade en su sitio.
pub(crate) fn steps(current: f64, width: u32) -> Vec<f64> {
    let mut steps: Vec<f64> = PRESETS.into_iter().filter(|sc| f64::from(width) / sc >= NARROWEST).collect();
    if !steps.iter().any(|sc| same(*sc, current)) {
        steps.push(current);
        steps.sort_by(|a, b| b.total_cmp(a));
    }
    steps
}

/// Lo visible que es la raya bajo la miniatura `i` a la altura `x` (0–1): se desvanece al alejarse
/// de la predeterminada. `None` en las que llevan nombre.
fn rule(i: usize, count: usize, default: Option<usize>, x: f64) -> Option<f64> {
    if i == 0 || i + 1 >= count || default == Some(i) {
        return None;
    }
    let (i, last) = (i as f64, count as f64 - 1.0);
    Some(match default {
        Some(d) if i < d as f64 => (i - 1.0 + x) / (d as f64 - 1.0),
        Some(d) => 1.0 - (i - d as f64 - 1.0 + x) / (last - d as f64 - 1.0),
        None => 1.0,
    })
}

/// El texto en líneas de unas `width` letras.
fn lines(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("siempre hay una");
        if line.is_empty() {
            line.push_str(word);
        } else if line.chars().count() + word.chars().count() < width {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}

/// Una ventana con semáforo y texto, recortada por la derecha y por abajo.
fn window(area: &DrawingArea, cr: &Context, font_size: f64, ring: Option<(f64, f64, f64, f64)>) {
    let dark = is_dark_mode_active();
    let _ = cr.save();
    cr.translate(RING, RING);

    for (grow, alpha) in [(1.5, 0.05), (0.75, 0.08)] {
        let _ = cr.save();
        cr.translate(-grow, 1.0 - grow);
        squircle_path(cr, SIDE + 2.0 * grow, SIDE + 2.0 * grow, RADIUS + grow);
        cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
        let _ = cr.fill();
        let _ = cr.restore();
    }

    let _ = cr.save();
    squircle_path(cr, SIDE, SIDE, RADIUS);
    cr.clip();
    let paper = if dark { 0.13 } else { 1.0 };
    cr.set_source_rgb(paper, paper, paper);
    let _ = cr.paint();
    let bar = (font_size * 1.75).round();
    let tone = if dark { 0.19 } else { 0.97 };
    cr.set_source_rgb(tone, tone, tone);
    cr.rectangle(0.0, 0.0, SIDE, bar);
    let _ = cr.fill();
    let ink = if dark { 1.0 } else { 0.0 };
    cr.set_source_rgba(ink, ink, ink, 0.12);
    cr.rectangle(0.0, bar - 0.5, SIDE, 0.5);
    let _ = cr.fill();
    for (i, (r, g, b)) in [(1.0, 0.33, 0.30), (1.0, 0.72, 0.17), (0.16, 0.78, 0.25)].into_iter().enumerate() {
        cr.set_source_rgb(r, g, b);
        cr.arc(font_size * (1.0 + 1.45 * i as f64) + 1.0, bar / 2.0, font_size * 0.48, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }

    let mut font = area.pango_context().font_description().unwrap_or_default();
    font.set_absolute_size(font_size * f64::from(pango::SCALE));
    // Dentro de un botón la letra viene en negrita.
    font.set_weight(pango::Weight::Normal);
    let layout = area.create_pango_layout(None);
    layout.set_font_description(Some(&font));
    cr.set_source_rgba(ink, ink, ink, if dark { 0.88 } else { 0.92 });
    let mut y = bar + font_size * 0.35;
    for line in lines(t("settings_displays.scale_sample"), 26) {
        if y > SIDE {
            break;
        }
        layout.set_text(&line);
        cr.move_to(font_size * 0.55 + 1.5, y);
        pangocairo::functions::show_layout(cr, &layout);
        y += font_size * 1.28;
    }
    let _ = cr.restore();

    if let Some((r, g, b, a)) = ring {
        cr.translate(-1.25, -1.25);
        squircle_path(cr, SIDE + 2.5, SIDE + 2.5, RADIUS + 1.25);
        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width(2.5);
    } else {
        squircle_path(cr, SIDE, SIDE, RADIUS);
        cr.set_source_rgba(ink, ink, ink, 0.16);
        cr.set_line_width(0.75);
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// Un nombre de varias palabras va en dos líneas; una palabra larga no se parte.
fn caption_width(text: &str) -> i32 {
    text.split_whitespace().map(|word| word.chars().count() as i32 + 3).max().unwrap_or(0).max(12)
}

fn rule_area(i: usize, count: usize, default: Option<usize>) -> DrawingArea {
    let area = DrawingArea::builder().content_height(2).hexpand(true).valign(Align::Center).build();
    area.set_draw_func(move |_, cr, width, _| {
        let ink = if is_dark_mode_active() { 1.0 } else { 0.0 };
        let width = f64::from(width);
        let line = LinearGradient::new(0.0, 0.0, width, 0.0);
        for x in [0.0, 1.0] {
            line.add_color_stop_rgba(x, ink, ink, ink, 0.32 * rule(i, count, default, x).unwrap_or(0.0));
        }
        let _ = cr.set_source(&line);
        cr.rectangle(0.0, 0.5, width, 1.0);
        let _ = cr.fill();
    });
    area
}

/// Llena `row` con las miniaturas de `output`; `on_pick` recibe la escala elegida.
pub(crate) fn fill(row: &GtkBox, output: &DisplayOutputConfig, on_pick: Rc<dyn Fn(f64)>) {
    while let Some(child) = row.first_child() {
        row.remove(&child);
    }
    let (width, height) = output.shown_size();
    let steps = steps(output.scale, width);
    let count = steps.len();
    let recommended = DisplayOutputConfig::recommended_scale(output.width, output.height, output.diagonal_inches);
    let default = steps.iter().position(|sc| same(*sc, recommended));

    for (i, scale) in steps.into_iter().enumerate() {
        let selected = same(scale, output.scale);
        let size = format!("{} × {}", (f64::from(width) / scale).round(), (f64::from(height) / scale).round());
        let caption = if default == Some(i) {
            Some(t("settings_displays.scale_default"))
        } else if i == 0 {
            Some(t("settings_displays.scale_larger_text"))
        } else if i + 1 == count {
            Some(t("settings_displays.scale_more_space"))
        } else {
            None
        };

        let hovered = Rc::new(Cell::new(false));
        let far = if count > 1 { i as f64 / (count - 1) as f64 } else { 0.5 };
        let font_size = LARGEST * (SMALLEST / LARGEST).powf(far);
        let side = (SIDE + 2.0 * RING) as i32;
        let picture = DrawingArea::builder().content_width(side).content_height(side).halign(Align::Center).build();
        picture.set_draw_func({
            let hovered = hovered.clone();
            move |area, cr, _, _| {
                let ring = if selected {
                    let (r, g, b) = crate::accent_color();
                    Some((r, g, b, 1.0))
                } else {
                    hovered.get().then_some((0.5, 0.5, 0.52, 0.85))
                };
                window(area, cr, font_size, ring);
            }
        });
        crate::register_accent_draw_area(&picture);

        let below = GtkBox::builder().height_request(32).build();
        match caption {
            Some(text) => below.append(
                &Label::builder()
                    .label(text)
                    .css_classes(if selected { ["disp-size-name", "disp-size-chosen"].as_slice() } else { ["disp-size-name"].as_slice() })
                    .wrap(true)
                    .wrap_mode(pango::WrapMode::WordChar)
                    .max_width_chars(caption_width(text))
                    .justify(gtk4::Justification::Center)
                    .halign(Align::Center)
                    .valign(Align::Center)
                    .hexpand(true)
                    .build(),
            ),
            None => below.append(&rule_area(i, count, default)),
        }
        // Los puntos de ancho y alto solo salen con el puntero encima; el sitio está siempre.
        let points = Label::builder().label(&size).css_classes(["disp-size-points"]).opacity(0.0).build();

        let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
        column.append(&picture);
        column.append(&below);
        column.append(&points);
        let button = Button::builder().child(&column).has_frame(false).hexpand(true).css_classes(["disp-size-btn"]).build();
        button.update_property(&[gtk4::accessible::Property::Label(&match caption {
            Some(name) => format!("{name}, {size}"),
            None => size,
        })]);

        let show: Rc<dyn Fn(bool)> = Rc::new(move |on| {
            hovered.set(on);
            points.set_opacity(if on { 1.0 } else { 0.0 });
            picture.queue_draw();
        });
        let motion = EventControllerMotion::new();
        motion.connect_enter({
            let show = show.clone();
            move |_, _, _| show(true)
        });
        motion.connect_leave({
            let show = show.clone();
            move |_| show(false)
        });
        button.add_controller(motion);
        button.connect_has_focus_notify(move |button| show(button.has_visible_focus()));
        let on_pick = on_pick.clone();
        button.connect_clicked(move |_| {
            if !selected {
                on_pick(scale);
            }
        });
        row.append(&button);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_scale_is_always_offered() {
        assert_eq!(steps(1.75, 3840), PRESETS);
        assert_eq!(steps(1.53, 3840), [2.0, 1.75, 1.53, 1.5, 1.25, 1.0]);
        assert_eq!(steps(2.5, 3840), [2.5, 2.0, 1.75, 1.5, 1.25, 1.0]);
        assert_eq!(steps(1.0, 1920), [1.75, 1.5, 1.25, 1.0]);
        assert_eq!(steps(1.0, 800), [1.0]);
    }

    #[test]
    fn the_rule_fades_away_from_the_default() {
        assert_eq!(rule(1, 4, Some(2), 0.0), Some(0.0));
        assert_eq!(rule(1, 4, Some(2), 1.0), Some(1.0));
        assert_eq!(rule(2, 5, Some(1), 0.0), Some(1.0));
        assert_eq!(rule(2, 5, Some(1), 1.0), rule(3, 5, Some(1), 0.0));
        assert_eq!(rule(3, 5, Some(1), 1.0), Some(0.0));
        assert_eq!(rule(2, 5, Some(2), 0.5), None);
        assert_eq!(rule(0, 5, None, 0.5), None);
    }

    #[test]
    fn lines_break_between_words() {
        assert_eq!(lines("uno dos tres", 8), ["uno dos", "tres"]);
    }
}
