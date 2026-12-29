//! La hoja de Night Shift: cuándo se enciende solo, encenderlo hasta mañana y cuánto calienta.

use crate::displays_pane::update_night_shift;
use crate::screentime_schedule::TimeField;
use crate::sharing_sheets::{note, rows, Sheet};
use gtk4::prelude::*;
use gtk4::{ApplicationWindow, Box as GtkBox, Label, Orientation};
use malus_de_common::i18n::t;
use malus_de_common::night_shift::{NightSchedule, NightShiftConfig};
use malus_de_ui::select::Select;
use malus_de_ui::surface::Pill;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{list, range};
use std::cell::Cell;
use std::rc::Rc;

const SCHEDULES: [(NightSchedule, &str); 3] = [
    (NightSchedule::Off, "settings_displays.night_off"),
    (NightSchedule::Custom, "settings_displays.night_custom"),
    (NightSchedule::Sunset, "settings_displays.night_sunset"),
];

pub(crate) fn show(window: &ApplicationWindow) {
    let cfg = NightShiftConfig::load();
    let sheet = Sheet::new(window, t("settings_displays.night_shift_title"), 480);
    sheet.body.append(&note(t("settings_displays.night_shift_desc")));

    let names: Vec<&str> = SCHEDULES.iter().map(|(_, name)| t(name)).collect();
    let chosen = SCHEDULES.iter().position(|(s, _)| *s == cfg.schedule).unwrap_or(0);
    let schedule = Select::new(&names, chosen as u32);
    let schedule_row = list::row(t("settings_displays.night_shift_schedule"), None, schedule.widget());

    // «Desde 22:00 a 07:00», solo con horario propio.
    let hours = GtkBox::builder().spacing(8).build();
    let (from, to) = (TimeField::new(cfg.from), TimeField::new(cfg.to));
    from.connect_changed(|minute| update_night_shift(|cfg| cfg.from = minute));
    to.connect_changed(|minute| update_night_shift(|cfg| cfg.to = minute));
    let word = |text: &str| Label::builder().label(text).css_classes(["card-section-sub"]).build();
    hours.append(&word(t("settings_displays.night_from")));
    hours.append(&from.root);
    hours.append(&word(t("settings_displays.night_to")));
    hours.append(&to.root);
    let hours_row = list::row(t("settings_displays.night_hours"), None, &hours);

    let manual = MacSwitch::new(cfg.is_active());
    let title = |schedule| {
        t(match schedule {
            NightSchedule::Off => "settings_displays.night_shift_until_tomorrow",
            NightSchedule::Custom => "settings_displays.night_until_change",
            NightSchedule::Sunset => "settings_displays.night_until_sunrise",
        })
    };
    let manual_row = list::row(title(cfg.schedule), None, manual.widget());
    let manual_title = first_label(manual_row.upcast_ref());
    let quiet = Rc::new(Cell::new(false));
    {
        let quiet = quiet.clone();
        manual.connect_state_set(move |_, on| {
            if !quiet.get() {
                update_night_shift(|cfg| cfg.set_active(on));
            }
            gtk4::glib::Propagation::Proceed
        });
    }

    let slider = range::new(f64::from(NightShiftConfig::MIN_TEMPERATURE), f64::from(NightShiftConfig::MAX_TEMPERATURE), 100.0);
    // De menos a más cálido: lo más cálido son los kelvin más bajos.
    slider.set_inverted(true);
    slider.set_value(f64::from(cfg.temperature));
    slider.connect_value_changed(|s| {
        let kelvin = s.value().round() as u32;
        update_night_shift(|cfg| cfg.temperature = kelvin);
    });
    let warmth = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).width_request(190).build();
    warmth.append(&slider);
    let ends = GtkBox::builder().build();
    for (text, start) in [("settings_displays.color_temp_less_warm", true), ("settings_displays.color_temp_more_warm", false)] {
        ends.append(&Label::builder().label(t(text)).css_classes(["res-pct-label"]).hexpand(start).xalign(0.0).build());
    }
    warmth.append(&ends);
    let warmth_row = list::row(t("settings_displays.color_temp_title"), Some(t("settings_displays.color_temp_desc")), &warmth);

    sheet.body.append(&rows(&[schedule_row, hours_row.clone(), manual_row, warmth_row]));
    let show_hours = move |schedule| {
        // La fila y la línea que la separa de la de arriba.
        for widget in [Some(hours_row.clone().upcast::<gtk4::Widget>()), hours_row.prev_sibling()].into_iter().flatten() {
            widget.set_visible(schedule == NightSchedule::Custom);
        }
    };
    show_hours(cfg.schedule);
    schedule.connect_changed(move |i| {
        let picked = SCHEDULES[(i as usize).min(2)].0;
        update_night_shift(|cfg| cfg.set_schedule(picked));
        if let Some(label) = &manual_title {
            label.set_label(title(picked));
        }
        quiet.set(true);
        manual.set_active(NightShiftConfig::load().is_active());
        quiet.set(false);
        show_hours(picked);
    });
    sheet.closing_button(t("settings_displays.done_btn"), Pill::Accent);
    sheet.present();
}

fn first_label(widget: &gtk4::Widget) -> Option<Label> {
    if let Some(label) = widget.downcast_ref::<Label>() {
        return Some(label.clone());
    }
    std::iter::successors(widget.first_child(), |w| w.next_sibling()).find_map(|child| first_label(&child))
}
