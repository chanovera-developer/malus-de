//! Dibujos del panel Aspecto, propios de Malus DE y vectoriales: las miniaturas de Claro, Obscuro y
//! Automático (un escritorio en pequeño) y los iconos de muestra del estilo de iconos y widgets (la
//! flor del manzano, *Malus*).

use gtk4::cairo::{Context, LinearGradient, RadialGradient};
use malus_de_ui::shape;
use std::f64::consts::TAU;

type Rgb = (f64, f64, f64);

/// Lo que ocupan el anillo de selección y su separación alrededor de una miniatura o un icono.
pub const RING: f64 = 4.0;

const fn hex(rgb: u32) -> Rgb {
    (((rgb >> 16) & 0xff) as f64 / 255.0, ((rgb >> 8) & 0xff) as f64 / 255.0, (rgb & 0xff) as f64 / 255.0)
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

fn fill(cr: &Context, (r, g, b): Rgb, a: f64) {
    cr.set_source_rgba(r, g, b, a);
    let _ = cr.fill();
}

/// Degradado vertical de `top` a `bottom` entre `y0` e `y1`.
fn fade(y0: f64, y1: f64, top: (Rgb, f64), bottom: (Rgb, f64)) -> LinearGradient {
    let g = LinearGradient::new(0.0, y0, 0.0, y1);
    g.add_color_stop_rgba(0.0, top.0 .0, top.0 .1, top.0 .2, top.1);
    g.add_color_stop_rgba(1.0, bottom.0 .0, bottom.0 .1, bottom.0 .2, bottom.1);
    g
}

/// Anillo de acento alrededor de `w` × `h`, separado por un filo claro. Va por fuera: la miniatura no
/// cambia de tamaño al elegirla.
fn selection_ring(cr: &Context, w: f64, h: f64, radius: f64, accent: Rgb) {
    cr.set_line_width(1.5);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    shape::squircle(cr, -0.75, -0.75, w + 1.5, h + 1.5, radius + 0.75);
    let _ = cr.stroke();
    let gap = 2.75;
    cr.set_line_width(2.5);
    cr.set_source_rgb(accent.0, accent.1, accent.2);
    shape::squircle(cr, -gap, -gap, w + 2.0 * gap, h + 2.0 * gap, radius + gap);
    let _ = cr.stroke();
}

/// Aspecto que muestra una miniatura.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
    /// Mitad clara y mitad oscura.
    Auto,
}

/// Miniatura de un aspecto en un área de `w` × `h` (con sitio para el anillo).
pub fn mode_thumbnail(cr: &Context, w: f64, h: f64, mode: Mode, selected: bool, accent: Rgb) {
    const RADIUS: f64 = 13.0;
    let (iw, ih) = (w - 2.0 * RING, h - 2.0 * RING);
    if iw < 8.0 || ih < 8.0 {
        return;
    }
    let _ = cr.save();
    cr.translate(RING, RING);
    let _ = cr.save();
    shape::squircle(cr, 0.0, 0.0, iw, ih, RADIUS);
    cr.clip();
    if mode == Mode::Auto {
        // La misma escena empieza en cada mitad, para que las dos enseñen menú y ventana.
        let half = iw / 2.0;
        for (x, dark) in [(0.0, false), (half, true)] {
            let _ = cr.save();
            cr.rectangle(x, 0.0, half, ih);
            cr.clip();
            cr.translate(x, 0.0);
            desktop(cr, iw, ih, dark, accent);
            let _ = cr.restore();
        }
    } else {
        desktop(cr, iw, ih, mode == Mode::Dark, accent);
    }
    let _ = cr.restore();
    if selected {
        selection_ring(cr, iw, ih, RADIUS, accent);
    } else {
        shape::squircle(cr, 0.5, 0.5, iw - 1.0, ih - 1.0, RADIUS - 0.5);
        cr.set_source_rgba(0.5, 0.5, 0.54, 0.30);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

/// Un escritorio en pequeño: lomas al amanecer o de noche, la barra con un menú abierto y la esquina
/// de una ventana.
fn desktop(cr: &Context, w: f64, h: f64, dark: bool, accent: Rgb) {
    let (sky, far, near) = if dark {
        ((hex(0x141B33), hex(0x35406E)), hex(0x27345C), hex(0x18223F))
    } else {
        ((hex(0x8FC6E8), hex(0xF6DCC8)), hex(0x9CC9A9), hex(0x5FA58A))
    };
    let _ = cr.set_source(fade(0.0, h * 0.75, (sky.0, 1.0), (sky.1, 1.0)));
    let _ = cr.paint();
    // El sol o la luna, asomando tras la loma del fondo.
    cr.arc(w * 0.80, h * 0.36, h * 0.12, 0.0, TAU);
    if dark {
        fill(cr, hex(0xE9ECF8), 0.92);
    } else {
        fill(cr, hex(0xFFF3D6), 0.95);
    }
    for (color, crest, dip) in [(far, 0.46, 0.66), (near, 0.62, 0.80)] {
        cr.move_to(0.0, h * dip);
        cr.curve_to(w * 0.28, h * crest, w * 0.42, h * crest, w * 0.62, h * dip);
        cr.curve_to(w * 0.76, h * (dip + 0.10), w * 0.90, h * crest, w, h * (crest + 0.06));
        cr.line_to(w, h);
        cr.line_to(0.0, h);
        cr.close_path();
        fill(cr, color, 1.0);
    }

    // Barra de menús con el pétalo del logo.
    cr.rectangle(0.0, 0.0, w, h * 0.12);
    fill(cr, if dark { (0.0, 0.0, 0.0) } else { (1.0, 1.0, 1.0) }, if dark { 0.30 } else { 0.38 });
    let (lx, ly, l) = (h * 0.13, h * 0.06, h * 0.034);
    cr.move_to(lx + l, ly - l * 1.3);
    cr.curve_to(lx + l * 1.2, ly + l, lx - l * 0.2, ly + l * 1.6, lx - l, ly + l * 0.6);
    cr.curve_to(lx - l * 1.4, ly - l * 0.6, lx - l * 0.2, ly - l * 1.2, lx + l, ly - l * 1.3);
    fill(cr, (1.0, 1.0, 1.0), 0.95);

    // Menú con una opción resaltada.
    let (mx, my, mw, mh) = (h * 0.08, h * 0.17, w * 0.50, h * 0.30);
    shape::squircle(cr, mx, my, mw, mh, 3.5);
    fill(cr, if dark { hex(0x1D2338) } else { (1.0, 1.0, 1.0) }, if dark { 0.86 } else { 0.72 });
    shape::squircle(cr, mx + 2.0, my + 2.0, mw - 4.0, h * 0.11, 1.8);
    fill(cr, accent, 1.0);
    shape::squircle(cr, mx + 4.0, my + mh - h * 0.095, mw * 0.52, 1.6, 0.8);
    fill(cr, if dark { (1.0, 1.0, 1.0) } else { (0.0, 0.0, 0.0) }, 0.26);

    // Esquina de una ventana, con su semáforo.
    let (wx, wy) = (w * 0.24, h * 0.56);
    shape::squircle(cr, wx - 0.5, wy - 0.5, w, h, 6.5);
    fill(cr, (0.0, 0.0, 0.0), if dark { 0.45 } else { 0.16 });
    shape::squircle(cr, wx, wy, w, h, 6.0);
    fill(cr, if dark { hex(0x1E1F24) } else { hex(0xFBFBFC) }, 1.0);
    for (i, light) in [hex(0xFF5F57), hex(0xFEBC2E), hex(0x28C840)].into_iter().enumerate() {
        cr.arc(wx + h * 0.20 + i as f64 * h * 0.19, wy + h * 0.21, h * 0.062, 0.0, TAU);
        fill(cr, light, 1.0);
    }
}

/// Colores del icono de muestra: fondo, pétalos (punta y base), centro y hoja.
struct Palette {
    ground: [(Rgb, f64); 2],
    petal: [(Rgb, f64); 2],
    heart: (Rgb, f64),
    leaf: (Rgb, f64),
}

impl Palette {
    /// `style`: 0 predeterminado, 1 obscuro, 2 transparente, 3 teñido con `accent`.
    fn of(style: usize, accent: Rgb) -> Self {
        let white = (1.0, 1.0, 1.0);
        match style {
            0 => Self {
                ground: [(hex(0x5CC7B2), 1.0), (hex(0x1F8A86), 1.0)],
                petal: [(hex(0xFFFFFF), 1.0), (hex(0xF7B6C8), 1.0)],
                heart: (hex(0xF6C445), 1.0),
                leaf: (hex(0xBFE8A8), 1.0),
            },
            1 => Self {
                ground: [(hex(0x2C2E35), 1.0), (hex(0x0E0F12), 1.0)],
                petal: [(hex(0xFBE3EA), 1.0), (hex(0xDE7F9C), 1.0)],
                heart: (hex(0xF6C445), 1.0),
                leaf: (hex(0x5DB59F), 1.0),
            },
            2 => Self {
                ground: [(hex(0x9A9DA6), 0.72), (hex(0x6E717A), 0.72)],
                petal: [(white, 0.96), (white, 0.58)],
                heart: (white, 0.98),
                leaf: (white, 0.42),
            },
            _ => Self {
                ground: [(mix(accent, white, 0.12), 1.0), (mix(accent, (0.0, 0.0, 0.0), 0.16), 1.0)],
                petal: [(mix(accent, white, 0.88), 1.0), (mix(accent, white, 0.48), 1.0)],
                heart: (mix(accent, (0.0, 0.0, 0.0), 0.06), 1.0),
                leaf: (mix(accent, white, 0.34), 1.0),
            },
        }
    }
}

/// Icono de muestra de un estilo de iconos y widgets en un área de `w` × `h` (con sitio para el anillo).
pub fn icon_style_tile(cr: &Context, w: f64, h: f64, style: usize, selected: bool, accent: Rgb) {
    let side = w.min(h) - 2.0 * RING;
    if side < 8.0 {
        return;
    }
    let radius = side * 22.0 / 48.0; // la proporción de los iconos del Dock
    let palette = Palette::of(style, accent);
    let _ = cr.save();
    cr.translate((w - side) / 2.0, (h - side) / 2.0);
    let _ = cr.save();
    shape::squircle(cr, 0.0, 0.0, side, side, radius);
    cr.clip();
    let _ = cr.set_source(fade(0.0, side, palette.ground[0], palette.ground[1]));
    let _ = cr.paint();
    blossom(cr, side, &palette);
    let _ = cr.restore();

    // Filo de luz, más vivo arriba.
    shape::squircle(cr, 0.5, 0.5, side - 1.0, side - 1.0, radius - 0.5);
    let _ = cr.set_source(fade(0.0, side, ((1.0, 1.0, 1.0), 0.45), ((1.0, 1.0, 1.0), 0.10)));
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    if selected {
        selection_ring(cr, side, side, radius, accent);
    }
    let _ = cr.restore();
}

/// La flor del manzano, de cinco pétalos, con una hoja detrás, en un cuadro de lado `s`.
fn blossom(cr: &Context, s: f64, palette: &Palette) {
    let ((lr, lg, lb), la) = palette.leaf;
    let _ = cr.save();
    cr.translate(s * 0.50, s * 0.52);

    // La hoja asoma abajo a la derecha, entre dos pétalos.
    let _ = cr.save();
    cr.rotate(TAU * 0.125);
    cr.move_to(s * 0.14, 0.0);
    cr.curve_to(s * 0.24, -s * 0.15, s * 0.38, -s * 0.11, s * 0.47, 0.0);
    cr.curve_to(s * 0.38, s * 0.11, s * 0.24, s * 0.15, s * 0.14, 0.0);
    cr.set_source_rgba(lr, lg, lb, la);
    let _ = cr.fill();
    let _ = cr.restore();

    let length = s * 0.335;
    for i in 0..5 {
        let _ = cr.save();
        cr.rotate(TAU * (i as f64 / 5.0 - 0.25));
        let half = s * 0.150;
        cr.move_to(s * 0.02, 0.0);
        cr.curve_to(length * 0.30, -half * 1.05, length * 0.80, -half * 1.35, length * 0.99, -half * 0.42);
        // La muesca de la punta.
        cr.curve_to(length * 1.02, -half * 0.18, length * 0.96, -half * 0.05, length * 0.94, 0.0);
        cr.curve_to(length * 0.96, half * 0.05, length * 1.02, half * 0.18, length * 0.99, half * 0.42);
        cr.curve_to(length * 0.80, half * 1.35, length * 0.30, half * 1.05, s * 0.02, 0.0);
        cr.close_path();
        let g = RadialGradient::new(0.0, 0.0, s * 0.04, 0.0, 0.0, length);
        let [((tr, tg, tb), ta), ((br, bg, bb), ba)] = palette.petal;
        g.add_color_stop_rgba(0.0, br, bg, bb, ba);
        g.add_color_stop_rgba(0.75, tr, tg, tb, ta);
        let _ = cr.set_source(&g);
        let _ = cr.fill();
        let _ = cr.restore();
    }

    // El centro, con sus estambres.
    let ((hr, hg, hb), ha) = palette.heart;
    cr.set_source_rgba(hr, hg, hb, ha);
    cr.arc(0.0, 0.0, s * 0.062, 0.0, TAU);
    let _ = cr.fill();
    for i in 0..10 {
        let angle = TAU * (i as f64 + 0.5) / 10.0;
        let at = s * if i % 2 == 0 { 0.115 } else { 0.095 };
        cr.arc(at * angle.cos(), at * angle.sin(), s * 0.017, 0.0, TAU);
        let _ = cr.fill();
    }
    let _ = cr.restore();
}

/// Icono de un extremo del rango de Liquid Glass: dos hojas superpuestas, en contorno (más cristal) o
/// rellenas (más opaco).
pub fn glass_amount_icon(cr: &Context, w: f64, h: f64, fg: Rgb, solid: bool) {
    let (sw, sh) = (w * 0.70, h * 0.70);
    let (bx, by) = (w - sw - 0.75, h - sh - 0.75);
    cr.set_line_width(1.1);
    let ink = |cr: &Context| cr.set_source_rgba(fg.0, fg.1, fg.2, 0.62);
    if solid {
        ink(cr);
        shape::squircle(cr, 0.75, 0.75, sw, sh, 2.5);
        let _ = cr.fill();
        // La de delante recorta la de detrás con una separación.
        cr.set_operator(gtk4::cairo::Operator::Clear);
        shape::squircle(cr, bx - 1.0, by - 1.0, sw + 2.0, sh + 2.0, 4.0);
        let _ = cr.fill();
        cr.set_operator(gtk4::cairo::Operator::Over);
        ink(cr);
        shape::squircle(cr, bx, by, sw, sh, 3.4);
        let _ = cr.fill();
    } else {
        ink(cr);
        shape::squircle(cr, 0.75, 0.75, sw, sh, 2.5);
        let _ = cr.stroke();
        shape::squircle(cr, bx, by, sw, sh, 3.4);
        let _ = cr.stroke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::cairo::{Format, ImageSurface};

    fn drawn(w: i32, h: i32, draw: impl FnOnce(&Context)) -> Vec<u8> {
        let mut surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            draw(&cr);
        }
        let data = surface.data().unwrap().to_vec();
        data
    }

    const BLUE: Rgb = (0.0, 0.48, 1.0);
    const PINK: Rgb = (0.96, 0.31, 0.62);

    #[test]
    fn every_mode_and_style_is_different() {
        let modes = [Mode::Light, Mode::Dark, Mode::Auto].map(|m| drawn(76, 52, |cr| mode_thumbnail(cr, 76.0, 52.0, m, false, BLUE)));
        assert!(modes[0] != modes[1] && modes[1] != modes[2] && modes[0] != modes[2]);
        let styles = [0, 1, 2, 3].map(|s| drawn(40, 40, |cr| icon_style_tile(cr, 40.0, 40.0, s, false, BLUE)));
        for a in 0..4 {
            for b in a + 1..4 {
                assert!(styles[a] != styles[b], "{a} y {b}");
            }
        }
    }

    /// Solo «Teñido» sigue el color de énfasis.
    #[test]
    fn only_the_tinted_style_follows_the_accent() {
        for style in 0..4 {
            let of = |accent| drawn(40, 40, |cr| icon_style_tile(cr, 40.0, 40.0, style, false, accent));
            assert_eq!(of(BLUE) != of(PINK), style == 3, "estilo {style}");
        }
    }

    #[test]
    fn automatic_is_light_on_the_left_and_dark_on_the_right() {
        let data = drawn(76, 52, |cr| mode_thumbnail(cr, 76.0, 52.0, Mode::Auto, false, BLUE));
        // Dentro de la ventana de cada mitad, abajo.
        let luma = |x: usize| data[(44 * 76 + x) * 4..][..3].iter().map(|b| u32::from(*b)).sum::<u32>();
        assert!(luma(34) > 600, "{}", luma(34));
        assert!(luma(68) < 200, "{}", luma(68));
    }
}
