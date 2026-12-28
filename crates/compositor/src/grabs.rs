use smithay::{
    desktop::Window,
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
        GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab,
        PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::{
        ResizeEdge, State as XdgState,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::seat::WaylandFocus,
};

use crate::state::MalusState;

pub struct ResizeSurfaceGrab {
    pub start_data: GrabStartData<MalusState>,
    pub window: Window,
    pub edges: ResizeEdge,
    pub initial_window_location: Point<i32, Logical>,
    pub initial_window_size: Size<i32, Logical>,
    pub last_window_size: Size<i32, Logical>,
}

impl PointerGrab<MalusState> for ResizeSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        _focus: Option<(
            <MalusState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &MotionEvent,
    ) {
        data.last_pointer_location = Some(event.location);
        if handle.current_pressed().is_empty() {
            tracing::info!(
                "🛑 ResizeSurfaceGrab: ratón liberado durante motion, restaurando puntero"
            );
            handle.unset_grab(self, data, event.serial, event.time, false);
            let cur_loc = event.location;
            let under_target = data.space.element_under(cur_loc).and_then(|(win, loc)| {
                let local_point = cur_loc - loc.to_f64();
                win.surface_under(local_point, smithay::desktop::WindowSurfaceType::all())
                    .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()))
            });
            handle.motion(data, under_target, event);
            handle.frame(data);
            data.update_ssd_hover(cur_loc);
            return;
        }

        handle.motion(data, None, event);

        if let Some(surf) = self.window.wl_surface() {
            data.snap_transitions.remove(surf.as_ref());
        }

        let delta = event.location - self.start_data.location;
        let dx = delta.x as i32;
        let dy = delta.y as i32;

        let (min_w, min_h) = self
            .window
            .wl_surface()
            .map(|wl_surf| {
                smithay::wayland::compositor::with_states(&wl_surf, |states| {
                    let mut guard = states
                        .cached_state
                        .get::<smithay::wayland::shell::xdg::SurfaceCachedState>();
                    let cur = guard.current();
                    (cur.min_size.w.max(180), cur.min_size.h.max(120))
                })
            })
            .unwrap_or((180, 120));

        let mut new_width = self.initial_window_size.w;
        let mut new_height = self.initial_window_size.h;
        let mut new_x = self.initial_window_location.x;
        let mut new_y = self.initial_window_location.y;

        // Determinar el monitor de la ventana y el límite superior libre bajo la Top Bar
        let output = data
            .origin_output_for_window(&self.window)
            .or_else(|| {
                data.space
                    .outputs()
                    .find(|o| {
                        data.space
                            .output_geometry(o)
                            .map(|g| g.to_f64().contains(event.location))
                            .unwrap_or(false)
                    })
                    .cloned()
            })
            .or_else(|| data.space.outputs().next().cloned());

        let min_top = if let Some(ref o) = output {
            let usable = data.usable_zone_for_output(o);
            let ssd = if crate::state::window_uses_ssd(&self.window) {
                crate::ssd::SSD_TITLEBAR_HEIGHT
            } else {
                0
            };
            usable.loc.y + ssd
        } else {
            let ssd = if crate::state::window_uses_ssd(&self.window) {
                crate::ssd::SSD_TITLEBAR_HEIGHT
            } else {
                0
            };
            36 + ssd
        };

        match self.edges {
            ResizeEdge::Left => {
                new_width = (self.initial_window_size.w - dx).max(min_w);
                new_x = self.initial_window_location.x + (self.initial_window_size.w - new_width);
            }
            ResizeEdge::Right => {
                new_width = (self.initial_window_size.w + dx).max(min_w);
            }
            ResizeEdge::Top => {
                let initial_bottom = self.initial_window_location.y + self.initial_window_size.h;
                new_height = (self.initial_window_size.h - dy).max(min_h);
                new_y = self.initial_window_location.y + (self.initial_window_size.h - new_height);
                if new_y < min_top {
                    new_y = min_top;
                    new_height = (initial_bottom - min_top).max(min_h);
                }
            }
            ResizeEdge::Bottom => {
                new_height = (self.initial_window_size.h + dy).max(min_h);
            }
            ResizeEdge::TopLeft => {
                new_width = (self.initial_window_size.w - dx).max(min_w);
                new_x = self.initial_window_location.x + (self.initial_window_size.w - new_width);
                let initial_bottom = self.initial_window_location.y + self.initial_window_size.h;
                new_height = (self.initial_window_size.h - dy).max(min_h);
                new_y = self.initial_window_location.y + (self.initial_window_size.h - new_height);
                if new_y < min_top {
                    new_y = min_top;
                    new_height = (initial_bottom - min_top).max(min_h);
                }
            }
            ResizeEdge::TopRight => {
                new_width = (self.initial_window_size.w + dx).max(min_w);
                let initial_bottom = self.initial_window_location.y + self.initial_window_size.h;
                new_height = (self.initial_window_size.h - dy).max(min_h);
                new_y = self.initial_window_location.y + (self.initial_window_size.h - new_height);
                if new_y < min_top {
                    new_y = min_top;
                    new_height = (initial_bottom - min_top).max(min_h);
                }
            }
            ResizeEdge::BottomLeft => {
                new_width = (self.initial_window_size.w - dx).max(min_w);
                new_x = self.initial_window_location.x + (self.initial_window_size.w - new_width);
                new_height = (self.initial_window_size.h + dy).max(min_h);
            }
            ResizeEdge::BottomRight => {
                new_width = (self.initial_window_size.w + dx).max(min_w);
                new_height = (self.initial_window_size.h + dy).max(min_h);
            }
            _ => {}
        }

        // Jamás permitir que la coordenada Y de la ventana penetre bajo la Top Bar
        new_y = new_y.max(min_top);

        let new_size = Size::from((new_width, new_height));
        let new_loc = Point::from((new_x, new_y));

        data.cursor_status = smithay::input::pointer::CursorImageStatus::Named(
            cursor_icon_for_resize_edge(self.edges),
        );

        if new_size != self.last_window_size {
            self.last_window_size = new_size;
            if let Some(toplevel) = self.window.toplevel() {
                toplevel.with_pending_state(|top_state| {
                    top_state.size = Some(new_size);
                    crate::state::unset_snap_states(top_state);
                    top_state.states.set(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Resizing);
                });
                toplevel.send_configure();
            } else if let Some(x11) = self.window.x11_surface() {
                let _ = x11.configure(Some(smithay::utils::Rectangle::new(new_loc, new_size)));
            }
        }

        if data.space.element_location(&self.window) != Some(new_loc) {
            data.space.map_element(self.window.clone(), new_loc, true);
            if let Some(x11) = self.window.x11_surface() {
                let _ = x11.configure(Some(smithay::utils::Rectangle::new(
                    new_loc,
                    self.last_window_size,
                )));
            }
        }
    }

    fn relative_motion(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        focus: Option<(
            <MalusState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            if let Some(toplevel) = self.window.toplevel() {
                toplevel.with_pending_state(|top_state| {
                    top_state.states.unset(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Resizing);
                });
                toplevel.send_configure();
                if toplevel.parent().is_none() {
                    if let Some(surf) = self.window.wl_surface() {
                        let win_loc = data
                            .space
                            .element_location(&self.window)
                            .unwrap_or_default();
                        let win_geo = self.window.geometry();
                        if win_geo.size.w >= 200
                            && win_geo.size.h >= 200
                            && !data.has_other_window_for_same_app(&surf)
                        {
                            if let Some(id) = crate::state::app_id_for_surface(&surf) {
                                data.save_app_window_geometry(
                                    &id,
                                    win_geo.size,
                                    Some(win_loc + win_geo.loc),
                                );
                            }
                        }
                    }
                }
            }

            handle.unset_grab(self, data, event.serial, event.time, false);

            let cur_loc = handle.current_location();
            data.last_pointer_location = Some(cur_loc);
            let under_target = data.space.element_under(cur_loc).and_then(|(win, loc)| {
                let local_point = cur_loc - loc.to_f64();
                win.surface_under(local_point, smithay::desktop::WindowSurfaceType::all())
                    .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()))
            });
            let motion_serial = smithay::utils::SERIAL_COUNTER.next_serial();
            handle.motion(
                data,
                under_target,
                &MotionEvent {
                    location: cur_loc,
                    serial: motion_serial,
                    time: event.time,
                },
            );
            handle.frame(data);
            data.update_ssd_hover(cur_loc);
            tracing::info!("✅ ResizeSurfaceGrab finalizado y foco restaurado");
        }
    }

    fn axis(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut MalusState, handle: &mut PointerInnerHandle<'_, MalusState>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &GrabStartData<MalusState> {
        &self.start_data
    }

    fn unset(&mut self, data: &mut MalusState) {
        data.ssd.grab_active = false;
        data.ssd.cursor_override = false;
    }
}

pub struct MoveSurfaceGrab {
    pub start_data: GrabStartData<MalusState>,
    pub window: Window,
    pub initial_window_location: Point<i32, Logical>,
    pub is_snapped: bool,
    pub has_dragged: bool,
    /// Zona de encaje en la que estaba el puntero al desencajar la ventana. No cuenta hasta que salga de
    /// ella: si no, asomaría el aviso de volver a encajarla donde estaba.
    pub left_from: Option<crate::state::SnapMode>,
}

impl MoveSurfaceGrab {
    /// Dónde encajaría la ventana si se soltara ahora.
    fn snap_mode(
        &mut self,
        data: &MalusState,
        at: Point<f64, Logical>,
        output: smithay::utils::Rectangle<i32, Logical>,
        usable: smithay::utils::Rectangle<i32, Logical>,
    ) -> Option<crate::state::SnapMode> {
        let mode = drag_snap_mode(data, at, output, usable);
        if mode.is_some() && mode == self.left_from {
            return None;
        }
        self.left_from = None;
        mode
    }
}

impl PointerGrab<MalusState> for MoveSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        _focus: Option<(
            <MalusState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &MotionEvent,
    ) {
        data.last_pointer_location = Some(event.location);
        if handle.current_pressed().is_empty() {
            tracing::info!(
                "🛑 MoveSurfaceGrab: ratón liberado durante motion, restaurando puntero"
            );
            data.snap_preview = None;
            data.moving_window_surface = None;
            handle.unset_grab(self, data, event.serial, event.time, false);
            let cur_loc = event.location;
            let under_target = data.space.element_under(cur_loc).and_then(|(win, loc)| {
                let local_point = cur_loc - loc.to_f64();
                win.surface_under(local_point, smithay::desktop::WindowSurfaceType::all())
                    .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()))
            });
            handle.motion(data, under_target, event);
            handle.frame(data);
            data.update_ssd_hover(cur_loc);
            return;
        }

        // Mientras el grab está activo, ningún cliente tiene foco del puntero
        handle.motion(data, None, event);

        if let Some(surf) = self.window.wl_surface() {
            if data.snap_transitions.get(surf.as_ref()).is_some_and(|t| !t.carried) {
                data.snap_transitions.remove(surf.as_ref());
            }
        }

        let delta = event.location - self.start_data.location;
        let dist_sq = delta.x * delta.x + delta.y * delta.y;

        if !self.has_dragged {
            let threshold_sq = if self.is_snapped { 64.0 } else { 16.0 };
            if dist_sq < threshold_sq {
                return;
            }
            self.has_dragged = true;

            if self.is_snapped {
                self.initial_window_location = data.restore_under_pointer(&self.window, event.location);
                self.start_data.location = event.location;
                self.is_snapped = false;
                let under = data.space.outputs().find_map(|o| {
                    let geo = data.space.output_geometry(o)?;
                    geo.to_f64().contains(event.location).then(|| (geo, data.usable_zone_for_output(o)))
                });
                self.left_from = under.and_then(|(geo, usable)| drag_snap_mode(data, event.location, geo, usable));
            }
        }

        let delta = event.location - self.start_data.location;
        let mut new_location = self.initial_window_location.to_f64() + delta;

        // Determinar el monitor actual y limitar el arrastre para que nunca quede bajo la Top Bar
        let output = data
            .origin_output_for_window(&self.window)
            .or_else(|| {
                data.space
                    .outputs()
                    .find(|o| {
                        data.space
                            .output_geometry(o)
                            .map(|g| g.to_f64().contains(event.location))
                            .unwrap_or(false)
                    })
                    .cloned()
            })
            .or_else(|| data.space.outputs().next().cloned());

        let min_top = if let Some(ref o) = output {
            let usable = data.usable_zone_for_output(o);
            let ssd = if crate::state::window_uses_ssd(&self.window) {
                crate::ssd::SSD_TITLEBAR_HEIGHT
            } else {
                0
            };
            usable.loc.y + ssd
        } else {
            let ssd = if crate::state::window_uses_ssd(&self.window) {
                crate::ssd::SSD_TITLEBAR_HEIGHT
            } else {
                0
            };
            36 + ssd
        };

        if new_location.y < min_top as f64 {
            new_location.y = min_top as f64;
        }

        let prev_loc = data.space.element_location(&self.window);
        let new_loc_i32 = new_location.to_i32_round();
        data.space
            .map_element(self.window.clone(), new_loc_i32, true);
        if let Some(surf) = self.window.wl_surface() {
            if let Some(transition) = data.snap_transitions.get_mut(surf.as_ref()) {
                transition.carry_to(new_loc_i32);
            }
        }
        if prev_loc != Some(new_loc_i32) {
            if let Some(x11) = self.window.x11_surface() {
                let _ = x11.configure(Some(smithay::utils::Rectangle::new(
                    new_loc_i32,
                    x11.geometry().size,
                )));
            }
        }
        if self.window.x11_surface().is_some() {
            crate::backend::xwayland::keep_x11_transients_above(data, &self.window);
        }

        // Mantener ancladas ventanas padre e hijas modales/transients durante el arrastre:
        // mover el modal arrastra la ventana padre y mover la ventana padre arrastra sus modales.
        // Las hojas sin padre explícito (panel Abrir/Guardar pedido sin ventana, p. ej. ZapFast)
        // cuentan con el padre que les asignó el compositor (`sheet_parents`).
        if let Some(prev) = prev_loc {
            let step = new_loc_i32 - prev;
            data.jelly_follow(&self.window, step, event.location);
            if step.x != 0 || step.y != 0 {
                let my_surface = self.window.wl_surface().map(|s| s.into_owned());
                let parent_win = self
                    .window
                    .toplevel()
                    .and_then(|t| t.parent())
                    .or_else(|| {
                        my_surface
                            .as_ref()
                            .and_then(|s| data.sheet_parents.get(s).cloned())
                    })
                    .and_then(|p| data.window_for_surface(&p));
                if let Some(parent) = parent_win {
                    if let Some(p_loc) = data.space.element_location(&parent) {
                        data.space.map_element(parent.clone(), p_loc + step, false);
                    }
                    data.space.raise_element(&self.window, true);
                } else if let Some(my_surf) = my_surface.as_ref() {
                    let children: Vec<Window> = data
                        .space
                        .elements()
                        .filter(|w| {
                            w.toplevel()
                                .and_then(|t| t.parent())
                                .or_else(|| {
                                    w.wl_surface()
                                        .and_then(|s| data.sheet_parents.get(s.as_ref()).cloned())
                                })
                                .is_some_and(|ps| ps == *my_surf)
                        })
                        .cloned()
                        .collect();
                    for child in children {
                        if let Some(cs) = child.wl_surface() {
                            data.snap_transitions.remove(cs.as_ref());
                        }
                        if let Some(c_loc) = data.space.element_location(&child) {
                            data.space.map_element(child.clone(), c_loc + step, false);
                            data.space.raise_element(&child, true);
                        }
                    }
                }
            }
        }

        let cur_loc = event.location;
        let active_output = data
            .space
            .outputs()
            .find(|o| {
                data.space
                    .output_geometry(o)
                    .map(|g| g.to_f64().contains(cur_loc))
                    .unwrap_or(false)
            })
            .or_else(|| data.space.outputs().next())
            .cloned();

        if let Some(ref output) = active_output {
            if let Some(wl_surf) = self.window.wl_surface() {
                let scale = output.current_scale().fractional_scale();
                smithay::wayland::compositor::with_states(&wl_surf, |states| {
                    smithay::wayland::fractional_scale::with_fractional_scale(states, |fs| {
                        fs.set_preferred_scale(scale);
                    });
                });
            }
        }

        // Hacia la franja del Organizador visual encoge, y no se acopla al borde.
        if data.stage_drag_window(&self.window, cur_loc) {
            data.snap_preview = None;
            return;
        }

        // Actualizar overlay de previsualización Aero Snap en tiempo real
        let preview = active_output.and_then(|output| {
            let output_geo = data.space.output_geometry(&output).unwrap_or_default();
            let usable_zone = data.usable_zone_for_output(&output);

            self.snap_mode(data, cur_loc, output_geo, usable_zone)
                .and_then(|mode| preview_for_snap(mode, usable_zone))
        });

        data.snap_preview = preview;
    }

    fn relative_motion(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        focus: Option<(
            <MalusState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            // Limpiar previsualización inmediatamente al soltar
            data.snap_preview = None;
            data.moving_window_surface = None;

            let cur_loc = handle.current_location();
            data.last_pointer_location = Some(cur_loc);

            if !self.has_dragged {
                tracing::info!(
                    "👆 MoveSurfaceGrab finalizado sin arrastre (clic simple en título/menú)"
                );
                handle.unset_grab(self, data, event.serial, event.time, false);

                let under_target = data.space.element_under(cur_loc).and_then(|(win, loc)| {
                    let local_point = cur_loc - loc.to_f64();
                    win.surface_under(local_point, smithay::desktop::WindowSurfaceType::all())
                        .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()))
                });
                let motion_serial = smithay::utils::SERIAL_COUNTER.next_serial();
                handle.motion(
                    data,
                    under_target,
                    &MotionEvent {
                        location: cur_loc,
                        serial: motion_serial,
                        time: event.time,
                    },
                );
                handle.frame(data);
                data.update_ssd_hover(cur_loc);
                return;
            }

            let home = self.initial_window_location;
            let dropped_on_strip = data.stage_drop_window(&self.window, cur_loc, home);

            let win_loc = data
                .space
                .element_location(&self.window)
                .unwrap_or_default();
            let mut win_geo = self.window.geometry();
            // Si aún se está restaurando, la aplicación sigue con el tamaño de antes: el suyo es el nuevo.
            if let Some(surf) = self.window.wl_surface() {
                if let Some(transition) = data.snap_transitions.get(surf.as_ref()) {
                    win_geo.size = transition.target_size;
                }
            }
            let outputs_count = data.space.outputs().count();

            tracing::info!(
                "🛑 Soltado botón del ratón: cur_loc={:?}, win_loc={:?}, win_size={:?}, outputs_count={}",
                cur_loc, win_loc, win_geo.size, outputs_count
            );

            // Detección de Aero Snap al soltar la ventana en los bordes de la pantalla bajo el cursor
            let target_output = data
                .space
                .outputs()
                .find(|o| {
                    data.space
                        .output_geometry(o)
                        .map(|g| g.to_f64().contains(cur_loc))
                        .unwrap_or(false)
                })
                .or_else(|| data.space.outputs().next())
                .cloned();

            let dd_cfg = &data.desktop_dock_cfg;
            let mut open_expose = false;
            let snap_action = target_output.filter(|_| !dropped_on_strip).and_then(|output| {
                let output_geo = data.space.output_geometry(&output).unwrap_or_default();
                let usable_zone = data.usable_zone_for_output(&output);

                let mode = self.snap_mode(data, cur_loc, output_geo, usable_zone);
                if mode.is_none()
                    && self.left_from.is_none()
                    && !dd_cfg.drag_to_top_maximize
                    && dd_cfg.mc_drag_to_top_for_expose
                    && cur_loc.y <= usable_zone.loc.y as f64 + 35.0
                {
                    open_expose = true;
                }
                tracing::info!(
                    "🔍 Aero Snap evaluación al soltar: modo={:?}, cur_loc={:?}, output_geo={:?}, usable_zone={:?}",
                    mode, cur_loc, output_geo, usable_zone
                );

                let margin = if dd_cfg.tiled_windows_have_margins { 8 } else { 0 };
                mode.map(|mode| crate::snap_refit::SnapPlacement {
                    mode,
                    usable: usable_zone,
                    margin,
                })
            });

            if let Some(placement) = snap_action {
                crate::state::place_snapped(data, &self.window, placement, true);
            } else if open_expose {
                data.toggle_expose(crate::expose::ExposeMode::Global);
            } else if let Some(surf) = self.window.wl_surface().filter(|_| !dropped_on_strip) {
                if !self.is_snapped && win_geo.size.w > 150 && win_geo.size.h > 150 {
                    if self.window.toplevel().is_none_or(|t| t.parent().is_none())
                        && !data.has_other_window_for_same_app(&surf)
                    {
                        if let Some(id) = crate::state::app_id_for_surface(&surf) {
                            data.save_app_window_geometry(
                                &id,
                                win_geo.size,
                                Some(win_loc + win_geo.loc),
                            );
                        }
                    }
                    data.window_restore_geometries
                        .insert(surf.into_owned(), (win_loc, win_geo.size));
                }
            }

            handle.unset_grab(self, data, event.serial, event.time, false);

            // Re-sincronizar foco del puntero inmediatamente sobre la superficie bajo el cursor
            let under_target = data.space.element_under(cur_loc).and_then(|(win, loc)| {
                let local_point = cur_loc - loc.to_f64();
                win.surface_under(local_point, smithay::desktop::WindowSurfaceType::all())
                    .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()))
            });
            let motion_serial = smithay::utils::SERIAL_COUNTER.next_serial();
            handle.motion(
                data,
                under_target,
                &MotionEvent {
                    location: cur_loc,
                    serial: motion_serial,
                    time: event.time,
                },
            );
            handle.frame(data);
            data.update_ssd_hover(cur_loc);
        }
    }

    fn axis(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut MalusState, handle: &mut PointerInnerHandle<'_, MalusState>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &GrabStartData<MalusState> {
        &self.start_data
    }

    fn unset(&mut self, data: &mut MalusState) {
        data.ssd.grab_active = false;
    }
}

impl MalusState {
    /// Una ventana maximizada o encajada vuelve a su tamaño al tirar de ella desde `cursor`. Devuelve dónde
    /// queda.
    fn restore_under_pointer(&mut self, window: &Window, cursor: Point<f64, Logical>) -> Point<i32, Logical> {
        let loc = self.space.element_location(window).unwrap_or_default();
        let Some(surface) = window.wl_surface().map(|s| s.into_owned()) else { return loc };
        let client_size = window.geometry().size;
        let (from, from_size) = self
            .snap_transitions
            .remove(&surface)
            .map_or((loc, client_size), |t| t.current_geometry(std::time::Instant::now()));
        let saved = self.window_restore_geometries.get(&surface).map(|(_, size)| *size);
        let size = saved.filter(|s| s.w > 100 && s.h > 100);
        // Sin un tamaño anterior lo elige la aplicación, y no hay recorrido que animar.
        let mut transition = crate::state::SnapTransition::carried_by(
            cursor,
            smithay::utils::Rectangle::new(from, from_size),
            size.unwrap_or_else(|| (400, 300).into()),
        );
        let target = transition.target_loc;
        self.snap_placements.remove(&surface);

        if let Some(toplevel) = window.toplevel() {
            toplevel.with_pending_state(|state| {
                state.size = size;
                crate::state::unset_snap_states(state);
            });
            if size.is_some() {
                transition = transition.synced_with_client(client_size);
                self.snap_transitions.insert(surface, transition);
            }
            self.send_snap_configure(toplevel);
        } else if let Some(x11) = window.x11_surface() {
            let _ = x11.set_maximized(false);
            if let Some(size) = size {
                let _ = x11.configure(Some(smithay::utils::Rectangle::new(target, size)));
                self.snap_transitions.insert(surface, transition);
            }
        }
        self.space.map_element(window.clone(), target, true);
        target
    }
}

pub fn evaluate_snap(
    cur_loc: Point<f64, Logical>,
    output_geo: Rectangle<i32, Logical>,
    usable_zone: Rectangle<i32, Logical>,
) -> Option<crate::state::SnapMode> {
    evaluate_snap_with_config(
        cur_loc,
        output_geo,
        usable_zone,
        &malus_de_common::config::DesktopDockConfig::default(),
    )
}

pub fn evaluate_snap_with_config(
    cur_loc: Point<f64, Logical>,
    output_geo: Rectangle<i32, Logical>,
    usable_zone: Rectangle<i32, Logical>,
    dd_cfg: &malus_de_common::config::DesktopDockConfig,
) -> Option<crate::state::SnapMode> {
    let edge_margin = 35.0;

    let is_left = cur_loc.x <= output_geo.loc.x as f64 + edge_margin;
    let is_right = cur_loc.x >= (output_geo.loc.x + output_geo.size.w) as f64 - edge_margin;
    let is_top = cur_loc.y <= usable_zone.loc.y as f64 + edge_margin;

    if is_left && dd_cfg.drag_to_edges_tile {
        Some(crate::state::SnapMode::LeftHalf)
    } else if is_right && dd_cfg.drag_to_edges_tile {
        Some(crate::state::SnapMode::RightHalf)
    } else if is_top && dd_cfg.drag_to_top_maximize {
        Some(crate::state::SnapMode::Maximize)
    } else {
        None
    }
}

/// Dónde se acopla la ventana que se arrastra: con ⌥ en cualquier punto de la pantalla; si no, solo
/// en los bordes.
fn drag_snap_mode(
    data: &MalusState,
    cur_loc: Point<f64, Logical>,
    output_geo: Rectangle<i32, Logical>,
    usable_zone: Rectangle<i32, Logical>,
) -> Option<crate::state::SnapMode> {
    let cfg = &data.desktop_dock_cfg;
    let mods = data.seat.get_keyboard().map(|k| k.modifier_state()).unwrap_or_default();
    if cfg.option_drag_tile && (mods.alt || mods.iso_level3_shift) {
        return Some(option_snap_mode(cur_loc, usable_zone));
    }
    evaluate_snap_with_config(cur_loc, output_geo, usable_zone, cfg)
}

/// Zona de `usable_zone` a la que apunta el cursor: cuartos en las esquinas, mitades en los lados y
/// toda la pantalla en el centro.
fn option_snap_mode(cur_loc: Point<f64, Logical>, usable_zone: Rectangle<i32, Logical>) -> crate::state::SnapMode {
    use crate::state::SnapMode;
    let third = |at: f64, start: i32, len: i32| match (at - f64::from(start)) / f64::from(len.max(1)) {
        f if f < 1.0 / 3.0 => 0,
        f if f <= 2.0 / 3.0 => 1,
        _ => 2,
    };
    let column = third(cur_loc.x, usable_zone.loc.x, usable_zone.size.w);
    let row = third(cur_loc.y, usable_zone.loc.y, usable_zone.size.h);
    match (column, row) {
        (0, 0) => SnapMode::TopLeftQuarter,
        (0, 1) => SnapMode::LeftHalf,
        (0, _) => SnapMode::BottomLeftQuarter,
        (1, 0) => SnapMode::TopHalf,
        (1, 1) => SnapMode::Maximize,
        (1, _) => SnapMode::BottomHalf,
        (_, 0) => SnapMode::TopRightQuarter,
        (_, 1) => SnapMode::RightHalf,
        _ => SnapMode::BottomRightQuarter,
    }
}

pub fn preview_for_snap(
    mode: crate::state::SnapMode,
    usable_zone: Rectangle<i32, Logical>,
) -> Option<Rectangle<i32, Logical>> {
    if mode == crate::state::SnapMode::CenterRestore {
        return None;
    }
    let (loc, size_opt, _) = crate::state::snap_target_geometry(mode, usable_zone, 0);
    let size = size_opt?;
    Some(Rectangle::new(
        (loc.x + 8, loc.y + 8).into(),
        ((size.w - 16).max(32), (size.h - 16).max(32)).into(),
    ))
}

/// Determina si un punto global de ratón cae dentro de la zona de borde perimetral de redimensión (8 px) de una ventana.
/// NOTA IMPORTANTE: Para no interferir con aplicaciones GTK/Electron (que manejan su propia redimensión y controles),
/// esta detección del lado del servidor se aplica EXCLUSIVAMENTE a Firefox y a ventanas con barra SSD.
pub fn check_window_resize_edge(
    window: &Window,
    loc: Point<i32, Logical>,
    point: Point<f64, Logical>,
    thickness: f64,
    buttons_right: bool,
) -> Option<ResizeEdge> {
    let uses_ssd = crate::state::window_uses_ssd(window);
    // Solo aplicar a Firefox y a ventanas con decoración SSD del compositor
    if !crate::state::is_firefox_window(window) && !uses_ssd {
        return None;
    }

    let is_maximized_or_fullscreen = window
        .toplevel()
        .map(|t| {
            let states = &t.current_state().states;
            states.contains(XdgState::Fullscreen) || states.contains(XdgState::Maximized)
        })
        .unwrap_or(false);

    if is_maximized_or_fullscreen {
        return None;
    }

    let geo = window.geometry();
    if geo.size.w <= 0 || geo.size.h <= 0 {
        return None;
    }

    let ssd_top = if uses_ssd {
        crate::ssd::SSD_TITLEBAR_HEIGHT
    } else {
        0
    };
    let win_x = loc.x as f64;
    let win_y = (loc.y - ssd_top) as f64;
    let win_w = geo.size.w as f64;
    let win_h = (geo.size.h + ssd_top) as f64;

    let rel_x = point.x - win_x;
    let rel_y = point.y - win_y;

    // Fuera de los límites exteriores extendidos por thickness
    if rel_x < -thickness
        || rel_x > win_w + thickness
        || rel_y < -thickness
        || rel_y > win_h + thickness
    {
        return None;
    }

    let top_inner = if uses_ssd { 5.0 } else { thickness };
    let on_left = rel_x <= thickness;
    let on_right = rel_x >= win_w - thickness;
    let on_top = rel_y <= top_inner;
    let on_bottom = rel_y >= win_h - thickness;

    if !on_left && !on_right && !on_top && !on_bottom {
        return None;
    }

    // Proteger zona de controles de ventana (semáforo macOS tanto a la izquierda como a la derecha)
    // para garantizar que los clics en los botones de cerrar/minimizar/maximizar nunca se confundan con resize.
    if is_in_traffic_light_resize_exclusion(rel_x, rel_y, win_w, buttons_right) {
        return None;
    }

    let corner_span = 16.0;
    let in_left_corner = rel_x <= corner_span;
    let in_right_corner = rel_x >= win_w - corner_span;
    let in_top_corner = rel_y <= corner_span;
    let in_bottom_corner = rel_y >= win_h - corner_span;

    match (on_left, on_right, on_top, on_bottom) {
        (true, _, _, _) if in_top_corner => Some(ResizeEdge::TopLeft),
        (_, _, true, _) if in_left_corner => Some(ResizeEdge::TopLeft),
        (_, true, _, _) if in_top_corner => Some(ResizeEdge::TopRight),
        (_, _, true, _) if in_right_corner => Some(ResizeEdge::TopRight),
        (true, _, _, _) if in_bottom_corner => Some(ResizeEdge::BottomLeft),
        (_, _, _, true) if in_left_corner => Some(ResizeEdge::BottomLeft),
        (_, true, _, _) if in_bottom_corner => Some(ResizeEdge::BottomRight),
        (_, _, _, true) if in_right_corner => Some(ResizeEdge::BottomRight),
        (true, _, _, _) => Some(ResizeEdge::Left),
        (_, true, _, _) => Some(ResizeEdge::Right),
        (_, _, true, _) => Some(ResizeEdge::Top),
        (_, _, _, true) => Some(ResizeEdge::Bottom),
        _ => None,
    }
}

pub fn cursor_icon_for_resize_edge(edge: ResizeEdge) -> smithay::input::pointer::CursorIcon {
    use smithay::input::pointer::CursorIcon;
    match edge {
        ResizeEdge::Top => CursorIcon::NResize,
        ResizeEdge::Bottom => CursorIcon::SResize,
        ResizeEdge::Left => CursorIcon::WResize,
        ResizeEdge::Right => CursorIcon::EResize,
        ResizeEdge::TopLeft => CursorIcon::NwResize,
        ResizeEdge::BottomRight => CursorIcon::SeResize,
        ResizeEdge::TopRight => CursorIcon::NeResize,
        ResizeEdge::BottomLeft => CursorIcon::SwResize,
        _ => CursorIcon::Default,
    }
}

/// Busca en la pila Z de ventanas si el punto del cursor se encuentra sobre el borde de redimensión de alguna ventana visible.
pub fn find_window_resize_edge_under(
    space: &smithay::desktop::Space<Window>,
    point: Point<f64, Logical>,
    thickness: f64,
    buttons_right: bool,
) -> Option<(Window, ResizeEdge, Point<i32, Logical>)> {
    for window in space.elements().rev() {
        let Some(loc) = space.element_location(window) else {
            continue;
        };
        if let Some(edge) =
            check_window_resize_edge(window, loc, point, thickness, buttons_right)
        {
            return Some((window.clone(), edge, loc));
        }
        let geo = window.geometry();
        let ssd_top = if crate::state::window_uses_ssd(window) {
            crate::ssd::SSD_TITLEBAR_HEIGHT
        } else {
            0
        };
        let full_rect = Rectangle::new(
            Point::from((loc.x, loc.y - ssd_top)),
            Size::from((geo.size.w, geo.size.h + ssd_top)),
        )
        .to_f64();
        if full_rect.contains(point) {
            return None;
        }
    }
    None
}

/// Determina si `(rel_x, rel_y)` cae en la zona protegida de los botones semáforo macOS
/// (izquierda o derecha) donde nunca debe activarse un borde de redimensión del servidor.
pub fn is_in_traffic_light_resize_exclusion(
    rel_x: f64,
    rel_y: f64,
    win_w: f64,
    buttons_right: bool,
) -> bool {
    let in_traffic_x = if buttons_right {
        rel_x >= (win_w - 83.0).max(0.0) && rel_x <= win_w - 4.0
    } else {
        rel_x >= 4.0 && rel_x <= 83.0
    };
    in_traffic_x && rel_y > 2.0 && rel_y <= 32.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_drag_reaches_every_zone() {
        use crate::state::SnapMode::*;
        let zone = Rectangle::new((100, 30).into(), (900, 600).into());
        let at = |x: f64, y: f64| option_snap_mode((100.0 + 900.0 * x, 30.0 + 600.0 * y).into(), zone);
        let rows = [0.05, 0.5, 0.95].map(|y| [0.05, 0.5, 0.95].map(|x| at(x, y)));
        assert_eq!(rows, [
            [TopLeftQuarter, TopHalf, TopRightQuarter],
            [LeftHalf, Maximize, RightHalf],
            [BottomLeftQuarter, BottomHalf, BottomRightQuarter],
        ]);
        // Sobre la barra de menús o el Dock, la fila de al lado.
        assert_eq!((at(0.5, -0.04), at(0.5, 1.1)), (TopHalf, BottomHalf));
    }

    #[test]
    fn traffic_light_resize_exclusion_protects_left_and_right_layouts() {
        // Izquierda: botones en x ≈ 20, 40, 60; y ≈ 19
        assert!(is_in_traffic_light_resize_exclusion(20.0, 19.0, 800.0, false));
        assert!(is_in_traffic_light_resize_exclusion(6.0, 19.0, 800.0, false));
        assert!(!is_in_traffic_light_resize_exclusion(2.0, 19.0, 800.0, false));
        assert!(!is_in_traffic_light_resize_exclusion(20.0, 1.5, 800.0, false));
        assert!(!is_in_traffic_light_resize_exclusion(780.0, 19.0, 800.0, false));

        // Derecha: botones en x ≈ 740, 760, 780; y ≈ 19
        assert!(is_in_traffic_light_resize_exclusion(780.0, 19.0, 800.0, true));
        assert!(is_in_traffic_light_resize_exclusion(794.0, 19.0, 800.0, true));
        assert!(!is_in_traffic_light_resize_exclusion(798.0, 19.0, 800.0, true));
        assert!(!is_in_traffic_light_resize_exclusion(780.0, 1.5, 800.0, true));
        assert!(!is_in_traffic_light_resize_exclusion(20.0, 19.0, 800.0, true));
    }
}

/// `PopupPointerGrab` de Smithay que se puede volver a armar con el serial de cada pulsación
/// dentro del popup.
///
/// Smithay solo acepta `wl_data_device.start_drag` si su serial es el del grab de puntero activo.
/// Con un popup abierto ese grab lleva el serial del clic que lo abrió, no el de la pulsación
/// con la que el cliente empieza a arrastrar, así que el arrastre se rechazaba sin aviso (p. ej.
/// sacar un elemento del menú del portapapeles de la barra). Al pulsar dentro del popup el grab
/// se reinstala con el serial de esa pulsación (`MalusState::rearm_popup_pointer_grab`); mientras
/// tanto `unset` no hace nada para no soltar el grab de teclado del popup.
pub struct RearmablePopupPointerGrab {
    inner: smithay::desktop::PopupPointerGrab<MalusState>,
}

impl RearmablePopupPointerGrab {
    pub fn new(popup_grab: &smithay::desktop::PopupGrab<MalusState>) -> Self {
        Self { inner: smithay::desktop::PopupPointerGrab::new(popup_grab) }
    }
}

impl PointerGrab<MalusState> for RearmablePopupPointerGrab {
    fn motion(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        focus: Option<(smithay::reexports::wayland_server::protocol::wl_surface::WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        self.inner.motion(data, handle, focus, event);
    }

    fn relative_motion(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        focus: Option<(smithay::reexports::wayland_server::protocol::wl_surface::WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        self.inner.relative_motion(data, handle, focus, event);
    }

    fn button(&mut self, data: &mut MalusState, handle: &mut PointerInnerHandle<'_, MalusState>, event: &ButtonEvent) {
        self.inner.button(data, handle, event);
    }

    fn axis(&mut self, data: &mut MalusState, handle: &mut PointerInnerHandle<'_, MalusState>, details: AxisFrame) {
        self.inner.axis(data, handle, details);
    }

    fn frame(&mut self, data: &mut MalusState, handle: &mut PointerInnerHandle<'_, MalusState>) {
        self.inner.frame(data, handle);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeBeginEvent,
    ) {
        self.inner.gesture_swipe_begin(data, handle, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        self.inner.gesture_swipe_update(data, handle, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureSwipeEndEvent,
    ) {
        self.inner.gesture_swipe_end(data, handle, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchBeginEvent,
    ) {
        self.inner.gesture_pinch_begin(data, handle, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchUpdateEvent,
    ) {
        self.inner.gesture_pinch_update(data, handle, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GesturePinchEndEvent,
    ) {
        self.inner.gesture_pinch_end(data, handle, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureHoldBeginEvent,
    ) {
        self.inner.gesture_hold_begin(data, handle, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut MalusState,
        handle: &mut PointerInnerHandle<'_, MalusState>,
        event: &GestureHoldEndEvent,
    ) {
        self.inner.gesture_hold_end(data, handle, event);
    }

    fn start_data(&self) -> &GrabStartData<MalusState> {
        self.inner.start_data()
    }

    fn unset(&mut self, data: &mut MalusState) {
        if data.popup_pointer_rearming {
            return;
        }
        self.inner.unset(data);
    }
}
