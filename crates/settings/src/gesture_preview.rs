//! Vista previa animada de Ajustes > Trackpad y Ajustes > Mouse: a la izquierda, los dedos sobre el
//! trackpad o el ratón; a la derecha, un escritorio en miniatura donde se ve lo que hace el gesto. Se
//! repite sola mientras está a la vista.
//!
//! Todo se dibuja en puntos sobre dos tarjetas de [`CARD_W`] × [`CARD_H`], con las medidas y los tiempos
//! de macOS.

use gtk4::cairo::{Context, LinearGradient};
use gtk4::prelude::*;
use gtk4::gdk::prelude::GdkCairoContextExt;
use gtk4::gdk_pixbuf::{Pixbuf, PixbufLoader};
use gtk4::{glib, DrawingArea};
use malus_de_ui::tokens::Rgba;
use malus_de_ui::{glass, paint, shape};
use std::cell::Cell;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::rc::Rc;

const CARD_W: f64 = 225.0;
const CARD_H: f64 = 141.0;
const CARD_GAP: f64 = 10.0;

/// Gesto que enseña la vista previa. El número es el de dedos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Demo {
    ForceClick,
    LookUpTap,
    Secondary(Corner),
    Tap,
    /// `true`: el contenido sigue al dedo.
    Scroll(bool),
    Zoom,
    SmartZoom,
    Rotate,
    Pages(u8),
    Spaces(u8),
    MissionControl(u8),
    AppExpose(u8),
    Notifications,
    Apps,
    ShowDesktop,
    // Los de un ratón táctil.
    MouseScroll(bool),
    MouseSecondary { left: bool },
    MouseSmartZoom,
    MousePages(u8),
    MouseSpaces,
    MouseMissionControl,
}

/// Dónde se hace el clic secundario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corner {
    TwoFingers,
    BottomRight,
    BottomLeft,
}

pub(crate) struct Preview {
    pub area: DrawingArea,
    demo: Cell<Demo>,
    /// Hora del reloj de GTK a la que empezó la animación (0: con el próximo fotograma).
    started: Cell<i64>,
    elapsed: Cell<f64>,
}

impl Preview {
    pub fn new(demo: Demo) -> Rc<Self> {
        let area = DrawingArea::builder()
            .content_width((CARD_W * 2.0 + CARD_GAP) as i32)
            .content_height(CARD_H as i32)
            .halign(gtk4::Align::Center)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        let this = Rc::new(Self { area, demo: Cell::new(demo), started: Cell::new(0), elapsed: Cell::new(0.0) });
        let weak = Rc::downgrade(&this);
        this.area.set_draw_func(move |area, cr, width, _| {
            if let Some(this) = weak.upgrade() {
                draw(area, cr, width as f64, this.demo.get(), this.elapsed.get());
            }
        });
        paint::repaint_on_accent_change(&this.area);
        let weak = Rc::downgrade(&this);
        // GTK no llama aquí mientras la sección no está a la vista.
        this.area.add_tick_callback(move |area, clock| {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let demo = this.demo.get();
            let elapsed = if area.settings().is_gtk_enable_animations() {
                if this.started.get() == 0 {
                    this.started.set(clock.frame_time());
                }
                ((clock.frame_time() - this.started.get()) as f64 / 1e6) % demo.length()
            } else {
                demo.still()
            };
            if elapsed != this.elapsed.replace(elapsed) {
                area.queue_draw();
            }
            glib::ControlFlow::Continue
        });
        this
    }

    /// Cambia de gesto. El que ya se estaba viendo sigue por donde iba.
    pub fn show(&self, demo: Demo) {
        if self.demo.replace(demo) != demo {
            self.started.set(0);
            self.elapsed.set(0.0);
            self.area.queue_draw();
        }
    }
}

// ---- Tiempos ----

/// De 0 a 1 entre `from` y `to` segundos, arrancando y frenando con suavidad.
fn ramp(t: f64, from: f64, to: f64) -> f64 {
    let x = ((t - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn mix(a: f64, b: f64, k: f64) -> f64 {
    a + (b - a) * k
}

/// Un gesto de ida y vuelta: los dedos se posan, aprietan, van, descansan y vuelven.
const ROUND_TRIP: f64 = 6.4;

fn travel(t: f64) -> f64 {
    ramp(t, 1.3, 2.2) - ramp(t, 4.3, 5.2)
}

/// Lo recorrido en el último instante: es el rastro que dejan los dedos.
fn wake(t: f64) -> f64 {
    travel(t) - travel(t - 0.2)
}

fn round_trip_touch(t: f64) -> Touch {
    Touch {
        alpha: ramp(t, 0.0, 0.3) - ramp(t, 5.8, 6.1),
        press: ramp(t, 0.5, 0.7) - ramp(t, 2.3, 2.5) + ramp(t, 3.6, 3.8) - ramp(t, 5.3, 5.5),
        ..Touch::default()
    }
}

/// Un clic en el segundo `at`: el dedo aprieta y al soltar deja una onda.
fn click_touch(t: f64, at: f64, held: f64, end: f64) -> Touch {
    let release = at + held;
    Touch {
        alpha: ramp(t, 0.0, 0.3) - ramp(t, end - 0.3, end),
        press: ramp(t, at - 0.1, at) - ramp(t, release, release + 0.2),
        ripple: ((t - release) / 0.35).clamp(0.0, 1.0),
        ..Touch::default()
    }
}

/// Los dos toques seguidos del zoom inteligente, que empiezan en `at`.
fn double_tap(t: f64, at: f64) -> (f64, f64) {
    let second = at + 0.28;
    let press = |from: f64| ramp(t, from - 0.08, from) - ramp(t, from + 0.04, from + 0.14);
    let ripple = if t < second { (t - at) / 0.28 } else { (t - second) / 0.35 };
    (press(at) + press(second), ripple.clamp(0.0, 1.0))
}

/// Dos toques, un rato con lo que hacen, y otros dos para deshacerlo, sin levantar la mano del ratón.
const TAP_TAP: f64 = 5.9;

fn tapped(t: f64) -> f64 {
    ramp(t, 1.15, 1.6) - ramp(t, 3.2, 3.7)
}

fn tap_tap_touch(t: f64) -> Touch {
    let (first, second) = (double_tap(t, 0.7), double_tap(t, 2.7));
    Touch {
        alpha: ramp(t, 0.0, 0.3) - ramp(t, 5.0, 5.3),
        press: first.0 + second.0,
        ripple: if t < 2.0 { first.1 } else { second.1 },
        ..Touch::default()
    }
}

impl Demo {
    fn length(self) -> f64 {
        match self {
            Self::MouseSecondary { .. } => 3.6,
            Self::MouseScroll(_) => 5.4,
            Self::MouseSmartZoom | Self::MouseMissionControl => TAP_TAP,
            Self::ForceClick => 4.6,
            Self::LookUpTap | Self::Secondary(_) | Self::Tap => 3.6,
            Self::Scroll(_) => 5.4,
            Self::SmartZoom => 5.0,
            _ => ROUND_TRIP,
        }
    }

    fn on_mouse(self) -> bool {
        matches!(
            self,
            Self::MouseScroll(_) | Self::MouseSecondary { .. } | Self::MouseSmartZoom | Self::MousePages(_) | Self::MouseSpaces | Self::MouseMissionControl
        )
    }

    /// Instante que se enseña con las animaciones quitadas: el gesto ya hecho y los dedos puestos.
    fn still(self) -> f64 {
        match self {
            Self::MouseSecondary { .. } => 2.4,
            Self::MouseScroll(_) => 2.3,
            Self::MouseSmartZoom | Self::MouseMissionControl => 2.2,
            Self::ForceClick | Self::LookUpTap | Self::Secondary(_) | Self::Tap => 2.4,
            Self::Scroll(_) => 2.3,
            Self::SmartZoom => 2.2,
            _ => 2.8,
        }
    }
}

// ---- Trackpad ----

#[derive(Debug, Clone, Copy, Default)]
struct Touch {
    alpha: f64,
    /// 0: el dedo descansa; 1: aprieta o se mueve.
    press: f64,
    /// Onda que sale al soltar, de 0 a 1.
    ripple: f64,
    /// Con el clic fuerte el dedo se ve más pequeño.
    deep: bool,
    /// Rastro, en puntos.
    trail: (f64, f64),
}

fn fill(cr: &Context, color: Rgba) {
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    let _ = cr.fill();
}

fn stroke(cr: &Context, color: Rgba, width: f64) {
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    cr.set_line_width(width);
    let _ = cr.stroke();
}

fn disc(cr: &Context, x: f64, y: f64, r: f64) {
    cr.new_path();
    cr.arc(x, y, r, 0.0, TAU);
}

fn blend(a: Rgba, b: Rgba, k: f64) -> Rgba {
    Rgba::new(mix(a.r, b.r, k), mix(a.g, b.g, k), mix(a.b, b.b, k), mix(a.a, b.a, k))
}

/// Colores de los dedos: grises sobre el trackpad, y del color de acento sobre el ratón.
#[derive(Clone, Copy)]
struct Look {
    accent: Rgba,
    pressed: Rgba,
    resting: Rgba,
    trail: Rgba,
}

impl Look {
    fn new(accent: Rgba, on_mouse: bool) -> Self {
        if on_mouse {
            let soft = accent.with_alpha(0.68);
            return Self { accent, pressed: soft, resting: accent.with_alpha(0.32), trail: accent.with_alpha(0.4) };
        }
        Self { accent, pressed: accent, resting: Rgba::new(0.55, 0.60, 0.68, 0.62), trail: Rgba::new(0.25, 0.28, 0.34, 0.6) }
    }
}

fn finger(cr: &Context, x: f64, y: f64, touch: Touch, look: Look) {
    if touch.alpha <= 0.0 {
        return;
    }
    let press = touch.press.clamp(0.0, 1.0);
    let radius = mix(6.0, if touch.deep { 4.0 } else { 5.6 }, press);
    let (dx, dy) = touch.trail;
    let length = dx.hypot(dy);
    if length > 0.8 {
        // Un cilindro que se desvanece, por detrás del dedo.
        cr.save().ok();
        cr.translate(x, y);
        cr.rotate((-dy).atan2(-dx));
        let shade = LinearGradient::new(0.0, 0.0, length + radius, 0.0);
        let Rgba { r, g, b, a } = look.trail;
        shade.add_color_stop_rgba(0.0, r, g, b, a * touch.alpha);
        shade.add_color_stop_rgba(1.0, r, g, b, 0.0);
        let _ = cr.set_source(&shade);
        cr.rectangle(0.0, -radius, length + radius, radius * 2.0);
        let _ = cr.fill();
        cr.restore().ok();
    }
    if touch.ripple > 0.0 && touch.ripple < 1.0 {
        disc(cr, x, y, 4.0 + 6.0 * touch.ripple);
        fill(cr, look.accent.with_alpha(0.42 * (1.0 - touch.ripple) * touch.alpha));
    }
    let color = blend(look.resting, look.pressed, press);
    disc(cr, x, y, radius);
    fill(cr, color.with_alpha(color.a * touch.alpha));
    disc(cr, x, y, radius);
    stroke(cr, look.accent.with_alpha(mix(look.accent.a, look.pressed.a, press) * touch.alpha), 1.2);
}

/// Posición de `count` dedos en reposo, en arco, alrededor de `(0, 0)`.
fn hand(count: u8) -> Vec<(f64, f64)> {
    match count {
        0 | 1 => vec![(0.0, 0.0)],
        2 => vec![(-8.0, 0.0), (8.0, 0.0)],
        3 => vec![(-16.0, 4.5), (0.0, 0.0), (16.0, 4.5)],
        _ => vec![(-24.0, 4.5), (-8.0, 0.0), (8.0, 0.0), (24.0, 4.5)],
    }
}

/// Pulgar y tres dedos, a `spread` (0 juntos, 1 separados) del centro.
fn grip(spread: f64) -> [(f64, f64); 4] {
    let k = mix(0.42, 1.0, spread);
    [(-13.5 * k, -13.0 * k), (0.0, -20.0 * k), (13.5 * k, -13.0 * k), (0.0, 20.5 * k)]
}

fn fingers(cr: &Context, demo: Demo, t: f64, look: Look) {
    let place = |points: &[(f64, f64)], x: f64, y: f64, touch: Touch| {
        for (dx, dy) in points {
            finger(cr, x + dx, y + dy, touch, look);
        }
    };
    let (go, trail) = (travel(t), wake(t));
    match demo {
        Demo::ForceClick => place(&hand(1), 0.0, -12.0, Touch { deep: true, ..click_touch(t, 0.7, 1.4, 4.0) }),
        Demo::LookUpTap => place(&hand(3), 0.0, -14.0, click_touch(t, 0.6, 0.08, 2.7)),
        Demo::Secondary(Corner::TwoFingers) => place(&hand(2), 0.0, -12.0, click_touch(t, 0.5, 0.08, 2.6)),
        Demo::Secondary(Corner::BottomRight) => place(&hand(1), 36.0, 24.0, click_touch(t, 0.5, 0.08, 2.6)),
        Demo::Secondary(Corner::BottomLeft) => place(&hand(1), -36.0, 24.0, click_touch(t, 0.5, 0.08, 2.6)),
        Demo::Tap => place(&hand(1), 0.0, -12.0, click_touch(t, 1.6, 0.1, 3.4)),
        Demo::Scroll(_) => {
            let (go, trail) = (scroll_travel(t), scroll_travel(t) - scroll_travel(t - 0.2));
            let touch = Touch {
                alpha: ramp(t, 0.0, 0.3) - ramp(t, 4.7, 5.0),
                press: ramp(t, 0.5, 0.7) - ramp(t, 3.8, 4.0),
                trail: (0.0, -31.5 * trail),
                ..Touch::default()
            };
            place(&hand(2), 0.0, mix(16.5, -15.0, go), touch);
        }
        Demo::SmartZoom => {
            let (first, second) = (double_tap(t, 0.8), double_tap(t, 3.2));
            let touch = Touch {
                alpha: ramp(t, 0.0, 0.3) - ramp(t, 1.7, 2.0) + ramp(t, 2.5, 2.8) - ramp(t, 4.2, 4.5),
                press: first.0 + second.0,
                ripple: if t < 2.5 { first.1 } else { second.1 },
                ..Touch::default()
            };
            place(&hand(2), 0.0, -4.0, touch);
        }
        Demo::Zoom => {
            let (reach, back) = (mix(6.5, 20.0, go), 13.5 * trail);
            for side in [-1.0, 1.0] {
                let (ux, uy) = (0.76 * side, -0.65 * side);
                let touch = Touch { trail: (ux * back, uy * back), ..round_trip_touch(t) };
                finger(cr, ux * reach, uy * reach, touch, look);
            }
        }
        Demo::Rotate => {
            for start in [0.0, PI] {
                let angle = start - PI * 0.75 + go * FRAC_PI_2;
                let along = 15.0 * FRAC_PI_2 * trail;
                let touch = Touch { trail: (-angle.sin() * along, angle.cos() * along), ..round_trip_touch(t) };
                finger(cr, 15.0 * angle.cos(), 15.0 * angle.sin(), touch, look);
            }
        }
        Demo::Pages(count) | Demo::Spaces(count) => {
            let touch = Touch { trail: (25.0 * trail, 0.0), ..round_trip_touch(t) };
            place(&hand(count), mix(-12.5, 12.5, go), -12.0, touch);
        }
        Demo::MissionControl(count) => {
            let touch = Touch { trail: (0.0, -34.0 * trail), ..round_trip_touch(t) };
            place(&hand(count), 0.0, mix(14.0, -20.0, go), touch);
        }
        Demo::AppExpose(count) => {
            let touch = Touch { trail: (0.0, 34.0 * trail), ..round_trip_touch(t) };
            place(&hand(count), 0.0, mix(-19.5, 14.5, go), touch);
        }
        Demo::MouseScroll(_) => {
            let (go, trail) = (scroll_travel(t), scroll_travel(t) - scroll_travel(t - 0.2));
            let touch = Touch {
                alpha: ramp(t, 0.0, 0.3) - ramp(t, 4.7, 5.0),
                press: ramp(t, 0.5, 0.7) - ramp(t, 3.8, 4.0),
                trail: (0.0, -22.5 * trail),
                ..Touch::default()
            };
            place(&hand(1), 0.0, mix(-1.0, -23.5, go), touch);
        }
        Demo::MouseSecondary { left } => place(&hand(1), if left { -8.0 } else { 8.0 }, MOUSE_Y, click_touch(t, 0.5, 0.08, 2.6)),
        Demo::MouseSmartZoom => place(&hand(1), 0.0, MOUSE_Y, tap_tap_touch(t)),
        Demo::MouseMissionControl => place(&pair(8.2), 0.0, MOUSE_Y, tap_tap_touch(t)),
        Demo::MousePages(1) => {
            let touch = Touch { trail: (18.0 * trail, 0.0), ..round_trip_touch(t) };
            place(&hand(1), mix(-8.5, 9.5, go), MOUSE_Y, touch);
        }
        Demo::MousePages(_) | Demo::MouseSpaces => {
            let touch = Touch { trail: (-12.5 * trail, 0.0), ..round_trip_touch(t) };
            place(&pair(6.7), mix(6.7, -5.8, go), MOUSE_Y, touch);
        }
        Demo::Notifications => {
            let touch = Touch { trail: (-28.0 * trail, 0.0), ..round_trip_touch(t) };
            place(&hand(2), mix(37.5, 9.5, go), -9.0, touch);
        }
        Demo::Apps | Demo::ShowDesktop => {
            let spread = if demo == Demo::Apps { 1.0 - go } else { go };
            let speed = if demo == Demo::Apps { -trail } else { trail };
            for (now, far) in grip(spread).into_iter().zip(grip(1.0)) {
                let touch = Touch { trail: (far.0 * 0.58 * speed, far.1 * 0.58 * speed), ..round_trip_touch(t) };
                finger(cr, now.0, now.1, touch, look);
            }
        }
    }
}

/// Altura del ratón a la que se hacen los gestos.
const MOUSE_Y: f64 = -20.0;

/// Dos dedos juntos: en el ratón no caben más separados.
fn pair(half_gap: f64) -> [(f64, f64); 2] {
    [(-half_gap, 0.0), (half_gap, 0.0)]
}

fn scroll_travel(t: f64) -> f64 {
    ramp(t, 1.2, 2.1) - ramp(t, 2.6, 3.5)
}

// ---- Escritorio en miniatura ----

/// Ventana del escritorio: `x`, `y`, ancho y alto.
const WINDOW: (f64, f64, f64, f64) = (31.0, 12.0, 163.0, 103.5);

const INK: Rgba = Rgba::hex(0x2F7FC6);
const WHITE: Rgba = Rgba::hex(0xFFFFFF);

fn block(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64, color: Rgba) {
    shape::squircle(cr, x, y, w, h, r);
    fill(cr, color);
}

/// Pinta el trazo actual con un degradado vertical entre `y` e `y + h`.
fn fill_shaded(cr: &Context, y: f64, h: f64, top: u32, bottom: u32) {
    let shade = LinearGradient::new(0.0, y, 0.0, y + h);
    let (top, bottom) = (Rgba::hex(top), Rgba::hex(bottom));
    shade.add_color_stop_rgb(0.0, top.r, top.g, top.b);
    shade.add_color_stop_rgb(1.0, bottom.r, bottom.g, bottom.b);
    let _ = cr.set_source(&shade);
    let _ = cr.fill();
}

fn ball(cr: &Context, x: f64, y: f64, r: f64, top: u32, bottom: u32) {
    disc(cr, x, y, r);
    fill_shaded(cr, y - r, r * 2.0, top, bottom);
}

fn box_shape(cr: &Context, x: f64, y: f64, size: f64, top: u32, bottom: u32) {
    shape::squircle(cr, x, y, size, size, size * 0.1);
    fill_shaded(cr, y, size, top, bottom);
}

/// Triángulo de `w` × `h` con las puntas redondeadas.
fn triangle(cr: &Context, x: f64, y: f64, w: f64, h: f64, top: u32, bottom: u32) {
    let r = w * 0.09;
    cr.new_path();
    let points = [(x + w / 2.0, y + r * 2.0), (x + w - r * 1.7, y + h - r), (x + r * 1.7, y + h - r)];
    for (i, (px, py)) in points.into_iter().enumerate() {
        let from = -FRAC_PI_2 - PI / 3.0 + TAU / 3.0 * i as f64;
        cr.arc(px, py, r, from, from + TAU / 3.0);
    }
    cr.close_path();
    fill_shaded(cr, y, h, top, bottom);
}

/// Párrafo de `rows` líneas; las de `short` son más cortas.
fn paragraph(cr: &Context, x: f64, y: f64, w: f64, rows: usize, short: &[(usize, f64)]) {
    for i in 0..rows {
        let k = short.iter().find(|(row, _)| *row == i).map_or(1.0, |(_, k)| *k);
        cr.rectangle(x, y + i as f64 * 2.15, w * k, 1.1);
    }
    fill(cr, INK);
}

fn cursor(cr: &Context, x: f64, y: f64) {
    cr.new_path();
    for (i, (dx, dy)) in [(0.0, 0.0), (0.0, 7.2), (1.7, 5.7), (2.9, 8.3), (4.1, 7.8), (3.0, 5.3), (5.2, 5.2)].into_iter().enumerate() {
        if i == 0 {
            cr.move_to(x + dx, y + dy);
        } else {
            cr.line_to(x + dx, y + dy);
        }
    }
    cr.close_path();
    cr.set_source_rgb(0.05, 0.05, 0.06);
    let _ = cr.fill_preserve();
    stroke(cr, WHITE, 0.6);
}

fn wallpaper(cr: &Context) {
    cr.rectangle(0.0, 0.0, CARD_W, CARD_H);
    fill_shaded(cr, 0.0, CARD_H, 0x2F87CF, 0x63B0F2);
}

fn menu_bar(cr: &Context, alpha: f64) {
    if alpha <= 0.0 {
        return;
    }
    let color = WHITE.with_alpha(0.42 * alpha);
    let items = [(1.8, 3.0), (6.6, 6.4), (14.6, 11.8), (27.8, 8.6), (38.2, 5.2), (45.0, 6.4), (53.0, 8.6), (63.2, 5.4), (70.2, 6.4)];
    let status = [(193.4, 3.0), (197.8, 3.0), (202.0, 3.0), (206.4, 3.0), (210.4, 12.8)];
    for (x, w) in items.into_iter().chain(status) {
        block(cr, x, 1.6, w, 3.0, 1.5, color);
    }
}

fn dock(cr: &Context) {
    block(cr, 46.4, 125.4, 132.0, 13.6, 3.0, WHITE.with_alpha(0.4));
    let icons = [
        (0x2EA0FF, 0x1F73F5),
        (0xFFB01F, 0xF79A0C),
        (0xF9597A, 0xF53A4E),
        (0x2FC558, 0x25AE3E),
        (0xFFD21A, 0xF7BE05),
        (0xFFFFFF, 0xEFEFEF),
        (0x5FCBFB, 0x47B2EE),
        (0x9486F8, 0x6A62DC),
        (0x7A7A7C, 0x4B4B4D),
        (0x2FC558, 0x25AE3E),
        (0xB7B7B9, 0x919193),
    ];
    for (i, (top, bottom)) in icons.into_iter().enumerate() {
        let x = 48.0 + i as f64 * 11.6 + if i >= 8 { 2.6 } else { 0.0 };
        shape::squircle(cr, x, 127.3, 9.8, 9.8, 2.2);
        fill_shaded(cr, 127.3, 9.8, top, bottom);
    }
    cr.rectangle(141.6, 128.6, 0.7, 7.2);
    fill(cr, INK.with_alpha(0.7));
}

fn shadow(cr: &Context, (x, y, w, h): (f64, f64, f64, f64)) {
    for i in (1..=4).rev() {
        let grow = i as f64 * 1.1;
        block(cr, x - grow, y - grow + 1.2, w + grow * 2.0, h + grow * 2.0, 2.0 + grow, Rgba::new(0.0, 0.10, 0.25, 0.035));
    }
}

/// Ventana sin contenido, con su barra blanca.
fn plain_window(cr: &Context, frame: (f64, f64, f64, f64)) {
    let (x, y, w, h) = frame;
    shadow(cr, frame);
    block(cr, x, y, w, h, 1.6, Rgba::hex(0xA9CBED));
    cr.rectangle(x, y, w, 5.0_f64.min(h));
    fill(cr, WHITE);
}

/// Ventana del escritorio con lo que dibuje `content`, recortado a ella.
fn window(cr: &Context, toolbar: bool, content: impl FnOnce(&Context)) {
    let (x, y, w, h) = WINDOW;
    shadow(cr, WINDOW);
    cr.save().ok();
    shape::squircle(cr, x, y, w, h, 2.0);
    cr.clip();
    cr.rectangle(x, y, w, h);
    fill_shaded(cr, y, h, 0x97C1E8, 0xA6D1F2);
    content(cr);
    if toolbar {
        toolbar_strip(cr, x, y, w, 12.7);
    } else {
        cr.rectangle(x, y, w, 5.2);
        fill(cr, WHITE);
    }
    cr.restore().ok();
}

fn toolbar_strip(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    cr.rectangle(x, y, w, h);
    fill(cr, Rgba::hex(0xCFE3F5));
    let button = h * 0.5;
    for i in 0..4 {
        block(cr, x + 3.2 + i as f64 * 9.6 * h / 12.7, y + h * 0.25, button, button, 1.4, Rgba::hex(0x8FBDE2));
    }
    block(cr, x + 42.0 * h / 12.7, y + h * 0.17, w - 53.0 * h / 12.7, h * 0.66, 1.8, Rgba::hex(0x8FBDE2));
}

/// Tarjeta blanca con una de las tres figuras.
fn figure(cr: &Context, x: f64, y: f64, which: usize) {
    block(cr, x, y, 31.0, 31.0, 1.4, WHITE.with_alpha(0.82));
    match which {
        0 => ball(cr, x + 15.5, y + 15.5, 10.2, 0x9484F7, 0x5A57D2),
        1 => box_shape(cr, x + 6.4, y + 6.4, 18.2, 0x62CDFC, 0x48B1ED),
        _ => triangle(cr, x + 4.4, y + 5.0, 22.2, 20.4, 0xFA7A62, 0xF4502F),
    }
}

/// Artículo con dos columnas y tres figuras. `y` es la altura del titular.
fn article(cr: &Context, y: f64) {
    let x = 62.4;
    block(cr, x, y, 76.0, 3.3, 1.6, INK);
    block(cr, x, y + 5.4, 62.0, 3.3, 1.6, INK);
    for top in [12.8, 77.0] {
        paragraph(cr, x, y + top, 49.2, 10, &[(6, 0.76)]);
        paragraph(cr, x + 54.6, y + top, 49.2, 10, &[(2, 0.3), (7, 0.76)]);
    }
    for i in 0..3 {
        figure(cr, x + i as f64 * 36.3, y + 39.6, i);
    }
}

/// Lo que hay debajo del artículo al desplazarse: figuras con su texto al lado.
fn article_rest(cr: &Context, y: f64) {
    let text = |x: f64, y: f64| {
        paragraph(cr, x, y, 67.4, 2, &[(1, 0.73)]);
        paragraph(cr, x, y + 7.0, 67.4, 5, &[(2, 0.67), (4, 0.62)]);
    };
    figure(cr, 62.4, y, 0);
    text(98.7, y + 7.4);
    figure(cr, 135.0, y + 31.0, 1);
    text(62.4, y + 37.6);
    figure(cr, 62.4, y + 62.0, 2);
    text(98.7, y + 67.4);
}

/// Imagen con círculo, cuadrado y triángulo, con su esquina superior izquierda en `(0, 0)`.
fn picture(cr: &Context) {
    cr.rectangle(0.0, 0.0, 101.5, 54.5);
    fill(cr, Rgba::hex(0xDDEDF8));
    box_shape(cr, 38.6, 5.2, 29.8, 0x2ECB5A, 0x23A93B);
    ball(cr, 35.4, 33.0, 17.2, 0x29A2FB, 0x1D6BF6);
    triangle(cr, 52.0, 18.4, 35.4, 29.6, 0xFFB90B, 0xF89604);
}

const PICTURE: (f64, f64) = (62.4, 23.7);

/// Página con la imagen, su pie y tres columnas. `y` baja todo.
fn picture_page(cr: &Context, y: f64, scale: f64, angle: f64) {
    block(cr, 83.6, y + 82.4, 58.8, 2.8, 1.4, INK);
    for (i, short) in [(6, 0.77), (2, 0.3), (9, 0.48)].into_iter().enumerate() {
        paragraph(cr, 62.4 + i as f64 * 36.3, y + 90.0, 28.8, 10, &[short]);
    }
    cr.save().ok();
    cr.translate(PICTURE.0 + 50.75, y + PICTURE.1 + 27.25);
    cr.rotate(angle);
    cr.scale(scale, scale);
    cr.translate(-50.75, -27.25);
    picture(cr);
    cr.restore().ok();
}

/// Aplicación con miniaturas a la izquierda y un lienzo, en un marco de `w` × `h`.
fn slides(cr: &Context, w: f64, h: f64, top: f64, side: f64, second: bool) {
    cr.rectangle(0.0, 0.0, side, h);
    fill(cr, Rgba::hex(0x68AAE3).with_alpha(0.75));
    let thumb = 20.4;
    for i in 0..4 {
        let (x, y) = ((side - thumb) / 2.0, top + i as f64 * 25.7);
        cr.rectangle(x, y, thumb, thumb);
        fill(cr, WHITE);
        if (i == 1) == second && i < 2 {
            cr.rectangle(x + 0.4, y + 0.4, thumb - 0.8, thumb - 0.8);
            stroke(cr, Rgba::hex(0x1F74F2), 0.9);
        }
    }
    let size = h - top - 8.0;
    let (x, y) = (side + (w - side - size) / 2.0 - 0.5, top + 1.5);
    block(cr, x, y, size, size, 1.6, Rgba::hex(0xDCECF9));
    if second {
        ball(cr, x + size * 0.40, y + size * 0.585, size * 0.26, 0x9484F7, 0x5A57D2);
        ball(cr, x + size * 0.61, y + size * 0.39, size * 0.26, 0xF85C80, 0xF5364B);
    } else {
        ball(cr, x + size / 2.0, y + size / 2.0, size * 0.3, 0x29A2FB, 0x1D6BF6);
    }
}

/// Globo translúcido que crece desde su esquina superior izquierda. `k` va de 0 a 1.
fn bubble(cr: &Context, x: f64, y: f64, w: f64, h: f64, k: f64, lines: &[(f64, f64, f64, f64)]) {
    if k <= 0.0 {
        return;
    }
    cr.save().ok();
    cr.translate(x, y);
    let scale = mix(0.82, 1.0, k);
    cr.scale(scale, scale);
    cr.push_group();
    shadow(cr, (0.0, 0.0, w, h));
    block(cr, 0.0, 0.0, w, h, 2.4, Rgba::hex(0xE4ECF3).with_alpha(0.94));
    for (lx, ly, lw, lh) in lines {
        block(cr, *lx, *ly, *lw, *lh, lh / 2.0, Rgba::new(0.35, 0.38, 0.42, 0.45));
    }
    let _ = cr.pop_group_to_source();
    let _ = cr.paint_with_alpha(k);
    cr.restore().ok();
}

/// Dónde quedan las ventanas en Mission Control.
const SPREAD: [(f64, f64, f64, f64); 5] = [
    (94.5, 73.0, 58.0, 44.0),
    (28.0, 76.0, 47.0, 37.5),
    (160.0, 38.5, 58.0, 54.0),
    (98.8, 17.0, 49.0, 33.0),
    (16.0, 19.0, 70.7, 47.0),
];
const FRONT: (f64, f64, f64, f64) = (45.5, 18.0, 134.5, 90.5);

fn between(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64), k: f64) -> (f64, f64, f64, f64) {
    (mix(a.0, b.0, k), mix(a.1, b.1, k), mix(a.2, b.2, k), mix(a.3, b.3, k))
}

/// El hueco que ocupa detrás de la ventana delantera la que luego acaba en `target`.
fn behind_front(target: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    let (cx, cy) = (FRONT.0 + FRONT.2 / 2.0, FRONT.1 + FRONT.3 / 2.0);
    let (w, h) = (target.2 * 1.15, target.3 * 1.15);
    (cx - w / 2.0, cy - h / 2.0, w, h)
}

/// Lo que se ve en la pantalla con un gesto del ratón es lo mismo que con el suyo del trackpad.
fn shown(demo: Demo, t: f64) -> (Demo, f64) {
    match demo {
        Demo::MouseScroll(natural) => (Demo::Scroll(natural), 0.0),
        Demo::MouseSecondary { .. } => (Demo::Secondary(Corner::TwoFingers), 0.0),
        Demo::MousePages(1) => (Demo::Pages(1), travel(t)),
        // Con dos dedos la página no los sigue: cambia de golpe.
        Demo::MousePages(count) => (Demo::Pages(count), if (2.1..5.1).contains(&t) { 1.0 } else { 0.0 }),
        Demo::MouseSpaces => (Demo::Spaces(2), 1.0 - travel(t)),
        Demo::MouseMissionControl => (Demo::MissionControl(2), tapped(t)),
        _ => (demo, travel(t)),
    }
}

fn screen(cr: &Context, demo: Demo, t: f64) {
    let (demo, go) = shown(demo, t);
    if let Demo::Spaces(_) = demo {
        // Dos aplicaciones a pantalla completa, separadas por la franja negra.
        let step = CARD_W + 6.0;
        cr.set_source_rgb(0.0, 0.0, 0.0);
        let _ = cr.paint();
        for (x, page) in [(go * step, 0), ((go - 1.0) * step, 1)] {
            cr.save().ok();
            cr.translate(x, 0.0);
            cr.rectangle(0.0, 0.0, CARD_W, CARD_H);
            cr.clip();
            cr.rectangle(0.0, 0.0, CARD_W, CARD_H);
            fill_shaded(cr, 0.0, CARD_H, 0x86B8E1, 0xA3D0F5);
            if page == 0 {
                slides(cr, CARD_W, CARD_H, 7.5, 31.0, true);
            } else {
                for margin in [0.0, CARD_W - 42.0] {
                    cr.rectangle(margin, 0.0, 42.0, CARD_H);
                    fill_shaded(cr, 0.0, CARD_H, 0x5CA2DD, 0x7DBCF2);
                }
                picture_page(cr, 0.0, 1.0, 0.0);
                paragraph(cr, 62.4, 111.5, 28.8, 10, &[(8, 0.6)]);
                paragraph(cr, 98.7, 111.5, 28.8, 10, &[(5, 0.8)]);
                paragraph(cr, 135.0, 111.5, 28.8, 10, &[(3, 0.9)]);
                toolbar_strip(cr, 0.0, 0.0, CARD_W, 12.7);
            }
            cr.restore().ok();
        }
        return;
    }

    wallpaper(cr);
    match demo {
        Demo::ForceClick | Demo::LookUpTap => {
            let shown = if demo == Demo::ForceClick { 2.1 } else { 0.8 };
            window(cr, false, |cr| {
                article(cr, 24.4);
                cr.rectangle(128.6, 47.8, 17.4, 1.7);
                fill(cr, Rgba::hex(0xD6B94A).with_alpha(ramp(t, shown - 0.8, shown - 0.3)));
            });
            let lines = [
                (2.0, 3.2, 20.0, 2.4),
                (2.0, 8.4, 20.0, 1.5),
                (23.4, 8.4, 49.0, 1.5),
                (7.4, 11.8, 65.0, 1.5),
                (7.4, 15.0, 65.0, 1.5),
                (7.4, 18.2, 46.0, 1.5),
                (2.0, 24.6, 29.0, 2.4),
                (2.0, 29.9, 12.6, 1.5),
                (16.0, 29.9, 56.4, 1.5),
                (7.4, 33.1, 65.0, 1.5),
                (7.4, 36.3, 33.0, 1.5),
                (2.0, 45.3, 12.6, 1.5),
                (21.2, 45.3, 12.6, 1.5),
                (40.4, 45.3, 12.6, 1.5),
                (59.8, 45.3, 12.6, 1.5),
            ];
            bubble(cr, 143.4, 54.6, 75.7, 49.3, ramp(t, shown, shown + 0.3), &lines);
            cursor(cr, 137.4, 48.4);
        }
        Demo::Secondary(_) => {
            window(cr, false, |cr| picture_page(cr, 0.0, 1.0, 0.0));
            let lines: Vec<_> = [20.0, 12.6, 20.0, 14.8, 8.4, 14.8, 20.0, 19.0].into_iter().enumerate().map(|(i, w)| (2.2, 2.4 + i as f64 * 4.25, w, 1.5)).collect();
            bubble(cr, 136.2, 49.2, 24.6, 36.6, ramp(t, 0.55, 0.62), &lines);
            cursor(cr, 130.0, 48.0);
        }
        Demo::Tap => {
            window(cr, false, |cr| {
                cr.translate(WINDOW.0, WINDOW.1);
                slides(cr, WINDOW.2, WINDOW.3, 11.0, 31.0, t >= 1.6);
            });
            cursor(cr, 46.8, 59.0);
        }
        Demo::Scroll(natural) => window(cr, true, |cr| {
            // Sin desplazamiento natural la página va al revés que los dedos.
            let go = if natural { scroll_travel(t) } else { 1.0 - scroll_travel(t) };
            let y = 34.0 - 109.0 * go;
            article(cr, y);
            article_rest(cr, y + 104.0);
        }),
        Demo::Zoom => window(cr, false, |cr| picture_page(cr, 0.0, mix(1.0, 1.75, go), 0.0)),
        Demo::SmartZoom => {
            let near = ramp(t, 1.15, 1.6) - ramp(t, 3.55, 4.0);
            window(cr, false, |cr| picture_page(cr, 7.0 * near, mix(1.0, 1.6, near), 0.0));
        }
        Demo::MouseSmartZoom => {
            let near = tapped(t);
            // El cuadrado del centro, que acaba en medio de la ventana.
            let (cx, cy) = (114.2, 79.5);
            window(cr, false, |cr| {
                cr.translate(cx, mix(cy, 64.0, near));
                cr.scale(mix(1.0, 2.39, near), mix(1.0, 2.39, near));
                cr.translate(-cx, -cy);
                article(cr, 24.4);
            });
            cursor(cr, 124.5, 93.0);
        }
        Demo::Rotate => window(cr, false, |cr| picture_page(cr, 0.0, 1.0, go * FRAC_PI_2)),
        Demo::Pages(_) => window(cr, true, |cr| {
            let (x, y, w, h) = WINDOW;
            cr.save().ok();
            cr.translate(-0.25 * w * (1.0 - go), 0.0);
            article(cr, 34.0);
            cr.restore().ok();
            let edge = x + w * go;
            let shade = LinearGradient::new(edge - 9.0, 0.0, edge, 0.0);
            shade.add_color_stop_rgba(0.0, 0.0, 0.15, 0.35, 0.0);
            shade.add_color_stop_rgba(1.0, 0.0, 0.15, 0.35, 0.35 * ramp(go, 0.0, 0.1));
            let _ = cr.set_source(&shade);
            cr.rectangle(edge - 9.0, y, 9.0, h);
            let _ = cr.fill();
            cr.save().ok();
            cr.rectangle(edge, y, w, h);
            cr.clip();
            cr.rectangle(edge, y, w, h);
            fill_shaded(cr, y, h, 0x97C1E8, 0xA6D1F2);
            cr.translate(w * go, 0.0);
            picture_page(cr, 7.0, 1.0, 0.0);
            cr.restore().ok();
        }),
        Demo::MissionControl(_) => {
            for target in &SPREAD[..4] {
                if go > 0.02 {
                    plain_window(cr, between(behind_front(*target), *target, go));
                }
            }
            plain_window(cr, between(FRONT, SPREAD[4], go));
            cr.rectangle(0.0, 0.0, CARD_W, 8.0 * go);
            fill(cr, WHITE.with_alpha(0.5 * go));
        }
        Demo::AppExpose(_) => {
            if go > 0.02 {
                plain_window(cr, between(FRONT, (115.0, 31.0, 102.0, 69.0), go));
            }
            plain_window(cr, between(FRONT, (9.0, 31.0, 102.0, 69.0), go));
        }
        Demo::Notifications => {
            let x = mix(CARD_W + 4.0, CARD_W - 60.0, go);
            for (i, h) in [22.0, 26.0, 26.0].into_iter().enumerate() {
                let y = 10.0 + [0.0, 26.0, 56.0][i];
                shadow(cr, (x, y, 55.0, h));
                block(cr, x, y, 55.0, h, 4.0, Rgba::hex(0xE4EEF7).with_alpha(0.9));
                let (top, bottom) = [(0xF9597A, 0xF53A4E), (0x5FCBFB, 0x47B2EE), (0xFFB01F, 0xF79A0C)][i];
                box_shape(cr, x + 4.0, y + 4.0, 9.0, top, bottom);
                for (row, w) in [34.0, 28.0, 31.0].into_iter().take(if i == 0 { 2 } else { 3 }).enumerate() {
                    block(cr, x + 16.5, y + 5.0 + row as f64 * 5.0, w, 1.8, 0.9, INK.with_alpha(0.55));
                }
            }
        }
        Demo::Apps => {
            let (cx, cy) = (CARD_W / 2.0, 64.0);
            cr.save().ok();
            cr.translate(cx, cy);
            cr.scale(mix(0.8, 1.0, go), mix(0.8, 1.0, go));
            cr.translate(-cx, -cy);
            cr.push_group();
            shadow(cr, (47.0, 16.0, 131.0, 96.0));
            block(cr, 47.0, 16.0, 131.0, 96.0, 8.0, Rgba::hex(0xD3E6F6).with_alpha(0.92));
            block(cr, 54.0, 22.0, 117.0, 6.4, 3.2, WHITE.with_alpha(0.75));
            let colors = [(0x2EA0FF, 0x1F73F5), (0xFFB01F, 0xF79A0C), (0xF9597A, 0xF53A4E), (0x2FC558, 0x25AE3E), (0x9486F8, 0x6A62DC), (0x5FCBFB, 0x47B2EE), (0x7A7A7C, 0x4B4B4D)];
            for i in 0..18 {
                let (top, bottom) = colors[(i * 3 + i / 6) % colors.len()];
                let (x, y) = (56.0 + (i % 6) as f64 * 20.0, 35.0 + (i / 6) as f64 * 25.0);
                shape::squircle(cr, x, y, 13.0, 13.0, 3.2);
                fill_shaded(cr, y, 13.0, top, bottom);
                block(cr, x + 1.5, y + 15.6, 10.0, 1.5, 0.7, INK.with_alpha(0.5));
            }
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(go);
            cr.restore().ok();
        }
        Demo::ShowDesktop => {
            for frame in [(96.0, 40.0, 96.0, 66.0), (30.0, 56.0, 84.0, 56.0), (52.0, 16.0, 104.0, 70.0)] {
                let (x, y, w, h) = frame;
                // Cada una sale por el lado que le queda más cerca y deja asomar un filo.
                let left = x + w / 2.0 < CARD_W / 2.0;
                let gone = (if left { 4.0 - w } else { CARD_W - 4.0 }, y, w, h);
                plain_window(cr, between(frame, gone, go));
            }
        }
        Demo::Spaces(_) | Demo::MouseScroll(_) | Demo::MouseSecondary { .. } | Demo::MousePages(_) | Demo::MouseSpaces | Demo::MouseMissionControl => {}
    }
    let bar = match demo {
        Demo::MissionControl(_) | Demo::AppExpose(_) => 1.0 - ramp(go, 0.0, 0.4),
        _ => 1.0,
    };
    menu_bar(cr, bar);
    dock(cr);
}

/// Silueta del ratón, algo más ancha por el centro, con el logotipo abajo.
fn mouse(cr: &Context, color: Rgba) {
    let (top, bottom) = (-42.0, 45.4);
    cr.new_path();
    cr.move_to(0.0, top);
    for side in [1.0, -1.0] {
        // El segundo lado sube de vuelta.
        let (from, to, step) = if side > 0.0 { (top, bottom, 1.0) } else { (bottom, top, -1.0) };
        cr.curve_to(14.0 * side, from, 20.4 * side, from + 4.0 * step, 21.3 * side, from + 21.0 * step);
        cr.curve_to(22.9 * side, from + 36.0 * step, 22.9 * side, to - 36.0 * step, 21.3 * side, to - 21.0 * step);
        cr.curve_to(20.4 * side, to - 4.0 * step, 14.0 * side, to, 0.0, to);
    }
    cr.close_path();
    stroke(cr, color, 2.0);
    emblem(cr, 0.0, 25.5, 14.0, color);
}

/// El logotipo de Malus DE de un solo color, centrado en `(x, y)`.
fn emblem(cr: &Context, x: f64, y: f64, size: f64, color: Rgba) {
    const PIXELS: i32 = 64;
    thread_local! {
        static LOGO: Option<Pixbuf> = {
            let loader = PixbufLoader::with_type("svg").ok();
            loader.and_then(|loader| {
                loader.set_size(PIXELS, PIXELS);
                loader.write(include_bytes!("../../../data/icons/menu-logo.svg")).ok()?;
                loader.close().ok()?;
                loader.pixbuf()
            })
        };
    }
    LOGO.with(|logo| {
        let Some(logo) = logo else { return };
        cr.save().ok();
        cr.translate(x - size / 2.0, y - size / 2.0);
        cr.scale(size / PIXELS as f64, size / PIXELS as f64);
        cr.push_group();
        cr.set_source_pixbuf(logo, 0.0, 0.0);
        let _ = cr.paint();
        if let Ok(shape) = cr.pop_group() {
            cr.set_source_rgba(color.r, color.g, color.b, color.a);
            let _ = cr.mask(&shape);
        }
        cr.restore().ok();
    });
}

fn draw(area: &DrawingArea, cr: &Context, width: f64, demo: Demo, t: f64) {
    let dark = glass::widget_is_dark(area);
    let ink = |alpha: f64| if dark { WHITE.with_alpha(alpha) } else { Rgba::new(0.0, 0.0, 0.0, alpha) };
    cr.translate(((width - CARD_W * 2.0 - CARD_GAP) / 2.0).max(0.0), 0.0);

    block(cr, 0.0, 0.0, CARD_W, CARD_H, 12.0, ink(if dark { 0.06 } else { 0.038 }));
    cr.save().ok();
    cr.translate(CARD_W / 2.0, CARD_H / 2.0);
    let outline = ink(if dark { 0.38 } else { 0.30 });
    if demo.on_mouse() {
        mouse(cr, outline);
    } else {
        shape::squircle(cr, -47.2, -35.4, 94.4, 70.8, 10.0);
        stroke(cr, outline, 2.0);
    }
    fingers(cr, demo, t, Look::new(paint::theme_accent(area), demo.on_mouse()));
    cr.restore().ok();

    cr.save().ok();
    cr.translate(CARD_W + CARD_GAP, 0.0);
    shape::squircle(cr, 0.0, 0.0, CARD_W, CARD_H, 4.0);
    cr.clip();
    screen(cr, demo, t);
    cr.restore().ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Demo; 22] = [
        Demo::ForceClick,
        Demo::LookUpTap,
        Demo::Secondary(Corner::TwoFingers),
        Demo::Tap,
        Demo::Scroll(true),
        Demo::Zoom,
        Demo::SmartZoom,
        Demo::Rotate,
        Demo::Pages(2),
        Demo::Spaces(4),
        Demo::MissionControl(3),
        Demo::AppExpose(3),
        Demo::Notifications,
        Demo::Apps,
        Demo::ShowDesktop,
        Demo::MouseScroll(true),
        Demo::MouseSecondary { left: true },
        Demo::MouseSmartZoom,
        Demo::MousePages(1),
        Demo::MousePages(2),
        Demo::MouseSpaces,
        Demo::MouseMissionControl,
    ];

    #[test]
    fn a_round_trip_ends_where_it_started_with_the_fingers_lifted() {
        assert_eq!(travel(0.0), 0.0);
        assert_eq!(travel(3.0), 1.0);
        assert_eq!(travel(ROUND_TRIP), 0.0);
        let end = round_trip_touch(ROUND_TRIP);
        assert!(end.alpha.abs() < 1e-9 && end.press.abs() < 1e-9);
    }

    #[test]
    fn every_demo_draws_all_along_without_breaking_cairo() {
        let surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 225, 141).unwrap();
        for demo in ALL {
            assert!(demo.still() < demo.length());
            let cr = Context::new(&surface).unwrap();
            for step in 0..64 {
                let t = demo.length() * step as f64 / 64.0;
                screen(&cr, demo, t);
                fingers(&cr, demo, t, Look::new(Rgba::hex(0x0A84FF), demo.on_mouse()));
            }
            assert!(cr.status().is_ok(), "{demo:?}");
        }
    }

    #[test]
    fn what_two_taps_do_two_more_undo() {
        assert_eq!((tapped(0.5), tapped(2.2), tapped(TAP_TAP)), (0.0, 1.0, 0.0));
        assert!(tap_tap_touch(TAP_TAP).alpha.abs() < 1e-9);
    }

    #[test]
    fn hands_have_the_right_number_of_fingers() {
        for count in 1..=4 {
            assert_eq!(hand(count).len(), count as usize);
        }
    }
}
