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

pub fn create_power_profile_widget() -> Button {
    let mode_state = Rc::new(Cell::new(PowerMode::Balanced));

    let btn = Button::builder()
        .css_classes(["power-profile-pill", "topbar-btn"])
        .tooltip_text(tf(
            "top_bar.power_tooltip",
            &[("mode", PowerMode::Balanced.label())],
        ))
        .has_frame(false)
        .build();
    btn.set_visible(malus_de_common::config::MenuBarConfig::load().power_profile);

    POWER_BTNS.with(|cell| {
        cell.borrow_mut().push((btn.downgrade(), mode_state.clone()));
    });

    let icon = Image::from_icon_name(PowerMode::Balanced.icon_name());
    btn.set_child(Some(&icon));

    let state_clone = mode_state.clone();

    btn.connect_clicked(move |_| {
        let next_mode = state_clone.get().next();
        apply_mode_visual_all(next_mode);
        info!("Cambiando Modo de Rendimiento a: {:?}", next_mode);

        let dbus_name = next_mode.dbus_name();
        let tuned_name = next_mode.tuned_name();
        glib::MainContext::default().spawn_local(async move {
            let mut applied_via_dbus = false;
            if let Ok(connection) = zbus::Connection::system().await {
                if connection
                    .call_method(
                        Some("net.hadess.PowerProfiles"),
                        "/net/hadess/PowerProfiles",
                        Some("org.freedesktop.DBus.Properties"),
                        "Set",
                        &(
                            "net.hadess.PowerProfiles",
                            "ActiveProfile",
                            zbus::zvariant::Value::from(dbus_name),
                        ),
                    )
                    .await
                    .is_ok()
                {
                    applied_via_dbus = true;
                }
            }
            if !applied_via_dbus {
                std::thread::spawn(move || {
                    let _ = Command::new("tuned-adm").args(["profile", tuned_name]).output();
                });
            }
        });
    });

    let btn_init = btn.clone();
    let state_init = mode_state;
    glib::MainContext::default().spawn_local(async move {
        let mut detected: Option<PowerMode> = None;
        if let Ok(connection) = zbus::Connection::system().await {
            if let Ok(reply) = connection
                .call_method(
                    Some("net.hadess.PowerProfiles"),
                    "/net/hadess/PowerProfiles",
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("net.hadess.PowerProfiles", "ActiveProfile"),
                )
                .await
            {
                if let Ok(val) = reply.body().deserialize::<zbus::zvariant::OwnedValue>() {
                    if let Ok(profile_str) = val.try_into() as Result<String, _> {
                        detected = Some(match profile_str.as_str() {
                            "performance" => PowerMode::Performance,
                            "power-saver" => PowerMode::PowerSaver,
                            _ => PowerMode::Balanced,
                        });
                    }
                }
            }
        }
        if detected.is_none() {
            if let Ok(out) = Command::new("tuned-adm").arg("active").output() {
                if out.status.success() {
                    let txt = String::from_utf8_lossy(&out.stdout).to_lowercase();
                    detected = Some(if txt.contains("performance") {
                        PowerMode::Performance
                    } else if txt.contains("powersave") {
                        PowerMode::PowerSaver
                    } else {
                        PowerMode::Balanced
                    });
                }
            }
        }
        if let Some(mode) = detected {
            apply_mode_visual(&btn_init, &state_init, mode);
        }
    });

    btn
}
