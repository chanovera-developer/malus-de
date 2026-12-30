//! Globo y menú de cristal (Liquid Glass): el popover de Malus, con el pico hacia su botón
//! ([`Bubble::with_arrow`], como los menús de la barra de Branches y del dock) o sin él
//! ([`Bubble::menu`], menús de una barra de herramientas o de un botón de icono).
//!
//! En la sesión de Malus el fondo lo dibuja entero el compositor (esmerilado, lente del borde, filo
//! y sombra, con el pico incluido): aquí solo se le anuncia la forma (avisos IPC `PopupArrow` y
//! `PopupArrowCenter`) y el popover va transparente. Si el aviso no llega, o con «Reducir
//! transparencia», el relleno y el reflejo se dibujan aquí con un único contorno (cuerpo squircle
//! n = 4.2 + pico), de modo que el reflejo sigue la curva del pico en lugar de cruzar su base. El
//! radio es concéntrico con la ventana: radio de ventana −
//! separación de la barra al borde, igual que las cápsulas de la barra.

use crate::shape::{self, Arrow, Side, ARROW_BASE};
use gtk4::cairo::Context;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{gdk, DrawingArea, Orientation, Overlay, Popover};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Altura del pico (px lógicos).
pub const ARROW_HEIGHT: i32 = shape::ARROW_HEIGHT as i32;
/// Separación entre el borde inferior del botón y la punta del pico (la cápsula tiene 4 px de
/// relleno, así que la punta queda ~4 px por debajo de la cápsula, como en Finder).
const ARROW_GAP: i32 = 8;
/// Separación entre el botón y un menú sin pico.
const MENU_GAP: i32 = 6;

/// Relleno del cuerpo (`box.mui-bubble-body` en style.css): separa las filas del borde.
pub const BODY_PADDING: f64 = 5.0;

/// Radio del cuerpo, concéntrico con la ventana.
pub fn body_radius() -> f64 {
    crate::glass::toolbar_pill_radius(f64::MAX)
}

/// Un popover de cristal. El contenido va en `body`.
pub struct Bubble {
    pub popover: Popover,
    /// Caja vertical del cuerpo, donde va el contenido.
    pub body: gtk4::Box,
}

impl Bubble {
    /// Globo con pico hacia el centro del botón que lo abre, debajo de él.
    pub fn with_arrow() -> Self {
        Self::build(true, false)
    }

    /// Globo con pico y contorno gris nítido alrededor de toda la silueta (cuerpo y delta),
    /// visible incluso sobre superficies blancas con cristal GPU (Notas, Branches).
    pub fn with_arrow_bordered() -> Self {
        Self::build(true, true)
    }

    /// Menú de cristal sin pico.
    pub fn menu() -> Self {
        Self::build(false, false)
    }

    /// Fija el ancho del cuerpo.
    pub fn set_width(&self, width: i32) {
        self.body.set_width_request(width);
    }

    fn build(arrow: bool, bordered: bool) -> Self {
        crate::style::ensure();
        let popover = Popover::builder().has_arrow(false).css_classes(["mui-bubble"]).build();
        popover.set_offset(0, if arrow { ARROW_GAP } else { MENU_GAP });
        let body = gtk4::Box::builder().orientation(Orientation::Vertical).css_classes(["mui-bubble-body"]).build();
        let content = gtk4::Box::new(Orientation::Vertical, 0);
        if arrow {
            content.append(&gtk4::Box::builder().height_request(ARROW_HEIGHT).build());
        }
        content.append(&body);
        attach_with_border(&popover, &content, arrow, None, bordered);
        Self { popover, body }
    }
}

/// Línea de separación entre grupos de filas de un globo o menú.
pub fn separator() -> gtk4::Separator {
    crate::style::ensure();
    let line = gtk4::Separator::new(Orientation::Horizontal);
    style_separator(&line);
    line
}

/// Da a un separador ya creado el aspecto de [`separator`].
pub(crate) fn style_separator(line: &gtk4::Separator) {
    line.add_css_class("mui-separator");
    line.set_margin_top(5);
    line.set_margin_bottom(5);
    line.set_margin_start(8);
    line.set_margin_end(8);
}

/// Título de un globo o menú: del tamaño de las filas, seminegrita y atenuado, para que no se confunda con
/// una opción (como los títulos de sección de los menús de macOS).
pub fn heading(text: &str) -> gtk4::Label {
    crate::style::ensure();
    gtk4::Label::builder().label(text).xalign(0.0).css_classes(["mui-bubble-heading"]).build()
}

/// Pone `content` en `pop` con el relleno y el reflejo de cristal alrededor, y avisa al
/// compositor de la forma en cada apertura. `radius` fija el radio del cuerpo; sin él, el
/// concéntrico con la ventana ([`body_radius`]).
pub(crate) fn attach(pop: &Popover, content: &gtk4::Box, arrow: bool, radius: Option<f64>) {
    attach_with_border(pop, content, arrow, radius, false);
}

fn attach_with_border(pop: &Popover, content: &gtk4::Box, arrow: bool, radius: Option<f64>, bordered: bool) {
    let arrow_h = if arrow { ARROW_HEIGHT as f64 } else { 0.0 };
    // Fondo (relleno) debajo del contenido y reflejo de cristal encima, ambos con el contorno
    // completo cuerpo + pico.
    let fill = DrawingArea::builder().can_target(false).build();
    let rim = DrawingArea::builder().can_target(false).build();
    let root = Overlay::new();
    root.set_child(Some(&fill));
    root.add_overlay(content);
    root.set_measure_overlay(content, true);
    root.add_overlay(&rim);
    pop.set_child(Some(&root));

    // Último centro del pico enviado al compositor (NaN: ninguno en esta apertura).
    let sent_center = Rc::new(Cell::new(f64::NAN));
    // Superficie anunciada al compositor si es él quien dibuja el cristal.
    let glass: Rc<Cell<Option<u32>>> = Rc::new(Cell::new(None));
    let pop_weak = pop.downgrade();
    let (sent, by_compositor) = (sent_center.clone(), glass.clone());
    fill.set_draw_func(move |area, cr, w, h| {
        if let Some(s) = pop_weak.upgrade().and_then(|p| geometry(&p, area, w as f64, h as f64, arrow_h, radius)) {
            if let Some((cx, _)) = s.arrow {
                report_arrow_center(&sent, cx - s.bx, by_compositor.get());
            }
            if by_compositor.get().is_none() {
                paint_fill(cr, &s, is_dark());
            }
        }
    });
    let pop_weak = pop.downgrade();
    let by_compositor = glass.clone();
    rim.set_draw_func(move |area, cr, w, h| {
        let Some(s) = pop_weak.upgrade().and_then(|p| geometry(&p, area, w as f64, h as f64, arrow_h, radius)) else {
            return;
        };
        let dark = is_dark();
        if by_compositor.get().is_none() {
            paint_rim(cr, &s, w as f64, h as f64, dark);
        }
        if bordered {
            paint_outline(cr, &s, dark);
        }
    });

    // Avisar al compositor antes de cada apertura, y redibujar cuando el popup se coloca (el
    // compositor puede desplazarlo para que quepa en pantalla, y el pico debe seguir al botón).
    let (fill_show, rim_show) = (fill.clone(), rim.clone());
    pop.connect_show(move |pop| {
        sent_center.set(f64::NAN);
        // El texto sigue al mismo modo que el relleno (el de Malus, no el del tema de GTK):
        // si no, podía quedar blanco sobre cristal claro.
        if is_dark() {
            pop.add_css_class("mui-dark");
        } else {
            pop.remove_css_class("mui-dark");
        }
        let glass_surface = wayland_surface_id(pop).filter(|_| !malus_de_common::config::load_reduce_transparency());
        let sent = malus_de_common::ipc::IpcClient::send_command(malus_de_common::ipc::IpcMessage::PopupArrow {
            pid: std::process::id(),
            arrow_height: arrow_h,
            radius: radius.unwrap_or_else(body_radius),
            glass_surface,
        });
        glass.set(glass_surface.filter(|_| sent.is_ok()));
        fill_show.queue_draw();
        rim_show.queue_draw();
    });
    let layout_handler: Rc<RefCell<Option<(gdk::Surface, glib::SignalHandlerId)>>> = Rc::new(RefCell::new(None));
    {
        let handler = layout_handler.clone();
        let (fill, rim) = (fill.clone(), rim.clone());
        pop.connect_map(move |pop| {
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
    pop.connect_unmap(move |_| {
        if let Some((surface, id)) = layout_handler.borrow_mut().take() {
            surface.disconnect(id);
        }
    });
}

/// Pide al compositor que dibuje él el cristal de `popup` (relleno, filo y sombra, y el pico si lo
/// hay), con un cuerpo de radio `radius`. Para popovers que no usan [`Bubble`]. Se llama en cada
/// apertura, con el popover ya mostrado. Devuelve si puede dejar de pintar su relleno: no con «Reducir
/// transparencia», fuera de la sesión de Malus o si el aviso no llega.
pub fn request_compositor_glass(popup: &impl IsA<gtk4::Native>, radius: f64) -> bool {
    use malus_de_common::ipc::{IpcClient, IpcMessage};
    if malus_de_common::config::load_reduce_transparency() {
        return false;
    }
    let Some(id) = wayland_surface_id(popup) else { return false };
    let shape = IpcMessage::PopupArrow {
        pid: std::process::id(),
        arrow_height: 0.0,
        radius,
        glass_surface: Some(id),
    };
    IpcClient::send_command(shape).is_ok()
}

/// Número de objeto Wayland de la `wl_surface` de un popover o ventana, con el que el compositor lo
/// reconoce.
/// `None` si aún no tiene superficie o no es de Wayland.
///
/// Por FFI: las dos funciones están en bibliotecas que GTK ya carga, y así no hace falta el crate
/// `gdk4-wayland`. `libwayland-client` NO se enlaza (`#[link]`): quedaría por delante de
/// `libgtk4-layer-shell`, que tiene que cargarse antes que ella para interceptarla, y la barra y las
/// notificaciones se abrirían como ventanas normales. Su función se busca en tiempo de ejecución.
pub fn wayland_surface_id(native: &impl IsA<gtk4::Native>) -> Option<u32> {
    use gtk4::glib::object::ObjectType;
    use std::ffi::c_void;

    #[link(name = "gtk-4")]
    extern "C" {
        fn gdk_wayland_surface_get_wl_surface(surface: *mut c_void) -> *mut c_void;
    }
    type GetId = unsafe extern "C" fn(*mut c_void) -> u32;
    static GET_ID: std::sync::OnceLock<Option<GetId>> = std::sync::OnceLock::new();
    // SAFETY: la firma es la de `wl_proxy_get_id` en `wayland-client-core.h`.
    let wl_proxy_get_id = (*GET_ID.get_or_init(|| unsafe {
        let sym = libc::dlsym(libc::RTLD_DEFAULT, c"wl_proxy_get_id".as_ptr());
        (!sym.is_null()).then(|| std::mem::transmute::<*mut c_void, GetId>(sym))
    }))?;

    let surface = native
        .surface()
        .filter(|s| matches!(s.type_().name(), "GdkWaylandPopup" | "GdkWaylandToplevel"))?;
    // SAFETY: el tipo se acaba de comprobar, y el proxy vive mientras viva la superficie de GDK.
    let id = unsafe {
        let proxy = gdk_wayland_surface_get_wl_surface(surface.as_ptr() as *mut c_void);
        if proxy.is_null() {
            return None;
        }
        wl_proxy_get_id(proxy)
    };
    (id != 0).then_some(id)
}

/// Geometría del popover en coordenadas del área de dibujo.
struct Geometry {
    bx: f64,
    by: f64,
    bw: f64,
    bh: f64,
    r: f64,
    /// Centro del pico (x absoluta) y su alto; `None` sin pico.
    arrow: Option<(f64, f64)>,
}

fn geometry(pop: &Popover, area: &DrawingArea, w: f64, h: f64, arrow_h: f64, radius: Option<f64>) -> Option<Geometry> {
    if w < 8.0 || h <= arrow_h + 8.0 {
        return None;
    }
    let (bw, bh) = (w, h - arrow_h);
    let r = radius.unwrap_or_else(body_radius).min(bw / 2.0).min(bh / 2.0).max(1.0);
    let arrow = (arrow_h > 0.0).then(|| {
        let half = ARROW_BASE / 2.0;
        let lo = r + half;
        let hi = (w - r - half).max(lo);
        (arrow_center_x(pop, area.upcast_ref()).unwrap_or(w / 2.0).clamp(lo, hi), arrow_h)
    });
    Some(Geometry { bx: 0.0, by: arrow_h, bw, bh, r, arrow })
}

/// Contorno del cuerpo (y del pico), `inset` píxeles hacia dentro. El pico interior conserva la
/// altura, para que su punta quede `inset` por dentro, y estrecha la base.
fn contour(cr: &Context, g: &Geometry, inset: f64) {
    let (x, y, w, h, r) = (g.bx + inset, g.by + inset, g.bw - 2.0 * inset, g.bh - 2.0 * inset, (g.r - inset).max(1.0));
    match g.arrow {
        Some((cx, th)) => {
            let arrow = Arrow { side: Side::Top, offset: cx - x, base: ARROW_BASE - inset * 1.6, height: th };
            shape::bubble(cr, x, y, w, h, r, arrow);
        }
        None => shape::squircle(cr, x, y, w, h, r),
    }
}

/// Avisa al compositor de dónde cae el pico (desde el borde izquierdo del cuerpo), para que lo
/// sombree con el cuerpo; solo si se ha movido desde el último aviso.
fn report_arrow_center(sent: &Cell<f64>, center: f64, glass_surface: Option<u32>) {
    let last = sent.get();
    if !last.is_nan() && (last - center).abs() < 0.25 {
        return;
    }
    sent.set(center);
    let _ = malus_de_common::ipc::IpcClient::send_command(malus_de_common::ipc::IpcMessage::PopupArrowCenter {
        pid: std::process::id(),
        center,
        base: ARROW_BASE,
        glass_surface,
    });
}

fn is_dark() -> bool {
    malus_de_common::config::is_dark_mode_active()
}

/// Relleno translúcido (misma opacidad Liquid Glass que el resto de menús del sistema).
fn paint_fill(cr: &Context, g: &Geometry, dark: bool) {
    let scale = malus_de_common::config::current_liquid_glass_scale();
    contour(cr, g, 0.0);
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
/// curvas superior e inferior, sube por los flancos del pico y se desvanece en los laterales.
fn paint_rim(cr: &Context, g: &Geometry, w: f64, h: f64, dark: bool) {
    let reduce = malus_de_common::config::load_reduce_transparency();
    let curve_span = (g.r * 0.92).max(16.0).min(g.bh * 0.44);
    let top_stop = (curve_span / g.bh).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = cr.save();
    contour(cr, g, 0.0);
    cr.clip();

    if !reduce {
        let (ts, bs) = if dark { (0.055, 0.03) } else { (0.12, 0.06) };
        let sheen = gtk4::cairo::LinearGradient::new(0.0, g.by, 0.0, g.by + g.bh);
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
    let layers: [(f64, f64, f64); 4] = [(1.80, 5.2, 0.22), (1.20, 3.0, 0.34), (0.75, 1.3, 0.52), (0.55, 0.9, 0.78)];
    for (inset, line_width, mult) in layers {
        if g.bw - inset * 2.0 <= 2.0 || g.bh - inset * 2.0 <= 2.0 {
            continue;
        }
        contour(cr, g, inset);
        // El degradado se extiende (PAD) por encima del cuerpo: el pico recibe el brillo superior.
        let grad = gtk4::cairo::LinearGradient::new(0.0, g.by, 0.0, g.by + g.bh);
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

/// Contorno gris nítido (1 px) alrededor de todo el globo y su delta, visible también encima del
/// cristal GPU cuando la ventana de fondo es clara (Notas, Branches).
fn paint_outline(cr: &Context, g: &Geometry, dark: bool) {
    let _ = cr.save();
    contour(cr, g, 0.5);
    if dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.24);
    }
    cr.set_line_width(1.0);
    let _ = cr.stroke();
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
        let expected = (window_r - crate::glass::TOOLBAR_EDGE_GAP).max(0.0);
        assert!((super::body_radius() - expected).abs() < 1e-9);
    }
}
