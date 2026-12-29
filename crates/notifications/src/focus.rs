//! Qué avisos deja pasar el Enfoque, y lo que pueden saber de él las apps.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use malus_de_common::focus::{FocusConfig, Incoming, REPEATED_CALL};
use zbus::names::BusName;

/// Cuántas personas se recuerdan para proponerlas en Ajustes. No se guardan en el disco.
const RECENT: usize = 12;

/// Lo que hay que recordar de un aviso a otro.
#[derive(Default)]
pub struct Gate {
    /// Cuándo llamó cada persona por última vez.
    calls: HashMap<String, Instant>,
    /// Las apps que han pedido que no se moleste, con su conexión.
    holds: HashMap<u32, String>,
    last_hold: u32,
    /// Con la que se pregunta si siguen ahí.
    connection: Option<zbus::Connection>,
    pub recent: Recent,
}

impl Gate {
    /// Si hay que callar el aviso y, si se calla, si tampoco cuenta en el Dock.
    pub fn silences(&mut self, notice: Incoming, held: bool) -> (bool, bool) {
        let repeated_call = notice.is_call() && self.has_called(notice.summary, Instant::now());
        self.recent.note(&notice);
        let notice = Incoming { repeated_call, ..notice };
        match FocusConfig::load().active_mode_now() {
            Some(mode) if !mode.lets_through(&notice) => (true, mode.silence_badges),
            // Una app que presenta puede callar a las demás, pero no un aviso crítico.
            _ => (held && notice.urgency < 2, false),
        }
    }

    /// Apunta una llamada y dice si ya había otra de la misma persona hace poco.
    fn has_called(&mut self, who: &str, now: Instant) -> bool {
        let recent = |at: &Instant| now.duration_since(*at) < Duration::from_secs(REPEATED_CALL);
        self.calls.retain(|_, at| recent(at));
        self.calls.insert(who.to_string(), now).is_some()
    }

    pub fn hold(&mut self, owner: String, connection: Option<&zbus::Connection>) -> u32 {
        self.connection = connection.cloned();
        self.last_hold = self.last_hold.wrapping_add(1).max(1);
        self.holds.insert(self.last_hold, owner);
        self.last_hold
    }

    /// Solo quien lo pidió puede dejar de pedirlo.
    pub fn release(&mut self, id: u32, owner: &str) {
        if self.holds.get(&id).is_some_and(|known| known == owner) {
            self.holds.remove(&id);
        }
    }

    /// Si alguna app sigue pidiendo que no se moleste. Las que ya no están no cuentan.
    pub async fn is_held(&self) -> bool {
        let Some(connection) = self.connection.as_ref().filter(|_| !self.holds.is_empty()) else { return false };
        let Ok(bus) = zbus::fdo::DBusProxy::new(connection).await else { return true };
        for owner in self.holds.values() {
            let Ok(name) = BusName::try_from(owner.as_str()) else { continue };
            if !matches!(bus.name_has_owner(name).await, Ok(false)) {
                return true;
            }
        }
        false
    }
}

/// Las personas que han escrito hace poco, primero la última.
#[derive(Clone, Default)]
pub struct Recent(Arc<Mutex<VecDeque<String>>>);

impl Recent {
    fn note(&self, notice: &Incoming) {
        let name = notice.summary.trim();
        // Los avisos del teléfono llevan delante la app: «WhatsApp (Teléfono) — Ana».
        let name = name.rsplit(" — ").next().unwrap_or(name);
        if name.is_empty() || name.chars().count() > 40 || !(notice.is_call() || notice.is_message()) {
            return;
        }
        let Ok(mut known) = self.0.lock() else { return };
        known.retain(|other| other != name);
        known.push_front(name.to_string());
        known.truncate(RECENT);
    }
}

/// Lo que Ajustes pregunta para proponer personas.
pub struct People(pub Recent);

#[zbus::interface(name = "dev.malus.Notifications.People")]
impl People {
    async fn recent(&self) -> Vec<String> {
        self.0 .0.lock().map(|known| known.iter().cloned().collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_call_soon_after_counts_as_repeated() {
        let mut gate = Gate::default();
        let start = Instant::now();
        assert!(!gate.has_called("Ana", start));
        assert!(!gate.has_called("Marta", start));
        assert!(gate.has_called("Ana", start + Duration::from_secs(60)));
        assert!(!gate.has_called("Ana", start + Duration::from_secs(60 + REPEATED_CALL)));
    }

    #[test]
    fn only_who_asked_for_silence_can_give_it_up() {
        let mut gate = Gate::default();
        let (first, second) = (gate.hold(":1.5".into(), None), gate.hold(":1.6".into(), None));
        assert_ne!(first, second);
        gate.release(first, ":1.6");
        assert_eq!(gate.holds.len(), 2);
        gate.release(first, ":1.5");
        assert_eq!(gate.holds.len(), 1);
    }

    #[test]
    fn people_who_wrote_are_remembered_once() {
        let recent = Recent::default();
        let from = |summary| Incoming { category: Some("im.received"), summary, ..Incoming::default() };
        for name in ["Ana", "WhatsApp (Teléfono) — Marta", "Ana", ""] {
            recent.note(&from(name));
        }
        recent.note(&Incoming { summary: "Descarga terminada", ..Incoming::default() });
        assert_eq!(*recent.0.lock().unwrap(), ["Ana", "Marta"]);
    }
}
