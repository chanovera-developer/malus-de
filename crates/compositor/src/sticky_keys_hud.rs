//! Indicador visual flotante (HUD) de **Tecleado fácil (Sticky Keys)** en el compositor.
//!
//! Muestra en la esquina superior derecha los modificadores retenidos (`⌃`, `⌥`, `⇧`, `⌘`)
//! distinguiendo visualmente entre retenido para la siguiente tecla (`Once`) y bloqueado
//! mediante doble pulsación (`Locked`). Al renderizarse directamente en el compositor funciona
//! sobre cualquier ventana, a pantalla completa, en la pantalla bloqueada y en el acceso.

use std::f64::consts::{FRAC_PI_2, PI};
use std::time::{Duration, Instant};

use cairo::{Context, Format, ImageSurface};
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
    utils::{Logical, Physical, Point, Rectangle, Size},
};

use crate::{
    access_keys::{StickyModifier, StickyState},
    blur::GaussianBlur,
    canopy_visual::path_superellipse_rect,
    media_keys::{OsdLook, OSD_CORNER_EXPONENT, OSD_HEIGHT},
    shadow::WindowShadowPipeline,
};

const FADE_IN: Duration = Duration::from_millis(90);
const FADE_OUT: Duration = Duration::from_millis(140);

const HUD_HEIGHT: i32 = 48;
const HUD_PAD_X: i32 = 7;
const SLOT_SIZE: i32 = 34;
const SLOT_GAP: i32 = 6;
const HUD_CORNER_RADIUS: f64 = 24.0;
const HUD_MARGIN_RIGHT: i32 = 14;
const HUD_MARGIN_TOP: i32 = 10;
const BELOW_MEDIA_OSD_GAP: i32 = 8;
const DARK_TEXT_ABOVE_OPACITY: f64 = 0.38;

/// Rectángulo lógico del indicador en la esquina superior derecha, debajo de la barra superior
/// (y debajo del OSD de volumen/brillo si ambos coinciden en el mismo monitor).
pub fn compute_logical_rect(
    output_geo: Rectangle<i32, Logical>,
    usable_zone: Rectangle<i32, Logical>,
    count: usize,
    below_media_osd: bool,
) -> Rectangle<i32, Logical> {
    let n = count.clamp(1, 4) as i32;
    let w = HUD_PAD_X * 2 + n * SLOT_SIZE + (n - 1) * SLOT_GAP;
    let local_x = usable_zone.loc.x - output_geo.loc.x;
    let local_y = usable_zone.loc.y - output_geo.loc.y;
    let x = (local_x + usable_zone.size.w - w - HUD_MARGIN_RIGHT).max(local_x + 12);
    let mut y = local_y.max(malus_de_common::config::TOP_BAR_HEIGHT) + HUD_MARGIN_TOP;
    if below_media_osd {
        y += OSD_HEIGHT + BELOW_MEDIA_OSD_GAP;
    }
    Rectangle::new(Point::from((x, y)), Size::from((w, HUD_HEIGHT)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StickyCacheKey {
    phys_w: i32,
    phys_h: i32,
    scale_milli: i32,
    fill_milli: i32,
    glass: bool,
    is_dark: bool,
    accent: [u8; 3],
    items: Vec<(StickyModifier, StickyState)>,
}

/// Estado del HUD de teclas retenidas dentro de `MalusState`.
pub struct StickyKeysHud {
    items: Vec<(StickyModifier, StickyState)>,
    active: bool,
    output_name: String,
    transition_started: Option<Instant>,
    alpha_from: f32,
    dirty: bool,
    render_buffer: Option<MemoryRenderBuffer>,
    render_buffer_size: (i32, i32),
    cache_key: Option<StickyCacheKey>,
}

impl Default for StickyKeysHud {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            active: false,
            output_name: String::new(),
            transition_started: None,
            alpha_from: 0.0,
            dirty: false,
            render_buffer: None,
            render_buffer_size: (0, 0),
            cache_key: None,
        }
    }
}

/// Fotograma preparado listo para componerse sobre el monitor.
pub struct StickyHudFrame {
    rect: Rectangle<i32, Physical>,
    alpha: f32,
    look: OsdLook,
    element: MemoryRenderBufferRenderElement<GlesRenderer>,
}

impl StickyKeysHud {
    /// Actualiza el conjunto de modificadores retenidos; solo marca suciedad si algo cambió.
    pub fn sync(
        &mut self,
        next: &[(StickyModifier, StickyState)],
        output_name: String,
        now: Instant,
    ) {
        let reduced = crate::state::is_reduced_motion();
        self.sync_with_reduced(next, output_name, now, reduced);
    }

    fn sync_with_reduced(
        &mut self,
        next: &[(StickyModifier, StickyState)],
        output_name: String,
        now: Instant,
        reduced_motion: bool,
    ) {
        let was_active = self.active;
        let now_active = !next.is_empty();
        if !was_active && !now_active {
            return;
        }
        if was_active && now_active && self.items == next && self.output_name == output_name {
            return;
        }

        let current_alpha = self.alpha_with_reduced(now, reduced_motion);
        if now_active {
            self.items.clear();
            self.items.extend_from_slice(next);
            self.output_name = output_name;
            if !was_active {
                self.active = true;
                if reduced_motion {
                    self.alpha_from = 1.0;
                    self.transition_started = None;
                } else {
                    self.alpha_from = current_alpha;
                    self.transition_started = Some(now);
                }
            }
        } else {
            self.active = false;
            if reduced_motion {
                self.alpha_from = 0.0;
                self.transition_started = None;
                self.items.clear();
                self.render_buffer = None;
                self.cache_key = None;
            } else {
                self.alpha_from = current_alpha;
                self.transition_started = Some(now);
            }
        }
        self.dirty = true;
    }

    /// Libera el búfer al completar el desvanecimiento y devuelve `true` si hay que redibujar.
    pub fn tick(&mut self, now: Instant) -> bool {
        let reduced = crate::state::is_reduced_motion();
        self.tick_with_reduced(now, reduced)
    }

    fn tick_with_reduced(&mut self, now: Instant, reduced_motion: bool) -> bool {
        let Some(started) = self.transition_started else {
            return false;
        };
        let dur = if self.active { FADE_IN } else { FADE_OUT };
        if reduced_motion || now.saturating_duration_since(started) >= dur {
            self.transition_started = None;
            self.alpha_from = if self.active { 1.0 } else { 0.0 };
            if !self.active {
                self.items.clear();
                self.render_buffer = None;
                self.cache_key = None;
            }
            self.dirty = true;
            return true;
        }
        false
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        let reduced = crate::state::is_reduced_motion();
        self.is_animating_with_reduced(now, reduced)
    }

    fn is_animating_with_reduced(&self, now: Instant, reduced_motion: bool) -> bool {
        if reduced_motion {
            return false;
        }
        let Some(started) = self.transition_started else {
            return false;
        };
        let dur = if self.active { FADE_IN } else { FADE_OUT };
        now.saturating_duration_since(started) < dur
    }

    fn alpha(&self, now: Instant) -> f32 {
        self.alpha_with_reduced(now, crate::state::is_reduced_motion())
    }

    fn alpha_with_reduced(&self, now: Instant, reduced_motion: bool) -> f32 {
        let target = if self.active { 1.0 } else { 0.0 };
        if reduced_motion {
            return target;
        }
        let Some(started) = self.transition_started else {
            return target;
        };
        let dur = if self.active { FADE_IN } else { FADE_OUT }.as_secs_f32();
        let t = (now.saturating_duration_since(started).as_secs_f32() / dur).clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        self.alpha_from + (target - self.alpha_from) * eased
    }

    pub fn should_render_on_output(&self, output_name: &str, now: Instant) -> bool {
        !self.items.is_empty() && self.output_name == output_name && self.alpha(now) > 0.001
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare_frame(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output_geo: Rectangle<i32, Logical>,
        usable_zone: Rectangle<i32, Logical>,
        scale: f64,
        look: OsdLook,
        below_media_osd: bool,
        now: Instant,
    ) -> Option<StickyHudFrame> {
        if !self.should_render_on_output(output_name, now) {
            return None;
        }
        let alpha = self.alpha(now);
        let logical_rect =
            compute_logical_rect(output_geo, usable_zone, self.items.len(), below_media_osd);
        let phys_x = (logical_rect.loc.x as f64 * scale).round() as i32;
        let phys_y = (logical_rect.loc.y as f64 * scale).round() as i32;
        let phys_w = ((logical_rect.size.w as f64 * scale).round() as i32).max(1);
        let phys_h = ((logical_rect.size.h as f64 * scale).round() as i32).max(1);
        let phys_rect = Rectangle::new(Point::from((phys_x, phys_y)), Size::from((phys_w, phys_h)));

        let fill_a = f64::from(look.bg_opacity.clamp(0.0, 1.0));
        let accent = malus_de_common::config::load_accent_color();
        let key = StickyCacheKey {
            phys_w,
            phys_h,
            scale_milli: (scale * 1000.0).round() as i32,
            fill_milli: (fill_a * 1000.0).round() as i32,
            glass: look.glass,
            is_dark: look.is_dark,
            accent: [accent.0, accent.1, accent.2].map(|v| (v * 255.0).round() as u8),
            items: self.items.clone(),
        };

        if self.cache_key.as_ref() != Some(&key)
            || self.render_buffer.is_none()
            || self.render_buffer_size != (phys_w, phys_h)
        {
            let data = paint_sticky_hud(
                phys_w,
                phys_h,
                logical_rect.size.w as f64,
                logical_rect.size.h as f64,
                scale,
                look,
                accent,
                &self.items,
            )?;
            if self.render_buffer.is_none() || self.render_buffer_size != (phys_w, phys_h) {
                self.render_buffer = Some(MemoryRenderBuffer::new(
                    Fourcc::Argb8888,
                    Size::from((phys_w, phys_h)),
                    1,
                    smithay::utils::Transform::Normal,
                    None,
                ));
                self.render_buffer_size = (phys_w, phys_h);
            }
            if let Some(ref mut buf) = self.render_buffer {
                let mut rctx = buf.render();
                let _ = rctx.draw(|dst| {
                    if dst.len() == data.len() {
                        dst.copy_from_slice(&data);
                    }
                    Result::<_, ()>::Ok(vec![Rectangle::from_size((phys_w, phys_h).into())])
                });
            }
            self.cache_key = Some(key);
        }

        let element = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            phys_rect.loc.to_f64(),
            self.render_buffer.as_ref()?,
            Some(alpha),
            None,
            None,
            Kind::Unspecified,
        )
        .ok()?;
        Some(StickyHudFrame {
            rect: phys_rect,
            alpha,
            look,
            element,
        })
    }
}

/// Dibuja el HUD de teclas retenidas con Liquid Glass (igual que el OSD de volumen/brillo).
#[allow(clippy::too_many_arguments)]
pub fn render_sticky_hud_frame(
    frame: &mut GlesFrame<'_, '_>,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
    blur: Option<&mut GaussianBlur>,
    shadow: Option<&WindowShadowPipeline>,
    hud: &StickyHudFrame,
) {
    let radius = (HUD_CORNER_RADIUS * scale) as f32;
    let exp = OSD_CORNER_EXPONENT as f32;
    if let Some(blur) = blur {
        if hud.look.glass {
            let scene = crate::cc_glass::Scene::balloon(
                hud.rect,
                radius,
                exp,
                hud.alpha,
                scale,
                1.0,
            );
            let _ = frame.with_context(|gl| {
                blur.capture_background_region(gl, projection, screen, scene.region(screen));
                blur.render_control_center(gl, projection, screen, &scene);
            });
        } else {
            let _ = frame.with_context(|gl| {
                let pad = (24.0 * scale).round() as i32;
                let around = Rectangle::new(
                    hud.rect.loc - Point::from((pad, pad)),
                    hud.rect.size + Size::from((pad * 2, pad * 2)),
                );
                blur.capture_background_region(gl, projection, screen, around);
                if let Some(shadow) = shadow {
                    shadow.render_menu_shadow_alpha_with_exponent(
                        gl, projection, hud.rect, radius, exp, scale, hud.alpha,
                    );
                }
                blur.set_refract_frost(
                    crate::blur::CC_TILE_BODY_BLUR_PT,
                    crate::blur::CC_TILE_LENS_GAIN,
                );
                blur.render_refraction_blur_with_exponent_alpha(
                    gl,
                    projection,
                    screen,
                    hud.rect,
                    radius,
                    exp,
                    scale as f32,
                    malus_de_common::config::CONTROL_CENTER_LENS,
                    true,
                    hud.alpha,
                );
                blur.set_refract_frost(0.0, 1.0);
            });
        }
    } else if let Some(shadow) = shadow {
        let _ = frame.with_context(|gl| {
            shadow.render_menu_shadow_alpha_with_exponent(
                gl, projection, hud.rect, radius, exp, scale, hud.alpha,
            );
        });
    }
    let _ = draw_render_elements(frame, 1.0, std::slice::from_ref(&hud.element), damage);
}

#[allow(clippy::too_many_arguments)]
fn paint_sticky_hud(
    phys_w: i32,
    phys_h: i32,
    log_w: f64,
    log_h: f64,
    scale: f64,
    look: OsdLook,
    accent: (f64, f64, f64),
    items: &[(StickyModifier, StickyState)],
) -> Option<Vec<u8>> {
    let mut surface = ImageSurface::create(Format::ARgb32, phys_w, phys_h).ok()?;
    let ctx = Context::new(&surface).ok()?;
    ctx.scale(scale, scale);

    let fill_a = f64::from(look.bg_opacity.clamp(0.0, 1.0));
    if fill_a > 0.001 || !look.glass {
        let a = if look.glass { fill_a } else { fill_a.max(0.76) };
        path_superellipse_rect(&ctx, 0.0, 0.0, log_w, log_h, HUD_CORNER_RADIUS, OSD_CORNER_EXPONENT);
        if look.is_dark {
            ctx.set_source_rgba(30.0 / 255.0, 30.0 / 255.0, 36.0 / 255.0, a);
        } else {
            ctx.set_source_rgba(244.0 / 255.0, 246.0 / 255.0, 250.0 / 255.0, a);
        }
        let _ = ctx.fill();
    }
    if !look.glass {
        path_superellipse_rect(&ctx, 0.5, 0.5, log_w - 1.0, log_h - 1.0, HUD_CORNER_RADIUS - 0.5, OSD_CORNER_EXPONENT);
        if look.is_dark {
            ctx.set_source_rgba(1.0, 1.0, 1.0, 0.16);
        } else {
            ctx.set_source_rgba(0.0, 0.0, 0.0, 0.12);
        }
        ctx.set_line_width(1.0);
        let _ = ctx.stroke();
    }

    let dark_text = !look.is_dark && fill_a > DARK_TEXT_ABOVE_OPACITY;
    let slot_y = (log_h - SLOT_SIZE as f64) * 0.5;

    for (idx, &(modifier, state)) in items.iter().enumerate() {
        let sx = HUD_PAD_X as f64 + idx as f64 * (SLOT_SIZE + SLOT_GAP) as f64;
        let locked = state == StickyState::Locked;
        let s = SLOT_SIZE as f64;

        // Cápsula circular de cada modificador: sutil cuando está retenido una vez,
        // rellena en alto contraste cuando está bloqueado con doble pulsación.
        ctx.new_sub_path();
        ctx.arc(sx + s * 0.5, slot_y + s * 0.5, s * 0.5, 0.0, std::f64::consts::TAU);
        let glyph_rgb = if locked {
            if dark_text {
                ctx.set_source_rgba(accent.0, accent.1, accent.2, 0.96);
                let _ = ctx.fill();
                (1.0, 1.0, 1.0, 1.0)
            } else {
                ctx.set_source_rgba(1.0, 1.0, 1.0, 0.96);
                let _ = ctx.fill();
                (accent.0, accent.1, accent.2, 1.0)
            }
        } else {
            if dark_text {
                ctx.set_source_rgba(0.0, 0.0, 0.0, 0.10);
            } else {
                ctx.set_source_rgba(1.0, 1.0, 1.0, 0.18);
            }
            let _ = ctx.fill();
            if dark_text {
                (0.0, 0.0, 0.0, 0.88)
            } else {
                (1.0, 1.0, 1.0, 0.92)
            }
        };

        let cx = sx + s * 0.5;
        let cy = slot_y + s * 0.5 - if locked { 2.0 } else { 0.0 };
        draw_modifier_glyph(&ctx, modifier, locked, cx, cy, glyph_rgb);

        // Barra pequeña de bloqueo en la parte inferior para distinguir Locked sin depender solo del color.
        if locked {
            let bw = 10.0;
            let bh = 2.2;
            let bx = cx - bw * 0.5;
            let by = slot_y + s - 6.0;
            ctx.set_source_rgba(glyph_rgb.0, glyph_rgb.1, glyph_rgb.2, 0.9);
            path_superellipse_rect(&ctx, bx, by, bw, bh, bh * 0.5, 2.0);
            let _ = ctx.fill();
        }
    }

    drop(ctx);
    surface.flush();
    let data = surface.data().ok()?.to_vec();
    Some(data)
}

fn draw_modifier_glyph(
    ctx: &Context,
    modifier: StickyModifier,
    locked: bool,
    cx: f64,
    cy: f64,
    (r, g, b, a): (f64, f64, f64, f64),
) {
    let _ = ctx.save();
    ctx.set_source_rgba(r, g, b, a);
    ctx.set_line_cap(cairo::LineCap::Round);
    ctx.set_line_join(cairo::LineJoin::Round);

    match modifier {
        StickyModifier::Control => {
            ctx.set_line_width(2.0);
            ctx.move_to(cx - 5.8, cy + 2.8);
            ctx.line_to(cx, cy - 3.6);
            ctx.line_to(cx + 5.8, cy + 2.8);
            let _ = ctx.stroke();
        }
        StickyModifier::Option => {
            ctx.set_line_width(1.85);
            ctx.move_to(cx - 7.4, cy - 4.4);
            ctx.line_to(cx - 2.6, cy - 4.4);
            ctx.line_to(cx + 2.8, cy + 4.4);
            ctx.line_to(cx + 7.4, cy + 4.4);
            let _ = ctx.stroke();
            ctx.move_to(cx + 1.4, cy - 4.4);
            ctx.line_to(cx + 7.4, cy - 4.4);
            let _ = ctx.stroke();
        }
        StickyModifier::Shift => {
            ctx.set_line_width(1.7);
            ctx.move_to(cx, cy - 6.8);
            ctx.line_to(cx + 6.6, cy + 0.1);
            ctx.line_to(cx + 2.9, cy + 0.1);
            ctx.line_to(cx + 2.9, cy + 5.8);
            ctx.line_to(cx - 2.9, cy + 5.8);
            ctx.line_to(cx - 2.9, cy + 0.1);
            ctx.line_to(cx - 6.6, cy + 0.1);
            ctx.close_path();
            if locked {
                let _ = ctx.fill_preserve();
            }
            let _ = ctx.stroke();
        }
        StickyModifier::Command => {
            ctx.set_line_width(1.7);
            let s = 2.9;
            let rad = 2.4;
            ctx.new_sub_path();
            ctx.move_to(cx - s, cy - s - rad);
            ctx.line_to(cx - s, cy + s + rad);
            ctx.arc(cx - s - rad, cy + s + rad, rad, 0.0, 3.0 * FRAC_PI_2);
            ctx.line_to(cx + s + rad, cy + s);
            ctx.arc(cx + s + rad, cy + s + rad, rad, 3.0 * FRAC_PI_2, PI);
            ctx.line_to(cx + s, cy - s - rad);
            ctx.arc(cx + s + rad, cy - s - rad, rad, PI, FRAC_PI_2);
            ctx.line_to(cx - s - rad, cy - s);
            ctx.arc(cx - s - rad, cy - s - rad, rad, FRAC_PI_2, 0.0);
            ctx.close_path();
            let _ = ctx.stroke();
        }
    }

    let _ = ctx.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_rect_grows_with_modifier_count_and_stacks_below_media_osd() {
        let out = Rectangle::new(Point::from((0, 0)), Size::from((1280, 800)));
        let usable = Rectangle::new(Point::from((0, 28)), Size::from((1280, 772)));
        let one = compute_logical_rect(out, usable, 1, false);
        let four = compute_logical_rect(out, usable, 4, false);
        assert!(four.size.w > one.size.w);
        assert_eq!(one.loc.x + one.size.w, four.loc.x + four.size.w);

        let stacked = compute_logical_rect(out, usable, 2, true);
        assert_eq!(stacked.loc.y, one.loc.y + OSD_HEIGHT + BELOW_MEDIA_OSD_GAP);
    }

    #[test]
    fn hud_fades_and_clears_buffer_when_modifiers_release() {
        let t0 = Instant::now();
        let mut hud = StickyKeysHud::default();
        hud.sync_with_reduced(&[(StickyModifier::Shift, StickyState::Once)], "eDP-1".into(), t0, false);
        assert!(hud.take_dirty());
        assert!(hud.is_animating_with_reduced(t0 + Duration::from_millis(20), false));
        assert!(hud.tick_with_reduced(t0 + FADE_IN, false));
        assert!(!hud.is_animating_with_reduced(t0 + FADE_IN, false));
        assert!((hud.alpha_with_reduced(t0 + FADE_IN, false) - 1.0).abs() < 1e-4);

        let t1 = t0 + Duration::from_secs(1);
        hud.sync_with_reduced(&[], "eDP-1".into(), t1, false);
        assert!(hud.take_dirty());
        assert!(hud.is_animating_with_reduced(t1 + Duration::from_millis(20), false));
        assert!(hud.tick_with_reduced(t1 + FADE_OUT, false));
        assert!(hud.items.is_empty());
        assert_eq!(hud.alpha_with_reduced(t1 + FADE_OUT, false), 0.0);
    }

    #[test]
    fn reduced_motion_shows_and_hides_immediately() {
        let t0 = Instant::now();
        let mut hud = StickyKeysHud::default();
        hud.sync_with_reduced(&[(StickyModifier::Command, StickyState::Locked)], "eDP-1".into(), t0, true);
        assert!(!hud.is_animating_with_reduced(t0, true));
        assert_eq!(hud.alpha_with_reduced(t0, true), 1.0);

        hud.sync_with_reduced(&[], "eDP-1".into(), t0 + Duration::from_millis(10), true);
        assert!(!hud.is_animating_with_reduced(t0 + Duration::from_millis(10), true));
        assert!(hud.items.is_empty());
        assert_eq!(hud.alpha_with_reduced(t0 + Duration::from_millis(10), true), 0.0);
    }

    #[test]
    fn paint_draws_visible_pixels_for_all_modifiers() {
        let items = [
            (StickyModifier::Control, StickyState::Once),
            (StickyModifier::Option, StickyState::Once),
            (StickyModifier::Shift, StickyState::Locked),
            (StickyModifier::Command, StickyState::Locked),
        ];
        let look = OsdLook { is_dark: true, bg_opacity: 0.4, glass: true };
        let rect = compute_logical_rect(
            Rectangle::from_size(Size::from((1280, 800))),
            Rectangle::from_size(Size::from((1280, 800))),
            items.len(),
            false,
        );
        let data = paint_sticky_hud(
            rect.size.w * 2,
            rect.size.h * 2,
            rect.size.w as f64,
            rect.size.h as f64,
            2.0,
            look,
            (0.0, 0.48, 1.0),
            &items,
        )
        .expect("Cairo debe pintar el HUD de teclas retenidas");
        assert!(data.chunks_exact(4).any(|px| px[3] > 200));
    }
}
