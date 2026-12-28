pub mod drm;
pub mod winit;
pub mod xwayland;

use smithay::utils::{Physical, Point, Rectangle, Size};
use std::time::Duration;

const DOCK_POPOVER_SHADOW_GUTTER: f64 = 32.0;
const DOCK_SUBMENU_SHADOW_GUTTER: f64 = 18.0;
/// Radio squircle lógico (en píxeles 1x, n=4.2) para menús emergentes y popups del compositor,
/// calibrado para enmarcar el resaltado squircle interior (~14 px) sin recortes ni huecos excesivos.
pub(super) const POPUP_MENU_CORNER_RADIUS_LOGICAL: f64 = 20.0;
/// Radio squircle lógico (en píxeles 1x, n=4.2) para los paneles emergentes de la bandeja superior
/// (Sonido, Wi-Fi, Bluetooth, Batería y Centro de Control) estilo macOS Tahoe.
pub(super) const TOPBAR_TRAY_POPOVER_CORNER_RADIUS_LOGICAL: f64 = 32.0;
/// Radio squircle lógico (en píxeles 1x, n=4.2) para los menús contextuales del Dock.
pub(super) const DOCK_POPOVER_CORNER_RADIUS_LOGICAL: f64 = 22.0;
/// Radio squircle lógico (en píxeles 1x, n=4.2) para las burbujas en cuadrícula de carpetas del Dock.
pub(super) const DOCK_FOLDER_GRID_CORNER_RADIUS_LOGICAL: f64 = 56.0;
/// Ancho lógico mínimo del cuerpo de una burbuja de Dock para considerarla cuadrícula de carpeta.
pub(super) const DOCK_FOLDER_GRID_MIN_WIDTH_LOGICAL: f64 = 340.0;
/// Radio squircle lógico (en píxeles 1x, n=4.2) para los submenús laterales del Dock (ej. «Opciones ›»).
pub(super) const DOCK_SUBMENU_CORNER_RADIUS_LOGICAL: f64 = 16.0;
/// Ancho lógico mínimo a partir del cual un popup de ventana se trata como hoja modal
/// (p. ej. «Personalizar barra de herramientas…» en Branches) cuyo radio squircle se
/// sincroniza con el `window_corner_radius` de su ventana padre.
pub(super) const WINDOW_MODAL_SHEET_POPUP_MIN_WIDTH_LOGICAL: f64 = 520.0;

pub(super) fn window_popup_corner_radius(
    popup_rect: Rectangle<i32, Physical>,
    win_phys_r: Option<i32>,
    scale: f64,
) -> f32 {
    let scale = scale.max(1.0);
    let logical_w = popup_rect.size.w as f64 / scale;
    let base = if logical_w >= WINDOW_MODAL_SHEET_POPUP_MIN_WIDTH_LOGICAL {
        win_phys_r.unwrap_or(0) as f32
    } else {
        (POPUP_MENU_CORNER_RADIUS_LOGICAL * scale) as f32
    };
    base.min(popup_rect.size.w as f32 * 0.5)
        .min(popup_rect.size.h as f32 * 0.5)
}

/// Una carpeta del Dock abierta en cuadrícula. Solo las carpetas: un menú contextual puede ser igual de
/// ancho si el título de una ventana es largo.
pub(super) fn is_dock_folder_grid(
    body: Rectangle<i32, Physical>,
    kind: Option<malus_de_common::ipc::DockPopupKind>,
    scale: f64,
) -> bool {
    kind == Some(malus_de_common::ipc::DockPopupKind::Folder)
        && body.size.w as f64 / scale.max(1.0) >= DOCK_FOLDER_GRID_MIN_WIDTH_LOGICAL
}

pub(super) fn dock_popover_corner_radius(
    blur_rect: Rectangle<i32, Physical>,
    kind: Option<malus_de_common::ipc::DockPopupKind>,
    scale: f64,
) -> f32 {
    let scale = scale.max(1.0);
    let base = if is_dock_folder_grid(blur_rect, kind, scale) {
        DOCK_FOLDER_GRID_CORNER_RADIUS_LOGICAL
    } else {
        DOCK_POPOVER_CORNER_RADIUS_LOGICAL
    };
    ((base * scale) as f32)
        .min(blur_rect.size.w as f32 * 0.5)
        .min(blur_rect.size.h as f32 * 0.5)
}

pub(super) fn dock_submenu_corner_radius(
    blur_rect: Rectangle<i32, Physical>,
    scale: f64,
) -> f32 {
    let scale = scale.max(1.0);
    ((DOCK_SUBMENU_CORNER_RADIUS_LOGICAL * scale) as f32)
        .min(blur_rect.size.w as f32 * 0.5)
        .min(blur_rect.size.h as f32 * 0.5)
}

pub(super) fn popup_nesting_depth(popup: &smithay::desktop::PopupKind) -> usize {
    use smithay::desktop::PopupKind;
    use smithay::wayland::compositor::{get_role, with_states};
    use smithay::wayland::shell::xdg::{XdgPopupSurfaceData, XDG_POPUP_ROLE};

    let mut depth = 0usize;
    let mut parent = match popup {
        PopupKind::Xdg(xdg) => xdg.get_parent_surface(),
        PopupKind::InputMethod(_) => None,
    };
    while let Some(surface) = parent {
        if depth >= 32 || get_role(&surface) != Some(XDG_POPUP_ROLE) {
            break;
        }
        depth += 1;
        parent = with_states(&surface, |states| {
            states
                .data_map
                .get::<XdgPopupSurfaceData>()
                .and_then(|data| data.lock().ok())
                .and_then(|data| data.parent.clone())
        });
    }
    depth
}

/// Ordena popups de `PopupManager::popups_for_surface` en orden back-to-front
/// (algoritmo del pintor): los menús padre se dibujan antes que sus submenús
/// hijos (menor profundidad primero) y los popups hermanos del mismo nivel
/// conservan su orden de creación (más reciente encima).
pub(super) fn order_popups_back_to_front<T, F>(popups: Vec<T>, depth_of: F) -> Vec<T>
where
    F: Fn(&T) -> usize,
{
    let mut indexed: Vec<(usize, usize, T)> = popups
        .into_iter()
        .enumerate()
        .map(|(idx, item)| (depth_of(&item), idx, item))
        .collect();
    indexed.sort_by_key(|(depth, idx, _)| (*depth, *idx));
    indexed.into_iter().map(|(_, _, item)| item).collect()
}

pub(super) fn topbar_popup_corner_radius(
    popup_rect: Rectangle<i32, Physical>,
    output_size: Size<i32, Physical>,
    scale: f64,
) -> f32 {
    let scale = scale.max(1.0);
    let logical_w = popup_rect.size.w as f64 / scale;
    let on_right_tray = popup_rect.loc.x + popup_rect.size.w / 2 >= output_size.w / 2;
    let base = if on_right_tray && logical_w >= 260.0 {
        TOPBAR_TRAY_POPOVER_CORNER_RADIUS_LOGICAL
    } else {
        POPUP_MENU_CORNER_RADIUS_LOGICAL
    };
    ((base * scale) as f32)
        .min(popup_rect.size.w as f32 * 0.5)
        .min(popup_rect.size.h as f32 * 0.5)
}

/// Radio de un popup de la barra superior: el que ha anunciado el menú con `PopupArrow` (el
/// menú de cristal de malus-de-ui, en píxeles lógicos), o si no, el fijo de
/// [`topbar_popup_corner_radius`]. Nunca más que medio lado.
pub(super) fn topbar_popup_radius(
    popup_rect: Rectangle<i32, Physical>,
    output_size: Size<i32, Physical>,
    scale: f64,
    announced_logical: Option<f64>,
) -> f32 {
    match announced_logical {
        Some(r) => ((r * scale.max(1.0)) as f32)
            .min(popup_rect.size.w as f32 * 0.5)
            .min(popup_rect.size.h as f32 * 0.5),
        None => topbar_popup_corner_radius(popup_rect, output_size, scale),
    }
}

/// Pico de un popover de Malus ya colocado, en px físicos: franja que ocupa sobre el cuerpo, radio
/// del cuerpo y contorno del pico, si el cliente anunció dónde cae.
#[derive(Debug, Clone, Copy)]
pub struct PopupArrowDraw {
    pub strip: Rectangle<i32, Physical>,
    pub radius: f32,
    pub outline: Option<crate::state::ArrowOutline>,
    /// El cristal (relleno, filo y sombra) lo dibuja el compositor, no el cliente.
    pub glass: bool,
}

/// Separa el popup de `shape` en el cuerpo y su pico.
pub(super) fn split_popup_arrow(
    popup_rect: Rectangle<i32, Physical>,
    shape: &crate::state::PopupArrowShape,
    scale: f64,
) -> (Rectangle<i32, Physical>, PopupArrowDraw) {
    let ah = ((shape.arrow_height * scale).round() as i32).clamp(0, (popup_rect.size.h - 1).max(0));
    let strip = Rectangle::new(popup_rect.loc, Size::from((popup_rect.size.w, ah)));
    let body = Rectangle::new(
        (popup_rect.loc.x, popup_rect.loc.y + ah).into(),
        Size::from((popup_rect.size.w, popup_rect.size.h - ah)),
    );
    let arrow = PopupArrowDraw {
        strip,
        radius: (shape.radius * scale) as f32,
        outline: shape.shadow_outline(body.size.w, scale),
        glass: shape.glass,
    };
    (body, arrow)
}

/// Dibuja el cristal y la sombra de un menú de Malus, antes de su contenido.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_menu_glass(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    blur: Option<&mut crate::blur::GaussianBlur>,
    shadow: Option<&crate::shadow::WindowShadowPipeline>,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    rect: Rectangle<i32, Physical>,
    radius: f32,
    tip: Option<crate::state::ArrowOutline>,
    scale: f64,
    dark: bool,
    shadow_alpha: f32,
    alpha: f32,
) {
    let menu = crate::cc_glass::MenuGlass {
        rect,
        radius,
        tip,
        scale: scale as f32,
        dark,
        opacity: malus_de_common::config::current_liquid_glass_scale() as f32,
        shadow: shadow_alpha,
        alpha,
    };
    let _ = frame.with_context(|gl| {
        let shadowed = blur.is_some_and(|b| b.render_menu_glass(gl, projection, screen, &menu));
        if let Some(shadow) = shadow.filter(|_| !shadowed) {
            shadow.render_menu_shadow_alpha(gl, projection, rect, radius, scale, shadow_alpha * alpha);
        }
    });
}

/// Dibuja un menú del Dock que se abre o se cierra: cristal, sombra y contenido.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_moving_dock_menu(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    blur: Option<&mut crate::blur::GaussianBlur>,
    shadow: Option<&crate::shadow::WindowShadowPipeline>,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    menu: &crate::popup_motion::Drawn<'_>,
    scale: f64,
    dark: bool,
) {
    if menu.is_hidden() {
        return;
    }
    let (body, radius, tail) = (menu.body(), menu.radius(), menu.outline());
    if menu.has_glass() {
        draw_menu_glass(frame, blur, shadow, projection, screen, body, radius, tail, scale, dark, menu.shadow(), 1.0);
    } else {
        // Con «Reducir transparencia» el relleno lo pinta el Dock.
        let _ = frame.with_context(|gl| {
            if let Some(shadow) = shadow {
                let tail = tail.as_ref().map_or(&[][..], |t| &t[..]);
                shadow.render_menu_shadow_with_arrow(gl, projection, body, radius, 4.2, scale, menu.shadow(), tail);
            }
        });
    }
    menu.draw_content(frame);
}

/// Dibuja el fondo de Canopy, de la captura de pantalla o de Snap Layouts: sus piezas de cristal o, si
/// no hay ninguna, el desenfoque con la máscara de Cairo.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_glass_backdrop(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    blur: &mut crate::blur::GaussianBlur,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    rect: Rectangle<i32, Physical>,
    (mask, mask_size): (Option<&[u8]>, (i32, i32)),
    alpha: f32,
    glass: &[crate::cc_glass::Glass],
) {
    use crate::cc_glass::Glass;
    let _ = frame.with_context(|gl| {
        if glass.is_empty() {
            blur.render_blur_masked(
                gl, projection, screen, rect, mask, mask_size.0, mask_size.1, alpha,
            );
        }
        for piece in glass {
            match piece {
                Glass::Canopy(glass) => blur.render_canopy_glass(gl, projection, screen, glass),
                Glass::Menu(glass) => {
                    blur.render_menu_glass(gl, projection, screen, glass);
                }
            }
        }
    });
}

/// Oscurece lo que queda fuera de la parte de la pantalla que se está grabando.
pub(crate) fn draw_recording_scrim(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    screen: Size<i32, Physical>,
    part: Rectangle<i32, Physical>,
) {
    let color = smithay::backend::renderer::Color32F::new(0.0, 0.0, 0.0, crate::screenshot_ui::SCRIM_ALPHA as f32);
    for rect in Rectangle::from_size(screen).subtract_rects([part]) {
        let _ = frame.draw_solid(rect, &[Rectangle::from_size(rect.size)], color);
    }
}

/// La interfaz de captura: el oscurecido y la selección y, encima, cada pieza con su cristal. Así el
/// cristal recoge lo que tiene debajo, también el de otra pieza.
pub(crate) fn draw_capture_ui(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    mut blur: Option<&mut crate::blur::GaussianBlur>,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    ui: &crate::screenshot_ui::CaptureFrame,
    damage: &[Rectangle<i32, Physical>],
) {
    ui.draw_under(frame, damage);
    for piece in &ui.pieces {
        if let Some(blur) = blur.as_deref_mut() {
            let mask = (piece.mask.as_deref(), (piece.rect.size.w, piece.rect.size.h));
            let glass = piece.glass.as_slice();
            draw_glass_backdrop(frame, blur, projection, screen, piece.rect, mask, piece.alpha, glass);
        }
        piece.draw(frame, damage);
    }
}

/// Margen (px lógicos) que ocupa alrededor la sombra de «Editar controles».
pub(super) const EDITOR_SHADOW_PAD: f64 = 56.0;

/// Capas a las que el compositor pone el cristal de ventana y la animación.
pub(super) fn is_gallery_namespace(namespace: &str) -> bool {
    matches!(namespace, "malus-control-center-editor" | "malus-widget-gallery")
}

/// La ventana «Editar controles», o la galería de widgets, en este fotograma, a mitad quizá de abrirse
/// o cerrarse.
pub(super) struct EditorLayer {
    id: smithay::backend::renderer::element::Id,
    /// Donde se ve, con su escala ya aplicada.
    rect: Rectangle<i32, Physical>,
    center: Point<i32, Physical>,
    zoom: f64,
    pub alpha: f32,
    /// Lo que ha bajado la galería de widgets (px físicos).
    pub drop: i32,
    /// La galería de widgets, que sale del borde de abajo de la pantalla.
    sheet: bool,
}

impl EditorLayer {
    /// `None` mientras no tenga contenido.
    pub fn new(
        state: &mut crate::state::MalusState,
        namespace: &str,
        output: &str,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        geo: Rectangle<i32, smithay::utils::Logical>,
        scale: f64,
        now: std::time::Instant,
    ) -> Option<Self> {
        let has_content = smithay::backend::renderer::utils::with_renderer_surface_state(surface, |s| {
            s.buffer().is_some()
        });
        if !has_content.unwrap_or(false) || geo.size.w < 2 || geo.size.h < 2 {
            return None;
        }
        let mut full: Rectangle<i32, Physical> = geo.to_physical_precise_round(scale);
        let sheet = namespace == "malus-widget-gallery";
        let (zoom, alpha, drop) = if sheet {
            let (offset, alpha) = state.widget_gallery_frame(output, now);
            // Con algo de más: la sombra tampoco ha de asomar.
            (1.0, alpha, (offset * (full.size.h as f64 + EDITOR_SHADOW_PAD * scale)).round() as i32)
        } else {
            let (zoom, alpha) = state.control_gallery_frame(output, geo, now).map_or((1.0, 1.0), |f| (f.k, f.alpha));
            (zoom, alpha, 0)
        };
        full.loc.y += drop;
        let center = full.loc + Point::from((full.size.w / 2, full.size.h / 2));
        // Lo mismo que hace `RescaleRenderElement` con la superficie.
        let loc = (full.loc - center).to_f64().upscale(zoom).to_i32_round();
        Some(Self {
            id: smithay::backend::renderer::element::Id::from_wayland_resource(surface),
            rect: Rectangle::new(center + loc, full.size.to_f64().upscale(zoom).to_i32_round()),
            center,
            zoom,
            alpha,
            drop,
            sheet,
        })
    }

    /// Sus textos vienen codificados para `VibrantTextShader`.
    pub fn is_vibrant(&self) -> bool {
        !self.sheet
    }

    pub fn is(&self, id: &smithay::backend::renderer::element::Id) -> bool {
        self.id == *id
    }

    /// Zona que ocupa con su sombra.
    pub fn area(&self, scale: f64) -> Rectangle<i32, Physical> {
        let pad = (EDITOR_SHADOW_PAD * scale).round() as i32;
        Rectangle::new(
            self.rect.loc - Point::from((pad, pad)),
            self.rect.size + Size::from((pad * 2, pad * 2)),
        )
    }

    /// Dibuja la superficie, encogida si se está abriendo o cerrando.
    pub fn draw(
        &self,
        frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
        elem: &smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement<
            smithay::backend::renderer::gles::GlesRenderer,
        >,
        scale: f64,
        damage: &[Rectangle<i32, Physical>],
    ) {
        draw_zoomed(frame, elem, (self.center, self.zoom), scale, damage);
    }
}

/// Dibuja una superficie `zoom` veces más grande desde `center`.
pub(super) fn draw_zoomed(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    elem: &smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement<
        smithay::backend::renderer::gles::GlesRenderer,
    >,
    (center, zoom): (Point<i32, Physical>, f64),
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) {
    let elem = smithay::backend::renderer::element::utils::RescaleRenderElement::from_element(elem, center, zoom);
    let _ = smithay::backend::renderer::utils::draw_render_elements(frame, scale, &[elem], damage);
}

/// Punto desde el que crecen el Centro de Control (`panel`) y sus tarjetas al entrar y salir: el centro
/// del panel, a media pantalla.
pub(super) fn control_center_pivot(panel: Rectangle<i32, Physical>, screen: Size<i32, Physical>) -> Point<i32, Physical> {
    Point::from((panel.loc.x + panel.size.w / 2, screen.h / 2))
}

/// Dibuja el cuerpo de «Editar controles», que llega sin relleno: el cristal de Canopy sin lente o, sin
/// los shaders o con «Reducir transparencia», el desenfoque teñido. Encima van las tarjetas de la
/// galería (`cards`), que deforman ese cristal como las del Centro de Control el fondo.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_editor_panel(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    blur: &mut crate::blur::GaussianBlur,
    shadow: Option<&crate::shadow::WindowShadowPipeline>,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    layer: &EditorLayer,
    scale: f64,
    dark: bool,
    (cards, lens): (&crate::cc_glass::GalleryGlass, f32),
) {
    const RADIUS: f64 = 34.0;
    let (mut rect, alpha) = (layer.rect, layer.alpha);
    if layer.sheet {
        // Llega hasta el borde de la pantalla: las esquinas de abajo quedan fuera.
        rect.size.h += (RADIUS * 2.0 * scale).round() as i32;
    }
    if alpha <= 0.002 {
        return;
    }
    let scale = scale * layer.zoom;
    let opacity = malus_de_common::config::current_liquid_glass_scale();
    let _ = frame.with_context(|gl| {
        if blur.has_control_center_glass() {
            let (w, h) = (rect.size.w as f64 / scale, rect.size.h as f64 / scale);
            blur.render_canopy_glass(
                gl,
                projection,
                screen,
                &crate::cc_glass::CanopyGlass {
                    shape: crate::cc_glass::CanopyShape::squircle(
                        [0.0, 0.0, w as f32, h as f32],
                        RADIUS as f32,
                    ),
                    origin: rect.loc,
                    scale: scale as f32,
                    dark,
                    look: crate::cc_glass::CanopyLook::Window,
                    // En claro el papel del Dock blanquea demasiado una ventana tan grande.
                    opacity: opacity as f32 * if dark { 1.0 } else { 0.55 },
                    alpha,
                },
            );
            let cards = Some(cards).filter(|_| !layer.sheet);
            if let Some(cards) =
                cards.and_then(|cards| crate::cc_glass::Scene::gallery(rect, cards, alpha, scale, lens))
            {
                blur.capture_background_region(gl, projection, screen, rect);
                blur.render_control_center(gl, projection, screen, &cards);
            }
            return;
        }
        let radius = (RADIUS * scale) as f32;
        if let Some(shadow) = shadow {
            shadow.render_shadow_alpha(gl, projection, rect, radius, true, scale, alpha);
            shadow.render_menu_shadow_alpha(gl, projection, rect, radius, scale, 0.9 * alpha);
        }
        blur.capture_background_region(gl, projection, screen, rect);
        blur.set_blur_spread(alpha);
        blur.render_captured_blur(gl, projection, screen, rect, radius);
        blur.set_blur_spread(1.0);
        let tint =
            malus_de_common::config::scaled_liquid_glass_alpha(0.74, opacity, 0.16, 0.96) as f32;
        let ([r, g, b], [br, bg, bb, ba]) = if dark {
            ([30.0, 30.0, 36.0], [1.0, 1.0, 1.0, 0.18])
        } else {
            ([244.0, 246.0, 250.0], [0.0, 0.0, 0.0, 0.10])
        };
        blur.render_squircle_tint(
            gl,
            projection,
            screen,
            rect,
            radius,
            [r / 255.0, g / 255.0, b / 255.0, tint * alpha],
            scale as f32,
            [br, bg, bb, ba * alpha],
        );
        if alpha > 0.99 {
            blur.render_glass_highlight(gl, projection, screen, rect, radius, 4.2, scale, dark);
        }
    });
}

pub fn frame_interval(refresh_millihz: i32) -> Duration {
    if refresh_millihz > 0 {
        Duration::from_nanos(1_000_000_000_000 / refresh_millihz as u64)
    } else {
        Duration::from_nanos(16_666_667)
    }
}

pub fn dock_is_collapsed(
    geometry: Rectangle<i32, Physical>,
    scale: f64,
    position: malus_de_common::config::DockPosition,
) -> bool {
    let min_bar_px = (12.0 * scale.max(1.0)).round() as i32;
    match position {
        malus_de_common::config::DockPosition::Bottom => geometry.size.h <= min_bar_px,
        malus_de_common::config::DockPosition::Left
        | malus_de_common::config::DockPosition::Right => geometry.size.w <= min_bar_px,
    }
}

pub fn dock_clip_rect(
    geometry: Rectangle<i32, Physical>,
    headroom: i32,
    scale: f64,
    position: malus_de_common::config::DockPosition,
) -> Rectangle<i32, Physical> {
    let mut clipped = geometry;
    let inner_inset = (headroom.max(0) as f64 * scale).round() as i32;
    match position {
        malus_de_common::config::DockPosition::Bottom => {
            let applied_top = inner_inset.min(clipped.size.h.max(0));
            clipped.loc.y += applied_top;
            clipped.size.h = (clipped.size.h - applied_top).max(1);
        }
        malus_de_common::config::DockPosition::Left => {
            let applied_right = inner_inset.min(clipped.size.w.max(0));
            clipped.size.w = (clipped.size.w - applied_right).max(1);
        }
        malus_de_common::config::DockPosition::Right => {
            let applied_left = inner_inset.min(clipped.size.w.max(0));
            clipped.loc.x += applied_left;
            clipped.size.w = (clipped.size.w - applied_left).max(1);
        }
    }
    clipped
}

pub fn dock_popover_blur_rect(
    geometry: Rectangle<i32, Physical>,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let scale = scale.max(f64::EPSILON);
    let shadow_gutter = (DOCK_POPOVER_SHADOW_GUTTER * scale).round() as i32;
    let content_height =
        (geometry.size.h.max(0) as f64 / scale - 2.0 * DOCK_POPOVER_SHADOW_GUTTER).max(0.0);
    let tail_height = 17.0_f64.min(content_height / 4.0);
    let bottom_inset = ((tail_height + 17.0) * scale).round() as i32;
    let mut clipped = geometry;
    clipped.loc.x += shadow_gutter;
    clipped.loc.y += shadow_gutter;
    clipped.size.w = (geometry.size.w - shadow_gutter * 2).max(0);
    clipped.size.h = (geometry.size.h - shadow_gutter * 2 - bottom_inset).max(0);
    clipped
}

/// Rectángulo de blur para submenús anidados del Dock (ej. «Opciones ›» en carpetas):
/// superficie simétrica sin cola con gutter de sombra de 18 px lógicos por lado.
pub fn dock_submenu_blur_rect(
    geometry: Rectangle<i32, Physical>,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let scale = scale.max(f64::EPSILON);
    let gutter = (DOCK_SUBMENU_SHADOW_GUTTER * scale).round() as i32;
    let mut clipped = geometry;
    clipped.loc.x += gutter;
    clipped.loc.y += gutter;
    clipped.size.w = (geometry.size.w - gutter * 2).max(0);
    clipped.size.h = (geometry.size.h - gutter * 2).max(0);
    clipped
}

/// Duración simétrica (ms) de la animación de apertura y cierre de la burbuja de carpeta del Dock.
pub const DOCK_STACK_ANIM_DURATION_MS: f64 = 210.0;

/// Evalúa `(scale, extra_shift_logical)` para la burbuja de carpeta del Dock en `t_open ∈ [0.0, 1.0]`
/// (`0.0` = colapsada dentro del icono del Dock, `1.0` = abierta por completo).
/// La apertura evalúa `t_open: 0.0 -> 1.0` y el cierre evalúa exactamente la inversa `1.0 -> 0.0`.
pub fn dock_stack_anim_state(t_open: f64) -> (f64, f64) {
    let t = t_open.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let scale = 0.56 + 0.44 * ease;
    let extra_shift = (1.0 - ease) * 18.0;
    (scale, extra_shift)
}

/// Escala el rectángulo de blur de una burbuja de carpeta del Dock anclada al borde del Dock
/// para sincronizar el desenfoque del compositor con la animación de apertura y cierre.
pub fn animate_dock_stack_blur_rect(
    blur_rect: Rectangle<i32, Physical>,
    scale_factor: f64,
    extra_shift_px: f64,
    position: malus_de_common::config::DockPosition,
) -> Rectangle<i32, Physical> {
    let s = scale_factor.clamp(0.15, 1.05);
    let orig_w = f64::from(blur_rect.size.w.max(1));
    let orig_h = f64::from(blur_rect.size.h.max(1));
    let new_w = (orig_w * s).round().max(1.0) as i32;
    let new_h = (orig_h * s).round().max(1.0) as i32;
    let shift = extra_shift_px.round() as i32;

    let (x, y) = match position {
        malus_de_common::config::DockPosition::Bottom => {
            let cx = blur_rect.loc.x + blur_rect.size.w / 2;
            let bottom = blur_rect.loc.y + blur_rect.size.h;
            (cx - new_w / 2, bottom - new_h + shift)
        }
        malus_de_common::config::DockPosition::Left => {
            let cy = blur_rect.loc.y + blur_rect.size.h / 2;
            (blur_rect.loc.x - shift, cy - new_h / 2)
        }
        malus_de_common::config::DockPosition::Right => {
            let right = blur_rect.loc.x + blur_rect.size.w;
            let cy = blur_rect.loc.y + blur_rect.size.h / 2;
            (right - new_w + shift, cy - new_h / 2)
        }
    };

    Rectangle::new((x, y).into(), (new_w, new_h).into())
}

pub fn canopy_component_blur_rect(
    geometry: Rectangle<i32, Physical>,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let padding = (28.0 * scale.max(f64::EPSILON)).round() as i32;
    let inset = padding
        .min((geometry.size.w.max(1) - 1) / 2)
        .min((geometry.size.h.max(1) - 1) / 2);
    Rectangle::new(
        geometry.loc + smithay::utils::Size::from((inset, inset)),
        (geometry.size.w - inset * 2, geometry.size.h - inset * 2).into(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundBlurCapturePlan {
    None,
    FullScreen,
    Region(Rectangle<i32, Physical>),
}

/// Calcula el rectángulo de desenfoque de una ventana translúcida:
/// - Las de cristal enteras (Quick Look, la Terminal, los avisos) desenfocan toda la ventana.
/// - Branches y Ajustes del Sistema (> 480 px) desenfocan su barra lateral de 212 px.
/// - Las demás ventanas translúcidas compactas desenfocan toda la tarjeta.
pub fn translucent_window_blur_rect(
    win_rect: Rectangle<i32, Physical>,
    is_branches: bool,
    is_translucent: bool,
    is_full_translucent: bool,
    win_phys_r: Option<i32>,
    scale: f64,
) -> Rectangle<i32, Physical> {
    if is_full_translucent {
        return win_rect;
    }
    let sidebar_blur_w = ((malus_de_common::config::GLASS_SIDEBAR_WIDTH as f64 * scale).round() as i32 + win_phys_r.unwrap_or(0) as i32 + 4)
        .min(win_rect.size.w);
    if is_branches {
        Rectangle::new(win_rect.loc, (sidebar_blur_w, win_rect.size.h).into())
    } else if is_translucent {
        if win_rect.size.w <= (480.0 * scale.max(1.0)).round() as i32 {
            win_rect
        } else {
            Rectangle::new(win_rect.loc, (sidebar_blur_w, win_rect.size.h).into())
        }
    } else {
        win_rect
    }
}

/// Tono del cristal de una ventana, o `None` si es opaca. La paleta de la Terminal no depende del modo.
pub fn window_glass_tone(
    is_translucent: bool,
    is_terminal: bool,
    dark: bool,
) -> Option<crate::cc_glass::WindowTone> {
    use crate::cc_glass::WindowTone;
    if is_terminal {
        return Some(WindowTone::Neutral);
    }
    is_translucent.then_some(if dark { WindowTone::Dark } else { WindowTone::Light })
}

/// La Terminal y las barras laterales (`sidebar`) llevan un filo fino; Quick Look y los diálogos de
/// cristal, el reflejo ancho.
pub fn has_thin_rim(tone: Option<crate::cc_glass::WindowTone>, sidebar: bool) -> bool {
    sidebar || tone == Some(crate::cc_glass::WindowTone::Neutral)
}

/// Bisel blanco de una ventana sin maximizar: no lo hay donde está el filo fino ([`has_thin_rim`]).
pub fn window_border(
    win_rect: Rectangle<i32, Physical>,
    tone: Option<crate::cc_glass::WindowTone>,
    is_branches: bool,
    is_full_translucent: bool,
    scale: f64,
) -> crate::window_corners::WindowBorder {
    use crate::window_corners::WindowBorder;
    let sidebar_w = glass_sidebar_width(win_rect, tone.is_some(), is_branches, is_full_translucent, scale);
    if has_thin_rim(tone, false) {
        WindowBorder::NONE
    } else {
        WindowBorder { start_x: sidebar_w, ..WindowBorder::FULL }
    }
}

/// Ancho (px físicos) de la barra lateral de una ventana de cristal; `0` si no tiene: las opacas y las
/// que son de cristal enteras.
pub(super) fn glass_sidebar_width(
    win_rect: Rectangle<i32, Physical>,
    is_translucent: bool,
    is_branches: bool,
    is_full_translucent: bool,
    scale: f64,
) -> i32 {
    if !is_translucent {
        return 0;
    }
    translucent_window_highlight_clip(win_rect, is_branches, is_full_translucent, scale)
        .map_or(0, |sidebar| sidebar.size.w)
}

/// Recorte del reflejo de cristal de una ventana translúcida. Solo la parte esmerilada lleva
/// reflejo: la barra lateral (212 pt) en Branches y Ajustes, y la tarjeta completa (`None`) en
/// Quick Look y en los diálogos compactos.
pub fn translucent_window_highlight_clip(
    win_rect: Rectangle<i32, Physical>,
    is_branches: bool,
    is_full_translucent: bool,
    scale: f64,
) -> Option<Rectangle<i32, Physical>> {
    if is_full_translucent {
        return None;
    }
    if !is_branches && win_rect.size.w <= (480.0 * scale.max(1.0)).round() as i32 {
        return None;
    }
    let sidebar_w = ((malus_de_common::config::GLASS_SIDEBAR_WIDTH as f64 * scale).round() as i32).min(win_rect.size.w);
    Some(Rectangle::new(win_rect.loc, (sidebar_w, win_rect.size.h).into()))
}

/// Planifica qué parte del fondo se recaptura en este cuadro para el desenfoque GPU.
///
/// La ventana translúcida inferior recaptura siempre que se redibuja. La textura es compartida, y dar
/// por buena la del fotograma anterior dejaba a la vista ventanas ya cerradas.
pub fn plan_background_blur_capture(
    force_full_screen: bool,
    bottom_translucent_rect: Option<Rectangle<i32, Physical>>,
    bottom_needs_shadow_blur: bool,
    damage: &[Rectangle<i32, Physical>],
) -> BackgroundBlurCapturePlan {
    if force_full_screen {
        return BackgroundBlurCapturePlan::FullScreen;
    }
    let Some(blur_rect) = bottom_translucent_rect else {
        return BackgroundBlurCapturePlan::None;
    };
    if bottom_needs_shadow_blur || damage.iter().any(|d| d.overlaps(blur_rect)) {
        BackgroundBlurCapturePlan::Region(blur_rect)
    } else {
        BackgroundBlurCapturePlan::None
    }
}

/// Comprueba si un rectángulo exterior contiene completamente a un rectángulo interior.
#[inline]
pub fn rect_contains_rect(
    outer: &Rectangle<i32, Physical>,
    inner: &Rectangle<i32, Physical>,
) -> bool {
    if inner.size.w <= 0 || inner.size.h <= 0 {
        return true;
    }
    if outer.size.w <= 0 || outer.size.h <= 0 {
        return false;
    }
    outer.loc.x <= inner.loc.x
        && outer.loc.y <= inner.loc.y
        && outer.loc.x + outer.size.w >= inner.loc.x + inner.size.w
        && outer.loc.y + outer.size.h >= inner.loc.y + inner.size.h
}

/// Recorta un rectángulo para que no exceda los límites del área visible indicada.
#[inline]
pub fn clamp_rect_to_bounds(
    rect: Rectangle<i32, Physical>,
    bounds: Rectangle<i32, Physical>,
) -> Rectangle<i32, Physical> {
    let x0 = rect.loc.x.max(bounds.loc.x);
    let y0 = rect.loc.y.max(bounds.loc.y);
    let x1 = (rect.loc.x + rect.size.w).min(bounds.loc.x + bounds.size.w);
    let y1 = (rect.loc.y + rect.size.h).min(bounds.loc.y + bounds.size.h);
    Rectangle::new((x0, y0).into(), ((x1 - x0).max(0), (y1 - y0).max(0)).into())
}

/// Representa un oclusor opaco (ventana que cubre áreas inferiores) para descarte de sobre-renderizado.
#[derive(Debug, Clone, Copy)]
pub struct OpaqueOccluder {
    pub rect: Rectangle<i32, Physical>,
    pub corner_radius: i32,
}

impl OpaqueOccluder {
    /// Determina si el objetivo (con su propio radio de esquina `target_radius`) queda 100% cubierto
    /// por el área opaca de este oclusor.
    pub fn contains_rounded_rect(
        &self,
        target: Rectangle<i32, Physical>,
        target_radius: i32,
    ) -> bool {
        if target.size.w <= 0 || target.size.h <= 0 {
            return true;
        }
        if self.rect.size.w <= 0 || self.rect.size.h <= 0 {
            return false;
        }
        if !rect_contains_rect(&self.rect, &target) {
            return false;
        }
        let r = self
            .corner_radius
            .max(0)
            .min(self.rect.size.w / 2)
            .min(self.rect.size.h / 2);
        if r == 0 || target_radius >= r {
            return true;
        }
        // Dos bandas ortogonales opacas que excluyen las 4 esquinas redondeadas
        let band_h = Rectangle::new(
            (self.rect.loc.x, self.rect.loc.y + r).into(),
            (self.rect.size.w, (self.rect.size.h - 2 * r).max(0)).into(),
        );
        let band_v = Rectangle::new(
            (self.rect.loc.x + r, self.rect.loc.y).into(),
            ((self.rect.size.w - 2 * r).max(0), self.rect.size.h).into(),
        );
        rect_contains_rect(&band_h, &target) || rect_contains_rect(&band_v, &target)
    }

    /// Determina si el objetivo queda 100% cubierto por el área opaca de este oclusor.
    pub fn contains_rect(&self, target: Rectangle<i32, Physical>) -> bool {
        self.contains_rounded_rect(target, 0)
    }
}

pub fn capture_dnd_icon_cache(
    renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
    state: &mut crate::state::MalusState,
    dnd_surf: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    scale: f64,
) {
    use smithay::backend::allocator::Fourcc;
    use smithay::backend::renderer::{
        element::{
            memory::MemoryRenderBuffer,
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            Element, Kind,
        },
        gles::{GlesRenderer, GlesTexture},
        utils::draw_render_elements,
        Bind, Color32F, ExportMem, Frame, Offscreen, Renderer,
    };
    use smithay::utils::{Buffer as BufferCoord, Point, Scale, Size, Transform};

    if !state.dnd_icon_cache_dirty {
        return;
    }
    let scale = scale.max(1.0);
    let elems = render_elements_from_surface_tree::<
        GlesRenderer,
        WaylandSurfaceRenderElement<GlesRenderer>,
    >(
        renderer,
        dnd_surf,
        Point::from((0, 0)),
        Scale::from(scale),
        1.0,
        Kind::Unspecified,
    );
    if elems.is_empty() {
        return;
    }

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    let scale_s = Scale::from(scale);
    for elem in &elems {
        let g = elem.geometry(scale_s);
        min_x = min_x.min(g.loc.x);
        min_y = min_y.min(g.loc.y);
        max_x = max_x.max(g.loc.x + g.size.w);
        max_y = max_y.max(g.loc.y + g.size.h);
    }
    let w = (max_x - min_x).max(0);
    let h = (max_y - min_y).max(0);
    if w <= 0 || h <= 0 {
        return;
    }

    let elems = render_elements_from_surface_tree::<
        GlesRenderer,
        WaylandSurfaceRenderElement<GlesRenderer>,
    >(
        renderer,
        dnd_surf,
        Point::from((-min_x, -min_y)),
        scale_s,
        1.0,
        Kind::Unspecified,
    );

    let buf_size = Size::<i32, BufferCoord>::from((w, h));
    let Ok(mut texture) = <GlesRenderer as Offscreen<GlesTexture>>::create_buffer(
        renderer,
        Fourcc::Abgr8888,
        buf_size,
    ) else {
        return;
    };

    let phys_size = Size::<i32, Physical>::from((w, h));
    let damage_rect = Rectangle::from_size(phys_size);
    let Ok(mut target) = renderer.bind(&mut texture) else {
        return;
    };
    {
        let Ok(mut frame) = renderer.render(&mut target, phys_size, Transform::Normal) else {
            return;
        };
        let _ = frame.clear(Color32F::new(0.0, 0.0, 0.0, 0.0), &[damage_rect]);
        let _ = draw_render_elements(&mut frame, scale, &elems, &[damage_rect]);
        if frame.finish().is_err() {
            return;
        }
    }

    let copy_rect = Rectangle::from_size(buf_size);
    let Ok(mapping) = renderer.copy_framebuffer(&target, copy_rect, Fourcc::Abgr8888) else {
        return;
    };
    let Ok(mapped) = renderer.map_texture(&mapping) else {
        return;
    };
    let expected_len = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    if mapped.len() != expected_len {
        return;
    }

    let buffer = MemoryRenderBuffer::from_slice(
        &mapped,
        Fourcc::Abgr8888,
        buf_size,
        1,
        Transform::Normal,
        None,
    );
    state.dnd_icon_cache = Some(crate::state::CachedDndIcon {
        buffer,
        rel_offset_logical: (min_x as f64 / scale, min_y as f64 / scale),
    });
    state.dnd_icon_cache_dirty = false;
}

pub fn build_cached_dnd_fallback(
    renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
    state: &crate::state::MalusState,
    draw_x: f64,
    draw_y: f64,
    scale: f64,
) -> Option<
    smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement<
        smithay::backend::renderer::gles::GlesRenderer,
    >,
> {
    use smithay::backend::renderer::element::{memory::MemoryRenderBufferRenderElement, Kind};
    use smithay::utils::Point;

    let cached = state.dnd_icon_cache.as_ref()?;
    let offset = state.dnd_icon_offset;
    let scale = scale.max(1.0);
    let phys_x = (draw_x + offset.x as f64 + cached.rel_offset_logical.0) * scale;
    let phys_y = (draw_y + offset.y as f64 + cached.rel_offset_logical.1) * scale;
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        Point::<f64, Physical>::from((phys_x.round(), phys_y.round())),
        &cached.buffer,
        Some(1.0),
        None,
        None,
        Kind::Unspecified,
    )
    .ok()
}

/// Dibuja el icono de arrastre y, si es un control del Centro de Control, su cristal debajo.
#[allow(clippy::too_many_arguments)]
pub fn render_dnd_icon(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    projection: &[f32; 9],
    screen: smithay::utils::Size<i32, Physical>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
    blur: Option<&mut crate::blur::GaussianBlur>,
    text_shader: Option<&crate::cc_glass::VibrantTextShader>,
    glass: Option<&crate::cc_glass::Scene>,
    elems: &[smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement<
        smithay::backend::renderer::gles::GlesRenderer,
    >],
    fallback: Option<
        &smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement<
            smithay::backend::renderer::gles::GlesRenderer,
        >,
    >,
) {
    use smithay::backend::renderer::utils::draw_render_elements;

    if elems.is_empty() && fallback.is_none() {
        return;
    }
    if let (Some(scene), Some(blur)) = (glass, blur) {
        let _ = frame.with_context(|gl| {
            blur.capture_background_region(gl, projection, screen, scene.region(screen));
            blur.render_control_center(gl, projection, screen, scene);
        });
    }
    let vibrant = text_shader.filter(|_| glass.is_some());
    if let Some(shader) = vibrant {
        shader.apply(frame);
    }
    if !elems.is_empty() {
        let _ = draw_render_elements(frame, scale, elems, damage);
    } else if let Some(fallback) = fallback {
        let _ = draw_render_elements(frame, 1.0, std::slice::from_ref(fallback), damage);
    }
    if vibrant.is_some() {
        frame.clear_tex_program_override();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_translucent_window_gets_the_window_glass() {
        use crate::cc_glass::WindowTone;
        assert_eq!(super::window_glass_tone(true, false, false), Some(WindowTone::Light));
        assert_eq!(super::window_glass_tone(true, false, true), Some(WindowTone::Dark));
        assert_eq!(super::window_glass_tone(true, true, true), Some(WindowTone::Neutral), "Terminal");
        assert!(super::has_thin_rim(Some(WindowTone::Neutral), false), "Terminal");
        assert!(super::has_thin_rim(Some(WindowTone::Light), true), "barra lateral");
        assert!(!super::has_thin_rim(Some(WindowTone::Dark), false), "Quick Look");
        assert_eq!(super::window_glass_tone(false, false, false), None, "ventana opaca");

        let sidebar = |w: i32, translucent, branches, full| {
            let rect = Rectangle::new((0, 0).into(), Size::from((w, 900)));
            super::glass_sidebar_width(rect, translucent, branches, full, 1.5)
        };
        assert_eq!(sidebar(1500, true, false, false), 318, "Ajustes");
        assert_eq!(sidebar(700, true, true, false), 318, "Branches estrecha");
        assert_eq!(sidebar(1500, true, false, true), 0, "Quick Look o la Terminal");
        assert_eq!(sidebar(600, true, false, false), 0, "diálogo compacto");
        assert_eq!(sidebar(1500, false, false, false), 0, "ventana opaca");
    }

    #[test]
    fn white_bevel_is_only_drawn_where_there_is_no_thin_rim() {
        use crate::{cc_glass::WindowTone, window_corners::WindowBorder};
        let rect = Rectangle::new((100, 50).into(), (1500, 900).into());
        let border = |tone, full| super::window_border(rect, tone, false, full, 1.5);
        assert_eq!(border(None, false), WindowBorder::FULL, "ventana opaca");
        assert_eq!(border(Some(WindowTone::Dark), true), WindowBorder::FULL, "Quick Look");
        assert_eq!(border(Some(WindowTone::Neutral), true), WindowBorder::NONE, "Terminal");
        assert_eq!(border(Some(WindowTone::Light), false), WindowBorder { strength: 1.0, start_x: 318 }, "Ajustes");
    }

    #[test]
    fn glass_highlight_is_clipped_to_sidebar_except_full_cards_and_compact_dialogs() {
        let wide = Rectangle::new((100, 50).into(), (1200, 800).into());
        let clip = translucent_window_highlight_clip(wide, true, false, 1.5).unwrap();
        assert_eq!(clip, Rectangle::new((100, 50).into(), (318, 800).into()));
        assert_eq!(
            translucent_window_highlight_clip(wide, false, false, 1.5),
            Some(clip)
        );
        assert_eq!(translucent_window_highlight_clip(wide, false, true, 1.5), None);
        let compact = Rectangle::new((0, 0).into(), (420, 300).into());
        assert_eq!(translucent_window_highlight_clip(compact, false, false, 1.0), None);
    }

    #[test]
    fn rect_contains_rect_detects_complete_enclosure() {
        let outer = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let inside = Rectangle::new((100, 100).into(), (800, 600).into());
        let overlapping = Rectangle::new((1800, 1000).into(), (200, 200).into());

        assert!(rect_contains_rect(&outer, &inside));
        assert!(!rect_contains_rect(&outer, &overlapping));
    }

    #[test]
    fn opaque_occluder_handles_rounded_corners_safely() {
        let occluder = OpaqueOccluder {
            rect: Rectangle::new((0, 0).into(), (1000, 800).into()),
            corner_radius: 32,
        };

        // En el centro de la ventana: completamente cubierto
        let central = Rectangle::new((100, 100).into(), (400, 300).into());
        assert!(occluder.contains_rect(central));

        // En la esquina superior izquierda (dentro del radio de corte de esquina): no ocluido si target no es redondeado
        let in_corner = Rectangle::new((5, 5).into(), (20, 20).into());
        assert!(!occluder.contains_rect(in_corner));

        // Otra ventana maximizada con el mismo rectángulo y mismo radio de esquina (32) queda 100% ocluida
        let background_maximized = Rectangle::new((0, 0).into(), (1000, 800).into());
        assert!(occluder.contains_rounded_rect(background_maximized, 32));
    }

    #[test]
    fn frame_interval_matches_output_refresh_rate() {
        assert_eq!(frame_interval(60_000), Duration::from_nanos(16_666_666));
        assert_eq!(frame_interval(120_000), Duration::from_nanos(8_333_333));
    }

    #[test]
    fn frame_interval_uses_sixty_hertz_for_invalid_refresh_rates() {
        assert_eq!(frame_interval(0), Duration::from_nanos(16_666_667));
        assert_eq!(frame_interval(-1), Duration::from_nanos(16_666_667));
    }

    #[test]
    fn dock_popover_blur_stops_at_the_body_before_the_tail() {
        let geometry = Rectangle::new((12, 34).into(), (320, 264).into());
        let clipped = dock_popover_blur_rect(geometry, 1.0);

        assert_eq!(clipped.loc, (44, 66).into());
        assert_eq!(clipped.size, (256, 166).into());
    }

    #[test]
    fn dock_popover_blur_scales_shadow_gutter_and_tail_inset() {
        let geometry = Rectangle::new((12, 34).into(), (640, 528).into());
        let clipped = dock_popover_blur_rect(geometry, 2.0);

        assert_eq!(clipped.loc, (76, 98).into());
        assert_eq!(clipped.size, (512, 332).into());
    }

    #[test]
    fn dock_popover_blur_clamps_short_popovers() {
        let geometry = Rectangle::new((0, 0).into(), (100, 40).into());
        let clipped = dock_popover_blur_rect(geometry, 1.0);

        assert_eq!(clipped.size, (36, 0).into());
    }

    #[test]
    fn dock_submenu_blur_keeps_full_body_without_tail_inset() {
        let geometry = Rectangle::new((100, 200).into(), (216, 108).into());
        let clipped = dock_submenu_blur_rect(geometry, 1.0);
        assert_eq!(clipped.loc, (118, 218).into());
        assert_eq!(clipped.size, (180, 72).into());
        assert_eq!(dock_submenu_corner_radius(clipped, 1.0), 16.0);
    }

    #[test]
    fn dock_popover_corner_radius_uses_larger_radius_for_folder_grid() {
        use malus_de_common::ipc::DockPopupKind::{Folder, Menu};
        let narrow = Rectangle::new((0, 0).into(), (240, 300).into());
        let wide = Rectangle::new((0, 0).into(), (510, 420).into());
        assert_eq!(dock_popover_corner_radius(narrow, Some(Folder), 1.0), 22.0);
        assert_eq!(dock_popover_corner_radius(wide, Some(Folder), 1.0), 56.0);
        // Un menú con el título de una ventana largo es ancho, pero no es una carpeta.
        assert_eq!(dock_popover_corner_radius(wide, Some(Menu), 1.0), 22.0);
        assert_eq!(dock_popover_corner_radius(wide, Some(Menu), 2.0), 44.0);
        assert_eq!(dock_popover_corner_radius(wide, None, 1.0), 22.0);
    }

    #[test]
    fn dock_stack_blur_rect_animates_anchored_to_bottom_center() {
        let base = Rectangle::new((100, 100).into(), (400, 300).into());
        let half = animate_dock_stack_blur_rect(
            base,
            0.5,
            10.0,
            malus_de_common::config::DockPosition::Bottom,
        );
        assert_eq!(half.size, (200, 150).into());
        assert_eq!(half.loc, (200, 260).into());

        // Apertura (t) y cierre (1 - t) recorren exactamente los mismos estados en orden inverso
        assert_eq!(dock_stack_anim_state(0.0), (0.56, 18.0));
        assert_eq!(dock_stack_anim_state(1.0), (1.0, 0.0));
        let open_at_30 = dock_stack_anim_state(0.3);
        let close_at_70 = dock_stack_anim_state(1.0 - 0.7);
        assert!((open_at_30.0 - close_at_70.0).abs() < 1e-9);
        assert!((open_at_30.1 - close_at_70.1).abs() < 1e-9);
    }

    #[test]
    fn canopy_blur_excludes_the_shadow_gutter() {
        let geometry = Rectangle::new((12, 34).into(), (486, 110).into());
        let clipped = canopy_component_blur_rect(geometry, 1.0);

        assert_eq!(clipped.loc, (40, 62).into());
        assert_eq!(clipped.size, (430, 54).into());
    }

    #[test]
    fn canopy_blur_scales_the_shadow_gutter() {
        let geometry = Rectangle::new((24, 68).into(), (972, 220).into());
        let clipped = canopy_component_blur_rect(geometry, 2.0);

        assert_eq!(clipped.loc, (80, 124).into());
        assert_eq!(clipped.size, (860, 108).into());
    }

    #[test]
    fn background_blur_capture_skips_desktop_animation_without_translucent_overlap() {
        let damage = [Rectangle::new((1400, 100).into(), (240, 320).into())];
        assert_eq!(
            plan_background_blur_capture(false, None, false, &damage),
            BackgroundBlurCapturePlan::None
        );

        let sidebar_blur = translucent_window_blur_rect(
            Rectangle::new((40, 40).into(), (900, 600).into()),
            true,
            true,
            false,
            Some(28),
            1.0,
        );
        assert_eq!(
            plan_background_blur_capture(false, Some(sidebar_blur), false, &damage),
            BackgroundBlurCapturePlan::None
        );

        let overlapping_damage = [Rectangle::new((120, 120).into(), (180, 180).into())];
        assert_eq!(
            plan_background_blur_capture(
                false,
                Some(sidebar_blur),
                false,
                &overlapping_damage
            ),
            BackgroundBlurCapturePlan::Region(sidebar_blur)
        );
        assert_eq!(
            plan_background_blur_capture(true, None, false, &damage),
            BackgroundBlurCapturePlan::FullScreen
        );
    }

    #[test]
    fn bottom_glass_window_recaptures_after_the_window_behind_it_closes() {
        // La Terminal queda sola y el escritorio no ha cambiado: aun así, se vuelve a capturar.
        let terminal = Rectangle::new((200, 150).into(), (1200, 800).into());
        let screen = [Rectangle::from_size((2560, 1600).into())];
        for redraw_all in [true, false] {
            assert_eq!(
                plan_background_blur_capture(false, Some(terminal), redraw_all, &screen),
                BackgroundBlurCapturePlan::Region(terminal)
            );
        }
    }

    #[test]
    fn dock_auto_hide_collapse_detection_and_outer_gap_clip_work_across_edges() {
        use malus_de_common::config::DockPosition;
        assert!(dock_is_collapsed(
            Rectangle::new((0, 0).into(), (560, 6).into()),
            1.0,
            DockPosition::Bottom
        ));
        assert!(!dock_is_collapsed(
            Rectangle::new((0, 0).into(), (560, 82).into()),
            1.0,
            DockPosition::Bottom
        ));
        assert!(dock_is_collapsed(
            Rectangle::new((0, 0).into(), (12, 1120).into()),
            2.0,
            DockPosition::Left
        ));
        assert!(!dock_is_collapsed(
            Rectangle::new((0, 0).into(), (160, 1120).into()),
            2.0,
            DockPosition::Right
        ));

        let bottom = dock_clip_rect(
            Rectangle::new((100, 900).into(), (500, 126).into()),
            46,
            1.0,
            DockPosition::Bottom,
        );
        assert_eq!(bottom.loc, (100, 946).into());
        assert_eq!(bottom.size, (500, 80).into());

        let left = dock_clip_rect(
            Rectangle::new((4, 200).into(), (126, 500).into()),
            46,
            1.0,
            DockPosition::Left,
        );
        assert_eq!(left.loc, (4, 200).into());
        assert_eq!(left.size, (80, 500).into());

        let right = dock_clip_rect(
            Rectangle::new((1790, 200).into(), (126, 500).into()),
            46,
            1.0,
            DockPosition::Right,
        );
        assert_eq!(right.loc, (1836, 200).into());
        assert_eq!(right.size, (80, 500).into());
    }

    #[test]
    fn compact_translucent_dialogs_blur_full_card_while_settings_blurs_sidebar() {
        let dialog_rect = Rectangle::new((600, 360).into(), (332, 280).into());
        assert_eq!(
            translucent_window_blur_rect(dialog_rect, false, true, false, Some(28), 1.0),
            dialog_rect
        );

        let settings_rect = Rectangle::new((200, 120).into(), (860, 620).into());
        let settings_blur =
            translucent_window_blur_rect(settings_rect, false, true, false, Some(28), 1.0);
        assert_eq!(settings_blur.loc, settings_rect.loc);
        assert_eq!(settings_blur.size, (244, 620).into());

        // Quick Look independiente (> 480 px) debe desenfocar toda la tarjeta y no solo 212 px
        let quicklook_rect = Rectangle::new((320, 180).into(), (820, 600).into());
        assert_eq!(
            translucent_window_blur_rect(quicklook_rect, false, true, true, Some(28), 1.0),
            quicklook_rect
        );
    }

    #[test]
    fn order_popups_back_to_front_places_parents_before_submenus_and_preserves_siblings() {
        // Smithay PopupManager::popups_for_surface devuelve primero los hijos más profundos y al final el padre.
        let nested = vec![("sub_sub", 2usize), ("sub", 1), ("main", 0)];
        let ordered = order_popups_back_to_front(nested, |(_, depth)| *depth);
        assert_eq!(ordered, vec![("main", 0), ("sub", 1), ("sub_sub", 2)]);

        // Dos popups hermanos en el mismo nivel conservan orden de creación (el más nuevo encima).
        let siblings = vec![("first", 0usize), ("second", 0)];
        let ordered = order_popups_back_to_front(siblings, |(_, depth)| *depth);
        assert_eq!(ordered, vec![("first", 0), ("second", 0)]);

        // Un menú principal con dos submenús hermanos: padre primero, luego submenú antiguo y encima el nuevo.
        let two_subs = vec![("sub_old", 1usize), ("sub_new", 1), ("main", 0)];
        let ordered = order_popups_back_to_front(two_subs, |(_, depth)| *depth);
        assert_eq!(ordered, vec![("main", 0), ("sub_old", 1), ("sub_new", 1)]);

        // Dos árboles hermanos con hijos anidados.
        let mixed = vec![("a_sub", 1usize), ("a", 0), ("b_sub", 1), ("b", 0)];
        let ordered = order_popups_back_to_front(mixed, |(_, depth)| *depth);
        assert_eq!(
            ordered,
            vec![("a", 0), ("b", 0), ("a_sub", 1), ("b_sub", 1)]
        );
    }

    #[test]
    fn window_popup_corner_radius_syncs_wide_modal_sheets_with_parent_window() {
        let menu = Rectangle::new((0, 0).into(), (240, 320).into());
        assert_eq!(window_popup_corner_radius(menu, Some(32), 1.0), 20.0);
        assert_eq!(window_popup_corner_radius(menu, None, 1.0), 20.0);

        let sheet = Rectangle::new((0, 0).into(), (720, 460).into());
        assert_eq!(window_popup_corner_radius(sheet, Some(32), 1.0), 32.0);
        let sheet_hidpi = Rectangle::new((0, 0).into(), (1080, 690).into());
        assert_eq!(window_popup_corner_radius(sheet_hidpi, Some(48), 1.5), 48.0);
        assert_eq!(window_popup_corner_radius(sheet, None, 1.0), 0.0);
    }

    #[test]
    fn popup_arrow_is_split_from_its_body() {
        let popup = Rectangle::new((100, 200).into(), (400, 322).into());
        let mut shape = crate::state::PopupArrowShape {
            arrow_height: 11.0,
            radius: 20.0,
            tip: Some((80.0, 28.0)),
            glass: true,
        };
        let (body, arrow) = split_popup_arrow(popup, &shape, 2.0);
        assert_eq!(body, Rectangle::new((100, 222).into(), (400, 300).into()));
        assert_eq!(arrow.strip, Rectangle::new((100, 200).into(), (400, 22).into()));
        assert!(arrow.glass && arrow.outline.is_some());
        assert_eq!(arrow.radius, 40.0);

        shape.arrow_height = 0.0;
        let (body, arrow) = split_popup_arrow(popup, &shape, 2.0);
        assert_eq!(body, popup);
        assert!(arrow.outline.is_none());
    }

    #[test]
    fn topbar_popup_radius_prefers_the_announced_one() {
        let output = Size::from((1920, 1080));
        let menu = Rectangle::new((10, 30).into(), (260, 300).into());
        // Sin aviso, el fijo de los menús de la barra.
        assert_eq!(topbar_popup_radius(menu, output, 1.0, None), 20.0);
        // Con aviso del menú de cristal: el suyo, escalado y sin pasar de medio lado.
        assert_eq!(topbar_popup_radius(menu, output, 1.0, Some(24.0)), 24.0);
        assert_eq!(topbar_popup_radius(menu, output, 2.0, Some(24.0)), 48.0);
        let short = Rectangle::new((10, 30).into(), (260, 30).into());
        assert_eq!(topbar_popup_radius(short, output, 1.0, Some(24.0)), 15.0);
    }
}
