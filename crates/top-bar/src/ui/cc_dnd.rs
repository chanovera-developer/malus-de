use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, Button, DragSource, DrawingArea, Image, Overlay, PropagationPhase};
use malus_de_common::config::{
    is_dark_mode_active, load_reduce_transparency, ControlCenterConfig, ControlWidgetKind,
    MenuBarConfig, DEFAULT_CONTROL_CENTER_BACKGROUND_OPACITY,
};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const CC_DRAG_PREFIX: &str = "malus-cc:";
pub const TRAY_DRAG_PREFIX: &str = "malus-tray:";

const SQUIRCLE_EXPONENT: f64 = 4.2;
/// Opacidad del velo blanco con el que brilla un widget al pasar el cursor.
const CC_HOVER_GLOW_DARK: f64 = 0.04;
const CC_HOVER_GLOW_LIGHT: f64 = 0.08;
/// Duración del fundido del brillo al entrar y salir el cursor.
const CC_HOVER_GLOW_FADE_US: f64 = 180_000.0;

/// Progreso animado (0 → 1) del brillo de un widget al pasar el cursor.
#[derive(Default)]
struct HoverGlow {
    value: Cell<f64>,
    target: Cell<f64>,
    ticking: Cell<bool>,
    last_us: Cell<i64>,
}

impl HoverGlow {
    /// Brillo actual con curva ease-in-out para que entre y salga sin saltos.
    fn eased(&self) -> f64 {
        let t = self.value.get().clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Fija el destino (`true` = cursor encima) y anima el área hasta alcanzarlo.
    fn set_hovered(self: &Rc<Self>, area: &DrawingArea, hovered: bool) {
        let target = if hovered { 1.0 } else { 0.0 };
        self.target.set(target);
        if self.ticking.get() || (self.value.get() - target).abs() < 1e-3 {
            return;
        }
        self.ticking.set(true);
        self.last_us.set(0);
        let glow = self.clone();
        area.add_tick_callback(move |area, clock| {
            let now = clock.frame_time();
            let last = glow.last_us.replace(now);
            let dt = if last == 0 { 16_667.0 } else { (now - last).max(0) as f64 };
            let step = dt / CC_HOVER_GLOW_FADE_US;
            let (v, t) = (glow.value.get(), glow.target.get());
            let next = if t > v { (v + step).min(t) } else { (v - step).max(t) };
            glow.value.set(next);
            area.queue_draw();
            if (next - t).abs() < 1e-3 {
                glow.ticking.set(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
}

thread_local! {
    static ACTIVE_DRAG_PAYLOAD: Cell<Option<DragPayload>> = const { Cell::new(None) };
    static CC_APPEARANCE_LOADED: Cell<bool> = const { Cell::new(false) };
    static CC_BG_OPACITY: Cell<f32> = const { Cell::new(DEFAULT_CONTROL_CENTER_BACKGROUND_OPACITY) };
    static CC_REFRACTION_ENABLED: Cell<bool> = const { Cell::new(false) };
    static CC_GLASS_AREAS: RefCell<Vec<glib::WeakRef<DrawingArea>>> = const { RefCell::new(Vec::new()) };
    static CC_TEXT_CONTRAST_WIDGETS: RefCell<Vec<glib::WeakRef<gtk4::Widget>>> = const { RefCell::new(Vec::new()) };
}

/// Por debajo de este porcentaje de transparencia de los widgets (el que muestra Ajustes),
/// el modo claro vuelve al texto negro: el cristal es demasiado opaco para el texto blanco.
const CC_SOLID_TEXT_BELOW_TRANSPARENCY_PCT: f32 = 60.0;

/// Transparencia en % tal como la muestra Ajustes (`opacidad 0,95` = 0 %, `0` = 100 %).
fn cc_transparency_pct(opacity: f32) -> f32 {
    ((1.0 - opacity.clamp(0.0, 0.95) / 0.95) * 100.0).round().clamp(0.0, 100.0)
}

fn apply_cc_text_contrast(widget: &gtk4::Widget) {
    ensure_cc_appearance_loaded();
    let opacity = CC_BG_OPACITY.with(|c| c.get());
    if cc_transparency_pct(opacity) < CC_SOLID_TEXT_BELOW_TRANSPARENCY_PCT {
        widget.add_css_class("cc-solid-text");
    } else {
        widget.remove_css_class("cc-solid-text");
    }
}

/// Registra la ventana del Centro de Control para que reciba la clase `cc-solid-text` (texto negro
/// en modo claro) cuando la transparencia de los widgets baja del 60 %, también al cambiarla en Ajustes.
pub fn register_cc_text_contrast_widget<W: IsA<gtk4::Widget>>(widget: &W) {
    let widget = widget.upcast_ref::<gtk4::Widget>();
    apply_cc_text_contrast(widget);
    CC_TEXT_CONTRAST_WIDGETS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        list.push(widget.downgrade());
    });
}

fn ensure_cc_appearance_loaded() {
    let loaded = CC_APPEARANCE_LOADED.with(|c| c.get());
    if !loaded {
        let cfg = ControlCenterConfig::load();
        CC_BG_OPACITY.with(|c| c.set(cfg.clamped_background_opacity()));
        CC_REFRACTION_ENABLED.with(|c| c.set(cfg.effective_refraction_enabled()));
        CC_APPEARANCE_LOADED.with(|c| c.set(true));
    }
}

fn register_cc_glass_area(area: &DrawingArea) {
    let weak = area.downgrade();
    CC_GLASS_AREAS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        list.push(weak);
    });
}

/// Recarga la apariencia aislada del Centro de Control (`background_opacity`, `refraction_enabled`)
/// desde `control-center.toml` y solicita el redibujado inmediato de todas sus tarjetas Cairo.
pub fn reload_control_center_appearance() {
    let cfg = ControlCenterConfig::load();
    CC_BG_OPACITY.with(|c| c.set(cfg.clamped_background_opacity()));
    CC_REFRACTION_ENABLED.with(|c| c.set(cfg.effective_refraction_enabled()));
    CC_APPEARANCE_LOADED.with(|c| c.set(true));
    CC_TEXT_CONTRAST_WIDGETS.with(|cell| {
        cell.borrow_mut().retain(|w| match w.upgrade() {
            Some(widget) => {
                apply_cc_text_contrast(&widget);
                true
            }
            None => false,
        });
    });
    CC_GLASS_AREAS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| {
            if let Some(area) = w.upgrade() {
                area.queue_draw();
                true
            } else {
                false
            }
        });
    });
}

fn current_cc_appearance() -> (f64, bool) {
    ensure_cc_appearance_loaded();
    let opacity = CC_BG_OPACITY.with(|c| c.get()) as f64;
    let refraction = CC_REFRACTION_ENABLED.with(|c| c.get());
    (opacity, refraction)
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
    hover: f64,
    refraction_enabled: bool,
) {
    if w <= 4.0 || h <= 4.0 {
        return;
    }

    let effective_r = if is_capsule {
        (w * 0.5).min(h * 0.5)
    } else {
        radius.min(w * 0.5).min(h * 0.5)
    };
    let reduce_transparency = load_reduce_transparency();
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
    // En modo refracción Liquid Glass, el shader GPU ya aporta transmisión adaptativa y bisel óptico.
    if !reduce_transparency && !refraction_enabled {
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

    // 2. Capas emplumadas difuminadas + filo exterior (idéntico al Dock)
    let hover_boost = 1.0 + 0.15 * hover.clamp(0.0, 1.0);
    let (top_peak, bot_peak) = if reduce_transparency {
        if is_dark {
            (0.14 * hover_boost, 0.08 * hover_boost)
        } else {
            (0.22 * hover_boost, 0.14 * hover_boost)
        }
    } else if refraction_enabled {
        if is_dark {
            (0.15 * hover_boost, 0.11 * hover_boost)
        } else {
            (0.20 * hover_boost, 0.16 * hover_boost)
        }
    } else if is_dark {
        (0.24 * hover_boost, 0.15 * hover_boost)
    } else {
        (0.34 * hover_boost, 0.22 * hover_boost)
    };

    let feather_layers: &[(f64, f64, f64)] = if refraction_enabled && !reduce_transparency {
        &[(1.10, 2.2, 0.24), (0.55, 0.85, 0.72)]
    } else {
        &[
            (1.80, 5.2, 0.22),
            (1.20, 3.0, 0.34),
            (0.75, 1.3, 0.52),
            (0.55, 0.9, 0.78),
        ]
    };

    for &(inset, line_width, mult) in feather_layers {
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

thread_local! {
    /// Brillo medio del fondo detrás de los widgets, medido por el compositor
    /// (`IpcMessage::BackdropLuminance`).
    static CC_BACKDROP_LUMA: Cell<f64> =
        const { Cell::new(malus_de_common::config::DEFAULT_BACKDROP_LUMA) };
}

/// Guarda el brillo del fondo que mide el compositor; devuelve `true` si cambió.
pub fn set_backdrop_luma(luma: f64) -> bool {
    let luma = if luma.is_finite() { luma.clamp(0.0, 1.0) } else { return false };
    CC_BACKDROP_LUMA.with(|c| c.replace(luma) != luma)
}

/// Tinte oscuro de legibilidad de los widgets, como en macOS Tahoe: oscurece el cristal más
/// cuanto más claro es lo que hay detrás, para que el texto se lea (más suave en modo claro).
fn legibility_tint(dark: bool) -> f64 {
    malus_de_common::config::glass_legibility_tint(dark, CC_BACKDROP_LUMA.with(Cell::get))
}

/// Dibuja el mismo fondo semitransparente con reflejo de cristal curvo usado en el Dock
/// con geometría squircle (`n = 4.2`) o cápsula circular (`n = 2.0`).
fn draw_glass_surface(
    cr: &gtk4::cairo::Context,
    w: i32,
    h: i32,
    radius: f64,
    is_capsule: bool,
    hover: f64,
    pressed: bool,
) {
    let wf = w as f64;
    let hf = h as f64;
    if wf <= 2.0 || hf <= 2.0 {
        return;
    }

    let dark = is_dark_mode_active();
    let (isolated_opacity, refraction_enabled) = current_cc_appearance();
    let base_a = if load_reduce_transparency() {
        0.96
    } else {
        isolated_opacity.clamp(0.0, 0.95)
    };
    let fill_a = if pressed {
        (base_a + 0.10).min(0.98)
    } else {
        base_a
    };

    if fill_a > 0.001 {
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
    }

    // Tinte de legibilidad, independiente de la opacidad del fondo (con «Reducir transparencia»
    // el relleno ya es opaco).
    if !load_reduce_transparency() {
        let _ = cr.save();
        if is_capsule {
            capsule_path(cr, 0.0, 0.0, wf, hf);
        } else {
            squircle_path(cr, 0.0, 0.0, wf, hf, radius);
        }
        cr.set_source_rgba(0.0, 0.0, 0.0, legibility_tint(dark));
        let _ = cr.fill();
        let _ = cr.restore();
    }

    // Brillo suave al pasar el cursor: velo blanco sobre todo el widget (en ambos modos).
    if hover > 0.001 && !pressed {
        let _ = cr.save();
        if is_capsule {
            capsule_path(cr, 0.0, 0.0, wf, hf);
        } else {
            squircle_path(cr, 0.0, 0.0, wf, hf, radius);
        }
        let glow_a = if dark { CC_HOVER_GLOW_DARK } else { CC_HOVER_GLOW_LIGHT };
        cr.set_source_rgba(1.0, 1.0, 1.0, glow_a * hover.clamp(0.0, 1.0));
        let _ = cr.fill();
        let _ = cr.restore();
    }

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
        hover,
        refraction_enabled,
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
    let (isolated_opacity, refraction_enabled) = current_cc_appearance();
    let fill_a = if load_reduce_transparency() {
        0.96
    } else {
        isolated_opacity.clamp(0.0, 0.95)
    };
    let is_capsule = (exponent - 2.0).abs() < 0.05 && (radius >= (w.min(h) * 0.5) - 0.5);

    if fill_a > 0.001 {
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
    }

    if !load_reduce_transparency() {
        let _ = cr.save();
        if is_capsule {
            capsule_path(cr, x, y, w, h);
        } else {
            superellipse_path(cr, x, y, w, h, radius, exponent);
        }
        cr.set_source_rgba(0.0, 0.0, 0.0, legibility_tint(dark));
        let _ = cr.fill();
        let _ = cr.restore();
    }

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
        0.0,
        refraction_enabled,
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
    draw_glass_surface(cr, w, h, radius, false, if hovered { 1.0 } else { 0.0 }, pressed);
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
    register_cc_glass_area(&bg);
    let glow = Rc::new(HoverGlow::default());
    let glow_draw = glow.clone();
    bg.set_draw_func(move |_, cr, w, h| {
        if hide_bg.as_ref().is_some_and(|flag| flag.get()) {
            return;
        }
        draw_glass_surface(cr, w, h, radius, is_capsule, glow_draw.eased(), false);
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

    // Brillo al pasar el cursor por cualquier parte de la tarjeta (también sobre sus botones internos).
    let motion = gtk4::EventControllerMotion::new();
    let bg_hover = bg.downgrade();
    motion.connect_contains_pointer_notify(move |m| {
        if let Some(area) = bg_hover.upgrade() {
            glow.set_hovered(&area, m.contains_pointer());
        }
    });
    overlay.add_controller(motion);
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

/// Envuelve una sección interior de subvista (p. ej. bloques de Pantallas o grupos segmentados)
/// con geometría squircle real (`n = 4.2`) en Cairo, en lugar de `border-radius` CSS circular.
/// Sincroniza automáticamente la visibilidad del wrapper con la del widget interior.
pub fn wrap_subview_squircle_card<W: IsA<gtk4::Widget>>(
    inner: &W,
    radius: f64,
    subtle_segment: bool,
) -> Overlay {
    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    register_cc_glass_area(&bg);
    bg.set_draw_func(move |_, cr, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        if wf <= 2.0 || hf <= 2.0 {
            return;
        }
        let dark = is_dark_mode_active();
        let eff_r = radius.min(wf * 0.5).min(hf * 0.5);

        let _ = cr.save();
        squircle_path(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, eff_r);
        if subtle_segment {
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.07);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.065);
            }
            let _ = cr.fill();
        } else {
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.065);
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.36);
            }
            let _ = cr.fill_preserve();
            cr.set_line_width(1.0);
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.085);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.065);
            }
            let _ = cr.stroke();
        }
        let _ = cr.restore();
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
    inner
        .bind_property("visible", &overlay, "visible")
        .sync_create()
        .build();
    overlay
}

/// Aplica un fondo squircle real (`n = 4.2`) en Cairo a un botón interior de subvista
/// (tiles rápidos o chips de monitor) soportando hover, tema claro/oscuro y acento primario.
pub fn apply_subview_squircle_button(
    btn: &Button,
    radius: f64,
    pad_top: i32,
    pad_end: i32,
    pad_bottom: i32,
    pad_start: i32,
    chip_style: bool,
) {
    let Some(child) = btn.child() else {
        return;
    };
    btn.set_child(gtk4::Widget::NONE);
    child.set_margin_top(pad_top);
    child.set_margin_end(pad_end);
    child.set_margin_bottom(pad_bottom);
    child.set_margin_start(pad_start);

    let hovered = Rc::new(Cell::new(false));
    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    register_cc_glass_area(&bg);

    let btn_weak = btn.downgrade();
    let hov_draw = hovered.clone();
    bg.set_draw_func(move |_, cr, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        if wf <= 2.0 || hf <= 2.0 {
            return;
        }
        let dark = is_dark_mode_active();
        let is_hov = hov_draw.get();
        let is_primary = btn_weak
            .upgrade()
            .is_some_and(|b| b.has_css_class("cc-display-chip-primary"));
        let eff_r = radius.min(wf * 0.5).min(hf * 0.5);

        let _ = cr.save();
        squircle_path(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, eff_r);
        if is_primary {
            let (ar, ag, ab) = malus_de_common::config::load_accent_color();
            cr.set_source_rgba(ar, ag, ab, if is_hov { 0.24 } else { 0.18 });
            let _ = cr.fill_preserve();
            cr.set_line_width(1.0);
            cr.set_source_rgba(ar, ag, ab, 0.55);
            let _ = cr.stroke();
        } else if chip_style {
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, if is_hov { 0.11 } else { 0.06 });
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, if is_hov { 0.08 } else { 0.045 });
            }
            let _ = cr.fill_preserve();
            cr.set_line_width(1.0);
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.09);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.07);
            }
            let _ = cr.stroke();
        } else {
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, if is_hov { 0.12 } else { 0.065 });
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, if is_hov { 0.54 } else { 0.36 });
            }
            let _ = cr.fill_preserve();
            cr.set_line_width(1.0);
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.065);
            }
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    });

    let motion = gtk4::EventControllerMotion::new();
    {
        let h = hovered.clone();
        let b = bg.clone();
        motion.connect_enter(move |_, _, _| {
            h.set(true);
            b.queue_draw();
        });
    }
    {
        let h = hovered;
        let b = bg.clone();
        motion.connect_leave(move |_| {
            h.set(false);
            b.queue_draw();
        });
    }
    btn.add_controller(motion);

    {
        let bg_weak = bg.downgrade();
        btn.connect_notify_local(Some("css-classes"), move |_, _| {
            if let Some(area) = bg_weak.upgrade() {
                area.queue_draw();
            }
        });
    }
    {
        let bg_weak = bg.downgrade();
        libadwaita::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(area) = bg_weak.upgrade() {
                area.queue_draw();
            }
        });
    }

    let overlay = Overlay::builder()
        .halign(Align::Fill)
        .valign(Align::Fill)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&child);
    overlay.set_measure_overlay(&child, true);
    btn.set_child(Some(&overlay));
}

/// Calcula las intensidades `[0.0 ..= 1.0]` de desvanecimiento superior e inferior
/// para un contenedor desplazable según la posición actual del `vadjustment`.
pub fn compute_scroll_edge_fades(
    value: f64,
    page_size: f64,
    upper: f64,
    fade_px: f64,
) -> (f32, f32) {
    let max_scroll = (upper - page_size).max(0.0);
    if max_scroll <= 0.5 || fade_px <= 0.5 {
        return (0.0, 0.0);
    }
    let top = (value / fade_px).clamp(0.0, 1.0) as f32;
    let remaining = (max_scroll - value).max(0.0);
    let bottom = (remaining / fade_px).clamp(0.0, 1.0) as f32;
    (top, bottom)
}

mod scroll_edge_fade_imp {
    use super::*;
    use gtk4::subclass::prelude::*;

    #[derive(Default)]
    pub struct ScrollEdgeFadeBin {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub top_strength: Cell<f32>,
        pub bottom_strength: Cell<f32>,
        pub fade_px: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ScrollEdgeFadeBin {
        const NAME: &'static str = "MalusScrollEdgeFadeBin";
        type Type = super::ScrollEdgeFadeBin;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
        }
    }

    impl ObjectImpl for ScrollEdgeFadeBin {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ScrollEdgeFadeBin {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let w = widget.width() as f32;
            let h = widget.height() as f32;
            let top_s = self.top_strength.get().clamp(0.0, 1.0);
            let bot_s = self.bottom_strength.get().clamp(0.0, 1.0);
            let fade = self.fade_px.get().max(1.0).min(h * 0.42);

            if w <= 1.0 || h <= 2.0 || (top_s <= 0.001 && bot_s <= 0.001) {
                widget.snapshot_child(&child, snapshot);
                return;
            }

            let top_stop = (fade / h).clamp(0.0, 0.42);
            let bot_stop = (1.0 - fade / h).clamp(0.58, 1.0);
            let top_alpha = 1.0 - top_s;
            let bot_alpha = 1.0 - bot_s;

            let stops = [
                gtk4::gsk::ColorStop::new(0.0, gdk::RGBA::new(1.0, 1.0, 1.0, top_alpha)),
                gtk4::gsk::ColorStop::new(top_stop, gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)),
                gtk4::gsk::ColorStop::new(bot_stop, gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)),
                gtk4::gsk::ColorStop::new(1.0, gdk::RGBA::new(1.0, 1.0, 1.0, bot_alpha)),
            ];

            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w, h);
            // GtkSnapshot::push_mask graba primero la máscara (hasta el 1er pop)
            // y luego el contenido fuente (hasta el 2do pop).
            snapshot.push_mask(gtk4::gsk::MaskMode::Alpha);
            snapshot.append_linear_gradient(
                &bounds,
                &gtk4::graphene::Point::new(0.0, 0.0),
                &gtk4::graphene::Point::new(0.0, h),
                &stops,
            );
            snapshot.pop();
            widget.snapshot_child(&child, snapshot);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct ScrollEdgeFadeBin(ObjectSubclass<scroll_edge_fade_imp::ScrollEdgeFadeBin>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl ScrollEdgeFadeBin {
    pub fn new(fade_px: f32) -> Self {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        let obj: Self = glib::Object::new();
        obj.imp().fade_px.set(fade_px.max(4.0));
        obj
    }

    pub fn set_child<W: IsA<gtk4::Widget>>(&self, child: &W) {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        if let Some(prev) = imp.child.borrow_mut().take() {
            prev.unparent();
        }
        let w = child.clone().upcast::<gtk4::Widget>();
        w.set_parent(self);
        *imp.child.borrow_mut() = Some(w);
    }

    pub fn set_edge_strengths(&self, top: f32, bottom: f32) {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        let prev_top = imp.top_strength.get();
        let prev_bot = imp.bottom_strength.get();
        if (prev_top - top).abs() > 0.005 || (prev_bot - bottom).abs() > 0.005 {
            imp.top_strength.set(top);
            imp.bottom_strength.set(bottom);
            self.queue_draw();
        }
    }
}

/// Envuelve un `ScrolledWindow` con desvanecimiento alfa GPU en sus bordes superior e inferior
/// que reacciona en tiempo real a la posición del scroll sin tapar el fondo Liquid Glass.
pub fn wrap_scrolled_with_edge_fade(
    scrolled: &gtk4::ScrolledWindow,
    fade_px: f32,
) -> ScrollEdgeFadeBin {
    let bin = ScrollEdgeFadeBin::new(fade_px);
    bin.set_child(scrolled);

    let vadj = scrolled.vadjustment();
    let sync_fade = {
        let bin_weak = bin.downgrade();
        let fade_f64 = fade_px as f64;
        move |adj: &gtk4::Adjustment| {
            if let Some(b) = bin_weak.upgrade() {
                let (top, bot) =
                    compute_scroll_edge_fades(adj.value(), adj.page_size(), adj.upper(), fade_f64);
                b.set_edge_strengths(top, bot);
            }
        }
    };
    {
        let f = sync_fade.clone();
        vadj.connect_value_changed(move |adj| f(adj));
    }
    {
        let f = sync_fade.clone();
        vadj.connect_changed(move |adj| f(adj));
    }
    sync_fade(&vadj);
    bin
}

/// Aplica fondo semitransparente squircle (`n = 4.2`) a un botón de tarjeta/tile del Centro de Control
/// que llena completamente su celda de la cuadrícula.
#[allow(dead_code)]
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
    register_cc_glass_area(&bg);

    let glow = Rc::new(HoverGlow::default());
    let glow_draw = glow.clone();
    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let (pressed, drop_hover, active_border) = btn_weak
            .upgrade()
            .map(|b| {
                let f = b.state_flags();
                (
                    f.contains(gtk4::StateFlags::ACTIVE),
                    b.has_css_class("cc-drop-hover"),
                    b.has_css_class("cc-glass-circle-active"),
                )
            })
            .unwrap_or((false, false, false));
        draw_glass_surface(cr, w, h, radius, is_capsule, glow_draw.eased(), pressed);
        // Widget activo (p. ej. Modo oscuro): fondo blanco sólido; el glifo pasa a negro por CSS.
        if active_border && !drop_hover {
            let wf = w as f64;
            let hf = h as f64;
            if wf > 2.0 && hf > 2.0 {
                let _ = cr.save();
                if is_capsule {
                    capsule_path(cr, 0.0, 0.0, wf, hf);
                } else {
                    squircle_path(cr, 0.0, 0.0, wf, hf, radius);
                }
                // Atenuación ligera al pulsar para que se note la pulsación.
                let v = if pressed { 0.88 } else { 1.0 };
                cr.set_source_rgba(v, v, v, 0.96);
                let _ = cr.fill();
                let _ = cr.restore();
            }
        }
        if drop_hover {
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
                cr.set_source_rgba(r, g, b_col, 0.22);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(r, g, b_col, 0.85);
                cr.set_line_width(1.5);
                let _ = cr.stroke();
                let _ = cr.restore();
            }
        }
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |b, _| {
        glow.set_hovered(&bg_state, b.state_flags().contains(gtk4::StateFlags::PRELIGHT));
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

    #[test]
    fn scroll_edge_fades_track_scroll_bounds_cleanly() {
        // Sin desbordamiento: ambos bordes apagados
        assert_eq!(compute_scroll_edge_fades(0.0, 430.0, 400.0, 24.0), (0.0, 0.0));

        // Arriba del todo con contenido abajo: solo borde inferior activo
        let (t0, b0) = compute_scroll_edge_fades(0.0, 430.0, 650.0, 24.0);
        assert_eq!(t0, 0.0);
        assert_eq!(b0, 1.0);

        // A mitad del desplazamiento: ambos bordes desvanecen
        let (tm, bm) = compute_scroll_edge_fades(80.0, 430.0, 650.0, 24.0);
        assert_eq!(tm, 1.0);
        assert_eq!(bm, 1.0);

        // Inicio gradual a 12 px del borde superior
        let (tp, bp) = compute_scroll_edge_fades(12.0, 430.0, 650.0, 24.0);
        assert!((tp - 0.5).abs() < 1e-4);
        assert_eq!(bp, 1.0);

        // Al final del scroll: solo borde superior activo
        let (te, be) = compute_scroll_edge_fades(220.0, 430.0, 650.0, 24.0);
        assert_eq!(te, 1.0);
        assert_eq!(be, 0.0);
    }
}
