//! Efectos Liquid Glass del Centro de Control (lente refractiva + filo especular superior/inferior)
//! y utilidades de contenedores squircle (`n = 4.2`) enlazados al radio de las ventanas de Malus DE.

use contacts_core::model::POSTER_PALETTES;
use gtk4::cairo::{Context, Filter, Format, ImageSurface};
use gtk4::prelude::*;
use gtk4::{DrawingArea, Overlay, StateFlags, Widget};
use malus_de_common::config::DisplaysConfig;
use malus_de_ui::shape;
use malus_de_ui::tokens::{concentric_radius, Rgba};

/// Evalúa el color del degradado vertical del póster en la fracción vertical `t ∈ [0, 1]`.
pub fn sample_poster_gradient(palette_idx: usize, t: f64) -> [f64; 3] {
    let idx = palette_idx.min(POSTER_PALETTES.len() - 1);
    let (_, top, mid, bot) = POSTER_PALETTES[idx];
    let t = t.clamp(0.0, 1.0);
    if t <= 0.54 {
        let k = t / 0.54;
        [
            top[0] + (mid[0] - top[0]) * k,
            top[1] + (mid[1] - top[1]) * k,
            top[2] + (mid[2] - top[2]) * k,
        ]
    } else {
        let k = (t - 0.54) / 0.46;
        [
            mid[0] + (bot[0] - mid[0]) * k,
            mid[1] + (bot[1] - mid[1]) * k,
            mid[2] + (bot[2] - mid[2]) * k,
        ]
    }
}

/// Curva de luz de borde idéntica al shader `rim_light` de `crates/compositor/src/cc_glass.rs`.
#[inline]
fn rim_light(d: f64) -> (f64, f64) {
    let x = 0.37 * d.clamp(0.0, 0.5) + 0.21 * (d - 0.5).clamp(0.0, 0.5);
    let y = d.clamp(0.0, 1.0);
    (x, y)
}

#[inline]
fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Renderiza una superficie Liquid Glass con la óptica exacta de los controles del Centro de Control
/// (`crates/compositor/src/cc_glass.rs`):
/// - Distancia y normal de superelipse (`exponent = 2.0` para círculos perfectos, `4.2` para squircles).
/// - Lente refractiva `s(d) = d + D·(1 − d/W)^k` muestreando el degradado del póster.
/// - Realce de saturación + moderación de luminancia para legibilidad de texto blanco.
/// - Filo especular superior e inferior (`|n.y|^2.2`) + halo interno `exp(-(d-1)/1.5)` + trazo lateral oscuro.
#[allow(clippy::too_many_arguments)]
pub fn paint_cc_glass_surface(
    cr: &Context,
    w: f64,
    h: f64,
    radius: f64,
    exponent: f64,
    palette_idx: usize,
    y_norm_top: f64,
    y_norm_span: f64,
    hover: f64,
    press: f64,
    scale: f64,
) {
    let scale = scale.clamp(1.0, 2.0);
    let pw = (w * scale).ceil() as i32;
    let ph = (h * scale).ceil() as i32;
    if pw < 2 || ph < 2 {
        return;
    }

    let Ok(mut surface) = ImageSurface::create(Format::ARgb32, pw, ph) else {
        return;
    };

    let reduce = malus_de_common::config::load_reduce_transparency();
    let half_w = w * 0.5;
    let half_h = h * 0.5;
    let min_half = half_w.min(half_h);
    let r = radius.clamp(1.0, min_half);
    let half_px = 0.5 / scale;
    let fit = (min_half / 32.0).clamp(0.3, 1.0);
    let lens_d = if reduce { 0.0 } else { 56.7 * fit };
    let lens_w = 17.5 * fit;
    let lens_k = 3.12;

    let stride = surface.stride() as usize;
    if let Ok(mut data) = surface.data() {
        for py in 0..ph {
            let y_pt = (py as f64 + 0.5) / scale;
            let rel_y = y_pt - half_h;
            let sy = if rel_y < 0.0 { -1.0 } else { 1.0 };
            for px in 0..pw {
                let x_pt = (px as f64 + 0.5) / scale;
                let rel_x = x_pt - half_w;
                let sx = if rel_x < 0.0 { -1.0 } else { 1.0 };

                let qx = rel_x.abs() - half_w + r;
                let qy = rel_y.abs() - half_h + r;
                let cx = qx.max(0.0);
                let cy = qy.max(0.0);

                let (dist, nx, ny_raw) = if cx > 0.0 && cy > 0.0 {
                    let l = (cx.powf(exponent) + cy.powf(exponent)).powf(1.0 / exponent);
                    let gx = (cx / l).powf(exponent - 1.0);
                    let gy = (cy / l).powf(exponent - 1.0);
                    let gl = gx.hypot(gy).max(1e-4);
                    ((l - r) / gl, sx * gx / gl, sy * gy / gl)
                } else if qx > qy {
                    (qx - r, sx, 0.0)
                } else {
                    (qy - r, 0.0, sy)
                };

                let cover = (0.5 - dist * scale).clamp(0.0, 1.0);
                let d_pt = -dist;

                // Trazo oscuro de medio punto por fuera, concentrado en los laterales
                let outside = (((-d_pt + half_px).min(0.5) - (-d_pt - half_px).max(0.0)).clamp(0.0, 1.0))
                    / (2.0 * half_px);
                let dark = 0.67 * nx.powi(4) * outside * (1.0 - cover);

                let at = py as usize * stride + px as usize * 4;
                if cover <= 0.0 {
                    if dark > 0.002 {
                        let a = (dark * 255.0).round() as u8;
                        data[at] = 0;
                        data[at + 1] = 0;
                        data[at + 2] = 0;
                        data[at + 3] = a;
                    }
                    continue;
                }

                // Normal de cápsula para la lente refractiva
                let cap_x = (rel_x.abs() - half_w + min_half).max(0.0);
                let cap_y = (rel_y.abs() - half_h + min_half).max(0.0);
                let cap_len = cap_x.hypot(cap_y);
                let lens_ny = if cap_len > 1e-3 {
                    sy * cap_y / cap_len
                } else {
                    ny_raw
                };

                let d_in = d_pt.max(0.0);
                let disp = lens_d * (1.0 - d_in / lens_w).clamp(0.0, 1.0).powf(lens_k);
                let sample_y = ((y_pt - lens_ny * disp) / h.max(1.0)).clamp(-0.6, 1.6);
                let mut col = sample_poster_gradient(palette_idx, y_norm_top + sample_y * y_norm_span);

                // Balanceo óptico del Centro de Control (cc_glass.rs)
                let luma = 0.2126 * col[0] + 0.7152 * col[1] + 0.0722 * col[2];
                for c in &mut col {
                    let sat = luma + (*c - luma) * 1.72;
                    *c = 0.72 * sat + 0.115;
                }
                let bright = 0.2126 * col[0] + 0.7152 * col[1] + 0.0722 * col[2];
                let tame = smoothstep(0.38, 0.56, bright) * 0.45;
                let calm_b = bright.min(0.20 + 0.55 * bright);
                for c in &mut col {
                    let calm = calm_b + (*c - bright) * 1.22;
                    *c = *c + (calm - *c) * tame;
                }

                // Filo y halo especular: fuertes arriba y abajo, se apagan en los costados
                let ny = ny_raw.abs().powf(2.2);
                let glow = if d_in >= 1.0 {
                    (-(d_in - 1.0) / 1.8).exp()
                } else {
                    0.0
                };
                let (r1x, r1y) = rim_light(d_pt + half_px);
                let (r0x, r0y) = rim_light(d_pt - half_px);
                let rim_x = (r1x - r0x) / (2.0 * half_px);
                let rim_y = (r1y - r0y) / (2.0 * half_px);

                let c_luma = 0.2126 * col[0] + 0.7152 * col[1] + 0.0722 * col[2];
                let press_boost = 1.0 + 0.34 * press;
                let hover_lift = 0.055 * hover;

                let mut rgb = [0.0; 3];
                for i in 0..3 {
                    let base = col[i].clamp(0.0, 1.0);
                    let tinted = (base - 0.58 * c_luma).max(0.0);
                    let edge = (rim_x * 1.05 + 0.46 * rim_y * tinted) * ny;
                    let lit = base * press_boost
                        + hover_lift
                        + (0.085 + 0.14 * tinted) * glow * ny;
                    rgb[i] = (lit * cover + edge).clamp(0.0, 1.0);
                }

                let a_out = (cover + dark * (1.0 - cover)).clamp(0.0, 1.0);
                // Cairo ARgb32 es BGRA premultiplicado en little-endian
                data[at] = (rgb[2] * 255.0).round() as u8;
                data[at + 1] = (rgb[1] * 255.0).round() as u8;
                data[at + 2] = (rgb[0] * 255.0).round() as u8;
                data[at + 3] = (a_out * 255.0).round() as u8;
            }
        }
    }

    let _ = cr.save();
    cr.scale(1.0 / scale, 1.0 / scale);
    if cr.set_source_surface(&surface, 0.0, 0.0).is_ok() {
        cr.source().set_filter(Filter::Bilinear);
        let _ = cr.paint();
    }
    let _ = cr.restore();
}

/// Envuelve cualquier widget del panel derecho (tarjetas de póster, botones de acción o campos)
/// en un fondo squircle (`n = 4.2`) enlazado al radio de esquinas de la ventana.
pub fn wrap_squircle_card(
    child: &impl IsA<Widget>,
    fill: Rgba,
    hover_fill: Option<Rgba>,
    border: Rgba,
    inset_from_window: f64,
    interactive_widget: Option<&impl IsA<Widget>>,
) -> Overlay {
    let bg = DrawingArea::builder()
        .can_target(false)
        .hexpand(true)
        .vexpand(false)
        .build();
    let watch = interactive_widget.map(|w| w.as_ref().downgrade());
    bg.set_draw_func(move |_, cr, w, h| {
        let (wf, hf) = (f64::from(w), f64::from(h));
        if wf < 2.0 || hf < 2.0 {
            return;
        }
        let win_r = DisplaysConfig::current_window_corner_radius();
        let r = concentric_radius(win_r, inset_from_window, hf).max(10.0).min(hf * 0.5);
        let color = if let (Some(hf_col), Some(w_ref)) = (hover_fill, watch.as_ref().and_then(|w| w.upgrade())) {
            let flags = w_ref.state_flags();
            if flags.contains(StateFlags::ACTIVE) {
                hf_col.with_alpha((hf_col.a * 1.25).min(0.45))
            } else if flags.contains(StateFlags::PRELIGHT) {
                hf_col
            } else {
                fill
            }
        } else {
            fill
        };
        shape::squircle(cr, 0.0, 0.0, wf, hf, r);
        shape::fill(cr, color);
        if border.a > 0.004 {
            shape::hairline(cr, 0.0, 0.0, wf, hf, r, border);
        }
    });
    if let Some(w) = interactive_widget {
        let bg_ref = bg.clone();
        w.as_ref().connect_state_flags_changed(move |_, _| bg_ref.queue_draw());
    }
    let ov = Overlay::builder().child(&bg).hexpand(true).build();
    ov.add_overlay(child);
    ov.set_measure_overlay(child, true);
    ov
}

/// Envuelve un botón en el efecto Liquid Glass del Centro de Control con forma squircle
/// concéntrica al radio de la ventana (botón «Editar» del póster).
pub fn wrap_cc_glass_button(
    btn: &gtk4::Button,
    palette_idx: usize,
    y_norm_top: f64,
    y_norm_span: f64,
    inset_from_window: f64,
) -> Overlay {
    let bg = DrawingArea::builder()
        .can_target(false)
        .hexpand(false)
        .vexpand(false)
        .build();
    let btn_w = btn.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(b) = btn_w.upgrade() else { return };
        let (wf, hf) = (f64::from(w), f64::from(h));
        if wf < 4.0 || hf < 4.0 {
            return;
        }
        let flags = b.state_flags();
        let hover = if flags.contains(StateFlags::PRELIGHT) { 1.0 } else { 0.0 };
        let press = if flags.contains(StateFlags::ACTIVE) { 1.0 } else { 0.0 };
        let win_r = DisplaysConfig::current_window_corner_radius();
        let r = concentric_radius(win_r, inset_from_window, hf);
        let scale = f64::from(area.scale_factor()).max(1.0);
        paint_cc_glass_surface(
            cr,
            wf,
            hf,
            r,
            4.2,
            palette_idx,
            y_norm_top,
            y_norm_span,
            hover,
            press,
            scale,
        );
    });
    let bg_ref = bg.clone();
    btn.connect_state_flags_changed(move |_, _| bg_ref.queue_draw());

    let ov = Overlay::builder()
        .child(&bg)
        .valign(gtk4::Align::Center)
        .build();
    ov.add_overlay(btn);
    ov.set_measure_overlay(btn, true);
    ov
}

/// Envuelve el botón «OK» del modo edición en el mismo efecto Liquid Glass del Centro de Control
/// teñido con el color de énfasis activo y con radio squircle concéntrico a la esquina de la ventana.
pub fn wrap_cc_glass_accent_button(btn: &gtk4::Button, inset_from_window: f64) -> Overlay {
    let bg = DrawingArea::builder()
        .can_target(false)
        .hexpand(false)
        .vexpand(false)
        .build();
    malus_de_ui::paint::repaint_on_accent_change(&bg);
    let btn_w = btn.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(b) = btn_w.upgrade() else { return };
        let (wf, hf) = (f64::from(w), f64::from(h));
        if wf < 4.0 || hf < 4.0 {
            return;
        }
        let flags = b.state_flags();
        let hover = if flags.contains(StateFlags::PRELIGHT) { 1.0 } else { 0.0 };
        let press = if flags.contains(StateFlags::ACTIVE) { 1.0 } else { 0.0 };
        let win_r = DisplaysConfig::current_window_corner_radius();
        let r = concentric_radius(win_r, inset_from_window, hf);
        let acc = malus_de_ui::paint::theme_accent(area);
        let scale = f64::from(area.scale_factor()).max(1.0);

        // Relleno squircle con gradiente del color de énfasis + brillo superior/inferior Liquid Glass
        let boost = 1.0 + 0.07 * hover - 0.10 * press;
        let top = [
            (acc.r * 1.14 * boost).min(1.0),
            (acc.g * 1.14 * boost).min(1.0),
            (acc.b * 1.14 * boost).min(1.0),
        ];
        let bot = [
            (acc.r * 0.90 * boost).min(1.0),
            (acc.g * 0.90 * boost).min(1.0),
            (acc.b * 0.90 * boost).min(1.0),
        ];

        let pw = (wf * scale).ceil() as i32;
        let ph = (hf * scale).ceil() as i32;
        if pw < 2 || ph < 2 {
            return;
        }
        let Ok(mut surface) = ImageSurface::create(Format::ARgb32, pw, ph) else {
            return;
        };
        let half_w = wf * 0.5;
        let half_h = hf * 0.5;
        let r_clamped = r.clamp(1.0, half_w.min(half_h));
        let half_px = 0.5 / scale;
        let stride = surface.stride() as usize;

        if let Ok(mut data) = surface.data() {
            for py in 0..ph {
                let y_pt = (py as f64 + 0.5) / scale;
                let rel_y = y_pt - half_h;
                let sy = if rel_y < 0.0 { -1.0 } else { 1.0 };
                let grad_t = (y_pt / hf).clamp(0.0, 1.0);
                for px in 0..pw {
                    let x_pt = (px as f64 + 0.5) / scale;
                    let rel_x = x_pt - half_w;
                    let sx = if rel_x < 0.0 { -1.0 } else { 1.0 };

                    let qx = rel_x.abs() - half_w + r_clamped;
                    let qy = rel_y.abs() - half_h + r_clamped;
                    let cx = qx.max(0.0);
                    let cy = qy.max(0.0);

                    let (dist, nx, ny_raw) = if cx > 0.0 && cy > 0.0 {
                        let exp = 4.2_f64;
                        let l = (cx.powf(exp) + cy.powf(exp)).powf(1.0 / exp);
                        let gx = (cx / l).powf(exp - 1.0);
                        let gy = (cy / l).powf(exp - 1.0);
                        let gl = gx.hypot(gy).max(1e-4);
                        ((l - r_clamped) / gl, sx * gx / gl, sy * gy / gl)
                    } else if qx > qy {
                        (qx - r_clamped, sx, 0.0)
                    } else {
                        (qy - r_clamped, 0.0, sy)
                    };

                    let cover = (0.5 - dist * scale).clamp(0.0, 1.0);
                    let d_pt = -dist;
                    let outside = (((-d_pt + half_px).min(0.5) - (-d_pt - half_px).max(0.0))
                        .clamp(0.0, 1.0))
                        / (2.0 * half_px);
                    let dark = 0.24 * nx.powi(4) * outside * (1.0 - cover);
                    let at = py as usize * stride + px as usize * 4;
                    if cover <= 0.0 {
                        if dark > 0.002 {
                            data[at] = 0;
                            data[at + 1] = 0;
                            data[at + 2] = 0;
                            data[at + 3] = (dark * 255.0).round() as u8;
                        }
                        continue;
                    }

                    let d_in = d_pt.max(0.0);
                    let ny = ny_raw.abs().powf(2.0);
                    let glow = if d_in >= 1.0 {
                        (-(d_in - 1.0) / 2.2).exp()
                    } else {
                        0.0
                    };
                    let (r1x, _) = rim_light(d_pt + half_px);
                    let (r0x, _) = rim_light(d_pt - half_px);
                    let rim_x = (r1x - r0x) / (2.0 * half_px);

                    let mut rgb = [0.0; 3];
                    for i in 0..3 {
                        let base = top[i] + (bot[i] - top[i]) * grad_t;
                        let sheen = 0.14 * (1.0 - grad_t).powi(3);
                        let edge = rim_x * 0.92 * ny;
                        let lit = base + sheen + 0.11 * glow * ny;
                        rgb[i] = (lit * cover + edge).clamp(0.0, 1.0);
                    }
                    let a_out = (cover + dark * (1.0 - cover)).clamp(0.0, 1.0);
                    data[at] = (rgb[2] * 255.0).round() as u8;
                    data[at + 1] = (rgb[1] * 255.0).round() as u8;
                    data[at + 2] = (rgb[0] * 255.0).round() as u8;
                    data[at + 3] = (a_out * 255.0).round() as u8;
                }
            }
        }

        let _ = cr.save();
        cr.scale(1.0 / scale, 1.0 / scale);
        if cr.set_source_surface(&surface, 0.0, 0.0).is_ok() {
            cr.source().set_filter(Filter::Bilinear);
            let _ = cr.paint();
        }
        let _ = cr.restore();
    });
    let bg_ref = bg.clone();
    btn.connect_state_flags_changed(move |_, _| bg_ref.queue_draw());

    let ov = Overlay::builder()
        .child(&bg)
        .valign(gtk4::Align::Center)
        .build();
    ov.add_overlay(btn);
    ov.set_measure_overlay(btn, true);
    ov
}

/// Envuelve un botón circular (Mensaje, Llamar, Video, Correo) en Liquid Glass circular del Centro de Control.
pub fn wrap_cc_glass_circle_button(
    btn: &gtk4::Button,
    palette_idx: usize,
    y_norm_top: f64,
    y_norm_span: f64,
) -> Overlay {
    let bg = DrawingArea::builder()
        .can_target(false)
        .hexpand(false)
        .vexpand(false)
        .build();
    let btn_w = btn.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(b) = btn_w.upgrade() else { return };
        let (wf, hf) = (f64::from(w), f64::from(h));
        if wf < 4.0 || hf < 4.0 {
            return;
        }
        let flags = b.state_flags();
        let enabled = b.is_sensitive();
        let hover = if enabled && flags.contains(StateFlags::PRELIGHT) { 1.0 } else { 0.0 };
        let press = if enabled && flags.contains(StateFlags::ACTIVE) { 1.0 } else { 0.0 };
        let scale = f64::from(area.scale_factor()).max(1.0);
        if !enabled {
            cr.push_group();
            paint_cc_glass_surface(
                cr,
                wf,
                hf,
                wf.min(hf) * 0.5,
                2.0,
                palette_idx,
                y_norm_top,
                y_norm_span,
                0.0,
                0.0,
                scale,
            );
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(0.56);
        } else {
            paint_cc_glass_surface(
                cr,
                wf,
                hf,
                wf.min(hf) * 0.5,
                2.0,
                palette_idx,
                y_norm_top,
                y_norm_span,
                hover,
                press,
                scale,
            );
        }
    });
    let bg_ref = bg.clone();
    btn.connect_state_flags_changed(move |_, _| bg_ref.queue_draw());

    let ov = Overlay::builder()
        .child(&bg)
        .valign(gtk4::Align::Center)
        .build();
    ov.add_overlay(btn);
    ov.set_measure_overlay(btn, true);
    ov
}
