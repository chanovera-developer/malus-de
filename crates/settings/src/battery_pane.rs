use malus_de_ui::{button, popover, segmented, surface};
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, ApplicationWindow, Box as GtkBox, DrawingArea, Label,
    Orientation, PolicyType, Popover, Scale, ScrolledWindow,
};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::switch::MacSwitch as Switch;
use malus_de_common::battery::settings::{BatterySettingsConfig, LowPowerSchedule, WakeForNetworkPolicy};
use std::cell::{Cell, RefCell};
use std::fs;
use malus_de_common::battery::{self, charging, impact, history::{self, Sample as BatteryHistorySample}};
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

use crate::wifi_pane::{detail_kv_row, WIFI_CARD_SQUIRCLE_RADIUS};

#[derive(Debug, Clone)]
pub struct HourlySlot {
    pub level_pct: Option<u8>,
    pub charging: bool,
}

#[derive(Debug, Clone)]
pub struct DailySlot {
    pub weekday_letter: String,
    pub date_caption: Option<String>,
    pub used_pct: Option<u32>,
    pub screen_on_hours: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct BatteryHardwareSnapshot {
    pub has_battery: bool,
    pub sysfs_path: Option<String>,
    pub level_pct: u8,
    pub status: String,
    pub ac_online: bool,
    pub condition_label: String,
    pub max_capacity_pct: u8,
    pub cycle_count: Option<u32>,
    pub design_wh: Option<f64>,
    pub full_wh: Option<f64>,
    pub manufacturer: String,
    pub model_name: String,
    pub charge_limit_writable: bool,
    pub smart_supported: bool,
    pub smart_hold: bool,
    pub app_usage: Option<impact::Log>,
    pub sysfs_charge_limit: Option<u8>,
    pub samples: Vec<BatteryHistorySample>,
}

/// Callback para actualizar la línea de subtítulo ("Nivel de batería: N%") en la cabecera de Ajustes.
pub type BatteryHeaderCallback = Rc<dyn Fn(&str, &str)>;

/// Crea el panel de Configuración de Batería basado en `assets/screenshots/Bateria00.png`..`Bateria05.png`.
pub fn create_battery_pane(
    parent_window: &ApplicationWindow,
    on_header_update: BatteryHeaderCallback,
) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let cfg = Rc::new(RefCell::new(BatterySettingsConfig::load()));
    let latest_snap = Rc::new(RefCell::new(BatteryHardwareSnapshot::default()));
    let reload_lock = Rc::new(Cell::new(false));
    let active_tab = Rc::new(Cell::new(0u8)); // 0 = Últimas 24 horas, 1 = Últimos 10 días

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let status_banner = Label::builder()
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    pane.append(&status_banner);

    // =========================================================================
    // Tarjeta 1: "Ahorrar batería" + selector transparente estilo macOS (Bateria01)
    // =========================================================================
    let low_power_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let low_power_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    low_power_row.append(
        &Label::builder()
            .label(t("settings_battery.low_power_mode"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );

    let low_power_options = [
        LowPowerSchedule::Never.label(),
        LowPowerSchedule::Always.label(),
        LowPowerSchedule::BatteryOnly.label(),
        LowPowerSchedule::PowerAdapterOnly.label(),
        LowPowerSchedule::LowBattery.label(),
    ];
    let initial_lp_idx = cfg.borrow().low_power.to_index();
    let trigger_reload: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let (lp_btn, lp_sync_fn) = crate::select_row::compact(&low_power_options, initial_lp_idx, {
        let cfg_c = cfg.clone();
        move |idx| {
            let mut cfg = cfg_c.borrow_mut();
            cfg.low_power = LowPowerSchedule::from_index(idx);
            cfg.save();
        }
    });
    low_power_row.append(&lp_btn);
    low_power_card.append(&low_power_row);
    low_power_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    let (alert_row, alert_switch) = build_option_switch(
        t("settings_battery.alerts"), Some(t("settings_battery.alert_levels")),
        cfg.borrow().low_battery_alerts,
    );
    let alert_cfg = cfg.clone();
    alert_switch.connect_state_set(move |_, on| {
        let mut config = alert_cfg.borrow_mut();
        config.low_battery_alerts = on;
        config.save();
        glib::Propagation::Proceed
    });
    low_power_card.append(&alert_row);
    pane.append(&surface::section_card(
        &low_power_card,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // =========================================================================
    // Tarjeta 2: "Condición de la batería" + "Recarga" (Bateria00 / 02 / 03)
    // =========================================================================
    let info_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let cond_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    cond_row.append(
        &Label::builder()
            .label(t("settings_battery.battery_health"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let cond_status_lbl = Label::builder()
        .label(t("settings_battery.condition_normal"))
        .css_classes(["card-section-sub"])
        .valign(Align::Center)
        .build();
    let cond_info_btn = button::info(t("settings_battery.battery_health_tooltip"));
    cond_row.append(&cond_status_lbl);
    cond_row.append(&cond_info_btn);
    info_card.append(&cond_row);

    info_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let charge_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    charge_row.append(
        &Label::builder()
            .label(t("settings_battery.charging"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let charge_info_btn = button::info(t("settings_battery.charging_tooltip"));
    let charge_state = Label::builder().css_classes(["card-section-sub"]).xalign(1.0).build();
    charge_row.append(&charge_state);
    charge_row.append(&charge_info_btn);
    info_card.append(&charge_row);

    pane.append(&surface::section_card(&info_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // =========================================================================
    // Selector segmentado [Últimas 24 horas | Últimos 10 días] + Tarjeta de Gráficas
    // =========================================================================
    let chart_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .css_classes(["bat-chart-card"])
        .build();

    let last_charge_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .margin_top(2)
        .build();
    let last_charge_title = Label::builder()
        .label(t("settings_battery.last_charge_title"))
        .css_classes(["wifi-row-title"])
        .xalign(0.0)
        .build();
    let last_charge_sub = Label::builder()
        .label(t("settings_battery.last_charge_collecting"))
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .build();
    last_charge_box.append(&last_charge_title);
    last_charge_box.append(&last_charge_sub);
    chart_card.append(&last_charge_box);

    let level_chart_title = Label::builder()
        .label(t("settings_battery.chart_battery_level"))
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .margin_top(2)
        .build();
    chart_card.append(&level_chart_title);

    let level_canvas = DrawingArea::new();
    level_canvas.set_content_height(132);
    level_canvas.set_hexpand(true);
    chart_card.append(&level_canvas);

    let screen_chart_title = Label::builder()
        .label(t("settings_battery.chart_screen_on"))
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .margin_top(4)
        .build();
    chart_card.append(&screen_chart_title);

    let screen_canvas = DrawingArea::new();
    screen_canvas.set_content_height(132);
    screen_canvas.set_hexpand(true);
    chart_card.append(&screen_canvas);

    chart_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    chart_card.append(&Label::builder().label(t("settings_battery.apps_title"))
        .css_classes(["card-section-title"]).xalign(0.0).build());
    let app_rows = GtkBox::new(Orientation::Vertical, 8);
    chart_card.append(&app_rows);
    chart_card.append(&Label::builder().label(t("settings_battery.apps_description"))
        .css_classes(["card-section-sub"]).wrap(true).xalign(0.0).build());

    pane.append(&surface::section_card(&chart_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // =========================================================================
    // Pie inferior: [Opciones...] [?] (Bateria00 / Bateria05)
    // =========================================================================
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(2)
        .build();

    let (options_wrap, options_btn) = button::pill(t("settings_battery.options_btn"), surface::Pill::Soft);
    footer.append(&options_wrap);

    let (help_wrap, help_btn) = button::help(t("settings_battery.help_tooltip"));
    help_btn.set_popover(Some(&build_battery_help_popover()));
    footer.append(&help_wrap);
    pane.append(&footer);

    scrolled.set_child(Some(&pane));

    // =========================================================================
    // Dibujo Cairo de gráficas (Últimas 24 horas y Últimos 10 días)
    // =========================================================================
    {
        let tab_c = active_tab.clone();
        let snap_c = latest_snap.clone();
        level_canvas.set_draw_func(move |_, cr, w, h| {
            let snap = snap_c.borrow();
            if tab_c.get() == 0 {
                draw_battery_level_24h(cr, w as f64, h as f64, &snap.samples);
            } else {
                draw_energy_usage_10d(cr, w as f64, h as f64, &snap.samples);
            }
        });
    }
    {
        let tab_c = active_tab.clone();
        let snap_c = latest_snap.clone();
        screen_canvas.set_draw_func(move |_, cr, w, h| {
            let snap = snap_c.borrow();
            if tab_c.get() == 0 {
                draw_screen_on_24h(cr, w as f64, h as f64, &snap.samples);
            } else {
                draw_screen_on_10d(cr, w as f64, h as f64, &snap.samples);
            }
        });
    }

    // Cambio de pestañas [Últimas 24 horas | Últimos 10 días]
    let tabs = {
        let tab = active_tab.clone();
        let title = level_chart_title.clone();
        let apps = app_rows.clone();
        let snapshot = latest_snap.clone();
        let (level, screen) = (level_canvas.clone(), screen_canvas.clone());
        segmented::new(
            &[t("settings_battery.tab_last_24h"), t("settings_battery.tab_last_10d")],
            0,
            move |index| {
                tab.set(index as u8);
                show_app_usage(&apps, &snapshot.borrow(), index == 0);
                title.set_label(if index == 0 {
                    t("settings_battery.chart_battery_level")
                } else {
                    t("settings_battery.chart_energy_usage")
                });
                level.queue_draw();
                screen.queue_draw();
            },
        )
    };
    chart_card.prepend(&tabs);

    // =========================================================================
    // Recarga asíncrona de estado de hardware y muestras
    // =========================================================================
    let run_reload: Rc<dyn Fn()> = {
        let lock_c = reload_lock.clone();
        let snap_c = latest_snap.clone();
        let cfg_c = cfg.clone();
        let lp_sync = lp_sync_fn.clone();
        let cond_lbl = cond_status_lbl.clone();
        let lc_title = last_charge_title.clone();
        let lc_sub = last_charge_sub.clone();
        let lvl_draw = level_canvas.clone();
        let scr_draw = screen_canvas.clone();
        let hdr_cb = on_header_update.clone();

        Rc::new(move || {
            if lock_c.replace(true) {
                return;
            }
            let (tx, rx) = async_channel::bounded::<BatteryHardwareSnapshot>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(collect_battery_snapshot());
            });

            let lock_d = lock_c.clone();
            let snap_d = snap_c.clone();
            let cfg_d = cfg_c.clone();
            let lp_d = lp_sync.clone();
            let cond_d = cond_lbl.clone();
            let lct_d = lc_title.clone();
            let lcs_d = lc_sub.clone();
            let lvl_d = lvl_draw.clone();
            let scr_d = scr_draw.clone();
            let hdr_d = hdr_cb.clone();
            let apps = app_rows.clone();
            let tab = active_tab.clone();
            let charge = charge_state.clone();

            glib::spawn_future_local(async move {
                if let Ok(snap) = rx.recv().await {
                    show_app_usage(&apps, &snap, tab.get() == 0);
                    let config = cfg_d.borrow();
                    let caption = if !snap.smart_supported || !config.optimized_charging
                        || config.charge_limit_pct < 100
                        || (!snap.smart_hold && snap.sysfs_charge_limit.is_some_and(|lim| lim < 100)) {
                        snap.sysfs_charge_limit.map(|value| format!("{value}%")).unwrap_or_default()
                    } else if snap.smart_hold {
                        t("settings_battery.paused").to_string()
                    } else {
                        charging::routine(&snap.samples)
                            .map(charging::Status::Scheduled)
                            .unwrap_or(charging::Status::Learning).text()
                    };
                    drop(config);
                    charge.set_label(&caption);
                    *snap_d.borrow_mut() = snap.clone();

                    cond_d.set_label(&snap.condition_label);
                    lp_d(cfg_d.borrow().low_power.to_index());

                    let (hdr_icon, hdr_text) = format_battery_header_status(&snap);
                    hdr_d(&hdr_icon, &hdr_text);

                    let (charge_t, charge_s) = format_last_charge_summary(&snap.samples, &snap);
                    lct_d.set_label(&charge_t);
                    lcs_d.set_label(&charge_s);

                    lvl_d.queue_draw();
                    scr_d.queue_draw();
                }
                lock_d.set(false);
            });
        })
    };
    *trigger_reload.borrow_mut() = Some(run_reload.clone());

    // Acciones modales (Bateria02, Bateria03, Bateria05)
    {
        let win_c = parent_window.clone();
        let snap_c = latest_snap.clone();
        cond_info_btn.connect_clicked(move |_| {
            show_battery_condition_dialog(&win_c, &snap_c.borrow());
        });
    }
    {
        let win_c = parent_window.clone();
        let cfg_c = cfg.clone();
        let snap_c = latest_snap.clone();
        let ban_c = status_banner.clone();
        let rel_c = run_reload.clone();
        charge_info_btn.connect_clicked(move |_| {
            show_battery_charging_dialog(&win_c, &cfg_c, &snap_c.borrow(), &ban_c, &rel_c);
        });
    }
    {
        let win_c = parent_window.clone();
        let cfg_c = cfg.clone();
        options_btn.connect_clicked(move |_| {
            show_battery_options_dialog(&win_c, &cfg_c);
        });
    }

    // Refresco periódico discreto cada 30s únicamente mientras la vista siga mapeada
    {
        let timer_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let slot_map = timer_source.clone();
        let rel_t = run_reload.clone();
        pane.connect_map(move |p| {
            if slot_map.borrow().is_some() {
                return;
            }
            let p_weak = p.downgrade();
            let rel_cb = rel_t.clone();
            let slot_clear = slot_map.clone();
            let id = glib::timeout_add_local(std::time::Duration::from_secs(30), move || {
                let Some(w) = p_weak.upgrade() else {
                    let _ = slot_clear.borrow_mut().take();
                    return glib::ControlFlow::Break;
                };
                if w.is_mapped() {
                    rel_cb();
                    glib::ControlFlow::Continue
                } else {
                    let _ = slot_clear.borrow_mut().take();
                    glib::ControlFlow::Break
                }
            });
            *slot_map.borrow_mut() = Some(id);
        });
        pane.connect_unmap(move |_| {
            if let Some(id) = timer_source.borrow_mut().take() {
                id.remove();
            }
        });
    }

    run_reload();
    (scrolled, run_reload)
}

fn show_app_usage(rows: &GtkBox, snap: &BatteryHardwareSnapshot, last_day: bool) {
    while let Some(child) = rows.first_child() { rows.remove(&child); }
    let now = now_unix_secs();
    let start = if last_day {
        now - 23 * 3600
    } else {
        glib::DateTime::from_unix_local(now).and_then(|dt| {
            let (year, month, day) = dt.ymd();
            glib::DateTime::from_local(year, month, day, 0, 0, 0.0)?.add_days(-9)
        }).map(|dt| dt.to_unix()).unwrap_or(now - 9 * 86400)
    };
    let ranking = snap.app_usage.as_ref().map(|log| log.ranking(start, now)).unwrap_or_default();
    if ranking.is_empty() {
        let key = if snap.app_usage.is_some() { "settings_battery.apps_empty" }
            else { "settings_battery.apps_disabled" };
        rows.append(&Label::builder().label(t(key)).xalign(0.0).wrap(true)
            .css_classes(["card-section-sub"]).build());
        return;
    }
    let total: u64 = ranking.iter().map(|(_, value)| value).sum();
    for (name, amount) in ranking {
        let row = GtkBox::new(Orientation::Horizontal, 12);
        let system = name == impact::SYSTEM;
        let title = if system { t("settings_battery.apps_system") } else { &name };
        row.append(&Label::builder().label(title).xalign(0.0).hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End).css_classes(["wifi-row-title"]).build());
        let fraction = amount as f64 / total as f64;
        let bar = gtk4::ProgressBar::builder().fraction(fraction).width_request(100)
            .valign(Align::Center).build();
        if system { bar.set_opacity(0.55); }
        row.append(&bar);
        row.append(&Label::builder().label(impact::format_energy(amount))
            .width_chars(10).xalign(1.0).css_classes(["card-section-sub"]).build());
        rows.append(&row);
    }
}

fn build_battery_help_popover() -> Popover {
    let pop = Popover::new();
    let box_inner = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .width_request(280)
        .build();
    box_inner.append(
        &Label::builder()
            .label(t("settings_battery.help_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    box_inner.append(
        &Label::builder()
            .label(t("settings_battery.help_body"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    popover::set_content(&pop, &box_inner);
    pop
}

/// Modal "Condición de la batería" (`Bateria02.png`).
fn show_battery_condition_dialog(parent: &ApplicationWindow, snap: &BatteryHardwareSnapshot) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_battery.battery_health"))
        .default_width(470)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();

    // Sección 1: Estado de la batería
    let r1 = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(14)
        .build();
    let r1_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();
    r1_text.append(
        &Label::builder()
            .label(t("settings_battery.condition_section_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    r1_text.append(
        &Label::builder()
            .label(t("settings_battery.condition_section_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    r1.append(&r1_text);
    r1.append(
        &Label::builder()
            .label(&snap.condition_label)
            .css_classes(["card-section-sub"])
            .valign(Align::Start)
            .build(),
    );
    card.append(&r1);

    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Sección 2: Capacidad máxima
    let r2 = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(14)
        .build();
    let r2_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();
    r2_text.append(
        &Label::builder()
            .label(t("settings_battery.max_capacity_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    r2_text.append(
        &Label::builder()
            .label(t("settings_battery.max_capacity_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    r2.append(&r2_text);
    let max_cap_txt = if snap.has_battery {
        format!("{}%", snap.max_capacity_pct)
    } else {
        "—".to_string()
    };
    r2.append(
        &Label::builder()
            .label(&max_cap_txt)
            .css_classes(["card-section-sub"])
            .valign(Align::Start)
            .build(),
    );
    card.append(&r2);

    // Detalles técnicos desplegables al pulsar "Obtén detalles..."
    let extra_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .visible(false)
        .build();
    extra_box.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    extra_box.append(&detail_kv_row(
        t("settings_battery.detail_sysfs_device"),
        snap.sysfs_path.as_deref().unwrap_or(t("settings_battery.not_detected")),
    ));
    if !snap.manufacturer.is_empty() || !snap.model_name.is_empty() {
        extra_box.append(&detail_kv_row(
            t("settings_battery.detail_manufacturer_model"),
            &format!("{} {}", snap.manufacturer, snap.model_name)
                .trim()
                .to_string(),
        ));
    }
    if let Some(cycles) = snap.cycle_count {
        extra_box.append(&detail_kv_row(t("settings_battery.detail_cycle_count"), &cycles.to_string()));
    }
    if let (Some(full), Some(design)) = (snap.full_wh, snap.design_wh) {
        extra_box.append(&detail_kv_row(
            t("settings_battery.detail_energy_capacity"),
            &tf(
                "settings_battery.detail_energy_value",
                &[
                    ("full", &format!("{full:.1}")),
                    ("design", &format!("{design:.1}")),
                ],
            ),
        ));
    }
    card.append(&extra_box);

    vbox.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    let (det_wrap, det_btn) = button::pill(t("settings_battery.get_details_btn"), surface::Pill::Soft);
    let extra_c = extra_box.clone();
    det_btn.connect_clicked(move |_| {
        extra_c.set_visible(!extra_c.is_visible());
    });
    footer.append(&det_wrap);
    // Todo a la derecha: el espaciador va primero.
    footer.prepend(&GtkBox::builder().hexpand(true).build());

    let (ok_wrap, ok_btn) = button::pill(t("settings_battery.done_btn"), surface::Pill::Accent);
    let d_c = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));
    footer.append(&ok_wrap);

    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

/// Modal "Recarga" (`Bateria03.png`) con límite 80-85-90-95-100% y "Recarga optimizada".
fn show_battery_charging_dialog(
    parent: &ApplicationWindow,
    cfg: &Rc<RefCell<BatterySettingsConfig>>,
    snap: &BatteryHardwareSnapshot,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_battery.charging"))
        .default_width(500)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();

    let initial_limit = if snap.smart_hold {
        cfg.borrow().charge_limit_pct
    } else {
        snap.sysfs_charge_limit.unwrap_or_else(|| cfg.borrow().charge_limit_pct)
    }.clamp(80, 100);

    // 1. Límite de recarga
    let lim_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(14)
        .build();
    let lim_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();
    lim_text.append(
        &Label::builder()
            .label(t("settings_battery.charge_limit_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    let lim_sub = Label::builder()
        .label(&tf(
            "settings_battery.charge_limit_desc",
            &[("pct", &initial_limit.to_string())],
        ))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .build();
    lim_text.append(&lim_sub);

    let adj = Adjustment::new(initial_limit as f64, 80.0, 100.0, 5.0, 5.0, 0.0);
    let slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&adj)
        .round_digits(0)
        .draw_value(false)
        .width_request(210)
        .css_classes(["bat-limit-slider"])
        .valign(Align::Center)
        .build();
    slider.set_sensitive(snap.charge_limit_writable);
    malus_de_ui::range::style(&slider);
    for pct in [80, 85, 90, 95, 100] {
        slider.add_mark(
            pct as f64,
            gtk4::PositionType::Bottom,
            Some(&format!("{pct}%")),
        );
    }

    let lim_sub_c = lim_sub.clone();
    let selected_limit = Rc::new(Cell::new(snap_charge_limit_stop(initial_limit as i32)));
    let sel_lim_c = selected_limit.clone();
    slider.connect_value_changed(move |sc| {
        let snapped = snap_charge_limit_stop(sc.value().round() as i32);
        if (sc.value() - snapped as f64).abs() > 0.1 {
            sc.set_value(snapped as f64);
        }
        sel_lim_c.set(snapped);
        lim_sub_c.set_label(&tf(
            "settings_battery.charge_limit_desc",
            &[("pct", &snapped.to_string())],
        ));
    });

    lim_row.append(&lim_text);
    lim_row.append(&slider);
    card.append(&lim_row);

    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 2. Recarga optimizada
    let opt_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(14)
        .build();
    let opt_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();
    opt_text.append(
        &Label::builder()
            .label(t("settings_battery.optimized_charging_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    let explanation = Label::builder()
            .label(t("settings_battery.optimized_charging_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build();
    opt_text.append(&explanation);
    let opt_sw = Switch::builder()
        .active(cfg.borrow().optimized_charging)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    let supported = snap.smart_supported;
    let update_switch = {
        let sw = opt_sw.clone();
        move |value: u8| {
            sw.set_sensitive(supported && value == 100);
            explanation.set_label(t(if !supported {
                "settings_battery.unavailable"
            } else if value != 100 {
                "settings_battery.manual_priority"
            } else {
                "settings_battery.optimized_charging_desc"
            }));
        }
    };
    update_switch(initial_limit);
    slider.connect_value_changed(move |sc| update_switch(sc.value() as u8));
    opt_row.append(&opt_text);
    opt_row.append(&*opt_sw);
    card.append(&opt_row);

    // Nota de detalles Linux (oculta salvo "Obtén detalles...")
    let hw_note = Label::builder()
        .label(if snap.charge_limit_writable {
            t("settings_battery.hw_note_writable")
        } else {
            t("settings_battery.hw_note_readonly")
        })
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    card.append(&hw_note);

    vbox.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    let (det_wrap, det_btn) = button::pill(t("settings_battery.get_details_btn"), surface::Pill::Soft);
    let note_c = hw_note.clone();
    det_btn.connect_clicked(move |_| note_c.set_visible(!note_c.is_visible()));
    footer.append(&det_wrap);
    // Todo a la derecha: el espaciador va primero.
    footer.prepend(&GtkBox::builder().hexpand(true).build());

    let (ok_wrap, ok_btn) = button::pill(t("settings_battery.done_btn"), surface::Pill::Accent);
    let d_ok = dialog.clone();
    let cfg_ok = cfg.clone();
    let sysfs_path = snap.sysfs_path.clone();
    let writable = snap.charge_limit_writable;
    let ban_ok = banner.clone();
    let rel_ok = trigger_reload.clone();
    ok_btn.connect_clicked(move |_| {
        let lim = selected_limit.get();
        let opt = opt_sw.is_active();
        {
            let mut c = cfg_ok.borrow_mut();
            c.charge_limit_pct = lim;
            c.optimized_charging = opt;
            c.save();
        }
        crate::close_attached_modal(&d_ok);

        if writable && lim != initial_limit {
            if let Some(bat_dir) = sysfs_path.clone() {
                let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
                std::thread::spawn(move || {
                    let res = write_charge_control_threshold(&bat_dir, lim);
                    let _ = tx.send_blocking(res);
                });
                let b = ban_ok.clone();
                let r = rel_ok.clone();
                glib::spawn_future_local(async move {
                    if let Ok(Err(err)) = rx.recv().await {
                        b.set_label(&tf("settings_battery.err_set_charge_limit", &[("err", &err)]));
                        b.set_visible(true);
                    } else {
                        b.set_visible(false);
                    }
                    r();
                });
            }
        }
    });
    footer.append(&ok_wrap);

    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

/// Modal "Opciones" de Batería (`Bateria05.png`).
fn show_battery_options_dialog(
    parent: &ApplicationWindow,
    cfg: &Rc<RefCell<BatterySettingsConfig>>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_battery.options_title"))
        .default_width(530)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let cur = cfg.borrow().clone();

    let (motion_row, motion_sw) = build_option_switch(
        t("settings_battery.opt_reduce_motion"), None, cur.reduce_motion_on_saver,
    );
    card.append(&motion_row);
    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let (dim_row, dim_sw) = build_option_switch(
        t("settings_battery.opt_dim_display"),
        None,
        cur.dim_display_on_battery,
    );
    card.append(&dim_row);
    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let (sleep_row, sleep_sw) = build_option_switch(
        t("settings_battery.opt_prevent_sleep_ac"),
        None,
        cur.prevent_sleep_on_ac_display_off,
    );
    card.append(&sleep_row);
    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Fila 3: Wake for network access
    let wake_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let wake_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    wake_text.append(
        &Label::builder()
            .label(t("settings_battery.opt_wake_network_title"))
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    let wake_note = Label::builder()
        .label(t("settings_battery.opt_wake_network_desc"))
        .css_classes(["card-section-sub"]).wrap(true).xalign(0.0).build();
    wake_text.append(&wake_note);
    wake_row.set_sensitive(false);
    let weak = wake_row.downgrade();
    glib::spawn_future_local(async move {
        let available = gio::spawn_blocking(|| !battery::wake::adapters().is_empty()).await.unwrap_or(false);
        if let Some(row) = weak.upgrade() {
            row.set_sensitive(available);
            if !available { wake_note.set_label(t("settings_battery.opt_wake_unavailable")); }
        }
    });
    let wake_sel = Rc::new(Cell::new(cur.wake_for_network));
    let wake_opts = [
        WakeForNetworkPolicy::Never.label(),
        WakeForNetworkPolicy::PowerAdapterOnly.label(),
        WakeForNetworkPolicy::Always.label(),
    ];
    let (wake_btn, _) = crate::select_row::compact(&wake_opts, cur.wake_for_network.to_index(), {
        let ws = wake_sel.clone();
        move |idx| ws.set(WakeForNetworkPolicy::from_index(idx))
    });
    wake_row.append(&wake_text);
    wake_row.append(&wake_btn);
    card.append(&wake_row);
    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let supports_hdr = malus_de_common::config::DisplaysConfig::load().outputs.iter().any(|o| o.hdr_capable);
    let (hdr_row, hdr_sw) = build_option_switch(
        t("settings_battery.opt_video_streaming_title"),
        Some(t(if supports_hdr { "settings_battery.opt_video_streaming_desc" } else { "settings_battery.opt_video_sdr" })),
        cur.optimize_video_streaming_on_battery,
    );
    hdr_row.set_sensitive(supports_hdr);
    card.append(&hdr_row);

    vbox.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::End)
        .build();
    let (ok_wrap, ok_btn) = button::pill(t("settings_battery.done_btn"), surface::Pill::Accent);
    let d_ok = dialog.clone();
    let cfg_ok = cfg.clone();
    ok_btn.connect_clicked(move |_| {
        {
            let mut c = cfg_ok.borrow_mut();
            c.reduce_motion_on_saver = motion_sw.is_active();
            c.dim_display_on_battery = dim_sw.is_active();
            c.prevent_sleep_on_ac_display_off = sleep_sw.is_active();
            c.wake_for_network = wake_sel.get();
            c.optimize_video_streaming_on_battery = hdr_sw.is_active();
            c.save();
        }
        crate::close_attached_modal(&d_ok);
    });
    footer.append(&ok_wrap);
    vbox.append(&footer);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn build_option_switch(title: &str, subtitle: Option<&str>, active: bool) -> (GtkBox, Switch) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(14)
        .css_classes(["wifi-pref-row"])
        .build();
    let col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    col.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    if let Some(sub) = subtitle {
        col.append(
            &Label::builder()
                .label(sub)
                .css_classes(["card-section-sub"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
    }
    let sw = Switch::builder()
        .active(active)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    row.append(&col);
    row.append(&*sw);
    (row, sw)
}

// ============================================================================
// Renderizado de gráficas Cairo (Bateria00 / Bateria04)
// ============================================================================

fn draw_chart_grid(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    y_labels: &[&str],
    v_divs: usize,
) -> (f64, f64, f64, f64) {
    let dark = libadwaita::StyleManager::default().is_dark();
    let pad_l = 8.0;
    let pad_r = 44.0;
    let pad_t = 8.0;
    let pad_b = 30.0;
    let gw = (w - pad_l - pad_r).max(40.0);
    let gh = (h - pad_t - pad_b).max(40.0);

    // Marco sutil redondeado del gráfico
    cr.set_source_rgba(
        if dark { 1.0 } else { 0.0 },
        if dark { 1.0 } else { 0.0 },
        if dark { 1.0 } else { 0.0 },
        if dark { 0.03 } else { 0.025 },
    );
    cr.rectangle(pad_l, pad_t, gw, gh);
    let _ = cr.fill();

    // Líneas horizontales + etiquetas derecha (100% / 50% / 0% o 60 min / 30 min / 0 min)
    let h_steps = y_labels.len().saturating_sub(1).max(1);
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(10.0);
    for (idx, lbl) in y_labels.iter().enumerate() {
        let y = pad_t + gh * (idx as f64 / h_steps as f64);
        cr.set_source_rgba(
            if dark { 1.0 } else { 0.0 },
            if dark { 1.0 } else { 0.0 },
            if dark { 1.0 } else { 0.0 },
            if idx == h_steps { 0.14 } else { 0.08 },
        );
        cr.set_line_width(1.0);
        cr.move_to(pad_l, y);
        cr.line_to(pad_l + gw, y);
        let _ = cr.stroke();

        cr.set_source_rgba(
            if dark { 0.85 } else { 0.35 },
            if dark { 0.85 } else { 0.35 },
            if dark { 0.88 } else { 0.38 },
            0.82,
        );
        cr.move_to(pad_l + gw + 6.0, y + 3.5);
        let _ = cr.show_text(lbl);
    }

    // Divisiones verticales punteadas
    cr.set_dash(&[2.0, 2.5], 0.0);
    for i in 0..=v_divs {
        let x = pad_l + gw * (i as f64 / v_divs.max(1) as f64);
        cr.set_source_rgba(
            if dark { 1.0 } else { 0.0 },
            if dark { 1.0 } else { 0.0 },
            if dark { 1.0 } else { 0.0 },
            0.09,
        );
        cr.move_to(x, pad_t);
        cr.line_to(x, pad_t + gh);
        let _ = cr.stroke();
    }
    cr.set_dash(&[], 0.0);

    (pad_l, pad_t, gw, gh)
}

fn draw_rounded_bar(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    if w <= 0.5 || h <= 0.5 {
        return;
    }
    let r = radius.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::PI,
        1.5 * std::f64::consts::PI,
    );
    cr.arc(x + w - r, y + r, r, 1.5 * std::f64::consts::PI, 0.0);
    cr.line_to(x + w, y + h);
    cr.line_to(x, y + h);
    cr.close_path();
    let _ = cr.fill();
}

fn draw_x_axis_labels(
    cr: &gtk4::cairo::Context,
    pad_l: f64,
    base_y: f64,
    gw: f64,
    labels: &[(usize, &str)],
    total_cols: usize,
    date_notes: &[(usize, String)],
) {
    let dark = libadwaita::StyleManager::default().is_dark();
    cr.set_font_size(10.0);
    cr.set_source_rgba(
        if dark { 0.85 } else { 0.35 },
        if dark { 0.85 } else { 0.35 },
        if dark { 0.88 } else { 0.38 },
        0.85,
    );
    for &(col, txt) in labels {
        let x = pad_l + gw * (col as f64 / total_cols.max(1) as f64) + 2.0;
        cr.move_to(x, base_y + 13.0);
        let _ = cr.show_text(txt);
    }
    for (col, txt) in date_notes {
        let x = pad_l + gw * (*col as f64 / total_cols.max(1) as f64) + 2.0;
        cr.move_to(x, base_y + 25.0);
        let _ = cr.show_text(txt);
    }
}

fn draw_24h_axis(cr: &gtk4::cairo::Context, left: f64, base: f64, width: f64, now: i64) {
    let start = now - 86400;
    let times: Vec<_> = (0..8).filter_map(|i| {
        let dt = glib::DateTime::from_unix_local(start + i * 3 * 3600).ok()?;
        Some((i as usize, dt.format("%H:%M").ok()?))
    }).collect();
    let labels: Vec<_> = times.iter().map(|(i, time)| (*i, time.as_str())).collect();
    draw_x_axis_labels(cr, left, base, width, &labels, 8, &[(0, format_short_day_month(start))]);
}

fn draw_battery_level_24h(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    samples: &[BatteryHistorySample],
) {
    let (pad_l, pad_t, gw, gh) = draw_chart_grid(cr, w, h, &["100%", "50%", "0%"], 8);
    let now_ts = now_unix_secs();
    let slots = aggregate_24h_battery_slots(samples, now_ts);
    let col_w = gw / 48.0;
    let bar_w = (col_w * 0.62).max(2.5);

    for (i, slot) in slots.iter().enumerate() {
        let x = pad_l + i as f64 * col_w + (col_w - bar_w) * 0.5;
        if let Some(pct) = slot.level_pct {
            let bh = (gh * (pct as f64 / 100.0)).max(2.0);
            let y = pad_t + gh - bh;
            if slot.charging {
                cr.set_source_rgba(0.20, 0.78, 0.35, 0.20);
                cr.move_to(x + bar_w * 0.5, pad_t);
                cr.line_to(x + bar_w * 0.5, pad_t + gh);
                let _ = cr.stroke();
            }
            cr.set_source_rgba(0.28, 0.80, 0.38, 0.92);
            draw_rounded_bar(cr, x, y, bar_w, bh, 2.0);
        }
    }

    draw_24h_axis(cr, pad_l, pad_t + gh, gw, now_ts);
}

fn draw_screen_on_24h(cr: &gtk4::cairo::Context, w: f64, h: f64, samples: &[BatteryHistorySample]) {
    let (pad_l, pad_t, gw, gh) = draw_chart_grid(cr, w, h, &[t("settings_battery.axis_60m"), t("settings_battery.axis_30m"), t("settings_battery.axis_0m")], 8);
    let now_ts = now_unix_secs();
    let mins_by_hour = aggregate_24h_screen_mins(samples, now_ts);
    let col_w = gw / 24.0;
    let bar_w = (col_w * 0.60).clamp(4.0, 14.0);

    for (i, &mins) in mins_by_hour.iter().enumerate() {
        if mins > 0.1 {
            let frac = (mins / 60.0).clamp(0.03, 1.0);
            let bh = gh * frac;
            let x = pad_l + i as f64 * col_w + (col_w - bar_w) * 0.5;
            let y = pad_t + gh - bh;
            cr.set_source_rgba(0.08, 0.52, 0.99, 0.94);
            draw_rounded_bar(cr, x, y, bar_w, bh, 3.0);
        }
    }

    draw_24h_axis(cr, pad_l, pad_t + gh, gw, now_ts);
}

fn draw_energy_usage_10d(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    samples: &[BatteryHistorySample],
) {
    let days = aggregate_10d_slots(samples, now_unix_secs());
    let peak = days.iter().filter_map(|d| d.used_pct).max().unwrap_or(0);
    let top = peak.max(100).next_multiple_of(50);
    let (pad_l, pad_t, gw, gh) = draw_chart_grid(
        cr, w, h, &[&format!("{top}%"), &format!("{}%", top / 2), "0%"], 10,
    );
    let col_w = gw / 10.0;
    let bar_w = (col_w * 0.62).clamp(8.0, 26.0);

    for (i, d) in days.iter().enumerate() {
        if let Some(pct) = d.used_pct.filter(|v| *v > 0) {
            let bh = (gh * (pct as f64 / top as f64)).max(3.0);
            let x = pad_l + i as f64 * col_w + (col_w - bar_w) * 0.5;
            let y = pad_t + gh - bh;
            cr.set_source_rgba(0.28, 0.80, 0.38, 0.92);
            draw_rounded_bar(cr, x, y, bar_w, bh, 4.0);
        }
    }

    let x_labels: Vec<(usize, &str)> = days
        .iter()
        .enumerate()
        .map(|(i, d)| (i, d.weekday_letter.as_str()))
        .collect();
    let date_notes: Vec<(usize, String)> = days
        .iter()
        .enumerate()
        .filter_map(|(i, d)| d.date_caption.clone().map(|c| (i, c)))
        .collect();
    draw_x_axis_labels(cr, pad_l, pad_t + gh, gw, &x_labels, 10, &date_notes);
}

fn draw_screen_on_10d(cr: &gtk4::cairo::Context, w: f64, h: f64, samples: &[BatteryHistorySample]) {
    let days = aggregate_10d_slots(samples, now_unix_secs());
    let peak = days.iter().filter_map(|d| d.screen_on_hours).fold(4.0, f64::max);
    let top = (peak.ceil() as u32).next_multiple_of(4);
    let labels: Vec<_> = (1..=4).rev().map(|i| format!("{} h", i * top / 4)).collect();
    let (pad_l, pad_t, gw, gh) = draw_chart_grid(
        cr, w, h, &[&labels[0], &labels[1], &labels[2], &labels[3], t("settings_battery.axis_0m")], 10,
    );
    let col_w = gw / 10.0;
    let bar_w = (col_w * 0.62).clamp(8.0, 26.0);

    for (i, d) in days.iter().enumerate() {
        if let Some(hours) = d.screen_on_hours {
            if hours > 0.02 {
                let bh = gh * (hours / top as f64).clamp(0.03, 1.0);
                let x = pad_l + i as f64 * col_w + (col_w - bar_w) * 0.5;
                let y = pad_t + gh - bh;
                cr.set_source_rgba(0.08, 0.52, 0.99, 0.94);
                draw_rounded_bar(cr, x, y, bar_w, bh, 4.0);
            }
        }
    }

    let x_labels: Vec<(usize, &str)> = days
        .iter()
        .enumerate()
        .map(|(i, d)| (i, d.weekday_letter.as_str()))
        .collect();
    let date_notes: Vec<(usize, String)> = days
        .iter()
        .enumerate()
        .filter_map(|(i, d)| d.date_caption.clone().map(|c| (i, c)))
        .collect();
    draw_x_axis_labels(cr, pad_l, pad_t + gh, gw, &x_labels, 10, &date_notes);
}

// ============================================================================
// Backend Linux: sysfs / upower / tuned-adm + registro local y parseos testables
// ============================================================================

pub(crate) fn snap_charge_limit_stop(raw: i32) -> u8 {
    let stops = [80i32, 85, 90, 95, 100];
    *stops
        .iter()
        .min_by_key(|&&s| (s - raw).abs())
        .unwrap_or(&100) as u8
}

fn now_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_short_day_month(ts: i64) -> String {
    let Ok(dt) = glib::DateTime::from_unix_local(ts) else {
        return String::new();
    };
    let month = match dt.month() {
        1 => t("settings_battery.month_1"),
        2 => t("settings_battery.month_2"),
        3 => t("settings_battery.month_3"),
        4 => t("settings_battery.month_4"),
        5 => t("settings_battery.month_5"),
        6 => t("settings_battery.month_6"),
        7 => t("settings_battery.month_7"),
        8 => t("settings_battery.month_8"),
        9 => t("settings_battery.month_9"),
        10 => t("settings_battery.month_10"),
        11 => t("settings_battery.month_11"),
        _ => t("settings_battery.month_12"),
    };
    format!("{} {month}", dt.day_of_month())
}

fn weekday_initial_es(ts: i64) -> String {
    let Ok(dt) = glib::DateTime::from_unix_local(ts) else {
        return "-".to_string();
    };
    match dt.day_of_week() {
        1 => t("settings_battery.weekday_1"),
        2 => t("settings_battery.weekday_2"),
        3 => t("settings_battery.weekday_3"),
        4 => t("settings_battery.weekday_4"),
        5 => t("settings_battery.weekday_5"),
        6 => t("settings_battery.weekday_6"),
        _ => t("settings_battery.weekday_7"),
    }
    .to_string()
}

pub(crate) fn format_battery_header_status(snap: &BatteryHardwareSnapshot) -> (String, String) {
    if !snap.has_battery {
        return (
            "ac-adapter-symbolic".to_string(),
            t("settings_battery.header_ac_only").to_string(),
        );
    }
    let rounded = (snap.level_pct / 10).min(10) * 10;
    let charging =
        snap.status.eq_ignore_ascii_case("Charging") || snap.status.eq_ignore_ascii_case("Full");
    let icon = if snap.status.eq_ignore_ascii_case("Charging") {
        format!("battery-level-{rounded}-charging-symbolic")
    } else if charging && snap.ac_online {
        format!("battery-level-{rounded}-plugged-in-symbolic")
    } else {
        format!("battery-level-{rounded}-symbolic")
    };
    (
        icon,
        tf(
            "settings_battery.header_level",
            &[("pct", &snap.level_pct.to_string())],
        ),
    )
}

fn localized_battery_status(raw: &str) -> &'static str {
    match raw.to_ascii_lowercase().as_str() {
        "charging" => t("settings_battery.status_charging"),
        "discharging" => t("settings_battery.status_discharging"),
        "full" => t("settings_battery.status_full"),
        "not charging" => t("settings_battery.status_not_charging"),
        _ => t("settings_battery.status_unknown"),
    }
}

fn format_last_charge_summary(
    samples: &[BatteryHistorySample],
    snap: &BatteryHardwareSnapshot,
) -> (String, String) {
    if let Some(last_chg) = samples.iter().rev().find(|s| s.charging) {
        let time_str = glib::DateTime::from_unix_local(last_chg.ts_secs)
            .ok()
            .and_then(|dt| dt.format("%d %b, %I:%M %P").ok())
            .map(|s| s.to_string())
            .unwrap_or_else(|| t("settings_battery.recent").to_string());
        (
            tf(
                "settings_battery.last_charge_pct",
                &[("pct", &last_chg.level_pct.to_string())],
            ),
            time_str,
        )
    } else if snap.has_battery {
        (
            tf(
                "settings_battery.current_level_status",
                &[
                    ("pct", &snap.level_pct.to_string()),
                    ("status", localized_battery_status(&snap.status)),
                ],
            ),
            t("settings_battery.samples_accumulating").to_string(),
        )
    } else {
        (
            t("settings_battery.no_battery_title").to_string(),
            t("settings_battery.no_battery_sub").to_string(),
        )
    }
}

fn read_sysfs_string(dir: &Path, file: &str) -> Option<String> {
    fs::read_to_string(dir.join(file))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_sysfs_f64(dir: &Path, file: &str) -> Option<f64> {
    read_sysfs_string(dir, file)?.parse::<f64>().ok()
}

pub(crate) fn compute_battery_max_capacity(full: Option<f64>, design: Option<f64>) -> Option<u8> {
    let (f, d) = (full?, design?);
    if d <= 0.0 || f <= 0.0 {
        return None;
    }
    Some(((f / d) * 100.0).round().clamp(1.0, 100.0) as u8)
}

fn collect_battery_snapshot() -> BatteryHardwareSnapshot {
    let mut snap = BatteryHardwareSnapshot {
        condition_label: t("settings_battery.condition_normal").to_string(),
        max_capacity_pct: 100,
        status: t("settings_battery.condition_no_battery").to_string(),
        ..Default::default()
    };

    if let Some(pack) = battery::read() {
        snap.has_battery = true;
        snap.level_pct = pack.level;
        snap.status = pack.status;
        snap.ac_online = pack.plugged;
        if let Some(dir) = pack.path {
            snap.sysfs_path = Some(dir.to_string_lossy().into_owned());
            snap.smart_supported = charging::supported(&dir);
            snap.smart_hold = charging::managed(&dir);
            snap.manufacturer = read_sysfs_string(&dir, "manufacturer").unwrap_or_default();
            snap.model_name = read_sysfs_string(&dir, "model_name").unwrap_or_default();
            snap.cycle_count =
                read_sysfs_string(&dir, "cycle_count").and_then(|s| s.parse().ok());

            let (full_val, design_val) = if let (Some(ef), Some(ed)) = (
                read_sysfs_f64(&dir, "energy_full"),
                read_sysfs_f64(&dir, "energy_full_design"),
            ) {
                snap.full_wh = Some(ef / 1_000_000.0);
                snap.design_wh = Some(ed / 1_000_000.0);
                (Some(ef), Some(ed))
            } else {
                (
                    read_sysfs_f64(&dir, "charge_full"),
                    read_sysfs_f64(&dir, "charge_full_design"),
                )
            };

            snap.max_capacity_pct =
                compute_battery_max_capacity(full_val, design_val).unwrap_or(100);
            let health_raw = read_sysfs_string(&dir, "health").unwrap_or_else(|| "Good".into());
            snap.condition_label =
                if health_raw.eq_ignore_ascii_case("Dead") || snap.max_capacity_pct < 75 {
                    t("settings_battery.condition_service_recommended").to_string()
                } else {
                    t("settings_battery.condition_normal").to_string()
                };

            let lim_path = dir.join("charge_control_end_threshold");
            if lim_path.exists() {
                snap.sysfs_charge_limit =
                    read_sysfs_string(&dir, "charge_control_end_threshold")
                        .and_then(|s| s.parse().ok());
                snap.charge_limit_writable = true;
            }
        }
        snap.samples = history::load(now_unix_secs());
        if impact::enabled() { snap.app_usage = Some(impact::Log::load()); }
    } else {
        snap.ac_online = true;
        snap.condition_label = t("settings_battery.condition_no_battery").to_string();
    }
    snap
}

pub(crate) fn aggregate_24h_battery_slots(
    samples: &[BatteryHistorySample],
    now_ts: i64,
) -> Vec<HourlySlot> {
    let start_ts = now_ts - 86_400;
    let mut buckets: Vec<Vec<&BatteryHistorySample>> = vec![Vec::new(); 48];
    for s in samples {
        if s.ts_secs >= start_ts && s.ts_secs <= now_ts {
            let idx = (((s.ts_secs - start_ts) / 1800) as usize).min(47);
            buckets[idx].push(s);
        }
    }
    buckets
        .into_iter()
        .map(|b| {
            if b.is_empty() {
                HourlySlot {
                    level_pct: None,
                    charging: false,
                }
            } else {
                let sum: u32 = b.iter().map(|s| s.level_pct as u32).sum();
                let charging = b.iter().any(|s| s.charging);
                HourlySlot {
                    level_pct: Some((sum / b.len() as u32) as u8),
                    charging,
                }
            }
        })
        .collect()
}

pub(crate) fn aggregate_24h_screen_mins(samples: &[BatteryHistorySample], now_ts: i64) -> Vec<f64> {
    let start_ts = now_ts - 86_400;
    let mut mins = vec![0.0; 24];
    for s in samples {
        if s.ts_secs >= start_ts && s.ts_secs <= now_ts {
            let idx = (((s.ts_secs - start_ts) / 3600) as usize).min(23);
            mins[idx] = (mins[idx] + s.screen_on_mins).min(60.0);
        }
    }
    mins
}

pub(crate) fn aggregate_10d_slots(samples: &[BatteryHistorySample], now_ts: i64) -> Vec<DailySlot> {
    let Ok(today) = glib::DateTime::from_unix_local(now_ts).and_then(|dt| {
        let (year, month, day) = dt.ymd();
        glib::DateTime::from_local(year, month, day, 0, 0, 0.0)
    }) else {
        return Vec::new();
    };
    (0..10)
        .filter_map(|i| {
            // Usar medianoches locales, incluso en días de 23 o 25 horas.
            let start = today.add_days(i - 9).ok()?.to_unix();
            let end = today.add_days(i - 8).ok()?.to_unix().min(now_ts + 1);
            let first = samples.partition_point(|s| s.ts_secs < start);
            let last = samples.partition_point(|s| s.ts_secs < end);
            let day = &samples[first..last];
            let screen_mins: f64 = day.iter().map(|s| s.screen_on_mins).sum();
            Some(DailySlot {
                weekday_letter: weekday_initial_es(start),
                date_caption: matches!(i, 0 | 5).then(|| format_short_day_month(start)),
                used_pct: (!day.is_empty()).then(|| history::used(&samples[first.saturating_sub(1)..last], start, end)),
                screen_on_hours: (!day.is_empty()).then_some(screen_mins / 60.0),
            })
        })
        .collect()
}

fn validate_charge_threshold_sysfs_path(bat_dir: &str) -> Result<std::path::PathBuf, String> {
    let p = std::path::Path::new(bat_dir);
    if !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(t("settings_battery.err_invalid_sysfs_path").to_string());
    }
    let rel = p
        .strip_prefix("/sys/class/power_supply")
        .map_err(|_| t("settings_battery.err_path_prefix").to_string())?;
    let mut comps = rel.components();
    let Some(std::path::Component::Normal(dev_name)) = comps.next() else {
        return Err(t("settings_battery.err_invalid_device").to_string());
    };
    if comps.next().is_some() {
        return Err(t("settings_battery.err_expected_direct_dir").to_string());
    }
    let dev_str = dev_name
        .to_str()
        .ok_or_else(|| t("settings_battery.err_invalid_device_name").to_string())?;
    if dev_str.is_empty()
        || dev_str.starts_with('-')
        || dev_str.starts_with('.')
        || !dev_str
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(t("settings_battery.err_invalid_device_chars").to_string());
    }
    Ok(std::path::PathBuf::from("/sys/class/power_supply")
        .join(dev_str)
        .join("charge_control_end_threshold"))
}

fn write_charge_control_threshold(bat_dir: &str, limit: u8) -> Result<(), String> {
    use std::io::Write;
    use std::process::Stdio;

    if limit > 100 {
        return Err(t("settings_battery.err_limit_range").to_string());
    }
    let target = validate_charge_threshold_sysfs_path(bat_dir)?;
    if charging::manual_limit(Path::new(bat_dir), limit) {
        return Ok(());
    }
    if let Ok(canon) = std::fs::canonicalize(&target) {
        if !canon.starts_with("/sys/") {
            return Err(t("settings_battery.err_canonical_outside_sys").to_string());
        }
    }

    let mut child = Command::new("pkexec")
        .args(["tee", "--"])
        .arg(&target)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("pkexec: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(format!("{limit}\n").as_bytes())
            .map_err(|e| tf("settings_battery.err_write_pkexec", &[("err", &e.to_string())]))?;
    }

    let out = child
        .wait_with_output()
        .map_err(|e| format!("pkexec: {e}"))?;
    if out.status.success() && fs::read_to_string(&target).ok()
        .is_some_and(|raw| raw.trim() == limit.to_string()) {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            t("settings_battery.err_cancelled_or_unsupported").to_string()
        } else {
            err
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_battery_health_and_charge_stops_cleanly() {
        assert_eq!(
            compute_battery_max_capacity(Some(48_500_000.0), Some(50_000_000.0)),
            Some(97)
        );
        assert_eq!(
            compute_battery_max_capacity(Some(50.0), Some(50.0)),
            Some(100)
        );
        assert_eq!(compute_battery_max_capacity(None, Some(50.0)), None);

        assert_eq!(snap_charge_limit_stop(79), 80);
        assert_eq!(snap_charge_limit_stop(83), 85);
        assert_eq!(snap_charge_limit_stop(93), 95);
        assert_eq!(snap_charge_limit_stop(99), 100);
    }

    #[test]
    fn aggregates_24h_and_10d_battery_samples_cleanly() {
        let now = glib::DateTime::from_local(2026, 11, 20, 12, 0, 0.0).unwrap().to_unix();
        let samples = vec![
            BatteryHistorySample {
                ts_secs: now - 2100,
                level_pct: 64,
                charging: true,
                plugged: Some(true),
                screen_on_mins: 18.0,
            },
            BatteryHistorySample {
                ts_secs: now - 1800,
                level_pct: 53,
                charging: false,
                plugged: Some(false),
                screen_on_mins: 12.0,
            },
        ];

        let slots_24 = aggregate_24h_battery_slots(&samples, now);
        assert_eq!(slots_24.len(), 48);
        assert!(slots_24
            .iter()
            .any(|s| s.level_pct == Some(64) && s.charging));
        assert!(slots_24.iter().any(|s| s.level_pct == Some(53)));

        let mins = aggregate_24h_screen_mins(&samples, now);
        assert_eq!(mins.len(), 24);
        assert!(mins.iter().any(|&m| m >= 12.0));

        let slots_10 = aggregate_10d_slots(&samples, now);
        assert_eq!(slots_10.len(), 10);
        assert_eq!(slots_10[9].used_pct, Some(11));
    }

    #[test]
    fn battery_usage_is_grouped_by_local_midnight() {
        let midnight = glib::DateTime::from_local(2026, 11, 20, 0, 0, 0.0).unwrap().to_unix();
        let sample = |offset, level_pct| BatteryHistorySample {
            ts_secs: midnight + offset,
            level_pct,
            charging: false,
            plugged: Some(false),
            screen_on_mins: 1.0,
        };
        let samples = [sample(-90, 75), sample(-30, 73), sample(30, 72)];
        let days = aggregate_10d_slots(&samples, midnight + 60);
        assert_eq!(days[8].used_pct, Some(2));
        assert_eq!(days[9].used_pct, Some(1));
    }

    #[test]
    fn validates_charge_threshold_sysfs_paths() {
        let ok = validate_charge_threshold_sysfs_path("/sys/class/power_supply/BAT0").unwrap();
        assert_eq!(
            ok,
            std::path::PathBuf::from("/sys/class/power_supply/BAT0/charge_control_end_threshold")
        );
        assert!(validate_charge_threshold_sysfs_path("/sys/class/power_supply/../etc").is_err());
        assert!(validate_charge_threshold_sysfs_path("/tmp/BAT0").is_err());
        assert!(validate_charge_threshold_sysfs_path("/sys/class/power_supply/BAT0/extra").is_err());
        assert!(validate_charge_threshold_sysfs_path("/sys/class/power_supply/-bad").is_err());
    }

    #[test]
    #[ignore = "Requiere GTK"]
    fn battery_settings_ui_smoke() {
        libadwaita::init().unwrap();
        let rows = GtkBox::new(Orientation::Vertical, 8);
        let mut snap = BatteryHardwareSnapshot::default();
        let mut log = impact::Log::default();
        let now = now_unix_secs();
        log.add(now, impact::Energy::from([("Editor".into(), 68000), (String::new(), 120000)]));
        log.add(now - 2 * 86400, impact::Energy::from([("Browser".into(), 400000)]));
        snap.app_usage = Some(log);
        show_app_usage(&rows, &snap, true);
        assert_eq!(rows.observe_children().n_items(), 2);
        show_app_usage(&rows, &snap, false);
        assert_eq!(rows.observe_children().n_items(), 3);
    }
}
