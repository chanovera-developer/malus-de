//! Animación de zoom de Quick Look al estilo macOS: la vista previa se amplía desde el icono del
//! archivo al abrirse y se encoge de vuelta hacia él al cerrarse.
//!
//! El zoom lo dibuja el compositor (escala la ventana completa junto con su desenfoque, su
//! sombra y sus esquinas). Los clientes solo le dicen dónde está el icono, en coordenadas de su
//! propia superficie, mediante `IpcMessage::QuickLookZoom`.

use malus_de_common::ipc::{IpcClient, IpcMessage, QuickLookZoomPhase, QuickLookZoomSource, QuickLookZoomSpace};
use gtk4::prelude::*;

/// Duración del zoom de apertura que dibuja el compositor (ms).
pub const QUICKLOOK_ZOOM_OPEN_MS: u64 = 300;
/// Duración del zoom de cierre que dibuja el compositor (ms).
pub const QUICKLOOK_ZOOM_CLOSE_MS: u64 = 240;

/// Lado mínimo (px lógicos) para considerar una imagen como el icono del elemento.
const MIN_ICON_SIDE: f32 = 12.0;

/// Calcula el rectángulo del icono de `widget` (la imagen más grande que contiene o, si no hay
/// ninguna, el propio widget) en coordenadas de la superficie Wayland de su ventana.
pub fn source_rect_for_widget(widget: &gtk4::Widget) -> Option<(f64, f64, f64, f64)> {
    if !widget.is_mapped() {
        return None;
    }
    let native = widget.native()?;
    let native_widget = native.clone().upcast::<gtk4::Widget>();
    let target = largest_image_descendant(widget).unwrap_or_else(|| widget.clone());
    let bounds = target.compute_bounds(&native_widget)?;
    if bounds.width() < 1.0 || bounds.height() < 1.0 {
        return None;
    }
    // Un icono desplazado fuera de la zona visible de su lista no sirve de origen.
    let center = gtk4::graphene::Point::new(
        bounds.x() + bounds.width() / 2.0,
        bounds.y() + bounds.height() / 2.0,
    );
    let mut ancestor = target.parent();
    while let Some(a) = ancestor {
        if a.is::<gtk4::ScrolledWindow>() {
            let visible = a.compute_bounds(&native_widget)?;
            if !visible.contains_point(&center) {
                return None;
            }
        }
        ancestor = a.parent();
    }
    let (sx, sy) = native.surface_transform();
    Some((
        bounds.x() as f64 + sx,
        bounds.y() as f64 + sy,
        bounds.width() as f64,
        bounds.height() as f64,
    ))
}

fn largest_image_descendant(root: &gtk4::Widget) -> Option<gtk4::Widget> {
    let mut best: Option<(f32, gtk4::Widget)> = None;
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        if !w.is_visible() {
            continue;
        }
        let is_image = w.is::<gtk4::Image>() || w.is::<gtk4::Picture>();
        if is_image {
            if let Some(b) = w.compute_bounds(root) {
                let (bw, bh) = (b.width(), b.height());
                if bw >= MIN_ICON_SIDE && bh >= MIN_ICON_SIDE {
                    let area = bw * bh;
                    if best.as_ref().is_none_or(|(a, _)| area > *a) {
                        best = Some((area, w.clone()));
                    }
                }
            }
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    best.map(|(_, w)| w)
}

fn make_source(space: QuickLookZoomSpace, rect: (f64, f64, f64, f64)) -> QuickLookZoomSource {
    QuickLookZoomSource {
        space,
        x: rect.0,
        y: rect.1,
        width: rect.2,
        height: rect.3,
    }
}

/// Anuncia al compositor que la próxima ventana de Quick Look del proceso `pid` debe ampliarse
/// desde `rect`. Devuelve `true` si el compositor recibió el aviso (y animará la apertura).
pub fn notify_open(pid: u32, space: QuickLookZoomSpace, rect: Option<(f64, f64, f64, f64)>) -> bool {
    IpcClient::send_command(IpcMessage::QuickLookZoom {
        phase: QuickLookZoomPhase::Open,
        pid,
        source: rect.map(|r| make_source(space, r)),
        use_origin: false,
    })
    .is_ok()
}

/// Pide al compositor que encoja la ventana de Quick Look de este proceso hacia `rect` (o, si
/// falta y `use_origin` es verdadero, hacia el icono desde el que se abrió). Devuelve `true` si
/// el compositor recibió el aviso: el cliente debe esperar `QUICKLOOK_ZOOM_CLOSE_MS` antes de
/// destruir la ventana.
pub fn notify_close(
    space: QuickLookZoomSpace,
    rect: Option<(f64, f64, f64, f64)>,
    use_origin: bool,
) -> bool {
    IpcClient::send_command(IpcMessage::QuickLookZoom {
        phase: QuickLookZoomPhase::Close,
        pid: std::process::id(),
        source: rect.map(|r| make_source(space, r)),
        use_origin,
    })
    .is_ok()
}
