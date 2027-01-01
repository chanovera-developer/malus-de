//! Barra de iconos de Alt+Tab, calcada de la de macOS Tahoe.
//!
//! Todas las medidas salen de dos grabaciones de macOS a 3360×2100 (dos píxeles por punto): el cristal,
//! con su lente y su filo, está en `cc_glass::SwitcherGlass`; aquí, la disposición, los iconos, el rótulo
//! y los tiempos. Aparece y cambia de icono de golpe, y al soltar se funde entera.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI};
use std::time::{Duration, Instant};

use cairo::{Context, Format, ImageSurface, LinearGradient};
use malus_de_common::config::{DockAppConfig, DockIconAppearance};
use malus_de_common::i18n::{current_language, t};
use malus_de_common::icon_tile::{is_predominantly_light, solid_tile, Paper};
use malus_de_common::ipc::AppSwitcherItem;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            gles::{GlesFrame, GlesRenderer},
            utils::draw_render_elements,
            Color32F,
        },
    },
    utils::{Physical, Point, Rectangle, Size, Transform},
};

use crate::blur::GaussianBlur;
use crate::cc_glass::{SwitcherGlass, APPLE_CORNER, APPLE_CORNER_REACH};

// Medidas en puntos.
const HEIGHT: f64 = 176.0;
/// Del borde del panel al primer icono, igual a los lados que por arriba.
const INSET: f64 = 36.0;
const ICON: f64 = 104.0;
/// De un icono al siguiente.
const PITCH: f64 = 134.0;
const RADIUS: f64 = 58.3;
const ICON_RADIUS: f64 = 27.5;
/// Lo que sobresale del icono el hueco del elegido.
const SELECT_OUTSET: f64 = 8.0;
const SELECT_RADIUS: f64 = 33.5;
/// Línea base del rótulo, desde arriba.
const LABEL_BASELINE: f64 = 165.0;
const LABEL_SIZE: f64 = 13.15;
/// El rótulo va un poco a la izquierda del centro del icono, y en los extremos no pasa de estos márgenes.
const LABEL_SHIFT: f64 = -1.25;
const LABEL_MARGINS: [f64; 2] = [46.0, 48.5];
const LABEL_ASCENT: f64 = 14.0;
const LABEL_HEIGHT: f64 = 20.0;
const LABEL_ALPHA: f64 = 0.91;
/// Los títulos de ventana pueden ser larguísimos.
const LABEL_MAX: f64 = 320.0;
const SHADOW_SIGMA: f64 = 2.05;
const SHADOW_DROP: f64 = 1.5;
const SHADOW_ALPHA: f64 = 0.27;
/// Margen de la imagen del icono, para su sombra.
const ICON_PAD: f64 = 8.0;

/// Parte de la pantalla que puede ocupar; con más iconos, se encoge todo.
const MAX_WIDTH: f64 = 0.92;
/// Tamaño del icono dentro de su baldosa cuando no la trae, como en el Dock.
const GLYPH: f64 = 0.79;
const FADE_OUT: Duration = Duration::from_nanos(14 * 1_000_000_000 / 60);
const MAX_CACHED: usize = 96;

/// Dónde va cada cosa, en píxeles físicos de la pantalla.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    panel: Rectangle<i32, Physical>,
    count: usize,
    /// Píxeles por punto.
    unit: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Icon(usize),
    Panel,
    Outside,
}

impl Layout {
    fn new(screen: Size<i32, Physical>, scale: f64, count: usize) -> Self {
        let count = count.max(1);
        let width = PITCH * count as f64 + 2.0 * INSET - (PITCH - ICON);
        let unit = scale.min(screen.w as f64 * MAX_WIDTH / width);
        let (w, h) = ((width * unit).round() as i32, (HEIGHT * unit).round() as i32);
        let panel = Rectangle::new(((screen.w - w) / 2, (screen.h - h) / 2).into(), (w, h).into());
        Self { panel, count, unit }
    }

    fn icon(&self, index: usize) -> Rectangle<i32, Physical> {
        let side = (ICON * self.unit).round() as i32;
        let x = self.panel.loc.x + ((INSET + PITCH * index as f64) * self.unit).round() as i32;
        let y = self.panel.loc.y + (INSET * self.unit).round() as i32;
        Rectangle::new((x, y).into(), (side, side).into())
    }

    fn selection(&self, index: usize) -> Rectangle<i32, Physical> {
        let out = (SELECT_OUTSET * self.unit).round() as i32;
        let icon = self.icon(index);
        Rectangle::new(
            (icon.loc.x - out, icon.loc.y - out).into(),
            (icon.size.w + out * 2, icon.size.h + out * 2).into(),
        )
    }

    /// Ancho máximo del rótulo, en puntos.
    fn label_room(&self) -> f64 {
        (self.panel.size.w as f64 / self.unit - 32.0).min(LABEL_MAX)
    }

    /// Borde izquierdo de un rótulo de `width` puntos, en puntos desde el panel.
    fn label_x(&self, index: usize, width: f64) -> f64 {
        let panel = self.panel.size.w as f64 / self.unit;
        let [left, right] = [LABEL_MARGINS[0], panel - LABEL_MARGINS[1] - width];
        if left > right {
            return (panel - width) * 0.5;
        }
        let center = INSET + PITCH * index as f64 + ICON * 0.5 + LABEL_SHIFT;
        (center - width * 0.5).clamp(left, right)
    }

    fn hit(&self, point: Point<f64, Physical>) -> Hit {
        if !self.panel.to_f64().contains(point) {
            return Hit::Outside;
        }
        let x = (point.x - self.panel.loc.x as f64) / self.unit - (INSET - (PITCH - ICON) * 0.5);
        let index = (x / PITCH).floor();
        if index >= 0.0 && index < self.count as f64 {
            Hit::Icon(index as usize)
        } else {
            Hit::Panel
        }
    }
}

/// Nombre e icono de una aplicación.
#[derive(Debug, Clone)]
struct AppLook {
    name: String,
    icon: String,
    appearance: DockIconAppearance,
}

impl AppLook {
    /// El icono, el mismo que en el Dock si está anclada; el nombre, el de su lanzador, que viene
    /// traducido.
    fn find(item: &AppSwitcherItem, pinned: &[DockAppConfig]) -> Self {
        let app_id = item.app_id.as_str();
        let pinned = pinned.iter().find(|app| app.matchers.iter().any(|m| m.eq_ignore_ascii_case(app_id)));
        let launcher = malus_de_common::apps::application_for_window(app_id);
        let name = launcher
            .as_ref()
            .map(|app| app.name.clone())
            .or_else(|| pinned.map(|app| app.name.clone()))
            .or_else(|| app_id.rsplit('.').next().map(str::to_string))
            .filter(|name| !name.trim().is_empty() && name != "application-x-executable")
            .unwrap_or_else(|| {
                let title = item.title.trim();
                let title = if title == app_id { "" } else { title };
                if title.is_empty() { t("compositor.app_switcher.fallback_app").to_string() } else { title.to_string() }
            });
        let guessed = item.icon_name.clone().filter(|icon| !icon.is_empty());
        let icon = pinned
            .map(|app| app.icon.clone())
            .or_else(|| launcher.map(|app| app.icon))
            .filter(|icon| malus_de_common::apps::resolve_icon_file_path(icon).is_some())
            .or(guessed)
            .unwrap_or_default();
        Self { name, icon, appearance: pinned.map_or(DockIconAppearance::Auto, |app| app.icon_appearance) }
    }
}

/// Rótulo de cada ventana: el nombre de la aplicación o, si hay varias suyas, el título.
fn label_for(items: &[AppSwitcherItem], index: usize, name: &str) -> String {
    let item = &items[index];
    let title = item.title.trim();
    let several = items.iter().filter(|other| other.app_id == item.app_id).count() > 1;
    if several && !title.is_empty() && title != item.app_id {
        title.to_string()
    } else {
        name.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct IconKey {
    icon: String,
    /// Solo cuenta sin icono, para la inicial.
    initial: Option<char>,
    appearance: u8,
    side: i32,
}

#[derive(Debug, Clone)]
struct Label {
    buffer: MemoryRenderBuffer,
    /// Ancho del texto, en puntos.
    width: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Hidden,
    Open,
    Closing(Instant),
}

#[derive(Debug, Default)]
pub struct AppSwitcherBar {
    phase: Phase,
    /// Hay algo nuevo que dibujar.
    dirty: bool,
    output_name: Option<String>,
    /// Idioma con el que se leyeron los nombres.
    language: &'static str,
    apps: HashMap<String, AppLook>,
    /// Aspecto con el que se dibujaron los iconos.
    paper: Option<Paper>,
    icons: HashMap<IconKey, Option<MemoryRenderBuffer>>,
    labels: HashMap<(String, i32, i32, bool), Option<Label>>,
}

/// Lo que se dibuja en un fotograma.
pub struct BarFrame {
    glass: SwitcherGlass,
    elements: Vec<MemoryRenderBufferRenderElement<GlesRenderer>>,
}

impl AppSwitcherBar {
    pub fn open(&mut self, output_name: Option<String>) {
        self.phase = Phase::Open;
        self.output_name = output_name;
        self.dirty = true;
    }

    /// Empieza a fundirse; con lo que esté dibujado.
    pub fn close(&mut self, now: Instant) {
        if self.phase == Phase::Open {
            self.phase = Phase::Closing(now);
        }
    }

    pub fn clear(&mut self) {
        self.dirty |= self.phase != Phase::Hidden;
        self.phase = Phase::Hidden;
    }

    pub fn touch(&mut self) {
        self.dirty |= self.phase != Phase::Hidden;
    }

    /// Los iconos y nombres del Dock pueden haber cambiado.
    pub fn forget_apps(&mut self) {
        self.apps.clear();
        self.icons.clear();
        self.touch();
    }

    pub fn is_visible(&self) -> bool {
        self.phase != Phase::Hidden
    }

    pub fn is_closing(&self) -> bool {
        matches!(self.phase, Phase::Closing(_))
    }

    /// Hay que dibujar pronto. Con la barra abierta y quieta no hace falta.
    pub fn needs_frame(&self) -> bool {
        self.dirty || self.is_closing()
    }

    pub fn output_name(&self) -> Option<&str> {
        self.output_name.as_deref()
    }

    pub fn is_on_output(&self, name: &str) -> bool {
        self.is_visible() && self.output_name().is_none_or(|own| own == name)
    }

    /// Avanza el fundido. Devuelve si hay que repintar la pantalla.
    pub fn tick(&mut self, now: Instant) -> bool {
        if matches!(self.phase, Phase::Closing(since) if now.saturating_duration_since(since) >= FADE_OUT) {
            self.clear();
        }
        std::mem::take(&mut self.dirty)
    }

    fn alpha(&self, now: Instant) -> f32 {
        match self.phase {
            Phase::Hidden => 0.0,
            Phase::Open => 1.0,
            Phase::Closing(since) => {
                let t = now.saturating_duration_since(since).as_secs_f64() / FADE_OUT.as_secs_f64();
                (0.5 + 0.5 * (PI * t.min(1.0)).cos()) as f32
            }
        }
    }

    /// Lo que hay bajo `point`, en píxeles físicos de su pantalla.
    pub fn hit(&self, screen: Size<i32, Physical>, scale: f64, count: usize, point: Point<f64, Physical>) -> Hit {
        Layout::new(screen, scale, count).hit(point)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        renderer: &mut GlesRenderer,
        items: &[AppSwitcherItem],
        selected: usize,
        pinned: &[DockAppConfig],
        screen: Size<i32, Physical>,
        scale: f64,
        dark: bool,
        now: Instant,
    ) -> Option<BarFrame> {
        let alpha = self.alpha(now);
        if items.is_empty() || alpha <= 0.0 {
            return None;
        }
        let layout = Layout::new(screen, scale, items.len());
        let selected = selected.min(items.len() - 1);
        let keys = self.load(items, pinned, layout.icon(0).size.w, layout.unit, dark);

        let mut elements = Vec::with_capacity(items.len() + 1);
        let mut push = |at: Point<i32, Physical>, buffer: &MemoryRenderBuffer| {
            let element = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                at.to_f64(),
                buffer,
                Some(alpha),
                None,
                None,
                Kind::Unspecified,
            );
            elements.extend(element.ok());
        };
        let pad = (ICON_PAD * layout.unit).ceil() as i32;
        for (i, key) in keys.iter().enumerate() {
            if let Some(Some(buffer)) = self.icons.get(key) {
                let at = layout.icon(i).loc;
                push((at.x - pad, at.y - pad).into(), buffer);
            }
        }
        let text = label_for(items, selected, &self.apps[&items[selected].app_id].name);
        if let Some(label) = self.label(text, &layout, dark) {
            let x = layout.label_x(selected, label.width) * layout.unit;
            let y = (LABEL_BASELINE - LABEL_ASCENT) * layout.unit;
            let at = layout.panel.loc + Point::from((x.round() as i32, y.round() as i32));
            push(at, &label.buffer);
        }
        let unit = layout.unit as f32;
        let glass = SwitcherGlass {
            panel: layout.panel,
            radius: RADIUS as f32 * unit,
            selected: Some(layout.selection(selected)),
            select_radius: SELECT_RADIUS as f32 * unit,
            scale: unit,
            dark,
            opacity: malus_de_common::config::current_liquid_glass_scale() as f32,
            alpha,
        };
        Some(BarFrame { glass, elements })
    }

    /// Los iconos de `items` con `side` píxeles de lado, y el margen que lleva cada imagen.
    pub fn icons_at(
        &mut self,
        renderer: &mut GlesRenderer,
        items: &[AppSwitcherItem],
        pinned: &[DockAppConfig],
        side: i32,
        dark: bool,
        places: &[(Point<f64, Physical>, f32)],
    ) -> Vec<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let unit = side as f64 / ICON;
        let pad = (ICON_PAD * unit).ceil();
        let keys = self.load(items, pinned, side, unit, dark);
        let mut elements = Vec::with_capacity(items.len());
        for (key, (at, alpha)) in keys.iter().zip(places) {
            let Some(Some(buffer)) = self.icons.get(key) else { continue };
            let at = *at - Point::from((pad, pad));
            elements.extend(
                MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    at,
                    buffer,
                    Some(*alpha),
                    None,
                    None,
                    Kind::Unspecified,
                )
                .ok(),
            );
        }
        elements
    }

    /// Busca los nombres y dibuja los iconos que falten.
    fn load(
        &mut self,
        items: &[AppSwitcherItem],
        pinned: &[DockAppConfig],
        side: i32,
        unit: f64,
        dark: bool,
    ) -> Vec<IconKey> {
        let language = current_language().code();
        if self.language != language {
            self.language = language;
            self.apps.clear();
        }
        let paper = Paper::current(dark);
        if self.paper != Some(paper) || self.icons.len() > MAX_CACHED {
            self.paper = Some(paper);
            self.icons.clear();
        }
        let mut keys = Vec::with_capacity(items.len());
        let mut missing: Vec<IconKey> = Vec::new();
        for item in items {
            let app = self.apps.entry(item.app_id.clone()).or_insert_with(|| AppLook::find(item, pinned));
            let found = malus_de_common::apps::resolve_icon_file_path(&app.icon).is_some();
            let key = IconKey {
                icon: if found { app.icon.clone() } else { String::new() },
                initial: if found { None } else { app.name.chars().next() },
                appearance: app.appearance as u8,
                side,
            };
            if !self.icons.contains_key(&key) && !missing.contains(&key) {
                missing.push(key.clone());
            }
            keys.push(key);
        }
        // Decodificar un icono cuesta varios milisegundos: los que falten, a la vez.
        let threads = std::thread::available_parallelism().map_or(2, usize::from).min(6);
        let share = missing.len().div_ceil(threads).max(1);
        let drawn: Vec<Option<(Vec<u8>, i32)>> = std::thread::scope(|scope| {
            let jobs: Vec<_> = missing
                .chunks(share)
                .map(|keys| {
                    scope.spawn(move || {
                        keys.iter()
                            .map(|k| draw_icon(k, unit, &paper, dark))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().zip(missing.chunks(share)).flat_map(|(job, keys)| {
                job.join().unwrap_or_else(|_| keys.iter().map(|_| None).collect())
            }).collect()
        });
        for (key, image) in missing.into_iter().zip(drawn) {
            let buffer = image.map(|(bytes, size)| upload(&bytes, size, size));
            self.icons.insert(key, buffer);
        }
        keys
    }

    fn label(&mut self, text: String, layout: &Layout, dark: bool) -> Option<Label> {
        let room = layout.label_room();
        let key = (text, room.round() as i32, (layout.unit * 1000.0).round() as i32, dark);
        if self.labels.len() > MAX_CACHED {
            self.labels.clear();
        }
        self.labels.entry(key).or_insert_with_key(|key| draw_label(&key.0, room, layout.unit, dark)).clone()
    }
}

pub fn render(
    frame: &mut GlesFrame<'_, '_>,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    damage: &[Rectangle<i32, Physical>],
    blur: Option<&mut GaussianBlur>,
    bar: &BarFrame,
) {
    if let Some(blur) = blur {
        let _ = frame.with_context(|gl| blur.render_switcher_glass(gl, projection, screen, &bar.glass));
    } else {
        let v = if bar.glass.dark { 0.16 } else { 0.94 } * bar.glass.alpha;
        let whole = Rectangle::from_size(bar.glass.panel.size);
        let _ = frame.draw_solid(bar.glass.panel, &[whole], Color32F::new(v, v, v, bar.glass.alpha));
    }
    let _ = draw_render_elements(frame, 1.0, &bar.elements, damage);
}

fn upload(bytes: &[u8], width: i32, height: i32) -> MemoryRenderBuffer {
    let size = Size::from((width, height));
    MemoryRenderBuffer::from_slice(bytes, Fourcc::Argb8888, size, 1, Transform::Normal, None)
}

/// Contorno con las esquinas continuas de Apple.
fn apple_path(cr: &Context, x: f64, y: f64, side: f64, radius: f64) {
    let r = radius.min(side * 0.5 / APPLE_CORNER_REACH);
    cr.new_path();
    // Cada esquina se recorre con un cuarto de giro más que la anterior.
    for turn in 0..4 {
        let (sin, cos) = (FRAC_PI_2 * turn as f64).sin_cos();
        let half = side * 0.5;
        let at = |[u, v]: [f64; 2]| {
            // La curva va del borde de arriba al de la izquierda; aquí se recorre al revés.
            let (px, py) = (u * r - half, v * r - half);
            (x + half + px * cos - py * sin, y + half + px * sin + py * cos)
        };
        for (i, [d, c, b, a]) in APPLE_CORNER.into_iter().rev().enumerate() {
            let ((ax, ay), (bx, by), (cx, cy), (dx, dy)) = (at(a), at(b), at(c), at(d));
            if turn == 0 && i == 0 {
                cr.move_to(ax, ay);
            } else {
                cr.line_to(ax, ay);
            }
            cr.curve_to(bx, by, cx, cy, dx, dy);
        }
    }
    cr.close_path();
}

/// Pinta `image` llenando el cuadrado de lado `side`.
fn paint_scaled(cr: &Context, image: &ImageSurface, x: f64, y: f64, side: f64) -> Option<()> {
    let (w, h) = (image.width() as f64, image.height() as f64);
    let k = side / w.max(h);
    cr.save().ok()?;
    cr.translate(x + (side - w * k) * 0.5, y + (side - h * k) * 0.5);
    cr.scale(k, k);
    cr.set_source_surface(image, 0.0, 0.0).ok()?;
    cr.source().set_filter(cairo::Filter::Good);
    cr.paint().ok()?;
    cr.restore().ok()
}

fn bgra_surface(data: Vec<u8>, width: i32, height: i32) -> Option<ImageSurface> {
    ImageSurface::create_for_data(data, Format::ARgb32, width, height, width * 4).ok()
}

/// Un icono con su baldosa y su sombra. Devuelve los píxeles y el lado de la imagen.
fn draw_icon(key: &IconKey, unit: f64, paper: &Paper, dark: bool) -> Option<(Vec<u8>, i32)> {
    let pad = (ICON_PAD * unit).ceil() as i32;
    let size = key.side + pad * 2;
    let side = key.side as f64;
    let origin = pad as f64;
    let surface = ImageSurface::create(Format::ARgb32, size, size).ok()?;
    {
        let cr = Context::new(&surface).ok()?;
        // Algo mayor de lo justo: a las baldosas se les quita el margen transparente.
        let load = (side * 1.25).ceil() as i32;
        let pixbuf = malus_de_common::apps::resolve_icon_file_path(&key.icon)
            .and_then(|path| gdk_pixbuf::Pixbuf::from_file_at_scale(path, load, load, true).ok());
        let (w, h) = pixbuf.as_ref().map_or((0, 0), |p| (p.width(), p.height()));
        let raw = pixbuf.as_ref().map(|p| (p.read_pixel_bytes(), p.n_channels() as usize, p.rowstride() as usize));
        let tile = raw
            .as_ref()
            .filter(|_| key.appearance == DockIconAppearance::Auto as u8)
            .and_then(|(px, channels, stride)| {
                solid_tile(px, w as usize, h as usize, *channels, *stride, *channels >= 4)
            });
        let radius = ICON_RADIUS * unit;
        if let Some(tile) = tile {
            let (w, h) = (tile.width as i32, tile.height as i32);
            let bgra = if let Some(kind) = malus_de_common::icon_tile::dynamic_tile_kind(&key.icon) {
                malus_de_common::icon_tile::style_dynamic_tile_bgra(kind, &tile.bgra, dark)
            } else {
                tile.bgra
            };
            let image = bgra_surface(bgra, w, h)?;
            apple_path(&cr, origin, origin, side, radius);
            cr.clip();
            // La baldosa es casi cuadrada: se ajusta a los dos lados.
            cr.translate(origin, origin);
            cr.scale(side / w as f64, side / h as f64);
            cr.set_source_surface(&image, 0.0, 0.0).ok()?;
            cr.source().set_extend(cairo::Extend::Pad);
            cr.paint().ok()?;
        } else {
            let native = key.appearance == DockIconAppearance::Native as u8 && raw.is_some();
            if !native {
                let predominantly_light = raw.as_ref().is_some_and(|(px, channels, stride)| {
                    is_predominantly_light(
                        px,
                        w as usize,
                        h as usize,
                        *channels,
                        *stride,
                        *channels >= 4,
                    )
                });
                let icon_paper = Paper::for_app_icon(&key.icon, dark, predominantly_light);
                apple_path(&cr, origin, origin, side, radius);
                paint_paper(&cr, &icon_paper, origin, side).ok()?;
            }
            if let Some((px, channels, stride)) = raw {
                let image = bgra_surface(premultiplied(&px, w as usize, h as usize, channels, stride), w, h)?;
                let glyph = if native { side } else { side * GLYPH };
                let gap = origin + (side - glyph) * 0.5;
                paint_scaled(&cr, &image, gap, gap, glyph)?;
            } else if let Some(initial) = key.initial {
                paint_initial(&cr, initial, paper, origin, side)?;
            }
        }
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let mut surface = surface;
    let data = surface.data().ok()?;
    let row = size as usize * 4;
    let mut bytes = Vec::with_capacity(row * size as usize);
    for line in data.chunks(stride).take(size as usize) {
        bytes.extend_from_slice(&line[..row]);
    }
    drop(data);
    add_shadow(&mut bytes, size as usize, unit);
    Some((bytes, size))
}

fn paint_paper(cr: &Context, paper: &Paper, origin: f64, side: f64) -> Result<(), cairo::Error> {
    let fill = LinearGradient::new(0.0, origin, 0.0, origin + side);
    for (at, [r, g, b, a]) in [0.0, 1.0].into_iter().zip(paper.fill) {
        fill.add_color_stop_rgba(at, r, g, b, a);
    }
    cr.set_source(&fill)?;
    cr.fill_preserve()?;
    if let Some(top) = paper.sheen {
        let sheen = LinearGradient::new(0.0, origin, 0.0, origin + side);
        for (at, a) in [(0.0, top), (0.5, 0.04), (1.0, 0.0)] {
            sheen.add_color_stop_rgba(at, 1.0, 1.0, 1.0, a);
        }
        cr.set_source(&sheen)?;
        cr.fill_preserve()?;
    }
    if let Some(alpha) = paper.border {
        cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
        cr.set_line_width(1.0);
        cr.stroke()?;
    }
    cr.new_path();
    Ok(())
}

/// La inicial del nombre, para las aplicaciones sin icono.
fn paint_initial(cr: &Context, initial: char, paper: &Paper, origin: f64, side: f64) -> Option<()> {
    let [r, g, b, _] = paper.fill[1];
    let v = if 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.5 { 0.25 } else { 0.92 };
    let text = initial.to_uppercase().to_string();
    cr.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    crate::ssd::apply_macos_font_options(cr);
    cr.set_font_size(side * 0.5);
    let ext = cr.text_extents(&text).ok()?;
    cr.set_source_rgb(v, v, v);
    let middle = origin + side * 0.5;
    cr.move_to(
        middle - ext.width() * 0.5 - ext.x_bearing(),
        middle - ext.height() * 0.5 - ext.y_bearing(),
    );
    cr.show_text(&text).ok()
}

fn premultiplied(px: &[u8], w: usize, h: usize, channels: usize, stride: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for c in px[y * stride..].chunks_exact(channels).take(w) {
            let a = if channels >= 4 { c[3] } else { 255 };
            let mul = |v: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
            out.extend([mul(c[2]), mul(c[1]), mul(c[0]), a]);
        }
    }
    out
}

/// Pone debajo de la imagen (cuadrada, premultiplicada) su propia sombra.
fn add_shadow(bytes: &mut [u8], size: usize, unit: f64) {
    let sigma = SHADOW_SIGMA * unit;
    let reach = (sigma * 3.0).ceil() as i32;
    let mut kernel: Vec<f32> = (-reach..=reach).map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp() as f32).collect();
    let total: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= total);
    let blurred = |src: &[f32], step: usize, line: usize| {
        let mut out = vec![0.0f32; src.len()];
        for a in 0..size {
            for b in 0..size {
                let mut acc = 0.0;
                for (k, weight) in kernel.iter().enumerate() {
                    let at = b as i32 + k as i32 - reach;
                    if at >= 0 && (at as usize) < size {
                        acc += weight * src[a * line + at as usize * step];
                    }
                }
                out[a * line + b * step] = acc;
            }
        }
        out
    };
    let alpha: Vec<f32> = bytes.chunks_exact(4).map(|p| f32::from(p[3])).collect();
    let shade = blurred(&blurred(&alpha, 1, size), size, 1);
    let drop = (SHADOW_DROP * unit).round() as usize;
    for (i, p) in bytes.chunks_exact_mut(4).enumerate() {
        if let Some(from) = i.checked_sub(drop * size) {
            let below = shade[from] * SHADOW_ALPHA as f32 * (1.0 - f32::from(p[3]) / 255.0);
            p[3] = (f32::from(p[3]) + below).round().min(255.0) as u8;
        }
    }
}

fn draw_label(text: &str, room: f64, unit: f64, dark: bool) -> Option<Label> {
    let font = |cr: &Context| {
        cr.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        crate::ssd::apply_macos_font_options(cr);
        cr.set_font_size(LABEL_SIZE * unit);
    };
    let probe = ImageSurface::create(Format::ARgb32, 1, 1).ok()?;
    let cr = Context::new(&probe).ok()?;
    font(&cr);
    let text = crate::app_switcher::fit_text_to_width(&cr, text, room * unit);
    let ext = cr.text_extents(&text).ok()?;
    let (w, h) = (ext.width().ceil() as i32 + 2, (LABEL_HEIGHT * unit).ceil() as i32);
    let surface = ImageSurface::create(Format::ARgb32, w.max(1), h).ok()?;
    {
        let cr = Context::new(&surface).ok()?;
        font(&cr);
        let v = if dark { 1.0 } else { 0.0 };
        cr.set_source_rgba(v, v, v, LABEL_ALPHA);
        cr.move_to(1.0 - ext.x_bearing(), LABEL_ASCENT * unit);
        cr.show_text(&text).ok()?;
    }
    surface.flush();
    let mut surface = surface;
    let data = surface.data().ok()?;
    // Las filas de `ARgb32` no llevan relleno.
    Some(Label { buffer: upload(&data, w.max(1), h), width: w as f64 / unit })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, app_id: &str, title: &str) -> AppSwitcherItem {
        AppSwitcherItem {
            window_id: id,
            app_id: app_id.into(),
            title: title.into(),
            icon_name: None,
            is_minimized: false,
            on_screen: true,
            fullscreen: false,
        }
    }

    /// Las posiciones medidas en las grabaciones: seis iconos en 3360×2100 a dos píxeles por punto.
    #[test]
    fn six_icons_land_where_macos_puts_them() {
        let layout = Layout::new((3360, 2100).into(), 2.0, 6);
        assert_eq!(layout.panel, Rectangle::new((834, 874).into(), (1692, 352).into()));
        assert_eq!(layout.icon(0), Rectangle::new((906, 946).into(), (208, 208).into()));
        assert_eq!(layout.icon(5).loc.x - layout.icon(0).loc.x, 5 * 268);
        assert_eq!(layout.selection(0), Rectangle::new((890, 930).into(), (240, 240).into()));
        let right = layout.panel.loc.x + layout.panel.size.w;
        assert_eq!(right - (layout.icon(5).loc.x + 208), 72);
    }

    #[test]
    fn one_icon_makes_a_square_and_many_shrink_to_fit() {
        let one = Layout::new((1920, 1080).into(), 1.0, 1);
        assert_eq!((one.panel.size.w, one.panel.size.h), (176, 176));
        let many = Layout::new((1920, 1080).into(), 1.0, 40);
        assert!(many.panel.size.w <= (1920.0 * MAX_WIDTH) as i32 + 1 && many.unit < 1.0);
        let last = many.icon(39);
        assert!(last.loc.x + last.size.w < many.panel.loc.x + many.panel.size.w);
    }

    #[test]
    fn pointer_picks_icons_and_tells_the_panel_from_outside() {
        let layout = Layout::new((1920, 1080).into(), 1.0, 3);
        let middle = |i| {
            let r = layout.icon(i);
            Point::from((r.loc.x as f64 + 52.0, r.loc.y as f64 + 52.0))
        };
        for i in 0..3 {
            assert_eq!(layout.hit(middle(i)), Hit::Icon(i));
        }
        let corner = layout.panel.loc.to_f64();
        assert_eq!(layout.hit((corner.x + 3.0, corner.y + 80.0).into()), Hit::Panel);
        assert_eq!(layout.hit((corner.x - 3.0, corner.y + 80.0).into()), Hit::Outside);
    }

    #[test]
    fn labels_follow_the_icon_but_stay_inside_the_panel() {
        let layout = Layout::new((3360, 2100).into(), 2.0, 6);
        let center = |i| 36.0 + 134.0 * i as f64 + 52.0;
        assert!((layout.label_x(2, 40.0) + 20.0 - center(2) + 1.25).abs() < 1e-9);
        assert_eq!(layout.label_x(0, 168.5), 46.0);
        assert_eq!(layout.label_x(5, 157.5), 846.0 - 48.5 - 157.5);
        let one = Layout::new((1920, 1080).into(), 1.0, 1);
        assert_eq!(one.label_x(0, 140.0), 18.0);
    }

    #[test]
    fn label_is_the_title_only_with_several_windows_of_one_app() {
        let items = [item(1, "a", "Uno"), item(2, "a", "Dos"), item(3, "b", "Tres")];
        assert_eq!(label_for(&items, 1, "App"), "Dos");
        assert_eq!(label_for(&items, 2, "App"), "App");
    }

    #[test]
    fn only_asks_for_frames_when_something_changes() {
        let start = Instant::now();
        let mut bar = AppSwitcherBar::default();
        assert!(!bar.needs_frame());
        bar.open(Some("DP-1".into()));
        assert!(bar.is_on_output("DP-1") && !bar.is_on_output("DP-2"));
        assert!(bar.needs_frame() && bar.tick(start));
        assert!(!bar.needs_frame() && !bar.tick(start));
        bar.touch();
        assert!(bar.tick(start));
        bar.close(start);
        assert!(bar.needs_frame());
        assert_eq!(bar.alpha(start), 1.0);
        assert!((bar.alpha(start + FADE_OUT / 2) - 0.5).abs() < 0.01);
        assert!(!bar.tick(start + FADE_OUT / 2) && bar.is_visible());
        // El fotograma que la borra.
        assert!(bar.tick(start + FADE_OUT) && !bar.is_visible() && !bar.needs_frame());
        // Abrirla durante el fundido la devuelve entera.
        bar.open(None);
        bar.close(start);
        bar.open(None);
        assert_eq!(bar.alpha(start + FADE_OUT), 1.0);
    }

    #[test]
    fn icons_carry_their_shadow_and_apple_corners() {
        let paper = Paper { fill: [[1.0; 4]; 2], sheen: None, border: None };
        let key = IconKey { icon: String::new(), initial: Some('m'), appearance: 0, side: 104 };
        let (px, size) = draw_icon(&key, 1.0, &paper, false).unwrap();
        assert_eq!((size, px.len()), (120, 120 * 120 * 4));
        let at = |x: usize, y: usize| [0, 1, 2, 3].map(|c| px[(y * 120 + x) * 4 + c]);
        assert_eq!(at(60, 12), [255; 4]);
        assert!(at(9, 9)[3] < 40, "esquina recortada");
        // Fuera, solo sombra: más abajo que arriba.
        let (above, below) = (at(60, 5), at(60, 114));
        assert_eq!((above[0], below[0]), (0, 0));
        assert!(below[3] > above[3] && below[3] > 10);
    }

    /// Sobre un gris liso, el cristal da los tonos medidos en macOS, no toca lo de fuera y se funde.
    #[test]
    #[ignore = "necesita una gráfica"]
    fn glass_has_the_measured_tones() {
        use smithay::backend::allocator::gbm::GbmDevice;
        use smithay::backend::egl::{EGLContext, EGLDisplay};
        use smithay::backend::renderer::gles::GlesTexture;
        use smithay::backend::renderer::{Bind, ExportMem, Frame, Offscreen, Renderer};

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
        let mut blur = renderer.with_context(GaussianBlur::new).unwrap().unwrap();
        let screen: Size<i32, Physical> = (1000, 600).into();
        let layout = Layout::new(screen, 2.0, 2);
        let selection = layout.selection(1);
        for alpha in [1.0, 0.5] {
            let glass = SwitcherGlass {
                panel: layout.panel,
                radius: RADIUS as f32 * 2.0,
                selected: Some(selection),
                select_radius: SELECT_RADIUS as f32 * 2.0,
                scale: 2.0,
                dark: false,
                opacity: 1.0,
                alpha,
            };
            let mut target: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, (1000, 600).into()).unwrap();
            let mut bound = renderer.bind(&mut target).unwrap();
            let mut frame = renderer.render(&mut bound, screen, Transform::Normal).unwrap();
            let full = [Rectangle::from_size(screen)];
            frame.clear(Color32F::new(0.5, 0.5, 0.5, 1.0), &full).unwrap();
            let p = *frame.projection();
            render(&mut frame, &p, screen, &full, Some(&mut blur), &BarFrame { glass, elements: Vec::new() });
            let _ = frame.finish().unwrap();
            let copy = renderer.copy_framebuffer(&bound, Rectangle::from_size((1000, 600).into()), Fourcc::Abgr8888).unwrap();
            let px = renderer.map_texture(&copy).unwrap();
            let expect = |x: i32, y: i32, want: f32| {
                let got = f32::from(px[(y * 1000 + x) as usize * 4]) / 255.0;
                let want = 0.5 + (want - 0.5) * alpha;
                assert!((got - want).abs() < 0.006, "({x}, {y}) con alfa {alpha}: {got} y no {want}");
            };
            let tone = 0.769 * 0.5 + 0.1264;
            let middle = layout.panel.loc.y + layout.panel.size.h / 2;
            expect(layout.icon(0).loc.x + 104, middle, tone);
            expect(selection.loc.x + 120, middle, 0.9 * tone - 0.169);
            expect(layout.panel.loc.x - 6, middle, 0.5);
            // La esquina queda fuera del contorno.
            expect(layout.panel.loc.x + 6, layout.panel.loc.y + 6, 0.5);
        }
    }
}
