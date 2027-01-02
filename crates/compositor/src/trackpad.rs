//! Gestos del trackpad que libinput no da hechos: abrir el centro de notificaciones desde el borde
//! derecho, el zoom inteligente (dos toques con dos dedos) y dónde se hace el clic secundario.
//!
//! libinput no dice en qué parte del trackpad están los dedos. Se le pregunta al kernel por el mismo
//! dispositivo que ya abrió la sesión ([`PadInterface`]): esa consulta solo lee, no gasta eventos.
//! Lo que decide cada gesto no toca el compositor, para poder probarlo sin trackpad.

use malus_de_common::config::{InputConfig, TrackpadPrefsConfig};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
/// Botones «Atrás» y «Adelante» de un ratón: lo que entienden las aplicaciones para cambiar de página.
pub const BTN_BACK: u32 = 0x113;
pub const BTN_FORWARD: u32 = 0x114;

/// Lo que se espera al segundo toque antes de dar el clic secundario por bueno.
pub const DOUBLE_TAP: Duration = Duration::from_millis(300);
/// Franja del borde derecho donde empieza el gesto del centro de notificaciones.
const EDGE: f64 = 0.90;
/// Recorrido con el que se sabe hacia dónde van los dedos, y con el que se abre el centro.
const DECIDE: f64 = 10.0;
const OPEN: f64 = 40.0;
/// Esquina inferior izquierda del clic secundario.
const CORNER: (f64, f64) = (0.5, 0.80);

// ---- Dónde están los dedos ----

const ABS_MT_POSITION_X: u32 = 0x35;
const ABS_MT_POSITION_Y: u32 = 0x36;
const ABS_MT_TRACKING_ID: u32 = 0x39;
/// Ningún trackpad sigue más dedos.
const SLOTS: usize = 16;

/// `struct input_absinfo` del kernel.
#[repr(C)]
#[derive(Default)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

/// `struct input_mt_request_layout` del kernel.
#[repr(C)]
struct Slots {
    code: u32,
    values: [i32; SLOTS],
}

/// `_IOR('E', nr, size)`.
const fn ior(nr: u32, size: usize) -> libc::c_ulong {
    ((2 << 30) | ((size as u32) << 16) | ((b'E' as u32) << 8) | nr) as libc::c_ulong
}

fn axis_range(fd: &OwnedFd, axis: u32) -> Option<(f64, f64)> {
    let mut info = AbsInfo::default();
    let code = ior(0x40 + axis, std::mem::size_of::<AbsInfo>());
    // SAFETY: el kernel escribe un `input_absinfo` en `info`, que tiene su misma forma.
    let ok = unsafe { libc::ioctl(fd.as_raw_fd(), code as _, &mut info) } >= 0;
    (ok && info.maximum > info.minimum).then(|| (info.minimum as f64, info.maximum as f64))
}

fn slot_values(fd: &OwnedFd, axis: u32) -> Option<[i32; SLOTS]> {
    // Con menos huecos de los pedidos, el kernel deja los demás como estaban: sin dedo.
    let mut slots = Slots { code: axis, values: [-1; SLOTS] };
    let code = ior(0x0a, std::mem::size_of::<Slots>());
    // SAFETY: el kernel escribe como mucho `size_of::<Slots>()` bytes, que van en la petición.
    let ok = unsafe { libc::ioctl(fd.as_raw_fd(), code as _, &mut slots) } >= 0;
    ok.then_some(slots.values)
}

/// Si el dispositivo manda movimientos relativos: es un ratón. Un trackpad solo dice dónde están los dedos.
fn moves_relatively(fd: &OwnedFd) -> bool {
    const EV_REL: u32 = 0x02;
    let mut axes = [0u8; 2];
    let code = ior(0x20 + EV_REL, axes.len());
    // SAFETY: el kernel escribe como mucho `axes.len()` bytes, que van en la petición.
    let ok = unsafe { libc::ioctl(fd.as_raw_fd(), code as _, axes.as_mut_ptr()) } >= 0;
    // Los dos primeros bits son `REL_X` y `REL_Y`.
    ok && axes[0] & 3 == 3
}

struct Pad {
    fd: OwnedFd,
    /// El que usa libinput, para saber cuándo lo cierra.
    original: RawFd,
    /// Ratón con superficie táctil.
    mouse: bool,
}

/// Trackpads y ratones táctiles abiertos por la sesión, por su nombre en el sistema (`event7`).
#[derive(Clone, Default)]
pub struct Pads(Rc<RefCell<HashMap<String, Pad>>>);

impl Pads {
    fn remember(&self, path: &Path, fd: &OwnedFd) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        self.0.borrow_mut().remove(name);
        if axis_range(fd, ABS_MT_POSITION_X).is_some() {
            if let Ok(copy) = fd.try_clone() {
                let pad = Pad { mouse: moves_relatively(fd), original: fd.as_raw_fd(), fd: copy };
                self.0.borrow_mut().insert(name.to_string(), pad);
            }
        }
    }

    fn forget(&self, original: RawFd) {
        self.0.borrow_mut().retain(|_, pad| pad.original != original);
    }

    pub fn is_mouse(&self, name: &str) -> bool {
        self.0.borrow().get(name).is_some_and(|pad| pad.mouse)
    }

    /// Otro descriptor del ratón táctil `name`, para enterarse de cuándo cambian los dedos.
    pub fn watch(&self, name: &str) -> Option<OwnedFd> {
        self.0.borrow().get(name).filter(|pad| pad.mouse)?.fd.try_clone().ok()
    }

    /// Dedos sobre el trackpad o el ratón `name`, de `(0, 0)` arriba a la izquierda a `(1, 1)`. `None` si
    /// no es táctil o no contesta.
    pub fn contacts(&self, name: &str) -> Option<Vec<(f64, f64)>> {
        let pads = self.0.borrow();
        let fd = &pads.get(name)?.fd;
        let (left, right) = axis_range(fd, ABS_MT_POSITION_X)?;
        let (top, bottom) = axis_range(fd, ABS_MT_POSITION_Y)?;
        let ids = slot_values(fd, ABS_MT_TRACKING_ID)?;
        let xs = slot_values(fd, ABS_MT_POSITION_X)?;
        let ys = slot_values(fd, ABS_MT_POSITION_Y)?;
        let place = |v: i32, from: f64, to: f64| ((v as f64 - from) / (to - from)).clamp(0.0, 1.0);
        Some((0..SLOTS).filter(|i| ids[*i] >= 0).map(|i| (place(xs[i], left, right), place(ys[i], top, bottom))).collect())
    }
}

/// Lo que abre los dispositivos para libinput, apuntando además los trackpads.
pub struct PadInterface<I> {
    inner: I,
    pads: Pads,
}

impl<I> PadInterface<I> {
    pub fn new(inner: I, pads: Pads) -> Self {
        Self { inner, pads }
    }
}

impl<I: smithay::reexports::input::LibinputInterface> smithay::reexports::input::LibinputInterface for PadInterface<I> {
    fn open_restricted(&mut self, path: &Path, flags: i32) -> Result<OwnedFd, i32> {
        let fd = self.inner.open_restricted(path, flags)?;
        self.pads.remember(path, &fd);
        Ok(fd)
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        self.pads.forget(fd.as_raw_fd());
        self.inner.close_restricted(fd);
    }
}

// ---- Qué significa cada cosa ----

/// Qué hacer con un botón que manda el trackpad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    /// Entregarlo, quizá como otro botón.
    Deliver(u32),
    Swallow,
    /// Primer toque con dos dedos: si no llega otro en [`DOUBLE_TAP`], es un clic secundario. El número lo
    /// identifica para [`Trackpad::take_waiting`].
    Wait(u64),
    /// Segundo toque: zoom inteligente.
    SmartZoom,
}

/// Qué hacer con un desplazamiento de dos dedos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    Pass,
    Swallow,
    OpenNotifications,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Edge {
    /// No hay dedos desplazándose.
    #[default]
    Idle,
    /// Empezó en el borde; aún no se sabe hacia dónde va.
    Deciding(f64, f64),
    /// Es el gesto; falta recorrido.
    Pulling(f64),
    /// Ya abrió el centro: el resto del movimiento no llega a las ventanas.
    Done,
    /// Es un desplazamiento corriente.
    Scrolling,
}

#[derive(Default)]
pub struct Trackpad {
    pub pads: Pads,
    pub prefs: TrackpadPrefsConfig,
    /// Botón que llegó → botón que se entregó (`None`: no se entregó).
    pressed: HashMap<u32, Option<u32>>,
    waiting: Option<(u64, Instant)>,
    taps: u64,
    edge: Edge,
}

impl Trackpad {
    pub fn new(prefs: TrackpadPrefsConfig) -> Self {
        Self { prefs, ..Self::default() }
    }

    /// Pasar página con tres dedos.
    pub fn pages_with_three(&self) -> bool {
        self.prefs.swipe_pages_idx >= 2
    }

    /// Se aprieta `button`. `contacts` son los dedos que hay puestos: sin ninguno es un toque, que libinput
    /// anuncia cuando ya se han levantado.
    pub fn press(&mut self, button: u32, contacts: &[(f64, f64)], input: &InputConfig, now: Instant) -> Click {
        let click = self.meaning(button, contacts, input, now);
        self.pressed.insert(button, if let Click::Deliver(as_button) = click { Some(as_button) } else { None });
        click
    }

    fn meaning(&mut self, button: u32, contacts: &[(f64, f64)], input: &InputConfig, now: Instant) -> Click {
        let tapped = contacts.is_empty();
        let mode = input.trackpad_secondary_click.as_str();
        match button {
            BTN_LEFT if mode == "bottom_left" && matches!(contacts, [(x, y)] if *x < CORNER.0 && *y > CORNER.1) => Click::Deliver(BTN_RIGHT),
            BTN_RIGHT if tapped && self.prefs.smart_zoom => {
                if self.waiting.take().is_some_and(|(_, at)| now.duration_since(at) <= DOUBLE_TAP) {
                    return Click::SmartZoom;
                }
                self.taps += 1;
                self.waiting = Some((self.taps, now));
                Click::Wait(self.taps)
            }
            BTN_RIGHT if tapped && mode == "off" => Click::Swallow,
            // libinput pone el clic secundario a la derecha o con dos dedos: ahí no toca.
            BTN_RIGHT if !tapped && matches!(mode, "off" | "bottom_left") => Click::Deliver(BTN_LEFT),
            _ => Click::Deliver(button),
        }
    }

    /// Se aprieta `button` en un ratón. Con el clic secundario desactivado, los dos lados hacen el mismo.
    pub fn press_mouse(&mut self, button: u32, input: &InputConfig) -> u32 {
        let given = if button == BTN_RIGHT && input.mouse_secondary_click == "off" { BTN_LEFT } else { button };
        self.pressed.insert(button, Some(given));
        given
    }

    /// Marca `button` como consumido para que al soltarse tampoco se entregue a las ventanas.
    pub fn swallow_press(&mut self, button: u32) {
        self.pressed.insert(button, None);
    }

    /// Se suelta `button`: el botón que hay que soltar, si se llegó a entregar.
    pub fn release(&mut self, button: u32) -> Option<u32> {
        self.pressed.remove(&button).unwrap_or(Some(button))
    }

    /// Pasó el tiempo del segundo toque: si `tap` sigue esperando, hay que dar el clic secundario.
    pub fn take_waiting(&mut self, tap: u64, input: &InputConfig) -> bool {
        if self.waiting.is_none_or(|(id, _)| id != tap) {
            return false;
        }
        self.waiting = None;
        input.trackpad_secondary_click != "off"
    }

    /// Desplazamiento de dos dedos: `dx` y `dy` son lo que se mueven los dedos, y `(0, 0)` que se han
    /// levantado. `contacts` solo se consulta al empezar.
    pub fn scroll(&mut self, dx: f64, dy: f64, center_open: bool, contacts: impl FnOnce() -> Option<Vec<(f64, f64)>>) -> Scroll {
        if dx == 0.0 && dy == 0.0 {
            let was = std::mem::take(&mut self.edge);
            return if matches!(was, Edge::Pulling(_) | Edge::Done) { Scroll::Swallow } else { Scroll::Pass };
        }
        if self.edge == Edge::Idle {
            let from_edge = self.prefs.notification_center_gesture
                && !center_open
                && contacts().is_some_and(|fingers| fingers.len() == 2 && fingers.iter().any(|(x, _)| *x >= EDGE));
            self.edge = if from_edge { Edge::Deciding(0.0, 0.0) } else { Edge::Scrolling };
        }
        match &mut self.edge {
            Edge::Deciding(x, y) => {
                *x += dx;
                *y += dy;
                let (x, y) = (*x, *y);
                if x.abs().max(y.abs()) >= DECIDE {
                    self.edge = if -x > y.abs() * 1.5 { Edge::Pulling(-x) } else { Edge::Scrolling };
                }
                Scroll::Swallow
            }
            Edge::Pulling(far) => {
                *far -= dx;
                if *far < OPEN {
                    return Scroll::Swallow;
                }
                self.edge = Edge::Done;
                Scroll::OpenNotifications
            }
            Edge::Done => Scroll::Swallow,
            Edge::Idle | Edge::Scrolling => Scroll::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: [(f64, f64); 2] = [(0.4, 0.5), (0.6, 0.5)];

    fn config(secondary: &str) -> InputConfig {
        InputConfig { trackpad_secondary_click: secondary.into(), ..InputConfig::default() }
    }

    #[test]
    fn one_two_finger_tap_is_a_late_secondary_click_and_two_are_a_zoom() {
        let (mut pad, input, start) = (Trackpad::default(), config("two_fingers"), Instant::now());
        let Click::Wait(tap) = pad.press(BTN_RIGHT, &[], &input, start) else { panic!("un toque espera") };
        assert_eq!(pad.release(BTN_RIGHT), None);
        assert!(pad.take_waiting(tap, &input));
        assert!(!pad.take_waiting(tap, &input), "el clic se da una vez");

        let Click::Wait(tap) = pad.press(BTN_RIGHT, &[], &input, start) else { panic!("un toque espera") };
        pad.release(BTN_RIGHT);
        assert_eq!(pad.press(BTN_RIGHT, &[], &input, start + Duration::from_millis(200)), Click::SmartZoom);
        assert!(!pad.take_waiting(tap, &input), "el primer toque ya no es un clic");
    }

    #[test]
    fn pressing_the_pad_never_waits() {
        let (mut pad, input) = (Trackpad::default(), config("two_fingers"));
        assert_eq!(pad.press(BTN_RIGHT, &TWO, &input, Instant::now()), Click::Deliver(BTN_RIGHT));
        assert_eq!(pad.release(BTN_RIGHT), Some(BTN_RIGHT));
        pad.prefs.smart_zoom = false;
        assert_eq!(pad.press(BTN_RIGHT, &[], &input, Instant::now()), Click::Deliver(BTN_RIGHT));
    }

    #[test]
    fn the_secondary_click_goes_where_it_was_chosen() {
        let (mut pad, now) = (Trackpad::default(), Instant::now());
        let left = config("bottom_left");
        assert_eq!(pad.press(BTN_LEFT, &[(0.2, 0.95)], &left, now), Click::Deliver(BTN_RIGHT));
        assert_eq!(pad.release(BTN_LEFT), Some(BTN_RIGHT), "se suelta el que se apretó");
        assert_eq!(pad.press(BTN_LEFT, &[(0.2, 0.5)], &left, now), Click::Deliver(BTN_LEFT));
        assert_eq!(pad.press(BTN_RIGHT, &[(0.9, 0.95)], &left, now), Click::Deliver(BTN_LEFT));

        let off = config("off");
        assert_eq!(pad.press(BTN_RIGHT, &TWO, &off, now), Click::Deliver(BTN_LEFT));
        let Click::Wait(tap) = pad.press(BTN_RIGHT, &[], &off, now) else { panic!("puede ser un zoom") };
        assert!(!pad.take_waiting(tap, &off), "desactivado, un toque no hace nada");
        pad.prefs.smart_zoom = false;
        assert_eq!(pad.press(BTN_RIGHT, &[], &off, now), Click::Swallow);
    }

    #[test]
    fn a_mouse_without_secondary_click_only_clicks() {
        let mut pad = Trackpad::default();
        let mut input = InputConfig::default();
        assert_eq!(pad.press_mouse(BTN_RIGHT, &input), BTN_RIGHT);
        assert_eq!(pad.release(BTN_RIGHT), Some(BTN_RIGHT));
        input.mouse_secondary_click = "off".into();
        assert_eq!(pad.press_mouse(BTN_RIGHT, &input), BTN_LEFT);
        assert_eq!(pad.release(BTN_RIGHT), Some(BTN_LEFT));
    }

    #[test]
    fn pulling_from_the_right_edge_opens_the_center_once() {
        let mut pad = Trackpad::default();
        let edge = || Some(vec![(0.86, 0.5), (0.97, 0.5)]);
        let seen: Vec<Scroll> = (0..10).map(|_| pad.scroll(-8.0, 0.5, false, edge)).collect();
        assert_eq!(seen.iter().filter(|s| **s == Scroll::OpenNotifications).count(), 1);
        assert!(!seen.contains(&Scroll::Pass), "las ventanas no se enteran");
        assert_eq!(pad.scroll(0.0, 0.0, true, edge), Scroll::Swallow);
        assert_eq!(pad.scroll(0.0, 9.0, true, edge), Scroll::Pass, "el siguiente desplazamiento es normal");
    }

    #[test]
    fn other_scrolls_reach_the_windows() {
        let edge = || Some(vec![(0.86, 0.5), (0.97, 0.5)]);
        for (dx, dy, contacts) in [(0.0, 8.0, edge()), (8.0, 0.0, edge()), (-8.0, 0.0, Some(TWO.to_vec())), (-8.0, 0.0, None)] {
            let mut pad = Trackpad::default();
            for _ in 0..3 {
                pad.scroll(dx, dy, false, || contacts.clone());
            }
            assert_eq!(pad.scroll(dx, dy, false, || contacts.clone()), Scroll::Pass, "{dx} {dy}");
        }
        let mut off = Trackpad::default();
        off.prefs.notification_center_gesture = false;
        assert_eq!(off.scroll(-8.0, 0.0, false, edge), Scroll::Pass);
    }

    #[test]
    fn the_kernel_requests_have_the_right_numbers() {
        // `EVIOCGABS(ABS_MT_POSITION_X)` y `EVIOCGMTSLOTS(68)`, de <linux/input.h>.
        assert_eq!(ior(0x40 + ABS_MT_POSITION_X, std::mem::size_of::<AbsInfo>()), 0x8018_4575);
        assert_eq!(ior(0x0a, std::mem::size_of::<Slots>()), 0x8044_450a);
    }
}
