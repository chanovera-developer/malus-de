//! La animación de «Novedades» de la galería: un escritorio en miniatura donde se abre el Centro de
//! Control, se pulsa «Editar controles» y se arrastra un control de la galería a un hueco. Medidas,
//! colores y tiempos salen de una grabación de macOS Tahoe, que llega hasta que aparece la galería: el
//! arrastre y la vuelta al principio son nuestros.

use gtk4::cairo::{Context, LineJoin, LinearGradient, Operator};
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea};
use std::cell::Cell;
use std::f64::consts::TAU;
use std::rc::Rc;

use crate::ui::cc_dnd::{capsule_path, superellipse_path};

pub const WIDTH: i32 = 200;
pub const HEIGHT: i32 = 129;
/// Duración de una vuelta, en segundos.
const LOOP: f64 = 10.0;
/// Fotograma que la representa entera cuando no debe haber movimiento.
const STILL: f64 = 5.0;

/// Rejilla del Centro de Control en miniatura: esquina, paso y lado de la celda.
const GRID: (f64, f64) = (153.6, 7.5);
const STRIDE: f64 = 11.5;
const CELL: f64 = 10.0;
/// Hueco donde cae lo que se arrastra (columna y fila).
const SLOT: (f64, f64) = (0.0, 6.0);
/// Ventana de la galería: `x`, `y`, ancho y alto.
const GALLERY: (f64, f64, f64, f64) = (50.8, 16.3, 98.2, 95.2);
/// Control de la galería que se arrastra: centro de su círculo, y diámetro de los de la galería.
const PICKED: (f64, f64) = (116.6, 65.5);
const SMALL: f64 = 7.0;

/// Lo que hay entre `from` y `to`, de 0 a 1.
fn part(t: f64, from: f64, to: f64) -> f64 {
    ((t - from) / (to - from)).clamp(0.0, 1.0)
}

/// Fundido suave entre `from` y `to`.
fn ease(t: f64, from: f64, to: f64) -> f64 {
    let p = part(t, from, to);
    p * p * (3.0 - 2.0 * p)
}

/// El puntero arranca deprisa y frena al llegar.
fn glide(t: f64, from: f64, to: f64) -> f64 {
    1.0 - (1.0 - part(t, from, to)).powi(3)
}

fn mix(a: (f64, f64), b: (f64, f64), p: f64) -> (f64, f64) {
    (a.0 + (b.0 - a.0) * p, a.1 + (b.1 - a.1) * p)
}

/// Estado de la escena en un instante.
#[derive(Debug, PartialEq)]
struct Scene {
    cursor: (f64, f64),
    /// Cuánto se ha encogido el puntero al pulsar (`0`–`1`).
    pressed: f64,
    /// Opacidades de `0` a `1`.
    panel: f64,
    editing: f64,
    /// Ratón encima de «Editar controles».
    hover: f64,
    /// Centro y diámetro del control que se arrastra; `None` si sigue en la galería o ya cayó.
    dragged: Option<((f64, f64), f64)>,
    dropped: bool,
}

fn slot_center() -> (f64, f64) {
    (GRID.0 + SLOT.0 * STRIDE + CELL / 2.0, GRID.1 + SLOT.1 * STRIDE + CELL / 2.0)
}

fn scene(t: f64) -> Scene {
    const HOME: (f64, f64) = (146.0, 13.5);
    const ICON: (f64, f64) = (178.0, 5.5);
    const EDIT: (f64, f64) = (176.0, 80.0);
    let drop = slot_center();
    let stops = [(ICON, 1.05, 1.47), (EDIT, 3.35, 3.8), (PICKED, 5.2, 5.75), (HOME, 9.05, 9.6)];
    let mut cursor = stops[..3].iter().fold(HOME, |at, &(to, a, b)| mix(at, to, glide(t, a, b)));
    // Con el control agarrado va más despacio que suelto.
    let carried = ease(t, 6.2, 7.1);
    cursor = mix(cursor, drop, carried);
    let (home, a, b) = stops[3];
    cursor = mix(cursor, home, glide(t, a, b));
    let press = |from: f64, to: f64| ease(t, from - 0.04, from) * (1.0 - ease(t, to, to + 0.05));
    let leaving = 1.0 - ease(t, 8.6, 8.85);
    Scene {
        cursor,
        pressed: press(1.72, 1.92).max(press(4.0, 4.2)).max(press(6.0, 7.25)),
        panel: ease(t, 1.97, 2.22) * leaving,
        editing: ease(t, 4.25, 4.47) * leaving,
        hover: ease(t, 3.72, 3.84),
        dragged: (6.0..7.25).contains(&t).then_some((cursor, SMALL + (CELL - SMALL) * carried)),
        dropped: t >= 7.25,
    }
}

/// Suma luz al fondo, que es de lo que están hechos los cristales claros de la escena.
fn light(cr: &Context, amount: f64) {
    cr.set_operator(Operator::Add);
    cr.set_source_rgb(amount, amount, amount);
}

/// Oscurece el fondo.
fn shade(cr: &Context, alpha: f64) {
    cr.set_operator(Operator::Over);
    cr.set_source_rgba(0.07, 0.02, 0.12, alpha);
}

fn pill(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    capsule_path(cr, x, y, w, h);
    let _ = cr.fill();
}

/// Rectángulo de esquinas continuas: a este tamaño el squircle de las ventanas parecería cuadrado.
fn card_path(cr: &Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    superellipse_path(cr, x, y, w, h, radius, 2.5);
}

fn card(cr: &Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    card_path(cr, x, y, w, h, radius);
    let _ = cr.fill();
}

fn disc(cr: &Context, (x, y): (f64, f64), d: f64) {
    cr.arc(x, y, d / 2.0, 0.0, TAU);
    let _ = cr.fill();
}

fn desktop(cr: &Context, scene: &Scene) {
    let sky = LinearGradient::new(0.0, 0.0, 0.0, HEIGHT as f64);
    for (y, (r, g, b)) in [
        (0.0, (84.0, 160.0, 200.0)),
        (10.0, (97.0, 149.0, 194.0)),
        (30.0, (111.0, 130.0, 181.0)),
        (50.0, (121.0, 116.0, 167.0)),
        (70.0, (128.0, 100.0, 159.0)),
        (90.0, (133.0, 94.0, 153.0)),
        (110.0, (140.0, 84.0, 149.0)),
        (HEIGHT as f64, (143.0, 77.0, 143.0)),
    ] {
        sky.add_color_stop_rgb(y / HEIGHT as f64, r / 255.0, g / 255.0, b / 255.0);
    }
    if cr.set_source(&sky).is_ok() {
        let _ = cr.paint();
    }
    if scene.panel > 0.0 {
        light(cr, 0.15 * scene.panel);
        pill(cr, 175.0, 2.5, 5.6, 4.1);
    }
    cr.set_operator(Operator::Over);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.97);
    disc(cr, (4.7, 4.5), 1.9);
    for (from, to) in [
        (8.4, 16.8), (19.1, 24.2), (25.9, 31.0), (32.9, 38.0), (40.3, 43.8), (45.9, 55.5), (57.6, 62.2),
        (171.4, 174.2), (176.5, 179.3), (181.5, 184.3), (186.6, 196.7),
    ] {
        pill(cr, from, 3.7, to - from, 1.6);
    }
    light(cr, 0.11);
    card(cr, 58.0, 116.0, 84.0, 11.0, 4.6);
}

/// Las tarjetas del panel; al editar, además, dos filas de huecos.
fn control_center(cr: &Context, scene: &Scene) {
    let at = |col: f64, row: f64| (GRID.0 + col * STRIDE, GRID.1 + row * STRIDE);
    let middle = |col: f64, row: f64| {
        let (x, y) = at(col, row);
        (x + CELL / 2.0, y + CELL / 2.0)
    };
    let wide = STRIDE + CELL;
    light(cr, 0.152 * scene.panel);
    for (col, row) in [(0.0, 0.0), (0.0, 1.0), (0.0, 2.0), (2.0, 3.0)] {
        let (x, y) = at(col, row);
        pill(cr, x, y, wide, CELL);
    }
    let (x, y) = at(2.0, 0.0);
    card(cr, x, y, wide, wide, 5.6);
    for (col, row) in [(2.0, 2.0), (3.0, 2.0), (0.0, 3.0), (1.0, 3.0)] {
        disc(cr, middle(col, row), CELL);
    }
    for row in [4.0, 5.0] {
        let (x, y) = at(0.0, row);
        card(cr, x, y, 3.0 * STRIDE + CELL, CELL, 4.8);
    }
    // «Editar controles», que se aclara al llegar el ratón y se va al empezar a editar.
    light(cr, (0.11 + 0.10 * scene.hover) * scene.panel * (1.0 - scene.editing));
    pill(cr, 167.6, 77.5, 16.0, 4.0);
    for row in [6.0, 7.0] {
        for col in 0..4 {
            let col = f64::from(col);
            let filled = scene.dropped && (col, row) == SLOT;
            light(cr, scene.editing * if filled { 0.152 } else { 0.06 });
            disc(cr, middle(col, row), CELL);
        }
    }
}

fn gallery(cr: &Context, scene: &Scene) {
    let a = scene.editing;
    let (left, top, w, h) = GALLERY;
    let _ = cr.save();
    card_path(cr, left, top, w, h, 5.2);
    cr.clip();
    light(cr, 0.142 * a);
    let _ = cr.paint();

    // Barra lateral: buscador, fila elegida y categorías.
    shade(cr, 0.17 * a);
    cr.rectangle(83.5, top, 0.4, h);
    let _ = cr.fill();
    cr.set_line_width(0.4);
    card_path(cr, 54.4, 19.9, 26.6, 3.3, 1.6);
    let _ = cr.stroke();
    shade(cr, 0.13 * a);
    card(cr, 53.4, 26.4, 28.6, 5.6, 1.5);
    let widths = [11.7, 5.8, 4.2, 9.1, 16.0, 15.4, 4.2, 4.2, 8.4, 9.3, 4.7, 9.0, 10.5];
    for (i, width) in widths.into_iter().enumerate() {
        let y = 34.7 + i as f64 * 5.83;
        card(cr, 54.5, y, 3.5, 3.5, 1.1);
        pill(cr, 59.7, y + 1.1, width, 1.3);
    }

    // Títulos y pies de las secciones.
    for (x, y, width) in [
        (86.5, 21.0, 9.5), (86.5, 56.9, 11.4), (86.5, 79.0, 7.5),
        (92.7, 71.4, 8.4), (111.3, 71.4, 10.5), (132.0, 71.4, 7.9),
        (91.7, 93.5, 10.5), (113.2, 93.5, 6.3), (132.7, 93.5, 6.1),
    ] {
        pill(cr, x, y, width, 1.4);
    }

    let tile = |k: f64| shade(cr, 0.20 * k * a);
    tile(1.0);
    for (x, y, width, height) in [
        (89.0, 24.9, 16.0, 16.0), (128.0, 34.0, 16.0, 16.0),
        (89.0, 99.9, 16.0, 16.0), (108.4, 99.9, 16.0, 16.0), (128.0, 99.9, 16.0, 16.0),
    ] {
        card(cr, x, y, width, height, 3.9);
    }
    for (x, y) in [(128.0, 24.9), (108.4, 34.0), (108.4, 43.1), (128.0, 62.0), (108.4, 83.9), (128.0, 83.9)] {
        pill(cr, x, y, 16.0, SMALL);
    }
    for at in [(111.9, 28.4), (121.0, 28.4), (92.5, 46.6), (101.5, 46.6), (97.0, 65.5), (97.0, 87.4)] {
        disc(cr, at, SMALL);
    }
    // Lo que se arrastra deja su sitio más claro.
    tile(if scene.dragged.is_some() { 0.4 } else { 1.0 });
    disc(cr, PICKED, SMALL);
    let _ = cr.restore();
}

/// La flecha del puntero, con la punta en `at`.
fn pointer(cr: &Context, at: (f64, f64), pressed: f64) {
    let _ = cr.save();
    cr.set_operator(Operator::Over);
    cr.translate(at.0, at.1);
    let k = 0.68 - 0.14 * pressed;
    cr.scale(k, k);
    for (x, y) in [(0.0, 0.0), (0.0, 11.4), (2.7, 8.9), (4.6, 13.0), (6.5, 12.1), (4.7, 8.2), (8.2, 8.0)] {
        cr.line_to(x, y);
    }
    cr.close_path();
    cr.set_line_join(LineJoin::Round);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.97);
    cr.set_line_width(1.7);
    let _ = cr.stroke_preserve();
    cr.set_source_rgb(0.0, 0.0, 0.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn draw(cr: &Context, t: f64) {
    let scene = scene(t);
    desktop(cr, &scene);
    if scene.panel > 0.0 {
        control_center(cr, &scene);
    }
    if scene.editing > 0.0 {
        gallery(cr, &scene);
    }
    if let Some((at, side)) = scene.dragged {
        light(cr, 0.19);
        disc(cr, at, side);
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
        card_path(cr, 0.0, 0.0, w as f64, h as f64, 4.2);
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
        assert!(scene(6.5).dragged.is_some());
        let dropped = scene(8.0);
        assert!(dropped.dropped && dropped.dragged.is_none());
        let end = scene(LOOP);
        assert_eq!((end.panel, end.editing, end.cursor), (0.0, 0.0, idle.cursor));
    }

    #[test]
    fn what_is_dragged_lands_on_its_slot() {
        let ((x, y), side) = scene(7.2).dragged.expect("arrastrando");
        let slot = slot_center();
        assert!((x - slot.0).abs() < 0.01 && (y - slot.1).abs() < 0.01 && side == CELL);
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
