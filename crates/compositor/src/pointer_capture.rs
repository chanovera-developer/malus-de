//! Captura del ratón para juegos y clientes de escritorio remoto.
use crate::{backend::drm::resolve_target_under, state::MalusState};
use smithay::{
    input::pointer::{PointerHandle, RelativeMotionEvent},
    utils::{Logical, Point},
    wayland::{
        compositor::{get_parent, RegionAttributes},
        pointer_constraints::{with_pointer_constraint, PointerConstraint, PointerConstraintsHandler},
    },
};
use wayland_server::{protocol::wl_surface::WlSurface, Resource, Weak};

type Position = Point<f64, Logical>;
type Pointer = PointerHandle<MalusState>;

smithay::delegate_relative_pointer!(MalusState);
smithay::delegate_pointer_constraints!(MalusState);

#[derive(Default)]
pub struct Capture {
    // Super+Esc impide que una restricción persistente recapture el ratón de inmediato.
    released: Option<Weak<WlSurface>>,
    pending: bool,
    last_absolute: Option<Position>,
}

impl PointerConstraintsHandler for MalusState {
    fn new_constraint(&mut self, _: &WlSurface, _: &Pointer) {
        self.capture.pending = true;
    }

    fn cursor_position_hint(&mut self, _: &WlSurface, _: &Pointer, _: Position) {
        // La posición es una sugerencia. Conservamos el punto de bloqueo al liberar.
    }
}

fn within(region: Option<&RegionAttributes>, local: Position) -> bool {
    region.is_none_or(|r| r.contains(local.to_i32_floor()))
}

fn focused(surface: &WlSurface, keyboard: &WlSurface) -> bool {
    let mut root = surface.clone();
    while root != *keyboard {
        let Some(parent) = get_parent(&root) else { return false };
        root = parent;
    }
    true
}

// Al chocar contra un borde, seguir desplazándose por el eje libre.
fn clip(start: Position, end: Position, valid: impl Fn(Position) -> bool) -> Position {
    if valid(end) { return end }
    let mut point = start;
    for horizontal in [true, false] {
        let mut limit = point;
        if horizontal { limit.x = end.x } else { limit.y = end.y }
        if valid(limit) {
            point = limit;
            continue;
        }
        for _ in 0..16 {
            let middle = point + (limit - point).downscale(2.0);
            if valid(middle) { point = middle } else { limit = middle }
        }
    }
    point
}

impl MalusState {
    /// Un dispositivo absoluto sigue indicando posiciones distintas durante el
    /// bloqueo. Restar la última muestra, no la posición fija del cursor.
    pub fn absolute_motion(&mut self, pointer: &Pointer, end: Position, utime: u64)
        -> Option<RelativeMotionEvent> {
        let previous = self.capture.last_absolute.take().unwrap_or_else(|| pointer.current_location());
        let motion = absolute_delta(previous, end, utime);
        if self.captured_motion(pointer, end, &motion) {
            self.capture.last_absolute = Some(end);
            None
        } else {
            Some(motion)
        }
    }

    pub fn release_pointer_capture(&mut self) -> bool {
        let Some(pointer) = self.seat.get_pointer() else { return false };
        let Some(surface) = pointer.current_focus() else { return false };
        with_pointer_constraint(&surface, &pointer, |constraint| {
            let Some(c) = constraint.filter(|c| c.is_active()) else { return false };
            c.deactivate();
            self.capture.released = Some(surface.downgrade());
            true
        })
    }

    /// Ejecutar fuera de las devoluciones de foco de Smithay, que mantienen el
    /// cerrojo del teclado o del puntero mientras notifican el cambio.
    pub fn refresh_pointer_capture(&mut self) {
        if !self.capture.pending && self.capture.released.is_none() { return }
        let Some(pointer) = self.seat.get_pointer() else { return };
        self.capture.pending = false;
        if let Some(surface) = pointer.current_focus() {
            self.constraint(&pointer, surface, pointer.current_location());
        } else {
            self.capture.released = None;
        }
    }

    pub fn pointer_focus_changed(&mut self) {
        self.capture.pending = true;
    }

    fn constraint(&mut self, pointer: &Pointer, surface: WlSurface, end: Position)
        -> Option<(Position, Position)> {
        if !surface.is_alive() { return None }
        if let Some(previous) = &self.capture.released {
            if previous.upgrade().ok().as_ref() == Some(&surface) { return None }
            self.capture.released = None;
        }
        // with_pointer_constraint mantiene el mutex de la superficie. Buscar la
        // ventana bajo el puntero dentro de ese cierre volvería a tomarlo.
        if !with_pointer_constraint(&surface, pointer, |c| c.is_some()) { return None }
        let start = pointer.current_location();
        let allowed = !self.is_session_locked() && !self.canopy.is_open()
            && !self.expose.active && !self.app_switcher.is_active
            && !self.screenshot_ui.is_open() && !self.ssd.grab_active
            && !self.spatial.is_capturing_universal_control()
            && self.seat.get_keyboard().and_then(|k| k.current_focus())
                .is_some_and(|keyboard| focused(&surface, &keyboard));
        let origin = allowed.then(|| resolve_target_under(self, start).0).flatten()
            .filter(|(s, _)| *s == surface);
        let (origin, locked, region) = activate(&surface, pointer, start, origin.map(|(_, loc)| loc))?;
        let point = if locked || start == end {
            start
        } else {
            clip(start, end, |point| {
                within(region.as_ref(), point - origin)
                    && resolve_target_under(self, point).0.is_some_and(|(s, _)| s == surface)
            })
        };
        Some((point, origin))
    }

    /// Si hay captura, entregar el delta completo incluso al tocar el borde.
    /// La posición absoluta puede quedar recortada o inmóvil.
    pub fn captured_motion(&mut self, pointer: &Pointer, end: Position,
        event: &RelativeMotionEvent) -> bool {
        let Some(surface) = pointer.current_focus() else { return false };
        let Some((point, origin)) = self.constraint(pointer, surface.clone(), end) else {
            return false;
        };
        let target = Some((surface, origin));
        pointer.relative_motion(self, target.clone(), event);
        if point != pointer.current_location() {
            self.last_pointer_location = Some(point);
            pointer.motion(self, target, &smithay::input::pointer::MotionEvent {
                location: point,
                serial: smithay::utils::SERIAL_COUNTER.next_serial(),
                time: (event.utime / 1000) as u32,
            });
        }
        pointer.frame(self);
        true
    }
}

fn activate(surface: &WlSurface, pointer: &Pointer, start: Position, origin: Option<Position>)
    -> Option<(Position, bool, Option<RegionAttributes>)> {
    with_pointer_constraint(surface, pointer, |constraint| {
        let c = constraint?;
        let Some(origin) = origin.filter(|loc| within(c.region(), start - *loc)) else {
            if c.is_active() { c.deactivate(); }
            return None;
        };
        if !c.is_active() { c.activate(); }
        let locked = matches!(&*c, PointerConstraint::Locked(_));
        let region = if locked { None } else { c.region().cloned() };
        Some((origin, locked, region))
    })
}

fn absolute_delta(start: Position, end: Position, utime: u64) -> RelativeMotionEvent {
    RelativeMotionEvent { delta: end - start, delta_unaccel: end - start, utime }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraint_regions_are_local_and_respect_holes() {
        use smithay::{utils::Rectangle, wayland::compositor::RectangleKind};
        let region = RegionAttributes { rects: vec![
            (RectangleKind::Add, Rectangle::new((5, 6).into(), (30, 20).into())),
            (RectangleKind::Subtract, Rectangle::new((7, 7).into(), (2, 2).into())),
        ] };
        let origin = Position::from((-500., 42.));
        assert!(within(Some(&region), Position::from((-495., 48.)) - origin));
        assert!(!within(Some(&region), Position::from((-492., 50.)) - origin));
        assert!(!within(Some(&region), (4.9, 6.).into()));
        assert!(!within(Some(&region), (35., 6.).into()));
        assert!(within(None, (0., 0.).into()));
    }

    #[test]
    fn confinement_slides_along_edges() {
        let valid = |p: Position| (0.0..100.0).contains(&p.x) && (0.0..50.0).contains(&p.y);
        let start = (40., 12.).into();
        let edge = clip(start, (300., 23.).into(), valid);
        assert!(valid(edge) && edge.x > 99.99 && edge.y == 23.);
        let corner = clip(start, (-12., 120.).into(), valid);
        assert!(valid(corner) && corner.x < 0.01 && corner.y > 49.99);
        assert_eq!(clip(start, (10., 10.).into(), valid), (10., 10.).into());
    }
}

#[cfg(test)]
mod protocol {
    use super::*;
    use std::{sync::{mpsc, Arc}, time::{Duration, Instant}};
    use wayland_client::{
        delegate_noop, globals::{registry_queue_init, GlobalListContents},
        protocol::{wl_compositor, wl_pointer, wl_registry, wl_seat, wl_surface},
        Connection, Dispatch, Proxy, QueueHandle,
    };
    use wayland_protocols::wp::{
        pointer_constraints::zv1::client::{
            zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
            zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
        },
        relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
            zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
        },
    };

    #[derive(Default)]
    struct Log(Vec<&'static str>);
    delegate_noop!(Log: wl_compositor::WlCompositor);
    delegate_noop!(Log: ignore wl_surface::WlSurface);
    delegate_noop!(Log: ignore wl_seat::WlSeat);
    delegate_noop!(Log: ignore wl_pointer::WlPointer);
    delegate_noop!(Log: ZwpRelativePointerManagerV1);
    delegate_noop!(Log: ZwpPointerConstraintsV1);

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Log {
        fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event,
            _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<ZwpLockedPointerV1, ()> for Log {
        fn event(log: &mut Self, _: &ZwpLockedPointerV1, event: zwp_locked_pointer_v1::Event,
            _: &(), _: &Connection, _: &QueueHandle<Self>) {
            match event {
                zwp_locked_pointer_v1::Event::Locked => log.0.push("locked"),
                zwp_locked_pointer_v1::Event::Unlocked => log.0.push("unlocked"),
                _ => {}
            }
        }
    }

    impl Dispatch<ZwpRelativePointerV1, ()> for Log {
        fn event(log: &mut Self, _: &ZwpRelativePointerV1, event: zwp_relative_pointer_v1::Event,
            _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let zwp_relative_pointer_v1::Event::RelativeMotion {
                utime_hi, utime_lo, dx, dy, dx_unaccel, dy_unaccel,
            } = event {
                assert_eq!((utime_hi, utime_lo), (3, 7));
                assert_eq!((dx, dy, dx_unaccel, dy_unaccel), (5.5, -3., 3., -2.));
                log.0.push("motion");
            }
        }
    }

    #[test]
    fn locked_client_receives_both_deltas_then_can_be_released() {
        let mut display = wayland_server::Display::<MalusState>::new().unwrap();
        let mut state = MalusState::new(&display);
        let pointer = state.seat.add_pointer();
        let (server, client) = std::os::unix::net::UnixStream::pair().unwrap();
        let peer = display.handle().insert_client(server, Arc::new(crate::state::ClientState::default())).unwrap();
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let conn = Connection::from_socket(client).unwrap();
            let (globals, mut queue) = registry_queue_init::<Log>(&conn).unwrap();
            let qh = queue.handle();
            let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=5, ()).unwrap();
            let seat: wl_seat::WlSeat = globals.bind(&qh, 4..=7, ()).unwrap();
            let relative: ZwpRelativePointerManagerV1 = globals.bind(&qh, 1..=1, ()).unwrap();
            let constraints: ZwpPointerConstraintsV1 = globals.bind(&qh, 1..=1, ()).unwrap();
            let wl = compositor.create_surface(&qh, ());
            let mouse = seat.get_pointer(&qh, ());
            let _relative = relative.get_relative_pointer(&mouse, &qh, ());
            let _lock = constraints.lock_pointer(&wl, &mouse, None, Lifetime::Oneshot, &qh, ());
            let mut log = Log::default();
            queue.roundtrip(&mut log).unwrap();
            tx.send(wl.id().protocol_id()).unwrap();
            while log.0.len() < 3 { queue.blocking_dispatch(&mut log).unwrap(); }
            assert_eq!(log.0, ["locked", "motion", "unlocked"]);
        });
        let start = Instant::now();
        while !thread.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(8));
            display.dispatch_clients(&mut state).unwrap();
            if let Ok(id) = rx.try_recv() {
                let surface: WlSurface = peer.object_from_protocol_id(&display.handle(), id).unwrap();
                let pos = (12., 20.).into();
                let target = Some((surface.clone(), Position::default()));
                pointer.motion(&mut state, target.clone(), &smithay::input::pointer::MotionEvent {
                    location: pos, time: 1, serial: smithay::utils::SERIAL_COUNTER.next_serial(),
                });
                assert!(activate(&surface, &pointer, pos, Some(Position::default())).unwrap().1);
                pointer.relative_motion(&mut state, target, &RelativeMotionEvent {
                    delta: (5.5, -3.).into(), delta_unaccel: (3., -2.).into(), utime: (3 << 32) | 7,
                });
                pointer.frame(&mut state);
                assert_eq!(pointer.current_location(), pos);
                assert!(state.release_pointer_capture());
                assert!(!state.release_pointer_capture());
                assert!(with_pointer_constraint(&surface, &pointer, |c| c.is_none()));
            }
            display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        thread.join().unwrap();
    }
}
