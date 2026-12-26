//! Dibujo de la interfaz de captura, en dos capas: debajo, el oscurecido, la selección y la ventana
//! señalada; encima, las piezas de cristal (barra, etiqueta y menú), cada una con su contenido.

use super::*;
use cairo::{FontSlant, FontWeight, LineCap, LineJoin, LinearGradient, Operator};
use malus_de_common::i18n::current_language;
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
    utils::Size,
};
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::cc_glass::{CanopyGlass, CanopyLook, CanopyShape, Glass, MenuGlass};

const SQUIRCLE_EXPONENT: f64 = 4.2;
/// Oscurecido alrededor de la selección, y tinte de lo señalado en el modo de ventana.
pub const SCRIM_ALPHA: f64 = 0.5;
const TARGET_ALPHA: f64 = 0.30;
/// Hasta dónde llega [`draw_soft_shadow`] fuera de la pieza.
const SOFT_SHADOW_EXTENT: f64 = 24.0;
const HANDLE_RADIUS: f64 = 4.0;

const FNV_OFFSET: u64 = 1469598103934665603;

fn mix(signature: &mut u64, value: u64) {
    *signature ^= value;
    *signature = signature.wrapping_mul(1099511628211);
}

fn mix_text(signature: &mut u64, text: &str) {
    for byte in text.bytes() {
        mix(signature, u64::from(byte));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Font {
    Normal,
    Bold,
    Mono,
}

pub(super) fn set_font(ctx: &Context, size: f64, font: Font) {
    let (family, weight) = match font {
        Font::Normal => ("Inter", FontWeight::Normal),
        Font::Bold => ("Inter", FontWeight::Bold),
        Font::Mono => ("monospace", FontWeight::Normal),
    };
    ctx.select_font_face(family, FontSlant::Normal, weight);
    ctx.set_font_size(size);
}

/// Texto centrado en vertical en `cy`, según la altura de las mayúsculas para que no baile.
fn draw_text(ctx: &Context, text: &str, x: f64, cy: f64, size: f64, font: Font) {
    set_font(ctx, size, font);
    ctx.move_to(x, cy + size * 0.364);
    let _ = ctx.show_text(text);
}

/// Píxeles que toca `rect` ampliado `margin` px lógicos por cada lado.
fn covering_pixels(
    (x, y, w, h): (f64, f64, f64, f64),
    margin: f64,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let left = ((x - margin) * scale).floor() as i32 - 1;
    let top = ((y - margin) * scale).floor() as i32 - 1;
    let right = ((x + w + margin) * scale).ceil() as i32 + 1;
    let bottom = ((y + h + margin) * scale).ceil() as i32 + 1;
    Rectangle::new((left, top).into(), (right - left, bottom - top).into())
}

/// El color con el redondeo a 8 bits de Cairo, para que no se note dónde acaba lo que pinta cada uno.
fn flat_color((r, g, b): (f64, f64, f64), alpha: f64) -> Option<Color32F> {
    let mut surface = ImageSurface::create(Format::ARgb32, 1, 1).ok()?;
    {
        let ctx = Context::new(&surface).ok()?;
        ctx.set_source_rgba(r, g, b, alpha);
        ctx.paint().ok()?;
    }
    surface.flush();
    let px = surface.data().ok()?;
    let channel = |i: usize| f32::from(px[i]) / 255.0;
    Some(Color32F::new(channel(2), channel(1), channel(0), channel(3)))
}

/// Trozo pintado con Cairo.
pub(super) struct Tile {
    pub rect: Rectangle<i32, Physical>,
    /// Huella de todo lo que se ve dentro: si no cambia, no se repinta.
    signature: u64,
    pub buffer: MemoryRenderBuffer,
}

/// Pieza de cristal con lo que lleva encima. Van de abajo arriba y pueden solaparse.
pub(super) struct Piece {
    pub tile: Tile,
    alpha: f64,
    glass: Option<Glass>,
    /// Silueta para el desenfoque; solo sin los shaders del cristal.
    pub mask: Option<Vec<u8>>,
}

/// Lo pintado en el último fotograma.
#[derive(Default)]
pub(super) struct Painted {
    /// Capa de abajo. Ni los trozos ni los rellenos se solapan.
    pub tiles: Vec<Tile>,
    /// Lo que rellena la GPU con un color liso.
    pub solids: Vec<(Rectangle<i32, Physical>, Color32F)>,
    pub pieces: Vec<Piece>,
}

type TileElement = MemoryRenderBufferRenderElement<GlesRenderer>;

pub struct PieceFrame {
    pub rect: Rectangle<i32, Physical>,
    pub alpha: f32,
    pub glass: Option<Glass>,
    pub mask: Option<Vec<u8>>,
    content: TileElement,
}

impl PieceFrame {
    /// El contenido, encima de su cristal.
    pub fn draw(&self, frame: &mut GlesFrame<'_, '_>, damage: &[Rectangle<i32, Physical>]) {
        let _ = draw_render_elements(frame, 1.0, std::slice::from_ref(&self.content), damage);
    }
}

/// La interfaz de captura, lista para dibujarse.
pub struct CaptureFrame {
    solids: Vec<(Rectangle<i32, Physical>, Color32F)>,
    tiles: Vec<TileElement>,
    pub pieces: Vec<PieceFrame>,
}

impl CaptureFrame {
    /// La capa de abajo: el oscurecido, la selección y la ventana señalada.
    pub fn draw_under(&self, frame: &mut GlesFrame<'_, '_>, damage: &[Rectangle<i32, Physical>]) {
        for (rect, color) in &self.solids {
            let _ = frame.draw_solid(*rect, &[Rectangle::from_size(rect.size)], *color);
        }
        let _ = draw_render_elements(frame, 1.0, &self.tiles, damage);
    }
}

/// Qué parte de la pantalla ocupa el marco de la selección o lo señalado.
struct FrameArea {
    /// Con el trazo y los tiradores.
    outer: Rectangle<i32, Physical>,
    /// Hueco del centro, de un solo color, si lo hay.
    inner: Option<Rectangle<i32, Physical>>,
    /// Color de ese hueco; sin él es transparente.
    fill: Option<Color32F>,
    signature: u64,
}

/// Pinta en un búfer del tamaño de `rect`, con el origen en la esquina de la pantalla.
fn paint_buffer(
    rect: Rectangle<i32, Physical>,
    scale: f64,
    reuse: Option<MemoryRenderBuffer>,
    draw: impl FnOnce(&Context),
) -> Option<MemoryRenderBuffer> {
    let mut surface = paint_surface(rect, scale, draw)?;
    let data = surface.data().ok()?;
    let size = Size::from((rect.size.w, rect.size.h));
    let mut buffer = reuse.unwrap_or_else(|| {
        MemoryRenderBuffer::new(Fourcc::Argb8888, size, 1, smithay::utils::Transform::Normal, None)
    });
    let _ = buffer.render().draw(|dst| {
        if dst.len() == data.len() {
            dst.copy_from_slice(&data);
        }
        Ok::<_, ()>(vec![Rectangle::from_size(size)])
    });
    Some(buffer)
}

fn paint_surface(
    rect: Rectangle<i32, Physical>,
    scale: f64,
    draw: impl FnOnce(&Context),
) -> Option<ImageSurface> {
    let surface = ImageSurface::create(Format::ARgb32, rect.size.w, rect.size.h).ok()?;
    surface.set_device_offset(-rect.loc.x as f64, -rect.loc.y as f64);
    {
        let ctx = Context::new(&surface).ok()?;
        ctx.scale(scale, scale);
        draw(&ctx);
    }
    surface.flush();
    Some(surface)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    Toolbar,
    Tooltip,
    Menu,
}

impl ScreenshotUiState {
    fn wanted_pieces(&self, sw: f64, sh: f64, now: Instant) -> Vec<(PieceKind, (f64, f64, f64, f64), f64, f64)> {
        let alpha = self.toolbar_alpha.value(now);
        if alpha <= 0.0 {
            return Vec::new();
        }
        let mut pieces = vec![(PieceKind::Toolbar, self.toolbar_rect(sw, sh, now), TOOLBAR_RADIUS, alpha)];
        if let Some((_, rect)) = self.tooltip(sw, sh, now) {
            let shown = now.saturating_duration_since(self.hovered_since + TOOLTIP_DELAY);
            let alpha = (shown.as_secs_f64() / 0.12).min(1.0);
            pieces.push((PieceKind::Tooltip, rect, 5.0, alpha));
        }
        if self.show_options_menu {
            pieces.push((PieceKind::Menu, self.menu_rect(sw, sh), MENU_RADIUS, alpha));
        }
        pieces
    }

    /// Pinta lo que haya cambiado. Cairo solo pinta las piezas y el marco de la selección; el resto,
    /// casi toda la pantalla, son rectángulos lisos que rellena la GPU.
    ///
    /// Con `gpu_glass`, el cuerpo de las piezas lo pone el shader. Con `needs_mask` se pinta, además,
    /// su silueta para el desenfoque.
    pub(super) fn prepare_frame(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        scale: f64,
        is_dark: bool,
        gpu_glass: bool,
        needs_mask: bool,
        now: Instant,
    ) -> Option<()> {
        if !self.is_open {
            return None;
        }
        let sw = output_geo.size.w as f64;
        let sh = output_geo.size.h as f64;
        let screen: Rectangle<i32, Physical> =
            Rectangle::from_size(((sw * scale).round() as i32, (sh * scale).round() as i32).into());
        if screen.is_empty() {
            return None;
        }
        self.prepare_under(sw, sh, screen, scale)?;
        self.prepare_pieces(sw, sh, screen, scale, is_dark, gpu_glass, needs_mask, now)
    }

    fn prepare_under(&mut self, sw: f64, sh: f64, screen: Rectangle<i32, Physical>, scale: f64) -> Option<()> {
        let accent = malus_de_common::config::load_accent_color();
        let area = self.frame_area(sw, sh, scale, accent);
        let badge = self.badge(sw, sh).and_then(|(text, rect)| {
            Some((text, covering_pixels(rect, 1.0, scale).intersection(screen)?))
        });

        // Repartir la pantalla en trozos de Cairo y rectángulos lisos, sin que nada se solape.
        let mut rects: Vec<Rectangle<i32, Physical>> = badge.iter().map(|(_, rect)| *rect).collect();
        let mut solids = Vec::new();
        let mut plain = vec![screen];
        if let Some(area) = &area {
            if let Some(outer) = area.outer.intersection(screen) {
                let strips = outer.subtract_rects(area.inner);
                let strips = Rectangle::subtract_rects_many(strips, rects.iter().copied());
                if let (Some(inner), Some(fill)) = (area.inner, area.fill) {
                    let inside =
                        inner.intersection(screen).map(|i| i.subtract_rects(rects.iter().copied()));
                    solids.extend(inside.into_iter().flatten().map(|rect| (rect, fill)));
                }
                rects.extend(strips);
                plain = screen.subtract_rects([outer]);
            }
        }
        if self.mode.is_area() {
            let scrim = flat_color((0.0, 0.0, 0.0), SCRIM_ALPHA)?;
            let plain = Rectangle::subtract_rects_many(plain, rects.iter().copied());
            solids.extend(plain.into_iter().map(|rect| (rect, scrim)));
        }

        let mut signature = FNV_OFFSET;
        mix(&mut signature, self.mode as u64);
        mix(&mut signature, scale.to_bits());
        for channel in [accent.0, accent.1, accent.2] {
            mix(&mut signature, channel.to_bits());
        }
        mix(&mut signature, area.as_ref().map_or(0, |a| a.signature));
        if let Some((text, rect)) = &badge {
            mix_text(&mut signature, text);
            mix(&mut signature, rect.loc.x as u64);
            mix(&mut signature, rect.loc.y as u64);
        }

        let mut old = std::mem::take(&mut self.painted.tiles);
        let mut tiles = Vec::new();
        for rect in rects.into_iter().filter(|rect| !rect.is_empty()) {
            if let Some(i) = old.iter().position(|t| t.rect == rect && t.signature == signature) {
                tiles.push(old.swap_remove(i));
                continue;
            }
            let reuse = old
                .iter()
                .position(|t| t.rect.size == rect.size && t.signature != signature)
                .map(|i| old.swap_remove(i).buffer);
            let buffer = paint_buffer(rect, scale, reuse, |ctx| self.draw_under(ctx, sw, sh))?;
            tiles.push(Tile { rect, signature, buffer });
        }
        self.painted.tiles = tiles;
        self.painted.solids = solids;
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_pieces(
        &mut self,
        sw: f64,
        sh: f64,
        screen: Rectangle<i32, Physical>,
        scale: f64,
        is_dark: bool,
        gpu_glass: bool,
        needs_mask: bool,
        now: Instant,
    ) -> Option<()> {
        let accent = malus_de_common::config::load_accent_color();
        let opacity = malus_de_common::config::current_liquid_glass_scale();
        let mut base = FNV_OFFSET;
        for value in [
            current_language() as u64,
            scale.to_bits(),
            u64::from(is_dark),
            u64::from(gpu_glass),
            u64::from(needs_mask),
            opacity.to_bits(),
            accent.0.to_bits(),
            accent.1.to_bits(),
            accent.2.to_bits(),
        ] {
            mix(&mut base, value);
        }
        // Sin el cristal de la GPU, Cairo dibuja además la sombra de cada pieza.
        let margin = if gpu_glass { 1.0 } else { SOFT_SHADOW_EXTENT };
        let mut old = std::mem::take(&mut self.painted.pieces);
        let mut pieces = Vec::new();
        for (kind, rect, radius, alpha) in self.wanted_pieces(sw, sh, now) {
            let rect = snap_to_pixels(rect, scale);
            let Some(bounds) = covering_pixels(rect, margin, scale).intersection(screen) else {
                continue;
            };
            let mut signature = base;
            mix(&mut signature, kind as u64);
            for v in [rect.0, rect.1, rect.2, rect.3] {
                mix(&mut signature, v.to_bits());
            }
            match kind {
                PieceKind::Toolbar => {
                    mix(&mut signature, self.mode as u64);
                    mix(&mut signature, u64::from(self.is_recording));
                    mix(&mut signature, u64::from(self.show_options_menu));
                    mix_text(&mut signature, &format!("{:?}", self.hovered_item));
                }
                PieceKind::Tooltip => {
                    mix_text(&mut signature, self.tooltip(sw, sh, now).map_or("", |(text, _)| text));
                }
                PieceKind::Menu => {
                    mix_text(&mut signature, &format!("{:?}", self.hovered_menu_item));
                    for row in self.menu_rows() {
                        if let MenuRow::Item(item, text) = row {
                            mix_text(&mut signature, &text);
                            mix(&mut signature, u64::from(self.is_checked(item)));
                        }
                    }
                }
            }
            let glass = gpu_glass.then(|| piece_glass(kind, rect, radius, scale, is_dark, opacity, alpha));
            if let Some(i) = old.iter().position(|p| p.tile.rect == bounds && p.tile.signature == signature) {
                let mut piece = old.swap_remove(i);
                piece.alpha = alpha;
                piece.glass = glass;
                pieces.push(piece);
                continue;
            }
            let buffer = paint_buffer(bounds, scale, None, |ctx| {
                if !gpu_glass {
                    draw_body(ctx, rect, radius, is_dark, kind);
                }
                match kind {
                    PieceKind::Toolbar => self.draw_toolbar(ctx, rect, radius, is_dark, now),
                    PieceKind::Tooltip => {
                        if let Some((text, _)) = self.tooltip(sw, sh, now) {
                            set_foreground(ctx, is_dark, 0.90);
                            let (x, y, _, h) = rect;
                            draw_text(ctx, text, x + TOOLTIP_PAD, y + h * 0.5, TOOLTIP_FONT, Font::Normal);
                        }
                    }
                    PieceKind::Menu => self.draw_menu(ctx, rect, is_dark, accent),
                }
            })?;
            let mask = needs_mask
                .then(|| {
                    let mut surface = paint_surface(bounds, scale, |ctx| {
                        ctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);
                        path_squircle_rect(ctx, rect.0, rect.1, rect.2, rect.3, radius);
                        let _ = ctx.fill();
                    })?;
                    let data = surface.data().ok()?.to_vec();
                    Some(data)
                })
                .flatten();
            let tile = Tile { rect: bounds, signature, buffer };
            pieces.push(Piece { tile, alpha, glass, mask });
        }
        self.painted.pieces = pieces;
        Some(())
    }

    /// Prepara la interfaz de captura para dibujarla.
    pub fn render_frame(
        &mut self,
        renderer: &mut GlesRenderer,
        output_geo: Rectangle<i32, Logical>,
        scale: f64,
        is_dark: bool,
        gpu_glass: bool,
    ) -> Option<CaptureFrame> {
        // Sin los shaders, el desenfoque necesita la silueta de las piezas. Con «Reducir
        // transparencia» no hay desenfoque.
        let needs_mask = !gpu_glass && !crate::blur::reduce_transparency_active();
        self.prepare_frame(output_geo, scale, is_dark, gpu_glass, needs_mask, Instant::now())?;
        let mut element = |tile: &Tile, alpha: f64| {
            MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                tile.rect.loc.to_f64(),
                &tile.buffer,
                Some(alpha as f32),
                None,
                None,
                Kind::Unspecified,
            )
            .ok()
        };
        let tiles = self.painted.tiles.iter().filter_map(|tile| element(tile, 1.0)).collect();
        let pieces = self
            .painted
            .pieces
            .iter()
            .filter_map(|piece| {
                Some(PieceFrame {
                    rect: piece.tile.rect,
                    alpha: piece.alpha as f32,
                    glass: piece.glass,
                    mask: piece.mask.clone(),
                    content: element(&piece.tile, piece.alpha)?,
                })
            })
            .collect();
        Some(CaptureFrame { solids: self.painted.solids.clone(), tiles, pieces })
    }

    fn frame_area(&self, sw: f64, sh: f64, scale: f64, accent: (f64, f64, f64)) -> Option<FrameArea> {
        // (rectángulo, cuánto sobresale el trazo, cuánto entra)
        let (rect, out, into, fill) = if self.mode.is_area() {
            let r = clamp_selection_to_bounds(self.selection, sw, sh);
            let reach = HANDLE_RADIUS + 1.0;
            ((r.x, r.y, r.width, r.height), reach, reach, None)
        } else {
            let target = self.highlighted()?;
            (target.0, 1.0, target.1.max(1.0), flat_color(accent, TARGET_ALPHA))
        };
        let (x, y, w, h) = rect;
        let mut signature = FNV_OFFSET;
        for v in [x, y, w, h, into] {
            mix(&mut signature, v.to_bits());
        }
        let left = ((x + into) * scale).ceil() as i32 + 1;
        let top = ((y + into) * scale).ceil() as i32 + 1;
        let right = ((x + w - into) * scale).floor() as i32 - 1;
        let bottom = ((y + h - into) * scale).floor() as i32 - 1;
        let inner = (right > left && bottom > top)
            .then(|| Rectangle::new((left, top).into(), (right - left, bottom - top).into()));
        Some(FrameArea { outer: covering_pixels(rect, out, scale), inner, fill, signature })
    }

    /// Lo señalado en el modo de ventana y el radio de sus esquinas.
    fn highlighted(&self) -> Option<((f64, f64, f64, f64), f64)> {
        let target = self.target.filter(|_| self.mode.picks_window())?;
        let (loc, size) = (target.rect.loc.to_f64(), target.rect.size.to_f64());
        Some(((loc.x, loc.y, size.w, size.h), target.radius))
    }

    pub(super) fn draw_under(&self, ctx: &Context, sw: f64, sh: f64) {
        if let Some(((x, y, w, h), radius)) = self.highlighted() {
            let (r, g, b) = malus_de_common::config::load_accent_color();
            path_squircle_rect(ctx, x, y, w, h, radius);
            ctx.set_source_rgba(r, g, b, TARGET_ALPHA);
            let _ = ctx.fill();
        }
        if !self.mode.is_area() {
            return;
        }
        ctx.set_source_rgba(0.0, 0.0, 0.0, SCRIM_ALPHA);
        let _ = ctx.paint();

        let r = clamp_selection_to_bounds(self.selection, sw, sh);
        ctx.set_operator(Operator::Clear);
        ctx.rectangle(r.x, r.y, r.width, r.height);
        let _ = ctx.fill();
        ctx.set_operator(Operator::Over);

        // Rayas blancas sobre una línea oscura, para que se vean en cualquier fondo.
        ctx.set_line_width(1.0);
        ctx.rectangle(r.x, r.y, r.width, r.height);
        ctx.set_source_rgba(0.0, 0.0, 0.0, 0.55);
        let _ = ctx.stroke_preserve();
        ctx.set_dash(&[4.0, 3.0], 0.0);
        ctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        let _ = ctx.stroke();
        ctx.set_dash(&[], 0.0);

        for handle in HandleType::RESIZE {
            let Some((hx, hy)) = handle.position(r) else {
                continue;
            };
            ctx.arc(hx, hy, HANDLE_RADIUS - 0.5, 0.0, TAU);
            ctx.set_source_rgba(0.56, 0.56, 0.58, 1.0);
            let _ = ctx.fill_preserve();
            ctx.set_line_width(1.25);
            ctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            let _ = ctx.stroke();
        }

        if let Some((text, (x, y, w, h))) = self.badge(sw, sh) {
            path_squircle_rect(ctx, x, y, w, h, 6.0);
            ctx.set_source_rgba(0.72, 0.73, 0.74, 0.82);
            let _ = ctx.fill();
            ctx.set_source_rgba(0.0, 0.0, 0.0, 0.82);
            draw_text(ctx, &text, x + BADGE_PAD, y + h * 0.5, BADGE_FONT, Font::Mono);
        }
    }

    fn draw_toolbar(&self, ctx: &Context, rect: (f64, f64, f64, f64), radius: f64, is_dark: bool, now: Instant) {
        let (x, y, w, h) = rect;
        let cy = y + h * 0.5;
        let layout = self.layout();
        for separator in layout.separators {
            ctx.rectangle(x + separator - 0.5, cy - 11.5, 1.0, 23.0);
            set_foreground(ctx, is_dark, 0.18);
            let _ = ctx.fill();
        }
        for (item, ix, iw) in layout.items {
            let (left, cx) = (x + ix, x + ix + iw * 0.5);
            let hover = self.hovered_item == Some(item);
            match item {
                ToolbarItem::Close => {
                    ctx.push_group();
                    ctx.arc(cx, cy, 8.0, 0.0, TAU);
                    set_foreground(ctx, is_dark, if hover { 1.0 } else { 0.84 });
                    let _ = ctx.fill();
                    // El aspa es un hueco: por ella se ve el cristal.
                    ctx.set_operator(Operator::DestOut);
                    ctx.set_line_width(1.4);
                    ctx.set_line_cap(LineCap::Round);
                    for side in [-1.0, 1.0] {
                        ctx.move_to(cx - 2.9 * side, cy - 2.9);
                        ctx.line_to(cx + 2.9 * side, cy + 2.9);
                    }
                    let _ = ctx.stroke();
                    paint_group(ctx);
                }
                ToolbarItem::Mode(mode) => {
                    let active = self.mode == mode;
                    if active || hover {
                        path_squircle_rect(ctx, left, cy - MODE_PLATE.1 * 0.5, iw, MODE_PLATE.1, 13.0);
                        set_plate_color(ctx, is_dark, active);
                        let _ = ctx.fill();
                    }
                    draw_mode_icon(ctx, mode, cx, cy, is_dark);
                }
                ToolbarItem::StopRecording => {
                    ctx.push_group();
                    ctx.arc(cx, cy, 12.0, 0.0, TAU);
                    set_foreground(ctx, is_dark, if hover { 1.0 } else { 0.84 });
                    let _ = ctx.fill();
                    ctx.set_operator(Operator::DestOut);
                    path_squircle_rect(ctx, cx - 4.5, cy - 4.5, 9.0, 9.0, 1.6);
                    let _ = ctx.fill();
                    paint_group(ctx);
                }
                ToolbarItem::Options => {
                    let text = t("compositor.screenshot.options_button");
                    let text_w = text_width(text, 13.0, Font::Normal);
                    set_foreground(ctx, is_dark, 0.80);
                    let start = left + (iw - text_w - 12.0) * 0.5;
                    draw_text(ctx, text, start, cy, 13.0, Font::Normal);
                    let chevron = start + text_w + 8.5;
                    ctx.set_line_width(1.6);
                    ctx.set_line_cap(LineCap::Round);
                    ctx.set_line_join(LineJoin::Round);
                    ctx.move_to(chevron - 3.3, cy - 1.4);
                    ctx.line_to(chevron, cy + 1.9);
                    ctx.line_to(chevron + 3.3, cy - 1.4);
                    let _ = ctx.stroke();
                }
                ToolbarItem::Action => {
                    if self.action.value(now) <= 0.0 {
                        continue;
                    }
                    // Al encogerse la barra, su borde se va comiendo el botón.
                    let _ = ctx.save();
                    path_squircle_rect(ctx, x, y, w, h, radius);
                    ctx.clip();
                    self.draw_action(ctx, left, y + TOOLBAR_PADDING, iw, h - TOOLBAR_PADDING * 2.0, hover);
                    let _ = ctx.restore();
                }
            }
        }
    }

    fn draw_action(&self, ctx: &Context, x: f64, y: f64, w: f64, h: f64, hover: bool) {
        let label = t(if self.mode.is_video() {
            "compositor.screenshot.action_record"
        } else if self.mode.is_ocr() {
            "compositor.screenshot.action_extract"
        } else {
            "compositor.screenshot.action_capture"
        });
        let (r, g, b) = malus_de_common::config::load_accent_color();
        // Un punto más oscuro que el acento: así el texto blanco se lee sobre él.
        let shade = if hover { 0.90 } else { 0.82 };
        path_squircle_rect(ctx, x, y, w, h, TOOLBAR_RADIUS - TOOLBAR_PADDING);
        ctx.set_source_rgb(r * shade, g * shade, b * shade);
        let _ = ctx.fill();
        ctx.set_source_rgb(1.0, 1.0, 1.0);
        let text_w = text_width(label, 13.0, Font::Normal);
        draw_text(ctx, label, x + (w - text_w) * 0.5, y + h * 0.5, 13.0, Font::Normal);
    }

    fn draw_menu(&self, ctx: &Context, rect: (f64, f64, f64, f64), is_dark: bool, accent: (f64, f64, f64)) {
        let (x, y, w, _) = rect;
        let mut top = y + MENU_PAD;
        for row in self.menu_rows() {
            let height = row.height();
            match &row {
                MenuRow::Header(text) => {
                    set_foreground(ctx, is_dark, 0.42);
                    draw_text(ctx, text, x + MENU_TEXT_X, top + 14.5, MENU_HEADER_FONT, Font::Bold);
                }
                MenuRow::Separator => {
                    ctx.rectangle(x + MENU_TEXT_X, top + height * 0.5 - 0.5, w - MENU_TEXT_X - 16.0, 1.0);
                    set_foreground(ctx, is_dark, 0.14);
                    let _ = ctx.fill();
                }
                MenuRow::Item(item, text) => {
                    let hover = self.hovered_menu_item == Some(*item);
                    if hover {
                        path_squircle_rect(ctx, x + 5.0, top, w - 10.0, height, MENU_RADIUS - 5.0);
                        ctx.set_source_rgb(accent.0, accent.1, accent.2);
                        let _ = ctx.fill();
                        ctx.set_source_rgb(1.0, 1.0, 1.0);
                    } else {
                        set_foreground(ctx, is_dark, 0.90);
                    }
                    let cy = top + height * 0.5;
                    if self.is_checked(*item) {
                        ctx.set_line_width(1.8);
                        ctx.set_line_cap(LineCap::Round);
                        ctx.set_line_join(LineJoin::Round);
                        ctx.move_to(x + 14.2, cy + 0.6);
                        ctx.line_to(x + 17.0, cy + 3.8);
                        ctx.line_to(x + 22.0, cy - 4.0);
                        let _ = ctx.stroke();
                    }
                    draw_text(ctx, text, x + MENU_TEXT_X, cy, MENU_FONT, Font::Normal);
                }
            }
            top += height;
        }
    }
}

/// Color del texto y de los iconos: oscuro sobre cristal claro y claro sobre cristal oscuro.
fn set_foreground(ctx: &Context, is_dark: bool, alpha: f64) {
    let (r, g, b) = if is_dark { (0.96, 0.96, 0.98) } else { (0.08, 0.08, 0.09) };
    ctx.set_source_rgba(r, g, b, alpha);
}

/// Resalte de un botón: aclara en oscuro y oscurece en claro, para que se note también sobre blanco.
fn set_plate_color(ctx: &Context, is_dark: bool, active: bool) {
    match (is_dark, active) {
        (true, true) => ctx.set_source_rgba(1.0, 1.0, 1.0, 0.20),
        (true, false) => ctx.set_source_rgba(1.0, 1.0, 1.0, 0.09),
        (false, true) => ctx.set_source_rgba(0.0, 0.0, 0.0, 0.16),
        (false, false) => ctx.set_source_rgba(0.0, 0.0, 0.0, 0.06),
    }
}

fn paint_group(ctx: &Context) {
    if ctx.pop_group_to_source().is_ok() {
        let _ = ctx.paint();
    }
}

/// Iconos de los modos, de 27,5 × 21,5: una pantalla, una ventana, un recorte y un visor de texto. Los
/// de grabación llevan un botón de grabar en la esquina.
fn draw_mode_icon(ctx: &Context, mode: ScreenshotUiMode, cx: f64, cy: f64, is_dark: bool) {
    use ScreenshotUiMode::*;
    // Con el punto, el dibujo se aparta un poco para que el conjunto quede centrado.
    let cx = if mode.is_video() { cx - 1.5 } else { cx };
    // En grupo: los huecos de las rayas y del punto no deben vaciar lo que hay debajo.
    ctx.push_group();
    set_foreground(ctx, is_dark, 0.86);
    ctx.set_line_width(1.9);
    ctx.set_line_cap(LineCap::Butt);
    let (hw, hh) = (12.8, 9.85);
    if mode == OcrArea {
        ctx.set_line_cap(LineCap::Round);
        ctx.set_line_join(LineJoin::Round);
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let (ex, ey) = (cx + sx * 11.6, cy + sy * hh);
            ctx.move_to(ex - sx * 5.0, ey);
            ctx.line_to(ex - sx * 2.0, ey);
            ctx.curve_to(ex - sx * 0.6, ey, ex, ey - sy * 0.6, ex, ey - sy * 2.0);
            ctx.line_to(ex, ey - sy * 4.6);
            let _ = ctx.stroke();
        }
        ctx.set_line_width(1.8);
        ctx.move_to(cx - 4.4, cy - 4.4);
        ctx.line_to(cx + 4.4, cy - 4.4);
        ctx.move_to(cx, cy - 4.4);
        ctx.line_to(cx, cy + 4.8);
        let _ = ctx.stroke();
    } else {
        path_squircle_rect(ctx, cx - hw, cy - hh, hw * 2.0, hh * 2.0, 5.0);
        let _ = ctx.stroke();
    }
    match mode {
        CaptureFull | RecordFull => {
            ctx.set_line_width(1.5);
            ctx.move_to(cx - hw, cy - 5.9);
            ctx.line_to(cx + hw, cy - 5.9);
            let _ = ctx.stroke();
            path_squircle_rect(ctx, cx - 8.75, cy + 3.3, 17.5, 3.7, 1.2);
            let _ = ctx.fill();
        }
        CaptureWindow | RecordWindow => {
            for i in 0..3 {
                ctx.arc(cx - 8.6 + f64::from(i) * 3.35, cy - 5.6, 1.15, 0.0, TAU);
                let _ = ctx.fill();
            }
        }
        CaptureArea | RecordArea => {
            ctx.set_operator(Operator::DestOut);
            let gap = 1.4;
            for dx in [-7.0, 0.0, 7.0] {
                ctx.rectangle(cx + dx - gap * 0.5, cy - hh - 2.0, gap, hh * 2.0 + 4.0);
            }
            for dy in [-3.7, 3.7] {
                ctx.rectangle(cx - hw - 2.0, cy + dy - gap * 0.5, hw * 2.0 + 4.0, gap);
            }
            let _ = ctx.fill();
            ctx.set_operator(Operator::Over);
        }
        OcrArea => {}
    }
    if mode.is_video() {
        let (dx, dy) = (cx + 12.4, cy + 6.8);
        ctx.set_operator(Operator::DestOut);
        ctx.arc(dx, dy, 7.6, 0.0, TAU);
        let _ = ctx.fill();
        ctx.set_operator(Operator::Over);
        ctx.arc(dx, dy, 6.2, 0.0, TAU);
        set_foreground(ctx, is_dark, 0.46);
        let _ = ctx.fill();
        ctx.arc(dx, dy, 3.0, 0.0, TAU);
        set_foreground(ctx, is_dark, 0.86);
        let _ = ctx.fill();
    }
    paint_group(ctx);
}

#[allow(clippy::too_many_arguments)]
fn piece_glass(
    kind: PieceKind,
    (x, y, w, h): (f64, f64, f64, f64),
    radius: f64,
    scale: f64,
    is_dark: bool,
    opacity: f64,
    alpha: f64,
) -> Glass {
    match kind {
        PieceKind::Toolbar | PieceKind::Tooltip => Glass::Canopy(CanopyGlass {
            shape: CanopyShape::squircle([x as f32, y as f32, w as f32, h as f32], radius as f32),
            origin: Point::default(),
            scale: scale as f32,
            dark: is_dark,
            look: CanopyLook::Dock,
            opacity: opacity as f32,
            alpha: alpha as f32,
        }),
        PieceKind::Menu => Glass::Menu(MenuGlass {
            rect: Rectangle::<f64, Logical>::new((x, y).into(), (w, h).into())
                .to_physical_precise_round(scale),
            radius: (radius * scale) as f32,
            tip: None,
            scale: scale as f32,
            dark: is_dark,
            opacity: opacity as f32,
            shadow: 1.0,
            alpha: alpha as f32,
        }),
    }
}

/// Lleva un rectángulo lógico a píxeles enteros, que es donde se coloca el cristal de la GPU.
fn snap_to_pixels((x, y, w, h): (f64, f64, f64, f64), scale: f64) -> (f64, f64, f64, f64) {
    let r: Rectangle<i32, Physical> =
        Rectangle::<f64, Logical>::new((x, y).into(), (w, h).into()).to_physical_precise_round(scale);
    (
        r.loc.x as f64 / scale,
        r.loc.y as f64 / scale,
        r.size.w as f64 / scale,
        r.size.h as f64 / scale,
    )
}

/// Cuerpo de una pieza cuando no lo pone la GPU.
fn draw_body(ctx: &Context, (x, y, w, h): (f64, f64, f64, f64), r: f64, is_dark: bool, kind: PieceKind) {
    draw_soft_shadow(ctx, x, y, w, h, r, is_dark);
    let glass_scale = malus_de_common::config::current_liquid_glass_scale();
    let (base, min) = if kind == PieceKind::Menu { (0.88, 0.20) } else { (0.66, 0.16) };
    let alpha = malus_de_common::config::scaled_liquid_glass_alpha(base, glass_scale, min, 0.95);
    path_squircle_rect(ctx, x, y, w, h, r);
    if is_dark {
        ctx.set_source_rgba(0.16, 0.17, 0.20, alpha);
    } else {
        ctx.set_source_rgba(0.96, 0.96, 0.98, alpha);
    }
    let _ = ctx.fill_preserve();
    ctx.set_line_width(1.0);
    let rim = LinearGradient::new(0.0, y, 0.0, y + h);
    rim.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, if is_dark { 0.30 } else { 0.70 });
    rim.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, if is_dark { 0.14 } else { 0.40 });
    let _ = ctx.set_source(&rim);
    let _ = ctx.stroke();
}

/// Dibuja la curva squircle (superelipse n=4.2) idéntica a la fórmula del Dock de Malus DE
pub fn path_squircle_rect(ctx: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.0 {
        ctx.rectangle(x, y, w, h);
        return;
    }
    let power = 2.0 / SQUIRCLE_EXPONENT;
    let quarter_turn = FRAC_PI_2;
    let segments = 24usize;

    ctx.new_sub_path();
    ctx.move_to(x + r, y);
    ctx.line_to(x + w - r, y);

    // Esquina superior derecha: desde (x + w - r, y) hasta (x + w, y + r)
    for step in 1..=segments {
        let angle = quarter_turn * (step as f64 / segments as f64);
        ctx.line_to(
            x + w - r + r * angle.sin().powf(power),
            y + r - r * angle.cos().powf(power),
        );
    }
    ctx.line_to(x + w, y + h - r);

    // Esquina inferior derecha: desde (x + w, y + h - r) hasta (x + w - r, y + h)
    for step in 1..=segments {
        let angle = quarter_turn * (step as f64 / segments as f64);
        ctx.line_to(
            x + w - r + r * angle.cos().powf(power),
            y + h - r + r * angle.sin().powf(power),
        );
    }
    ctx.line_to(x + r, y + h);

    // Esquina inferior izquierda: desde (x + r, y + h) hasta (x, y + h - r)
    for step in 1..=segments {
        let angle = quarter_turn * (step as f64 / segments as f64);
        ctx.line_to(
            x + r - r * angle.sin().powf(power),
            y + h - r + r * angle.cos().powf(power),
        );
    }
    ctx.line_to(x, y + r);

    // Esquina superior izquierda: desde (x, y + r) hasta (x + r, y)
    for step in 1..=segments {
        let angle = quarter_turn * (step as f64 / segments as f64);
        ctx.line_to(
            x + r - r * angle.cos().powf(power),
            y + r - r * angle.sin().powf(power),
        );
    }

    ctx.close_path();
}

fn draw_soft_shadow(ctx: &Context, x: f64, y: f64, w: f64, h: f64, r: f64, is_dark: bool) {
    let alpha = if is_dark { 0.04 } else { 0.025 };
    for i in 1..=4 {
        let spread = i as f64 * 2.5;
        path_squircle_rect(
            ctx,
            x - spread,
            y - spread * 0.5 + i as f64 * 2.0,
            w + spread * 2.0,
            h + spread * 2.0,
            r + spread * 0.5,
        );
        ctx.set_source_rgba(0.0, 0.0, 0.0, alpha);
        let _ = ctx.fill();
    }
}

/// Puntero de cámara para capturar una ventana o la pantalla, de `size` px de ancho: píxeles ARGB,
/// medidas y punto activo, que es el centro.
pub fn camera_cursor(size: u32) -> Option<(Vec<u8>, (i32, i32), (i32, i32))> {
    let k = f64::from(size.max(8)) / 24.0;
    let (w, h) = ((24.0 * k).ceil() as i32, (20.0 * k).ceil() as i32);
    let mut surface = ImageSurface::create(Format::ARgb32, w, h).ok()?;
    {
        let ctx = Context::new(&surface).ok()?;
        ctx.scale(k, k);
        let outline = |grow: f64| {
            path_squircle_rect(&ctx, 2.0 - grow, 4.6 - grow, 20.0 + grow * 2.0, 13.4 + grow * 2.0, 3.6 + grow);
            // El resalte del visor.
            ctx.new_sub_path();
            ctx.move_to(7.2 - grow * 1.2, 5.6);
            ctx.line_to(8.8 - grow * 0.6, 2.6 - grow);
            ctx.line_to(15.2 + grow * 0.6, 2.6 - grow);
            ctx.line_to(16.8 + grow * 1.2, 5.6);
            ctx.close_path();
            let _ = ctx.fill();
        };
        ctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        outline(1.3);
        ctx.set_source_rgba(0.0, 0.0, 0.0, 1.0);
        outline(0.0);
        ctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        ctx.arc(12.0, 11.2, 4.3, 0.0, TAU);
        ctx.set_line_width(1.6);
        let _ = ctx.stroke();
        ctx.arc(18.6, 7.4, 0.8, 0.0, TAU);
        let _ = ctx.fill();
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    let row = w as usize * 4;
    let pixels = data.chunks_exact(stride).flat_map(|line| &line[..row]).copied().collect();
    Some((pixels, (w, h), (w / 2, h / 2)))
}
