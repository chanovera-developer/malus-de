//! Dónde sale un aviso: en el escritorio, con sonido o en la pantalla bloqueada. En la lista está siempre que la
//! app lo permita.

use malus_de_common::config::{AppNotificationRule, NotificationsConfig};

/// Cómo está la pantalla cuando llega.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Screen {
    pub locked: bool,
    pub off: bool,
    /// Se graba o la ve otro equipo.
    pub shared: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Delivery {
    pub banner: bool,
    pub sound: bool,
    /// Se puede enseñar en la pantalla bloqueada: ya, o en cuanto se bloquee.
    pub lock_screen: bool,
    /// Enciende las pantallas apagadas.
    pub wake: bool,
}

impl Delivery {
    pub fn decide(cfg: &NotificationsConfig, rule: &AppNotificationRule, screen: Screen, silenced: bool) -> Self {
        if silenced || !rule.enabled || (screen.shared && !cfg.when_shared) {
            return Self::default();
        }
        let lock_screen = cfg.when_locked && rule.lock_screen;
        let seen = if screen.locked { lock_screen } else { rule.desktop };
        if screen.off && !cfg.when_asleep {
            // Sin luz ni ruido, pero al volver está en la pantalla bloqueada.
            return Self { lock_screen, ..Self::default() };
        }
        Self {
            banner: rule.desktop && !screen.locked,
            sound: rule.sound && (lock_screen || !screen.locked),
            lock_screen,
            wake: screen.off && seen,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide(cfg: &NotificationsConfig, rule: &AppNotificationRule, screen: Screen) -> Delivery {
        Delivery::decide(cfg, rule, screen, false)
    }

    #[test]
    fn each_place_can_be_turned_off_on_its_own() {
        let (cfg, rule) = (NotificationsConfig::default(), AppNotificationRule::default());
        let open = Screen::default();
        let locked = Screen { locked: true, ..open };
        assert_eq!(decide(&cfg, &rule, open), Delivery { banner: true, sound: true, lock_screen: true, wake: false });
        assert_eq!(decide(&cfg, &rule, locked), Delivery { banner: false, sound: true, lock_screen: true, wake: false });
        // Sin escritorio sigue sonando.
        let rule = AppNotificationRule { desktop: false, ..rule };
        assert_eq!(decide(&cfg, &rule, open), Delivery { banner: false, sound: true, lock_screen: true, wake: false });
        // Una app que no sale en la pantalla bloqueada tampoco suena en ella.
        let rule = AppNotificationRule { lock_screen: false, ..AppNotificationRule::default() };
        assert_eq!(decide(&cfg, &rule, locked), Delivery::default());
        let cfg = NotificationsConfig { when_locked: false, ..cfg };
        assert_eq!(decide(&cfg, &AppNotificationRule::default(), locked), Delivery::default());
        assert_eq!(Delivery::decide(&cfg, &AppNotificationRule::default(), open, true), Delivery::default());
    }

    #[test]
    fn dark_and_shared_screens_stay_quiet_unless_asked() {
        let rule = AppNotificationRule::default();
        let quiet = NotificationsConfig::default();
        let all = NotificationsConfig { when_asleep: true, when_shared: true, ..quiet.clone() };
        let off = Screen { off: true, ..Screen::default() };
        let shared = Screen { shared: true, ..Screen::default() };
        assert_eq!(decide(&quiet, &rule, off), Delivery { lock_screen: true, ..Delivery::default() });
        assert_eq!(decide(&quiet, &rule, shared), Delivery::default());
        assert!(decide(&all, &rule, shared).banner);
        assert_eq!(decide(&all, &rule, off), Delivery { banner: true, sound: true, lock_screen: true, wake: true });
        // Lo que no se va a ver no enciende la pantalla.
        let hidden = AppNotificationRule { desktop: false, ..rule };
        assert!(!decide(&all, &hidden, off).wake);
        assert!(decide(&all, &hidden, Screen { locked: true, ..off }).wake);
    }
}
