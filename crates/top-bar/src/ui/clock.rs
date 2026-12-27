use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, DrawingArea, GestureClick, Label, Orientation};
use malus_de_common::i18n::{current_language, t, t_for, tf_for, Language};
use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::time::Duration;

/// Lado del reloj de agujas.
const FACE: i32 = 16;

/// Reloj de una barra: el texto y, si se elige el analógico, la esfera en lugar de las cifras.
#[derive(Clone)]
struct ClockView {
    root: GtkBox,
    label: Label,
    face: DrawingArea,
}

struct WeakClock {
    root: glib::WeakRef<GtkBox>,
    label: glib::WeakRef<Label>,
    face: glib::WeakRef<DrawingArea>,
}

impl WeakClock {
    fn upgrade(&self) -> Option<ClockView> {
        Some(ClockView { root: self.root.upgrade()?, label: self.label.upgrade()?, face: self.face.upgrade()? })
    }
}

thread_local! {
    /// Relojes de todas las barras de menús (una por pantalla).
    static CLOCKS: RefCell<Vec<WeakClock>> = const { RefCell::new(Vec::new()) };
    /// Último minuto del día que se ha dicho en voz alta.
    static ANNOUNCED: Cell<Option<u32>> = const { Cell::new(None) };
    static BLINK_STATE: Cell<bool> = const { Cell::new(true) };
    static CACHED_MENUBAR_CFG: RefCell<Option<malus_de_common::config::MenuBarConfig>> = const { RefCell::new(None) };
    static CLOCK_TIMER_ID: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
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
    let needs_1s = !cfg.clock_analog && (cfg.clock_show_seconds || cfg.clock_flash_separators);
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
        if update_all_clocks() {
            announce_if_due();
            schedule_next_clock_tick();
        }
    });

    CLOCK_TIMER_ID.with(|cell| {
        *cell.borrow_mut() = Some(source_id);
    });
}

/// Dice la hora si se ha pedido y acaba de llegar el minuto que toca.
fn announce_if_due() {
    let cfg = cached_menubar_config();
    let Ok(now) = glib::DateTime::now_local() else { return };
    let (hour, minute) = (now.hour() as u32, now.minute() as u32);
    if !cfg.announces_at(minute) || ANNOUNCED.replace(Some(hour * 60 + minute)) == Some(hour * 60 + minute) {
        return;
    }
    let text = malus_de_common::speech::spoken_time(hour, minute);
    let spoken =
        malus_de_common::speech::say(&text, &cfg.clock_voice, cfg.clock_voice_rate, cfg.clock_voice_volume);
    if let Err(err) = spoken {
        tracing::warn!("No se pudo decir la hora: {err}");
    }
}

pub fn create_clock_widget() -> GtkBox {
    let clock = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .css_classes(["clock-label", "topbar-btn"])
        .tooltip_text(t("clock.tooltip"))
        .build();
    if let Some(cursor) = gtk4::gdk::Cursor::from_name("pointer", None) {
        clock.set_cursor(Some(&cursor));
    }
    let label = Label::new(None);
    let face = DrawingArea::builder()
        .content_width(FACE)
        .content_height(FACE)
        .valign(Align::Center)
        .visible(false)
        .build();
    face.set_draw_func(|area, cr, w, h| {
        if let Ok(now) = glib::DateTime::now_local() {
            draw_face(cr, f64::from(w.min(h)), &area.color(), now.hour(), now.minute());
        }
    });
    clock.append(&label);
    clock.append(&face);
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
    clock.add_controller(click);

    let first = CLOCKS.with(|cell| {
        let mut clocks = cell.borrow_mut();
        clocks.retain(|c| c.upgrade().is_some());
        clocks.push(WeakClock { root: clock.downgrade(), label: label.downgrade(), face: face.downgrade() });
        clocks.len() == 1
    });

    update_clock(&ClockView { root: clock.clone(), label, face });
    if first {
        schedule_next_clock_tick();
    }

    clock
}

/// Esfera de `side` px con las dos agujas.
fn draw_face(cr: &gtk4::cairo::Context, side: f64, color: &gtk4::gdk::RGBA, hour: i32, minute: i32) {
    let c = side / 2.0;
    cr.set_source_color(color);
    cr.set_line_width(1.5);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.arc(c, c, c - 1.25, 0.0, TAU);
    let _ = cr.stroke();
    let minutes = f64::from(minute) / 60.0;
    let hours = (f64::from(hour % 12) + minutes) / 12.0;
    for (turn, length) in [(hours, c * 0.42), (minutes, c * 0.62)] {
        let angle = turn * TAU - FRAC_PI_2;
        cr.move_to(c, c);
        cr.line_to(c + angle.cos() * length, c + angle.sin() * length);
        let _ = cr.stroke();
    }
}

pub fn refresh_clock_now() {
    CACHED_MENUBAR_CFG.with(|cell| {
        *cell.borrow_mut() = Some(malus_de_common::config::MenuBarConfig::load());
    });
    if update_all_clocks() {
        schedule_next_clock_tick();
    }
}

/// Actualiza los relojes vivos de todas las barras; `false` si ya no queda ninguno.
fn update_all_clocks() -> bool {
    let clocks: Vec<ClockView> = CLOCKS.with(|cell| {
        let mut clocks = cell.borrow_mut();
        clocks.retain(|c| c.upgrade().is_some());
        clocks.iter().filter_map(WeakClock::upgrade).collect()
    });
    for clock in &clocks {
        update_clock(clock);
    }
    !clocks.is_empty()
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

    if cfg.clock_analog {
        // La hora la da la esfera.
        date_parts.join(" ")
    } else if date_parts.is_empty() {
        time_part
    } else {
        format!("{}  {time_part}", date_parts.join(" "))
    }
}

fn update_clock(clock: &ClockView) {
    let cfg = cached_menubar_config();
    let blink_on = BLINK_STATE.with(|b| b.get());
    let Ok(now) = glib::DateTime::now_local() else { return };
    let text = format_clock_datetime(&now, &cfg, blink_on, current_language());
    if clock.label.text() != text {
        clock.label.set_text(&text);
    }
    clock.label.set_visible(!text.is_empty());
    clock.face.set_visible(cfg.clock_analog);
    if cfg.clock_analog {
        clock.face.queue_draw();
        // Sin cifras a la vista, la hora queda en el texto de ayuda y para los lectores de pantalla.
        let digits = malus_de_common::config::MenuBarConfig { clock_analog: false, ..cfg };
        let spoken = format_clock_datetime(&now, &digits, true, current_language());
        set_tooltip(&clock.root, &spoken);
        clock.root.update_property(&[gtk4::accessible::Property::Label(&spoken)]);
    } else {
        set_tooltip(&clock.root, t("clock.tooltip"));
        clock.root.reset_property(gtk4::AccessibleProperty::Label);
    }
}

/// Volver a ponerlo cada segundo cerraría el que esté abierto.
fn set_tooltip(widget: &GtkBox, text: &str) {
    if widget.tooltip_text().as_deref() != Some(text) {
        widget.set_tooltip_text(Some(text));
    }
}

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
        cfg.clock_analog = true;
        assert_eq!(format_clock_datetime(&dt, &cfg, true, Language::Es), "vie 27 nov");
        cfg.clock_show_date = 2;
        cfg.clock_show_day_of_week = false;
        assert_eq!(format_clock_datetime(&dt, &cfg, true, Language::Es), "");
    }
}
