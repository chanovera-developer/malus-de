use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{Align, Button, DragSource, DrawingArea, Image, Overlay, PropagationPhase};
use malus_de_common::config::{
    is_dark_mode_active, liquid_glass_scale_for, load_liquid_glass_opacity,
    scaled_liquid_glass_alpha, ControlCenterConfig, ControlWidgetKind, MenuBarConfig,
};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use std::cell::Cell;
use std::rc::Rc;

pub const CC_DRAG_PREFIX: &str = "malus-cc:";
pub const TRAY_DRAG_PREFIX: &str = "malus-tray:";

const SQUIRCLE_EXPONENT: f64 = 4.2;

thread_local! {
    static ACTIVE_DRAG_PAYLOAD: Cell<Option<DragPayload>> = const { Cell::new(None) };
}

/// Devuelve el control que se está arrastrando actualmente dentro de `malus-de-top-bar` (si hay uno).
pub fn active_drag_payload() -> Option<DragPayload> {
    ACTIVE_DRAG_PAYLOAD.with(|c| c.get())
}

/// Actualiza el control actualmente arrastrado para permitir vista previa en vivo al mover el puntero.
pub fn set_active_drag_payload(payload: Option<DragPayload>) {
    ACTIVE_DRAG_PAYLOAD.with(|c| c.set(payload));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragPayload {
    FromControlCenter(ControlWidgetKind),
    FromTray(ControlWidgetKind),
}

impl DragPayload {
    pub fn encode(self) -> String {
        match self {
            Self::FromControlCenter(kind) => format!("{CC_DRAG_PREFIX}{}", kind.id()),
            Self::FromTray(kind) => format!("{TRAY_DRAG_PREFIX}{}", kind.id()),
        }
    }

    pub fn decode(raw: &str) -> Option<Self> {
        if let Some(id) = raw.strip_prefix(CC_DRAG_PREFIX) {
            return ControlWidgetKind::from_id(id.trim()).map(Self::FromControlCenter);
        }
        if let Some(id) = raw.strip_prefix(TRAY_DRAG_PREFIX) {
            return ControlWidgetKind::from_id(id.trim()).map(Self::FromTray);
        }
        None
    }

    pub fn kind(self) -> ControlWidgetKind {
        match self {
            Self::FromControlCenter(k) | Self::FromTray(k) => k,
        }
    }
}

/// Traza un rectángulo con esquinas de superelipse continua de exponente arbitrario `exponent`
/// (`2.0` = círculo/cápsula exacto, `4.2` = squircle macOS).
pub fn superellipse_path(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    exponent: f64,
) {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.5 {
        cr.rectangle(x, y, w, h);
        return;
    }

    let steps = 16usize;
    let inv_n = 2.0 / exponent.max(1.0);
    let corner_pt = |cx: f64, cy: f64, sx: f64, sy: f64, t: f64| -> (f64, f64) {
        let theta = t * std::f64::consts::FRAC_PI_2;
        let dx = theta.cos().abs().powf(inv_n) * r;
        let dy = theta.sin().abs().powf(inv_n) * r;
        (cx + sx * dx, cy + sy * dy)
    };

    cr.new_sub_path();
    // Esquina superior derecha (de arriba hacia la derecha)
    let (cx_tr, cy_tr) = (x + w - r, y + r);
    for i in 0..=steps {
        let t = 1.0 - (i as f64 / steps as f64);
        let (px, py) = corner_pt(cx_tr, cy_tr, 1.0, -1.0, t);
        if i == 0 {
            cr.move_to(px, py);
        } else {
            cr.line_to(px, py);
        }
    }
    // Esquina inferior derecha
    let (cx_br, cy_br) = (x + w - r, y + h - r);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let (px, py) = corner_pt(cx_br, cy_br, 1.0, 1.0, t);
        cr.line_to(px, py);
    }
    // Esquina inferior izquierda
    let (cx_bl, cy_bl) = (x + r, y + h - r);
    for i in 0..=steps {
        let t = 1.0 - (i as f64 / steps as f64);
        let (px, py) = corner_pt(cx_bl, cy_bl, -1.0, 1.0, t);
        cr.line_to(px, py);
    }
    // Esquina superior izquierda
    let (cx_tl, cy_tl) = (x + r, y + r);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let (px, py) = corner_pt(cx_tl, cy_tl, -1.0, -1.0, t);
        cr.line_to(px, py);
    }
    cr.close_path();
}

/// Traza un rectángulo squircle continuo (`n = 4.2`) en Cairo, alineado con el blur GPU del compositor.
pub fn squircle_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    superellipse_path(cr, x, y, w, h, radius, SQUIRCLE_EXPONENT);
}

/// Traza una cápsula/círculo exacto (`n = 2.0`, arcos circulares con `r = min(w, h) / 2`),
/// alineado píxel a píxel con `render_captured_blur_round` del compositor.
pub fn capsule_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    let r = (w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.5 {
        cr.rectangle(x, y, w, h);
        return;
    }
    let pi = std::f64::consts::PI;
    let half_pi = std::f64::consts::FRAC_PI_2;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -half_pi, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, half_pi);
    cr.arc(x + r, y + h - r, r, half_pi, pi);
    cr.arc(x + r, y + r, r, pi, pi + half_pi);
    cr.close_path();
}

/// Dibuja el reflejo de cristal curvo difuminado de 4 capas (3 emplumadas + 1 línea exterior fina)
/// idéntico al Dock: sigue las curvas superior e inferior y se desvanece a 0.0 en los laterales.
#[allow(clippy::too_many_arguments)]
fn draw_crystal_glass_rim(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    exponent: f64,
    is_capsule: bool,
    is_dark: bool,
    hovered: bool,
) {
    if w <= 4.0 || h <= 4.0 {
        return;
    }

    let effective_r = if is_capsule {
        (w * 0.5).min(h * 0.5)
    } else {
        radius.min(w * 0.5).min(h * 0.5)
    };
    let reduce_transparency = malus_de_common::config::load_reduce_transparency();
    let curve_span = (effective_r * 0.92).max(16.0).min(h * 0.44);
    let top_stop = (curve_span / h).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = cr.save();
    if is_capsule {
        capsule_path(cr, x, y, w, h);
    } else {
        superellipse_path(cr, x, y, w, h, effective_r, exponent);
    }
    let _ = cr.clip();

    // 1. Velo interior sutil en los bordes superior e inferior
    if !reduce_transparency {
        let sheen = gtk4::cairo::LinearGradient::new(x, y, x, y + h);
        let (ts, bs) = if is_dark { (0.055, 0.03) } else { (0.12, 0.06) };
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = cr.set_source(&sheen);
        cr.rectangle(x, y, w, h);
        let _ = cr.fill();
    }

    // 2. 3 capas emplumadas difuminadas + 1 línea exterior fina más nítida (idéntico al Dock)
    let hover_boost = if hovered { 1.15 } else { 1.0 };
    let (top_peak, bot_peak) = if reduce_transparency {
        if is_dark {
            (0.14 * hover_boost, 0.08 * hover_boost)
        } else {
            (0.22 * hover_boost, 0.14 * hover_boost)
        }
    } else if is_dark {
        (0.24 * hover_boost, 0.15 * hover_boost)
    } else {
        (0.34 * hover_boost, 0.22 * hover_boost)
    };

    let feather_layers: [(f64, f64, f64); 4] = [
        (1.80, 5.2, 0.22),
        (1.20, 3.0, 0.34),
        (0.75, 1.3, 0.52),
        (0.55, 0.9, 0.78),
    ];

    for (inset, line_width, mult) in feather_layers {
        let iw = w - inset * 2.0;
        let ih = h - inset * 2.0;
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        if is_capsule {
            capsule_path(cr, x + inset, y + inset, iw, ih);
        } else {
            superellipse_path(
                cr,
                x + inset,
                y + inset,
                iw,
                ih,
                (effective_r - inset).max(1.0),
                exponent,
            );
        }
        let grad = gtk4::cairo::LinearGradient::new(x, y, x, y + h);
        let tp = (top_peak * mult).min(1.0);
        let bp = (bot_peak * mult).min(1.0);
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

/// Dibuja el mismo fondo semitransparente con reflejo de cristal curvo usado en el Dock
/// con geometría squircle (`n = 4.2`) o cápsula circular (`n = 2.0`).
fn draw_glass_surface(
    cr: &gtk4::cairo::Context,
    w: i32,
    h: i32,
    radius: f64,
    is_capsule: bool,
    hovered: bool,
    pressed: bool,
) {
    let wf = w as f64;
    let hf = h as f64;
    if wf <= 2.0 || hf <= 2.0 {
        return;
    }

    let dark = is_dark_mode_active();
    let scale = liquid_glass_scale_for(load_liquid_glass_opacity());
    let base_a = scaled_liquid_glass_alpha(0.72, scale, 0.14, 0.96);
    let fill_a = if pressed {
        (base_a + 0.10).min(0.98)
    } else if hovered {
        (base_a + 0.05).min(0.96)
    } else {
        base_a
    };

    let _ = cr.save();
    if is_capsule {
        capsule_path(cr, 0.0, 0.0, wf, hf);
    } else {
        squircle_path(cr, 0.0, 0.0, wf, hf, radius);
    }
    if dark {
        cr.set_source_rgba(30.0 / 255.0, 30.0 / 255.0, 36.0 / 255.0, fill_a);
    } else {
        cr.set_source_rgba(244.0 / 255.0, 246.0 / 255.0, 250.0 / 255.0, fill_a);
    }
    let _ = cr.fill();
    let _ = cr.restore();

    draw_crystal_glass_rim(
        cr,
        0.0,
        0.0,
        wf,
        hf,
        radius,
        SQUIRCLE_EXPONENT,
        is_capsule,
        dark,
        hovered,
    );
}

/// Dibuja la tarjeta Liquid Glass durante una animación *morph* en un rectángulo arbitrario `(x, y, w, h)`
/// con radio y exponente de superelipse interpolados (`2.0` círculo ↔ `4.2` squircle).
pub fn draw_morph_glass_surface(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    exponent: f64,
) {
    if w <= 2.0 || h <= 2.0 {
        return;
    }

    let dark = is_dark_mode_active();
    let scale = liquid_glass_scale_for(load_liquid_glass_opacity());
    let fill_a = scaled_liquid_glass_alpha(0.72, scale, 0.14, 0.96);
    let is_capsule = (exponent - 2.0).abs() < 0.05 && (radius >= (w.min(h) * 0.5) - 0.5);

    let _ = cr.save();
    if is_capsule {
        capsule_path(cr, x, y, w, h);
    } else {
        superellipse_path(cr, x, y, w, h, radius, exponent);
    }
    if dark {
        cr.set_source_rgba(30.0 / 255.0, 30.0 / 255.0, 36.0 / 255.0, fill_a);
    } else {
        cr.set_source_rgba(244.0 / 255.0, 246.0 / 255.0, 250.0 / 255.0, fill_a);
    }
    let _ = cr.fill();
    let _ = cr.restore();

    draw_crystal_glass_rim(
        cr,
        x,
        y,
        w,
        h,
        radius,
        exponent,
        is_capsule,
        dark,
        false,
    );
}

/// Dibuja el mismo fondo semitransparente con borde sutil usado en los menús/popovers de Malus DE
/// pero con geometría squircle (`n = 4.2`).
#[allow(dead_code)]
pub fn draw_squircle_glass_surface(
    cr: &gtk4::cairo::Context,
    w: i32,
    h: i32,
    radius: f64,
    hovered: bool,
    pressed: bool,
) {
    draw_glass_surface(cr, w, h, radius, false, hovered, pressed);
}

/// Envuelve un contenedor del Centro de Control (tarjeta 2×2 o subvistas)
/// con fondo semitransparente squircle (`n = 4.2`) alineado píxel a píxel con el blur GPU.
pub fn wrap_squircle_glass_container<W: IsA<gtk4::Widget>>(inner: &W, radius: f64) -> Overlay {
    wrap_glass_container_inner(inner, radius, false, None).0
}

/// Variante de `wrap_squircle_glass_container` cuyo fondo Cairo se suprime temporalmente cuando
/// `hide_bg` es `true` (durante la animación *morph* de expansión/contracción de subvistas).
pub fn wrap_squircle_glass_container_conditional<W: IsA<gtk4::Widget>>(
    inner: &W,
    radius: f64,
    hide_bg: Rc<Cell<bool>>,
) -> (Overlay, DrawingArea) {
    wrap_glass_container_inner(inner, radius, false, Some(hide_bg))
}

/// Envuelve un contenedor del Centro de Control con fondo semitransparente de cápsula circular (`n = 2.0`, `r = h/2`).
#[allow(dead_code)]
pub fn wrap_capsule_glass_container<W: IsA<gtk4::Widget>>(inner: &W) -> Overlay {
    wrap_glass_container_inner(inner, 0.0, true, None).0
}

fn wrap_glass_container_inner<W: IsA<gtk4::Widget>>(
    inner: &W,
    radius: f64,
    is_capsule: bool,
    hide_bg: Option<Rc<Cell<bool>>>,
) -> (Overlay, DrawingArea) {
    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    bg.set_draw_func(move |_, cr, w, h| {
        if hide_bg.as_ref().is_some_and(|flag| flag.get()) {
            return;
        }
        draw_glass_surface(cr, w, h, radius, is_capsule, false, false);
    });

    let bg_weak = bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(area) = bg_weak.upgrade() {
            area.queue_draw();
        }
    });

    let overlay = Overlay::builder()
        .halign(Align::Fill)
        .valign(Align::Fill)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(inner);
    overlay.set_measure_overlay(inner, true);
    (overlay, bg)
}

/// Aplica fondo semitransparente squircle (`n = 4.2`) a un botón compacto ajustado al tamaño de su texto.
pub fn apply_squircle_glass_button(btn: &Button, radius: f64, pad_v: i32, pad_h: i32) {
    apply_glass_button_inner(btn, radius, false, pad_v, pad_h, false);
}

/// Aplica fondo semitransparente de cápsula circular (`n = 2.0`) a un botón compacto.
#[allow(dead_code)]
pub fn apply_capsule_glass_button(btn: &Button, pad_v: i32, pad_h: i32) {
    apply_glass_button_inner(btn, 0.0, true, pad_v, pad_h, false);
}

/// Aplica fondo semitransparente squircle (`n = 4.2`) a un botón de tarjeta/tile del Centro de Control
/// que llena completamente su celda de la cuadrícula.
pub fn apply_squircle_glass_fill_button(btn: &Button, radius: f64, pad_v: i32, pad_h: i32) {
    apply_glass_button_inner(btn, radius, false, pad_v, pad_h, true);
}

/// Aplica fondo semitransparente de cápsula/círculo (`n = 2.0`) a un botón del Centro de Control
/// que llena completamente su celda (`1×1` circular o `2×1` cápsula).
pub fn apply_capsule_glass_fill_button(btn: &Button, pad_v: i32, pad_h: i32) {
    apply_glass_button_inner(btn, 0.0, true, pad_v, pad_h, true);
}

fn apply_glass_button_inner(
    btn: &Button,
    radius: f64,
    is_capsule: bool,
    pad_v: i32,
    pad_h: i32,
    fill_cell: bool,
) {
    let Some(inner) = btn.child() else {
        return;
    };
    btn.set_child(gtk4::Widget::NONE);
    inner.set_margin_top(pad_v);
    inner.set_margin_bottom(pad_v);
    inner.set_margin_start(pad_h);
    inner.set_margin_end(pad_h);
    if !fill_cell {
        inner.set_halign(Align::Center);
        inner.set_valign(Align::Center);
    }

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let (hovered, pressed, drop_hover, active_border) = btn_weak
            .upgrade()
            .map(|b| {
                let f = b.state_flags();
                (
                    f.contains(gtk4::StateFlags::PRELIGHT),
                    f.contains(gtk4::StateFlags::ACTIVE),
                    b.has_css_class("cc-drop-hover"),
                    b.has_css_class("cc-glass-circle-active"),
                )
            })
            .unwrap_or((false, false, false, false));
        draw_glass_surface(cr, w, h, radius, is_capsule, hovered, pressed);
        if drop_hover || active_border {
            let wf = w as f64;
            let hf = h as f64;
            if wf > 2.0 && hf > 2.0 {
                let (r, g, b_col) = malus_de_common::config::load_accent_color();
                let _ = cr.save();
                if is_capsule {
                    capsule_path(cr, 0.75, 0.75, wf - 1.5, hf - 1.5);
                } else {
                    squircle_path(cr, 0.75, 0.75, wf - 1.5, hf - 1.5, radius);
                }
                if drop_hover {
                    cr.set_source_rgba(r, g, b_col, 0.22);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(r, g, b_col, 0.85);
                    cr.set_line_width(1.5);
                } else {
                    cr.set_source_rgba(r, g, b_col, 0.55);
                    cr.set_line_width(1.2);
                }
                let _ = cr.stroke();
                let _ = cr.restore();
            }
        }
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let bg_weak = bg.downgrade();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(area) = bg_weak.upgrade() {
            area.queue_draw();
        }
    });

    let align = if fill_cell { Align::Fill } else { Align::Center };
    let overlay = Overlay::builder()
        .halign(align)
        .valign(align)
        .hexpand(fill_cell)
        .vexpand(fill_cell)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&inner);
    overlay.set_measure_overlay(&inner, true);
    btn.set_child(Some(&overlay));
}

/// Adjunta un `DragSource` GTK4 a cualquier widget del Centro de Control, galería
/// «Editar controles» o bandeja del sistema para arrastrar controles de forma bidireccional.
pub fn attach_drag_source<W: IsA<gtk4::Widget>>(
    widget: &W,
    payload: DragPayload,
    on_begin: Option<Rc<dyn Fn()>>,
    on_end: Option<Rc<dyn Fn()>>,
) {
    attach_drag_source_with_preview(widget, widget, payload, None, on_begin, on_end);
}

/// Variante de `attach_drag_source` que permite usar un widget distinto (`preview`) como imagen
/// flotante bajo el cursor (p. ej. arrastrar desde la cabecera de Pantalla/Sonido mostrando toda la píldora)
/// y opcionalmente condicionar el inicio del arrastre (`can_start`).
pub fn attach_drag_source_with_preview<W: IsA<gtk4::Widget>, P: IsA<gtk4::Widget>>(
    trigger: &W,
    preview: &P,
    payload: DragPayload,
    can_start: Option<Rc<dyn Fn() -> bool>>,
    on_begin: Option<Rc<dyn Fn()>>,
    on_end: Option<Rc<dyn Fn()>>,
) {
    let source = DragSource::new();
    source.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE);
    source.set_propagation_phase(PropagationPhase::Bubble);

    let encoded = payload.encode();
    let hotspot = Rc::new(Cell::new((0i32, 0i32)));
    let trigger_ref = trigger.clone().upcast::<gtk4::Widget>();
    let preview_ref = preview.clone().upcast::<gtk4::Widget>();

    {
        let hotspot_p = hotspot.clone();
        let trig_p = trigger_ref.clone();
        let prev_p = preview_ref.clone();
        source.connect_prepare(move |_, x, y| {
            if let Some(ref allow) = can_start {
                if !allow() {
                    return None;
                }
            }
            let (hx, hy) = trig_p
                .compute_point(&prev_p, &gtk4::graphene::Point::new(x as f32, y as f32))
                .map(|p| (p.x() as f64, p.y() as f64))
                .unwrap_or((x, y));
            hotspot_p.set((hx.round() as i32, hy.round() as i32));
            Some(gdk::ContentProvider::for_value(&encoded.to_value()))
        });
    }

    let icon_name = payload.kind().icon_name();
    source.connect_drag_begin(move |src, _| {
        set_active_drag_payload(Some(payload));
        // Capturar una instantánea estática al 100% de opacidad ANTES de que `on_begin`
        // oculte el widget original dentro de la rejilla, evitando que el widget flotante
        // se vuelva semitransparente o invisible al arrastrarlo.
        let live = gtk4::WidgetPaintable::new(Some(&preview_ref));
        let frozen = live.current_image();
        let w = preview_ref.width().max(1);
        let h = preview_ref.height().max(1);
        if w >= 16 && h >= 16 {
            let (hx, hy) = hotspot.get();
            let hot_x = if hx > 0 && hx < w { hx } else { w / 2 };
            let hot_y = if hy > 0 && hy < h { hy } else { h / 2 };
            if frozen.intrinsic_width() > 0 && frozen.intrinsic_height() > 0 {
                src.set_icon(Some(&frozen), hot_x, hot_y);
            } else {
                src.set_icon(Some(&live), hot_x, hot_y);
            }
        } else {
            let img = Image::from_icon_name(icon_name);
            img.set_pixel_size(24);
            let p = gtk4::WidgetPaintable::new(Some(&img));
            src.set_icon(Some(&p), 12, 12);
        }
        if let Some(ref cb) = on_begin {
            cb();
        }
    });

    source.connect_drag_end(move |_, _, _| {
        set_active_drag_payload(None);
        if let Some(ref cb) = on_end {
            cb();
        }
    });

    trigger.add_controller(source);
}

/// Mueve un control desde el Centro de Control hacia la bandeja del sistema (evitando duplicados).
pub fn pin_widget_to_tray(kind: ControlWidgetKind) {
    let mut mb_cfg = MenuBarConfig::load();
    if !mb_cfg.is_widget_in_tray(kind) {
        mb_cfg.set_widget_in_tray(kind, true);
        let _ = mb_cfg.save();
        let _ = IpcClient::send_command(IpcMessage::ReloadMenuBarConfig);
    }

    let mut cc_cfg = ControlCenterConfig::load();
    let removed = if crate::ui::control_center::is_edit_mode_active() {
        cc_cfg.remove_widget_preserve_layout(kind)
    } else {
        cc_cfg.remove_widget(kind)
    };
    if removed {
        let _ = cc_cfg.save();
    }

    crate::ui::status_tray::refresh_tray_visibility();
    crate::ui::control_center::refresh_control_center_layout();
}

/// Retira un control de la bandeja del sistema de la barra superior.
pub fn unpin_widget_from_tray(kind: ControlWidgetKind) {
    let mut cfg = MenuBarConfig::load();
    if cfg.is_widget_in_tray(kind) {
        cfg.set_widget_in_tray(kind, false);
        let _ = cfg.save();
        let _ = IpcClient::send_command(IpcMessage::ReloadMenuBarConfig);
    }
    crate::ui::status_tray::refresh_tray_visibility();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_payload_roundtrip_cc_and_tray() {
        for &kind in ControlWidgetKind::ALL {
            let from_cc = DragPayload::FromControlCenter(kind);
            assert_eq!(DragPayload::decode(&from_cc.encode()), Some(from_cc));

            let from_tray = DragPayload::FromTray(kind);
            assert_eq!(DragPayload::decode(&from_tray.encode()), Some(from_tray));
        }
        assert_eq!(DragPayload::decode("unrelated:foo"), None);
        assert_eq!(DragPayload::decode("malus-cc:unknown"), None);
    }
}
