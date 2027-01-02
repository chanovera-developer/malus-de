//! Ayudas para quien no puede usar bien el teclado o el ratón: teclas especiales (los modificadores se quedan
//! pulsados al soltarlos), teclas lentas (hay que mantenerlas un momento) y teclas del ratón (el teclado
//! numérico mueve el puntero).
//!
//! [`AccessKeys`] decide qué teclas llegan y cuándo; se le da todo lo que llega del teclado físico, antes que a
//! los atajos. Los códigos son los de xkb.

use std::time::{Duration, Instant};

use malus_de_common::accessibility::InputAids;
use smithay::backend::input::{ButtonState, KeyState, Keycode};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::utils::SERIAL_COUNTER;

use crate::backend::drm::{pointer_button, relative_pointer_motion, trigger_emergency_compositor_exit, ButtonInput};
use crate::state::MalusState;

/// Lo que hay que mantener una tecla con las teclas lentas.
const SLOW: Duration = Duration::from_millis(300);
const STEP: Duration = Duration::from_millis(16);
/// Velocidad del puntero al empezar y al cabo de [`RAMP`], en px/s.
const SPEED: (f64, f64) = (60.0, 900.0);
const RAMP: f64 = 1.6;

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

#[cfg(test)]
const fn evdev(code: u32) -> u32 {
    code + 8
}

/// Modificador físico retenido por Tecleado fácil, en orden canónico (`⌃`, `⌥`, `⇧`, `⌘`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StickyModifier {
    Control,
    Option,
    Shift,
    Command,
}

/// Estado de retención de un modificador en Tecleado fácil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StickyState {
    /// Retenido hasta la próxima tecla o clic.
    Once,
    /// Bloqueado tras doble pulsación hasta volver a pulsarlo.
    Locked,
}

fn modifier_kind(code: u32) -> Option<StickyModifier> {
    match code.checked_sub(8)? {
        29 | 97 => Some(StickyModifier::Control),
        56 | 100 => Some(StickyModifier::Option),
        42 | 54 => Some(StickyModifier::Shift),
        125 | 126 => Some(StickyModifier::Command),
        _ => None,
    }
}

/// Mayúsculas, Control, Alt, AltGr y Super, a los dos lados.
fn is_modifier(code: u32) -> bool {
    modifier_kind(code).is_some()
}

/// Hacia dónde lleva el puntero cada tecla del teclado numérico.
fn direction(code: u32) -> Option<(f64, f64)> {
    Some(match code.checked_sub(8)? {
        71 => (-1.0, -1.0),
        72 => (0.0, -1.0),
        73 => (1.0, -1.0),
        75 => (-1.0, 0.0),
        77 => (1.0, 0.0),
        79 => (-1.0, 1.0),
        80 => (0.0, 1.0),
        81 => (1.0, 1.0),
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Out {
    Key(u32, bool),
    /// Volver con [`AccessKeys::ripen`] cuando pase [`SLOW`].
    Wait(u32, u64),
    Button(u32, bool),
    /// Empieza a moverse el puntero.
    Glide,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stuck {
    /// Hasta la próxima tecla.
    Once,
    /// Hasta que se pulse otra vez.
    Locked,
}

struct Held {
    code: u32,
    /// Se pulsó otra tecla con esta mantenida: era una combinación normal.
    used: bool,
}

#[derive(Default)]
pub struct AccessKeys {
    aids: InputAids,
    stuck: Vec<(u32, Stuck)>,
    held: Vec<Held>,
    /// Teclas pulsadas con algún modificador en [`Stuck::Once`].
    typed: Vec<u32>,
    pending: Vec<(u32, u64)>,
    token: u64,
    /// Teclas de dirección mantenidas.
    going: Vec<u32>,
    gliding: bool,
    since: Option<Instant>,
    /// Teclas del ratón mantenidas que no son de dirección, y el botón que sueltan al levantarse.
    pads: Vec<(u32, Option<u32>)>,
    /// El botón que pulsa el 5.
    button: Option<u32>,
    dragging: Option<u32>,
}

impl AccessKeys {
    /// Si hay algo que hacer con las teclas; si no, van directas.
    pub fn is_active(&self) -> bool {
        self.aids.sticky || self.aids.slow || self.aids.mouse || !self.stuck.is_empty() || !self.held.is_empty()
    }

    /// Modificadores retenidos actualmente en orden canónico (`⌃`, `⌥`, `⇧`, `⌘`).
    /// Si ambos lados (izquierdo y derecho) están retenidos, prevalece `Locked`.
    pub fn sticky_indicators(&self) -> Vec<(StickyModifier, StickyState)> {
        let mut out: Vec<(StickyModifier, StickyState)> = Vec::new();
        for &(code, stuck) in &self.stuck {
            let Some(kind) = modifier_kind(code) else { continue };
            let state = match stuck {
                Stuck::Once => StickyState::Once,
                Stuck::Locked => StickyState::Locked,
            };
            if let Some(entry) = out.iter_mut().find(|(k, _)| *k == kind) {
                if state == StickyState::Locked {
                    entry.1 = StickyState::Locked;
                }
            } else {
                out.push((kind, state));
            }
        }
        out.sort_by_key(|(k, _)| *k);
        out
    }

    /// Cambia las ayudas y suelta lo que tuvieran cogido las que se apagan.
    fn set(&mut self, aids: InputAids) -> Vec<Out> {
        let mut out = Vec::new();
        if !aids.sticky {
            out.extend(self.stuck.drain(..).map(|(code, _)| Out::Key(code, false)));
            self.typed.clear();
        }
        if !aids.slow {
            self.pending.clear();
        }
        if !aids.mouse {
            self.going.clear();
            self.since = None;
            out.extend(self.dragging.take().map(|button| Out::Button(button, false)));
            for (_, clicked) in &mut self.pads {
                out.extend(clicked.take().map(|button| Out::Button(button, false)));
            }
        }
        self.aids = aids;
        out
    }

    fn key(&mut self, code: u32, pressed: bool) -> Vec<Out> {
        if self.aids.slow && pressed {
            self.token += 1;
            self.pending.push((code, self.token));
            return vec![Out::Wait(code, self.token)];
        }
        if let Some(at) = self.pending.iter().position(|(c, _)| *c == code).filter(|_| !pressed) {
            self.pending.remove(at);
            return Vec::new();
        }
        self.accept(code, pressed)
    }

    /// Pasó [`SLOW`] desde que se pulsó `code`: cuenta si no se ha soltado.
    fn ripen(&mut self, code: u32, token: u64) -> Vec<Out> {
        let Some(at) = self.pending.iter().position(|p| *p == (code, token)) else { return Vec::new() };
        self.pending.remove(at);
        self.accept(code, true)
    }

    fn accept(&mut self, code: u32, pressed: bool) -> Vec<Out> {
        if let Some(out) = self.mouse_key(code, pressed) {
            return out;
        }
        if is_modifier(code) && (self.aids.sticky || self.held.iter().any(|h| h.code == code)) {
            return self.modifier(code, pressed);
        }
        let mut out = vec![Out::Key(code, pressed)];
        if pressed {
            self.held.iter_mut().for_each(|h| h.used = true);
            if !self.stuck.is_empty() {
                self.typed.push(code);
            }
        } else if let Some(at) = self.typed.iter().position(|c| *c == code) {
            self.typed.remove(at);
            out.extend(self.let_go());
        }
        out
    }

    fn modifier(&mut self, code: u32, pressed: bool) -> Vec<Out> {
        let stuck = self.stuck.iter().position(|(c, _)| *c == code);
        if pressed {
            self.held.push(Held { code, used: false });
            return if stuck.is_none() { vec![Out::Key(code, true)] } else { Vec::new() };
        }
        let Some(at) = self.held.iter().position(|h| h.code == code) else { return vec![Out::Key(code, false)] };
        let used = self.held.remove(at).used;
        match stuck.map(|at| (at, self.stuck[at].1)) {
            None if !used && self.aids.sticky => self.stuck.push((code, Stuck::Once)),
            Some((at, Stuck::Once)) if !used => self.stuck[at].1 = Stuck::Locked,
            None => return vec![Out::Key(code, false)],
            Some((at, _)) => {
                self.stuck.remove(at);
                return vec![Out::Key(code, false)];
            }
        }
        Vec::new()
    }

    /// Suelta los modificadores que solo valían para una tecla o un clic. Los que se están pulsando se
    /// soltarán con el dedo.
    fn let_go(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        let held = &self.held;
        self.stuck.retain(|(code, stuck)| {
            let keep = *stuck == Stuck::Locked;
            if !keep && !held.iter().any(|h| h.code == *code) {
                out.push(Out::Key(*code, false));
            }
            keep
        });
        out
    }

    /// El teclado numérico como ratón: 5 pulsa, 0 mantiene pulsado, el punto suelta, y `/` y `-` eligen el
    /// botón izquierdo o el derecho. `None` si no es cosa suya.
    fn mouse_key(&mut self, code: u32, pressed: bool) -> Option<Vec<Out>> {
        let direction = direction(code).is_some();
        if !pressed {
            if direction {
                let at = self.going.iter().position(|c| *c == code)?;
                self.going.remove(at);
                if self.going.is_empty() {
                    self.since = None;
                }
                return Some(Vec::new());
            }
            let at = self.pads.iter().position(|(c, _)| *c == code)?;
            return Some(self.pads.remove(at).1.map(|button| Out::Button(button, false)).into_iter().collect());
        }
        if !self.aids.mouse {
            return None;
        }
        if direction {
            self.going.push(code);
            return Some(if self.gliding { Vec::new() } else { vec![Out::Glide] });
        }
        let button = self.button.unwrap_or(LEFT);
        let mut on_release = None;
        let out = match code.checked_sub(8)? {
            // Con el botón mantenido por el 0, el 5 lo suelta.
            76 if self.dragging.is_some() => self.dragging.take().map(|b| Out::Button(b, false)),
            76 => {
                on_release = Some(button);
                Some(Out::Button(button, true))
            }
            82 if self.dragging.is_some() => None,
            82 => {
                self.dragging = Some(button);
                Some(Out::Button(button, true))
            }
            83 => self.dragging.take().map(|b| Out::Button(b, false)),
            98 => {
                self.button = None;
                None
            }
            74 => {
                self.button = Some(RIGHT);
                None
            }
            _ => return None,
        };
        self.pads.push((code, on_release));
        Some(out.into_iter().collect())
    }

    /// Lo que se mueve el puntero en este paso; `None` si ya no hay ninguna dirección pulsada.
    fn glide(&mut self, now: Instant) -> Option<(f64, f64)> {
        let (x, y) = self.going.iter().filter_map(|c| direction(*c)).fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        if self.going.is_empty() {
            self.gliding = false;
            return None;
        }
        self.gliding = true;
        let begun = *self.since.get_or_insert(now);
        let ramp = (now.duration_since(begun).as_secs_f64() / RAMP).min(1.0);
        let step = (SPEED.0 + (SPEED.1 - SPEED.0) * ramp * ramp) * STEP.as_secs_f64();
        let length = f64::hypot(x, y).max(1.0);
        Some((x / length * step, y / length * step))
    }
}

/// Milisegundos del reloj monótono, como los eventos de libinput.
fn now_msec() -> u32 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    (now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000) as u32
}

impl MalusState {
    /// Las ayudas de la entrada, de quien ha entrado o, antes de entrar, de la ventana de inicio de sesión.
    pub fn load_input_aids(&mut self) {
        let aids = if self.greeter_mode {
            {
                let login = malus_de_common::login_window::LoginWindow::load();
                InputAids::of_login(|aid| login.has(aid))
            }
        } else {
            InputAids::from(&malus_de_common::accessibility::AccessibilityConfig::load())
        };
        self.set_input_aids(aids);
    }

    pub fn set_input_aids(&mut self, aids: InputAids) {
        self.zoom.configure(&aids);
        let out = self.access_keys.set(aids);
        self.deliver(out);
        self.sync_sticky_hud();
    }

    /// Una tecla del teclado físico, con alguna ayuda activa.
    pub(crate) fn access_key(&mut self, code: u32, pressed: bool) {
        let out = self.access_keys.key(code, pressed);
        self.deliver(out);
        self.sync_sticky_hud();
    }

    /// Se ha soltado un botón del ratón: los modificadores que esperaban a una tecla ya han servido.
    pub(crate) fn access_button_released(&mut self) {
        if !self.access_keys.stuck.is_empty() {
            let out = self.access_keys.let_go();
            self.deliver(out);
            self.sync_sticky_hud();
        }
    }

    pub(crate) fn sync_sticky_hud(&mut self) {
        let items = self.access_keys.sticky_indicators();
        let output_name = self.preferred_osd_output_name();
        self.sticky_hud.sync(&items, output_name, Instant::now());
    }

    fn deliver(&mut self, out: Vec<Out>) {
        for event in out {
            match event {
                Out::Key(code, pressed) => self.send_key(code, pressed),
                Out::Wait(code, token) => self.after(SLOW, move |state| {
                    let out = state.access_keys.ripen(code, token);
                    state.deliver(out);
                    state.sync_sticky_hud();
                    None
                }),
                Out::Button(button, pressed) => {
                    let state = if pressed { ButtonState::Pressed } else { ButtonState::Released };
                    pointer_button(self, ButtonInput { button, state, time: now_msec() });
                    if !pressed {
                        self.access_button_released();
                    }
                }
                Out::Glide => {
                    self.glide_step();
                    self.after(STEP, |state| state.glide_step().then_some(STEP));
                }
            }
        }
    }

    fn glide_step(&mut self) -> bool {
        let Some((dx, dy)) = self.access_keys.glide(Instant::now()) else { return false };
        self.note_user_activity();
        relative_pointer_motion(self, dx, dy, now_msec());
        true
    }

    /// Llama a `then` dentro de `delay`, y otra vez mientras devuelva cuánto esperar.
    fn after(&self, delay: Duration, mut then: impl FnMut(&mut MalusState) -> Option<Duration> + 'static) {
        let Some(handle) = &self.loop_handle else { return };
        let armed = handle.insert_source(Timer::from_duration(delay), move |_, _, state: &mut MalusState| {
            then(state).map_or(TimeoutAction::Drop, TimeoutAction::ToDuration)
        });
        if let Err(err) = armed {
            tracing::warn!("No se pudo esperar a una tecla: {err}");
        }
    }

    fn send_key(&mut self, code: u32, pressed: bool) {
        let Some(keyboard) = self.seat.get_keyboard() else { return };
        let key_state = if pressed { KeyState::Pressed } else { KeyState::Released };
        let mut terminal = None;
        crate::shortcuts::dispatch_keyboard_input(
            self,
            &keyboard,
            Keycode::new(code),
            key_state,
            SERIAL_COUNTER.next_serial(),
            now_msec(),
            |vt| terminal = Some(vt),
            trigger_emergency_compositor_exit,
        );
        if terminal.is_some() {
            self.wanted_terminal = terminal;
        }
    }

    /// Inyecta una tecla virtual (código evdev) desde el teclado de accesibilidad en pantalla.
    pub fn inject_virtual_key(&mut self, evdev_code: u32, pressed: bool) {
        self.note_user_activity();
        let Some(keyboard) = self.seat.get_keyboard() else { return };
        let key_state = if pressed { KeyState::Pressed } else { KeyState::Released };
        crate::shortcuts::dispatch_keyboard_input(
            self,
            &keyboard,
            Keycode::new(evdev_code.saturating_add(8)),
            key_state,
            SERIAL_COUNTER.next_serial(),
            now_msec(),
            |_vt| {},
            |_reason| {},
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: u32 = evdev(42);
    const SUPER: u32 = evdev(125);
    const A: u32 = evdev(30);

    fn with(sticky: bool, slow: bool, mouse: bool) -> AccessKeys {
        let mut keys = AccessKeys::default();
        assert_eq!(keys.set(InputAids { sticky, slow, mouse, ..Default::default() }), []);
        keys
    }

    fn tap(keys: &mut AccessKeys, code: u32) -> Vec<Out> {
        let mut out = keys.key(code, true);
        out.extend(keys.key(code, false));
        out
    }

    #[test]
    fn a_tapped_modifier_waits_for_the_next_key() {
        let mut keys = with(true, false, false);
        assert_eq!(tap(&mut keys, SHIFT), [Out::Key(SHIFT, true)]);
        assert_eq!(keys.sticky_indicators(), [(StickyModifier::Shift, StickyState::Once)]);
        assert_eq!(tap(&mut keys, SUPER), [Out::Key(SUPER, true)]);
        assert_eq!(
            keys.sticky_indicators(),
            [
                (StickyModifier::Shift, StickyState::Once),
                (StickyModifier::Command, StickyState::Once),
            ]
        );
        assert_eq!(
            tap(&mut keys, A),
            [Out::Key(A, true), Out::Key(A, false), Out::Key(SHIFT, false), Out::Key(SUPER, false)]
        );
        assert!(keys.sticky_indicators().is_empty());
        assert_eq!(tap(&mut keys, A), [Out::Key(A, true), Out::Key(A, false)]);
    }

    #[test]
    fn sticky_indicators_order_and_track_locked_modifiers() {
        let mut keys = with(true, false, false);
        let _ = tap(&mut keys, SUPER);
        let _ = tap(&mut keys, SHIFT);
        let _ = tap(&mut keys, SHIFT); // doble pulsación -> bloqueado
        let _ = tap(&mut keys, evdev(29)); // Control
        assert_eq!(
            keys.sticky_indicators(),
            [
                (StickyModifier::Control, StickyState::Once),
                (StickyModifier::Shift, StickyState::Locked),
                (StickyModifier::Command, StickyState::Once),
            ]
        );
        // Al pulsar una tecla normal se sueltan Control y Command, pero Shift sigue bloqueado.
        let _ = tap(&mut keys, A);
        assert_eq!(keys.sticky_indicators(), [(StickyModifier::Shift, StickyState::Locked)]);
        // Una tercera pulsación de Shift lo libera por completo.
        let _ = tap(&mut keys, SHIFT);
        assert!(keys.sticky_indicators().is_empty());
    }

    #[test]
    fn twice_locks_it_and_a_third_time_lets_it_go() {
        let mut keys = with(true, false, false);
        tap(&mut keys, SHIFT);
        assert_eq!(tap(&mut keys, SHIFT), []);
        assert_eq!(tap(&mut keys, A), [Out::Key(A, true), Out::Key(A, false)]);
        assert_eq!(keys.let_go(), []);
        assert_eq!(tap(&mut keys, SHIFT), [Out::Key(SHIFT, false)]);
        assert!(keys.stuck.is_empty());
    }

    #[test]
    fn a_normal_combination_stays_normal() {
        let mut keys = with(true, false, false);
        let mut out = keys.key(SHIFT, true);
        out.extend(tap(&mut keys, A));
        out.extend(keys.key(SHIFT, false));
        assert_eq!(out, [Out::Key(SHIFT, true), Out::Key(A, true), Out::Key(A, false), Out::Key(SHIFT, false)]);
        // Una tecla que ya estaba pulsada no gasta el modificador.
        keys.key(A, true);
        tap(&mut keys, SHIFT);
        assert_eq!(keys.key(A, false), [Out::Key(A, false)]);
        assert_eq!(keys.set(InputAids::default()), [Out::Key(SHIFT, false)]);
    }

    #[test]
    fn slow_keys_ignore_what_is_let_go_too_soon() {
        let mut keys = with(false, true, false);
        assert_eq!(tap(&mut keys, A), [Out::Wait(A, 1)]);
        assert_eq!(keys.ripen(A, 1), []);
        assert_eq!(keys.key(A, true), [Out::Wait(A, 2)]);
        assert_eq!(keys.ripen(A, 1), []);
        assert_eq!(keys.ripen(A, 2), [Out::Key(A, true)]);
        assert_eq!(keys.key(A, false), [Out::Key(A, false)]);
    }

    #[test]
    fn turning_off_sticky_with_the_modifier_down_does_not_leave_it_stuck() {
        let mut keys = with(true, false, false);
        assert_eq!(keys.key(SHIFT, true), [Out::Key(SHIFT, true)]);
        keys.set(InputAids::default());
        assert!(keys.is_active());
        assert_eq!(keys.key(SHIFT, false), [Out::Key(SHIFT, false)]);
        assert!(!keys.is_active());
    }

    #[test]
    fn the_keypad_moves_clicks_and_drags() {
        let mut keys = with(false, false, true);
        let start = Instant::now();
        let right = evdev(77);
        assert_eq!(keys.key(right, true), [Out::Glide]);
        let first = keys.glide(start).unwrap();
        let later = keys.glide(start + Duration::from_secs(2)).unwrap();
        assert!(first.0 > 0.0 && first.1 == 0.0 && later.0 > 10.0 * first.0);
        // Una segunda dirección no abre otro movimiento, y en diagonal no va más deprisa.
        assert_eq!(keys.key(evdev(80), true), []);
        let slanted = keys.glide(start + Duration::from_secs(2)).unwrap();
        assert!((slanted.0.hypot(slanted.1) - later.0).abs() < 1e-9);
        keys.key(right, false);
        keys.key(evdev(80), false);
        assert_eq!(keys.glide(start), None);

        let five = evdev(76);
        assert_eq!(tap(&mut keys, five), [Out::Button(LEFT, true), Out::Button(LEFT, false)]);
        assert_eq!(tap(&mut keys, evdev(82)), [Out::Button(LEFT, true)]);
        assert_eq!(tap(&mut keys, five), [Out::Button(LEFT, false)]);
        tap(&mut keys, evdev(74));
        assert_eq!(tap(&mut keys, evdev(82)), [Out::Button(RIGHT, true)]);
        assert_eq!(tap(&mut keys, evdev(83)), [Out::Button(RIGHT, false)]);
        assert_eq!(tap(&mut keys, A), [Out::Key(A, true), Out::Key(A, false)]);
    }

    #[test]
    fn a_keypad_key_pressed_before_is_released_as_a_key() {
        let mut keys = with(false, false, false);
        let four = evdev(75);
        assert_eq!(keys.key(four, true), [Out::Key(four, true)]);
        keys.set(InputAids { mouse: true, ..Default::default() });
        assert_eq!(keys.key(four, false), [Out::Key(four, false)]);
    }
}
