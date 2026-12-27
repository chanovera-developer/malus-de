//! La animación de «Novedades» de la galería: un escritorio en miniatura donde se abre el Centro de
//! Control, se pulsa «Editar controles» y se arrastra un control de la galería a un hueco.

use gtk4::cairo::{Context, LinearGradient};
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea};
use std::cell::Cell;
use std::f64::consts::TAU;
use std::rc::Rc;

use crate::ui::cc_dnd::{capsule_path, squircle_path};

pub const WIDTH: i32 = 200;
pub const HEIGHT: i32 = 129;
/// Duración de una vuelta, en segundos.
const LOOP: f64 = 8.8;
/// Fotograma que la representa entera cuando no debe haber movimiento.
const STILL: f64 = 5.0;

/// Rejilla del Centro de Control en miniatura: esquina, paso y lado de la celda.
const GRID: (f64, f64) = (153.0, 7.5);
const STRIDE: f64 = 11.5;
const CELL: f64 = 10.0;
/// Hueco donde cae lo que se arrastra (columna y fila).
const SLOT: (f64, f64) = (0.0, 6.0);
/// Control de la galería que se arrastra: esquina de su círculo.
const PICKED: (f64, f64) = (110.0, 52.0);

/// Avance suave de 0 a 1 entre `from` y `to`.
fn ease(t: f64, from: f64, to: f64) -> f64 {
    let p = ((t - from) / (to - from)).clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}

fn mix(a: (f64, f64), b: (f64, f64), p: f64) -> (f64, f64) {
    (a.0 + (b.0 - a.0) * p, a.1 + (b.1 - a.1) * p)
}

/// Estado de la escena en un instante.
#[derive(Debug, PartialEq)]
struct Scene {
    cursor: (f64, f64),
    pressed: bool,
    /// Opacidades de `0` a `1`.
    panel: f64,
    editing: f64,
    /// Esquina del control que se arrastra; `None` si sigue en la galería o ya cayó.
    dragged: Option<(f64, f64)>,
    dropped: bool,
}

fn slot_corner() -> (f64, f64) {
    (GRID.0 + SLOT.0 * STRIDE, GRID.1 + SLOT.1 * STRIDE)
}

fn scene(t: f64) -> Scene {
    const HOME: (f64, f64) = (147.0, 14.0);
    const ICON: (f64, f64) = (176.0, 5.0);
    const EDIT: (f64, f64) = (176.0, 78.0);
    // Agarra el círculo por su centro.
    let half = CELL / 2.0;
    let pick = (PICKED.0 + half, PICKED.1 + half);
    let slot = slot_corner();
    let drop = (slot.0 + half, slot.1 + half);
    let stops = [(ICON, 0.9, 1.35), (EDIT, 3.25, 3.6), (pick, 4.8, 5.25), (drop, 5.7, 6.4), (HOME, 7.9, 8.4)];
    let cursor = stops.iter().fold(HOME, |at, &(to, a, b)| mix(at, to, ease(t, a, b)));
    let leaving = 1.0 - ease(t, 7.6, 7.9);
    let dragging = (5.55..6.6).contains(&t);
    Scene {
        cursor,
        pressed: (1.68..1.84).contains(&t) || (3.93..4.09).contains(&t) || dragging,
        panel: ease(t, 1.9, 2.1) * leaving,
        editing: ease(t, 4.2, 4.4) * leaving,
        dragged: dragging.then_some((cursor.0 - half, cursor.1 - half)),
        dropped: t >= 6.6,
    }
}

fn white(cr: &Context, alpha: f64) {
    cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
}

fn pill(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    capsule_path(cr, x, y, w, h);
    let _ = cr.fill();
}

fn disc(cr: &Context, x: f64, y: f64, d: f64) {
    cr.arc(x + d / 2.0, y + d / 2.0, d / 2.0, 0.0, TAU);
    let _ = cr.fill();
}

fn desktop(cr: &Context) {
    let sky = LinearGradient::new(0.0, 0.0, 0.0, HEIGHT as f64);
    sky.add_color_stop_rgb(0.0, 0.345, 0.608, 0.784);
    sky.add_color_stop_rgb(0.55, 0.490, 0.392, 0.627);
    sky.add_color_stop_rgb(1.0, 0.561, 0.294, 0.549);
    if cr.set_source(&sky).is_ok() {
        let _ = cr.paint();
    }
    white(cr, 0.75);
    for (x, w) in [(4.0, 3.0), (10.0, 12.0), (25.0, 8.0), (36.0, 8.0), (47.0, 15.0), (171.0, 3.0), (177.0, 3.0), (183.0, 16.0)] {
        pill(cr, x, 3.5, w, 2.0);
    }
    white(cr, 0.22);
    squircle_path(cr, 58.0, 115.0, 83.0, 11.0, 3.6);
    let _ = cr.fill();
    white(cr, 0.55);
    for i in 0..9 {
        squircle_path(cr, 61.0 + f64::from(i) * 8.7, 117.0, 7.0, 7.0, 1.9);
        let _ = cr.fill();
    }
}

/// Las tarjetas del panel; al editar, además, dos filas de huecos.
fn control_center(cr: &Context, scene: &Scene) {
    let at = |col: f64, row: f64| (GRID.0 + col * STRIDE, GRID.1 + row * STRIDE);
    let wide = STRIDE + CELL;
    white(cr, 0.52 * scene.panel);
    for (col, row) in [(0.0, 0.0), (0.0, 1.0), (0.0, 2.0), (2.0, 3.0)] {
        let (x, y) = at(col, row);
        pill(cr, x, y, wide, CELL);
    }
    let (x, y) = at(2.0, 0.0);
    squircle_path(cr, x, y, wide, wide, 5.2);
    let _ = cr.fill();
    for (col, row) in [(2.0, 2.0), (3.0, 2.0), (0.0, 3.0), (1.0, 3.0)] {
        let (x, y) = at(col, row);
        disc(cr, x, y, CELL);
    }
    for row in [4.0, 5.0] {
        let (x, y) = at(0.0, row);
        squircle_path(cr, x, y, 3.0 * STRIDE + CELL, CELL, 4.4);
        let _ = cr.fill();
    }
    // «Editar controles», que se va al empezar a editar.
    white(cr, 0.52 * scene.panel * (1.0 - scene.editing));
    pill(cr, 167.0, 77.0, 16.0, 4.0);
    for row in [6.0, 7.0] {
        for col in 0..4 {
            let col = f64::from(col);
            let filled = scene.dropped && (col, row) == SLOT;
            white(cr, scene.editing * if filled { 0.52 } else { 0.16 });
            let (x, y) = at(col, row);
            disc(cr, x, y, CELL);
        }
    }
}

fn gallery(cr: &Context, scene: &Scene) {
    let a = scene.editing;
    cr.set_source_rgba(0.93, 0.94, 0.97, 0.62 * a);
    squircle_path(cr, 51.0, 11.0, 97.0, 93.0, 7.0);
    let _ = cr.fill();
    let _ = cr.save();
    squircle_path(cr, 51.0, 11.0, 97.0, 93.0, 7.0);
    cr.clip();
    white(cr, 0.30 * a);
    cr.rectangle(51.0, 11.0, 32.0, 93.0);
    let _ = cr.fill();
    let _ = cr.restore();
    let ink = |alpha: f64| cr.set_source_rgba(0.28, 0.28, 0.40, alpha * a);
    ink(0.16);
    pill(cr, 55.0, 16.0, 24.0, 4.6);
    for i in 0..8 {
        let y = 26.0 + f64::from(i) * 9.0;
        ink(0.42);
        squircle_path(cr, 55.0, y, 4.0, 4.0, 1.2);
        let _ = cr.fill();
        ink(0.24);
        pill(cr, 61.5, y + 1.1, [15.0, 11.0, 13.0, 9.0][i as usize % 4], 1.8);
    }
    ink(0.34);
    pill(cr, 89.0, 17.0, 18.0, 2.0);
    pill(cr, 89.0, 45.0, 14.0, 2.0);
    pill(cr, 89.0, 73.0, 18.0, 2.0);
    let tile = |cr: &Context| cr.set_source_rgba(0.42, 0.42, 0.55, 0.62 * a);
    tile(cr);
    for (row, wide) in [(24.0, 2), (52.0, 0), (80.0, 1)] {
        for (col, x) in [89.0, 110.0, 131.0].into_iter().enumerate() {
            if (x, row) == PICKED {
                // Lo que se arrastra deja su sitio más claro.
                cr.set_source_rgba(0.42, 0.42, 0.55, if scene.dragged.is_some() { 0.26 } else { 0.62 } * a);
                disc(cr, x, row, CELL);
                tile(cr);
            } else if col == wide {
                pill(cr, x - 1.5, row, 16.0, CELL);
            } else {
                disc(cr, x, row, CELL);
            }
            pill(cr, x + 1.0, row + 13.0, CELL - 2.0, 1.4);
        }
    }
}

fn pointer(cr: &Context, (x, y): (f64, f64), pressed: bool) {
    let _ = cr.save();
    cr.translate(x, y);
    let k = if pressed { 0.68 } else { 0.78 };
    cr.scale(k, k);
    for (i, &(x, y)) in
        [(0.0, 0.0), (0.0, 11.4), (2.7, 8.9), (4.6, 13.0), (6.5, 12.1), (4.7, 8.2), (8.2, 8.0)].iter().enumerate()
    {
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    cr.close_path();
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    white(cr, 0.95);
    cr.set_line_width(1.8);
    let _ = cr.stroke_preserve();
    cr.set_source_rgb(0.05, 0.05, 0.06);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn draw(cr: &Context, t: f64) {
    let scene = scene(t);
    desktop(cr);
    if scene.panel > 0.0 {
        control_center(cr, &scene);
    }
    if scene.editing > 0.0 {
        gallery(cr, &scene);
    }
    if let Some((x, y)) = scene.dragged {
        white(cr, 0.85);
        disc(cr, x, y, CELL);
    }
    pointer(cr, scene.cursor, scene.pressed);
}

/// La animación, que solo avanza mientras se ve. Con «Reducir movimiento» queda quieta.
pub fn widget() -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(WIDTH)
        .content_height(HEIGHT)
        .halign(Align::End)
        .valign(Align::Center)
        .build();
    let time = Rc::new(Cell::new(STILL));
    let shown = time.clone();
    area.set_draw_func(move |_, cr, w, h| {
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, 14.0);
        cr.clip();
        cr.scale(w as f64 / WIDTH as f64, h as f64 / HEIGHT as f64);
        draw(cr, shown.get());
    });
    let start = Cell::new(None::<i64>);
    let last = Cell::new(0i64);
    area.add_tick_callback(move |area, clock| {
        if !area.settings().is_gtk_enable_animations() {
            if time.replace(STILL) != STILL {
                area.queue_draw();
            }
            return glib::ControlFlow::Continue;
        }
        let now = clock.frame_time();
        // A 60 por segundo aunque la pantalla vaya a más.
        if now - last.get() < 15_000 {
            return glib::ControlFlow::Continue;
        }
        // Si estuvo oculta, empieza de nuevo.
        if now - last.replace(now) > 500_000 {
            start.set(None);
        }
        let began = start.get().unwrap_or(now);
        start.set(Some(began));
        time.set((now - began) as f64 / 1e6 % LOOP);
        area.queue_draw();
        glib::ControlFlow::Continue
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_story_goes_in_order_and_closes_the_loop() {
        let idle = scene(0.0);
        assert_eq!((idle.panel, idle.editing, idle.dropped), (0.0, 0.0, false));
        let open = scene(3.0);
        assert_eq!((open.panel, open.editing), (1.0, 0.0));
        let editing = scene(STILL);
        assert_eq!((editing.panel, editing.editing), (1.0, 1.0));
        assert!(editing.dragged.is_none());
        assert!(scene(6.0).dragged.is_some());
        let dropped = scene(7.0);
        assert!(dropped.dropped && dropped.dragged.is_none());
        let end = scene(LOOP);
        assert_eq!((end.panel, end.editing, end.cursor), (0.0, 0.0, idle.cursor));
    }

    #[test]
    fn what_is_dragged_lands_on_its_slot() {
        let (x, y) = scene(6.59).dragged.expect("arrastrando");
        let slot = slot_corner();
        assert!((x - slot.0).abs() < 0.01 && (y - slot.1).abs() < 0.01);
    }

    #[test]
    fn nothing_jumps_between_frames() {
        let mut t = 0.0;
        while t < LOOP {
            let (a, b) = (scene(t).cursor, scene(t + 1.0 / 60.0).cursor);
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 8.0, "salto del puntero en {t}");
            t += 1.0 / 60.0;
        }
    }
}
