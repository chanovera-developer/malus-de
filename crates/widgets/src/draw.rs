//! Lo básico para dibujar un widget: textos, iconos y los signos que se repiten (sol, nube, anillo…).
//! Las medidas son siempre las del widget a su tamaño real; quien lo dibuja más pequeño escala `cr`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::path::PathBuf;

use gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;
use gtk4::{cairo, pango};
use malus_de_ui::shape;
use malus_de_ui::tokens::Rgba;

use crate::data::weather::Sky;
use crate::paint::lightning;

pub const WHITE: Rgba = Rgba::hex(0xffffff);
pub const YELLOW: Rgba = Rgba::hex(0xffd60a);

/// Lo que aporta cada color a la luz.
pub const LUMA: (f64, f64, f64) = (0.213, 0.715, 0.072);
/// Lo que ganan de luz al atenuarse, ya en gris.
pub const DIM_GAIN: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Cómo se escribe un texto.
#[derive(Debug, Clone, Copy)]
pub struct Type {
    pub size: f64,
    pub weight: pango::Weight,
    pub color: Rgba,
    pub align: Align,
    /// Ancho máximo: lo que no cabe se acorta con «…».
    pub width: f64,
    pub lines: i32,
    /// Cifras del mismo ancho.
    pub tabular: bool,
    /// Letras estrechas.
    pub condensed: bool,
}

impl Type {
    pub fn new(size: f64, weight: pango::Weight, color: Rgba) -> Self {
        Self { size, weight, color, align: Align::Left, width: 1e4, lines: 1, tabular: false, condensed: false }
    }

    pub fn regular(size: f64, color: Rgba) -> Self {
        Self::new(size, pango::Weight::Normal, color)
    }

    pub fn semibold(size: f64, color: Rgba) -> Self {
        Self::new(size, pango::Weight::Semibold, color)
    }

    pub fn within(self, width: f64) -> Self {
        Self { width, ..self }
    }

    pub fn lines(self, lines: i32) -> Self {
        Self { lines, ..self }
    }

    pub fn center(self) -> Self {
        Self { align: Align::Center, ..self }
    }

    pub fn right(self) -> Self {
        Self { align: Align::Right, ..self }
    }

    pub fn tabular(self) -> Self {
        Self { tabular: true, ..self }
    }
}

/// Con lo que se dibuja un widget.
pub struct Pen<'a> {
    pub cr: &'a cairo::Context,
    pub dark: bool,
    pub accent: Rgba,
    /// Píxeles de la pantalla por cada uno del widget: con ellos se piden los iconos.
    pub density: f64,
    /// Lo que se ve el fondo de color (`1` = todo). Baja al atenuarse, para que quede el cristal.
    pub wash: f64,
    /// El tema es claro, aunque al atenuarse el contenido vaya en claro sobre oscuro.
    pub light: bool,
    /// Cuánto color ha perdido (`1` = gris). Solo en los que lo hacen ellos: ver [`crate::paint::fades_itself`].
    pub gray: f64,
    /// Segundos de animación del cielo. Parado, no avanza.
    pub motion: f64,
    /// Dónde se guardan los textos, para no escribirlos otra vez con cada fotograma del cielo.
    pub front: Option<&'a Front>,
    /// Lo que se arrastra está encima.
    pub lit: bool,
    /// Dónde se dibuja. Las pruebas no tienen.
    pub host: Option<gtk4::Widget>,
    family: String,
    icons: Option<gtk4::IconTheme>,
    context: pango::Context,
}

/// Los textos ya dibujados, y con qué densidad, tema y atenuado.
pub type Front = RefCell<Option<((f64, bool, f64), cairo::ImageSurface)>>;

type IconKey = (String, i32);

thread_local! {
    static ICONS: RefCell<HashMap<IconKey, Option<Pixbuf>>> = RefCell::default();
}

/// Olvida los iconos cargados (al cambiar de tema).
pub fn forget_icons() {
    ICONS.with(|i| i.borrow_mut().clear());
}

impl<'a> Pen<'a> {
    /// `family` y los iconos salen de `widget`.
    pub fn new(cr: &'a cairo::Context, widget: &impl IsA<gtk4::Widget>, dark: bool, accent: Rgba, density: f64) -> Self {
        let family = widget.pango_context().font_description().and_then(|f| f.family());
        let icons = gtk4::IconTheme::for_display(&widget.display());
        let mut pen = Self::build(cr, family.map_or_else(|| "Sans".to_string(), Into::into), Some(icons), dark, accent, density);
        pen.host = Some(widget.clone().upcast());
        pen
    }

    fn build(
        cr: &'a cairo::Context,
        family: String,
        icons: Option<gtk4::IconTheme>,
        dark: bool,
        accent: Rgba,
        density: f64,
    ) -> Self {
        let context = pangocairo::functions::create_context(cr);
        // A tamaños pequeños, ajustar las letras a los píxeles descuadra el texto.
        if let Ok(mut options) = cairo::FontOptions::new() {
            options.set_hint_style(cairo::HintStyle::None);
            options.set_hint_metrics(cairo::HintMetrics::Off);
            options.set_antialias(cairo::Antialias::Gray);
            pangocairo::functions::context_set_font_options(&context, Some(&options));
        }
        context.set_round_glyph_positions(false);
        Self { cr, dark, accent, density, wash: 1.0, light: !dark, gray: 0.0, motion: 0.0, front: None, lit: false, host: None, family, icons, context }
    }

    #[cfg(test)]
    pub fn for_test(cr: &'a cairo::Context, dark: bool) -> Self {
        Self::build(cr, "Sans".into(), None, dark, Rgba::hex(0x0a84ff), 1.0)
    }

    /// El mismo, sobre otro lienzo.
    fn on<'b>(&self, cr: &'b cairo::Context) -> Pen<'b> {
        let mut pen = Pen::build(cr, self.family.clone(), self.icons.clone(), self.dark, self.accent, self.density);
        (pen.wash, pen.light, pen.gray, pen.motion) = (self.wash, self.light, self.gray, self.motion);
        pen
    }

    /// Dibuja `paint` en una capa de `w` × `h`. Si hay dónde guardarla, la próxima vez solo la copia.
    pub fn layer(&self, w: f64, h: f64, paint: impl Fn(&Pen)) {
        let Some(front) = self.front else { return paint(self) };
        let look = (self.density, self.dark, self.wash);
        let mut front = front.borrow_mut();
        if front.as_ref().is_none_or(|(l, _)| *l != look) {
            *front = None;
            let size = ((w * self.density).ceil() as i32, (h * self.density).ceil() as i32);
            let Ok(surface) = cairo::ImageSurface::create(cairo::Format::ARgb32, size.0, size.1) else { return paint(self) };
            let Ok(cr) = cairo::Context::new(&surface) else { return paint(self) };
            cr.scale(self.density, self.density);
            paint(&self.on(&cr));
            drop(cr);
            *front = Some((look, surface));
        }
        let Some((_, surface)) = front.as_ref() else { return };
        let _ = self.cr.save();
        self.cr.scale(1.0 / self.density, 1.0 / self.density);
        if self.cr.set_source_surface(surface, 0.0, 0.0).is_ok() {
            let _ = self.cr.paint();
        }
        let _ = self.cr.restore();
    }

    /// Texto principal del widget.
    pub fn ink(&self) -> Rgba {
        if self.dark { Rgba::hex(0xf5f5f7) } else { Rgba::hex(0x1d1d1f) }
    }

    pub fn ink2(&self) -> Rgba {
        self.ink().with_alpha(0.55 + 0.20 * (1.0 - self.wash))
    }

    pub fn ink3(&self) -> Rgba {
        self.ink().with_alpha(0.32 + 0.16 * (1.0 - self.wash))
    }

    pub fn line_color(&self) -> Rgba {
        self.ink().with_alpha(0.13)
    }

    pub fn red(&self) -> Rgba {
        if self.dark { Rgba::hex(0xff453a) } else { Rgba::hex(0xe5282c) }
    }

    /// Color de un fondo según el tema. Al atenuarse, el claro pasa poco a poco al oscuro.
    pub fn back(&self, light: Rgba, dark: Rgba) -> Rgba {
        let k = if self.light { ((0.9 - self.wash) / 0.55).clamp(0.0, 1.0) } else { 1.0 };
        let mix = |a: f64, b: f64| a + (b - a) * k;
        Rgba::new(mix(light.r, dark.r), mix(light.g, dark.g), mix(light.b, dark.b), 1.0)
    }

    /// El rojo de los rótulos. Sin fondo y sin color no se leería: atenuado es el del texto.
    pub fn red_text(&self) -> Rgba {
        if self.wash < 0.6 { self.ink() } else { self.red() }
    }

    /// El color, con lo que haya perdido al atenuarse.
    pub fn tone(&self, c: Rgba) -> Rgba {
        if self.gray <= 0.0 {
            return c;
        }
        let (gray, gain) = (LUMA.0 * c.r + LUMA.1 * c.g + LUMA.2 * c.b, 1.0 + DIM_GAIN * self.gray);
        let mix = |v: f64| (gain * (v + (gray - v) * self.gray)).min(1.0);
        Rgba::new(mix(c.r), mix(c.g), mix(c.b), c.a)
    }

    pub fn set(&self, c: Rgba) {
        let c = self.tone(c);
        self.cr.set_source_rgba(c.r, c.g, c.b, c.a);
    }

    fn layout(&self, text: &str, s: &Type) -> pango::Layout {
        let layout = pango::Layout::new(&self.context);
        let mut font = pango::FontDescription::new();
        font.set_family(&self.family);
        font.set_weight(s.weight);
        font.set_absolute_size(s.size * f64::from(pango::SCALE));
        if s.condensed {
            font.set_stretch(pango::Stretch::Condensed);
        }
        layout.set_font_description(Some(&font));
        if s.tabular {
            let attrs = pango::AttrList::new();
            attrs.insert(pango::AttrFontFeatures::new("tnum=1"));
            layout.set_attributes(Some(&attrs));
        }
        layout.set_text(text);
        if s.width < 1e4 {
            layout.set_width((s.width.max(1.0) * f64::from(pango::SCALE)) as i32);
            layout.set_ellipsize(pango::EllipsizeMode::End);
            layout.set_wrap(pango::WrapMode::WordChar);
            // Negativo = número de líneas.
            layout.set_height(-s.lines);
            layout.set_alignment(match s.align {
                Align::Left => pango::Alignment::Left,
                Align::Center => pango::Alignment::Center,
                Align::Right => pango::Alignment::Right,
            });
        }
        layout
    }

    /// Escribe desde `y` (borde de arriba). `x` es el borde izquierdo, el centro o el derecho según la
    /// alineación. Devuelve el ancho y el alto que ocupa.
    pub fn text(&self, text: &str, x: f64, y: f64, s: Type) -> (f64, f64) {
        let layout = self.layout(text, &s);
        let (_, logical) = layout.extents();
        let unit = f64::from(pango::SCALE);
        let (w, h) = (f64::from(logical.width()) / unit, f64::from(logical.height()) / unit);
        let shift = f64::from(logical.x()) / unit;
        let left = match s.align {
            Align::Left => x,
            Align::Center => x - w / 2.0,
            Align::Right => x - w,
        };
        self.set(s.color);
        self.cr.move_to(left - shift, y);
        pangocairo::functions::show_layout(self.cr, &layout);
        (w, h)
    }

    /// Como [`Self::text`], pero centrado en vertical en `cy`.
    pub fn text_mid(&self, text: &str, x: f64, cy: f64, s: Type) -> (f64, f64) {
        let h = self.measure(text, s).1;
        self.text(text, x, cy - h / 2.0, s)
    }

    pub fn measure(&self, text: &str, s: Type) -> (f64, f64) {
        let (_, logical) = self.layout(text, &s).extents();
        let unit = f64::from(pango::SCALE);
        (f64::from(logical.width()) / unit, f64::from(logical.height()) / unit)
    }

    /// Escribe `text` tan grande como quepa en `w`, sin pasar de `s.size`.
    pub fn text_fit(&self, text: &str, x: f64, y: f64, w: f64, s: Type) -> (f64, f64) {
        let natural = self.measure(text, s).0;
        self.text(text, x, y, Type { size: s.size * (w / natural.max(1.0)).min(1.0), ..s })
    }

    /// Rectángulo squircle relleno.
    pub fn fill_box(&self, x: f64, y: f64, w: f64, h: f64, r: f64, color: Rgba) {
        shape::squircle(self.cr, x, y, w, h, r);
        self.set(color);
        let _ = self.cr.fill();
    }

    pub fn hline(&self, x: f64, y: f64, w: f64, color: Rgba) {
        self.set(color);
        self.cr.rectangle(x, y - 0.5, w, 1.0);
        let _ = self.cr.fill();
    }

    pub fn vline(&self, x: f64, y: f64, h: f64, color: Rgba) {
        self.set(color);
        self.cr.rectangle(x - 0.5, y, 1.0, h);
        let _ = self.cr.fill();
    }

    pub fn disc(&self, cx: f64, cy: f64, r: f64, color: Rgba) {
        self.set(color);
        self.cr.new_path();
        self.cr.arc(cx, cy, r, 0.0, TAU);
        let _ = self.cr.fill();
    }

    pub fn segment(&self, from: (f64, f64), to: (f64, f64), width: f64, color: Rgba) {
        self.set(color);
        self.cr.set_line_width(width);
        self.cr.set_line_cap(cairo::LineCap::Round);
        self.cr.new_path();
        self.cr.move_to(from.0, from.1);
        self.cr.line_to(to.0, to.1);
        let _ = self.cr.stroke();
    }

    /// Anillo de progreso, desde arriba y en el sentido de las agujas.
    pub fn ring(&self, cx: f64, cy: f64, r: f64, width: f64, part: f64, color: Rgba, track: Rgba) {
        self.cr.set_line_width(width);
        self.cr.set_line_cap(cairo::LineCap::Round);
        self.cr.new_path();
        self.cr.arc(cx, cy, r, 0.0, TAU);
        self.set(track);
        let _ = self.cr.stroke();
        let part = part.clamp(0.0, 1.0);
        if part > 0.0 {
            self.cr.new_path();
            self.cr.arc(cx, cy, r, -PI / 2.0, -PI / 2.0 + TAU * part);
            self.set(color);
            let _ = self.cr.stroke();
        }
    }

    /// Icono del tema, a color. `false` = no está.
    pub fn icon(&self, name: &str, x: f64, y: f64, size: f64) -> bool {
        let Some(pixbuf) = self.load(name, size) else { return false };
        self.pixbuf(&pixbuf, x, y, size, size);
        true
    }

    /// Icono del tema, de un solo color.
    pub fn glyph(&self, name: &str, x: f64, y: f64, size: f64, color: Rgba) -> bool {
        let Some(pixbuf) = self.load(name, size) else { return false };
        self.cr.push_group();
        self.pixbuf(&pixbuf, x, y, size, size);
        if let Ok(mask) = self.cr.pop_group() {
            self.set(color);
            let _ = self.cr.mask(&mask);
        }
        true
    }

    fn load(&self, name: &str, size: f64) -> Option<Pixbuf> {
        if name.is_empty() {
            return None;
        }
        let px = (size * self.density).round().max(1.0) as i32;
        let key = (name.to_string(), px);
        if let Some(found) = ICONS.with(|i| i.borrow().get(&key).cloned()) {
            return found;
        }
        let path = if name.starts_with('/') {
            Some(PathBuf::from(name))
        } else {
            let theme = self.icons.as_ref()?;
            theme.has_icon(name).then(|| {
                let (dir, flags) = (gtk4::TextDirection::Ltr, gtk4::IconLookupFlags::empty());
                theme.lookup_icon(name, &[], px, 1, dir, flags).file().and_then(|f| f.path())
            })?
        };
        let found = path.and_then(|p| Pixbuf::from_file_at_scale(p, px, px, true).ok());
        ICONS.with(|i| i.borrow_mut().insert(key, found.clone()));
        found
    }

    /// Una imagen que ocupa todo el rectángulo, recortada por donde sobre.
    pub fn pixbuf(&self, image: &Pixbuf, x: f64, y: f64, w: f64, h: f64) {
        let (iw, ih) = (f64::from(image.width()), f64::from(image.height()));
        let k = (w / iw).max(h / ih);
        let _ = self.cr.save();
        self.cr.rectangle(x, y, w, h);
        self.cr.clip();
        self.cr.translate(x + (w - iw * k) / 2.0, y + (h - ih * k) / 2.0);
        self.cr.scale(k, k);
        self.cr.set_source_pixbuf(image, 0.0, 0.0);
        self.cr.source().set_filter(cairo::Filter::Good);
        let _ = self.cr.paint();
        let _ = self.cr.restore();
    }

    /// El cielo, en un cuadro de lado `size` centrado en (`cx`, `cy`).
    pub fn sky(&self, sky: Sky, day: bool, cx: f64, cy: f64, size: f64) {
        self.sky_at(sky, day, cx, cy, size, None);
    }

    /// Como [`Self::sky`], pero vivo: los rayos giran, la nube se mece y las gotas caen.
    pub fn sky_moving(&self, sky: Sky, day: bool, cx: f64, cy: f64, size: f64) {
        self.sky_at(sky, day, cx, cy, size, Some(self.motion));
    }

    fn sky_at(&self, sky: Sky, day: bool, cx: f64, cy: f64, size: f64, motion: Option<f64>) {
        let u = size / 20.0;
        let t = motion.unwrap_or(0.0);
        let turn = t * 0.22;
        let sway = 0.7 * u * (t * 0.8).sin();
        // Lo que cae: cuánto lleva bajado y cuánto se ve. Quieto, a la mitad de la caída.
        let fall = |i: f64, pace: f64| match motion {
            Some(t) => {
                let k = (t * pace + i * 0.37).rem_euclid(1.0);
                ((k - 0.4) * 5.0 * u, (k / 0.25).min((1.0 - k) / 0.3).clamp(0.0, 1.0))
            }
            None => (0.0, 1.0),
        };
        let cloud = WHITE.with_alpha(0.95);
        match sky {
            Sky::Clear if day => self.sun(cx, cy, u * 4.6, turn),
            Sky::Clear => self.moon(cx, cy, u * 7.0),
            Sky::Partly => {
                if day {
                    self.sun(cx + 3.5 * u, cy - 3.2 * u, u * 3.6, turn);
                } else {
                    self.moon(cx + 4.5 * u, cy - 4.0 * u, u * 5.0);
                }
                self.cloud(cx - u + sway, cy + 2.4 * u, u * 0.88, cloud);
            }
            Sky::Cloudy => self.cloud(cx + sway, cy, u, cloud),
            Sky::Fog => {
                self.cloud(cx, cy - 3.0 * u, u * 0.85, cloud);
                for (i, half) in [6.0, 4.5].iter().enumerate() {
                    let y = cy + (4.0 + 3.0 * i as f64) * u;
                    let cx = if i == 0 { cx + sway } else { cx - sway };
                    self.segment((cx - half * u, y), (cx + half * u, y), 1.5 * u, cloud.with_alpha(0.7));
                }
            }
            Sky::Drizzle | Sky::Rain => {
                self.cloud(cx, cy - 2.6 * u, u * 0.9, cloud);
                let drop = Rgba::hex(0x7cd0ff);
                let long = if sky == Sky::Rain { 4.2 } else { 1.6 };
                for i in [-1.0, 0.0, 1.0] {
                    let (x, y) = (cx + i * 4.0 * u, cy + 4.4 * u);
                    let (down, seen) = fall(i, 1.1);
                    let (x, y) = (x - 0.28 * down, y + down);
                    self.segment((x + 0.6 * u, y), (x - 0.6 * u, y + long * u), 1.5 * u, drop.with_alpha(seen));
                }
            }
            Sky::Snow => {
                self.cloud(cx, cy - 2.6 * u, u * 0.9, cloud);
                for (dx, dy) in [(-4.0, 5.0), (0.0, 7.2), (4.0, 5.0)] {
                    let (down, seen) = fall(dx, 0.45);
                    let y = if motion.is_some() { cy + 5.6 * u + down } else { cy + dy * u };
                    self.disc(cx + dx * u, y, 1.15 * u, WHITE.with_alpha(seen));
                }
            }
            Sky::Storm => {
                self.cloud(cx, cy - 2.6 * u, u * 0.9, cloud);
                self.cr.new_path();
                for (dx, dy) in [(1.6, 1.8), (-2.6, 6.0), (-0.2, 6.0), (-1.4, 9.8), (3.0, 5.0), (0.6, 5.0)] {
                    self.cr.line_to(cx + dx * u, cy + dy * u);
                }
                self.cr.close_path();
                // Entre relámpagos, más apagado.
                self.set(YELLOW.with_alpha(motion.map_or(1.0, |t| 0.6 + 0.4 * lightning(t))));
                let _ = self.cr.fill();
            }
        }
    }

    fn sun(&self, cx: f64, cy: f64, r: f64, turn: f64) {
        self.disc(cx, cy, r, YELLOW);
        for i in 0..8 {
            let (s, c) = (turn + f64::from(i) * PI / 4.0).sin_cos();
            let (a, b) = (r * 1.5, r * 1.95);
            self.segment((cx + a * c, cy + a * s), (cx + b * c, cy + b * s), r * 0.32, YELLOW);
        }
    }

    fn moon(&self, cx: f64, cy: f64, r: f64) {
        self.cr.new_path();
        self.cr.arc(cx, cy, r, -0.35 * PI, 0.85 * PI);
        // El borde de dentro va de una punta a la otra.
        let (x0, y0) = (cx + r * (0.85 * PI).cos(), cy + r * (0.85 * PI).sin());
        let (x1, y1) = (cx + r * (-0.35 * PI).cos(), cy + r * (-0.35 * PI).sin());
        let bend = 0.62 * r;
        self.cr.curve_to(x0 + bend, y0 + 0.1 * r, x1 + 0.25 * r, y1 + bend + 0.2 * r, x1, y1);
        self.cr.close_path();
        self.set(Rgba::hex(0xf4f1dc));
        let _ = self.cr.fill();
    }

    /// Nube de unas 16 × 10 unidades.
    fn cloud(&self, cx: f64, cy: f64, u: f64, color: Rgba) {
        self.cr.new_path();
        let base = cy + 4.6 * u;
        self.cr.arc(cx - 4.6 * u, base - 3.1 * u, 3.1 * u, PI / 2.0, PI * 1.55);
        self.cr.arc(cx - 0.6 * u, cy - 1.4 * u, 4.5 * u, PI * 1.12, PI * 1.86);
        self.cr.arc(cx + 4.8 * u, base - 3.4 * u, 3.4 * u, PI * 1.45, PI * 2.5);
        self.cr.close_path();
        self.set(color);
        let _ = self.cr.fill();
    }

    /// Un portátil, de `size` de ancho.
    pub fn laptop(&self, cx: f64, cy: f64, size: f64, color: Rgba) {
        let u = size / 20.0;
        self.set(color);
        self.cr.set_line_width(1.4 * u);
        shape::squircle(self.cr, cx - 7.2 * u, cy - 6.4 * u, 14.4 * u, 10.4 * u, 1.8 * u);
        let _ = self.cr.stroke();
        self.segment((cx - 9.3 * u, cy + 5.4 * u), (cx + 9.3 * u, cy + 5.4 * u), 1.6 * u, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_cut_and_short_ones_measured() {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 300, 100).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        let pen = Pen::for_test(&cr, false);
        let style = Type::regular(12.0, pen.ink());
        let long = "Una frase bastante larga que no cabe en tan poco espacio";
        assert!(pen.measure(long, style.within(80.0)).0 <= 81.0);
        let one = pen.measure(long, style.within(80.0)).1;
        assert!(pen.measure(long, style.within(80.0).lines(3)).1 > one * 2.0);
        assert!(pen.text_fit(long, 0.0, 0.0, 60.0, style).0 <= 62.0);
        // Un icono que no existe no se dibuja.
        assert!(!pen.icon("no-existe", 0.0, 0.0, 16.0));
    }
}
