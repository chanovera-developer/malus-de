//! Popover con flecha estilo Finder (macOS Tahoe) para los menús de la barra de herramientas.
//!
//! El popup contiene una franja superior con la flecha (que apunta al centro del botón) y debajo
//! el cuerpo. El relleno translúcido y el reflejo de cristal se dibujan aquí con un único contorno
//! (cuerpo squircle n=4.2 + flecha), de modo que el reflejo sigue la curva de la flecha en lugar
//! de cruzar su base. El compositor solo desenfoca y sombrea el cuerpo, y lo recorta con el mismo
//! squircle (aviso IPC `PopupArrow`). El radio es concéntrico con la ventana: radio de ventana −
//! separación de la barra al borde, igual que las cápsulas de la barra.

use gtk4::cairo::Context;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{gdk, DrawingArea, Orientation, Overlay, Popover};
use std::cell::RefCell;
use std::rc::Rc;

/// Altura de la flecha (px lógicos).
pub const ARROW_HEIGHT: i32 = 11;
/// Ancho de la base de la flecha (px lógicos).
const ARROW_BASE: f64 = 28.0;
/// Separación entre el borde inferior del botón y la punta de la flecha (la cápsula tiene 4 px de
/// relleno, así que la punta queda ~4 px por debajo de la cápsula, como en Finder).
const ARROW_GAP: i32 = 8;
/// Exponente del squircle (el mismo que usa el compositor para recortar el cuerpo).
const SQUIRCLE_EXPONENT: f64 = 4.2;
const SQUIRCLE_SEGMENTS: usize = 24;

/// Radio del cuerpo, concéntrico con la ventana.
pub fn body_radius() -> f64 {
    crate::glass_pill::toolbar_pill_radius(f64::MAX)
}

pub struct FinderPopover {
    pub popover: Popover,
    /// Caja vertical del cuerpo, donde va el contenido del menú.
    pub body: gtk4::Box,
}

/// Crea un popover estilo Finder de `width` px lógicos con la clase extra `extra_class`.
pub fn new(extra_class: &str, width: i32) -> FinderPopover {
    let popover = Popover::builder()
        .has_arrow(false)
        .css_classes(["malus-popover-menu", "branches-finder-popover", extra_class])
        .build();
    popover.set_offset(0, ARROW_GAP);

    let arrow_spacer = gtk4::Box::builder().height_request(ARROW_HEIGHT).build();
    let body = gtk4::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .width_request(width)
        .css_classes(["branches-finder-popover-body"])
        .build();
    let content = gtk4::Box::new(Orientation::Vertical, 0);
    content.append(&arrow_spacer);
    content.append(&body);

    // Fondo (relleno) debajo del contenido y reflejo de cristal encima, ambos con el contorno
    // completo cuerpo + flecha.
    let fill = DrawingArea::builder().can_target(false).build();
    let rim = DrawingArea::builder().can_target(false).build();
    let root = Overlay::new();
    root.set_child(Some(&fill));
    root.add_overlay(&content);
    root.set_measure_overlay(&content, true);
    root.add_overlay(&rim);
    popover.set_child(Some(&root));

    let pop_weak = popover.downgrade();
    fill.set_draw_func(move |area, cr, w, h| {
        if let Some(pop) = pop_weak.upgrade() {
            draw_fill(&pop, area, cr, w as f64, h as f64);
        }
    });
    let pop_weak = popover.downgrade();
    rim.set_draw_func(move |area, cr, w, h| {
        if let Some(pop) = pop_weak.upgrade() {
            draw_rim(&pop, area, cr, w as f64, h as f64);
        }
    });

    // Avisar al compositor antes de cada apertura, y redibujar cuando el popup se coloca (el
    // compositor puede desplazarlo para que quepa en pantalla, y la flecha debe seguir al botón).
    popover.connect_show(|_| {
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::PopupArrow {
                pid: std::process::id(),
                arrow_height: ARROW_HEIGHT as f64,
                radius: body_radius(),
            },
        );
    });
    let layout_handler: Rc<RefCell<Option<(gdk::Surface, glib::SignalHandlerId)>>> =
        Rc::new(RefCell::new(None));
    {
        let handler = layout_handler.clone();
        let (fill, rim) = (fill.clone(), rim.clone());
        popover.connect_map(move |pop| {
            fill.queue_draw();
            rim.queue_draw();
            if let Some(surface) = pop.surface() {
                let (fill_c, rim_c) = (fill.clone(), rim.clone());
                let id = surface.connect_layout(move |_, _, _| {
                    fill_c.queue_draw();
                    rim_c.queue_draw();
                });
                if let Some((old_surface, old_id)) = handler.borrow_mut().replace((surface, id)) {
                    old_surface.disconnect(old_id);
                }
            }
        });
    }
    popover.connect_unmap(move |_| {
        if let Some((surface, id)) = layout_handler.borrow_mut().take() {
            surface.disconnect(id);
        }
    });

    FinderPopover { popover, body }
}

/// Geometría del popover en coordenadas del área de dibujo.
struct Shape {
    bx: f64,
    by: f64,
    bw: f64,
    bh: f64,
    r: f64,
    arrow_cx: f64,
}

fn shape(pop: &Popover, area: &DrawingArea, w: f64, h: f64) -> Option<Shape> {
    let ah = ARROW_HEIGHT as f64;
    if w < 8.0 || h <= ah + 8.0 {
        return None;
    }
    let (bw, bh) = (w, h - ah);
    let r = body_radius().min(bw / 2.0).min(bh / 2.0).max(1.0);
    let half = ARROW_BASE / 2.0;
    let lo = r + half;
    let hi = (w - r - half).max(lo);
    let arrow_cx = arrow_center_x(pop, area.upcast_ref())
        .unwrap_or(w / 2.0)
        .clamp(lo, hi);
    Some(Shape { bx: 0.0, by: ah, bw, bh, r, arrow_cx })
}

fn squircle_arc(cr: &Context, cx: f64, cy: f64, r: f64, a0: f64, a1: f64) {
    let power = 2.0 / SQUIRCLE_EXPONENT;
    for step in 1..=SQUIRCLE_SEGMENTS {
        let a = a0 + (a1 - a0) * step as f64 / SQUIRCLE_SEGMENTS as f64;
        let x = a.cos().signum() * a.cos().abs().powf(power);
        let y = a.sin().signum() * a.sin().abs().powf(power);
        cr.line_to(cx + r * x, cy + r * y);
    }
}

/// Contorno del cuerpo squircle con la flecha en el borde superior (si `arrow` es `Some`):
/// flancos cóncavos que se funden con el cuerpo y punta redondeada.
fn bubble_path(cr: &Context, bx: f64, by: f64, bw: f64, bh: f64, r: f64, arrow: Option<(f64, f64, f64)>) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let r = r.min(bw / 2.0).min(bh / 2.0).max(0.5);
    let (right, bottom) = (bx + bw, by + bh);
    cr.new_sub_path();
    cr.move_to(bx + r, by);
    if let Some((cx, base, th)) = arrow {
        let half = (base / 2.0).min((bw / 2.0 - r).max(0.0));
        if half >= 4.0 && th >= 2.0 {
            let cx = cx.clamp(bx + r + half, right - r - half);
            let tip = 2.4;
            cr.line_to(cx - half, by);
            cr.curve_to(cx - half * 0.52, by, cx - half * 0.34, by - th + tip * 1.1, cx - tip, by - th + tip * 0.62);
            cr.curve_to(cx - tip * 0.45, by - th, cx + tip * 0.45, by - th, cx + tip, by - th + tip * 0.62);
            cr.curve_to(cx + half * 0.34, by - th + tip * 1.1, cx + half * 0.52, by, cx + half, by);
        }
    }
    cr.line_to(right - r, by);
    squircle_arc(cr, right - r, by + r, r, -FRAC_PI_2, 0.0);
    cr.line_to(right, bottom - r);
    squircle_arc(cr, right - r, bottom - r, r, 0.0, FRAC_PI_2);
    cr.line_to(bx + r, bottom);
    squircle_arc(cr, bx + r, bottom - r, r, FRAC_PI_2, PI);
    cr.line_to(bx, by + r);
    squircle_arc(cr, bx + r, by + r, r, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

fn is_dark() -> bool {
    malus_de_common::config::is_dark_mode_active()
}

/// Relleno translúcido (misma opacidad Liquid Glass que el resto de menús de Branches).
fn draw_fill(pop: &Popover, area: &DrawingArea, cr: &Context, w: f64, h: f64) {
    if let Some(s) = shape(pop, area, w, h) {
        paint_fill(cr, &s, is_dark());
    }
}

fn paint_fill(cr: &Context, s: &Shape, dark: bool) {
    let scale = malus_de_common::config::current_liquid_glass_scale();
    bubble_path(cr, s.bx, s.by, s.bw, s.bh, s.r, Some((s.arrow_cx, ARROW_BASE, ARROW_HEIGHT as f64)));
    if dark {
        let a = malus_de_common::config::scaled_liquid_glass_alpha(0.78, scale, 0.14, 0.96);
        cr.set_source_rgba(34.0 / 255.0, 34.0 / 255.0, 38.0 / 255.0, a);
    } else {
        let a = malus_de_common::config::scaled_liquid_glass_alpha(0.76, scale, 0.14, 0.96);
        cr.set_source_rgba(250.0 / 255.0, 250.0 / 255.0, 251.0 / 255.0, a);
    }
    let _ = cr.fill();
}

/// Reflejo de cristal de 4 capas emplumadas (el mismo del compositor y del Dock): abraza las
/// curvas superior e inferior, sube por los flancos de la flecha y se desvanece en los laterales.
fn draw_rim(pop: &Popover, area: &DrawingArea, cr: &Context, w: f64, h: f64) {
    if let Some(s) = shape(pop, area, w, h) {
        paint_rim(cr, &s, w, h, is_dark());
    }
}

fn paint_rim(cr: &Context, s: &Shape, w: f64, h: f64, dark: bool) {
    let reduce = malus_de_common::config::load_reduce_transparency();
    let arrow = Some((s.arrow_cx, ARROW_BASE, ARROW_HEIGHT as f64));
    let curve_span = (s.r * 0.92).max(16.0).min(s.bh * 0.44);
    let top_stop = (curve_span / s.bh).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = cr.save();
    bubble_path(cr, s.bx, s.by, s.bw, s.bh, s.r, arrow);
    cr.clip();

    if !reduce {
        let (ts, bs) = if dark { (0.055, 0.03) } else { (0.12, 0.06) };
        let sheen = gtk4::cairo::LinearGradient::new(0.0, s.by, 0.0, s.by + s.bh);
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = cr.set_source(&sheen);
        cr.rectangle(0.0, 0.0, w, h);
        let _ = cr.fill();
    }

    let (top_peak, bot_peak) = match (reduce, dark) {
        (true, true) => (0.14, 0.08),
        (true, false) => (0.22, 0.14),
        (false, true) => (0.24, 0.15),
        (false, false) => (0.34, 0.22),
    };
    // (separación hacia dentro, grosor de línea, multiplicador de intensidad)
    let layers: [(f64, f64, f64); 4] = [
        (1.80, 5.2, 0.22),
        (1.20, 3.0, 0.34),
        (0.75, 1.3, 0.52),
        (0.55, 0.9, 0.78),
    ];
    for (inset, line_width, mult) in layers {
        let (iw, ih) = (s.bw - inset * 2.0, s.bh - inset * 2.0);
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        // La flecha interior conserva la altura para que su punta quede `inset` por dentro.
        bubble_path(
            cr,
            s.bx + inset,
            s.by + inset,
            iw,
            ih,
            (s.r - inset).max(1.0),
            Some((s.arrow_cx, ARROW_BASE - inset * 1.6, ARROW_HEIGHT as f64)),
        );
        // El degradado se extiende (PAD) por encima del cuerpo: la flecha recibe el brillo superior.
        let grad = gtk4::cairo::LinearGradient::new(0.0, s.by, 0.0, s.by + s.bh);
        let (tp, bp) = ((top_peak * mult).min(1.0), (bot_peak * mult).min(1.0));
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(top_stop * 0.39, 1.0, 1.0, 1.0, tp * 0.62);
        grad.add_color_stop_rgba(top_stop * 0.78, 1.0, 1.0, 1.0, tp * 0.12);
        grad.add_color_stop_rgba(top_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.28, 1.0, 1.0, 1.0, bp * 0.15);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.65, 1.0, 1.0, 1.0, bp * 0.65);
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);
        cr.set_line_width(line_width);
        let _ = cr.set_source(&grad);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

/// Centro horizontal del botón que abre el popover, en coordenadas de `area`.
fn arrow_center_x(popover: &Popover, area: &gtk4::Widget) -> Option<f64> {
    let parent = popover.parent()?;
    let parent_native = parent.native()?;
    let pb = parent.compute_bounds(&parent_native)?;
    let (parent_sx, _) = parent_native.surface_transform();
    let button_cx = pb.x() as f64 + pb.width() as f64 / 2.0 + parent_sx;

    let popup = popover.surface()?.downcast::<gdk::Popup>().ok()?;
    let (own_sx, _) = popover.surface_transform();
    let ab = area.compute_bounds(popover)?;
    Some(button_cx - popup.position_x() as f64 - own_sx - ab.x() as f64)
}

#[cfg(test)]
mod tests {
    #[test]
    fn body_radius_is_concentric_with_window() {
        let window_r = malus_de_common::config::DisplaysConfig::current_window_corner_radius();
        let expected = (window_r - crate::glass_pill::TOOLBAR_EDGE_GAP).max(0.0);
        assert!((super::body_radius() - expected).abs() < 1e-9);
    }
}
