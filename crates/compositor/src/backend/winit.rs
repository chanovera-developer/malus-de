use anyhow::{Context, Result};
use malus_de_common::ipc::IpcMessage;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::{
    ResizeEdge, State as XdgState,
};
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, ButtonState, Event, InputEvent, KeyboardKeyEvent,
            PointerAxisEvent, PointerButtonEvent,
        },
        renderer::{
            element::{
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
                Element, Kind,
            },
            gles::GlesRenderer,
            utils::draw_render_elements,
            Color32F, Frame, ImportDma, Renderer, Texture,
        },
        winit::{self, WinitEvent},
    },
    input::pointer::{AxisFrame, ButtonEvent, MotionEvent},
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        wayland_server::{protocol::wl_surface::WlSurface, Display, ListeningSocket},
        winit::platform::pump_events::PumpStatus,
    },
    utils::{Logical, Physical, Point, Rectangle, Scale, Transform, SERIAL_COUNTER},
    wayland::{
        compositor::{with_surface_tree_downward, SurfaceAttributes, TraversalAction},
        seat::WaylandFocus,
        shell::wlr_layer::Layer,
    },
};
use std::{sync::Arc, time::Instant};
use tracing::{info, warn};

use crate::state::MalusState;

pub fn send_frames_surface_tree(surface: &WlSurface, time: u32) {
    with_surface_tree_downward(
        surface,
        (),
        |_, _, &()| TraversalAction::DoChildren(()),
        |_surf, states, &()| {
            for callback in states
                .cached_state
                .get::<SurfaceAttributes>()
                .current()
                .frame_callbacks
                .drain(..)
            {
                callback.done(time);
            }
        },
        |_, _, &()| true,
    );
}

fn find_background_layer_under(
    state: &MalusState,
    output: &Output,
    point: Point<f64, Logical>,
) -> Option<(WlSurface, Point<f64, Logical>, String, bool)> {
    let layer_map = smithay::desktop::layer_map_for_output(output);
    let layer = layer_map
        .layer_under(Layer::Bottom, point)
        .or_else(|| layer_map.layer_under(Layer::Background, point))?;
    let geometry = layer_map.layer_geometry(layer)?;
    let local_point = point - geometry.loc.to_f64();
    let hit = if !state.active_popups.is_empty() {
        layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::POPUP)
    } else {
        None
    };
    let (surface, sub_location) = hit.or_else(|| {
        layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::TOPLEVEL)
    })?;

    Some((
        surface,
        (geometry.loc + sub_location).to_f64(),
        layer.namespace().to_string(),
        layer.can_receive_keyboard_focus(),
    ))
}

fn find_layer_popup_under(
    state: &MalusState,
    output: &smithay::output::Output,
    point: Point<f64, Logical>,
) -> Option<(
    smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    Point<f64, Logical>,
    String,
)> {
    if state.active_popups.is_empty() {
        return None;
    }
    let layer_map = smithay::desktop::layer_map_for_output(output);
    for layer in layer_map.layers() {
        if let Some(geo) = layer_map.layer_geometry(layer) {
            let local_point = point - geo.loc.to_f64();
            if let Some((surf, sub_loc)) =
                layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::POPUP)
            {
                return Some((
                    surf,
                    (geo.loc + sub_loc).to_f64(),
                    layer.namespace().to_string(),
                ));
            }
        }
    }
    None
}

pub fn run_winit() -> Result<()> {
    info!("Inicializando Display Wayland de Malus DE...");
    let mut display: Display<MalusState> =
        Display::new().context("Error al crear Display Wayland")?;
    let mut state = MalusState::new(&display);
    state.reload_keyboard_prefs();

    let input_cfg = malus_de_common::config::InputConfig::load();
    let xkb_cfg = smithay::input::keyboard::XkbConfig {
        rules: "",
        model: &input_cfg.keyboard_model,
        layout: &input_cfg.keyboard_layout,
        variant: &input_cfg.keyboard_variant,
        options: input_cfg.keyboard_options.clone(),
    };
    let repeat_delay = input_cfg.keyboard_repeat_delay_ms.clamp(150, 1500);
    let repeat_rate = input_cfg.keyboard_repeat_rate.clamp(0, 100);
    let keyboard = match state.seat.add_keyboard(xkb_cfg, repeat_delay, repeat_rate) {
        Ok(kb) => {
            info!(
                "⌨️ Teclado XKB inicializado (winit): layout='{}' ({}), variant='{}', repeat={}ms/{}Hz",
                input_cfg.keyboard_layout,
                input_cfg.layout_display_name(),
                input_cfg.keyboard_variant,
                repeat_delay,
                repeat_rate
            );
            kb
        }
        Err(e) => {
            warn!(
                "⚠️ Falló carga de XKB layout '{}': {:?}. Usando fallback US.",
                input_cfg.keyboard_layout, e
            );
            state
                .seat
                .add_keyboard(Default::default(), repeat_delay, repeat_rate)
                .map_err(|e| anyhow::anyhow!("Error al inicializar teclado: {e:?}"))?
        }
    };
    let pointer = state.seat.add_pointer();

    // Crear socket de escucha de clientes Wayland (wayland-1 .. 32)
    let listener = ListeningSocket::bind_auto("wayland", 1..33)
        .map_err(|e| anyhow::anyhow!("Error al bindear socket de Wayland: {e:?}"))?;
    let socket_name = listener
        .socket_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    info!(
        "Socket Wayland escuchando activamente en: WAYLAND_DISPLAY={}",
        socket_name
    );
    std::env::set_var("WAYLAND_DISPLAY", &socket_name);
    state.socket_name = socket_name.clone();
    let _clipboard_manager = if state.greeter_mode {
        None
    } else {
        crate::state::spawn_session_start_thread(socket_name.clone(), false);
        crate::start_clipboard_manager(&socket_name)
    };
    let greeter_supervisor = crate::greeter_command()
        .map(|cmd| crate::GreeterSupervisor::start(&socket_name, cmd));

    // Inicializar backend gráfico de Winit en ventana anidada
    let (mut backend, mut winit_event_loop) = winit::init::<GlesRenderer>()
        .map_err(|e| anyhow::anyhow!("Error al inicializar WinitGraphicsBackend: {e:?}"))?;

    let dmabuf_formats = backend.renderer().dmabuf_formats();
    if dmabuf_formats.iter().next().is_some() {
        let global = state
            .dmabuf_state
            .create_global::<MalusState>(&state.display_handle, dmabuf_formats);
        state.dmabuf_global = Some(global);
    }

    let mode = Mode {
        size: backend.window_size(),
        refresh: 60_000,
    };

    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Malus".to_string(),
            model: "Virtual Display (Nested)".to_string(),
        },
    );
    let _global = output.create_global::<MalusState>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    state.space.map_output(&output, (0, 0));

    let mut xwayland_loop: Option<smithay::reexports::calloop::EventLoop<MalusState>> =
        if state.greeter_mode {
            None
        } else {
            match smithay::reexports::calloop::EventLoop::try_new() {
                Ok(el) => {
                    if let Err(err) =
                        crate::backend::xwayland::start(el.handle(), &state.display_handle)
                    {
                        warn!("⚠️ XWayland no disponible en backend Winit: {err:#}");
                        None
                    } else {
                        Some(el)
                    }
                }
                Err(err) => {
                    warn!("⚠️ No se pudo crear EventLoop para XWayland en Winit: {err}");
                    None
                }
            }
        };
    // Contextos de seguridad de Flatpak con el bucle que ya se despacha en cada vuelta
    // (ADR 0024, A2). En el greeter no hay bucle ni apps aisladas.
    if let Some(ref el) = xwayland_loop {
        state.enable_security_context(el.handle());
        state.enable_idle_notify(el.handle());
    }

    info!("============================================================");
    info!("✨ MALUS DE: Compositor Wayland Smithay (Modo Anidado Activo)");
    info!("   Socket activo: WAYLAND_DISPLAY={}", socket_name);
    info!("   Prueba lanzar una app cliente en otra terminal:");
    info!(
        "   WAYLAND_DISPLAY={} GDK_BACKEND=wayland gnome-calculator",
        socket_name
    );
    info!("============================================================");

    // Color acrílico oscuro de Malus DE (#18181b = rgba(24, 24, 27, 1.0))
    let dark_acrylic = Color32F::new(0.094, 0.094, 0.106, 1.0);
    let start_time = Instant::now();
    let mut current_displays_cfg = malus_de_common::config::DisplaysConfig::load();
    let mut squircle_corner_cache: std::collections::HashMap<
        i32,
        [smithay::backend::renderer::gles::GlesTexture; 4],
    > = std::collections::HashMap::new();
    let mut blur_pipeline: Option<crate::blur::GaussianBlur> = None;
    let mut blur_init_attempted = false;
    let mut cc_text_shader: Option<crate::cc_glass::VibrantTextShader> = None;
    let mut window_squircle_shader: Option<crate::window_corners::WindowSquircleShader> = None;
    let mut window_squircle_init_attempted = false;
    let mut shadow_pipeline: Option<crate::shadow::WindowShadowPipeline> = None;
    let mut shadow_init_attempted = false;
    let mut black_hole_pipeline: Option<crate::black_hole::BlackHolePipeline> = None;
    let mut black_hole_init_attempted = false;
    let mut active_black_holes: Vec<crate::black_hole::ActiveBlackHoleClose> = Vec::new();
    let mut genie_pipeline: Option<crate::magic_lamp::GeniePipeline> = None;
    let mut genie_init_attempted = false;
    let mut genie_snapshots: std::collections::HashMap<
        u64,
        crate::capture::CapturedWindowOffscreen,
    > = std::collections::HashMap::new();
    let mut theme_transition_pipeline: Option<crate::theme_transition::ThemeTransitionPipeline> =
        None;
    let mut theme_transition_init_attempted = false;
    let mut workspace_transition_pipeline: Option<
        crate::workspace_transition::WorkspaceTransitionPipeline,
    > = None;
    let mut workspace_transition_init_attempted = false;
    let mut wallpaper_gpu = crate::wallpaper::CompositorWallpaper::new();

    while state.is_running {
        if greeter_supervisor
            .as_ref()
            .is_some_and(|sup| sup.should_exit.load(std::sync::atomic::Ordering::SeqCst))
        {
            info!("🔐 [Winit] Greeter finalizó; cerrando compositor anidado...");
            state.is_running = false;
            break;
        }
        let frame_start = Instant::now();
        state.check_session_lock_liveness();
        state.resume_timed_out_dock_animations(frame_start);
        state.tick_snap_layouts(frame_start);
        state.tick_media_keys(frame_start);
        state.tick_app_switcher(frame_start);
        let _ = state.tick_show_desktop(frame_start);
        let _ = state.tick_stage(frame_start);
        let _ = state.tick_jelly(frame_start);
        let _ = state.tick_gallery_windows(frame_start);
        state.tick_snap_refit(frame_start);
        let _ = state.snap_layouts.take_closed_dirty();
        let _ = state.media_keys.take_closed_dirty();
        let _ = state.take_app_switcher_dirty();

        let status = winit_event_loop.dispatch_new_events(|event| match event {
            WinitEvent::CloseRequested => {
                info!("Cierre de ventana anidada solicitado por el usuario.");
                state.is_running = false;
            }
            WinitEvent::Resized { size, .. } => {
                output.change_current_state(
                    Some(Mode { size, refresh: 60_000 }),
                    None,
                    None,
                    None,
                );
            }
            WinitEvent::Input(event) => {
                state.note_user_activity();
                match event {
                InputEvent::Keyboard { event } => {
                    let pressed = event.state() == smithay::backend::input::KeyState::Pressed;
                    if state.access_keys.is_active() {
                        state.access_key(event.key_code().raw(), pressed);
                        return;
                    }
                    crate::shortcuts::dispatch_keyboard_input(
                        &mut state,
                        &keyboard,
                        event.key_code(),
                        event.state(),
                        SERIAL_COUNTER.next_serial(),
                        event.time_msec(),
                        |_vt| {},
                        |_reason| {},
                    );
                }
                InputEvent::PointerMotionAbsolute { event } => {
                    let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                    let point = event.position_transformed(output_geo.size);
                    let Some(motion) = state.absolute_motion(&pointer, point, event.time()) else { return };
                    state.last_pointer_location = Some(point);
                    let serial = SERIAL_COUNTER.next_serial();
                    state.canopy.update_dock_drag_location(point);

                    if state.canopy.is_open() {
                        state.canopy.update_pointer_motion(output_geo, point);
                    }
                    state.update_canopy_drag_dock_hover(point);
                    let _ = state.handle_app_switcher_pointer_motion(point);

                    if state.handle_screenshot_pointer_motion(point)
                        || state.handle_expose_pointer_motion(point)
                        || state.handle_stage_motion(point)
                    {
                        let serial = SERIAL_COUNTER.next_serial();
                        pointer.motion(
                            &mut state,
                            None,
                            &MotionEvent {
                                location: point,
                                serial,
                                time: event.time_msec(),
                            },
                        );
                        pointer.frame(&mut state);
                        return;
                    }

                    let has_fullscreen = state.has_fullscreen_window_on_output(&output);
                    let layer_target = {
                        let layer_map = smithay::desktop::layer_map_for_output(&output);
                        let under_layer = layer_map.layer_under(Layer::Overlay, point)
                            .or_else(|| {
                                if !has_fullscreen {
                                    layer_map.layer_under(Layer::Top, point)
                                } else {
                                    None
                                }
                            });

                        // Los menús de las ventanas van por delante del Dock.
                        let under_layer = under_layer.filter(|layer| {
                            !crate::state::is_dock_namespace(layer.namespace()) || state.popup_under(point).is_none()
                        });
                        under_layer.and_then(|layer| {
                            layer_map.layer_geometry(layer).and_then(|geo| {
                                let local_point = point - geo.loc.to_f64();
                                let hit = if !state.active_popups.is_empty() {
                                    layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::POPUP)
                                } else {
                                    None
                                };
                                let hit = hit.or_else(|| {
                                    if crate::state::is_top_bar_namespace(&layer.namespace())
                                        && local_point.y >= (geo.size.h as f64).max(36.0)
                                    {
                                        None
                                    } else {
                                        layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::TOPLEVEL)
                                    }
                                });

                                hit.map(|(surf, sub_loc)| (surf, (geo.loc + sub_loc).to_f64()))
                            })
                        })
                    };

                    let under_target = if state.is_session_locked() {
                        if let Some(ls) = state.authorized_ext_lock_surface_for_output(&output.name()) {
                            Some((ls.wl_surface().clone(), Point::from((0.0, 0.0))))
                        } else {
                            let layer_map = smithay::desktop::layer_map_for_output(&output);
                            let res = layer_map
                                .layers()
                                .rev()
                                .find(|l| l.namespace() == "malus-lock")
                                .and_then(|layer| {
                                    layer_map.layer_geometry(layer).and_then(|geo| {
                                        let local_point = point - geo.loc.to_f64();
                                        layer
                                            .surface_under(
                                                local_point,
                                                smithay::desktop::WindowSurfaceType::TOPLEVEL
                                                    | smithay::desktop::WindowSurfaceType::SUBSURFACE,
                                            )
                                            .map(|(surf, sub_loc)| (surf, (geo.loc + sub_loc).to_f64()))
                                    })
                                });
                            res
                        }
                    } else if let Some((surf, focus_loc, _ns)) = find_layer_popup_under(&state, &output, point) {
                        Some((surf, focus_loc))
                    } else if let Some((surf, focus_loc)) = layer_target {
                        Some((surf, focus_loc))
                    } else if let Some((_, loc, surf, sub_loc)) = state.popup_under(point) {
                        Some((surf, (loc + sub_loc).to_f64()))
                    } else if state.window_resize_edge_under(point)
                    .is_some()
                    {
                        None
                    } else if state.ssd_titlebar_under(point).is_some() {
                        None
                    } else if let Some((window, loc)) = state.window_under(point) {
                        let local_point = point - loc.to_f64();
                        window
                            .surface_under(
                                local_point,
                                smithay::desktop::WindowSurfaceType::TOPLEVEL
                                    | smithay::desktop::WindowSurfaceType::SUBSURFACE,
                            )
                            .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()))
                    } else if let Some((surf, focus_loc, _, _)) =
                        find_background_layer_under(&state, &output, point)
                    {
                        Some((surf, focus_loc))
                    } else {
                        None
                    };

                    pointer.motion(
                        &mut state,
                        under_target.clone(),
                        &MotionEvent {
                            location: point,
                            serial,
                            time: event.time_msec(),
                        },
                    );
                    if !state.is_session_locked() {
                        pointer.relative_motion(&mut state, under_target, &motion);
                    }
                    state.pointer_focus_changed();
                    pointer.frame(&mut state);
                    state.update_ssd_hover(point);
                }
                InputEvent::PointerButton { event } => {
                    let is_pressed = event.state() == ButtonState::Pressed;
                    let point = pointer.current_location();
                    state.last_pointer_location = Some(point);
                    if state.hold_desktop_button(
                        point,
                        event.button_code(),
                        is_pressed,
                        event.time_msec(),
                    ) {
                        return;
                    }
                    if state.handle_expose_pointer_button(point, event.button_code(), is_pressed) {
                        return;
                    }
                    if !is_pressed && state.handle_stage_button(point, event.button_code(), false) {
                        return;
                    }

                    let has_fullscreen = state.has_fullscreen_window_on_output(&output);
                    let layer_target = {
                        let layer_map = smithay::desktop::layer_map_for_output(&output);
                        let under_layer = layer_map.layer_under(Layer::Overlay, point)
                            .or_else(|| {
                                if !has_fullscreen {
                                    layer_map.layer_under(Layer::Top, point)
                                } else {
                                    None
                                }
                            });

                        // Los menús de las ventanas van por delante del Dock.
                        let under_layer = under_layer.filter(|layer| {
                            !crate::state::is_dock_namespace(layer.namespace()) || state.popup_under(point).is_none()
                        });
                        under_layer.and_then(|layer| {
                            layer_map.layer_geometry(layer).and_then(|geo| {
                                let local_point = point - geo.loc.to_f64();
                                let hit = if !state.active_popups.is_empty() {
                                    layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::POPUP)
                                } else {
                                    None
                                };
                                let hit = hit.or_else(|| {
                                    if crate::state::is_top_bar_namespace(&layer.namespace())
                                        && local_point.y >= (geo.size.h as f64).max(36.0)
                                    {
                                        None
                                    } else {
                                        layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::TOPLEVEL)
                                    }
                                });

                                hit.map(|(surf, sub_loc)| {
                                    (
                                        surf.clone(),
                                        (geo.loc + sub_loc).to_f64(),
                                        layer.namespace().to_string(),
                                        layer.can_receive_keyboard_focus(),
                                    )
                                })
                            })
                        })
                    };

                    let (under_target, layer_info, regular_win, is_popup) = if state.is_session_locked() {
                        if let Some(ls) = state.authorized_ext_lock_surface_for_output(&output.name()) {
                            let surf = ls.wl_surface().clone();
                            (
                                Some((surf.clone(), Point::from((0.0, 0.0)))),
                                Some((surf, "ext-session-lock".to_string(), true)),
                                None,
                                false,
                            )
                        } else {
                            let layer_map = smithay::desktop::layer_map_for_output(&output);
                            let hit = layer_map
                                .layers()
                                .rev()
                                .find(|l| l.namespace() == "malus-lock")
                                .and_then(|layer| {
                                    layer_map.layer_geometry(layer).and_then(|geo| {
                                        let local_point = point - geo.loc.to_f64();
                                        layer
                                            .surface_under(
                                                local_point,
                                                smithay::desktop::WindowSurfaceType::TOPLEVEL
                                                    | smithay::desktop::WindowSurfaceType::SUBSURFACE,
                                            )
                                            .map(|(surf, sub_loc)| {
                                                (
                                                    surf.clone(),
                                                    (geo.loc + sub_loc).to_f64(),
                                                    layer.namespace().to_string(),
                                                    layer.can_receive_keyboard_focus(),
                                                )
                                            })
                                    })
                                });
                            if let Some((surf, focus_loc, ns, can_kb)) = hit {
                                (Some((surf.clone(), focus_loc)), Some((surf, ns, can_kb)), None, false)
                            } else {
                                (None, None, None, false)
                            }
                        }
                    } else if let Some((surf, focus_loc, _ns)) = find_layer_popup_under(&state, &output, point) {
                        (Some((surf, focus_loc)), None, None, true)
                    } else if let Some((surf, focus_loc, ns, can_kb)) = layer_target {
                        (Some((surf.clone(), focus_loc)), Some((surf, ns, can_kb)), None, false)
                    } else if let Some((_window, loc, surf, sub_loc)) = state.popup_under(point) {
                        (
                            Some((surf, (loc + sub_loc).to_f64())),
                            None,
                            None,
                            true,
                        )
                    } else if let Some((win, _edge, loc)) =
                        state.window_resize_edge_under(point)
                    {
                        (None, None, Some((win, loc)), false)
                    } else if let Some((win, loc, _, _, _, _)) = state.ssd_titlebar_under(point) {
                        (None, None, Some((win, loc)), false)
                    } else if let Some((window, loc)) = state.window_under(point) {
                        let local_point = point - loc.to_f64();
                        let target = window
                            .surface_under(
                                local_point,
                                smithay::desktop::WindowSurfaceType::TOPLEVEL
                                    | smithay::desktop::WindowSurfaceType::SUBSURFACE,
                            )
                            .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()));
                        (target, None, Some((window.clone(), loc)), false)
                    } else if let Some((surf, focus_loc, ns, can_kb)) =
                        find_background_layer_under(&state, &output, point)
                    {
                        (
                            Some((surf.clone(), focus_loc)),
                            Some((surf, ns, can_kb)),
                            None,
                            false,
                        )
                    } else {
                        (None, None, None, false)
                    };

                    let btn_serial = SERIAL_COUNTER.next_serial();
                    if state.handle_screenshot_pointer_button(point, event.button_code(), event.state()) {
                        return;
                    }
                    if state.handle_quick_note_peek_pointer_button(point, event.button_code(), is_pressed) {
                        return;
                    }
                    if is_pressed {
                        if state.canopy.is_open() {
                            let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                            if state.canopy.handle_pointer_button(
                                output_geo,
                                point,
                                event.button_code(),
                            ) {
                                return;
                            }
                        }

                        if state.handle_snap_layouts_pointer_button(point, event.button_code(), true) {
                            return;
                        }

                        if state.handle_app_switcher_pointer_button(point, event.button_code(), true) {
                            return;
                        }
                        if state.handle_show_desktop_press(point) {
                            return;
                        }

                        if !state.is_session_locked() {
                            let popup_parent_ns = if is_popup {
                                find_layer_popup_under(&state, &output, point).map(|(_, _, ns)| ns)
                            } else {
                                None
                            };
                            state.dismiss_top_right_panels_for_pointer_press(
                                layer_info.as_ref().map(|(_, ns, _)| ns.as_str()),
                                popup_parent_ns.as_deref(),
                            );
                        }

                        if state.handle_stage_button(point, event.button_code(), true) {
                            return;
                        }

                        // Si hay popups activos y el clic NO fue sobre el popup, descartamos los popups
                        let clicked_on_popup = is_popup
                            || under_target
                                .as_ref()
                                .map(|(s, _)| {
                                    state.active_popups.iter().any(|p| p.wl_surface() == s)
                                        || state.popups.find_popup(s).is_some()
                                })
                                .unwrap_or(false);

                        if is_popup {
                            if let Some((win, _, _, _)) = state.popup_under(point) {
                                let was_already_top = state.space.elements().last().map(|w| w == &win).unwrap_or(false);
                                if !was_already_top {
                                    state.space.raise_element(&win, true);
                                }
                            }
                        }

                        let pre_grab_serial = SERIAL_COUNTER.next_serial();
                        state.prepare_pointer_press_grabs(
                            clicked_on_popup,
                            pre_grab_serial,
                            event.time_msec(),
                        );

                        // Sincronizar foco del puntero después de liberar grabs residuales y antes de procesar el botón
                        let focus_changed =
                            pointer.current_focus().as_ref() != under_target.as_ref().map(|(s, _)| s);
                        let motion_serial = SERIAL_COUNTER.next_serial();
                        pointer.motion(
                            &mut state,
                            under_target.clone(),
                            &MotionEvent {
                                location: point,
                                serial: motion_serial,
                                time: event.time_msec(),
                            },
                        );
                        if focus_changed {
                            pointer.frame(&mut state);
                        }

                        let has_super = keyboard.modifier_state().logo;
                        let has_alt = keyboard.modifier_state().alt;

                        if event.button_code() == 0x110
                            && !has_super
                            && !has_alt
                            && layer_info.is_none()
                            && !clicked_on_popup
                            && !state.popup_grab_active()
                        {
                            if let Some((resize_win, edge, win_loc)) =
                                state.window_resize_edge_under(point)
                            {
                                let was_already_top = state
                                    .space
                                    .elements()
                                    .last()
                                    .map(|w| w == &resize_win)
                                    .unwrap_or(false);
                                if !was_already_top {
                                    state.space.raise_element(&resize_win, true);
                                }
                                if let Some(surface) = resize_win.wl_surface() {
                                    if keyboard.current_focus().as_ref() != Some(surface.as_ref()) {
                                        let kb_serial = SERIAL_COUNTER.next_serial();
                                        keyboard.set_focus(
                                            &mut state,
                                            Some(surface.clone().into_owned()),
                                            kb_serial,
                                        );
                                        state.notify_active_app(Some(&surface));
                                    } else {
                                        state.sync_window_activation(Some(surface.as_ref()));
                                    }
                                }
                                let start_data = smithay::input::pointer::GrabStartData {
                                    focus: None,
                                    button: event.button_code(),
                                    location: point,
                                };
                                let initial_window_size = resize_win.geometry().size;
                                let grab = crate::grabs::ResizeSurfaceGrab {
                                    start_data,
                                    window: resize_win.clone(),
                                    edges: edge,
                                    initial_window_location: win_loc,
                                    initial_window_size,
                                    last_window_size: initial_window_size,
                                };
                                state.ssd.grab_active = true;
                                state.ssd.cursor_override = true;
                                state.cursor_status =
                                    smithay::input::pointer::CursorImageStatus::Named(
                                        crate::grabs::cursor_icon_for_resize_edge(edge),
                                    );
                                pointer.set_grab(
                                    &mut state,
                                    grab,
                                    btn_serial,
                                    smithay::input::pointer::Focus::Clear,
                                );
                                pointer.button(
                                    &mut state,
                                    &ButtonEvent {
                                        button: event.button_code(),
                                        state: event.state(),
                                        serial: btn_serial,
                                        time: event.time_msec(),
                                    },
                                );
                                pointer.frame(&mut state);
                                info!(
                                    "📐 [ServerResize] Redimensión perimetral activada: edge={:?}, win={:?}",
                                    edge,
                                    resize_win.geometry()
                                );
                                return;
                            }
                        }

                        if !has_super
                            && !has_alt
                            && layer_info.is_none()
                            && !clicked_on_popup
                            && state.handle_ssd_pointer_button(
                                point,
                                event.button_code(),
                                btn_serial,
                            )
                        {
                            pointer.button(
                                &mut state,
                                &ButtonEvent {
                                    button: event.button_code(),
                                    state: event.state(),
                                    serial: btn_serial,
                                    time: event.time_msec(),
                                },
                            );
                            pointer.frame(&mut state);
                            return;
                        }

                        if let Some((surf, ns, can_kb)) = layer_info {
                            info!("🎯 Clic de ratón sobre layer surface: namespace={}, pos={:?}", ns, point);
                            if can_kb {
                                let kb_serial = SERIAL_COUNTER.next_serial();
                                state.set_keyboard_focus_with_sync(Some(surf), kb_serial);
                                if matches!(ns.as_str(), "malus-desktop-icons" | "malus-wallpaper")
                                {
                                    state.notify_active_app(None);
                                }
                            }
                        } else if let Some((window, loc)) = regular_win {
                            info!("🖱️ Clic en ventana regular: button={:#x}, pos={:?}, win_loc={:?}, geo={:?}", event.button_code(), point, loc, window.geometry());
                            let was_already_top = state.space.elements().last().map(|w| w == &window).unwrap_or(false);
                            if !was_already_top {
                                state.space.raise_element(&window, true);
                            }
                            if let Some(surface) = window.wl_surface() {
                                let was_focused =
                                    keyboard.current_focus().as_ref() == Some(surface.as_ref());
                                let kb_serial = SERIAL_COUNTER.next_serial();
                                state.set_keyboard_focus_with_sync(
                                    Some(surface.clone().into_owned()),
                                    kb_serial,
                                );
                                if !was_focused {
                                    state.notify_active_app(Some(&surface));
                                }
                            }

                            if !has_super && !has_alt && event.button_code() == 0x110 {
                                state.record_csd_close_click_hint(&window, point);
                            }

                            if (has_super || has_alt) && event.button_code() == 0x110 {
                                info!("🚀 Atajo Super/Alt + Clic: iniciando arrastre directo de ventana desde {:?}", loc);
                                let initial_window_location = loc;
                                let start_data = smithay::input::pointer::GrabStartData {
                                    focus: None,
                                    button: event.button_code(),
                                    location: point,
                                };
                                let is_snapped = window.toplevel().map(|t| {
                                    let states = &t.current_state().states;
                                    states.contains(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Maximized)
                                        || states.contains(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::TiledLeft)
                                        || states.contains(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::TiledRight)
                                }).unwrap_or(false);
                                let grab = crate::grabs::MoveSurfaceGrab {
                                    start_data,
                                    window: window.clone(),
                                    initial_window_location,
                                    is_snapped,
                                    has_dragged: false,
                                    left_from: None,
                                };
                                state.ssd.grab_active = true;
                                state.moving_window_surface = window.wl_surface().map(|s| s.into_owned());
                                pointer.set_grab(&mut state, grab, btn_serial, smithay::input::pointer::Focus::Clear);
                            }

                            // Si Super o Alt está presionado y es clic derecho (0x111 = BTN_RIGHT): redimensionar ventana directamente desde cualquier punto
                            if (has_super || has_alt) && event.button_code() == 0x111 {
                                let initial_window_location = loc;
                                let initial_window_size = window.geometry().size;

                                let rel_x = point.x - loc.x as f64;
                                let rel_y = point.y - loc.y as f64;
                                let w = initial_window_size.w as f64;
                                let h = initial_window_size.h as f64;

                                let is_right = rel_x >= w / 2.0;
                                let is_bottom = rel_y >= h / 2.0;

                                let edges = match (is_right, is_bottom) {
                                    (true, true) => ResizeEdge::BottomRight,
                                    (false, true) => ResizeEdge::BottomLeft,
                                    (true, false) => ResizeEdge::TopRight,
                                    (false, false) => ResizeEdge::TopLeft,
                                };

                                info!("📐 Atajo Super/Alt + Clic Derecho: iniciando redimensión de ventana ({:?})", edges);
                                let start_data = smithay::input::pointer::GrabStartData {
                                    focus: None,
                                    button: event.button_code(),
                                    location: point,
                                };
                                let grab = crate::grabs::ResizeSurfaceGrab {
                                    start_data,
                                    window: window.clone(),
                                    edges,
                                    initial_window_location,
                                    initial_window_size,
                                    last_window_size: initial_window_size,
                                };
                                state.ssd.grab_active = true;
                                state.ssd.cursor_override = true;
                                state.cursor_status =
                                    smithay::input::pointer::CursorImageStatus::Named(
                                        crate::grabs::cursor_icon_for_resize_edge(edges),
                                    );
                                pointer.set_grab(&mut state, grab, btn_serial, smithay::input::pointer::Focus::Clear);
                            }
                        } else if !clicked_on_popup
                            && state.hold_desktop_press(
                                point,
                                event.button_code(),
                                event.time_msec(),
                            )
                        {
                            return;
                        } else if !clicked_on_popup {
                            info!("🖱️ Clic en espacio libre del escritorio: button={:#x}, pos={:?}", event.button_code(), point);
                            state.notify_active_app(None);
                        }
                    } else {
                        let motion_serial = SERIAL_COUNTER.next_serial();
                        pointer.motion(
                            &mut state,
                            under_target.clone(),
                            &MotionEvent {
                                location: point,
                                serial: motion_serial,
                                time: event.time_msec(),
                            },
                        );
                        if state.canopy.is_open() {
                            let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                            let dock_geo = state.dock_surface_geometry().map(|(geo, _)| geo);
                            if let Some(outcome) =
                                state.canopy.handle_pointer_button_release(
                                    output_geo,
                                    point,
                                    event.button_code(),
                                    dock_geo,
                                )
                            {
                                state.update_canopy_drag_dock_hover(point);
                                state.handle_canopy_pointer_release(output_geo, outcome);
                                return;
                            }
                        }
                        if state.handle_snap_layouts_pointer_button(point, event.button_code(), false) {
                            return;
                        }
                        if state.handle_app_switcher_pointer_button(point, event.button_code(), false) {
                            return;
                        }
                        if event.button_code() == 0x110 && !pointer.is_grabbed() {
                            if let Some((ref window, _)) = regular_win {
                                state.record_csd_close_click_hint(window, point);
                            }
                        }
                        state.snap_preview = None;
                    }

                    pointer.button(
                        &mut state,
                        &ButtonEvent {
                            serial: btn_serial,
                            time: event.time_msec(),
                            button: event.button_code(),
                            state: event.state(),
                        },
                    );
                    if !pointer.is_grabbed() {
                        state.snap_preview = None;
                    }
                    if is_pressed {
                        state.rearm_popup_pointer_grab(btn_serial);
                    }
                    pointer.frame(&mut state);
                }
                InputEvent::PointerAxis { event } => {
                    if let Some(vertical) = event.amount(Axis::Vertical) {
                        if state.handle_app_switcher_axis(vertical) {
                            return;
                        }
                    }
                    if state.canopy.is_open() {
                        if let Some(vertical) = event.amount(Axis::Vertical) {
                            if vertical.abs() > 0.001 && state.canopy.handle_scroll(vertical) {
                                return;
                            }
                        }
                    }
                    let mut frame = AxisFrame::new(event.time_msec()).source(event.source());
                    if let Some(horizontal) = event.amount(Axis::Horizontal) {
                        frame = frame.value(Axis::Horizontal, horizontal);
                        if let Some(discrete) = event.amount_v120(Axis::Horizontal) {
                            frame = frame.v120(Axis::Horizontal, discrete as i32);
                        }
                    }
                    if let Some(vertical) = event.amount(Axis::Vertical) {
                        frame = frame.value(Axis::Vertical, vertical);
                        if let Some(discrete) = event.amount_v120(Axis::Vertical) {
                            frame = frame.v120(Axis::Vertical, discrete as i32);
                        }
                    }
                    if event.amount(Axis::Horizontal).is_some() || event.amount(Axis::Vertical).is_some() {
                        pointer.axis(&mut state, frame);
                        pointer.frame(&mut state);
                    }
                }
                _ => {}
                }
            }
            _ => {}
        });

        if !state.is_running {
            break;
        }

        match status {
            PumpStatus::Continue => (),
            PumpStatus::Exit(_) => break,
        }

        let size = backend.window_size();
        let damage = Rectangle::new((0, 0).into(), size);

        // Renderizado del frame
        let mut visible_surface_ids = std::collections::HashSet::new();
        {
            if let Ok((renderer, mut framebuffer)) = backend.bind() {
                wallpaper_gpu.sync(
                    renderer,
                    state.wallpaper_revision,
                    crate::state::is_dark_color_scheme(),
                    state.workspaces.active_index,
                    // Sin tamaño: la ventana anidada cambia al arrastrarla y volvería a decodificar.
                    &[],
                );
                let now = Instant::now();
                state.sync_popup_arrow_shapes(now);
                let active_genies: Vec<crate::state::GenieAnimation> = state
                    .active_animations
                    .iter()
                    .filter(|anim| !anim.waiting_for_dock_slot)
                    .cloned()
                    .collect();
                for anim in &active_genies {
                    visible_surface_ids.insert(
                        smithay::backend::renderer::element::Id::from_wayland_resource(
                            &anim.surface,
                        ),
                    );
                }

                if state.pending_brightness_reload {
                    state.pending_brightness_reload = false;
                    current_displays_cfg = malus_de_common::config::DisplaysConfig::load();
                }

                if state.pending_displays_reload {
                    state.pending_displays_reload = false;
                    current_displays_cfg = malus_de_common::config::DisplaysConfig::load();
                    state.relocate_primary_shell_layers_for_config(
                        &current_displays_cfg,
                        Vec::new(),
                    );
                    if state.auto_tiling_enabled {
                        state.relayout_auto_tiling();
                    }
                    squircle_corner_cache.clear();
                }

                let corner_radius_pt = current_displays_cfg.screen_corner_radius;
                let phys_r = if corner_radius_pt > 0.0 {
                    let r = corner_radius_pt.round() as i32;
                    if r > 2 {
                        if !squircle_corner_cache.contains_key(&r) {
                            if let Some(textures) =
                                super::drm::create_squircle_corner_textures(renderer, r)
                            {
                                squircle_corner_cache.insert(r, textures);
                            }
                        }
                        Some(r)
                    } else {
                        None
                    }
                } else {
                    None
                };

                let win_corner_radius_pt = current_displays_cfg.window_corner_radius;
                let win_phys_r = if win_corner_radius_pt > 0.0 {
                    let r = win_corner_radius_pt.round() as i32;
                    if r > 2 {
                        Some(r)
                    } else {
                        None
                    }
                } else {
                    None
                };

                let session_locked = state.is_session_locked();
                let desk_glass = state.desktop_glass(&output, size, 1.0);
                let layer_map = smithay::desktop::layer_map_for_output(&output);
                let has_fullscreen_window = state.has_fullscreen_window_on_output(&output);
                let mut lower_elements = Vec::new();
                let mut cc_root: Option<(smithay::backend::renderer::element::Id, Point<i32, Physical>)> = None;
                // Superficie de «Editar controles» y su rectángulo: su cristal va justo debajo.
                let mut editor_root: Option<super::EditorLayer> = None;
                let mut upper_elements = Vec::new();
                // El Dock va debajo de las demás capas de arriba.
                let mut dock_elements = Vec::new();
                // La galería de widgets sale por delante del Dock.
                let mut gallery_elements = Vec::new();
                // La ficha «Editar…» de un widget va por encima de la galería.
                let mut widget_card_elements = Vec::new();
                let mut lock_elements = Vec::new();
                let mut dock_clip_roots = Vec::new();
                let mut canopy_backdrop_elements = Vec::new();
                let mut canopy_shadow_rects = Vec::new();
                let mut dock_popups = Vec::new();
                let mut topbar_popups = Vec::new();
                let mut wallpaper_popups = Vec::new();
                let mut dnd_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = Vec::new();
                let mut dnd_fallback_elem: Option<
                    smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement<
                        GlesRenderer,
                    >,
                > = None;
                let mut dnd_glass: Option<crate::cc_glass::Scene> = None;
                if let Some(loc) = state.active_dnd_icon_draw_location() {
                    dnd_glass = state.dnd_icon_glass_scene(loc, 1.0);
                    if let Some(dnd_surf) = state.dnd_icon.clone() {
                        if smithay::utils::IsAlive::alive(&dnd_surf) {
                            if state.dnd_icon_cache_dirty {
                                super::capture_dnd_icon_cache(renderer, &mut state, &dnd_surf, 1.0);
                            }
                            let offset = state.dnd_icon_offset;
                            let phys_loc = Point::from((
                                (loc.x + offset.x as f64).round() as i32,
                                (loc.y + offset.y as f64).round() as i32,
                            ));
                            dnd_elems = render_elements_from_surface_tree::<
                                GlesRenderer,
                                WaylandSurfaceRenderElement<GlesRenderer>,
                            >(
                                renderer,
                                &dnd_surf,
                                phys_loc,
                                Scale::from(1.0),
                                1.0,
                                Kind::Unspecified,
                            );
                        }
                    }
                    if dnd_elems.is_empty() && state.dnd_drop_hold.is_some() {
                        dnd_fallback_elem =
                            super::build_cached_dnd_fallback(renderer, &state, loc.x, loc.y, 1.0);
                    }
                }
                let canopy_active = layer_map
                    .layers()
                    .any(|surface| surface.namespace() == "malus-canopy-results");
                for surface in layer_map.layers().rev() {
                    if let Some(geo) = layer_map.layer_geometry(surface) {
                        let namespace = surface.namespace();
                        if namespace == "malus-control-center" {
                            cc_root = Some((
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    surface.wl_surface(),
                                ),
                                super::control_center_pivot(geo.to_physical_precise_round(1.0), size),
                            ));
                        }
                        let gallery = super::is_gallery_namespace(namespace)
                            .then(|| super::EditorLayer::new(&mut state, namespace, &output.name(), surface.wl_surface(), geo, 1.0, now))
                            .flatten();
                        let gallery_look = gallery.as_ref().map(|g| (g.alpha, g.drop));
                        if gallery.is_some() {
                            editor_root = gallery;
                        }
                        if canopy_active && namespace == "malus-canopy-results" {
                            canopy_shadow_rects.push(geo.to_physical_precise_round(1.0));
                        }
                        let layer_alpha = state
                            .desktop_layer_alpha(namespace, &output.name(), now)
                            .unwrap_or(gallery_look.map_or(1.0, |(alpha, _)| alpha));
                        let mut layer_loc: Point<i32, Physical> = geo.loc.to_physical_precise_round(1.0);
                        layer_loc.y += gallery_look.map_or(0, |(_, drop)| drop);
                        let s_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                            render_elements_from_surface_tree(
                                renderer,
                                surface.wl_surface(),
                                layer_loc,
                                smithay::utils::Scale::from(1.0),
                                layer_alpha,
                                Kind::Unspecified,
                            );
                        if namespace == "malus-notifications"
                            && state.desktop_dock_cfg.black_hole_close_effect
                        {
                            let root_id =
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    surface.wl_surface(),
                                );
                            crate::black_hole::update_cached_window_snapshot(
                                &mut state.cached_close_snapshots,
                                surface.wl_surface(),
                                &s_elems,
                                &root_id,
                                layer_loc,
                                1.0,
                            );
                        }
                        let is_collapsed_dock = crate::state::is_dock_namespace(&namespace)
                            && super::dock_is_collapsed(
                                geo.to_physical_precise_round(1.0),
                                1.0,
                                state.dock_position_for_output(&output),
                            );
                        if crate::state::is_dock_namespace(&surface.namespace())
                            && !has_fullscreen_window
                            && !is_collapsed_dock
                        {
                            let root_id =
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    surface.wl_surface(),
                                );
                            if let Some(root_elem) =
                                s_elems.iter().find(|elem| *elem.id() == root_id)
                            {
                                let root_geo =
                                    root_elem.geometry(smithay::utils::Scale::from(1.0));
                                dock_clip_roots.push((
                                    root_id,
                                    super::dock_clip_rect(
                                        root_geo,
                                        state.dock_blur_headroom,
                                        1.0,
                                        state.dock_position_for_output(&output),
                                    ),
                                ));
                            }
                        }
                        let mut p_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                            Vec::new();
                        let raw_layer_popups: Vec<_> =
                            smithay::desktop::PopupManager::popups_for_surface(surface.wl_surface())
                                .collect();
                        for (popup, popup_offset) in super::order_popups_back_to_front(
                            raw_layer_popups,
                            |(popup, _)| super::popup_nesting_depth(popup),
                        ) {
                            let popup_geometry = popup.geometry();
                            let offset = (popup_offset - popup_geometry.loc)
                                .to_f64()
                                .to_physical(smithay::utils::Scale::from(1.0))
                                .to_i32_round();
                            let elems = render_elements_from_surface_tree(
                                renderer,
                                popup.wl_surface(),
                                layer_loc + offset,
                                smithay::utils::Scale::from(1.0),
                                1.0,
                                Kind::Unspecified,
                            );
                            // El menú «⋯» del Centro de Notificaciones lleva el mismo cristal que los de la
                            // barra; la lista está en `Overlay`, así que también se ve a pantalla completa.
                            let from_center = surface.namespace() == "malus-notification-center";
                            let shape = state.popup_arrow_shapes.get(popup.wl_surface()).copied();
                            let in_bar = crate::state::is_top_bar_namespace(&surface.namespace());
                            // Un menú de cristal llega sin fondo: ha de pasar por aquí en cualquier capa.
                            let glass_menu = shape.is_some_and(|s| s.glass);
                            let in_dock = crate::state::is_dock_namespace(&surface.namespace());
                            if from_center || in_bar || (glass_menu && !in_dock) {
                                if from_center || !in_bar || !has_fullscreen_window {
                                    let popup_rect = Rectangle::new(
                                        layer_loc + popup_offset.to_physical_precise_round(1.0),
                                        popup_geometry.size.to_physical_precise_round(1.0),
                                    );
                                    topbar_popups.push((elems, popup_rect, shape));
                                }
                            } else if in_dock {
                                if !has_fullscreen_window {
                                    let is_submenu = super::popup_nesting_depth(&popup) > 0;
                                    let popup_rect = Rectangle::new(
                                        layer_loc + offset,
                                        popup_geometry.size.to_physical_precise_round(1.0),
                                    );
                                    let kind = state.dock_popup_kind(popup.wl_surface());
                                    dock_popups.push((elems, popup_rect, is_submenu, glass_menu, kind));
                                }
                            } else if matches!(
                                surface.namespace(),
                                "malus-wallpaper" | "malus-desktop-icons" | crate::desktop_widgets::NAMESPACE
                            ) {
                                let popup_rect = Rectangle::new(
                                    layer_loc + popup_offset.to_physical_precise_round(1.0),
                                    popup_geometry.size.to_physical_precise_round(1.0),
                                );
                                wallpaper_popups.push((elems, popup_rect));
                            } else {
                                p_elems.extend(elems);
                            }
                        }

                        if namespace == "malus-canopy-backdrop" {
                            canopy_backdrop_elements
                                .push((s_elems, geo.to_physical_precise_round(1.0)));
                        } else if namespace == "malus-lock" {
                            lock_elements.extend(s_elems);
                            lock_elements.extend(p_elems);
                        } else if namespace == "malus-widget-gallery" {
                            gallery_elements.extend(s_elems);
                            gallery_elements.extend(p_elems);
                        } else if namespace == "malus-widget-editor" {
                            widget_card_elements.extend(s_elems);
                            widget_card_elements.extend(p_elems);
                        } else if matches!(surface.layer(), Layer::Background | Layer::Bottom) {
                            lower_elements.extend(s_elems);
                            upper_elements.extend(p_elems);
                        } else if surface.layer() == Layer::Top {
                            // Por protocolo wlr-layer-shell, Layer::Top está por debajo de ventanas a pantalla completa.
                            // Solo se dibuja en capas superiores cuando NO hay una ventana a pantalla completa en este monitor.
                            if !has_fullscreen_window && !is_collapsed_dock {
                                let elements = if crate::state::is_dock_namespace(namespace) { &mut dock_elements } else { &mut upper_elements };
                                elements.extend(s_elems);
                                elements.extend(p_elems);
                            }
                        } else {
                            upper_elements.extend(s_elems);
                            upper_elements.extend(p_elems);
                        }
                    }
                }
                let dock_elements_len = dock_elements.len();
                upper_elements.splice(0..0, dock_elements);
                upper_elements.extend(gallery_elements);
                upper_elements.extend(widget_card_elements);
                if let Some(ext_lock_surf) =
                    state.authorized_ext_lock_surface_for_output(&output.name())
                {
                    let elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                        render_elements_from_surface_tree(
                            renderer,
                            ext_lock_surf.wl_surface(),
                            (0, 0),
                            smithay::utils::Scale::from(1.0),
                            1.0,
                            Kind::Unspecified,
                        );
                    lock_elements.extend(elems);
                }

                let mut window_render_data = Vec::new();
                let is_dark_theme = crate::state::is_dark_color_scheme();
                let output_geo = state
                    .space
                    .output_geometry(&output)
                    .unwrap_or_else(|| Rectangle::new((0, 0).into(), (size.w, size.h).into()));
                // Aquí las ventanas no se funden, como tampoco hay zoom de Quick Look: van y vienen de golpe.
                let windows_hidden = state.gallery_windows.hides_output(&output.name());
                let stage_frame = crate::stage_draw::prepare(
                    &mut state,
                    renderer,
                    window_squircle_shader.as_ref(),
                    blur_pipeline.as_mut(),
                    crate::stage_draw::Canvas {
                        output: &output.name(),
                        geo: output_geo,
                        screen: size,
                        scale: 1.0,
                        radius: win_phys_r,
                        dark: is_dark_theme,
                        alpha: if windows_hidden { 0.0 } else { 1.0 },
                    },
                );
                for window in state.space.elements().filter(|_| !windows_hidden) {
                    if let Some(loc) = state.space.element_location(window) {
                        let geo = window.geometry();
                        let Some(main_surface) = window.wl_surface() else {
                            continue;
                        };

                        let trans_opt = state.snap_transitions.get(main_surface.as_ref()).cloned();
                        let transition_layout = trans_opt
                            .as_ref()
                            .map(|trans| trans.render_geometry(geo, output_geo.loc, 1.0, now));
                        let (effective_loc, effective_size, is_transitioning) =
                            if let Some((eloc, esize, ..)) = transition_layout {
                                (eloc, esize, true)
                            } else {
                                (loc, geo.size, false)
                            };

                        // Con el escritorio a la vista, dónde se dibuja apartada.
                        let window_id = state.window_ids.get(main_surface.as_ref()).copied();
                        if state.stage.draws(window_id) {
                            continue;
                        }
                        let crate::show_desktop::Placement::At(aside) =
                            state.show_desktop.placement(window_id, &output.name())
                        else {
                            continue;
                        };
                        let win_global_rect = Rectangle::new(effective_loc, effective_size);
                        let win_global_rect = Rectangle::new(
                            win_global_rect.loc + aside.to_i32_round(),
                            win_global_rect.size,
                        );
                        if output_geo.overlaps(win_global_rect) {
                            let (
                                phys_loc,
                                transition_clip,
                                content_offset,
                                content_size,
                                win_screen_rect,
                            ) = if let Some((_, _, pl, clip_rect, c_off, c_sz, w_rect)) =
                                transition_layout
                            {
                                (pl, clip_rect, c_off, c_sz, w_rect)
                            } else {
                                let pl =
                                    (loc - geo.loc - output_geo.loc).to_physical_precise_round(1.0);
                                let c_off = geo.loc.to_physical_precise_round(1.0);
                                let c_sz = geo.size.to_physical_precise_round(1.0);
                                let w_rect = Rectangle::new(
                                    (loc - output_geo.loc).to_physical_precise_round(1.0),
                                    geo.size.to_physical_precise_round(1.0),
                                );
                                (pl, None, c_off, c_sz, w_rect)
                            };

                            let aside: Point<i32, Physical> = aside.to_physical(1.0).to_i32_round();
                            let phys_loc = phys_loc + aside;
                            let transition_clip =
                                transition_clip.map(|r| Rectangle::new(r.loc + aside, r.size));
                            let win_screen_rect =
                                Rectangle::new(win_screen_rect.loc + aside, win_screen_rect.size);

                            let win_surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                                render_elements_from_surface_tree(
                                    renderer,
                                    main_surface.as_ref(),
                                    phys_loc,
                                    smithay::utils::Scale::from(1.0),
                                    1.0,
                                    Kind::Unspecified,
                                );
                            if !is_transitioning && state.desktop_dock_cfg.black_hole_close_effect {
                                let snap_root_id =
                                    smithay::backend::renderer::element::Id::from_wayland_resource(
                                        main_surface.as_ref(),
                                    );
                                crate::black_hole::update_cached_window_snapshot(
                                    &mut state.cached_close_snapshots,
                                    main_surface.as_ref(),
                                    &win_surfaces,
                                    &snap_root_id,
                                    phys_loc,
                                    1.0,
                                );
                            }

                            let mut popup_elems: Vec<(
                                Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
                                Rectangle<i32, Physical>,
                                bool,
                                Option<super::PopupArrowDraw>,
                            )> = Vec::new();
                            let mut popup_shadow_rects = Vec::new();
                            let popup_effects_enabled =
                                crate::state::app_id_for_surface(main_surface.as_ref())
                                    .map(|app_id| {
                                        !app_id.contains("org.malus_de.dock")
                                            && !app_id.contains("malus-de-dock")
                                            && !app_id.contains("org.malus_de.shell")
                                            && !app_id.contains("malus-de-shell")
                                            && !crate::state::is_browser_identifier(&app_id)
                                    })
                                    .unwrap_or(true)
                                    && !crate::state::is_browser_window(&window);
                            let raw_popups: Vec<_> =
                                smithay::desktop::PopupManager::popups_for_surface(
                                    main_surface.as_ref(),
                                )
                                .collect();
                            for (popup, popup_offset) in super::order_popups_back_to_front(
                                raw_popups,
                                |(popup, _)| super::popup_nesting_depth(popup),
                            ) {
                                let popup_geometry = popup.geometry();
                                let popup_rect = Rectangle::new(
                                    phys_loc
                                        + (geo.loc + popup_offset).to_physical_precise_round(1.0),
                                    popup_geometry.size.to_physical_precise_round(1.0),
                                );
                                let shape = state
                                    .popup_arrow_shapes
                                    .get(popup.wl_surface())
                                    .filter(|_| popup_effects_enabled);
                                let (popup_rect, popup_arrow) = match shape {
                                    Some(shape) => {
                                        let (body, arrow) =
                                            super::split_popup_arrow(popup_rect, shape, 1.0);
                                        (body, Some(arrow))
                                    }
                                    None => (popup_rect, None),
                                };
                                if popup_effects_enabled {
                                    popup_shadow_rects.push(popup_rect);
                                }
                                let offset = (geo.loc + popup_offset - popup_geometry.loc)
                                    .to_physical_precise_round(1.0);
                                let p_elems = render_elements_from_surface_tree(
                                    renderer,
                                    popup.wl_surface(),
                                    phys_loc + offset,
                                    smithay::utils::Scale::from(1.0),
                                    1.0,
                                    Kind::Unspecified,
                                );
                                popup_elems.push((
                                    p_elems,
                                    popup_rect,
                                    popup_effects_enabled,
                                    popup_arrow,
                                ));
                            }

                            let (is_fullscreen, is_maximized) = window
                                .toplevel()
                                .map(|t| {
                                    let states = &t.current_state().states;
                                    (
                                        states.contains(XdgState::Fullscreen),
                                        states.contains(XdgState::Maximized),
                                    )
                                })
                                .or_else(|| {
                                    window
                                        .x11_surface()
                                        .map(|x| (x.is_fullscreen(), x.is_maximized()))
                                })
                                .unwrap_or((false, false));
                            // Al restaurar, el cliente sigue «maximizado» hasta casi el final de la
                            // animación, pero ya se dibuja como ventana flotante.
                            let is_maximized = is_maximized
                                && !trans_opt.as_ref().is_some_and(|trans| trans.restoring);

                            let kb_focus_now = state.seat.get_keyboard().and_then(|k| k.current_focus());
                            let is_active =
                                state.is_window_visually_active(window, kb_focus_now.as_ref());

                            let is_firefox = crate::state::is_firefox_window(&window);
                            let is_translucent = crate::state::is_translucent_window(&window);
                            let is_branches = crate::state::is_branches_window(&window);
                            let is_full_translucent =
                                crate::state::is_full_translucent_window(&window);
                            let uses_ssd = crate::state::window_uses_ssd(window);
                            let root_id =
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    main_surface.as_ref(),
                                );
                            let should_round = win_phys_r.is_some() && !is_fullscreen;

                            let win_screen_rect = if transition_clip.is_none() && !uses_ssd {
                                crate::window_corners::effective_shadow_rect_for_window(
                                    &win_surfaces,
                                    &root_id,
                                    win_screen_rect,
                                    1.0,
                                    is_translucent,
                                    uses_ssd,
                                )
                            } else {
                                win_screen_rect
                            };

                            let (win_screen_rect, ssd_elem) = if uses_ssd && !is_fullscreen {
                                let tb_phys_h = crate::ssd::SSD_TITLEBAR_HEIGHT;
                                let tb_loc = Point::from((
                                    win_screen_rect.loc.x,
                                    win_screen_rect.loc.y - tb_phys_h,
                                ));
                                let full_rect = Rectangle::new(
                                    tb_loc,
                                    smithay::utils::Size::from((
                                        win_screen_rect.size.w,
                                        win_screen_rect.size.h + tb_phys_h,
                                    )),
                                );
                                let ssd_title = crate::state::window_title_for_ssd(window);
                                let elem = state.ssd.render_element_for_window(
                                    renderer,
                                    main_surface.as_ref(),
                                    tb_loc,
                                    win_screen_rect.size.w,
                                    tb_phys_h,
                                    1.0,
                                    &ssd_title,
                                    is_active,
                                    is_dark_theme,
                                );
                                (full_rect, elem)
                            } else {
                                (win_screen_rect, None)
                            };

                            let window_tone = super::window_glass_tone(
                                is_translucent,
                                crate::state::is_terminal_window(&window),
                                is_dark_theme,
                            );
                            window_render_data.push((
                                root_id,
                                win_surfaces,
                                popup_elems,
                                popup_shadow_rects,
                                should_round,
                                is_active,
                                win_screen_rect,
                                content_offset,
                                content_size,
                                is_firefox,
                                is_translucent,
                                transition_clip,
                                ssd_elem,
                                is_maximized,
                                is_branches,
                                is_full_translucent,
                                window_tone,
                                ));
                        }
                    }
                }

                let jelly_frame = {
                    let places: Vec<_> = window_render_data.iter().map(|w| (w.0.clone(), w.6, w.5)).collect();
                    crate::jelly::prepare(
                        &mut state,
                        renderer,
                        window_squircle_shader.as_ref(),
                        blur_pipeline.as_mut(),
                        crate::stage_draw::Canvas {
                            output: &output.name(),
                            geo: output_geo,
                            screen: size,
                            scale: 1.0,
                            radius: win_phys_r,
                            dark: is_dark_theme,
                            alpha: 1.0,
                        },
                        &places,
                    )
                };

                // Inicializar shaders una sola vez por contexto GL
                if state.renderer_context_id.is_none() {
                    state.renderer_context_id = Some(renderer.context_id());
                }
                if !window_squircle_init_attempted {
                    window_squircle_init_attempted = true;
                    cc_text_shader = crate::cc_glass::VibrantTextShader::new(renderer);
                    state.cc_glass_ready = cc_text_shader.is_some();
                    window_squircle_shader =
                        crate::window_corners::WindowSquircleShader::new(renderer);
                }
                if !black_hole_init_attempted {
                    black_hole_init_attempted = true;
                    black_hole_pipeline = renderer
                        .with_context(|gl| crate::black_hole::BlackHolePipeline::new(gl))
                        .ok()
                        .flatten();
                }
                if !genie_init_attempted {
                    genie_init_attempted = true;
                    genie_pipeline = renderer
                        .with_context(|gl| crate::magic_lamp::GeniePipeline::new(gl))
                        .ok()
                        .flatten();
                }

                let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                if !state.pending_black_holes.is_empty() {
                    let out_name = output.name();
                    for pending in &state.pending_black_holes {
                        if let Some(active) = crate::black_hole::capture_closing_window_texture(
                            renderer,
                            &mut state.ssd,
                            window_squircle_shader.as_ref(),
                            blur_pipeline.as_mut(),
                            pending,
                            &out_name,
                            output_geo,
                            size,
                            1.0,
                            win_phys_r,
                            is_dark_theme,
                        ) {
                            active_black_holes.push(active);
                        }
                    }
                    state.pending_black_holes.clear();
                }
                crate::capture::capture_pending_genie_snapshots(
                    &mut state,
                    renderer,
                    window_squircle_shader.as_ref(),
                    blur_pipeline.as_mut(),
                    &mut genie_snapshots,
                    output_geo,
                    size,
                    false,
                    1.0,
                    win_phys_r,
                    is_dark_theme,
                    now,
                );
                if !state.pending_window_screenshot_requests.is_empty() {
                    crate::capture::process_window_captures(
                        &mut state,
                        renderer,
                        window_squircle_shader.as_ref(),
                        blur_pipeline.as_mut(),
                        &wallpaper_gpu,
                        &output.name(),
                        output_geo,
                        size,
                        1.0,
                        win_phys_r,
                        is_dark_theme,
                    );
                }
                state.tick_spatial_captures(
                    renderer,
                    window_squircle_shader.as_ref(),
                    is_dark_theme,
                );
                let canopy_frame = if state.canopy.is_visible() {
                    let gpu_glass = blur_pipeline.as_ref().is_some_and(|b| b.has_control_center_glass());
                    if let Some((spot_rect, mask_opt, mask_sz, spot_alpha)) = state
                        .canopy
                        .prepare_frame(output_geo, 1.0, is_dark_theme, gpu_glass)
                    {
                        let mask_vec = mask_opt.map(|s| s.to_vec());
                        let glass = state.canopy.glass(spot_rect.loc, 1.0, spot_alpha, is_dark_theme);
                        state
                            .canopy
                            .create_render_element(renderer, spot_rect.loc.to_f64(), spot_alpha)
                            .map(|elem| (spot_rect, mask_vec, mask_sz, spot_alpha, glass, elem))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let canopy_drag_elem = if state.canopy.has_active_drag_or_poof() {
                    state.canopy.prepare_drag_render_element(
                        renderer,
                        output_geo,
                        1.0,
                        is_dark_theme,
                    )
                } else {
                    None
                };

                let screenshot_ui_frame = if state.screenshot_ui.is_open() {
                    let gpu_glass = blur_pipeline.as_ref().is_some_and(|b| b.has_control_center_glass());
                    state.screenshot_ui.render_frame(
                        renderer,
                        output_geo,
                        1.0,
                        is_dark_theme,
                        gpu_glass,
                    )
                } else {
                    None
                };

                let snap_layouts_frame =
                    if state.snap_layouts.should_render_on_output(&output.name()) {
                        let gpu_glass = blur_pipeline.as_ref().is_some_and(|b| b.has_control_center_glass());
                        if let Some((card_rect, mask_opt, mask_sz, snap_alpha)) = state
                            .snap_layouts
                            .prepare_frame(&output.name(), output_geo, 1.0, is_dark_theme, gpu_glass)
                        {
                            let mask_vec = mask_opt.map(|s| s.to_vec());
                            let glass = state.snap_layouts.glass(card_rect, 1.0, snap_alpha, is_dark_theme);
                            state
                                .snap_layouts
                                .create_render_element(renderer, card_rect.loc, snap_alpha)
                                .map(|elem| (card_rect, mask_vec, mask_sz, snap_alpha, glass, elem))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                let snap_layouts_preview = state.snap_layouts.hovered_preview_rect(&output.name());
                let media_osd_frame = if state.media_keys.should_render_on_output(&output.name()) {
                    let usable_zone = state.usable_zone_from_layer_map(&output, &layer_map);
                    let glass_ready = blur_pipeline
                        .as_ref()
                        .is_some_and(|b| b.has_control_center_glass());
                    state.media_keys.prepare_frame(
                        renderer,
                        &output.name(),
                        output_geo,
                        usable_zone,
                        1.0,
                        crate::media_keys::OsdLook::new(
                            &state.control_center_cfg,
                            is_dark_theme,
                            glass_ready,
                        ),
                        now,
                    )
                } else {
                    None
                };
                let _ = state.sticky_hud.tick(now);
                let _ = state.sticky_hud.take_dirty();
                let sticky_hud_frame =
                    if state.sticky_hud.should_render_on_output(&output.name(), now) {
                        let usable_zone = state.usable_zone_from_layer_map(&output, &layer_map);
                        let glass_ready = blur_pipeline
                            .as_ref()
                            .is_some_and(|b| b.has_control_center_glass());
                        state.sticky_hud.prepare_frame(
                            renderer,
                            &output.name(),
                            output_geo,
                            usable_zone,
                            1.0,
                            crate::media_keys::OsdLook::new(
                                &state.control_center_cfg,
                                is_dark_theme,
                                glass_ready,
                            ),
                            media_osd_frame.is_some(),
                            now,
                        )
                    } else {
                        None
                    };
                state.tick_pending_hot_corner();
                let quick_note_peek_frame = if state
                    .quick_note_peek
                    .should_render_on_output(&output.name())
                {
                    state.quick_note_peek.prepare_frame(
                        renderer,
                        &output.name(),
                        output_geo,
                        1.0,
                        is_dark_theme,
                    )
                } else {
                    None
                };
                let app_switcher_deck_frame = if state.deck_should_render_on_output(&output.name())
                {
                    let deck_windows = state.deck_windows_for_render();
                    let app_switcher = &mut state.app_switcher;
                    let ssd = &mut state.ssd;
                    crate::app_switcher::prepare_deck_cards(
                        renderer,
                        &mut app_switcher.deck,
                        ssd,
                        &app_switcher.items,
                        &deck_windows,
                        output_geo,
                        1.0,
                        win_corner_radius_pt,
                        is_dark_theme,
                        now,
                    )
                } else {
                    None
                };

                let app_switcher_bar_frame = if state.app_switcher.bar.is_on_output(&output.name()) {
                    state.app_switcher.bar.prepare(
                        renderer,
                        &state.app_switcher.items,
                        state.app_switcher.selected_index,
                        &state.dock_cfg.apps,
                        size,
                        1.0,
                        is_dark_theme,
                        now,
                    )
                } else {
                    None
                };

                let screenshot_request = state
                    .pending_screenshot_requests
                    .pop_front()
                    .map(|request| request.destination);
                let theme_capture_request = state.pending_theme_transition_capture.clone();
                let workspace_switch_pending = state.pending_workspace_switch.is_some();
                let mut frame_rendered = false;
                if let Ok(mut frame) =
                    renderer.render(&mut framebuffer, size, Transform::Flipped180)
                {
                    // Precomputar oclusión (Occlusion Culling) de arriba hacia abajo para evitar overdraw masivo
                    let mut body_occluded = vec![false; window_render_data.len()];
                    let mut shadow_occluded = vec![false; window_render_data.len()];
                    let mut occluders: Vec<super::OpaqueOccluder> = Vec::new();

                    let screen_bounds = Rectangle::from_size(size);
                    let shadow_pad = 80;
                    for i in (0..window_render_data.len()).rev() {
                        let win = &window_render_data[i];
                        // Una ventana de gelatina no llena su rectángulo ni se queda en él.
                        if jelly_frame.holds(&win.0) {
                            continue;
                        }
                        let win_rect = win.6;
                        let should_round = win.4;
                        let is_translucent = win.10;
                        let is_transitioning = win.11.is_some();
                        let is_maximized = win.13;
                        let is_branches = win.14;
                        let target_r = if should_round {
                            win_phys_r.unwrap_or(0)
                        } else {
                            0
                        };

                        if is_maximized && !is_transitioning {
                            shadow_occluded[i] = true;
                        }

                        let raw_shadow_rect = Rectangle::new(
                            (win_rect.loc.x - shadow_pad, win_rect.loc.y - shadow_pad).into(),
                            (
                                win_rect.size.w + shadow_pad * 2,
                                win_rect.size.h + shadow_pad * 2,
                            )
                                .into(),
                        );
                        let shadow_rect =
                            super::clamp_rect_to_bounds(raw_shadow_rect, screen_bounds);

                        for occluder in &occluders {
                            if occluder.contains_rounded_rect(win_rect, target_r) {
                                body_occluded[i] = true;
                            }
                            if !shadow_occluded[i]
                                && occluder.contains_rounded_rect(shadow_rect, target_r)
                            {
                                shadow_occluded[i] = true;
                            }
                            if body_occluded[i] && shadow_occluded[i] {
                                break;
                            }
                        }

                        if !is_translucent && !is_transitioning {
                            occluders.push(super::OpaqueOccluder {
                                rect: win_rect,
                                corner_radius: target_r,
                            });
                        } else if is_branches && !is_transitioning {
                            let sidebar_w = 212;
                            if win_rect.size.w > sidebar_w {
                                let opaque_right_rect = Rectangle::new(
                                    (win_rect.loc.x + sidebar_w, win_rect.loc.y).into(),
                                    (win_rect.size.w - sidebar_w, win_rect.size.h).into(),
                                );
                                occluders.push(super::OpaqueOccluder {
                                    rect: opaque_right_rect,
                                    corner_radius: target_r,
                                });
                            }
                        }
                    }

                    let wallpaper_occluded = app_switcher_deck_frame.is_none()
                        && occluders
                            .iter()
                            .any(|occ| occ.contains_rect(Rectangle::from_size(size)));

                    frame_rendered = true;
                    let clear_color = if session_locked {
                        Color32F::new(0.0, 0.0, 0.0, 1.0)
                    } else {
                        dark_acrylic
                    };
                    let _ = frame.clear(clear_color, &[damage]);
                    if session_locked {
                        if !lock_elements.is_empty() {
                            let _ =
                                draw_render_elements(&mut frame, 1.0, &lock_elements, &[damage]);
                        }
                    } else {
                        // Inicializar pipeline de sombras squircle si aún no se intentó
                        if !shadow_init_attempted {
                            shadow_init_attempted = true;
                            shadow_pipeline = frame
                                .with_context(|gl| crate::shadow::WindowShadowPipeline::new(gl))
                                .ok()
                                .flatten();
                        }

                        // Inicializar pipeline de desenfoque Dual Kawase si aún no se intentó
                        if !blur_init_attempted {
                            blur_init_attempted = true;
                            blur_pipeline = frame
                                .with_context(|gl| crate::blur::GaussianBlur::new(gl))
                                .ok()
                                .flatten();
                        }

                        // 1. Renderizar fondo (wallpaper GPU nativo y capas inferiores) solo si no está 100% ocluido por una ventana pantalla completa
                        if !wallpaper_occluded {
                            wallpaper_gpu.render(&mut frame, size, &[damage]);
                            if let Some(blur) = blur_pipeline.as_mut().filter(|_| !desk_glass.is_empty()) {
                                let projection = *frame.projection();
                                let _ = frame.with_context(|gl| {
                                    for tile in &desk_glass {
                                        blur.capture_background_region(gl, &projection, size, tile.scene.region(size));
                                        blur.render_control_center(gl, &projection, size, &tile.scene);
                                    }
                                });
                            }
                            if !lower_elements.is_empty() {
                                let _ =
                                    draw_render_elements(&mut frame, 1.0, &lower_elements, &[damage]);
                            }
                        }

                        let projection = *frame.projection();
                        if !wallpaper_occluded {
                        if let Some(ref mut blur) = blur_pipeline {
                                let _ = frame.with_context(|gl| {
                                    blur.capture_background(gl, &projection, size);
                                });
                            }
                        }

                        let is_pointer_grabbed = state
                            .seat
                            .get_pointer()
                            .map(|p| p.is_grabbed())
                            .unwrap_or(false);
                        if !is_pointer_grabbed {
                            state.snap_preview = None;
                            state.moving_window_surface = None;
                        }
                        let mut snap_preview_drawn = false;

                        // Dibujar la previsualización del menú Snap detrás de las ventanas.
                        // La vista previa por arrastre se dibuja después, justo antes de la ventana movida.
                        if !is_pointer_grabbed {
                            if let Some(preview) = snap_layouts_preview {
                                crate::blur::render_snap_preview_overlay(
                                    &mut frame,
                                    blur_pipeline.as_mut(),
                                    &projection,
                                    size,
                                    preview,
                                    output_geo.loc,
                                    1.0,
                                    win_phys_r,
                                );
                            }
                        }

                        // Hojas Abrir/Guardar: la ventana que las pidió se oscurece justo debajo de la hoja.
                        let sheet_dim_rects: std::collections::HashMap<
                            smithay::backend::renderer::element::Id,
                            Rectangle<i32, Physical>,
                        > = state
                            .live_sheet_parents()
                            .into_iter()
                            .filter_map(|(sheet, parent)| {
                                let parent_id = smithay::backend::renderer::element::Id::from_wayland_resource(&parent);
                                let rect = window_render_data
                                    .iter()
                                    .find(|w| w.0 == parent_id)
                                    .map(|w| w.6)?;
                                Some((smithay::backend::renderer::element::Id::from_wayland_resource(&sheet), rect))
                            })
                            .collect();

                        // 2. Renderizar superficies de cada ventana con sus sombras proyectadas, desenfoque de fondo y esquinas squircle
                        for (
                            idx,
                            (
                                root_id,
                                win_elems,
                                _popups,
                                _popup_shadow_rects,
                                should_round,
                                is_active,
                                win_rect,
                                _content_offset,
                                _content_size,
                                is_firefox,
                                is_translucent,
                                transition_clip,
                                ssd_elem,
                                is_maximized,
                                is_branches,
                                is_full_translucent,
                                window_tone,
                                ),
                        ) in window_render_data.iter().enumerate()
                        {
                            if app_switcher_deck_frame.is_some() || win_elems.is_empty() {
                                continue;
                            }

                            // Dibujar la previsualización de ajuste (Snap Preview) INMEDIATAMENTE ANTES
                            // de la ventana activa que se está arrastrando, de modo que la ventana quede POR ENCIMA
                            if !snap_preview_drawn && is_pointer_grabbed {
                                let is_target_window = state.moving_window_surface.as_ref().map_or(
                                idx == window_render_data.len() - 1,
                                |moving_surf| {
                                    let moving_id = smithay::backend::renderer::element::Id::from_wayland_resource(moving_surf);
                                    *root_id == moving_id
                                },
                            );
                                if is_target_window {
                                    if let Some(preview) = state.snap_preview {
                                        crate::blur::render_snap_preview_overlay(
                                            &mut frame,
                                            blur_pipeline.as_mut(),
                                            &projection,
                                            size,
                                            preview,
                                            output_geo.loc,
                                            1.0,
                                            win_phys_r,
                                        );
                                    }
                                    snap_preview_drawn = true;
                                }
                            }

                            let is_body_occluded = body_occluded[idx];
                            let is_shadow_occluded = shadow_occluded[idx];

                            if !is_body_occluded {
                                visible_surface_ids.insert(root_id.clone());
                            }

                            if let Some(parent_rect) = sheet_dim_rects.get(root_id) {
                                if let Some(ref mut blur) = blur_pipeline {
                                    let r = win_phys_r.unwrap_or(0) as f32;
                                    let _ = frame.with_context(|gl| {
                                        blur.render_squircle_tint(
                                            gl,
                                            &projection,
                                            size,
                                            *parent_rect,
                                            r,
                                            [0.0, 0.0, 0.0, 0.22],
                                            0.0,
                                            [0.0; 4],
                                        );
                                    });
                                }
                            }

                            // Doblada mientras se arrastra o vibra, con su sombra y su cristal.
                            if jelly_frame.draw(
                                root_id,
                                &state.stage.painter,
                                &mut frame,
                                &projection,
                                size,
                                blur_pipeline.as_mut(),
                            ) {
                                continue;
                            }

                            // 2.1. SOMBRA PROYECTADA (Window Drop Shadow con Squircle SDF n=4.2)
                            // Se dibuja para ventanas no en pantalla completa inmediatamente antes de su superficie
                            if *should_round && !is_shadow_occluded {
                                if let (Some(r), Some(ref shadow)) =
                                    (win_phys_r, shadow_pipeline.as_ref())
                                {
                                    let _ = frame.with_context(|gl| {
                                        shadow.render_shadow(
                                            gl,
                                            &projection,
                                            *win_rect,
                                            r as f32,
                                            *is_active,
                                            1.0,
                                        );
                                    });
                                }
                            }

                            // 2.1.5. CRISTAL DE LAS VENTANAS TRANSLÚCIDAS (barra lateral o ventana entera)
                            if let Some(tone) = window_tone.filter(|_| !is_body_occluded) {
                        if let Some(ref mut blur) = blur_pipeline {
                                    let corner_radius = if *should_round {
                                        win_phys_r.unwrap_or(0) as f32
                                    } else {
                                        0.0
                                    };
                                    let blur_rect = super::translucent_window_blur_rect(
                                        *win_rect,
                                        *is_branches,
                                        *is_translucent,
                                        *is_full_translucent,
                                        win_phys_r,
                                        1.0,
                                    );
                                    let glass = crate::cc_glass::WindowGlass {
                                        src: blur_rect,
                                        dst: blur_rect,
                                        radius: corner_radius,
                                        scale: 1.0 as f32,
                                        tone,
                                        alpha: 1.0,
                                    };
                                    let screen_size = size;
                                    let _ = frame.with_context(|gl| {
                                        blur.capture_background_region(
                                            gl,
                                            &projection,
                                            screen_size,
                                            blur_rect,
                                        );
                                        blur.render_window_glass(gl, &projection, screen_size, &glass);
                                    });
                                }
                            }

                            // 2.2. SUPERFICIES DE LA VENTANA (con respaldo 1:1 durante SnapTransition y recorte Squircle)
                            let needs_transition_backdrop = transition_clip.is_some_and(|c| {
                                c.size.w < win_rect.size.w
                                    || (c.loc.y + c.size.h) < (win_rect.loc.y + win_rect.size.h)
                            });
                            if needs_transition_backdrop && !is_body_occluded {
                                let corner_radius = if *should_round {
                                    win_phys_r.unwrap_or(0) as f32
                                } else {
                                    0.0
                                };
                                crate::blur::render_snap_transition_backdrop(
                                    &mut frame,
                                    blur_pipeline.as_mut(),
                                    &projection,
                                    size,
                                    *win_rect,
                                    corner_radius,
                                    idx > 0,
                                    *is_translucent,
                                    super::glass_sidebar_width(*win_rect, *is_translucent, *is_branches, *is_full_translucent, 1.0),
                                    is_dark_theme,
                                    );
                            }
                            if !is_body_occluded {
                                crate::window_corners::render_window_elements(
                                    &mut frame,
                                    1.0,
                                    &[damage],
                                    window_squircle_shader.as_ref(),
                                    None,
                                    root_id,
                                    win_elems,
                                    ssd_elem.as_ref(),
                                    *win_rect,
                                    win_phys_r,
                                    *should_round,
                                    *is_firefox,
                                    if *is_maximized {
                                        crate::window_corners::WindowBorder::NONE
                                    } else {
                                        super::window_border(*win_rect, *window_tone, *is_branches, *is_full_translucent, 1.0)
                                    },
                                    *transition_clip,
                                    None,
                                );
                                if *is_translucent
                                    && !*is_maximized
                                {
                                    if let Some(blur) = blur_pipeline.as_mut() {
                                        let sidebar = super::translucent_window_highlight_clip(
                                            *win_rect,
                                            *is_branches,
                                            *is_full_translucent,
                                            1.0,
                                        );
                                        let highlight_r = if *should_round {
                                            win_phys_r.unwrap_or(0) as f32
                                        } else {
                                            0.0
                                        };
                                        let _ = frame.with_context(|gl| {
                                            blur.render_glass_highlight_clipped(
                                                gl,
                                                &projection,
                                                size,
                                                *win_rect,
                                                sidebar,
                                                highlight_r,
                                                4.2,
                                                1.0,
                                                is_dark_theme,
                                                super::has_thin_rim(*window_tone, sidebar.is_some()),
                                            );
                                        });
                                    }
                                }
                            }
                        }

                        // Si no se dibujó antes (por ejemplo, si no hay ventanas en este monitor), dibujarlo sobre el fondo
                        if !snap_preview_drawn && is_pointer_grabbed {
                            if let Some(preview) = state.snap_preview {
                                crate::blur::render_snap_preview_overlay(
                                    &mut frame,
                                    blur_pipeline.as_mut(),
                                    &projection,
                                    size,
                                    preview,
                                    output_geo.loc,
                                    1.0,
                                    win_phys_r,
                                );
                            }
                        }

                        // Organizador visual: la franja y las ventanas que van o vienen de ella.
                        if !stage_frame.is_empty() {
                            crate::stage_draw::draw(
                                &state.stage.painter,
                                &mut frame,
                                &projection,
                                size,
                                &[damage],
                                blur_pipeline.as_mut(),
                                &stage_frame,
                            );
                        }

                        // Marco oscuro del escritorio a la vista: sobre las ventanas y bajo la barra y el Dock.
                        if let Some(edge) =
                            state.show_desktop.edge_frame(&output.name(), size, 1.0)
                        {
                            let corners = phys_r.and_then(|r| squircle_corner_cache.get(&r));
                            if let Err(e) = edge.draw(&mut frame, corners) {
                                warn!("Marco del escritorio: {e:?}");
                            }
                        }

                        // Cristal del Centro de Control de este fotograma (ver `cc_glass`).
                        let mut cc_scene: Option<crate::cc_glass::Scene> = None;
                        let mut nc_scene: Option<crate::cc_glass::Scene> = None;
                        // 2. Aplicar desenfoque de fondo Dual Kawase por GPU a las capas y popups translúcidos
                        if !blur_init_attempted {
                            blur_init_attempted = true;
                            blur_pipeline = frame
                                .with_context(|gl| crate::blur::GaussianBlur::new(gl))
                                .ok()
                                .flatten();
                        }

                        if let Some(ref mut blur) = blur_pipeline {
                            let screen_size = size;
                            // Globos de notificación que dejan su cristal en manos del compositor.
                            let mut banner_cards: Vec<(
                                Rectangle<i32, Physical>,
                                &[malus_de_common::ipc::GlassRegion],
                            )> = Vec::new();
                            let mut layer_blur_items: Vec<(
                                Rectangle<i32, Physical>,
                                f32,
                                bool,
                                u8,
                            )> = Vec::new();
                            for (_, rect) in &canopy_backdrop_elements {
                                layer_blur_items.push((*rect, 26.0, false, 0));
                            }
                            let mut cc_refract_items: Vec<(
                                Rectangle<i32, Physical>,
                                f32,
                                bool,
                                f32,
                            )> = Vec::new();
                            // (rect, bordes emplumados, opacidad, escala del radio del desenfoque)
                            let mut feathered_backdrops: Vec<(
                                Rectangle<i32, Physical>,
                                [f32; 4],
                                f32,
                                f32,
                            )> = Vec::new();
                            let mut nc_glass_items: Vec<(
                                Rectangle<i32, Physical>,
                                f32,
                                bool,
                                Option<f32>,
                                f32,
                            )> = Vec::new();
                            for surface in layer_map.layers() {
                                if matches!(surface.layer(), Layer::Top | Layer::Overlay) {
                                    if has_fullscreen_window && surface.layer() == Layer::Top {
                                        continue;
                                    }
                                    let ns = surface.namespace();
                                    if crate::state::is_top_bar_namespace(&ns) {
                                        continue;
                                    }
                                    if ns == "malus-control-center" {
                                        if let Some(geo) = layer_map.layer_geometry(surface) {
                                            let base: Rectangle<i32, Physical> =
                                                geo.to_physical_precise_round(1.0);
                                            let visible_w = (screen_size.w - base.loc.x)
                                                .clamp(0, base.size.w.max(0));
                                            let visible_frac = (visible_w as f32
                                                / base.size.w.max(1) as f32)
                                                .clamp(0.0, 1.0);
                                            if blur.has_control_center_glass()
                                            {
                                                cc_scene = crate::cc_glass::Scene::build(
                                                    base,
                                                    &state.control_center_glass_regions,
                                                    state.control_center_reveal,
                                                    visible_frac,
                                                    1.0,
                                                    1.0,
                                                )
                                                    .map(|scene| scene.zoomed(super::control_center_pivot(base, screen_size), state.control_center_zoom));
                                                continue;
                                            }
                                            // Fundido de entrada/salida (telón y tarjetas) que anima la barra superior.
                                            let (cc_backdrop_a, cc_tiles_a, _) = state.control_center_reveal;
                                            // Telón: se extiende un poco más allá de los bordes izquierdo e
                                            // inferior del Centro de Control (el degradado no cambia).
                                            let bx0 = (base.loc.x - crate::blur::CC_BACKDROP_PAD_LEFT_PT as i32).max(0);
                                            let by0 = 0;
                                            let bx1 = screen_size.w;
                                            let bottom = crate::cc_glass::Scene::plain_veil_bottom(
                                                base,
                                                &state.control_center_glass_regions,
                                                1.0,
                                            );
                                            let by1 = (bottom + crate::blur::CC_BACKDROP_PAD_BOTTOM_PT as i32)
                                                .min(screen_size.h);
                                            if visible_frac * cc_backdrop_a > 0.01 && bx1 > bx0 && by1 > by0 {
                                                feathered_backdrops.push((
                                                    Rectangle::new(
                                                        Point::from((bx0, by0)),
                                                        smithay::utils::Size::from((
                                                            bx1 - bx0,
                                                            by1 - by0,
                                                        )),
                                                    ),
                                                    [124.0, 0.0, 0.0, 178.0],
                                                    0.94 * visible_frac * cc_backdrop_a.sqrt(),
                                                    // El desenfoque del telón crece de forma gradual al abrir.
                                                    cc_backdrop_a,
                                                ));
                                            }
                                            if visible_frac * cc_tiles_a > 0.01 {
                                                for r in &state.control_center_glass_regions {
                                                    if !r.is_plain_glass() {
                                                        continue;
                                                    }
                                                    let rect = Rectangle::new(
                                                        Point::from((
                                                            base.loc.x + r.x,
                                                            base.loc.y + r.y,
                                                        )),
                                                        smithay::utils::Size::from((
                                                            r.width, r.height,
                                                        )),
                                                    );
                                                    let eff_r = r
                                                        .radius
                                                        .min(r.width as f32 * 0.5)
                                                        .min(r.height as f32 * 0.5);
                                                    cc_refract_items.push((
                                                        rect,
                                                        eff_r,
                                                        r.is_capsule,
                                                        visible_frac,
                                                    ));
                                                }
                                            }
                                        }
                                        continue;
                                    }
                                    if matches!(
                                        ns.as_ref(),
                                        "malus-notifications"
                                            | crate::shelf::NAMESPACE
                                            | "malus-onscreen-keyboard"
                                    )
                                        && blur.has_control_center_glass()
                                    {
                                        if let Some((geo, cards)) = layer_map
                                            .layer_geometry(surface)
                                            .zip(state.banner_glass(surface.wl_surface()))
                                        {
                                            banner_cards.push((geo.to_physical_precise_round(1.0), cards));
                                            continue;
                                        }
                                    }
                                    if ns == "malus-notification-center" {
                                        if let Some(geo) = layer_map.layer_geometry(surface) {
                                            let base: Rectangle<i32, Physical> =
                                                geo.to_physical_precise_round(1.0);
                                            if blur.has_control_center_glass() {
                                                nc_scene = crate::cc_glass::Scene::notifications(
                                                    base,
                                                    &state.notification_center_glass_regions,
                                                    1.0,
                                                    malus_de_common::config::is_dark_mode_active(),
                                                );
                                                continue;
                                            }
                                            // Sin los shaders: telón y cristal corrientes alrededor de la lista.
                                            let list = crate::cc_glass::Scene::notification_list_rect(
                                                base,
                                                &state.notification_center_glass_regions,
                                                1.0,
                                            );
                                            let visible_w = (screen_size.w - list.loc.x).clamp(0, list.size.w);
                                            let visible_frac = visible_w as f32 / list.size.w.max(1) as f32;
                                            let bx0 = (list.loc.x - 112).max(0);
                                            let by0 = 0;
                                            let bx1 = screen_size.w;
                                            let by1 = (list.loc.y + list.size.h + 165)
                                                .min(screen_size.h);
                                            if visible_frac > 0.01 && bx1 > bx0 && by1 > by0 {
                                                feathered_backdrops.push((
                                                    Rectangle::new(
                                                        Point::from((bx0, by0)),
                                                        smithay::utils::Size::from((
                                                            bx1 - bx0,
                                                            by1 - by0,
                                                        )),
                                                    ),
                                                    [124.0, 0.0, 0.0, 178.0],
                                                    0.94 * visible_frac,
                                                    1.0,
                                                ));
                                            }
                                            if visible_frac > 0.01 {
                                                for r in &state.notification_center_glass_regions {
                                                    if r.width < 4 || r.height < 4 || r.fade >= 0.5 {
                                                        continue;
                                                    }
                                                    let rect = Rectangle::new(
                                                        Point::from((
                                                            base.loc.x + r.x,
                                                            base.loc.y + r.y,
                                                        )),
                                                        smithay::utils::Size::from((
                                                            r.width, r.height,
                                                        )),
                                                    );
                                                    let eff_r = r
                                                        .radius
                                                        .min(r.width as f32 * 0.5)
                                                        .min(r.height as f32 * 0.5);
                                                    nc_glass_items.push((
                                                        rect,
                                                        eff_r,
                                                        r.is_capsule,
                                                        r.exponent,
                                                        visible_frac,
                                                    ));
                                                }
                                            }
                                        }
                                        continue;
                                    }
                                    if let Some(geo) = layer_map.layer_geometry(surface) {
                                        let dock_radius = state.dock_cfg.dock_corner_radius();
                                        let radius = match ns.as_ref() {
                                            "malus-dock" | "malus-dock-secondary" => dock_radius,
                                            "malus-lock" => 0.0,
                                            "malus-canopy-controls"
                                            | "malus-canopy-input"
                                            | "malus-canopy-apps"
                                            | "malus-canopy-files" => 27.0,
                                            "malus-notifications" => {
                                                crate::media_keys::NOTIFICATION_CORNER_RADIUS as f32
                                            }
                                            _ => 0.0,
                                        };
                                        if radius > 0.0 || crate::state::is_dock_namespace(&ns) {
                                            let is_canopy_comp = matches!(
                                                ns.as_ref(),
                                                "malus-canopy-controls"
                                                    | "malus-canopy-input"
                                                    | "malus-canopy-apps"
                                                    | "malus-canopy-files"
                                            );
                                            let is_notification = ns == "malus-notifications";
                                            let phys_rect = if crate::state::is_dock_namespace(&ns) {
                                                if !state.dock_cfg.effective_blur_enabled()
                                                    && !state
                                                        .dock_cfg
                                                        .effective_refraction_enabled()
                                                {
                                                    continue;
                                                }
                                                let root_id =
                                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                                    surface.wl_surface(),
                                                );
                                                let Some(rect) = dock_clip_roots
                                                    .iter()
                                                    .find(|(id, _)| *id == root_id)
                                                    .map(|(_, rect)| *rect)
                                                else {
                                                    continue;
                                                };
                                                rect
                                            } else {
                                                let rect = geo.to_physical_precise_round(1.0);
                                                if is_canopy_comp {
                                                    super::canopy_component_blur_rect(rect, 1.0)
                                                } else if is_notification {
                                                    Rectangle::new(
                                                        Point::from((
                                                            rect.loc.x + 8,
                                                            rect.loc.y + 8,
                                                        )),
                                                        smithay::utils::Size::from((
                                                            (rect.size.w - 8).max(0),
                                                            (rect.size.h - 8).max(0),
                                                        )),
                                                    )
                                                } else {
                                                    rect
                                                }
                                            };
                                            if phys_rect.size.w > 0 && phys_rect.size.h > 0 {
                                                let effective_radius = if is_notification {
                                                    radius
                                                        .min(phys_rect.size.w as f32 * 0.5)
                                                        .min(phys_rect.size.h as f32 * 0.5)
                                                } else {
                                                    radius
                                                };
                                                let shadow_kind: u8 = if crate::state::is_dock_namespace(&ns) {
                                                    3
                                                } else if is_notification {
                                                    1
                                                } else {
                                                    0
                                                };
                                                layer_blur_items.push((
                                                    phys_rect,
                                                    effective_radius,
                                                    is_canopy_comp,
                                                    shadow_kind,
                                                ));
                                            }
                                        }
                                    }
                                }
                            }

                            let banner_scene = crate::cc_glass::Scene::banners(
                                &banner_cards,
                                screen_size,
                                1.0,
                                malus_de_common::config::is_dark_mode_active(),
                            );
                            if !layer_blur_items.is_empty()
                                || cc_scene.is_some()
                                || nc_scene.is_some()
                                || banner_scene.is_some()
                                || !cc_refract_items.is_empty()
                                || !feathered_backdrops.is_empty()
                                || !nc_glass_items.is_empty()
                            {
                                let mut min_x = i32::MAX;
                                let mut min_y = i32::MAX;
                                let mut max_x = i32::MIN;
                                let mut max_y = i32::MIN;
                                for (rect, _, _, _) in &layer_blur_items {
                                    min_x = min_x.min(rect.loc.x);
                                    min_y = min_y.min(rect.loc.y);
                                    max_x = max_x.max(rect.loc.x + rect.size.w);
                                    max_y = max_y.max(rect.loc.y + rect.size.h);
                                }
                                for scene in cc_scene.iter().chain(&nc_scene).chain(&banner_scene) {
                                    let rect = scene.region(screen_size);
                                    min_x = min_x.min(rect.loc.x);
                                    min_y = min_y.min(rect.loc.y);
                                    max_x = max_x.max(rect.loc.x + rect.size.w);
                                    max_y = max_y.max(rect.loc.y + rect.size.h);
                                }
                                for (rect, _, _, _) in &cc_refract_items {
                                    min_x = min_x.min(rect.loc.x);
                                    min_y = min_y.min(rect.loc.y);
                                    max_x = max_x.max(rect.loc.x + rect.size.w);
                                    max_y = max_y.max(rect.loc.y + rect.size.h);
                                }
                                for (rect, _, _, _) in &feathered_backdrops {
                                    min_x = min_x.min(rect.loc.x);
                                    min_y = min_y.min(rect.loc.y);
                                    max_x = max_x.max(rect.loc.x + rect.size.w);
                                    max_y = max_y.max(rect.loc.y + rect.size.h);
                                }
                                for (rect, _, _, _, _) in &nc_glass_items {
                                    min_x = min_x.min(rect.loc.x);
                                    min_y = min_y.min(rect.loc.y);
                                    max_x = max_x.max(rect.loc.x + rect.size.w);
                                    max_y = max_y.max(rect.loc.y + rect.size.h);
                                }
                                let clamped_min_x = min_x.clamp(0, screen_size.w);
                                let clamped_min_y = min_y.clamp(0, screen_size.h);
                                let clamped_max_x = max_x.clamp(0, screen_size.w);
                                let clamped_max_y = max_y.clamp(0, screen_size.h);
                                let capture_region = Rectangle::new(
                                    (clamped_min_x, clamped_min_y).into(),
                                    (
                                        (clamped_max_x - clamped_min_x).max(0),
                                        (clamped_max_y - clamped_min_y).max(0),
                                    )
                                        .into(),
                                );
                                let _ = frame.with_context(|gl| {
                                    if cc_scene.is_some() {
                                        blur.render_control_center_edit_dim(
                                            gl,
                                            &projection,
                                            screen_size,
                                            state.control_center_editing * state.control_center_reveal.0,
                                        );
                                    }
                                    blur.capture_background_region(
                                        gl,
                                        &projection,
                                        screen_size,
                                        capture_region,
                                    );
                                    // Brillo del fondo de las tarjetas: ajusta su tinte de legibilidad.
                                    if (cc_scene.is_some() || !cc_refract_items.is_empty())
                                        && crate::backdrop_luma::due(crate::backdrop_luma::Glass::ControlCenter)
                                    {
                                        let bounds = cc_refract_items
                                            .iter()
                                            .map(|(rect, _, _, _)| *rect)
                                            .chain(cc_scene.as_ref().map(|s| s.anchor))
                                            .reduce(|a, b| a.merge(b));
                                        if let Some(luma) = bounds
                                            .and_then(|b| blur.sample_luma(gl, &projection, screen_size, b))
                                        {
                                            crate::backdrop_luma::record(crate::backdrop_luma::Glass::ControlCenter, luma);
                                            if let Some(v) = crate::backdrop_luma::take_control_center_broadcast() {
                                                state.ipc_broadcaster.broadcast(
                                                    &malus_de_common::ipc::IpcMessage::BackdropLuminance {
                                                            control_center: v,
                                                            vibrant_text: state.cc_glass_ready,
                                                        },
                                                );
                                            }
                                        }
                                    }
                                    if let Some(scene) = &cc_scene {
                                        blur.render_control_center(gl, &projection, screen_size, scene);
                                    }
                                    if let Some(scene) = &nc_scene {
                                        if cc_scene.is_some() {
                                            // Uno se abre mientras el otro se va: que este vea lo ya dibujado.
                                            blur.capture_background_region(
                                                gl,
                                                &projection,
                                                screen_size,
                                                scene.region(screen_size),
                                            );
                                        }
                                        blur.render_control_center(gl, &projection, screen_size, scene);
                                    }
                                    if let Some(scene) = &banner_scene {
                                        if cc_scene.is_some() || nc_scene.is_some() {
                                            blur.capture_background_region(
                                                gl,
                                                &projection,
                                                screen_size,
                                                scene.region(screen_size),
                                            );
                                        }
                                        blur.render_control_center(gl, &projection, screen_size, scene);
                                    }
                                    let radial_shadow_strength =
                                        if malus_de_common::config::is_dark_mode_active() {
                                            0.38
                                        } else {
                                            0.30
                                        };
                                    for (backdrop_rect, feather_edges, opacity, spread) in
                                        feathered_backdrops
                                    {
                                        blur.set_blur_spread(spread);
                                        blur.render_feathered_captured_blur(
                                            gl,
                                            &projection,
                                            screen_size,
                                            backdrop_rect,
                                            feather_edges,
                                            opacity,
                                            radial_shadow_strength,
                                        );
                                    }
                                    blur.set_blur_spread(1.0);
                                    for (phys_rect, radius, is_round, shadow_kind) in
                                        layer_blur_items
                                    {
                                        if shadow_kind == 1 {
                                            if let Some(shadow) = shadow_pipeline.as_ref() {
                                                shadow.render_menu_shadow_alpha_with_exponent(
                                                    gl,
                                                    &projection,
                                                    phys_rect,
                                                    radius,
                                                    crate::media_keys::NOTIFICATION_CORNER_EXPONENT as f32,
                                                    1.0,
                                                    1.0,
                                                );
                                            }
                                        }
                                        if is_round {
                                            blur.render_captured_blur_round(
                                                gl,
                                                &projection,
                                                screen_size,
                                                phys_rect,
                                                radius,
                                            );
                                        } else if shadow_kind == 3 {
                                            let (dock_r_top, dock_r_bot) =
                                                state.dock_cfg.dock_corner_radii();
                                            if state.dock_cfg.effective_refraction_enabled() {
                                                blur.render_dock_refraction_blur_with_radii(
                                                    gl,
                                                    &projection,
                                                    screen_size,
                                                    phys_rect,
                                                    dock_r_top,
                                                    dock_r_bot,
                                                    malus_de_common::config::DOCK_SQUIRCLE_EXPONENT,
                                                    1.0,
                                                    state.dock_cfg.clamped_refraction_intensity(),
                                                    true,
                                                );
                                            } else {
                                                blur.render_blur_with_radii(
                                                    gl,
                                                    &projection,
                                                    screen_size,
                                                    phys_rect,
                                                    dock_r_top,
                                                    dock_r_bot,
                                                    malus_de_common::config::DOCK_SQUIRCLE_EXPONENT,
                                                    true,
                                                );
                                            }
                                        } else if shadow_kind == 1 {
                                            blur.render_refraction_blur_with_exponent_alpha(
                                                gl,
                                                &projection,
                                                screen_size,
                                                phys_rect,
                                                radius,
                                                crate::media_keys::NOTIFICATION_CORNER_EXPONENT
                                                    as f32,
                                                1.0,
                                                malus_de_common::config::NOTIFICATIONS_LENS,
                                                true,
                                                1.0,
                                            );
                                        } else {
                                            blur.render_captured_blur(
                                                gl,
                                                &projection,
                                                screen_size,
                                                phys_rect,
                                                radius,
                                            );
                                        }
                                    }
                                    // Tarjetas del Centro de Control: cuerpo esmerilado (~9 pt) y lente de borde más ancha y marcada.
                                    // La lente crece desde 0 al abrir y se apaga al cerrar (animación por capas).
                                    let cc_lens_t = state.control_center_reveal.2;
                                    let cc_lens = crate::blur::cc_tile_lens_morph(cc_lens_t);
                                    blur.set_refract_frost(
                                        (crate::blur::CC_TILE_BODY_BLUR_PT * cc_lens.min(1.0)).max(0.05),
                                        crate::blur::CC_TILE_LENS_GAIN,
                                    );
                                    // Morph de cristal líquido: tamaño final desde el inicio; cambia cómo se deforma el fondo.
                                    let cc_morph_t = state.control_center_reveal.1;
                                    for (phys_rect, radius, is_capsule, vis_alpha) in
                                        cc_refract_items
                                    {
                                        let exp = if is_capsule { 2.0 } else { 4.2 };
                                        let morph_a = crate::blur::cc_tile_glass_alpha(cc_morph_t);
                                        let vis_alpha = vis_alpha * morph_a;
                                        if let Some(shadow) = shadow_pipeline.as_ref() {
                                            shadow.render_menu_shadow_alpha_with_exponent(
                                                gl,
                                                &projection,
                                                phys_rect,
                                                radius,
                                                exp,
                                                1.0,
                                                0.85 * vis_alpha,
                                            );
                                        }
                                        blur.render_refraction_blur_with_exponent_alpha(
                                            gl,
                                            &projection,
                                            screen_size,
                                            phys_rect,
                                            radius,
                                            exp,
                                            1.0,
                                            (malus_de_common::config::CONTROL_CENTER_LENS * cc_lens).max(0.002),
                                            true,
                                            vis_alpha.powf(0.6),
                                        );
                                    }
                                    blur.set_refract_frost(0.0, 1.0);
                                    for (phys_rect, radius, is_capsule, custom_exp, vis_alpha) in
                                        nc_glass_items
                                    {
                                        let exp = if is_capsule {
                                            2.0
                                        } else {
                                            custom_exp.unwrap_or(
                                                crate::media_keys::NOTIFICATION_CORNER_EXPONENT
                                                    as f32,
                                            )
                                        };
                                        if let Some(shadow) = shadow_pipeline.as_ref() {
                                            shadow.render_menu_shadow_alpha_with_exponent(
                                                gl,
                                                &projection,
                                                phys_rect,
                                                radius,
                                                exp,
                                                1.0,
                                                (if is_capsule { 0.45 } else { 0.58 }) * vis_alpha,
                                            );
                                        }
                                        blur.render_refraction_blur_with_exponent_alpha(
                                            gl,
                                            &projection,
                                            screen_size,
                                            phys_rect,
                                            radius,
                                            exp,
                                            1.0,
                                            malus_de_common::config::NOTIFICATIONS_LENS,
                                            true,
                                            vis_alpha.powf(0.6),
                                        );
                                    }
                                });
                            }
                        }

                        for (elements, rect) in &canopy_backdrop_elements {
                            for elem in elements {
                                if let Some(shader) = window_squircle_shader.as_ref() {
                                    let elem_geo = elem.geometry(Scale::from(1.0));
                                    shader.apply_clip_to_frame(
                                        &mut frame,
                                        elem_geo.size,
                                        rect.loc - elem_geo.loc,
                                        rect.size,
                                        26,
                                    );
                                }
                                let _ = draw_render_elements(
                                    &mut frame,
                                    1.0,
                                    std::slice::from_ref(elem),
                                    &[damage],
                                );
                                frame.clear_tex_program_override();
                            }
                        }

                        if let Some(shadow) = shadow_pipeline.as_ref() {
                            let _ = frame.with_context(|gl| {
                                for rect in &canopy_shadow_rects {
                                    shadow.render_shadow(gl, &projection, *rect, 26.0, true, 1.0);
                                }
                            });
                        }

                        let menu_radius = super::POPUP_MENU_CORNER_RADIUS_LOGICAL.round() as i32;
                        // 3. Renderizar menús contextuales y popups de ventanas en orden back-to-front
                        // con su propia sombra antes de cada popup para que los submenús queden por delante.
                        let draw_window_menus = |frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>, blur_pipeline: &mut Option<crate::blur::GaussianBlur>| {
                            for (idx, (_, _, popups, ..)) in
                                window_render_data.iter().enumerate()
                            {
                                if app_switcher_deck_frame.is_some() || body_occluded[idx] {
                                    continue;
                                }
                                for (popup_elems, popup_rect, popup_effects_enabled, popup_arrow) in popups {
                                    let popup_r = match popup_arrow {
                                        Some(arrow) => arrow
                                            .radius
                                            .min(popup_rect.size.w as f32 * 0.5)
                                            .min(popup_rect.size.h as f32 * 0.5),
                                        None => super::window_popup_corner_radius(
                                            *popup_rect,
                                            win_phys_r,
                                            1.0,
                                        ),
                                    };
                                    let popup_r_i32 = popup_r.round() as i32;
                                    if let Some(arrow) = popup_arrow.filter(|a| a.glass) {
                                        super::draw_menu_glass(
                                            frame,
                                            blur_pipeline.as_mut(),
                                            shadow_pipeline.as_ref(),
                                            &projection,
                                            size,
                                            *popup_rect,
                                            popup_r,
                                            arrow.outline,
                                            1.0,
                                            is_dark_theme,
                                            1.0,
                                            1.0,
                                        );
                                    } else if *popup_effects_enabled {
                                        if let Some(blur) = blur_pipeline.as_mut() {
                                            let _ = frame.with_context(|gl| {
                                                blur.render_blur(
                                                    gl,
                                                    &projection,
                                                    size,
                                                    *popup_rect,
                                                    popup_r,
                                                );
                                            });
                                        }
                                        if let Some(shadow) = shadow_pipeline.as_ref() {
                                            let _ = frame.with_context(|gl| {
                                                shadow.render_menu_shadow(
                                                    gl,
                                                    &projection,
                                                    *popup_rect,
                                                    popup_r,
                                                    1.0,
                                                );
                                            });
                                        }
                                    }

                                    for elem in popup_elems.iter().rev() {
                                        let apply_clip = *popup_effects_enabled && popup_r_i32 > 0;
                                        if apply_clip {
                                            if let Some(shader) = window_squircle_shader.as_ref() {
                                                let elem_geo = elem.geometry(Scale::from(1.0));
                                                shader.apply_clip_to_frame(
                                                    frame,
                                                    elem_geo.size,
                                                    popup_rect.loc - elem_geo.loc,
                                                    popup_rect.size,
                                                    popup_r_i32,
                                                );
                                            }
                                        }
                                        let _ = draw_render_elements(
                                            frame,
                                            1.0,
                                            std::slice::from_ref(elem),
                                            &[damage],
                                        );
                                        if apply_clip {
                                            frame.clear_tex_program_override();
                                        }
                                        // El pico queda fuera del cuerpo recortado: su franja, sin recorte.
                                        if let Some(strip) = popup_arrow
                                            .map(|a| a.strip)
                                            .and_then(|s| s.intersection(damage))
                                        {
                                            let _ = draw_render_elements(
                                                frame,
                                                1.0,
                                                std::slice::from_ref(elem),
                                                &[strip],
                                            );
                                        }
                                    }
                                    if *popup_effects_enabled && popup_arrow.is_none() {
                                        if let Some(blur) = blur_pipeline.as_mut() {
                                            let _ = frame.with_context(|gl| {
                                                blur.render_glass_highlight(
                                                    gl,
                                                    &projection,
                                                    size,
                                                    *popup_rect,
                                                    popup_r,
                                                    4.2,
                                                    1.0,
                                                    is_dark_theme,
                                                );
                                            });
                                        }
                                    }
                                }
                            }
                        };

                        // 4. Renderizar capas superiores translúcidas (Dock, Top Bar, Popovers). Los menús de
                        // las ventanas van por delante del Dock y por detrás de lo demás.
                        if upper_elements.len() == dock_elements_len {
                            draw_window_menus(&mut frame, &mut blur_pipeline);
                        }
                        if !upper_elements.is_empty() {
                            for (idx, elem) in upper_elements.iter().enumerate() {
                                if idx == dock_elements_len {
                                    draw_window_menus(&mut frame, &mut blur_pipeline);
                                }
                                let dock_rect = dock_clip_roots
                                    .iter()
                                    .find(|(root_id, _)| *elem.id() == *root_id)
                                    .map(|(_, rect)| *rect);
                                let (dock_r_top, dock_r_bot) =
                                    state.dock_cfg.dock_corner_radii();
                                if let (Some(rect), Some(shadow)) =
                                    (dock_rect, shadow_pipeline.as_ref())
                                {
                                    let _ = frame.with_context(|gl| {
                                        shadow.render_dock_shadow_radii(
                                            gl,
                                            &projection,
                                            rect,
                                            dock_r_top,
                                            dock_r_bot,
                                            1.0,
                                        );
                                    });
                                }
                                let editor = editor_root.as_ref().filter(|editor| editor.is(elem.id()));
                                if let (Some(editor), Some(blur)) = (editor, blur_pipeline.as_mut()) {
                                    super::draw_editor_panel(
                                        &mut frame,
                                        blur,
                                        shadow_pipeline.as_ref(),
                                        &projection,
                                        size,
                                        editor,
                                        1.0,
                                        is_dark_theme,
                                        (
                                            &state.control_gallery_glass,
                                            1.0,
                                        ),
                                    );
                                }
                                // Sin máscara: el cliente pinta el fondo del Dock ya en squircle.
                                let cc = cc_root.as_ref().filter(|(id, _)| id == elem.id());
                                let vibrant = cc_text_shader
                                    .as_ref()
                                    .filter(|_| {
                                        cc.is_some()
                                            || editor.is_some_and(|editor| editor.is_vibrant())
                                    });
                                if let Some(shader) = vibrant {
                                    shader.apply(&mut frame);
                                }
                                if let Some(editor) = editor {
                                    editor.draw(&mut frame, elem, 1.0, &[damage]);
                                } else if let Some((_, pivot)) = cc.filter(|_| state.control_center_zoom != 1.0) {
                                    super::draw_zoomed(&mut frame, elem, (*pivot, state.control_center_zoom), 1.0, &[damage]);
                                } else {
                                    let _ = draw_render_elements(
                                        &mut frame,
                                        1.0,
                                        std::slice::from_ref(elem),
                                        &[damage],
                                    );
                                }
                                if vibrant.is_some() {
                                    frame.clear_tex_program_override();
                                }
                            }
                        }
                        for scene in cc_scene.iter().chain(&nc_scene) {
                            if let Some(blur) = blur_pipeline.as_ref() {
                                let _ = frame.with_context(|gl| {
                                    blur.render_control_center_menu_bar_dim(
                                        gl,
                                        &projection,
                                        size,
                                        scene,
                                    );
                                });
                            }
                        }
                        for (popup_elems, popup_rect, is_submenu, glass, kind) in &dock_popups {
                            let is_frameless_fan = !*is_submenu
                                && (state.dock_folder_popup_open
                                    || state.dock_folder_popup_closing.is_some())
                                && state.dock_folder_popup_frameless;
                            if !is_frameless_fan {
                                let blur_rect = if *is_submenu {
                                    super::dock_submenu_blur_rect(*popup_rect, 1.0)
                                } else {
                                    super::dock_popover_blur_rect(*popup_rect, 1.0)
                                };
                                let dock_popup_radius = if *is_submenu {
                                    super::dock_submenu_corner_radius(blur_rect, 1.0)
                                } else {
                                    super::dock_popover_corner_radius(blur_rect, *kind, 1.0)
                                };
                                if *glass {
                                    let tail = (!*is_submenu)
                                        .then(|| state.dock_popup_tail_for(blur_rect, 1.0))
                                        .flatten()
                                        .and_then(|tail| tail.shadow_outline(blur_rect, 1.0));
                                    super::draw_menu_glass(
                                        &mut frame,
                                        blur_pipeline.as_mut(),
                                        shadow_pipeline.as_ref(),
                                        &projection,
                                        size,
                                        blur_rect,
                                        dock_popup_radius,
                                        tail,
                                        1.0,
                                        is_dark_theme,
                                        1.0,
                                        1.0,
                                    );
                                } else if let Some(blur) = blur_pipeline.as_mut() {
                                    let _ = frame.with_context(|gl| {
                                        blur.render_blur(
                                            gl,
                                            &projection,
                                            size,
                                            blur_rect,
                                            dock_popup_radius,
                                        );
                                    });
                                }
                                if let Some(shadow) = shadow_pipeline.as_ref().filter(|_| !*glass) {
                                    let _ = frame.with_context(|gl| {
                                        shadow.render_menu_shadow(
                                            gl,
                                            &projection,
                                            blur_rect,
                                            dock_popup_radius,
                                            1.0,
                                        );
                                    });
                                }
                            }

                            for elem in popup_elems.iter().rev() {
                                if !is_frameless_fan {
                                    if let Some(shader) = window_squircle_shader.as_ref() {
                                        let elem_geo = elem.geometry(Scale::from(1.0));
                                        shader.apply_clip_to_frame(
                                            &mut frame,
                                            elem_geo.size,
                                            popup_rect.loc - elem_geo.loc,
                                            popup_rect.size,
                                            8,
                                        );
                                    }
                                }
                                let _ = draw_render_elements(
                                    &mut frame,
                                    1.0,
                                    std::slice::from_ref(elem),
                                    &[damage],
                                );
                                frame.clear_tex_program_override();
                            }
                        }

                        for (popup_elems, popup_rect, shape) in &topbar_popups {
                            let topbar_popup_r =
                                super::topbar_popup_radius(*popup_rect, size, 1.0, shape.map(|s| s.radius));
                            let topbar_popup_r_i32 = topbar_popup_r.round() as i32;
                            if shape.is_some_and(|s| s.glass) {
                                super::draw_menu_glass(
                                    &mut frame,
                                    blur_pipeline.as_mut(),
                                    shadow_pipeline.as_ref(),
                                    &projection,
                                    size,
                                    *popup_rect,
                                    topbar_popup_r,
                                    None,
                                    1.0,
                                    is_dark_theme,
                                    1.0,
                                    1.0,
                                );
                            } else {
                                if let Some(blur) = blur_pipeline.as_mut() {
                                    let _ = frame.with_context(|gl| {
                                        blur.render_blur(
                                            gl,
                                            &projection,
                                            size,
                                            *popup_rect,
                                            topbar_popup_r,
                                        );
                                    });
                                }

                                if let Some(shadow) = shadow_pipeline.as_ref() {
                                    let _ = frame.with_context(|gl| {
                                        shadow.render_menu_shadow(
                                            gl,
                                            &projection,
                                            *popup_rect,
                                            topbar_popup_r,
                                            1.0,
                                        );
                                    });
                                }
                            }

                            for elem in popup_elems.iter().rev() {
                                if let Some(shader) = window_squircle_shader.as_ref() {
                                    let elem_geo = elem.geometry(Scale::from(1.0));
                                    shader.apply_clip_to_frame(
                                        &mut frame,
                                        elem_geo.size,
                                        popup_rect.loc - elem_geo.loc,
                                        popup_rect.size,
                                        topbar_popup_r_i32,
                                    );
                                }
                                let _ = draw_render_elements(
                                    &mut frame,
                                    1.0,
                                    std::slice::from_ref(elem),
                                    &[damage],
                                );
                                frame.clear_tex_program_override();
                            }
                            // El menú de cristal de malus-de-ui dibuja su propio reflejo.
                            if let Some(blur) = blur_pipeline.as_mut().filter(|_| shape.is_none()) {
                                let _ = frame.with_context(|gl| {
                                    blur.render_glass_highlight(
                                        gl,
                                        &projection,
                                        size,
                                        *popup_rect,
                                        topbar_popup_r,
                                        4.2,
                                        1.0,
                                        is_dark_theme,
                                    );
                                });
                            }
                        }

                        for (popup_elems, popup_rect) in &wallpaper_popups {
                            if let Some(blur) = blur_pipeline.as_mut() {
                                let _ = frame.with_context(|gl| {
                                    blur.render_blur(
                                        gl,
                                        &projection,
                                        size,
                                        *popup_rect,
                                        menu_radius as f32,
                                    );
                                });
                            }

                            if let Some(shadow) = shadow_pipeline.as_ref() {
                                let _ = frame.with_context(|gl| {
                                    shadow.render_menu_shadow(
                                        gl,
                                        &projection,
                                        *popup_rect,
                                        menu_radius as f32,
                                        1.0,
                                    );
                                });
                            }

                            for elem in popup_elems.iter().rev() {
                                if let Some(shader) = window_squircle_shader.as_ref() {
                                    let elem_geo = elem.geometry(Scale::from(1.0));
                                    shader.apply_clip_to_frame(
                                        &mut frame,
                                        elem_geo.size,
                                        popup_rect.loc - elem_geo.loc,
                                        popup_rect.size,
                                        menu_radius,
                                    );
                                }
                                let _ = draw_render_elements(
                                    &mut frame,
                                    1.0,
                                    std::slice::from_ref(elem),
                                    &[damage],
                                );
                                frame.clear_tex_program_override();
                            }
                            if let Some(blur) = blur_pipeline.as_mut() {
                                let _ = frame.with_context(|gl| {
                                    blur.render_glass_highlight(
                                        gl,
                                        &projection,
                                        size,
                                        *popup_rect,
                                        menu_radius as f32,
                                        4.2,
                                        1.0,
                                        is_dark_theme,
                                    );
                                });
                            }
                        }

                        // 5. Renderizar Canopy nativo del compositor (cristal y, encima, su contenido)
                        if let Some((
                            spot_rect,
                            ref mask_vec,
                            (mask_w, mask_h),
                            spot_alpha,
                            ref glass,
                            ref spot_elem,
                        )) = canopy_frame
                        {
                            if let Some(blur) = blur_pipeline.as_mut() {
                                super::draw_glass_backdrop(
                                    &mut frame,
                                    blur,
                                    &projection,
                                    size,
                                    spot_rect,
                                    (mask_vec.as_deref(), (mask_w, mask_h)),
                                    spot_alpha,
                                    glass.as_slice(),
                                );
                            }
                            let _ = draw_render_elements(
                                &mut frame,
                                1.0,
                                std::slice::from_ref(spot_elem),
                                &[damage],
                            );
                        }
                        if let Some(ref drag_elem) = canopy_drag_elem {
                            let _ = draw_render_elements(
                                &mut frame,
                                1.0,
                                std::slice::from_ref(drag_elem),
                                &[damage],
                            );
                        }

                        // Renderizar Screenshot UI nativa con curvas squircle y Dual-Kawase blur
                        if let Some(part) = state.active_screen_recording.as_ref().and_then(|s| s.rect) {
                            super::draw_recording_scrim(&mut frame, size, part);
                        }
                        if let Some(ui) = &screenshot_ui_frame {
                            super::draw_capture_ui(
                                &mut frame,
                                blur_pipeline.as_mut(),
                                &projection,
                                size,
                                ui,
                                &[damage],
                            );
                        }

                        // Renderizar menú flotante Snap Layouts (hover sobre maximizar estilo Windows 11)
                        if let Some((
                            snap_rect,
                            ref mask_vec,
                            (mask_w, mask_h),
                            snap_alpha,
                            ref glass,
                            ref snap_elem,
                        )) = snap_layouts_frame
                        {
                            if let Some(shadow) = shadow_pipeline.as_ref().filter(|_| glass.is_none()) {
                                let shadow_rect = crate::snap_layouts::shadow_body_rect(
                                    snap_rect,
                                    state.snap_layouts.active_tail_on_top(),
                                    1.0,
                                );
                                let _ = frame.with_context(|gl| {
                                    shadow.render_menu_shadow_alpha(
                                        gl,
                                        &projection,
                                        shadow_rect,
                                        crate::snap_layouts::POPUP_CORNER_RADIUS as f32,
                                        1.0,
                                        snap_alpha,
                                    );
                                });
                            }
                            if let Some(blur) = blur_pipeline.as_mut() {
                                super::draw_glass_backdrop(
                                    &mut frame,
                                    blur,
                                    &projection,
                                    size,
                                    snap_rect,
                                    (mask_vec.as_deref(), (mask_w, mask_h)),
                                    snap_alpha,
                                    glass.as_slice(),
                                );
                            }
                            let _ = draw_render_elements(
                                &mut frame,
                                1.0,
                                std::slice::from_ref(snap_elem),
                                &[damage],
                            );
                        }

                        if let Some(osd) = &media_osd_frame {
                            crate::media_keys::render_osd_frame(
                                &mut frame,
                                &projection,
                                size,
                                1.0,
                                &[damage],
                                blur_pipeline.as_mut(),
                                shadow_pipeline.as_ref(),
                                osd,
                            );
                        }

                        if let Some(hud) = &sticky_hud_frame {
                            crate::sticky_keys_hud::render_sticky_hud_frame(
                                &mut frame,
                                &projection,
                                size,
                                1.0,
                                &[damage],
                                blur_pipeline.as_mut(),
                                shadow_pipeline.as_ref(),
                                hud,
                            );
                        }

                        if let Some(peek) = &quick_note_peek_frame {
                            crate::quick_note_peek::render_peek_frame(&mut frame, &[damage], peek);
                        }

                        // Renderizar Selector Visual App Switcher estilo Deck (sin blur global en el fondo)
                        if let Some((deck_eased, ref deck_cards)) = app_switcher_deck_frame {
                            crate::app_switcher::render_deck_frame(
                                &mut frame,
                                &projection,
                                size,
                                1.0,
                                &[damage],
                                blur_pipeline.as_mut(),
                                shadow_pipeline.as_ref(),
                                window_squircle_shader.as_ref(),
                                deck_eased,
                                deck_cards,
                            );
                        }

                        // Barra de iconos de Alt+Tab
                        if let Some(bar) = &app_switcher_bar_frame {
                            crate::app_switcher_bar::render(
                                &mut frame,
                                &projection,
                                size,
                                &[damage],
                                blur_pipeline.as_mut(),
                                bar,
                            );
                        }

                        // Dibujar el icono de Drag and Drop (dnd_icon) si hay una operación activa
                        super::render_dnd_icon(
                            &mut frame,
                            &projection,
                            size,
                            1.0,
                            &[damage],
                            blur_pipeline.as_mut(),
                            cc_text_shader.as_ref(),
                            dnd_glass.as_ref(),
                            &dnd_elems,
                            dnd_fallback_elem.as_ref(),
                        );

                        // Efecto Genie: malla GPU única sobre snapshot offscreen (incluyendo SSD y squircle).
                        if !active_genies.is_empty() {
                            if let Some(ref gp) = genie_pipeline {
                                let _ = frame.with_context(|gl| {
                                for anim in &active_genies {
                                    let Some(snap) = genie_snapshots.get(&anim.window_id) else {
                                        continue;
                                    };
                                    let elapsed = now.duration_since(anim.start_time);
                                    let raw_t = (elapsed.as_secs_f32()
                                        / anim.duration.as_secs_f32())
                                    .clamp(0.0, 1.0);
                                    let win_rect = crate::genie::GenieRect {
                                        x: (snap.win_rect_logical.loc.x - output_geo.loc.x) as f32,
                                        y: (snap.win_rect_logical.loc.y - output_geo.loc.y) as f32,
                                        width: (snap.win_rect_logical.size.w as f32).max(40.0),
                                        height: (snap.win_rect_logical.size.h as f32).max(40.0),
                                    };
                                    let target = crate::genie::GenieRect {
                                        x: (anim.dock_slot_rect.loc.x - output_geo.loc.x) as f32,
                                        y: (anim.dock_slot_rect.loc.y - output_geo.loc.y) as f32,
                                        width: anim.dock_slot_rect.size.w as f32,
                                        height: anim.dock_slot_rect.size.h as f32,
                                    };
                                    let mf = crate::magic_lamp::compute_minimize_frame(
                                        win_rect,
                                        target,
                                        raw_t,
                                        anim.is_minimizing,
                                        state.dock_cfg.genie_effect,
                                        state.dock_position_for_rect(anim.dock_slot_rect),
                                    );
                                    let is_fullscreen_or_max = anim
                                        .window
                                        .toplevel()
                                        .map(|t| {
                                            let s = &t.current_state().states;
                                            s.contains(
                                                smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Fullscreen,
                                            ) || s.contains(
                                                smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Maximized,
                                            )
                                        })
                                        .unwrap_or(false);
                                    // Fondo desenfocado en vivo, para que el cristal se deforme con la
                                    // ventana. Se captura antes de dibujar su sombra.
                                    let glass = snap.glass.and_then(|glass| {
                                        let blur = blur_pipeline.as_mut()?;
                                        let backdrop = blur.prepare_live_backdrop(
                                            gl,
                                            &projection,
                                            size,
                                            crate::magic_lamp::genie_sweep_region(win_rect, target),
                                        )?;
                                        Some((glass, backdrop))
                                    });
                                    if let (Some(r), Some(ref shadow)) =
                                        (win_phys_r, shadow_pipeline.as_ref())
                                    {
                                        shadow.render_genie_shadow(
                                            gl,
                                            &projection,
                                            mf.win_rect,
                                            r as f32,
                                            1.0,
                                            mf.shadow_k,
                                            mf.j,
                                            is_fullscreen_or_max,
                                        );
                                    }
                                    gp.render(
                                        gl,
                                        &projection,
                                        &snap.texture,
                                        mf.win_rect,
                                        mf.target_rect,
                                        mf.direction,
                                        mf.k,
                                        mf.j,
                                        mf.alpha,
                                        glass,
                                    );
                                }
                            });
                            }
                        }

                        // 🕳️ EFECTO AGUJERO NEGRO AL CERRAR VENTANAS
                        if !active_black_holes.is_empty() {
                            if let Some(ref bh_pipeline) = black_hole_pipeline {
                                let bh_now = Instant::now();
                                let _ = frame.with_context(|gl| {
                                    for bh in &active_black_holes {
                                        if let Some(glass) = bh.live_backdrop {
                                            let alpha = bh.live_backdrop_alpha(bh_now);
                                            if alpha > 0.002 {
                        if let Some(ref mut blur) = blur_pipeline {
                                                    blur.capture_background_region(
                                                        gl,
                                                        &projection,
                                                        size,
                                                        glass.rect,
                                                    );
                                                    if let Some(shadow) = shadow_pipeline.as_ref() {
                                                        shadow.render_menu_shadow_alpha(
                                                            gl,
                                                            &projection,
                                                            glass.rect,
                                                            glass.radius,
                                                            1.0,
                                                            alpha,
                                                        );
                                                    }
                                                    blur.render_captured_blur_alpha(
                                                        gl,
                                                        &projection,
                                                        size,
                                                        glass.rect,
                                                        glass.radius,
                                                        alpha,
                                                    );
                                                }
                                            }
                                        }
                                        bh_pipeline.render_effect(gl, &projection, bh, bh_now);
                                    }
                                });
                            }
                        }
                    }

                    // 🖥 ESQUINAS SQUIRCLE SUPERELÍPTICAS (n=4.2) DEL ESCRITORIO
                    if let Some(r) = phys_r {
                        if let Some(textures) = squircle_corner_cache.get(&r) {
                            let (w, h) = (size.w, size.h);
                            let corner_rects = [
                                Rectangle::new((0, 0).into(), (r, r).into()), // Superior Izquierda
                                Rectangle::new((w - r, 0).into(), (r, r).into()), // Superior Derecha
                                Rectangle::new((0, h - r).into(), (r, r).into()), // Inferior Izquierda
                                Rectangle::new((w - r, h - r).into(), (r, r).into()), // Inferior Derecha
                            ];

                            for (i, rect) in corner_rects.iter().enumerate() {
                                let _ = frame.render_texture_from_to(
                                    &textures[i],
                                    Rectangle::from_size(textures[i].size()).to_f64(),
                                    *rect,
                                    &[Rectangle::from_size(rect.size)],
                                    &[],
                                    Transform::Normal,
                                    1.0,
                                    None,
                                    &[],
                                );
                            }
                        }
                    }

                    let mut theme_capture_succeeded = false;
                    if !theme_transition_init_attempted {
                        theme_transition_init_attempted = true;
                        theme_transition_pipeline = frame
                            .with_context(crate::theme_transition::ThemeTransitionPipeline::new)
                            .ok()
                            .flatten();
                    }
                    if let Some(pipeline) = theme_transition_pipeline.as_mut() {
                        let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                        let output_name = output.name();
                        let origin = theme_capture_request.as_ref().map(|request| {
                            let origin = crate::theme_transition::output_origin(
                                (request.origin.x, request.origin.y),
                                (output_geo.loc.x, output_geo.loc.y),
                                1.0,
                                size,
                            );
                            Point::from((size.w - origin.x, origin.y))
                        });
                        let result = frame.with_context(|gl| {
                            if let Some(origin) = origin {
                                pipeline.invalidate_snapshots();
                                theme_capture_succeeded = pipeline.capture_snapshot(
                                    gl,
                                    &output_name,
                                    size,
                                    false,
                                    origin,
                                );
                            }
                            if let Some(started_at) = state.theme_transition_started_at {
                                let now = Instant::now();
                                let drawn = pipeline.draw(gl, &output_name, size, started_at, now);
                                if !drawn
                                    && now.duration_since(started_at)
                                        >= crate::theme_transition::DURATION
                                {
                                    state.theme_transition_started_at = None;
                                    pipeline.invalidate_snapshots();
                                }
                            }
                        });
                        if let Err(error) = result {
                            warn!("No se pudo dibujar la transición de tema: {error:?}");
                        }
                    }

                    let mut ws_capture_succeeded = false;
                    if !workspace_transition_init_attempted {
                        workspace_transition_init_attempted = true;
                        workspace_transition_pipeline = frame
                            .with_context(
                                crate::workspace_transition::WorkspaceTransitionPipeline::new,
                            )
                            .ok()
                            .flatten();
                    }
                    if let Some(ws_pipeline) = workspace_transition_pipeline.as_mut() {
                        let output_name = output.name();
                        let ws_result = frame.with_context(|gl| {
                            if let Some(mut ws_transition) = state.workspace_transition {
                                let now = Instant::now();
                                if ws_pipeline.draw(
                                    gl,
                                    &output_name,
                                    size,
                                    false,
                                    &mut ws_transition,
                                    now,
                                ) {
                                    state.workspace_transition = Some(ws_transition);
                                } else {
                                    state.workspace_transition = None;
                                }
                            }
                            if workspace_switch_pending {
                                ws_capture_succeeded =
                                    ws_pipeline.capture_outgoing(gl, &output_name, size, false);
                            }
                        });
                        if let Err(error) = ws_result {
                            warn!("No se pudo dibujar la transición de escritorio: {error:?}");
                        }
                    }

                    let winit_name = output.name();
                    let winit_brightness = current_displays_cfg
                        .find_for_connector(&winit_name)
                        .or_else(|| current_displays_cfg.outputs.iter().find(|o| o.primary))
                        .or_else(|| current_displays_cfg.outputs.first())
                        .map(|o| o.brightness)
                        .unwrap_or(current_displays_cfg.brightness)
                        .clamp(5.0, 100.0);
                    if winit_brightness < 99.9 {
                        let dim_alpha =
                            (((100.0 - winit_brightness) / 100.0) * 0.85).clamp(0.0, 0.85) as f32;
                        if dim_alpha > 0.002 {
                            let dim_bounds = Rectangle::from_size(size);
                            let _ = frame.draw_solid(
                                dim_bounds,
                                &[dim_bounds],
                                Color32F::new(0.0, 0.0, 0.0, dim_alpha),
                            );
                        }
                    }

                    let _ = frame.finish();
                    if workspace_switch_pending {
                        state.commit_pending_workspace_switch(ws_capture_succeeded);
                    }
                    if let Some(request) = theme_capture_request {
                        state.pending_theme_transition_capture = None;
                        if theme_capture_succeeded {
                            state.theme_transition_snapshot_ready = true;
                            state
                                .ipc_broadcaster
                                .broadcast(&IpcMessage::ThemeTransitionPrepared {
                                    request_id: request.request_id,
                                });
                        } else {
                            state.theme_transition_snapshot_ready = false;
                            if let Some(pipeline) = theme_transition_pipeline.as_mut() {
                                pipeline.invalidate_snapshots();
                            }
                            warn!("No se pudo guardar el fotograma para la transición de tema");
                        }
                    }

                    let mut finished = Vec::new();
                    active_black_holes.retain(|bh| !bh.is_finished(now));
                    state.active_animations.retain(|anim| {
                        if anim.waiting_for_dock_slot {
                            return true;
                        }
                        if now.duration_since(anim.start_time) >= anim.duration {
                            finished.push(anim.clone());
                            false
                        } else {
                            true
                        }
                    });
                    for anim in &finished {
                        genie_snapshots.remove(&anim.window_id);
                    }

                    for anim in finished {
                        if !anim.is_minimizing {
                            info!("✨ Restauración Genie completada: mapeando ventana a Space");
                            state.space.map_element(
                                anim.window.clone(),
                                anim.original_location,
                                true,
                            );
                            state.space.raise_element(&anim.window, true);
                            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                            state.set_keyboard_focus_with_sync(Some(anim.surface.clone()), serial);
                            if state.auto_tiling_enabled {
                                state.relayout_auto_tiling();
                            }
                            if let Some(pointer) = state.seat.get_pointer() {
                                let loc = pointer.current_location();
                                let target =
                                    state.window_under(loc).and_then(|(win, win_loc)| {
                                        let local_point = loc - win_loc.to_f64();
                                        win.surface_under(
                                            local_point,
                                            smithay::desktop::WindowSurfaceType::all(),
                                        )
                                        .map(|(s, sub_loc)| (s, (win_loc + sub_loc).to_f64()))
                                    });
                                let motion_serial = smithay::utils::SERIAL_COUNTER.next_serial();
                                pointer.motion(
                                    &mut state,
                                    target,
                                    &smithay::input::pointer::MotionEvent {
                                        location: loc,
                                        serial: motion_serial,
                                        time: 0,
                                    },
                                );
                                pointer.frame(&mut state);
                            }
                            state.notify_active_app(Some(&anim.surface));
                            state.notify_running_apps();
                        } else {
                            state.notify_minimized_windows();
                        }
                    }
                }
                if let Some(destination) = screenshot_request {
                    info!("Procesando solicitud de captura de pantalla");
                    if frame_rendered {
                        if let Err(error) = crate::capture::capture_frame(
                            renderer,
                            &framebuffer,
                            size,
                            &destination,
                            Transform::Flipped180,
                        ) {
                            warn!("Error al capturar el framebuffer: {error:#}");
                            crate::capture::write_capture_error(&destination, &error);
                        }
                    } else {
                        let error =
                            anyhow::anyhow!("No se pudo renderizar el fotograma de captura");
                        crate::capture::write_capture_error(&destination, &error);
                    }
                }

                if !session_locked {
                    let recorded_window = state
                        .active_screen_recording
                        .as_ref()
                        .filter(|s| s.frame_due(now))
                        .and_then(|s| s.window_id);
                    if let Some(id) = recorded_window {
                        let recorded = crate::capture::record_window_frame(
                            &mut state,
                            renderer,
                            window_squircle_shader.as_ref(),
                            blur_pipeline.as_mut(),
                            &wallpaper_gpu,
                            id,
                            output_geo,
                            size,
                            1.0,
                            win_phys_r,
                            is_dark_theme,
                            |_| {},
                            now,
                        );
                        if let Err(error) = recorded {
                            warn!("No se pudo grabar la ventana {id}: {error:#}");
                        }
                    }
                    if let Some(ref mut session) = state.active_screen_recording {
                        if session.window_id.is_none() && session.frame_due(now) {
                            let crop = session.rect.unwrap_or_else(|| {
                                Rectangle::from_size(
                                    (session.frame_width as i32, session.frame_height as i32)
                                        .into(),
                                )
                            });
                            let cl_x = crop.loc.x.clamp(0, (size.w - 2).max(0));
                            let cl_y = crop.loc.y.clamp(0, (size.h - 2).max(0));
                            let cl_w = (session.frame_width as i32).min(size.w - cl_x).max(2);
                            let cl_h = (session.frame_height as i32).min(size.h - cl_y).max(2);
                            let region = Rectangle::new((cl_x, cl_y).into(), (cl_w, cl_h).into());

                            session.capture_frame_async(renderer, &framebuffer, region, now);
                        }
                        if now.duration_since(session.last_status_broadcast)
                            >= std::time::Duration::from_secs(1)
                        {
                            session.last_status_broadcast = now;
                            let elapsed = session.start_time.elapsed().as_secs();
                            state.ipc_broadcaster.broadcast(
                                &malus_de_common::ipc::IpcMessage::ScreenRecordingStatus {
                                    is_recording: true,
                                    elapsed_secs: elapsed,
                                },
                            );
                        }
                    }
                }
            }
        }

        // Limpiar transiciones de maximizado/restauración finalizadas
        let now = Instant::now();
        state.update_snap_transitions(now);

        // Notificar fotogramas a los clientes de ventanas activas (evita despertar apps minimizadas u ocluidas a 60 Hz)
        let now_ms = start_time.elapsed().as_millis() as u32;
        for window in state.space.elements() {
            if let Some(surface) = window.wl_surface() {
                let sid = smithay::backend::renderer::element::Id::from_wayland_resource(
                    surface.as_ref(),
                );
                if !visible_surface_ids.contains(&sid) {
                    continue;
                }
                send_frames_surface_tree(surface.as_ref(), now_ms);
                for (popup, _) in
                    smithay::desktop::PopupManager::popups_for_surface(surface.as_ref())
                {
                    send_frames_surface_tree(popup.wl_surface(), now_ms);
                }
            }
        }

        {
            let layer_map = smithay::desktop::layer_map_for_output(&output);
            for layer in layer_map.layers() {
                send_frames_surface_tree(layer.wl_surface(), now_ms);
                for (popup, _) in
                    smithay::desktop::PopupManager::popups_for_surface(layer.wl_surface())
                {
                    send_frames_surface_tree(popup.wl_surface(), now_ms);
                }
            }
            // Lo que se arrastra puede estar animado.
            if let Some(icon) = &state.dnd_icon {
                send_frames_surface_tree(icon, now_ms);
            }
            if let Some(ext_ls) = state.authorized_ext_lock_surface_for_output(&output.name()) {
                send_frames_surface_tree(ext_ls.wl_surface(), now_ms);
            }
        }

        // Aceptar nuevos clientes de forma no bloqueante
        while let Ok(Some(stream)) = listener.accept() {
            let client_state = Arc::new(crate::client_trust::client_state_for_stream(&stream));
            match display.handle().insert_client(stream, client_state) {
                Ok(_client) => {
                    info!("🎉 Nuevo cliente Wayland conectado exitosamente al compositor!");
                }
                Err(err) => warn!("Error al registrar nuevo cliente Wayland: {:?}", err),
            }
        }

        state.process_ipc_messages();
        state.refresh_dock_auto_hide_state();
        if let Some(ref mut xw_loop) = xwayland_loop {
            let _ = xw_loop.dispatch(Some(std::time::Duration::ZERO), &mut state);
        }
        display.dispatch_clients(&mut state)?;
        state.colors.finish_descriptions();
        state.refresh_pointer_capture();
        state.process_pending_dmabuf_imports(backend.renderer());
        state.space.refresh();
        for output in state.space.outputs() {
            let mut map = smithay::desktop::layer_map_for_output(output);
            map.cleanup();
        }
        state.popups.cleanup();
        state.active_popups.retain(|p| p.alive());
        state.cleanup_stale_surfaces();
        display.flush_clients()?;

        let _ = backend.submit(Some(&[damage]));

        let refresh_millihz = output
            .current_mode()
            .map(|mode| mode.refresh)
            .unwrap_or(60_000);
        let remaining =
            super::frame_interval(refresh_millihz).saturating_sub(frame_start.elapsed());
        if !remaining.is_zero() {
            std::thread::sleep(remaining);
        }
    }

    info!("Compositor Malus DE finalizado limpiamente.");
    Ok(())
}

pub fn toggle_canopy(_socket_name: &str) {
    let _ = malus_de_common::ipc::IpcClient::send_command(
        malus_de_common::ipc::IpcMessage::ToggleCanopy,
    );
}
