//! Accesorios con cable (Ajustes > Privacidad y seguridad). USBGuard bloquea los que no conoce y aquí
//! se pregunta, o se permiten según lo elegido. Sin USBGuard en marcha no hay nada que hacer.

use gio::prelude::*;
use gtk4::prelude::GtkWindowExt;
use malus_de_common::config::{AccessoryPolicy, PrivacyConfig};
use malus_de_common::i18n::{t, tf};
use malus_de_dialogs::alert::{self, Alert};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use tracing::{info, warn};

const NAME: &str = "org.usbguard1";
const PATH: &str = "/org/usbguard1/Devices";
const INTERFACE: &str = "org.usbguard.Devices1";

/// Lo que USBGuard ha hecho con un dispositivo (`Rule::Target`).
const ALLOWED: u32 = 0;
const BLOCKED: u32 = 1;
/// `DeviceManager::EventType`.
const INSERTED: u32 = 1;
const REMOVED: u32 = 3;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Device {
    id: u32,
    name: String,
    /// Clase, subclase y protocolo de cada función, en hexadecimal: `03:01:01`.
    interfaces: Vec<String>,
    /// Soldado al equipo: la cámara o el lector de huellas, que vuelven a aparecer tras suspender.
    built_in: bool,
}

/// Lo que va detrás de `key` en una regla: una cadena o una lista entre llaves.
fn attribute(rule: &str, key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = rule.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut text = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => text.extend(chars.next()),
                    c => text.push(c),
                }
            }
            words.push((true, text));
        } else {
            let mut word = String::new();
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                word.push(c);
            }
            words.push((false, word));
        }
    }
    let Some(at) = words.iter().position(|(quoted, word)| !quoted && word == key) else { return Vec::new() };
    let mut rest = words[at + 1..].iter();
    match rest.next() {
        Some((false, brace)) if brace == "{" => {
            rest.take_while(|(quoted, word)| *quoted || word != "}").map(|(_, word)| word.clone()).collect()
        }
        Some((_, value)) => vec![value.clone()],
        None => Vec::new(),
    }
}

impl Device {
    fn parse(id: u32, rule: &str) -> Self {
        let first = |key| attribute(rule, key).into_iter().next().unwrap_or_default();
        let name = first("name");
        Self {
            id,
            // El nombre lo pone el dispositivo: puede venir vacío, con saltos de línea o larguísimo.
            name: match name.split_whitespace().collect::<Vec<_>>().join(" ") {
                name if name.is_empty() => tf("usb_guard.unnamed", &[("id", &first("id"))]),
                name => name.chars().take(60).collect(),
            },
            interfaces: attribute(rule, "with-interface"),
            built_in: first("with-connect-type") == "hardwired",
        }
    }

    fn has(&self, class: &str) -> bool {
        self.interfaces.iter().any(|i| i.starts_with(class))
    }

    /// Teclados, ratones y mandos: con ellos se contesta a la pregunta.
    fn only_input(&self) -> bool {
        !self.interfaces.is_empty() && self.interfaces.iter().all(|i| i.starts_with("03:"))
    }

    fn body(&self) -> &'static str {
        if self.interfaces.iter().any(|i| i.starts_with("03:") && i.ends_with(":01")) {
            t("usb_guard.body_keyboard")
        } else if self.has("08:") {
            t("usb_guard.body_storage")
        } else if self.has("02:") || self.has("e0:") {
            t("usb_guard.body_network")
        } else {
            t("usb_guard.body")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Leave,
    Allow,
    /// Preguntar, bloqueándolo antes si estaba permitido.
    Ask { block: bool },
    /// Se decide al desbloquear la sesión.
    Wait { block: bool },
}

fn decide(policy: AccessoryPolicy, locked: bool, event: u32, target: u32, device: &Device) -> Action {
    let ask = |block| if locked { Action::Wait { block } } else { Action::Ask { block } };
    match (target, policy) {
        // «Preguntar siempre» vale también para los conocidos, menos los del propio equipo y los que
        // sirven para contestar.
        (ALLOWED, AccessoryPolicy::AskAlways)
            if event == INSERTED && !device.built_in && !device.only_input() && !device.has("09:") =>
        {
            ask(true)
        }
        (BLOCKED, AccessoryPolicy::Always) => Action::Allow,
        (BLOCKED, AccessoryPolicy::WhenUnlocked) if !locked => Action::Allow,
        (BLOCKED, _) => ask(false),
        _ => Action::Leave,
    }
}

fn policy() -> AccessoryPolicy {
    let config = PrivacyConfig::load();
    if config.lockdown_mode { AccessoryPolicy::AskAlways } else { config.accessories }
}

#[derive(Default)]
struct Guard {
    bus: Option<gio::DBusConnection>,
    signal: Option<gio::SignalSubscriptionId>,
    locked: bool,
    waiting: VecDeque<Device>,
    asking: Option<(u32, gtk4::ApplicationWindow)>,
}

thread_local! {
    static GUARD: Rc<RefCell<Guard>> = Rc::default();
}

fn guard() -> Rc<RefCell<Guard>> {
    GUARD.with(Clone::clone)
}

/// Espera a USBGuard, que puede instalarse con la sesión abierta.
pub fn start() {
    let watch = gio::bus_watch_name(
        gio::BusType::System,
        NAME,
        gio::BusNameWatcherFlags::NONE,
        |bus, _, _| connected(bus),
        |_, _| {
            let guard = guard();
            let open = {
                let mut guard = guard.borrow_mut();
                guard.bus = None;
                guard.signal = None;
                guard.waiting.clear();
                guard.asking.take()
            };
            if let Some((_, window)) = open {
                window.close();
            }
        },
    );
    // Vive lo que la barra.
    std::mem::forget(watch);
}

fn connected(bus: gio::DBusConnection) {
    #[allow(deprecated)]
    let signal = bus.signal_subscribe(
        Some(NAME),
        Some(INTERFACE),
        Some("DevicePresenceChanged"),
        Some(PATH),
        None,
        gio::DBusSignalFlags::NONE,
        |_, _, _, _, _, parameters| {
            type Args = (u32, u32, u32, String, std::collections::HashMap<String, String>);
            if let Some((id, event, target, rule, _)) = parameters.get::<Args>() {
                presence(id, event, target, &rule);
            }
        },
    );
    {
        let guard = guard();
        let mut guard = guard.borrow_mut();
        guard.bus = Some(bus.clone());
        guard.signal = Some(signal);
    }
    // Los que ya estaban bloqueados al entrar.
    glib::MainContext::default().spawn_local(async move {
        let query = ("block",).to_variant();
        let listed = bus
            .call_future(Some(NAME), PATH, INTERFACE, "listDevices", Some(&query), None, gio::DBusCallFlags::NONE, 10_000)
            .await;
        match listed.map(|reply| reply.get::<(Vec<(u32, String)>,)>()) {
            Ok(Some((devices,))) => devices.iter().for_each(|(id, rule)| presence(*id, 0, BLOCKED, rule)),
            Ok(None) => warn!("USBGuard contesta algo que no se entiende"),
            Err(err) => warn!("USBGuard no dice qué accesorios hay: {err}"),
        }
    });
}

fn presence(id: u32, event: u32, target: u32, rule: &str) {
    let guard = guard();
    if event == REMOVED {
        let open = {
            let mut guard = guard.borrow_mut();
            guard.waiting.retain(|device| device.id != id);
            guard.asking.take_if(|(asked, _)| *asked == id)
        };
        if let Some((_, window)) = open {
            window.close();
        }
        return;
    }
    let device = Device::parse(id, rule);
    let action = decide(policy(), guard.borrow().locked, event, target, &device);
    info!("Accesorio USB «{}» conectado: {action:?}", device.name);
    match action {
        Action::Leave => {}
        Action::Allow => apply(id, ALLOWED, false),
        Action::Ask { block } | Action::Wait { block } => {
            if block {
                apply(id, BLOCKED, false);
            }
            {
                let mut guard = guard.borrow_mut();
                let known = guard.waiting.iter().any(|d| d.id == id) || guard.asking.as_ref().is_some_and(|(a, _)| *a == id);
                if !known {
                    guard.waiting.push_back(device);
                }
            }
            ask_next();
        }
    }
}

pub fn set_locked(locked: bool) {
    guard().borrow_mut().locked = locked;
    if !locked {
        // La cámara y el teclado del equipo tardan un momento en volver; el escritorio, también.
        glib::timeout_add_local_once(std::time::Duration::from_millis(600), ask_next);
    }
}

fn ask_next() {
    let guard = guard();
    let device = {
        let mut guard = guard.borrow_mut();
        if guard.locked || guard.asking.is_some() || guard.bus.is_none() {
            return;
        }
        guard.waiting.pop_front()
    };
    let Some(device) = device else { return };
    // Pudo cambiar mientras esperaba.
    if decide(policy(), false, 0, BLOCKED, &device) == Action::Allow {
        apply(device.id, ALLOWED, false);
        return ask_next();
    }
    let Some(app) = gio::Application::default().and_then(|app| app.downcast::<gtk4::Application>().ok()) else { return };
    let heading = tf("usb_guard.heading", &[("name", &device.name)]);
    let alert = Alert {
        title: t("dialogs.alert_title"),
        icon: "drive-removable-media",
        heading: &heading,
        body: device.body(),
        confirm: t("usb_guard.allow"),
        cancel: Some(t("usb_guard.deny")),
    };
    let id = device.id;
    let window = alert::build(&app, alert, move |allow| {
        if allow {
            // Solo se recuerda si se pidió no volver a preguntar por él.
            apply(id, ALLOWED, policy() == AccessoryPolicy::AskNew);
        }
        self::guard().borrow_mut().asking.take_if(|(asked, _)| *asked == id);
        glib::idle_add_local_once(ask_next);
    });
    guard.borrow_mut().asking = Some((id, window.clone()));
    window.present();
}

fn apply(id: u32, target: u32, permanent: bool) {
    let Some(bus) = guard().borrow().bus.clone() else { return };
    glib::MainContext::default().spawn_local(async move {
        let arguments = (id, target, permanent).to_variant();
        // Sin nuestra regla de polkit pide la contraseña.
        let flags = gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION;
        let done = bus.call_future(Some(NAME), PATH, INTERFACE, "applyDevicePolicy", Some(&arguments), None, flags, 60_000).await;
        if let Err(err) = done {
            warn!("USBGuard no cambia el permiso de un accesorio: {err}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const STICK: &str = r#"block id 0781:5581 serial "4C53" name "Ultra \"Fit\"" hash "a=" parent-hash "b=" via-port "1-2" with-interface 08:06:50 with-connect-type "hotplug""#;
    const HEADSET: &str = r#"allow id 1:2 serial "" name "" with-interface { 01:01:00 03:00:00 } with-connect-type "hotplug""#;

    #[test]
    fn rules_are_read() {
        let stick = Device::parse(7, STICK);
        assert_eq!((stick.id, stick.name.as_str(), stick.built_in), (7, "Ultra \"Fit\"", false));
        assert_eq!(stick.interfaces, ["08:06:50"]);
        let headset = Device::parse(1, HEADSET);
        assert_eq!(headset.interfaces, ["01:01:00", "03:00:00"]);
        assert!(headset.name.contains("1:2") && !headset.only_input());
        // Un nombre no puede colar otro atributo.
        let liar = Device::parse(2, r#"block id 1:1 name "with-interface 03:01:01" with-interface 08:06:50"#);
        assert_eq!(liar.interfaces, ["08:06:50"]);
    }

    #[test]
    fn what_is_done_depends_on_the_choice() {
        use AccessoryPolicy::*;
        let stick = Device::parse(7, STICK);
        let new = |policy, locked| decide(policy, locked, INSERTED, BLOCKED, &stick);
        assert_eq!(new(AskNew, false), Action::Ask { block: false });
        assert_eq!(new(AskNew, true), Action::Wait { block: false });
        assert_eq!(new(WhenUnlocked, false), Action::Allow);
        assert_eq!(new(WhenUnlocked, true), Action::Wait { block: false });
        assert_eq!(new(Always, true), Action::Allow);

        let known = |policy, device: &Device| decide(policy, false, INSERTED, ALLOWED, device);
        assert_eq!(known(AskNew, &stick), Action::Leave);
        assert_eq!(known(AskAlways, &stick), Action::Ask { block: true });
        let built_in = Device { built_in: true, ..stick.clone() };
        assert_eq!(known(AskAlways, &built_in), Action::Leave);
        let keyboard = Device::parse(3, r#"allow id 1:1 name "Teclado" with-interface 03:01:01"#);
        assert_eq!(known(AskAlways, &keyboard), Action::Leave);
        // Lo que ya estaba permitido al arrancar no se corta.
        assert_eq!(decide(AskAlways, false, 0, ALLOWED, &stick), Action::Leave);
    }
}
