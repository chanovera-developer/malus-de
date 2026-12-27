//! Submenús de los controles de la galería: rendimiento, batería, temporizador, cronómetro, alarma y
//! la app que abre «Abrir app».

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Image, Label, Orientation, PolicyType, ScrolledWindow, Window};
use malus_de_common::apps::DesktopAppEntry;
use malus_de_common::config::{ControlCenterConfig, ControlWidgetKind};
use malus_de_common::i18n::t;
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::services::clock;
use crate::ui::cc_controls::{self, power_glyph, state};
use crate::ui::cc_dnd::wrap_scrolled_with_edge_fade;
use crate::ui::cc_panel::{list_box, note, row, section_label, separator, text_row, ListIcon, Panel};
use crate::ui::cc_subviews::{Action, Subview};
use crate::ui::power_profile::{supported_modes, PowerMode};

fn clear(container: &GtkBox) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn vbox() -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).build()
}

/// Los modos del procesador, con el que está en uso marcado.
pub fn power_modes(list: &GtkBox) -> Action {
    let list = list.clone();
    let supported: Rc<RefCell<Vec<PowerMode>>> = Rc::new(RefCell::new(PowerMode::ALL.to_vec()));
    let fill: Action = {
        let supported = supported.clone();
        Rc::new(move || {
            clear(&list);
            for &mode in supported.borrow().iter() {
                let on = mode == cc_controls::power_mode();
                let entry = row(ListIcon::Glyph(power_glyph(mode)), mode.label(), on);
                entry.button.connect_clicked(move |_| {
                    // La fila se rehace al cambiar de modo: después de su señal.
                    glib::idle_add_local_once(move || cc_controls::set_power_mode(mode));
                });
                list.append(&entry.button);
            }
        })
    };
    let shown = Cell::new(None);
    let update = fill.clone();
    cc_controls::watch(ControlWidgetKind::PowerProfile, move || {
        let mode = Some(cc_controls::power_mode());
        if shown.replace(mode) != mode {
            update();
        }
        true
    });
    Rc::new(move || {
        cc_controls::sync_power_mode();
        let (supported, fill) = (supported.clone(), fill.clone());
        glib::MainContext::default().spawn_local(async move {
            let modes = supported_modes().await;
            if *supported.borrow() != modes {
                *supported.borrow_mut() = modes;
                fill();
            }
        });
    })
}

pub fn power(popover: &Window) -> Subview {
    let mut panel = Panel::new(t("config_ui.widget_power_profile"));
    let list = list_box();
    panel.body.append(&separator());
    panel.body.append(&list);
    let refresh = power_modes(&list);
    panel.settings_footer(t("control_center.panel_battery_settings"), popover, "battery");
    Subview { panel, refresh }
}

pub fn battery(popover: &Window) -> Subview {
    let (mut panel, level) = Panel::new(t("config_ui.widget_battery")).with_subtitle();
    panel.body.append(&separator());
    let modes = list_box();
    modes.append(&section_label(t("control_center.panel_power_mode")));
    let list = vbox();
    modes.append(&list);
    panel.body.append(&modes);
    let refresh_modes = power_modes(&list);
    panel.settings_footer(t("control_center.panel_battery_settings"), popover, "battery");
    Subview {
        panel,
        refresh: Rc::new(move || {
            level.set_label(&state(ControlWidgetKind::Battery).detail.unwrap_or_default());
            refresh_modes();
        }),
    }
}

/// Cifras grandes de un reloj.
fn digits() -> Label {
    Label::builder().css_classes(["cct-digits"]).margin_top(2).margin_bottom(10).build()
}

/// Botones redondeados en fila, bajo las cifras.
fn action_row(buttons: &[&Button]) -> GtkBox {
    let line = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .homogeneous(true)
        .spacing(8)
        .margin_start(14)
        .margin_end(14)
        .margin_bottom(14)
        .build();
    for button in buttons {
        line.append(*button);
    }
    line
}

fn action(label: &str) -> Button {
    Button::builder()
        .css_classes(["cct-plain", "cct-action"])
        .has_frame(false)
        .focus_on_click(false)
        .height_request(30)
        .child(&Label::builder().label(label).css_classes(["cct-text"]).halign(Align::Center).build())
        .build()
}

fn set_action_label(button: &Button, text: &str) {
    if let Some(label) = button.child().and_downcast::<Label>() {
        label.set_label(text);
    }
}

pub fn timer() -> Subview {
    let panel = Panel::new(t("config_ui.widget_timer"));
    let time = digits();
    let running = vbox();
    let cancel = action(t("control_center.timer_cancel"));
    cancel.connect_clicked(|_| clock::stop_timer());
    running.append(&time);
    running.append(&action_row(&[&cancel]));
    let presets = list_box();
    for minutes in [1u64, 3, 5, 10, 15, 30, 60] {
        let label = if minutes == 60 {
            t("control_center.timer_one_hour").to_string()
        } else if minutes == 1 {
            t("control_center.timer_one_minute").to_string()
        } else {
            malus_de_common::i18n::tf(
                "control_center.timer_minutes",
                &[("count", &minutes.to_string())],
            )
        };
        let entry = text_row(&label);
        entry.connect_clicked(move |_| clock::start_timer(minutes * 60));
        presets.append(&entry);
    }
    panel.body.append(&separator());
    panel.body.append(&running);
    panel.body.append(&presets);
    let show = move || {
        let left = clock::timer_left();
        time.set_label(&clock::format_secs(left.unwrap_or_default()));
        running.set_visible(left.is_some());
        presets.set_visible(left.is_none());
    };
    let show = Rc::new(show);
    let update = show.clone();
    cc_controls::watch(ControlWidgetKind::Timer, move || {
        update();
        true
    });
    Subview { panel, refresh: show }
}

pub fn stopwatch() -> Subview {
    let panel = Panel::new(t("config_ui.widget_stopwatch"));
    let time = digits();
    let (toggle, reset) = (action(""), action(t("control_center.stopwatch_reset")));
    toggle.connect_clicked(|_| clock::toggle_stopwatch());
    reset.connect_clicked(|_| clock::reset_stopwatch());
    panel.body.append(&separator());
    panel.body.append(&time);
    panel.body.append(&action_row(&[&reset, &toggle]));
    let show = Rc::new(move || {
        let elapsed = clock::stopwatch_elapsed();
        time.set_label(&clock::format_secs(elapsed.as_secs()));
        reset.set_sensitive(!elapsed.is_zero());
        set_action_label(&toggle, t(if clock::stopwatch_running() {
            "control_center.stopwatch_stop"
        } else {
            "control_center.stopwatch_start"
        }));
    });
    let update = show.clone();
    cc_controls::watch(ControlWidgetKind::Stopwatch, move || {
        update();
        true
    });
    Subview { panel, refresh: show }
}

pub fn alarm() -> Subview {
    let switch = Switch::builder().build();
    let panel = Panel::new(t("config_ui.widget_alarm")).with_switch(&switch);
    let time = digits();
    panel.body.append(&separator());
    panel.body.append(&time);
    let change = |minutes: i32| {
        move |_: &Button| {
            let alarm = clock::alarm();
            let total = i32::from(alarm.hour) * 60 + i32::from(alarm.minute) + minutes;
            let total = total.rem_euclid(24 * 60);
            clock::set_alarm(clock::Alarm {
                enabled: true,
                hour: (total / 60) as u8,
                minute: (total % 60) as u8,
            });
        }
    };
    let steps = [("−1 h", -60), ("−5 min", -5), ("+5 min", 5), ("+1 h", 60)];
    let buttons = steps.map(|(label, minutes)| {
        let button = action(label);
        button.connect_clicked(change(minutes));
        button
    });
    panel.body.append(&action_row(&buttons.each_ref()));
    let syncing = Rc::new(Cell::new(false));
    {
        let syncing = syncing.clone();
        switch.connect_state_set(move |_, on| {
            if !syncing.get() {
                clock::set_alarm(clock::Alarm { enabled: on, ..clock::alarm() });
            }
            glib::Propagation::Proceed
        });
    }
    let show = Rc::new(move || {
        let alarm = clock::alarm();
        time.set_label(&alarm.label());
        syncing.set(true);
        switch.set_active(alarm.enabled);
        syncing.set(false);
    });
    let update = show.clone();
    cc_controls::watch(ControlWidgetKind::Alarm, move || {
        update();
        true
    });
    Subview { panel, refresh: show }
}

fn app_icon(name: &str) -> Image {
    let icon = Image::builder().pixel_size(24).build();
    match malus_de_common::apps::resolve_icon_file_path(name) {
        Some(path) => icon.set_from_file(Some(path)),
        None => icon.set_icon_name(Some("application-x-executable-symbolic")),
    }
    icon
}

/// Elige la app; el clic en la tarjeta la abre.
pub fn open_app(popover: &Window) -> Subview {
    let (panel, chosen) = Panel::new(t("config_ui.widget_open_app")).with_subtitle();
    let list = list_box();
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .max_content_height(360)
        .propagate_natural_height(true)
        .child(&list)
        .build();
    panel.body.append(&separator());
    panel.body.append(&wrap_scrolled_with_edge_fade(&scrolled, 22.0));
    let popover = popover.clone();
    let fill = move |apps: Vec<DesktopAppEntry>| {
        clear(&list);
        let current = ControlCenterConfig::load().open_app;
        chosen.set_label(
            &state(ControlWidgetKind::OpenApp)
                .detail
                .unwrap_or_else(|| t("control_center.open_app_choose").to_string()),
        );
        if apps.is_empty() {
            list.append(&note(t("control_center.open_app_none")));
        }
        for app in apps {
            let on = current.as_ref() == Some(&app.desktop_file);
            let entry = row(ListIcon::Named(""), &app.name, on);
            if let Some(circle) = entry.content.first_child() {
                entry.content.remove(&circle);
            }
            entry.content.prepend(&app_icon(&app.icon));
            if on {
                entry.trailing(&Image::builder().icon_name("object-select-symbolic").pixel_size(14).build());
            }
            let popover = popover.clone();
            entry.button.connect_clicked(move |_| {
                let mut cfg = ControlCenterConfig::load();
                cfg.open_app = Some(app.desktop_file.clone());
                if let Err(err) = cfg.save() {
                    tracing::error!("No se pudo guardar la app elegida: {err}");
                }
                popover.set_visible(false);
                cc_controls::run(ControlWidgetKind::OpenApp);
            });
            list.append(&entry.button);
        }
    };
    let fill = Rc::new(fill);
    Subview {
        panel,
        refresh: Rc::new(move || {
            // Recorrer los lanzadores lee cientos de archivos: fuera del hilo de la interfaz.
            let (sender, receiver) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let _ = sender.send_blocking(malus_de_common::apps::index_applications());
            });
            let fill = fill.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(apps) = receiver.recv().await {
                    fill(apps);
                }
            });
        }),
    }
}
