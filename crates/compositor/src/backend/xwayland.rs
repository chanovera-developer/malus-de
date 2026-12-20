use anyhow::{Context, Result};
use smithay::{
    desktop::{Space, Window},
    reexports::{
        calloop::LoopHandle,
        wayland_server::{protocol::wl_surface::WlSurface, DisplayHandle},
    },
    utils::{Logical, Point, Rectangle, Size, SERIAL_COUNTER},
    wayland::seat::WaylandFocus,
    xwayland::{xwm::WmWindowType, X11Surface, X11Wm, XWayland, XWaylandEvent},
};
use std::process::Stdio;
use tracing::{info, warn};

use crate::state::MalusState;

pub fn start(
    loop_handle: LoopHandle<'static, MalusState>,
    display_handle: &DisplayHandle,
) -> Result<()> {
    let (xwayland, client) = XWayland::spawn(
        display_handle,
        None,
        std::iter::empty::<(String, String)>(),
        true,
        Stdio::null(),
        Stdio::null(),
        |_| {},
    )
    .context("No se pudo iniciar XWayland; las aplicaciones X11 no estarán disponibles")?;

    let event_loop_handle = loop_handle.clone();
    loop_handle
        .insert_source(xwayland, move |event, _, state| match event {
            XWaylandEvent::Ready {
                x11_socket,
                display_number,
            } => {
                let display_name = format!(":{display_number}");
                std::env::set_var("DISPLAY", &display_name);
                state.x11_display = Some(display_name.clone());
                write_runtime_display_file(&display_name);
                info!("🪟 XWayland listo en DISPLAY={display_name}");

                match X11Wm::start_wm(event_loop_handle.clone(), x11_socket, client.clone()) {
                    Ok(wm) => {
                        state.xwayland_wms.insert(wm.id(), wm);
                        import_display_environment(&display_name);
                        info!("✅ Gestor de ventanas X11 (X11Wm) iniciado correctamente");
                    }
                    Err(error) => {
                        tracing::error!("No se pudo iniciar el gestor de ventanas X11: {error}");
                    }
                }
            }
            XWaylandEvent::Error => {
                tracing::error!("XWayland terminó con un error durante el inicio");
            }
        })
        .context("No se pudo registrar XWayland en el bucle de eventos")?;

    info!("🚀 Servidor XWayland integrado iniciado");
    Ok(())
}

fn write_runtime_display_file(display_name: &str) {
    let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") else {
        return;
    };
    let final_path = std::path::PathBuf::from(&runtime_dir).join("malus-xwayland-display");
    let tmp_path = std::path::PathBuf::from(&runtime_dir).join("malus-xwayland-display.tmp");
    if let Err(err) = std::fs::write(&tmp_path, format!("{display_name}\n"))
        .and_then(|_| std::fs::rename(&tmp_path, &final_path))
    {
        warn!(
            "No se pudo escribir {} con DISPLAY={}: {}",
            final_path.display(),
            display_name,
            err
        );
    }
}

fn import_display_environment(display: &str) {
    let mut imported = false;
    match std::process::Command::new("dbus-update-activation-environment")
        .args(["--systemd", "DISPLAY"])
        .env("DISPLAY", display)
        .status()
    {
        Ok(status) if status.success() => imported = true,
        Ok(status) => {
            warn!("No se pudo propagar DISPLAY con dbus-update-activation-environment (salida {status})")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => warn!("No se pudo ejecutar dbus-update-activation-environment: {error}"),
    }

    match std::process::Command::new("systemctl")
        .args(["--user", "import-environment", "DISPLAY"])
        .env("DISPLAY", display)
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) if !imported => {
            warn!("No se pudo importar DISPLAY en systemd --user (salida {status})")
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) if !imported => {
            warn!("No se pudo ejecutar systemctl --user import-environment DISPLAY: {error}")
        }
        Err(_) => {}
    }
}

pub(crate) fn is_dialog_or_transient_props(
    is_override_redirect: bool,
    is_transient: bool,
    is_modal: bool,
    window_type: Option<WmWindowType>,
) -> bool {
    if is_override_redirect {
        return false;
    }
    is_transient
        || is_modal
        || matches!(
            window_type,
            Some(WmWindowType::Dialog | WmWindowType::Utility | WmWindowType::Splash)
        )
}

/// Modal X11 para la animación de apertura y cierre (ADR 0021): transitoria
/// (`WM_TRANSIENT_FOR`), modal (`_NET_WM_STATE_MODAL`) o de tipo diálogo. Más estricta que
/// [`is_dialog_or_transient_props`]: las paletas (`Utility`) y las pantallas de bienvenida
/// (`Splash`) no son modales.
pub(crate) fn is_modal_props(
    is_override_redirect: bool,
    is_transient: bool,
    is_modal: bool,
    window_type: Option<WmWindowType>,
) -> bool {
    !is_override_redirect
        && (is_transient || is_modal || matches!(window_type, Some(WmWindowType::Dialog)))
}

pub fn is_modal(surface: &X11Surface) -> bool {
    is_modal_props(
        surface.is_override_redirect(),
        surface.is_transient_for().is_some(),
        surface.is_popup(),
        surface.window_type(),
    )
}

pub fn is_dialog_or_transient(surface: &X11Surface) -> bool {
    is_dialog_or_transient_props(
        surface.is_override_redirect(),
        surface.is_transient_for().is_some(),
        surface.is_popup(),
        surface.window_type(),
    )
}

pub(crate) fn same_app_identity(
    group_a: Option<u32>,
    pid_a: Option<u32>,
    class_a: &str,
    group_b: Option<u32>,
    pid_b: Option<u32>,
    class_b: &str,
) -> bool {
    if let (Some(ga), Some(gb)) = (group_a.filter(|&g| g != 0), group_b.filter(|&g| g != 0)) {
        return ga == gb;
    }
    if let (Some(pa), Some(pb)) = (pid_a.filter(|&p| p != 0), pid_b.filter(|&p| p != 0)) {
        return pa == pb;
    }
    let ca = class_a.trim();
    let cb = class_b.trim();
    !ca.is_empty() && !cb.is_empty() && ca.eq_ignore_ascii_case(cb)
}

fn same_x11_app(a: &X11Surface, b: &X11Surface) -> bool {
    same_app_identity(
        a.hints().and_then(|h| h.window_group),
        a.pid(),
        &a.class(),
        b.hints().and_then(|h| h.window_group),
        b.pid(),
        &b.class(),
    )
}

fn is_direct_or_app_child_x11(
    child: &X11Surface,
    parent: &X11Surface,
    space: &Space<Window>,
) -> bool {
    if child == parent || child.is_override_redirect() || parent.is_override_redirect() {
        return false;
    }
    if child.is_transient_for() == Some(parent.window_id()) {
        return true;
    }
    if !is_dialog_or_transient(child) || is_dialog_or_transient(parent) {
        return false;
    }
    // Si `WM_TRANSIENT_FOR` apunta a otra ventana mapeada distinta (p. ej. otro diálogo o ventana
    // principal), respetar esa relación explícita; si es `None`, root o client-leader no mapeado,
    // tratar el diálogo/modal como hijo de la ventana principal de la misma aplicación.
    let transient_points_to_other_mapped = child.is_transient_for().is_some_and(|tid| {
        tid != parent.window_id()
            && space
                .elements()
                .any(|w| w.x11_surface().is_some_and(|x| x.window_id() == tid))
    });
    !transient_points_to_other_mapped && same_x11_app(child, parent)
}

pub fn find_parent_window_for_x11(state: &MalusState, child: &X11Surface) -> Option<Window> {
    if child.is_override_redirect() {
        return None;
    }
    if let Some(tid) = child.is_transient_for() {
        if let Some(parent) = state
            .space
            .elements()
            .rev()
            .find(|w| {
                w.x11_surface()
                    .is_some_and(|x| x != child && x.window_id() == tid)
            })
            .cloned()
        {
            return Some(parent);
        }
    }
    if !is_dialog_or_transient(child) {
        return None;
    }
    state
        .space
        .elements()
        .rev()
        .find(|w| {
            w.x11_surface()
                .is_some_and(|parent| is_direct_or_app_child_x11(child, parent, &state.space))
        })
        .cloned()
}

/// Devuelve todas las ventanas X11 hijas (transients o diálogos/modales de la misma app)
/// actualmente mapeadas para `parent`, preservando su orden de apilado inferior → superior.
pub fn transient_children_for_x11(state: &MalusState, parent: &X11Surface) -> Vec<Window> {
    if parent.is_override_redirect() {
        return Vec::new();
    }
    let mut active_parents = vec![parent.clone()];
    let mut children: Vec<Window> = Vec::new();
    let mut changed = true;
    while changed {
        changed = false;
        for win in state.space.elements() {
            let Some(cand) = win.x11_surface() else {
                continue;
            };
            if cand == parent
                || children
                    .iter()
                    .any(|existing| existing.x11_surface() == Some(cand))
            {
                continue;
            }
            if active_parents
                .iter()
                .any(|p| is_direct_or_app_child_x11(cand, p, &state.space))
            {
                children.push(win.clone());
                active_parents.push(cand.clone());
                changed = true;
            }
        }
    }
    children
}

pub fn sync_x11_stacking_order(state: &mut MalusState) {
    let ordered_x11: Vec<X11Surface> = state
        .space
        .elements()
        .filter_map(|w| w.x11_surface().cloned())
        .collect();
    if ordered_x11.is_empty() {
        return;
    }
    for xwm in state.xwayland_wms.values_mut() {
        let _ = xwm.update_stacking_order_downwards(ordered_x11.iter());
    }
}

/// Mantiene todos los diálogos/transients X11 de `parent` apilados por encima de él tanto en
/// `Space` como en `X11Wm`, devolviendo el diálogo superior si existe.
pub fn keep_x11_transients_above(state: &mut MalusState, parent: &Window) -> Option<Window> {
    let Some(parent_x11) = parent.x11_surface().cloned() else {
        return None;
    };
    if parent_x11.is_override_redirect() {
        return None;
    }
    let children = transient_children_for_x11(state, &parent_x11);
    for child in &children {
        state.space.raise_element(child, false);
    }
    sync_x11_stacking_order(state);
    children.last().cloned()
}

/// Si una ventana X11 adquiere propiedades de diálogo/transient después de mapearse y quedó por
/// debajo de su ventana padre, la eleva por encima del padre y sincroniza `X11Wm`.
pub fn ensure_dialog_above_parent(state: &mut MalusState, surface: &X11Surface) {
    if !is_dialog_or_transient(surface) {
        return;
    }
    let Some(dialog_win) = state
        .space
        .elements()
        .find(|w| w.x11_surface() == Some(surface))
        .cloned()
    else {
        return;
    };
    let Some(parent_win) = find_parent_window_for_x11(state, surface) else {
        return;
    };
    let dialog_pos = state.space.elements().position(|w| w == &dialog_win);
    let parent_pos = state.space.elements().position(|w| w == &parent_win);
    if let (Some(dp), Some(pp)) = (dialog_pos, parent_pos) {
        if dp < pp {
            state.space.raise_element(&dialog_win, false);
            keep_x11_transients_above(state, &dialog_win);
            let parent_focused = parent_win.wl_surface().as_deref()
                == state
                    .seat
                    .get_keyboard()
                    .and_then(|k| k.current_focus())
                    .as_ref();
            if parent_focused {
                if let Some(dialog_wl) = dialog_win.wl_surface() {
                    let dialog_wl = dialog_wl.into_owned();
                    state.set_keyboard_focus_with_sync(
                        Some(dialog_wl.clone()),
                        SERIAL_COUNTER.next_serial(),
                    );
                    state.notify_active_app(Some(&dialog_wl));
                }
            }
            state.surface_commit_counter = state.surface_commit_counter.wrapping_add(1);
        }
    }
}

pub(crate) fn center_x11_rect_over_parent(
    parent_rect: Rectangle<i32, Logical>,
    child_size: Size<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    ssd_top: i32,
) -> Point<i32, Logical> {
    let min_x = usable.loc.x;
    let max_x = (usable.loc.x + usable.size.w - child_size.w).max(min_x);
    let min_y = usable.loc.y + ssd_top;
    let max_y = (usable.loc.y + usable.size.h - child_size.h).max(min_y);
    let desired_x = parent_rect.loc.x + (parent_rect.size.w - child_size.w) / 2;
    let desired_y = parent_rect.loc.y + (parent_rect.size.h - child_size.h) / 2;
    Point::from((desired_x.clamp(min_x, max_x), desired_y.clamp(min_y, max_y)))
}

pub fn sync_surface_metadata(wl_surface: &WlSurface, surface: &X11Surface) {
    let class = surface.class();
    let instance = surface.instance();
    let app_id = if !class.trim().is_empty() {
        Some(class)
    } else if !instance.trim().is_empty() {
        Some(instance)
    } else {
        None
    };
    let raw_title = surface.title();
    let title = if !raw_title.trim().is_empty() {
        Some(raw_title)
    } else {
        None
    };
    crate::state::set_x11_surface_metadata(wl_surface, app_id, title);
}

pub fn map_window(state: &mut MalusState, surface: X11Surface) {
    let Some(wl_surface) = surface.wl_surface() else {
        return;
    };
    sync_surface_metadata(&wl_surface, &surface);

    if let Some(window_id) = state
        .minimized_windows
        .iter()
        .find(|(_, (window, _))| window.x11_surface() == Some(&surface))
        .and_then(|(surf, _)| state.window_ids.get(surf).copied())
    {
        state.restore_window_by_id(window_id);
        return;
    }
    if state
        .space
        .elements()
        .any(|window| window.x11_surface() == Some(&surface))
    {
        return;
    }

    let is_override_redirect = surface.is_override_redirect();
    let is_dialog = is_dialog_or_transient(&surface);
    let parent_window = if is_dialog {
        find_parent_window_for_x11(state, &surface)
    } else {
        None
    };

    let output = parent_window
        .as_ref()
        .and_then(|parent| state.origin_output_for_window(parent))
        .or_else(|| {
            state
                .seat
                .get_pointer()
                .map(|p| p.current_location())
                .and_then(|loc| {
                    state
                        .space
                        .outputs()
                        .find(|o| {
                            state
                                .space
                                .output_geometry(o)
                                .map(|g| g.to_f64().contains(loc))
                                .unwrap_or(false)
                        })
                        .cloned()
                })
        })
        .or_else(|| state.primary_output());
    let usable = output
        .as_ref()
        .map(|o| state.usable_zone_for_output(o))
        .unwrap_or_else(|| Rectangle::new((0, 36).into(), (1920, 1044).into()));

    let location = if !is_override_redirect {
        let ssd_top = if crate::state::x11_window_uses_ssd(&surface) {
            crate::ssd::SSD_TITLEBAR_HEIGHT
        } else {
            0
        };
        let current = surface.geometry();
        let max_bounds = crate::state::max_window_size_in_usable_zone(usable, ssd_top);
        let class = surface.class();
        let requested = if !class.is_empty() && !is_dialog {
            state.get_saved_window_size(&class)
        } else {
            None
        }
        .unwrap_or_else(|| {
            if current.size.w > 0 && current.size.h > 0 {
                current.size
            } else {
                Size::from((800, 600))
            }
        });
        let target_size = crate::state::clamp_size_to_bounds(requested, max_bounds);
        let target_loc = if let Some(parent_rect) = parent_window.as_ref().and_then(|parent| {
            let loc = state.space.element_location(parent)?;
            let size = parent
                .x11_surface()
                .map(|x| x.geometry().size)
                .unwrap_or_else(|| parent.geometry().size);
            Some(Rectangle::new(loc, size))
        }) {
            center_x11_rect_over_parent(parent_rect, target_size, usable, ssd_top)
        } else {
            let saved_pos = if !class.is_empty() && !is_dialog {
                state.get_saved_window_position(&class)
            } else {
                None
            };
            crate::state::clamped_or_centered_window_location(
                usable,
                Rectangle::from_size(target_size),
                ssd_top,
                saved_pos,
            )
        };
        let geometry = Rectangle::new(target_loc, target_size);
        if let Err(error) = surface.configure(Some(geometry)) {
            warn!("No se pudo ubicar la ventana X11: {error}");
        }
        target_loc
    } else {
        surface.geometry().loc
    };

    if let Some(ref output) = output {
        output.enter(&wl_surface);
    }
    let window = Window::new_x11_window(surface.clone());
    if is_override_redirect {
        state.space.map_element(window, location, true);
        sync_x11_stacking_order(state);
        state.surface_commit_counter = state.surface_commit_counter.wrapping_add(1);
        return;
    }

    state.space.map_element(window.clone(), location, false);
    state.ensure_window_below_topbar(&window);
    state.get_or_assign_window_id(&wl_surface);
    if state.auto_tiling_enabled {
        state.place_new_window_with_auto_tiling(&window);
    }

    // Si esta ventana principal se mapea *después* de un diálogo/transient suyo que ya estaba
    // visible (p. ej. el diálogo "Políticas de privacidad y red" de VLC al arrancar por primera vez),
    // mantener el diálogo centrado por encima de la ventana principal y conservarle el foco.
    let existing_children = transient_children_for_x11(state, &surface);
    if !existing_children.is_empty() {
        let parent_loc = state.space.element_location(&window).unwrap_or(location);
        let parent_rect = Rectangle::new(parent_loc, surface.geometry().size);
        for child in &existing_children {
            if let Some(child_x11) = child.x11_surface() {
                let child_size = child_x11.geometry().size;
                if child_size.w > 0 && child_size.h > 0 {
                    let child_ssd_top = if crate::state::x11_window_uses_ssd(child_x11) {
                        crate::ssd::SSD_TITLEBAR_HEIGHT
                    } else {
                        0
                    };
                    let centered_loc = center_x11_rect_over_parent(
                        parent_rect,
                        child_size,
                        usable,
                        child_ssd_top,
                    );
                    let _ = child_x11.configure(Some(Rectangle::new(centered_loc, child_size)));
                    state.space.map_element(child.clone(), centered_loc, false);
                }
            }
            state.space.raise_element(child, false);
        }
        sync_x11_stacking_order(state);
        if let Some(top_child_wl) = existing_children
            .last()
            .and_then(|child| child.wl_surface().map(|s| s.into_owned()))
        {
            state.set_keyboard_focus_with_sync(
                Some(top_child_wl.clone()),
                SERIAL_COUNTER.next_serial(),
            );
            state.notify_active_app(Some(&top_child_wl));
        }
        state.notify_running_apps();
    } else {
        window.set_activated(true);
        state.space.raise_element(&window, true);
        sync_x11_stacking_order(state);
        state.set_keyboard_focus_with_sync(Some(wl_surface.clone()), SERIAL_COUNTER.next_serial());
        state.notify_running_apps();
        state.notify_active_app(Some(&wl_surface));
    }
    state.surface_commit_counter = state.surface_commit_counter.wrapping_add(1);
    info!(
        "🪟 Ventana X11 mapeada: title='{}', class='{}', ssd={}, dialog={}, transient_for={:?}, preserved_children={}",
        surface.title(),
        surface.class(),
        crate::state::x11_window_uses_ssd(&surface),
        is_dialog,
        surface.is_transient_for(),
        existing_children.len()
    );
}

pub fn unmap_window(state: &mut MalusState, surface: &X11Surface) {
    let window = state
        .space
        .elements()
        .find(|window| window.x11_surface() == Some(surface))
        .cloned()
        .or_else(|| {
            state
                .minimized_windows
                .values()
                .find(|(window, _)| window.x11_surface() == Some(surface))
                .map(|(window, _)| window.clone())
        });

    let wl_surface = surface
        .wl_surface()
        .or_else(|| window.as_ref().and_then(|w| w.wl_surface().map(|s| s.into_owned())));
    let is_override_redirect = surface.is_override_redirect();

    let was_mapped = window.is_some();
    let was_focused = wl_surface.as_ref().is_some_and(|s| {
        state
            .seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .as_ref()
            == Some(s)
    });

    if !is_override_redirect {
        if let (Some(win), Some(surf)) = (window.as_ref(), wl_surface.as_ref()) {
            state.enqueue_black_hole_for_closing_window(
                win,
                surf,
                surface.is_fullscreen(),
                was_focused,
            );
        }
    }

    if let Some(window) = window {
        state.space.unmap_elem(&window);
    }

    if let Some(wl_surface) = wl_surface {
        if !is_override_redirect
            && !surface.is_maximized()
            && !surface.is_fullscreen()
            && !is_dialog_or_transient(surface)
        {
            let class = surface.class();
            let geo = surface.geometry();
            if !class.is_empty() && geo.size.w >= 200 && geo.size.h >= 200 {
                state.save_app_window_geometry(&class, geo.size, Some(geo.loc));
            }
        }
        state.cached_close_snapshots.remove(&wl_surface);
        state.close_button_hints.remove(&wl_surface);
        state.minimized_windows.remove(&wl_surface);
        state.minimized_window_workspaces.remove(&wl_surface);
        state.window_restore_geometries.remove(&wl_surface);
        state.initially_placed_windows.remove(&wl_surface);
        state.clamped_oversized_windows.remove(&wl_surface);
        if let Some(window_id) = state.window_ids.remove(&wl_surface) {
            state.dock_slots.remove(&window_id);
            state.remove_minimized_thumbnail(window_id);
            state
                .active_animations
                .retain(|animation| animation.surface != wl_surface);
        }
    }
    state.space.refresh();
    state.surface_commit_counter = state.surface_commit_counter.wrapping_add(1);
    if is_override_redirect {
        return;
    }

    if was_focused {
        let next_focus = state
            .space
            .elements()
            .rev()
            .find(|w| !w.x11_surface().is_some_and(|x| x.is_override_redirect()))
            .and_then(|w| w.wl_surface().map(|s| s.into_owned()));
        state.set_keyboard_focus_with_sync(next_focus.clone(), SERIAL_COUNTER.next_serial());
        state.notify_active_app(next_focus.as_ref());
    }
    if state.auto_tiling_enabled {
        state.relayout_auto_tiling();
    }
    state.notify_running_apps();
    if was_mapped {
        info!("🗑️ Ventana X11 desmapeada: '{}'", surface.title());
    }
}

pub fn update_window_location(
    state: &mut MalusState,
    surface: &X11Surface,
    location: Point<i32, Logical>,
) {
    let Some(window) = state
        .space
        .elements()
        .find(|window| window.x11_surface() == Some(surface))
        .cloned()
    else {
        return;
    };
    state
        .space
        .map_element(window.clone(), location, surface.is_override_redirect());
    if !surface.is_override_redirect() {
        state.ensure_window_below_topbar(&window);
    }
    state.surface_commit_counter = state.surface_commit_counter.wrapping_add(1);
}

pub fn set_window_state(state: &mut MalusState, surface: &X11Surface, fullscreen: bool) {
    let Some(wl_surface) = surface.wl_surface() else {
        return;
    };
    let window = state.window_for_surface(&wl_surface);
    if let Some(window) = &window {
        if !surface.is_maximized() && !surface.is_fullscreen() {
            let location = state
                .space
                .element_location(window)
                .unwrap_or_else(|| surface.geometry().loc);
            state
                .window_restore_geometries
                .entry(wl_surface.clone())
                .or_insert((location, surface.geometry().size));
        }
    }

    let Some(output) = window
        .as_ref()
        .and_then(|window| state.origin_output_for_window(window))
        .or_else(|| state.primary_output())
    else {
        return;
    };
    let geometry = if fullscreen {
        state.space.output_geometry(&output)
    } else {
        let usable = state.usable_zone_for_output(&output);
        let ssd_top = if crate::state::x11_window_uses_ssd(surface) {
            crate::ssd::SSD_TITLEBAR_HEIGHT
        } else {
            0
        };
        Some(Rectangle::new(
            Point::from((usable.loc.x, usable.loc.y + ssd_top)),
            smithay::utils::Size::from((usable.size.w, (usable.size.h - ssd_top).max(100))),
        ))
    };
    let Some(geometry) = geometry else {
        return;
    };

    if let Err(error) = surface.configure(Some(geometry)) {
        warn!("No se pudo actualizar el estado de la ventana X11: {error}");
    } else {
        update_window_location(state, surface, geometry.loc);
    }
    if let Err(error) = surface.set_maximized(!fullscreen) {
        warn!("No se pudo cambiar el estado maximizado de la ventana X11: {error}");
    }
    if let Err(error) = surface.set_fullscreen(fullscreen) {
        warn!("No se pudo cambiar el estado de pantalla completa de la ventana X11: {error}");
    }
}

pub fn restore_window_state(state: &mut MalusState, surface: &X11Surface) {
    let Some(wl_surface) = surface.wl_surface() else {
        return;
    };
    if let Some((location, size)) = state.window_restore_geometries.remove(&wl_surface) {
        let geometry = Rectangle::new(location, size);
        if let Err(error) = surface.configure(Some(geometry)) {
            warn!("No se pudo restaurar la geometría de la ventana X11: {error}");
        } else {
            update_window_location(state, surface, geometry.loc);
        }
    }
    if let Err(error) = surface.set_maximized(false) {
        warn!("No se pudo restaurar la ventana X11: {error}");
    }
    if let Err(error) = surface.set_fullscreen(false) {
        warn!("No se pudo salir de pantalla completa en la ventana X11: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_dialog_and_modal_classification() {
        assert!(is_dialog_or_transient_props(
            false,
            false,
            false,
            Some(WmWindowType::Dialog)
        ));
        assert!(is_dialog_or_transient_props(false, true, false, Some(WmWindowType::Normal)));
        assert!(is_dialog_or_transient_props(false, false, true, None));
        assert!(!is_dialog_or_transient_props(
            false,
            false,
            false,
            Some(WmWindowType::Normal)
        ));
        assert!(!is_dialog_or_transient_props(
            true,
            true,
            true,
            Some(WmWindowType::Dialog)
        ));
    }

    #[test]
    fn x11_modal_classification_is_stricter_than_dialog() {
        assert!(is_modal_props(false, true, false, None));
        assert!(is_modal_props(false, false, true, None));
        assert!(is_modal_props(false, false, false, Some(WmWindowType::Dialog)));
        // Paletas y pantallas de bienvenida: diálogos para el botón de cerrar, no modales.
        assert!(!is_modal_props(false, false, false, Some(WmWindowType::Utility)));
        assert!(!is_modal_props(false, false, false, Some(WmWindowType::Splash)));
        assert!(!is_modal_props(false, false, false, Some(WmWindowType::Normal)));
        assert!(!is_modal_props(false, false, false, None));
        // Menús y tooltips (override-redirect) nunca.
        assert!(!is_modal_props(true, true, true, Some(WmWindowType::Dialog)));
    }

    #[test]
    fn x11_same_app_identity_prefers_group_then_pid_then_class() {
        assert!(same_app_identity(Some(100), Some(1), "a", Some(100), Some(2), "b"));
        assert!(!same_app_identity(Some(100), Some(1), "vlc", Some(200), Some(1), "vlc"));
        assert!(same_app_identity(None, Some(4242), "vlc", None, Some(4242), "VLC"));
        assert!(!same_app_identity(None, Some(4242), "vlc", None, Some(9999), "vlc"));
        assert!(same_app_identity(None, None, "vlc", None, None, "VLC"));
        assert!(!same_app_identity(None, None, "", None, None, ""));
    }

    #[test]
    fn center_x11_dialog_over_parent_clamps_below_topbar() {
        let usable = Rectangle::new(Point::from((0, 36)), Size::from((1920, 1044)));
        let parent = Rectangle::new(Point::from((400, 200)), Size::from((1000, 700)));
        let child = Size::from((460, 300));
        let loc = center_x11_rect_over_parent(parent, child, usable, 34);
        assert_eq!(loc, Point::from((670, 400)));

        // Si el padre está pegado al borde superior, el diálogo respeta usable.y + ssd_top.
        let top_parent = Rectangle::new(Point::from((10, 40)), Size::from((500, 200)));
        let tall_child = Size::from((400, 300));
        let clamped = center_x11_rect_over_parent(top_parent, tall_child, usable, 34);
        assert_eq!(clamped.y, 70);
        assert!(clamped.x >= usable.loc.x);
    }
}
