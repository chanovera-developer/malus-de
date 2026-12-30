//! Esquina flotante de «Nota rápida» al acercar el cursor a una esquina activa configurada con
//! `HotCornerAction::QuickNote` (estilo macOS): asoma una vista en miniatura de la última nota
//! desde esa esquina y, al hacer clic sobre ella, abre `malus-de-notes --quick`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cairo::{Context, FontSlant, FontWeight, Format, ImageSurface};
use serde::Deserialize;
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
        },
    },
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
};

use crate::canopy_visual::{path_superellipse_rect, SQUIRCLE_EXPONENT};

/// Parte visible de la tarjeta asomada desde la esquina (en píxeles lógicos).
const PEEK_VISIBLE: f64 = 54.0;
/// Tamaño total del cuerpo dibujado de la tarjeta (sobresale 14 px fuera del borde para que
/// solo la esquina interior sea redondeada y el borde exterior quede pegado a la pantalla).
const CARD_SIZE: f64 = 68.0;
/// Radio squircle de la esquina interior de la tarjeta.
const CARD_RADIUS: f64 = 14.0;
/// Margen interior reservado para la sombra suave en los dos lados visibles.
const SHADOW_PAD: f64 = 18.0;
/// Desplazamiento diagonal fuera de la pantalla cuando está oculta.
const SLIDE_DISTANCE: f64 = 62.0;
/// Empuje adicional al pasar el cursor encima de la esquina asomada.
const HOVER_POP: f64 = 3.0;
/// Zona (desde la esquina) en la que la esquina permanece visible mientras el usuario decide pulsar.
const KEEP_ALIVE_EXTENT: i32 = 96;
/// Zona clicable desde la esquina para abrir Nota rápida.
const HIT_EXTENT: i32 = 66;

const SLIDE_IN: Duration = Duration::from_millis(165);
const SLIDE_OUT: Duration = Duration::from_millis(145);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "tl" => Some(Self::TopLeft),
            "tr" => Some(Self::TopRight),
            "bl" => Some(Self::BottomLeft),
            "br" => Some(Self::BottomRight),
            _ => None,
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::TopLeft => "tl",
            Self::TopRight => "tr",
            Self::BottomLeft => "bl",
            Self::BottomRight => "br",
        }
    }

    /// Rectángulo lógico global de lado `extent` apoyado en esta esquina del monitor.
    pub fn corner_rect(self, output_geo: Rectangle<i32, Logical>, extent: i32) -> Rectangle<i32, Logical> {
        let w = extent.min(output_geo.size.w);
        let h = extent.min(output_geo.size.h);
        let x = match self {
            Self::TopLeft | Self::BottomLeft => output_geo.loc.x,
            Self::TopRight | Self::BottomRight => output_geo.loc.x + output_geo.size.w - w,
        };
        let y = match self {
            Self::TopLeft | Self::TopRight => output_geo.loc.y,
            Self::BottomLeft | Self::BottomRight => output_geo.loc.y + output_geo.size.h - h,
        };
        Rectangle::new(Point::from((x, y)), Size::from((w, h)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NoteSnippet {
    first_line: String,
    second_line: String,
    is_check: bool,
    checked: bool,
}

impl Default for NoteSnippet {
    fn default() -> Self {
        Self {
            first_line: malus_de_common::i18n::t("notes.menu_new").to_string(),
            second_line: String::new(),
            is_check: false,
            checked: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    corner: Corner,
    dark: bool,
    scale_milli: i32,
    rev: u64,
}

struct ActivePeek {
    output_name: String,
    corner: Corner,
    showing: bool,
    progress: f64,
    last_tick: Instant,
    hovered: bool,
    snippet: NoteSnippet,
    snippet_rev: u64,
}

/// Estado de la esquina flotante de Nota rápida en el compositor.
pub struct QuickNotePeek {
    active: Option<ActivePeek>,
    swallow_release: bool,
    just_closed: bool,
    rev_counter: u64,
    cache: Option<(CacheKey, MemoryRenderBuffer)>,
}

impl Default for QuickNotePeek {
    fn default() -> Self {
        Self {
            active: None,
            swallow_release: false,
            just_closed: false,
            rev_counter: 0,
            cache: None,
        }
    }
}

pub struct PeekFrame {
    element: MemoryRenderBufferRenderElement<GlesRenderer>,
}

impl QuickNotePeek {
    /// Muestra (o mantiene visible) la esquina en `output_name` / `corner`.
    pub fn show(&mut self, output_name: &str, corner: Corner, now: Instant) {
        if let Some(active) = self.active.as_mut() {
            if active.output_name == output_name && active.corner == corner {
                active.showing = true;
                active.last_tick = now;
                return;
            }
        }
        self.rev_counter = self.rev_counter.wrapping_add(1);
        let snippet = load_last_note_snippet();
        self.active = Some(ActivePeek {
            output_name: output_name.to_string(),
            corner,
            showing: true,
            progress: 0.0,
            last_tick: now,
            hovered: true,
            snippet,
            snippet_rev: self.rev_counter,
        });
    }

    /// Inicia el repliegue animado hacia la esquina.
    pub fn dismiss_animated(&mut self, now: Instant) {
        if let Some(active) = self.active.as_mut() {
            if active.showing {
                active.showing = false;
                active.hovered = false;
                active.last_tick = now;
            }
        }
    }

    /// Oculta de inmediato (por ejemplo, al pulsarla o al bloquear la sesión).
    pub fn hide_immediate(&mut self) {
        if self.active.take().is_some() {
            self.just_closed = true;
        }
    }

    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub fn is_showing_at(&self, output_name: &str, corner: Corner) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.showing && a.output_name == output_name && a.corner == corner)
    }

    pub fn active_target(&self) -> Option<(&str, Corner)> {
        self.active.as_ref().map(|a| (a.output_name.as_str(), a.corner))
    }

    /// Actualiza si el puntero está dentro de la zona de permanencia/clic. Devuelve `true`
    /// si el puntero sigue dentro de la zona de permanencia.
    pub fn update_pointer(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        point: Point<f64, Logical>,
        now: Instant,
    ) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        let keep = active.corner.corner_rect(output_geo, KEEP_ALIVE_EXTENT).to_f64();
        let inside_keep = keep.contains(point);
        if inside_keep {
            let hit = active.corner.corner_rect(output_geo, HIT_EXTENT).to_f64();
            active.hovered = hit.contains(point);
            if !active.showing {
                active.showing = true;
                active.last_tick = now;
            }
        } else if active.showing {
            active.showing = false;
            active.hovered = false;
            active.last_tick = now;
        }
        inside_keep
    }

    /// ¿El clic en `point` cae sobre la esquina visible?
    pub fn hit_test(&self, output_geo: Rectangle<i32, Logical>, point: Point<f64, Logical>) -> bool {
        let Some(active) = self.active.as_ref() else {
            return false;
        };
        if active.progress < 0.15 {
            return false;
        }
        active
            .corner
            .corner_rect(output_geo, HIT_EXTENT)
            .to_f64()
            .contains(point)
    }

    pub fn set_swallow_release(&mut self, swallow: bool) {
        self.swallow_release = swallow;
    }

    pub fn take_swallow_release(&mut self) -> bool {
        std::mem::take(&mut self.swallow_release)
    }

    /// Avanza la animación de entrada o salida.
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        let dt = now.saturating_duration_since(active.last_tick).as_secs_f64();
        active.last_tick = now;
        if active.showing {
            if active.progress < 1.0 {
                active.progress = (active.progress + dt / SLIDE_IN.as_secs_f64()).min(1.0);
                return true;
            }
            false
        } else {
            active.progress = (active.progress - dt / SLIDE_OUT.as_secs_f64()).max(0.0);
            if active.progress <= 0.001 {
                self.active = None;
                self.just_closed = true;
            }
            true
        }
    }

    pub fn needs_tick(&self) -> bool {
        self.just_closed
            || self.active.as_ref().is_some_and(|a| {
                if a.showing { a.progress < 1.0 } else { a.progress > 0.0 }
            })
    }

    pub fn take_just_closed(&mut self) -> bool {
        std::mem::take(&mut self.just_closed)
    }

    pub fn should_render_on_output(&self, output_name: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.output_name == output_name && a.progress > 0.001)
    }

    pub fn prepare_frame(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output_geo: Rectangle<i32, Logical>,
        scale: f64,
        dark: bool,
    ) -> Option<PeekFrame> {
        let active = self.active.as_ref()?;
        if active.output_name != output_name || active.progress <= 0.001 {
            return None;
        }
        let scale = scale.max(1.0);
        let key = CacheKey {
            corner: active.corner,
            dark,
            scale_milli: (scale * 1000.0).round() as i32,
            rev: active.snippet_rev,
        };
        let needs_rebuild = self.cache.as_ref().is_none_or(|(k, _)| *k != key);
        if needs_rebuild {
            let buf = render_peek_buffer(active.corner, dark, scale, &active.snippet)?;
            self.cache = Some((key, buf));
        }
        let (_, buf) = self.cache.as_ref()?;

        let eased = ease_out_cubic(active.progress);
        let hover_boost = if active.hovered && active.showing { HOVER_POP } else { 0.0 };
        let slide_off = (1.0 - eased) * SLIDE_DISTANCE - hover_boost;
        let overhang = CARD_SIZE - PEEK_VISIBLE;

        let (lx, ly) = match active.corner {
            Corner::BottomRight => (
                output_geo.size.w as f64 - PEEK_VISIBLE - SHADOW_PAD + slide_off,
                output_geo.size.h as f64 - PEEK_VISIBLE - SHADOW_PAD + slide_off,
            ),
            Corner::BottomLeft => (
                -overhang - slide_off,
                output_geo.size.h as f64 - PEEK_VISIBLE - SHADOW_PAD + slide_off,
            ),
            Corner::TopRight => (
                output_geo.size.w as f64 - PEEK_VISIBLE - SHADOW_PAD + slide_off,
                -overhang - slide_off,
            ),
            Corner::TopLeft => (-overhang - slide_off, -overhang - slide_off),
        };
        let loc = Point::<i32, Physical>::from(((lx * scale).round() as i32, (ly * scale).round() as i32));
        let alpha = (active.progress * 1.6).clamp(0.0, 1.0) as f32;
        let element = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            loc.to_f64(),
            buf,
            Some(alpha),
            None,
            None,
            Kind::Unspecified,
        )
        .ok()?;
        Some(PeekFrame { element })
    }
}

pub fn render_peek_frame(
    frame: &mut GlesFrame<'_, '_>,
    damage: &[Rectangle<i32, Physical>],
    peek: &PeekFrame,
) {
    let _ = draw_render_elements(frame, 1.0, std::slice::from_ref(&peek.element), damage);
}

fn ease_out_cubic(t: f64) -> f64 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn render_peek_buffer(
    corner: Corner,
    dark: bool,
    scale: f64,
    snippet: &NoteSnippet,
) -> Option<MemoryRenderBuffer> {
    let total_logical = CARD_SIZE + SHADOW_PAD;
    let w_phys = (total_logical * scale).round().max(1.0) as i32;
    let h_phys = w_phys;

    let mut surface = ImageSurface::create(Format::ARgb32, w_phys, h_phys).ok()?;
    {
        let cr = Context::new(&surface).ok()?;
        cr.scale(scale, scale);

        let card_x = match corner {
            Corner::BottomRight | Corner::TopRight => SHADOW_PAD,
            Corner::BottomLeft | Corner::TopLeft => 0.0,
        };
        let card_y = match corner {
            Corner::BottomRight | Corner::BottomLeft => SHADOW_PAD,
            Corner::TopRight | Corner::TopLeft => 0.0,
        };

        // 1. Sombra suave multicapa alrededor de la esquina interior.
        for (spread, alpha) in [(11.0, 0.035), (7.5, 0.055), (4.5, 0.08), (2.0, 0.11)] {
            let sx = card_x - spread * 0.5;
            let sy = card_y - spread * 0.45;
            let sw = CARD_SIZE + spread;
            let sh = CARD_SIZE + spread;
            path_superellipse_rect(&cr, sx, sy, sw, sh, CARD_RADIUS + spread * 0.45, SQUIRCLE_EXPONENT);
            cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
            let _ = cr.fill();
        }

        // 2. Hoja de la nota (papel blanco en modo claro, grafito cálido en modo oscuro).
        path_superellipse_rect(&cr, card_x, card_y, CARD_SIZE, CARD_SIZE, CARD_RADIUS, SQUIRCLE_EXPONENT);
        if dark {
            cr.set_source_rgba(0.135, 0.135, 0.145, 0.98);
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.99);
        }
        let _ = cr.fill_preserve();

        // 3. Vista en miniatura recortada al interior de la tarjeta.
        let _ = cr.save();
        cr.clip();
        draw_miniature_note(&cr, corner, card_x, card_y, dark, snippet);
        let _ = cr.restore();

        // 4. Filo interior nítido.
        path_superellipse_rect(
            &cr,
            card_x + 0.5,
            card_y + 0.5,
            CARD_SIZE - 1.0,
            CARD_SIZE - 1.0,
            CARD_RADIUS,
            SQUIRCLE_EXPONENT,
        );
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.12);
        }
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    }

    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    let row_bytes = (w_phys as usize) * 4;
    let mut packed = Vec::with_capacity(row_bytes * h_phys as usize);
    for y in 0..(h_phys as usize) {
        let start = y * stride;
        packed.extend_from_slice(&data[start..start + row_bytes]);
    }

    Some(MemoryRenderBuffer::from_slice(
        &packed,
        Fourcc::Argb8888,
        Size::from((w_phys, h_phys)),
        1,
        Transform::Normal,
        None,
    ))
}

/// Dibuja la miniatura de la última nota (casilla opcional + 2 líneas de texto) dentro del área
/// visible de 54 × 54 px de la esquina.
fn draw_miniature_note(
    cr: &Context,
    corner: Corner,
    card_x: f64,
    card_y: f64,
    dark: bool,
    snippet: &NoteSnippet,
) {
    let overhang = CARD_SIZE - PEEK_VISIBLE;
    let vis_x = match corner {
        Corner::BottomRight | Corner::TopRight => card_x,
        Corner::BottomLeft | Corner::TopLeft => card_x + overhang,
    };
    let vis_y = match corner {
        Corner::BottomRight | Corner::BottomLeft => card_y,
        Corner::TopRight | Corner::TopLeft => card_y + overhang,
    };

    let text_color = if dark {
        (0.84, 0.84, 0.87, 0.92)
    } else {
        (0.22, 0.22, 0.24, 0.92)
    };
    let dim_color = if dark {
        (0.62, 0.62, 0.66, 0.85)
    } else {
        (0.42, 0.42, 0.45, 0.85)
    };

    let mut x = vis_x + 9.0;
    let y1 = vis_y + 22.0;

    // Pequeña línea sutil de fecha arriba, como en Notas.
    cr.set_source_rgba(dim_color.0, dim_color.1, dim_color.2, 0.22);
    cr.set_line_width(1.5);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.move_to(vis_x + 15.0, vis_y + 10.5);
    cr.line_to(vis_x + 42.0, vis_y + 10.5);
    let _ = cr.stroke();

    if snippet.is_check {
        let r = 3.8;
        let cx = x + r;
        let cy = y1 - 2.6;
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        if snippet.checked {
            cr.set_source_rgba(0.94, 0.68, 0.15, 1.0);
            let _ = cr.fill();
            cr.set_source_rgba(0.12, 0.12, 0.13, 0.95);
            cr.set_line_width(1.1);
            cr.move_to(cx - 1.8, cy + 0.1);
            cr.line_to(cx - 0.4, cy + 1.5);
            cr.line_to(cx + 2.0, cy - 1.5);
            let _ = cr.stroke();
        } else {
            cr.set_source_rgba(dim_color.0, dim_color.1, dim_color.2, 0.65);
            cr.set_line_width(0.95);
            let _ = cr.stroke();
        }
        x += r * 2.0 + 4.0;
    }

    cr.select_font_face(
        "sans-serif",
        FontSlant::Normal,
        if snippet.is_check { FontWeight::Normal } else { FontWeight::Bold },
    );
    cr.set_font_size(8.2);
    cr.set_source_rgba(text_color.0, text_color.1, text_color.2, text_color.3);
    cr.move_to(x, y1);
    let _ = cr.show_text(&snippet.first_line);

    if !snippet.second_line.is_empty() {
        cr.select_font_face("sans-serif", FontSlant::Normal, FontWeight::Normal);
        cr.set_font_size(7.6);
        cr.set_source_rgba(dim_color.0, dim_color.1, dim_color.2, dim_color.3);
        cr.move_to(x, y1 + 11.5);
        let _ = cr.show_text(&snippet.second_line);
    }
}

// ---- Lectura ligera de la última nota en disco ----

#[derive(Deserialize)]
struct DiskNote {
    #[serde(default)]
    title: String,
    #[serde(default)]
    modified: i64,
    #[serde(default)]
    deleted: Option<i64>,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    blocks: Vec<serde_json::Value>,
}

fn notes_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("MALUS_NOTES_DIR") {
        return PathBuf::from(dir);
    }
    glib::user_data_dir().join("malus-de/notes")
}

fn load_last_note_snippet() -> NoteSnippet {
    let dir = notes_dir().join("notes");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return NoteSnippet::default();
    };
    let mut best: Option<DiskNote> = None;
    for entry in entries.flatten() {
        let path = entry.path().join("note.json");
        if !path.is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let Ok(note) = serde_json::from_slice::<DiskNote>(&bytes) else { continue };
        if note.deleted.is_some() || note.locked {
            continue;
        }
        if best.as_ref().is_none_or(|b| note.modified > b.modified) {
            best = Some(note);
        }
    }
    let Some(note) = best else {
        return NoteSnippet::default();
    };
    snippet_from_note(&note)
}

fn snippet_from_note(note: &DiskNote) -> NoteSnippet {
    let mut lines: Vec<(String, bool, bool)> = Vec::new();
    for block in &note.blocks {
        if block.get("type").and_then(|v| v.as_str()) != Some("paragraph") {
            continue;
        }
        let is_check = block.get("style").and_then(|v| v.as_str()) == Some("check");
        let checked = block.get("checked").and_then(|v| v.as_bool()).unwrap_or(false);
        let text: String = block
            .get("runs")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
            .collect();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            lines.push((trimmed.to_string(), is_check, checked));
            if lines.len() >= 2 {
                break;
            }
        }
    }
    if let Some((first, is_check, checked)) = lines.first().cloned() {
        let second = lines
            .get(1)
            .map(|(s, _, _)| s.clone())
            .unwrap_or_else(|| {
                // Si solo hay una línea larga, continuar la segunda línea con el resto del texto.
                let chars: Vec<char> = first.chars().collect();
                if chars.len() > 12 {
                    chars[12..].iter().collect::<String>().trim_start().to_string()
                } else {
                    String::new()
                }
            });
        NoteSnippet {
            first_line: first.chars().take(24).collect(),
            second_line: second.chars().take(24).collect(),
            is_check,
            checked,
        }
    } else if !note.title.trim().is_empty() {
        NoteSnippet {
            first_line: note.title.trim().chars().take(24).collect(),
            second_line: String::new(),
            is_check: false,
            checked: false,
        }
    } else {
        NoteSnippet::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_rects_anchor_to_each_screen_corner() {
        let geo = Rectangle::new(Point::from((100, 50)), Size::from((1920, 1080)));
        assert_eq!(
            Corner::TopLeft.corner_rect(geo, 64),
            Rectangle::new(Point::from((100, 50)), Size::from((64, 64)))
        );
        assert_eq!(
            Corner::TopRight.corner_rect(geo, 64),
            Rectangle::new(Point::from((1956, 50)), Size::from((64, 64)))
        );
        assert_eq!(
            Corner::BottomLeft.corner_rect(geo, 64),
            Rectangle::new(Point::from((100, 1066)), Size::from((64, 64)))
        );
        assert_eq!(
            Corner::BottomRight.corner_rect(geo, 64),
            Rectangle::new(Point::from((1956, 1066)), Size::from((64, 64)))
        );
    }

    #[test]
    fn peek_slides_in_and_out_smoothly() {
        let mut peek = QuickNotePeek::default();
        let t0 = Instant::now();
        peek.show("eDP-1", Corner::BottomRight, t0);
        assert!(peek.is_open());
        assert!(peek.needs_tick());
        peek.tick(t0 + Duration::from_millis(200));
        assert!(!peek.needs_tick());
        assert!(peek.should_render_on_output("eDP-1"));

        let geo = Rectangle::new(Point::from((0, 0)), Size::from((1440, 900)));
        assert!(peek.hit_test(geo, Point::from((1420.0, 880.0))));
        assert!(!peek.hit_test(geo, Point::from((700.0, 450.0))));

        peek.dismiss_animated(t0 + Duration::from_millis(210));
        peek.tick(t0 + Duration::from_millis(450));
        assert!(!peek.is_open());
        assert!(peek.take_just_closed());
    }
}
