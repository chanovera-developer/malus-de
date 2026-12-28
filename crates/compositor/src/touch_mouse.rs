//! Gestos de un ratón con superficie táctil, como el Magic Mouse: dos toques para el zoom inteligente o
//! Mission Control, y deslizar de lado para pasar página o cambiar de espacio.
//!
//! Para libinput es un ratón corriente y no cuenta nada de los dedos. El kernel sí los sigue, y se le
//! pregunta como a un trackpad ([`crate::trackpad::Pads`]). Aquí solo se decide qué significan.

use malus_de_common::config::MousePrefsConfig;
use std::time::{Duration, Instant};

/// Lo que puede durar un toque, y lo que se espera al segundo.
const TAP: Duration = Duration::from_millis(220);
const DOUBLE: Duration = Duration::from_millis(450);
/// Lo que puede tardar un deslizamiento: el dedo que descansa y se recoloca va más despacio.
const SWIPE: Duration = Duration::from_millis(600);
/// Recorrido de un deslizamiento, en anchos del ratón, y lo que se puede mover un dedo que solo toca.
const FAR: f64 = 0.28;
const STILL: f64 = 0.10;
/// Alto de la superficie respecto a su ancho.
const TALL: f64 = 1.75;
/// Píxeles que se puede mover el puntero mientras tanto: si se mueve más, se está usando el ratón.
const TAP_TRAVEL: f64 = 12.0;
const SWIPE_TRAVEL: f64 = 80.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    SmartZoom,
    MissionControl,
    Page { back: bool },
    /// Espacio al que ir desde el actual: `1` el siguiente, `-1` el anterior.
    Space(isize),
}

struct Touch {
    since: Instant,
    fingers: usize,
    /// Centro de los dedos cuando se posó el último.
    from: (f64, f64),
    far: f64,
    /// Lo que se ha movido el puntero.
    travel: f64,
    /// Ya hizo su gesto, o no es ninguno.
    over: bool,
}

#[derive(Default)]
pub struct TouchMouse {
    pub prefs: MousePrefsConfig,
    touch: Option<Touch>,
    /// Cuándo acabó el último toque y con cuántos dedos.
    tap: Option<(Instant, usize)>,
}

impl TouchMouse {
    pub fn new(prefs: MousePrefsConfig) -> Self {
        Self { prefs, ..Self::default() }
    }

    /// El puntero se mueve `distance` píxeles.
    pub fn moved(&mut self, distance: f64) {
        if let Some(touch) = &mut self.touch {
            touch.travel += distance;
        }
    }

    /// Se aprieta un botón: los dedos están haciendo clic.
    pub fn clicked(&mut self) {
        self.tap = None;
        if let Some(touch) = &mut self.touch {
            touch.over = true;
        }
    }

    /// Dos dedos de lado son un gesto y no un desplazamiento.
    pub fn swallows_sideways(&self) -> bool {
        let two_fingers = self.prefs.swipe_fullscreen_apps || self.prefs.swipe_pages_idx >= 2;
        two_fingers && self.touch.as_ref().is_some_and(|touch| touch.fingers == 2)
    }

    /// Los dedos que hay ahora sobre el ratón, de `(0, 0)` a `(1, 1)`.
    pub fn touched(&mut self, contacts: &[(f64, f64)], now: Instant) -> Option<Gesture> {
        if contacts.is_empty() {
            let touch = self.touch.take()?;
            return self.lifted(touch, now);
        }
        let count = contacts.len() as f64;
        let center = contacts.iter().fold((0.0, 0.0), |sum, at| (sum.0 + at.0 / count, sum.1 + at.1 / count));
        let touch = self.touch.get_or_insert(Touch { since: now, fingers: 0, from: center, far: 0.0, travel: 0.0, over: false });
        if contacts.len() > touch.fingers {
            touch.fingers = contacts.len();
            touch.from = center;
        }
        // Al levantar uno, el centro salta: solo cuentan con todos puestos.
        if touch.over || contacts.len() < touch.fingers {
            return None;
        }
        let (dx, dy) = (center.0 - touch.from.0, (center.1 - touch.from.1) * TALL);
        touch.far = touch.far.max(dx.hypot(dy));
        if dx.hypot(dy) < FAR {
            return None;
        }
        touch.over = true;
        if dx.abs() < dy.abs() * 2.0 || now.duration_since(touch.since) > SWIPE || touch.travel > SWIPE_TRAVEL {
            return None;
        }
        let pages = self.prefs.swipe_pages_idx;
        match touch.fingers {
            1 if matches!(pages, 1 | 3) => Some(Gesture::Page { back: dx > 0.0 }),
            2 if pages >= 2 => Some(Gesture::Page { back: dx > 0.0 }),
            2 if self.prefs.swipe_fullscreen_apps => Some(Gesture::Space(if dx < 0.0 { 1 } else { -1 })),
            _ => None,
        }
    }

    fn lifted(&mut self, touch: Touch, now: Instant) -> Option<Gesture> {
        let before = self.tap.take();
        let tapped = !touch.over && touch.far < STILL && touch.travel < TAP_TRAVEL && now.duration_since(touch.since) <= TAP;
        if !tapped {
            return None;
        }
        if before.is_none_or(|(at, fingers)| fingers != touch.fingers || now.duration_since(at) > DOUBLE) {
            self.tap = Some((now, touch.fingers));
            return None;
        }
        match touch.fingers {
            1 if self.prefs.smart_zoom => Some(Gesture::SmartZoom),
            2 if self.prefs.mission_control_double_tap => Some(Gesture::MissionControl),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &[(f64, f64)] = &[(0.5, 0.3)];
    const TWO: &[(f64, f64)] = &[(0.35, 0.3), (0.65, 0.3)];

    fn mouse(pages: u8) -> TouchMouse {
        TouchMouse::new(MousePrefsConfig { smart_zoom: true, swipe_pages_idx: pages, swipe_fullscreen_apps: true, mission_control_double_tap: true })
    }

    /// Reproduce `(milisegundos, dedos)` y devuelve los gestos.
    fn play(mouse: &mut TouchMouse, steps: &[(u64, &[(f64, f64)])]) -> Vec<Gesture> {
        let start = Instant::now();
        steps.iter().filter_map(|(ms, contacts)| mouse.touched(contacts, start + Duration::from_millis(*ms))).collect()
    }

    fn slide(mouse: &mut TouchMouse, fingers: &[(f64, f64)], (dx, dy): (f64, f64), ms: u64) -> Vec<Gesture> {
        let start = Instant::now();
        let mut seen = Vec::new();
        for i in 0..=10 {
            let k = i as f64 / 10.0;
            let now: Vec<_> = fingers.iter().map(|(x, y)| (x + dx * k, y + dy * k)).collect();
            seen.extend(mouse.touched(&now, start + Duration::from_millis(ms * i / 10)));
        }
        seen.extend(mouse.touched(&[], start + Duration::from_millis(ms)));
        seen
    }

    #[test]
    fn two_taps_are_a_gesture_and_one_is_not() {
        assert_eq!(play(&mut mouse(0), &[(0, ONE), (90, &[]), (200, ONE), (290, &[])]), [Gesture::SmartZoom]);
        // El segundo dedo cae y se levanta un poco después que el primero.
        let steps: &[(u64, &[(f64, f64)])] = &[(0, &TWO[..1]), (15, TWO), (90, &TWO[1..]), (100, &[]), (200, TWO), (290, &[])];
        assert_eq!(play(&mut mouse(0), steps), [Gesture::MissionControl]);
        assert!(play(&mut mouse(0), &[(0, ONE), (90, &[])]).is_empty());
        assert!(play(&mut mouse(0), &[(0, ONE), (90, &[]), (900, ONE), (990, &[])]).is_empty(), "tarde");
        assert!(play(&mut mouse(0), &[(0, ONE), (90, &[]), (200, TWO), (290, &[])]).is_empty(), "otros dedos");
        assert!(play(&mut mouse(0), &[(0, ONE), (900, &[]), (1000, ONE), (1090, &[])]).is_empty(), "un dedo que descansa");
        let mut three = mouse(0);
        assert_eq!(play(&mut three, &[(0, ONE), (90, &[]), (200, ONE), (290, &[]), (400, ONE), (490, &[])]).len(), 1, "tres toques son un gesto");
    }

    #[test]
    fn clicking_or_moving_the_mouse_is_not_tapping() {
        let start = Instant::now();
        for spoil in [TouchMouse::clicked as fn(&mut TouchMouse), |mouse| mouse.moved(40.0)] {
            let mut mouse = mouse(0);
            for ms in [0, 200] {
                assert_eq!(mouse.touched(ONE, start + Duration::from_millis(ms)), None);
                spoil(&mut mouse);
                assert_eq!(mouse.touched(&[], start + Duration::from_millis(ms + 90)), None);
            }
        }
    }

    #[test]
    fn sliding_sideways_turns_pages_or_changes_space() {
        assert_eq!(slide(&mut mouse(1), ONE, (0.4, 0.0), 200), [Gesture::Page { back: true }]);
        assert_eq!(slide(&mut mouse(3), ONE, (-0.4, 0.0), 200), [Gesture::Page { back: false }]);
        assert_eq!(slide(&mut mouse(1), TWO, (-0.4, 0.0), 200), [Gesture::Space(1)]);
        assert_eq!(slide(&mut mouse(2), TWO, (-0.4, 0.0), 200), [Gesture::Page { back: false }]);
        assert!(slide(&mut mouse(0), ONE, (0.4, 0.0), 200).is_empty(), "desactivado");
        assert!(slide(&mut mouse(2), ONE, (0.4, 0.0), 200).is_empty(), "pide dos dedos");
    }

    #[test]
    fn scrolling_is_not_a_swipe() {
        assert!(slide(&mut mouse(3), ONE, (0.1, 0.5), 200).is_empty(), "hacia arriba");
        assert!(slide(&mut mouse(3), ONE, (0.4, 0.0), 1500).is_empty(), "despacio");
    }
}
