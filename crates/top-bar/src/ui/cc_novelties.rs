//! La animación de «Novedades» de la galería: un escritorio en miniatura donde se abre el Centro de
//! Control, se pulsa «Editar controles», se arrastra una cápsula a un hueco y un control redondo a la barra
//! de menús, y un clic fuera lo cierra todo. Medidas, colores y tiempos salen de una grabación de macOS
//! Tahoe con más de dos vueltas.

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
const LOOP: f64 = 16.0;
/// Fotograma que la representa entera cuando no debe haber movimiento.
const STILL: f64 = 5.0;

/// Rejilla del Centro de Control en miniatura: esquina, paso y lado de la celda.
const GRID: (f64, f64) = (153.6, 7.5);
const STRIDE: f64 = 11.5;
const CELL: f64 = 10.0;
/// Fila del hueco doble donde cae la cápsula, en las dos primeras columnas.
const SLOT_ROW: f64 = 6.04;
/// Ventana de la galería: `x`, `y`, ancho y alto.
const GALLERY: (f64, f64, f64, f64) = (50.8, 16.3, 98.2, 95.2);
/// Lo que se arrastra de la galería, por su centro: la cápsula y el control redondo.
const PILL: (f64, f64) = (116.4, 87.4);
const PILL_SIZE: (f64, f64) = (16.0, SMALL);
const ROUND: (f64, f64) = (116.6, 65.5);
/// Diámetro de los controles redondos de la galería.
const SMALL: f64 = 7.0;
/// Icono nuevo de la barra de menús: centro y tamaño.
const ICON: (f64, f64) = (167.8, 4.5);
const ICON_SIZE: (f64, f64) = (2.8, 1.6);

/// Lo que hay entre `from` y `to`, de 0 a 1.
fn part(t: f64, from: f64, to: f64) -> f64 {
    ((t - from) / (to - from)).clamp(0.0, 1.0)
}

/// Fundido suave entre `from` y `to`.
fn ease(t: f64, from: f64, to: f64) -> f64 {
    let p = part(t, from, to);
    p * p * (3.0 - 2.0 * p)
}

/// Muelle sin rebote que sale en `from`: lo que mueve el puntero y las ventanas.
fn spring(t: f64, from: f64) -> f64 {
    slow_spring(t, from, 0.4)
}

fn slow_spring(t: f64, from: f64, response: f64) -> f64 {
    let x = (t - from).max(0.0) * TAU / response;
    1.0 - (1.0 + x) * (-x).exp()
}

fn mix(a: (f64, f64), b: (f64, f64), p: f64) -> (f64, f64) {
    (a.0 + (b.0 - a.0) * p, a.1 + (b.1 - a.1) * p)
}

/// Un control sacado de la galería.
#[derive(Debug, PartialEq)]
struct Lifted {
    center: (f64, f64),
    size: (f64, f64),
    /// Luz que suma a lo que tiene debajo.
    light: f64,
}

/// Estado de la escena en un instante. Las opacidades van de `0` a `1`.
#[derive(Debug, PartialEq)]
struct Scene {
    cursor: (f64, f64),
    /// Cuánto se ha encogido el puntero al pulsar.
    pressed: f64,
    panel: f64,
    editing: f64,
    /// «Editar controles»: cuánto se ve y si se acaba de pulsar.
    edit_button: f64,
    edit_pressed: f64,
    pill: Option<Lifted>,
    round: Option<Lifted>,
    /// Lo que se ve de la cápsula y del redondo en su sitio de la galería.
    pill_home: f64,
    round_home: f64,
    /// Cuánto se han unido los dos huecos y cuánto se ha asentado la cápsula en ellos.
    joined: f64,
    dropped: f64,
    /// Icono nuevo de la barra de menús.
    icon: f64,
}

/// Centro del hueco doble.
fn slot_center() -> (f64, f64) {
    (GRID.0 + (STRIDE + CELL) / 2.0, GRID.1 + SLOT_ROW * STRIDE + CELL / 2.0)
}

fn scene(t: f64) -> Scene {
    const HOME: (f64, f64) = (146.0, 13.5);
    let to_icon = slow_spring(t, 11.165, 0.45);
    let stops = [
        ((178.0, 5.5), spring(t, 1.05)),
        ((176.0, 80.0), spring(t, 3.36)),
        ((120.0, 91.0), spring(t, 5.67)),
        ((168.0, 82.5), spring(t, 6.955)),
        ((117.0, 69.0), spring(t, 9.935)),
        ((168.5, 5.3), to_icon),
        (HOME, spring(t, 14.14)),
    ];
    let cursor = stops.iter().fold(HOME, |at, &(to, way)| mix(at, to, way));
    let press = |from: f64, to: f64| ease(t, from - 0.05, from) * (1.0 - ease(t, to, to + 0.05));
    let presses = [(1.71, 1.91), (4.02, 4.21), (6.35, 7.98), (10.59, 12.24), (14.71, 14.98)];
    let staying = 1.0 - spring(t, 15.04);

    // Los controles se aclaran al agarrarlos y viajan con el puntero.
    let pill = (6.44..8.3).contains(&t).then(|| {
        let grown = ease(t, 7.08, 7.25);
        Lifted {
            center: mix(PILL, slot_center(), spring(t, 6.955)),
            size: mix(PILL_SIZE, (STRIDE + CELL + 0.7, CELL + 0.4), grown),
            light: 0.148 * ease(t, 6.43, 6.6) * (1.0 - ease(t, 8.0, 8.25)),
        }
    });
    let round = (10.62..12.6).contains(&t).then(|| {
        Lifted {
            center: mix(ROUND, ICON, to_icon),
            size: mix((SMALL + to_icon, SMALL + to_icon), ICON_SIZE, ease(t, 11.56, 11.82)),
            light: (0.155 + 0.29 * (1.6 * to_icon).min(1.0)) * ease(t, 10.62, 10.78),
        }
    });
    Scene {
        cursor,
        pressed: presses.iter().map(|&(from, to)| press(from, to)).fold(0.0, f64::max),
        panel: spring(t, 1.95) * staying,
        editing: spring(t, 4.29) * staying,
        edit_button: 1.0 - spring(t, 4.17),
        edit_pressed: ease(t, 3.95, 4.09),
        pill,
        round,
        pill_home: 1.0 - ease(t, 6.43, 6.6) + ease(t, 6.95, 7.13),
        round_home: 1.0 - ease(t, 10.62, 10.78) + ease(t, 11.13, 11.3),
        joined: ease(t, 7.17, 7.26),
        dropped: ease(t, 8.0, 8.25),
        // Se quita justo antes de volver a empezar.
        icon: if t < LOOP - 0.05 { ease(t, 12.26, 12.6) } else { 0.0 },
    }
}

/// Suma luz al fondo, que es de lo que están hechos los cristales claros de la escena.
fn light(cr: &Context, amount: f64) {
    cr.set_operator(Operator::Add);
    cr.set_source_rgb(amount, amount, amount);
}

/// Le quita al fondo la misma luz en los tres colores: así son las tarjetas y los textos de la galería.
fn shade(cr: &Context, amount: f64) {
    cr.set_operator(Operator::Difference);
    cr.set_source_rgb(amount, amount, amount);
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

/// Encoge un poco lo que se abre o se cierra, desde el centro de su caja.
fn zoom(cr: &Context, (x, y, w, h): (f64, f64, f64, f64), shown: f64) {
    let k = 0.98 + 0.02 * shown;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    cr.translate(cx, cy);
    cr.scale(k, k);
    cr.translate(-cx, -cy);
}

fn lifted(cr: &Context, item: &Lifted) {
    let ((x, y), (w, h)) = (item.center, item.size);
    light(cr, item.light);
    pill(cr, x - w / 2.0, y - h / 2.0, w, h);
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
    light(cr, 0.11);
    card(cr, 58.0, 116.0, 84.0, 11.0, 4.6);
    cr.set_operator(Operator::Over);
    // Al editar, el escritorio se apaga un poco.
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.055 * scene.editing);
    let _ = cr.paint();
    // El icono del Centro de Control, marcado mientras está abierto.
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.28 * scene.panel);
    pill(cr, 175.0, 2.5, 5.6, 4.1);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.97);
    disc(cr, (4.7, 4.5), 1.9);
    for (from, to) in [
        (8.4, 16.8), (19.1, 24.2), (25.9, 31.0), (32.9, 38.0), (40.3, 43.8), (45.9, 55.5), (57.6, 62.2),
        (171.4, 174.2), (176.5, 179.3), (181.5, 184.3), (186.6, 196.7),
    ] {
        pill(cr, from, 3.7, to - from, 1.6);
    }
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.97 * scene.icon);
    pill(cr, ICON.0 - ICON_SIZE.0 / 2.0, ICON.1 - ICON_SIZE.1 / 2.0, ICON_SIZE.0, ICON_SIZE.1);
}

/// Las tarjetas del panel; al editar se aclaran y aparecen dos filas de huecos.
fn control_center(cr: &Context, scene: &Scene) {
    let at = |col: f64, row: f64| (GRID.0 + col * STRIDE, GRID.1 + row * STRIDE);
    let middle = |col: f64, row: f64| {
        let (x, y) = at(col, row);
        (x + CELL / 2.0, y + CELL / 2.0)
    };
    let wide = STRIDE + CELL;
    let _ = cr.save();
    zoom(cr, (GRID.0, GRID.1, 3.0 * STRIDE + CELL, 7.0 * STRIDE + CELL), scene.panel);
    // La segunda es la única que no se aclara.
    light(cr, 0.152 * scene.panel);
    let (x, y) = at(0.0, 1.0);
    pill(cr, x, y, wide, CELL);
    let tile = 0.152 * scene.panel + 0.045 * scene.editing;
    light(cr, tile);
    for (col, row) in [(0.0, 0.0), (0.0, 2.0), (2.0, 3.0)] {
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
    // «Editar controles», que se aclara al pulsarlo y se va al empezar a editar.
    light(cr, (0.11 + 0.10 * scene.edit_pressed) * scene.panel * scene.edit_button);
    pill(cr, 167.6, 77.5, 16.0, 4.0);
    // Huecos; los dos donde cae la cápsula se unen al llegar ella.
    const EMPTY: f64 = 0.105;
    light(cr, EMPTY * scene.editing);
    for (col, row) in [(2.0, 0.0), (3.0, 0.0), (0.0, 1.0), (1.0, 1.0), (2.0, 1.0), (3.0, 1.0)] {
        disc(cr, middle(col, SLOT_ROW + row), CELL);
    }
    let (x, y) = at(0.0, SLOT_ROW);
    if scene.joined > 0.0 {
        light(cr, scene.editing * EMPTY * (1.0 - scene.dropped) + tile * scene.dropped);
        pill(cr, x, y, CELL + STRIDE * scene.joined, CELL);
    }
    if scene.joined < 1.0 {
        light(cr, EMPTY * scene.editing * (1.0 - scene.joined));
        if scene.joined == 0.0 {
            disc(cr, middle(0.0, SLOT_ROW), CELL);
        }
        disc(cr, middle(1.0, SLOT_ROW), CELL);
    }
    let _ = cr.restore();
}

fn gallery(cr: &Context, scene: &Scene) {
    let a = scene.editing;
    let (left, top, w, h) = GALLERY;
    let _ = cr.save();
    zoom(cr, GALLERY, a);
    card_path(cr, left, top, w, h, 5.2);
    cr.clip();
    light(cr, 0.207 * a);
    let _ = cr.paint();

    // Barra lateral: buscador, fila elegida y categorías.
    shade(cr, 0.075 * a);
    cr.rectangle(83.5, top, 0.5, h);
    let _ = cr.fill();
    card(cr, 53.6, 26.5, 28.2, 5.4, 1.3);
    let widths = [11.7, 5.8, 4.2, 9.1, 16.0, 15.4, 4.2, 4.2, 8.4, 9.3, 4.7, 9.0, 10.5];
    for (i, width) in widths.into_iter().enumerate() {
        let y = 33.05 + i as f64 * 5.83;
        card(cr, 54.5, y, 3.5, 3.5, 1.1);
        pill(cr, 59.7, y + 1.1, width, 1.3);
    }
    shade(cr, 0.045 * a);
    card_path(cr, 54.6, 20.2, 26.2, 3.1, 1.5);
    let _ = cr.fill_preserve();
    cr.set_line_width(0.35);
    let _ = cr.stroke();

    // Títulos y pies de las secciones; los de la primera fila, más marcados.
    shade(cr, 0.08 * a);
    for (x, y, width) in [
        (86.5, 21.0, 9.5), (86.5, 56.9, 11.4), (86.5, 79.0, 7.5),
        (91.7, 93.5, 10.5), (113.2, 93.5, 6.3), (132.7, 93.5, 6.1),
    ] {
        pill(cr, x, y, width, 1.4);
    }

    shade(cr, 0.12 * a);
    for (x, width) in [(92.7, 8.4), (111.3, 10.5), (132.0, 7.9)] {
        pill(cr, x, 71.4, width, 1.4);
    }

    let tile = |k: f64| shade(cr, 0.162 * k * a);
    tile(1.0);
    for (x, y, width, height) in [
        (89.0, 24.9, 16.0, 16.0), (128.0, 34.0, 16.0, 16.0),
        (89.0, 99.9, 16.0, 16.0), (108.4, 99.9, 16.0, 16.0), (128.0, 99.9, 16.0, 16.0),
    ] {
        card(cr, x, y, width, height, 3.9);
    }
    for (x, y) in [(128.0, 24.9), (108.4, 34.0), (108.4, 43.1), (128.0, 62.0), (128.0, 83.9)] {
        pill(cr, x, y, 16.0, SMALL);
    }
    for at in [(111.9, 28.4), (121.0, 28.4), (92.5, 46.6), (101.5, 46.6), (97.0, 65.5), (97.0, 87.4)] {
        disc(cr, at, SMALL);
    }
    // Los que se arrastran, que se van al agarrarlos y vuelven a su sitio.
    tile(scene.pill_home);
    pill(cr, PILL.0 - PILL_SIZE.0 / 2.0, PILL.1 - PILL_SIZE.1 / 2.0, PILL_SIZE.0, PILL_SIZE.1);
    tile(scene.round_home);
    disc(cr, ROUND, SMALL);
    let _ = cr.restore();
}

/// La flecha del puntero, con la punta en `at`.
fn pointer(cr: &Context, at: (f64, f64), pressed: f64) {
    let _ = cr.save();
    cr.set_operator(Operator::Over);
    cr.translate(at.0, at.1);
    let k = 0.57 - 0.12 * pressed;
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
    for item in [&scene.pill, &scene.round].into_iter().flatten() {
        lifted(cr, item);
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
        assert_eq!((idle.panel, idle.editing, idle.dropped, idle.icon), (0.0, 0.0, 0.0, 0.0));
        let open = scene(3.0);
        assert!(open.panel > 0.99 && open.editing == 0.0);
        let editing = scene(STILL);
        assert!(editing.panel > 0.99 && editing.editing > 0.99);
        assert!(editing.pill.is_none() && editing.round.is_none());
        assert!(scene(7.0).pill.is_some() && scene(11.3).round.is_some());
        let done = scene(13.5);
        assert_eq!((done.dropped, done.icon), (1.0, 1.0));
        assert!(done.pill.is_none() && done.round.is_none());
        let end = scene(LOOP);
        assert!(end.panel < 0.001 && end.editing < 0.001 && end.icon == 0.0);
        assert!((end.cursor.0 - idle.cursor.0).hypot(end.cursor.1 - idle.cursor.1) < 0.01);
    }

    #[test]
    fn what_is_dragged_lands_on_its_place() {
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 0.1;
        assert!(near(scene(7.9).pill.expect("cápsula").center, slot_center()));
        let round = scene(12.2).round.expect("redondo");
        assert!(near(round.center, ICON) && near(round.size, ICON_SIZE));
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
