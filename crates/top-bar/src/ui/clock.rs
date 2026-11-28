use glib::ControlFlow;
use gtk4::prelude::*;
use gtk4::{GestureClick, Label};
use malus_de_common::i18n::{current_language, t, t_for, tf_for, Language};
use std::cell::{Cell, RefCell};
use std::time::Duration;

thread_local! {
    static CLOCK_LABEL: RefCell<Option<glib::WeakRef<Label>>> = const { RefCell::new(None) };
    static BLINK_STATE: Cell<bool> = const { Cell::new(true) };
    static CACHED_MENUBAR_CFG: RefCell<Option<malus_de_common::config::MenuBarConfig>> = const { RefCell::new(None) };
    static CLOCK_TIMER_ID: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    static LAST_CLOCK_TEXT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn cached_menubar_config() -> malus_de_common::config::MenuBarConfig {
    CACHED_MENUBAR_CFG.with(|cell| {
        if let Some(cfg) = cell.borrow().as_ref() {
            return cfg.clone();
        }
        let loaded = malus_de_common::config::MenuBarConfig::load();
        *cell.borrow_mut() = Some(loaded.clone());
        loaded
    })
}

fn schedule_next_clock_tick() {
    CLOCK_TIMER_ID.with(|cell| {
        if let Some(old_id) = cell.borrow_mut().take() {
            old_id.remove();
        }
    });

    let cfg = cached_menubar_config();
    let needs_1s = cfg.clock_show_seconds || cfg.clock_flash_separators;
    let delay_secs = if needs_1s {
        1u64
    } else {
        glib::DateTime::now_local()
            .map(|now| (60 - now.second().clamp(0, 59)) as u64)
            .unwrap_or(60)
            .max(1)
    };

    let source_id = glib::timeout_add_local_once(Duration::from_secs(delay_secs), move || {
        CLOCK_TIMER_ID.with(|cell| {
            let _ = cell.borrow_mut().take();
        });
        BLINK_STATE.with(|b| b.set(!b.get()));
        let still_alive = CLOCK_LABEL.with(|cell| {
            if let Some(lbl) = cell.borrow().as_ref().and_then(|w| w.upgrade()) {
                update_clock(&lbl);
                true
            } else {
                false
            }
        });
        if still_alive {
            schedule_next_clock_tick();
        }
    });

    CLOCK_TIMER_ID.with(|cell| {
        *cell.borrow_mut() = Some(source_id);
    });
}

pub fn create_clock_widget() -> Label {
    let mut builder = Label::builder().css_classes(["clock-label", "topbar-btn"]);

    if let Some(cursor) = gtk4::gdk::Cursor::from_name("pointer", None) {
        builder = builder.cursor(&cursor);
    }

    let clock_label = builder
        .tooltip_text(t("clock.tooltip"))
        .build();
    let click = GestureClick::new();
    click.set_button(1);
    click.connect_released(|_, _, _, _| {
        crate::ui::control_center::close_control_center_if_not_editing();
        std::thread::spawn(|| {
            let _ = malus_de_common::ipc::IpcClient::send_command(
                malus_de_common::ipc::IpcMessage::ToggleNotificationCenter,
            );
        });
    });
    clock_label.add_controller(click);

    CLOCK_LABEL.with(|cell| {
        *cell.borrow_mut() = Some(gtk4::prelude::ObjectExt::downgrade(&clock_label));
    });

    update_clock(&clock_label);
    schedule_next_clock_tick();

    clock_label
}

pub fn refresh_clock_now() {
    CACHED_MENUBAR_CFG.with(|cell| {
        *cell.borrow_mut() = Some(malus_de_common::config::MenuBarConfig::load());
    });
    let has_label = CLOCK_LABEL.with(|cell| {
        if let Some(lbl) = cell.borrow().as_ref().and_then(|w| w.upgrade()) {
            update_clock(&lbl);
            true
        } else {
            false
        }
    });
    if has_label {
        schedule_next_clock_tick();
    }
}

fn localized_weekday_short(day_of_week: i32, lang: Language) -> &'static str {
    match day_of_week {
        1 => t_for(lang, "clock.day_mon"),
        2 => t_for(lang, "clock.day_tue"),
        3 => t_for(lang, "clock.day_wed"),
        4 => t_for(lang, "clock.day_thu"),
        5 => t_for(lang, "clock.day_fri"),
        6 => t_for(lang, "clock.day_sat"),
        _ => t_for(lang, "clock.day_sun"),
    }
}

fn localized_month_short(month: i32, lang: Language) -> &'static str {
    match month {
        1 => t_for(lang, "clock.month_jan"),
        2 => t_for(lang, "clock.month_feb"),
        3 => t_for(lang, "clock.month_mar"),
        4 => t_for(lang, "clock.month_apr"),
        5 => t_for(lang, "clock.month_may"),
        6 => t_for(lang, "clock.month_jun"),
        7 => t_for(lang, "clock.month_jul"),
        8 => t_for(lang, "clock.month_aug"),
        9 => t_for(lang, "clock.month_sep"),
        10 => t_for(lang, "clock.month_oct"),
        11 => t_for(lang, "clock.month_nov"),
        _ => t_for(lang, "clock.month_dec"),
    }
}

pub fn format_clock_datetime(
    now: &glib::DateTime,
    cfg: &malus_de_common::config::MenuBarConfig,
    blink_on: bool,
    lang: Language,
) -> String {
    let mut date_parts = Vec::new();
    if cfg.clock_show_day_of_week {
        date_parts.push(localized_weekday_short(now.day_of_week(), lang).to_string());
    }
    if cfg.clock_show_date != 2 {
        let day_str = now.day_of_month().to_string();
        let month_str = localized_month_short(now.month(), lang);
        date_parts.push(tf_for(
            lang,
            "clock.date_format",
            &[("day", &day_str), ("month", month_str)],
        ));
    }

    let sep = if cfg.clock_flash_separators && !blink_on {
        " "
    } else {
        ":"
    };
    let hour = now.hour();
    let minute = now.minute();
    let second = now.second();

    let mut time_part = if cfg.clock_24h {
        format!("{hour:02}{sep}{minute:02}")
    } else {
        let hour12 = match hour % 12 {
            0 => 12,
            h => h,
        };
        format!("{hour12}{sep}{minute:02}")
    };
    if cfg.clock_show_seconds {
        time_part.push_str(&format!("{sep}{second:02}"));
    }
    if !cfg.clock_24h && cfg.clock_show_am_pm {
        let am_pm = if hour < 12 {
            t_for(lang, "clock.am")
        } else {
            t_for(lang, "clock.pm")
        };
        time_part.push(' ');
        time_part.push_str(am_pm);
    }

    if date_parts.is_empty() {
        time_part
    } else {
        format!("{}  {time_part}", date_parts.join(" "))
    }
}

fn update_clock(label: &Label) {
    let cfg = cached_menubar_config();
    let blink_on = BLINK_STATE.with(|b| b.get());
    if let Ok(now) = glib::DateTime::now_local() {
        let formatted = format_clock_datetime(&now, &cfg, blink_on, current_language());
        let text = formatted.as_str();
        let changed = LAST_CLOCK_TEXT.with(|last| {
            let mut l = last.borrow_mut();
            if l.as_str() != text {
                l.clear();
                l.push_str(text);
                true
            } else {
                false
            }
        });
        if changed {
            label.set_text(text);
        }
    }
}

#[allow(dead_code)]
fn _keep_control_flow(_: ControlFlow) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_clock_localized_in_es_and_en() {
        let dt = glib::DateTime::from_utc(2026, 11, 27, 17, 5, 9.0).expect("valid datetime");
        let mut cfg = malus_de_common::config::MenuBarConfig::default();
        cfg.clock_show_day_of_week = true;
        cfg.clock_show_date = 0;
        cfg.clock_24h = false;
        cfg.clock_show_am_pm = true;
        cfg.clock_show_seconds = false;
        cfg.clock_flash_separators = false;

        assert_eq!(
            format_clock_datetime(&dt, &cfg, true, Language::Es),
            "vie 27 nov  5:05 p. m."
        );
        assert_eq!(
            format_clock_datetime(&dt, &cfg, true, Language::En),
            "Fri Nov 27  5:05 PM"
        );
    }
}
