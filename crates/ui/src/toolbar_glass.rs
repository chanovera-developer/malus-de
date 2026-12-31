//! Cristal de las cápsulas de las barras de herramientas. La óptica es la de las tarjetas del Centro de
//! Control (`TILE_FRAG_SRC` del compositor), con esmerilado y lente en el borde; los colores, la línea y
//! la sombra están medidos en el Finder de macOS Tahoe, con la ventana activa y en segundo plano. Lleva
//! el mismo velo que la barra ([`Shape::veil`]) y algo más ([`BODY_VEIL`]), para que destaque de ella.
//!
//! Las apps dibujan sin GPU, así que aquí se calcula por píxel. Todo lo que depende solo de la forma se
//! guarda en un [`Mold`]; en cada fotograma solo se difumina y se deforma lo que hay detrás.

use std::cell::{Cell, RefCell};

use gtk4::prelude::*;
use gtk4::{cairo, gdk, glib, graphene, gsk};

/// Lo que sobresale la sombra (y lo que lee el esmerilado) alrededor de la cápsula, en puntos.
pub const MARGIN: f32 = 16.0;

/// Exponente del squircle: el de las esquinas de la ventana.
const EXPONENT: f32 = 4.2;
/// Esmerilado del fondo: desviación típica, en puntos.
const FROST_SIGMA: f32 = 2.3;
/// Luminancia mínima del cristal claro y máxima del oscuro, para que los iconos se lean con cualquier
/// cosa detrás.
const LIGHT_FLOOR: f32 = 0.55;
const DARK_CEIL: f32 = 0.48;
/// Parte de lo que deja ver el velo de la barra que la cápsula tapa además, con el mismo color.
const BODY_VEIL: f32 = 0.30;
/// Lo que se distingue el cuerpo de la barra: en claro la oscurece y en oscuro la aclara.
const BODY_LIGHT: f32 = 0.95;
const BODY_DARK: f32 = 0.10;
/// Lo mismo con la ventana en segundo plano, y el color del cuerpo si no se conoce el fondo.
const IDLE_BODY_LIGHT: f32 = 0.93;
const IDLE_BODY_DARK: f32 = 0.094;
const IDLE_LIGHT: f32 = 0.930;
const IDLE_DARK: f32 = 0.208;
/// Opacidad del cuerpo oscuro si no se conoce el fondo.
const DARK_VEIL: f32 = 0.135;
/// Opacidad de las cápsulas sobre una barra lateral translúcida (sin `FrostedHeaderOverlay`).
const SIDEBAR_LIGHT_VEIL: f32 = 0.26;
const SIDEBAR_IDLE_LIGHT_VEIL: f32 = 0.18;
const SIDEBAR_DARK_VEIL: f32 = 0.095;
const SIDEBAR_IDLE_DARK_VEIL: f32 = 0.06;
/// Grosor de la línea que rodea la cápsula, en puntos; como poco, un píxel.
const LINE: f32 = 0.5;

/// Forma de una cápsula, en píxeles físicos. `x` e `y`: su esquina dentro de la imagen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub width: usize,
    pub height: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub scale: f32,
    pub dark: bool,
    /// La ventana es la activa; si no, la cápsula no tiene brillo ni sombra.
    pub active: bool,
    /// Vive dentro de una barra lateral translúcida: mantiene fondo semitransparente sin backdrop.
    pub in_sidebar: bool,
    /// Color y opacidad del velo de la barra, que también tapa lo que se ve por el cristal.
    pub veil: [f32; 4],
}

/// Un píxel de la cápsula: de dónde toma el color y cómo lo transforma.
#[derive(Debug, Clone, Copy)]
struct Texel {
    at: u32,
    /// Punto del fondo que se ve aquí, doblado por la lente.
    src: (f32, f32),
    cover: f32,
    /// Sombra y contorno que asoman en un píxel del borde.
    shade: f32,
    /// Claridad del cuerpo.
    body: f32,
    /// Oscurecimiento de la línea.
    gain: f32,
    lift: f32,
    /// Luz que se suma al final: halo y filo.
    light: f32,
}

/// Lo que no cambia mientras la cápsula no cambie de forma.
#[derive(Debug)]
pub struct Mold {
    shape: Shape,
    /// La sombra de alrededor, que no depende del fondo.
    shadow: Vec<u8>,
    /// Solo los píxeles que tocan la cápsula.
    texels: Vec<Texel>,
}

fn luma(c: [f32; 3]) -> f32 {
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}

/// Distancia (negativa dentro) y normal del squircle centrado en el origen.
fn edge(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> (f32, (f32, f32)) {
    let (sx, sy) = (if px < 0.0 { -1.0 } else { 1.0 }, if py < 0.0 { -1.0 } else { 1.0 });
    let (qx, qy) = (px.abs() - hw + r, py.abs() - hh + r);
    if qx > 0.0 && qy > 0.0 {
        let l = (qx.powf(EXPONENT) + qy.powf(EXPONENT)).powf(1.0 / EXPONENT);
        let (gx, gy) = ((qx / l).powf(EXPONENT - 1.0), (qy / l).powf(EXPONENT - 1.0));
        let len = gx.hypot(gy).max(1e-4);
        ((l - r) / len, (sx * gx / len, sy * gy / len))
    } else if qx > qy {
        (qx - r, (sx, 0.0))
    } else {
        (qy - r, (0.0, sy))
    }
}

impl Mold {
    pub fn new(shape: Shape) -> Self {
        let s = shape.scale.max(0.1);
        let (hw, hh) = (shape.w * 0.5, shape.h * 0.5);
        let min_half = hw.min(hh);
        let r = shape.radius.clamp(1.0, min_half.max(1.0));
        let half_px = 0.5 / s;
        let fit = (min_half / (32.0 * s)).clamp(0.3, 1.0);
        let hairline = LINE.max(1.0 / s);
        // Parte del píxel que cae entre las profundidades `from` y `to` (puntos hacia dentro).
        let band = |d: f32, from: f32, to: f32| {
            ((d + half_px).min(to) - (d - half_px).max(from)).max(0.0) / (2.0 * half_px)
        };
        let mut texels = Vec::with_capacity((shape.w * shape.h) as usize);
        let mut shadow = vec![0u8; shape.width * shape.height * 4];
        for iy in 0..shape.height {
            for ix in 0..shape.width {
                let (vx, vy) = (ix as f32 + 0.5, iy as f32 + 0.5);
                let (px, py) = (vx - shape.x - hw, vy - shape.y - hh);
                let (dist, n) = edge(px, py, hw, hh, r);
                let cover = (0.5 - dist).clamp(0.0, 1.0);
                let d_pt = -dist / s;
                let mut shade = 0.0;
                if cover < 1.0 {
                    if shape.active {
                        // Una sombra muy tenue, amplia y más baja que la cápsula, que muere antes de
                        // llegar al borde de la imagen.
                        let below = 1.0 / (1.0 + (edge(px, py - 4.0 * s, hw, hh, r).0 / s / 2.5).exp());
                        shade = if shape.dark { 0.04 } else { 0.022 } * below * ((MARGIN + d_pt) / 5.0).clamp(0.0, 1.0);
                    } else if shape.dark {
                        shade = 0.32 * (band(d_pt, -hairline, 0.0) / (1.0 - cover)).min(1.0);
                    }
                    if cover <= 0.0 {
                        shadow[(iy * shape.width + ix) * 4 + 3] = (shade * 255.0 + 0.5) as u8;
                        continue;
                    }
                }
                let d_in = d_pt.max(0.0);
                let ny = n.1.abs().powf(2.2);
                let line = (band(d_pt, 0.0, hairline) / cover).min(1.0);
                let mut texel = Texel {
                    at: (iy * shape.width + ix) as u32,
                    src: (vx - 0.5, vy - 0.5),
                    cover,
                    shade,
                    body: 1.0,
                    gain: 1.0,
                    lift: 0.0,
                    light: 0.0,
                };
                let bend = 56.7 * fit * (1.0 - d_in / (17.5 * fit)).clamp(0.0, 1.0).powf(3.12) * s;
                // La lente sigue la normal de una cápsula, para que no se corte en las diagonales.
                let (cx, cy) = ((px.abs() - hw + min_half).max(0.0), (py.abs() - hh + min_half).max(0.0));
                let len = cx.hypot(cy);
                let ln = if len > 1e-3 { (px.signum() * cx / len, py.signum() * cy / len) } else { n };
                texel.src = (vx - ln.0 * bend - 0.5, vy - ln.1 * bend - 0.5);
                if !shape.active {
                    if shape.dark {
                        texel.lift = IDLE_BODY_DARK;
                    } else {
                        texel.body = IDLE_BODY_LIGHT;
                        texel.gain = 1.0 - 0.10 * line;
                    }
                } else if shape.dark {
                    // Dos filos de luz, arriba y abajo, que se apagan en los lados.
                    let k = if n.1 < 0.0 { 1.0 } else { 0.82 };
                    let glow = 0.045 * (-(d_in - 1.0).max(0.0) / 2.0).exp();
                    texel.lift = BODY_DARK;
                    texel.light = ny * k * (0.21 * band(d_pt, 0.0, 0.5) + 0.10 * band(d_pt, 0.5, 1.0) + glow);
                } else {
                    // Más gris arriba y casi blanco abajo; la línea se ve sobre todo en los lados.
                    let down = ((py / hh * 0.5 + 0.5 - 0.25) / 0.47).clamp(0.0, 1.0);
                    texel.body = BODY_LIGHT + 0.038 * down * down * (3.0 - 2.0 * down);
                    texel.gain = 1.0 - (0.10 + 0.19 * (1.0 - n.1.abs().powf(1.5))) * line;
                    texel.light = 0.02 * ny * band(d_pt, 0.5, 1.75);
                }
                texels.push(texel);
            }
        }
        Self { shape, shadow, texels }
    }

    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    /// Color del cristal sobre `c`, sin la luz del borde.
    fn tint(&self, c: [f32; 3], t: &Texel) -> [f32; 3] {
        let [veil @ .., bar] = self.shape.veil;
        let alpha = bar + (1.0 - bar) * BODY_VEIL;
        let mut out: [f32; 3] = std::array::from_fn(|i| {
            ((c[i] + (veil[i] - c[i]) * alpha) * t.body + t.lift).clamp(0.0, 1.0)
        });
        let l = luma(out);
        if self.shape.dark && l > DARK_CEIL {
            let f = (DARK_CEIL + (l - DARK_CEIL) * 0.12) / l;
            out = out.map(|v| v * f);
        } else if !self.shape.dark && l < LIGHT_FLOOR {
            let up = (LIGHT_FLOOR - l) * 0.9;
            out = out.map(|v| v + up);
        }
        out.map(|v| v * t.gain)
    }

    /// Cápsula sobre `backdrop` (BGRA opaco del tamaño de la imagen), en BGRA premultiplicado. Sin
    /// fondo conocido, el cuerpo es un velo blanco translúcido.
    pub fn cast(&self, backdrop: Option<&[u8]>) -> Vec<u8> {
        let (w, h) = (self.shape.width, self.shape.height);
        let frosted = backdrop.map(|b| frost(b, w, h, FROST_SIGMA * self.shape.scale));
        let mut out = self.shadow.clone();
        for t in &self.texels {
            let (col, body) = match &frosted {
                Some(f) => (self.tint(f.at(t.src), t), 1.0),
                None if self.shape.in_sidebar && !self.shape.active => {
                    if self.shape.dark {
                        ([1.0; 3], SIDEBAR_IDLE_DARK_VEIL)
                    } else {
                        ([IDLE_LIGHT * t.gain; 3], SIDEBAR_IDLE_LIGHT_VEIL)
                    }
                }
                None if self.shape.in_sidebar && self.shape.dark => ([1.0; 3], SIDEBAR_DARK_VEIL),
                None if self.shape.in_sidebar => {
                    ([t.body.min(1.0) * t.gain; 3], SIDEBAR_LIGHT_VEIL)
                }
                None if !self.shape.active => {
                    ([if self.shape.dark { IDLE_DARK } else { IDLE_LIGHT } * t.gain; 3], 0.9)
                }
                None if self.shape.dark => ([1.0; 3], DARK_VEIL),
                None => (self.tint([1.0; 3], t), 0.94),
            };
            let a = t.cover * body;
            let alpha = a + t.shade * (1.0 - a);
            let i = t.at as usize * 4;
            // La luz se suma: en un velo translúcido también sube la opacidad.
            let glow = t.light * t.cover;
            let alpha = (alpha + glow * (1.0 - body)).min(1.0);
            for c in 0..3 {
                out[i + c] = ((col[2 - c] * a + glow).min(alpha) * 255.0 + 0.5) as u8;
            }
            out[i + 3] = (alpha * 255.0 + 0.5) as u8;
        }
        out
    }
}

/// Fondo esmerilado, a media resolución: con este radio de desenfoque no se nota y cuesta mucho menos.
struct Frosted {
    px: Vec<[f32; 4]>,
    w: usize,
    h: usize,
}

impl Frosted {
    /// Color en el punto (`x`, `y`) de la imagen original.
    fn at(&self, (x, y): (f32, f32)) -> [f32; 3] {
        let x = ((x - 0.5) * 0.5).clamp(0.0, (self.w - 1) as f32);
        let y = ((y - 0.5) * 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let (up, down) = (&self.px[y0 * self.w..], &self.px[y1 * self.w..]);
        let (a, b, c, d) = (up[x0], up[x1], down[x0], down[x1]);
        std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * fx) * (1.0 - fy) + (c[i] + (d[i] - c[i]) * fx) * fy)
    }
}

/// Desenfoque gaussiano separable de una imagen BGRA, en RGBA de 0 a 1 y a la mitad de tamaño. En los
/// bordes repite el último píxel.
fn frost(bgra: &[u8], full_w: usize, full_h: usize, sigma: f32) -> Frosted {
    let (w, h) = (full_w.div_ceil(2), full_h.div_ceil(2));
    let sigma = sigma * 0.5;
    let radius = (sigma * 2.6).ceil().max(1.0) as usize;
    let mut kernel: Vec<f32> = (0..=radius).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let sum = kernel[0] + 2.0 * kernel[1..].iter().sum::<f32>();
    kernel.iter_mut().for_each(|k| *k /= sum);

    let mut a = vec![[0f32; 4]; w * h];
    for (y, row) in a.chunks_exact_mut(w).enumerate() {
        let (r0, r1) = (y * 2 * full_w, (y * 2 + 1).min(full_h - 1) * full_w);
        for (x, out) in row.iter_mut().enumerate() {
            let (x0, x1) = (x * 2, (x * 2 + 1).min(full_w - 1));
            let mut sum = [0u32; 4];
            for i in [r0 + x0, r0 + x1, r1 + x0, r1 + x1] {
                for (s, at) in sum.iter_mut().zip([2, 1, 0, 3]) {
                    *s += u32::from(bgra[i * 4 + at]);
                }
            }
            *out = sum.map(|s| s as f32 / 1020.0);
        }
    }
    let add = |out: &mut [f32; 4], p: &[f32; 4], q: &[f32; 4], k: f32| {
        for c in 0..4 {
            out[c] += (p[c] + q[c]) * k;
        }
    };
    let mut b = vec![[0f32; 4]; w * h];
    for (row, out) in a.chunks_exact(w).zip(b.chunks_exact_mut(w)) {
        for (x, out) in out.iter_mut().enumerate() {
            *out = row[x].map(|v| v * kernel[0]);
            for (k, weight) in kernel.iter().enumerate().skip(1) {
                add(out, &row[x.saturating_sub(k)], &row[(x + k).min(w - 1)], *weight);
            }
        }
    }
    for (y, out) in a.chunks_exact_mut(w).enumerate() {
        for (out, p) in out.iter_mut().zip(&b[y * w..]) {
            *out = p.map(|v| v * kernel[0]);
        }
        for (k, weight) in kernel.iter().enumerate().skip(1) {
            let (up, down) = (&b[y.saturating_sub(k) * w..], &b[(y + k).min(h - 1) * w..]);
            for ((out, p), q) in out.iter_mut().zip(up).zip(down) {
                add(out, p, q, *weight);
            }
        }
    }
    Frosted { px: a, w, h }
}

/// Difumina una imagen BGRA (alfa premultiplicado) de `w` × `h` píxeles y la devuelve a un cuarto de tamaño:
/// para la franja de una barra, donde ya no queda detalle que perder.
pub(crate) fn soften(bgra: &[u8], w: usize, h: usize, sigma: f32) -> (Vec<u8>, usize, usize) {
    let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
    let mut half = Vec::with_capacity(hw * hh * 4);
    for y in 0..hh {
        let (r0, r1) = (y * 2 * w, (y * 2 + 1).min(h - 1) * w);
        for x in 0..hw {
            let (x0, x1) = (x * 2, (x * 2 + 1).min(w - 1));
            let px = [r0 + x0, r0 + x1, r1 + x0, r1 + x1];
            half.extend((0..4).map(|c| (px.iter().map(|i| u32::from(bgra[i * 4 + c])).sum::<u32>() / 4) as u8));
        }
    }
    let f = frost(&half, hw, hh, sigma * 0.5);
    let out = f.px.iter().flat_map(|p| [p[2], p[1], p[0], p[3]].map(|v| (v * 255.0 + 0.5) as u8)).collect();
    (out, f.w, f.h)
}

/// Cristal de una cápsula: lo rellena la barra que la contiene y lo dibuja la propia cápsula.
#[derive(Default)]
pub struct GlassSlot {
    mold: RefCell<Option<Mold>>,
    behind: RefCell<Option<Vec<u8>>>,
    /// Imagen y su sitio, en las coordenadas de la cápsula.
    image: RefCell<Option<(gdk::Texture, graphene::Rect)>>,
    /// La barra le da un fondo real; si no, la cápsula se dibuja sola como un velo.
    fed: Cell<bool>,
}

impl GlassSlot {
    /// Prepara el cristal de `widget`. `paint` dibuja lo que hay detrás en las coordenadas de la
    /// superficie de la ventana, y va con la opacidad del velo de la barra. Devuelve si la imagen ha
    /// cambiado.
    #[allow(clippy::type_complexity)]
    fn update(
        &self,
        widget: &gtk4::Widget,
        radius: f64,
        paint: Option<(&dyn Fn(&cairo::Context, &gtk4::Widget), f32)>,
    ) -> bool {
        let Some(native) = widget.native() else { return false };
        let Some(scale) = native.surface().map(|s| s.scale() as f32) else { return false };
        let root: &gtk4::Widget = native.upcast_ref();
        let (Some(own), Some(b)) = (widget.compute_bounds(widget), widget.compute_bounds(root)) else { return false };
        if b.width() < 2.0 || b.height() < 2.0 {
            return false;
        }
        // Alineada a los píxeles de la pantalla, también con escalas fraccionarias.
        let (tx, ty) = native.surface_transform();
        let (gx, gy) = ((b.x() + tx as f32) * scale, (b.y() + ty as f32) * scale);
        let (x0, y0) = ((gx - MARGIN * scale).floor(), (gy - MARGIN * scale).floor());
        let dark = is_dark(widget);
        let (red, green, blue) = view_background(widget, dark);
        let shape = Shape {
            width: (gx + (b.width() + MARGIN) * scale - x0).ceil() as usize,
            height: (gy + (b.height() + MARGIN) * scale - y0).ceil() as usize,
            x: gx - x0,
            y: gy - y0,
            w: b.width() * scale,
            h: b.height() * scale,
            radius: radius as f32 * scale,
            scale,
            dark,
            active: !widget.state_flags().contains(gtk4::StateFlags::BACKDROP),
            in_sidebar: !malus_de_common::config::load_reduce_transparency() && is_in_sidebar(widget),
            veil: [red as f32, green as f32, blue as f32, paint.map_or(0.0, |(_, veil)| veil)],
        };
        let behind = paint.and_then(|(paint, _)| {
            let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, shape.width as i32, shape.height as i32).ok()?;
            {
                let cr = cairo::Context::new(&surface).ok()?;
                cr.set_source_rgb(red, green, blue);
                cr.paint().ok()?;
                cr.scale(scale as f64, scale as f64);
                cr.translate(tx - (x0 / scale) as f64, ty - (y0 / scale) as f64);
                paint(&cr, root);
            }
            surface.flush();
            let stride = surface.stride() as usize;
            let data = surface.data().ok()?;
            Some(data.chunks_exact(stride).flat_map(|row| &row[..shape.width * 4]).copied().collect::<Vec<u8>>())
        });
        self.fed.set(behind.is_some());
        let place = graphene::Rect::new(
            own.x() + (x0 - gx) / scale,
            own.y() + (y0 - gy) / scale,
            shape.width as f32 / scale,
            shape.height as f32 / scale,
        );
        let mut mold = self.mold.borrow_mut();
        let same_shape = mold.as_ref().is_some_and(|m| *m.shape() == shape);
        if same_shape && self.image.borrow().is_some() && *self.behind.borrow() == behind {
            return false;
        }
        if !same_shape {
            *mold = Some(Mold::new(shape));
        }
        let pixels = mold.as_ref().expect("recién creado").cast(behind.as_deref());
        let texture = gdk::MemoryTexture::new(
            shape.width as i32,
            shape.height as i32,
            gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &glib::Bytes::from_owned(pixels),
            shape.width * 4,
        );
        self.image.replace(Some((texture.upcast(), place)));
        self.behind.replace(behind);
        true
    }

    /// Cristal con lo que `content` (en las coordenadas de `host`) tiene justo debajo de `widget`, tras
    /// un velo de opacidad `veil`.
    pub(crate) fn refract(
        &self,
        widget: &gtk4::Widget,
        radius: f64,
        host: &gtk4::Widget,
        content: &gsk::RenderNode,
        veil: f32,
    ) -> bool {
        let paint = |cr: &cairo::Context, root: &gtk4::Widget| {
            if let Some(at) = host.compute_point(root, &graphene::Point::new(0.0, 0.0)) {
                cr.translate(at.x() as f64, at.y() as f64);
                content.draw(cr);
            }
        };
        self.update(widget, radius, Some((&paint, veil)))
    }

    pub(crate) fn unplug(&self) {
        self.fed.set(false);
    }

    /// Dibuja la cápsula. Llamar desde el `snapshot` de `widget`.
    pub fn draw(&self, widget: &gtk4::Widget, radius: f64, snapshot: &gtk4::Snapshot) {
        if !self.fed.get() {
            self.update(widget, radius, None);
        }
        if let Some((texture, place)) = self.image.borrow().as_ref() {
            snapshot.append_texture(texture, place);
        }
    }
}

pub(crate) fn is_dark(widget: &gtk4::Widget) -> bool {
    let fg = widget.color();
    fg.red() * 0.299 + fg.green() * 0.587 + fg.blue() * 0.114 > 0.5
}

fn is_in_sidebar(widget: &gtk4::Widget) -> bool {
    let mut cur = widget.parent();
    while let Some(p) = cur {
        if p.has_css_class("macos-sidebar")
            || p.has_css_class("malus-sw-sidebar")
            || p.has_css_class("branches-sidebar-pane")
        {
            return true;
        }
        cur = p.parent();
    }
    false
}

/// Fondo del contenido, que suele pintarlo un contenedor y no el propio contenido.
#[allow(deprecated)]
pub(crate) fn view_background(widget: &gtk4::Widget, dark: bool) -> (f64, f64, f64) {
    match widget.style_context().lookup_color("view_bg_color") {
        Some(c) => (c.red() as f64, c.green() as f64, c.blue() as f64),
        None if dark => (0.12, 0.12, 0.13),
        None => (1.0, 1.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mold(dark: bool) -> Mold {
        mold_in(dark, true)
    }

    fn mold_in(dark: bool, active: bool) -> Mold {
        let s = 1.32;
        let m = MARGIN * s;
        let (w, h) = (74.0 * s, 37.0 * s);
        Mold::new(Shape {
            width: (w + 2.0 * m).ceil() as usize,
            height: (h + 2.0 * m).ceil() as usize,
            x: m,
            y: m,
            w,
            h,
            radius: 18.5 * s,
            scale: s,
            dark,
            active,
            in_sidebar: false,
            veil: if dark { [0.114, 0.114, 0.125, 0.5] } else { [1.0, 1.0, 1.0, 0.5] },
        })
    }

    fn flat(m: &Mold, v: u8) -> Vec<u8> {
        vec![v; m.shape.width * m.shape.height * 4]
    }

    fn at(m: &Mold, img: &[u8], x: usize, y: usize) -> [u8; 4] {
        img[(y * m.shape.width + x) * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn the_strip_keeps_its_color_up_to_the_edges() {
        // Lisa, sigue lisa hasta la esquina: ni se aclara ni pierde opacidad.
        let (w, h) = (203, 57);
        let (out, ow, oh) = soften(&[40, 80, 160, 200].repeat(w * h), w, h, 12.0);
        assert_eq!((ow, oh, out.len()), (51, 15, 51 * 15 * 4));
        assert!(out.chunks(4).all(|p| p.iter().zip([40u8, 80, 160, 200]).all(|(a, b)| a.abs_diff(b) <= 1)));
        // Un borde duro se difumina.
        let half: Vec<u8> = (0..w * h).flat_map(|i| [if i % w < w / 2 { 0 } else { 255 }, 0, 0, 255]).collect();
        let (out, ow, _) = soften(&half, w, h, 12.0);
        assert!(out[0] < 3 && out[(ow - 1) * 4] > 252 && (90..166).contains(&out[ow / 2 * 4]), "{}", out[ow / 2 * 4]);
    }

    #[test]
    fn glass_stands_out_on_plain_white() {
        let m = mold(false);
        let img = m.cast(Some(&flat(&m, 255)));
        let (cx, cy) = (m.shape.width / 2, m.shape.height / 2);
        let body = at(&m, &img, cx, cy);
        assert_eq!(body[3], 255);
        assert!(body[0] > 235, "cuerpo casi blanco: {body:?}");
        // Una línea la separa del fondo en los lados; debajo hay una sombra tenue y en la esquina, nada.
        let on_white = |p: [u8; 4]| p[0] + (255 - p[3]);
        let side = (0..cx).map(|x| on_white(at(&m, &img, x, cy))).min().unwrap();
        assert!(side < body[0] - 40, "línea lateral: {side}");
        assert!(at(&m, &img, cx, (m.shape.y + m.shape.h) as usize + 2)[3] >= 2);
        assert_eq!(at(&m, &img, 0, 0)[3], 0);
        assert!(at(&m, &img, cx, m.shape.height - 1)[3] <= 4, "la sombra no se corta");
    }

    #[test]
    fn in_a_background_window_it_has_no_light_or_shadow() {
        for (dark, behind, expected) in [(false, 255, 237u8), (true, 29, 53)] {
            let m = mold_in(dark, false);
            let img = m.cast(Some(&flat(&m, behind)));
            let (cx, cy) = (m.shape.width / 2, m.shape.height / 2);
            for (x, y) in [(cx, cy), (cx, m.shape.y as usize + 4), (cx, (m.shape.y + m.shape.h) as usize - 5)] {
                assert!(at(&m, &img, x, y)[1].abs_diff(expected) <= 1, "oscuro={dark}");
            }
            assert_eq!(at(&m, &img, cx, (m.shape.y + m.shape.h) as usize + 3)[3], 0, "sin sombra");
        }
    }

    #[test]
    fn it_lets_through_a_bit_less_than_the_bar() {
        for active in [true, false] {
            for dark in [false, true] {
                let m = mold_in(dark, active);
                let seen = |v: u8| at(&m, &m.cast(Some(&flat(&m, v))), m.shape.width / 2, m.shape.height / 2)[1];
                // Sin llegar a los topes de contraste, deja pasar algo menos del fondo que el velo de la barra.
                let (a, b) = if dark { (20, 120) } else { (120, 220) };
                let through = f32::from(seen(b) - seen(a)) / 100.0;
                let expected = (1.0 - m.shape.veil[3]) * (1.0 - BODY_VEIL);
                assert!((through - expected).abs() < 0.05, "oscuro={dark}: {through}");
            }
        }
    }

    #[test]
    fn icons_stay_readable_over_any_content() {
        for (dark, worst) in [(false, 0), (true, 255)] {
            let m = mold(dark);
            let img = m.cast(Some(&flat(&m, worst)));
            let v = at(&m, &img, m.shape.width / 2, m.shape.height / 2)[1] as f32 / 255.0;
            assert!(if dark { v < 0.52 } else { v > 0.52 }, "oscuro={dark}: {v}");
        }
    }

    #[test]
    fn edge_bends_what_is_behind_and_center_does_not() {
        let m = mold(false);
        let near = |x: usize, y: usize| {
            m.texels.iter().find(|t| t.at as usize == y * m.shape.width + x).map(|t| (t.src.0 - x as f32, t.src.1 - y as f32)).unwrap()
        };
        let (cx, cy) = (m.shape.width / 2, m.shape.height / 2);
        let (dx, dy) = near(cx, cy);
        assert!(dx.abs() < 0.6 && dy.abs() < 0.6, "{dx} {dy}");
        assert!(near(cx, m.shape.y as usize + 2).1 > 8.0, "arriba se ve lo de más abajo");
    }

    #[test]
    fn without_backdrop_it_is_a_translucent_veil() {
        for dark in [false, true] {
            let m = mold(dark);
            let img = m.cast(None);
            let a = at(&m, &img, m.shape.width / 2, m.shape.height / 2)[3];
            assert!(if dark { a < 60 } else { a > 230 }, "oscuro={dark}: {a}");
            assert!(img.chunks_exact(4).all(|p| p[..3].iter().all(|c| *c <= p[3])), "premultiplicado");
        }
    }

    #[test]
    fn sidebar_pill_without_backdrop_stays_translucent() {
        for active in [true, false] {
            for dark in [false, true] {
                let mut shape = *mold_in(dark, active).shape();
                shape.in_sidebar = true;
                let m = Mold::new(shape);
                let img = m.cast(None);
                let a = at(&m, &img, m.shape.width / 2, m.shape.height / 2)[3];
                if dark {
                    assert!(a > 8 && a < 45, "oscuro={dark} activo={active}: {a}");
                } else {
                    assert!(a > 35 && a < 90, "oscuro={dark} activo={active}: {a}");
                }
                assert!(img.chunks_exact(4).all(|p| p[..3].iter().all(|c| *c <= p[3])), "premultiplicado");
            }
        }
    }
}
