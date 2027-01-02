use gtk4::prelude::*;
use gtk4::{Button, Image};
use malus_de_common::i18n::{t, tf};
use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use tracing::info;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerMode {
    Performance,
    Balanced,
    PowerSaver,
}

impl PowerMode {
    pub fn next(&self) -> Self {
        match self {
            PowerMode::Balanced => PowerMode::Performance,
            PowerMode::Performance => PowerMode::PowerSaver,
            PowerMode::PowerSaver => PowerMode::Balanced,
        }
    }

    pub fn icon_name(&self) -> &'static str {
        match self {
            PowerMode::Performance => "power-profile-performance-symbolic",
            PowerMode::Balanced => "power-profile-balanced-symbolic",
            PowerMode::PowerSaver => "power-profile-power-saver-symbolic",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            PowerMode::Performance => t("top_bar.power_performance"),
            PowerMode::Balanced => t("top_bar.power_balanced"),
            PowerMode::PowerSaver => t("top_bar.power_saver"),
        }
    }

    pub fn dbus_name(&self) -> &'static str {
        match self {
            PowerMode::Performance => "performance",
            PowerMode::Balanced => "balanced",
            PowerMode::PowerSaver => "power-saver",
        }
    }

    pub fn tuned_name(&self) -> &'static str {
        match self {
            PowerMode::Performance => "throughput-performance",
            PowerMode::Balanced => "balanced",
            PowerMode::PowerSaver => "powersave",
        }
    }
}

thread_local! {
    /// Botón de modo de rendimiento de cada barra de menús, con su estado.
    static POWER_BTNS: RefCell<Vec<(glib::WeakRef<Button>, Rc<Cell<PowerMode>>)>> =
        const { RefCell::new(Vec::new()) };
}

fn live_power_buttons() -> Vec<(Button, Rc<Cell<PowerMode>>)> {
    POWER_BTNS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(w, _)| w.upgrade().is_some());
        list.iter()
            .filter_map(|(w, st)| w.upgrade().map(|b| (b, st.clone())))
            .collect()
    })
}

pub fn refresh_power_profile_visibility() {
    let visible = malus_de_common::config::MenuBarConfig::load().power_profile;
    for (btn, _) in live_power_buttons() {
        btn.set_visible(visible);
    }
}

/// Muestra el mismo modo en los botones de todas las barras.
fn apply_mode_visual_all(mode: PowerMode) {
    for (btn, state) in live_power_buttons() {
        apply_mode_visual(&btn, &state, mode);
    }
}

fn apply_mode_visual(btn: &Button, state: &Cell<PowerMode>, mode: PowerMode) {
    state.set(mode);
    let icon = Image::from_icon_name(mode.icon_name());
    btn.set_child(Some(&icon));
    btn.set_tooltip_text(Some(&tf("top_bar.power_tooltip", &[("mode", mode.label())])));
}

const SERVICE: &str = "net.hadess.PowerProfiles";
const SERVICE_PATH: &str = "/net/hadess/PowerProfiles";

impl PowerMode {
    pub const ALL: [Self; 3] = [Self::Performance, Self::Balanced, Self::PowerSaver];

    fn from_dbus(name: &str) -> Self {
        Self::ALL.into_iter().find(|m| m.dbus_name() == name).unwrap_or(Self::Balanced)
    }
}

async fn service_property(connection: &zbus::Connection, name: &str) -> Option<zbus::zvariant::OwnedValue> {
    connection
        .call_method(
            Some(SERVICE),
            SERVICE_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(SERVICE, name),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()
}

/// Modo en uso, de `power-profiles-daemon` o, si no está, de `tuned`.
pub async fn current_mode() -> Option<PowerMode> {
    if let Ok(connection) = malus_de_common::dbus::system().await {
        let active = service_property(&connection, "ActiveProfile").await;
        if let Some(name) = active.and_then(|v| String::try_from(v).ok()) {
            return Some(PowerMode::from_dbus(&name));
        }
    }
    let (sender, receiver) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let mode = Command::new("tuned-adm").arg("active").output().ok().filter(|o| o.status.success());
        let _ = sender.send_blocking(mode.map(|out| {
            let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if text.contains("performance") {
                PowerMode::Performance
            } else if text.contains("powersave") {
                PowerMode::PowerSaver
            } else {
                PowerMode::Balanced
            }
        }));
    });
    receiver.recv().await.ok().flatten()
}

/// Modos que admite el equipo: no todos los procesadores tienen «Alto rendimiento».
pub async fn supported_modes() -> Vec<PowerMode> {
    type Profiles = Vec<std::collections::HashMap<String, zbus::zvariant::OwnedValue>>;
    let Ok(connection) = malus_de_common::dbus::system().await else {
        return PowerMode::ALL.to_vec();
    };
    let profiles = service_property(&connection, "Profiles").await.and_then(|v| Profiles::try_from(v).ok());
    let Some(profiles) = profiles else {
        return PowerMode::ALL.to_vec();
    };
    let names: Vec<String> = profiles
        .into_iter()
        .filter_map(|mut p| String::try_from(p.remove("Profile")?).ok())
        .collect();
    PowerMode::ALL.into_iter().filter(|m| names.iter().any(|n| n == m.dbus_name())).collect()
}

/// Cambia el modo y pone al día los botones de todas las barras.
pub async fn set_mode(mode: PowerMode) {
    info!("Cambiando el modo de rendimiento a {mode:?}");
    apply_mode_visual_all(mode);
    if let Ok(connection) = malus_de_common::dbus::system().await {
        let set = connection
            .call_method(
                Some(SERVICE),
                SERVICE_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &(SERVICE, "ActiveProfile", zbus::zvariant::Value::from(mode.dbus_name())),
            )
            .await;
        if set.is_ok() {
            return;
        }
    }
    std::thread::spawn(move || {
        let _ = Command::new("tuned-adm").args(["profile", mode.tuned_name()]).output();
    });
}

/// Lee el modo en uso, por si se cambió fuera de Malus DE, y lo muestra en las barras.
pub async fn sync_mode() -> Option<PowerMode> {
    let mode = current_mode().await?;
    apply_mode_visual_all(mode);
    Some(mode)
}

pub fn create_power_profile_widget() -> Button {
    let mode_state = Rc::new(Cell::new(PowerMode::Balanced));

    let btn = Button::builder()
        .css_classes(["power-profile-pill", "topbar-btn"])
        .has_frame(false)
        .build();
    btn.set_visible(malus_de_common::config::MenuBarConfig::load().power_profile);
    apply_mode_visual(&btn, &mode_state, PowerMode::Balanced);

    POWER_BTNS.with(|cell| {
        cell.borrow_mut().push((btn.downgrade(), mode_state.clone()));
    });

    btn.connect_clicked(move |_| {
        let next = mode_state.get().next();
        glib::MainContext::default().spawn_local(async move {
            set_mode(next).await;
            crate::ui::cc_controls::refresh();
        });
    });
    glib::MainContext::default().spawn_local(async {
        sync_mode().await;
    });
    btn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_match_the_names_of_the_service() {
        for mode in PowerMode::ALL {
            assert_eq!(PowerMode::from_dbus(mode.dbus_name()), mode);
        }
        assert_eq!(PowerMode::from_dbus("otro"), PowerMode::Balanced);
    }
}
