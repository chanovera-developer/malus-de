//! Cuándo se activa solo un perfil de Enfoque y qué cambia mientras dura.

use crate::focus_pane::{mode_badge, nav_row, switch_row, texts, Page};
use crate::focus_sheets::app_of;
use crate::screentime_pane::{app_image, card_of, clock, row_button, weekday_letter, weekday_name};
use crate::screentime_schedule::TimeField;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{card, note, title, Sheet, INSET};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Overlay, PolicyType, ScrolledWindow, Widget};
use malus_de_common::focus::{FocusModeConfig, Trigger, When};
use malus_de_common::i18n::{t, tf};
use malus_de_common::usage::App;
use malus_de_common::wifi::saved_networks;
use malus_de_ui::select::Select;
use malus_de_ui::surface::Pill;
use malus_de_ui::tokens::radius;
use malus_de_ui::{button, list, paint, shape};
use std::cell::Cell;
use std::rc::Rc;

type Days = [bool; 7];

// ---- Horarios --------------------------------------------------------------------------------

/// «Entre semana», «lun, mié y vie».
fn days_text(days: &Days) -> String {
    match days {
        [true, true, true, true, true, true, true] => t("settings_focus.every_day").into(),
        [false, true, true, true, true, true, false] => t("settings_focus.weekdays").into(),
        [true, false, false, false, false, false, true] => t("settings_focus.weekend").into(),
        _ => {
            let names: Vec<String> = (0..7).filter(|d| days[usize::from(*d)]).map(weekday_name).collect();
            let text = names.join(", ");
            let mut letters = text.chars();
            letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
        }
    }
}

/// El dibujo de un horario, lo que dice y lo que explica debajo.
fn describe(when: &When) -> (&'static str, String, String) {
    match when {
        When::Time { start, end, days } => ("focus-time-symbolic", format!("{} – {}", clock(*start), clock(*end)), days_text(days)),
        When::Network { name } => ("focus-place-symbolic", tf("settings_focus.place_row", &[("name", name)]), String::new()),
        When::App { app } => {
            ("focus-app-symbolic", tf("settings_focus.app_row", &[("app", &app_of(app).name)]), String::new())
        }
        When::Smart => ("focus-smart-symbolic", t("settings_focus.smart_schedule").into(), t("settings_focus.smart_row").into()),
    }
}

pub(crate) fn rows(page: &Page, mode: &FocusModeConfig) -> Vec<Button> {
    let row = |(index, trigger): (usize, &Trigger)| {
        let (icon, title, about) = describe(&trigger.when);
        let state = if trigger.enabled { "" } else { t("settings_focus.state_off") };
        let here = page.clone();
        nav_row(Some(&mode_badge(icon, "purple", 24)), &title, &about, state, move || match here.mode().schedules.get(index).cloned() {
            Some(Trigger { when: When::Time { .. }, .. }) => show_time(&here, Some(index)),
            Some(trigger) => show_trigger(&here, index, &trigger),
            None => {}
        })
    };
    mode.schedules.iter().enumerate().map(row).collect()
}

/// Añade un horario, si no estaba ya.
fn add(page: &Page, when: When) {
    page.update_mode(|mode| {
        if !mode.schedules.iter().any(|trigger| trigger.when == when) {
            mode.schedules.push(Trigger::new(when));
        }
    });
}

fn remove(page: &Page, index: usize) {
    page.update_mode(|mode| {
        if index < mode.schedules.len() {
            mode.schedules.remove(index);
        }
    });
}

/// Elegir de qué depende un horario nuevo.
pub(crate) fn show_kinds(page: &Page) {
    let sheet = Sheet::new(&page.window, t("settings_focus.schedule_title"), 440);
    sheet.body.append(&title(t("settings_focus.schedule_title")));
    sheet.body.append(&note(t("settings_focus.schedule_about")));
    let row = |icon: &str, name: &str, about: &str, act: fn(&Page)| -> Widget {
        let (here, dialog) = (page.clone(), sheet.dialog.clone());
        let row = nav_row(Some(&mode_badge(icon, "purple", 28)), t(name), t(about), "", move || {
            crate::close_attached_modal(&dialog);
            act(&here);
        });
        row.upcast()
    };
    let time = row("focus-time-symbolic", "settings_focus.time", "settings_focus.time_example", |page| show_time(page, None));
    let place = row("focus-place-symbolic", "settings_focus.place", "settings_focus.place_example", show_places);
    let app = row("focus-app-symbolic", "settings_focus.app", "settings_focus.app_example", show_app);
    sheet.body.append(&card_of(&[&time, &place, &app]));
    if !page.mode().schedules.iter().any(|trigger| trigger.when == When::Smart) {
        let smart = row("focus-smart-symbolic", "settings_focus.smart_schedule", "settings_focus.smart_example", |page| add(page, When::Smart));
        sheet.body.append(&card_of(&[&smart]));
    }
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    sheet.present();
}

/// Los días como un solo control: cada letra es un interruptor.
fn day_segments(days: &Rc<Cell<Days>>, changed: impl Fn(Days) + 'static) -> Overlay {
    let changed = Rc::new(changed);
    let track = DrawingArea::builder().can_target(false).build();
    let state = days.clone();
    track.set_draw_func(move |area, cr, w, h| {
        let (w, h, days) = (f64::from(w), f64::from(h), state.get());
        shape::squircle(cr, 0.0, 0.0, w, h, radius::BUTTON);
        cr.clip();
        let (accent, ink) = (paint::theme_accent(area), paint::foreground(area));
        for (at, on) in days.iter().enumerate() {
            let color = if *on { accent } else { ink.with_alpha(0.08) };
            cr.set_source_rgba(color.r, color.g, color.b, color.a);
            cr.rectangle(w * at as f64 / 7.0, 0.0, w / 7.0, h);
            let _ = cr.fill();
        }
        for at in 1..7 {
            let line = if days[at - 1] && days[at] { (1.0, 1.0, 1.0, 0.35) } else { (ink.r, ink.g, ink.b, 0.12) };
            cr.set_source_rgba(line.0, line.1, line.2, line.3);
            cr.rectangle((w * at as f64 / 7.0).round() - 0.5, h * 0.22, 1.0, h * 0.56);
            let _ = cr.fill();
        }
    });
    paint::repaint_on_accent_change(&track);
    let row = GtkBox::builder().homogeneous(true).height_request(24).build();
    for day in 0..7u8 {
        let at = usize::from(day);
        let label = Label::new(Some(weekday_letter(day)));
        let button = Button::builder().child(&label).has_frame(false).width_request(32).tooltip_text(weekday_name(day)).css_classes(["mui-button", "focus-day"]).build();
        let mark = |button: &Button, on: bool| if on { button.add_css_class("on") } else { button.remove_css_class("on") };
        mark(&button, days.get()[at]);
        let (days, track, changed) = (days.clone(), track.clone(), changed.clone());
        button.connect_clicked(move |button| {
            let mut now = days.get();
            now[at] = !now[at];
            days.set(now);
            mark(button, now[at]);
            track.queue_draw();
            changed(now);
        });
        row.append(&button);
    }
    let whole = Overlay::builder().child(&track).valign(Align::Center).build();
    whole.add_overlay(&row);
    whole.set_measure_overlay(&row, true);
    whole
}

/// Un horario por horas; sin `index`, uno nuevo.
fn show_time(page: &Page, index: Option<usize>) {
    let mode = page.mode();
    let known = index.and_then(|index| mode.schedules.get(index).cloned());
    let text = t(if index.is_some() { "settings_focus.schedule_edit" } else { "settings_focus.time" });
    let sheet = Sheet::new(&page.window, text, 470);
    sheet.body.append(&title(text));
    sheet.body.append(&note(&tf("settings_focus.time_about", &[("name", mode.display_name())])));

    let enabled = Rc::new(Cell::new(known.as_ref().is_none_or(|trigger| trigger.enabled)));
    let (start, end, days) = match known.map(|trigger| trigger.when) {
        Some(When::Time { start, end, days }) => (start, end, days),
        _ => (9 * 60, 17 * 60, [true; 7]),
    };
    if index.is_some() {
        let on = enabled.clone();
        let row = switch_row(t("settings_focus.schedule_on"), None, enabled.get(), move |now| on.set(now));
        sheet.body.append(&card_of(&[row.upcast_ref()]));
    }
    let (start, end, days) = (TimeField::new(start), TimeField::new(end), Rc::new(Cell::new(days)));
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t("settings_focus.done"), Pill::Accent);
    let button = ok.clone();
    let segments = day_segments(&days, move |now| button.set_sensitive(now.contains(&true)));
    let rows = [
        list::row(t("settings_focus.start"), None, &start.root),
        list::row(t("settings_focus.end"), None, &end.root),
        list::row(t("settings_focus.repeat"), None, &segments),
    ];
    sheet.body.append(&card_of(&rows.iter().map(|row| row.upcast_ref()).collect::<Vec<_>>()));
    if let Some(index) = index {
        remove_button(&sheet, page, index);
    }
    let (here, dialog) = (page.clone(), sheet.dialog.clone());
    ok.connect_clicked(move |_| {
        let when = When::Time { start: start.minute(), end: end.minute(), days: days.get() };
        match index {
            Some(index) => here.update_mode(|mode| {
                if let Some(trigger) = mode.schedules.get_mut(index) {
                    *trigger = Trigger { enabled: enabled.get(), when };
                }
            }),
            None => add(&here, when),
        }
        crate::close_attached_modal(&dialog);
    });
    sheet.present();
}

fn remove_button(sheet: &Sheet, page: &Page, index: usize) {
    let (here, dialog) = (page.clone(), sheet.dialog.clone());
    sheet.left_button(t("settings_focus.schedule_remove")).connect_clicked(move |_| {
        remove(&here, index);
        crate::close_attached_modal(&dialog);
    });
}

/// Un horario que no es una hora: solo se puede parar o quitar.
fn show_trigger(page: &Page, index: usize, trigger: &Trigger) {
    let sheet = Sheet::new(&page.window, t("settings_focus.schedule_edit"), 440);
    sheet.body.append(&title(t("settings_focus.schedule_edit")));
    let (icon, name, about) = describe(&trigger.when);
    let row = list::empty_row();
    row.set_spacing(9);
    row.append(&mode_badge(icon, "purple", 28));
    row.append(&texts(&name, &about));
    let here = page.clone();
    let on = switch_row(t("settings_focus.schedule_on"), None, trigger.enabled, move |on| {
        here.update_mode(|mode| {
            if let Some(trigger) = mode.schedules.get_mut(index) {
                trigger.enabled = on;
            }
        });
    });
    sheet.body.append(&card_of(&[row.upcast_ref(), on.upcast_ref()]));
    remove_button(&sheet, page, index);
    sheet.closing_button(t("settings_focus.done"), Pill::Accent);
    sheet.present();
}

/// Hoja para elegir una cosa de una lista, que se cierra al pulsarla.
fn show_choices(page: &Page, name: &str, about: &str, choices: Vec<(GtkBox, When)>, empty: &str) {
    let sheet = Sheet::new(&page.window, name, 440);
    sheet.body.append(&title(name));
    sheet.body.append(&note(about));
    let column = GtkBox::builder().orientation(Orientation::Vertical).build();
    if choices.is_empty() {
        column.append(&Label::builder().label(empty).css_classes(["mui-row-subtitle"]).margin_top(24).margin_bottom(24).build());
    }
    let many = choices.len() > 8;
    for (at, (row, when)) in choices.into_iter().enumerate() {
        if at > 0 {
            column.append(&gtk4::Separator::builder().css_classes(["mui-separator"]).margin_start(INSET).margin_end(INSET).build());
        }
        let (here, dialog) = (page.clone(), sheet.dialog.clone());
        column.append(&row_button(&row, move || {
            add(&here, when.clone());
            crate::close_attached_modal(&dialog);
        }));
    }
    let scroller = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).child(&column).propagate_natural_height(true).build();
    if many {
        scroller.set_height_request(330);
    }
    sheet.body.append(&card(&scroller));
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    sheet.present();
}

fn show_app(page: &Page) {
    let row = |app: App| {
        let row = GtkBox::builder().spacing(11).build();
        row.append(&app_image(&app.icon, 24));
        row.append(&texts(&app.name, ""));
        (row, When::App { app: app.key })
    };
    let about = tf("settings_focus.app_about", &[("name", page.mode().display_name())]);
    show_choices(page, t("settings_focus.app"), &about, App::all().into_iter().map(row).collect(), "");
}

fn show_places(page: &Page) {
    let page = page.clone();
    in_background(saved_networks, move |networks| {
        let row = |name: String| {
            let row = GtkBox::builder().spacing(11).build();
            row.append(&gtk4::Image::builder().icon_name("network-wireless-symbolic").pixel_size(16).build());
            row.append(&texts(&name, ""));
            (row, When::Network { name })
        };
        let about = tf("settings_focus.place_about", &[("name", page.mode().display_name())]);
        show_choices(&page, t("settings_focus.place"), &about, networks.into_iter().map(row).collect(), t("settings_focus.place_none"));
    });
}

// ---- Filtros -----------------------------------------------------------------------------------

/// Algo que cambia mientras dura un enfoque.
struct Filter {
    icon: &'static str,
    color: &'static str,
    name: &'static str,
    about: &'static str,
    is_on: fn(&FocusModeConfig) -> bool,
    set: fn(&mut FocusModeConfig, bool),
}

const FILTERS: [Filter; 4] = [
    Filter {
        icon: "focus-look-symbolic",
        color: "blue",
        name: "settings_focus.look",
        about: "settings_focus.look_about",
        is_on: |mode| mode.dark.is_some(),
        set: |mode, on| mode.dark = on.then_some(true),
    },
    Filter {
        icon: "focus-power-symbolic",
        color: "orange",
        name: "settings_focus.power",
        about: "settings_focus.power_about",
        is_on: |mode| mode.power_saver,
        set: |mode, on| mode.power_saver = on,
    },
    Filter {
        icon: "focus-badges-symbolic",
        color: "red",
        name: "settings_focus.dock",
        about: "settings_focus.dock_about",
        is_on: |mode| mode.silence_badges,
        set: |mode, on| mode.silence_badges = on,
    },
    Filter {
        icon: "focus-lock-symbolic",
        color: "indigo",
        name: "settings_focus.lock",
        about: "settings_focus.lock_about",
        is_on: |mode| mode.dim_lock_screen,
        set: |mode, on| mode.dim_lock_screen = on,
    },
];

pub(crate) fn filter_rows(page: &Page, mode: &FocusModeConfig) -> Vec<GtkBox> {
    let row = |filter: &'static Filter| {
        let row = list::empty_row();
        row.set_spacing(9);
        row.append(&mode_badge(filter.icon, filter.color, 24));
        // En la apariencia, lo que se elige ya lo dice el selector.
        row.append(&texts(t(filter.name), if mode.dark.is_some() && filter.name == "settings_focus.look" { "" } else { t(filter.about) }));
        if let Some(dark) = mode.dark.filter(|_| filter.name == "settings_focus.look") {
            let select = Select::new(&[t("settings_focus.look_light"), t("settings_focus.look_dark")], u32::from(dark));
            let here = page.clone();
            select.connect_changed(move |index| here.change_mode(|mode| mode.dark = Some(index == 1)));
            let holder = GtkBox::builder().css_classes(["wifi-compact-dropdown"]).valign(Align::Center).build();
            holder.append(select.widget());
            row.append(&holder);
        }
        let remove = button::icon("window-close-symbolic", t("settings_focus.filter_remove"));
        remove.set_valign(Align::Center);
        let here = page.clone();
        remove.connect_clicked(move |_| here.update_mode(|mode| (filter.set)(mode, false)));
        row.append(&remove);
        row
    };
    FILTERS.iter().filter(|filter| (filter.is_on)(mode)).map(row).collect()
}

pub(crate) fn show_filters(page: &Page) {
    let mode = page.mode();
    let sheet = Sheet::new(&page.window, t("settings_focus.filter_sheet"), 440);
    sheet.body.append(&title(t("settings_focus.filter_sheet")));
    sheet.body.append(&note(&tf("settings_focus.filter_sheet_about", &[("name", mode.display_name())])));
    let row = |filter: &'static Filter| -> Widget {
        let (here, dialog) = (page.clone(), sheet.dialog.clone());
        let row = nav_row(Some(&mode_badge(filter.icon, filter.color, 28)), t(filter.name), t(filter.about), "", move || {
            here.update_mode(|mode| (filter.set)(mode, true));
            crate::close_attached_modal(&dialog);
        });
        row.upcast()
    };
    let rows: Vec<Widget> = FILTERS.iter().filter(|filter| !(filter.is_on)(&mode)).map(row).collect();
    if rows.is_empty() {
        sheet.body.append(&note(t("settings_focus.filter_all")));
    } else {
        sheet.body.append(&card_of(&rows.iter().collect::<Vec<_>>()));
    }
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    sheet.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_filter_can_be_added_and_removed() {
        let mut mode = FocusModeConfig::default();
        for filter in &FILTERS {
            assert!(!(filter.is_on)(&mode));
            (filter.set)(&mut mode, true);
            assert!((filter.is_on)(&mode));
        }
        assert_eq!(mode.dark, Some(true));
        FILTERS.iter().for_each(|filter| (filter.set)(&mut mode, false));
        assert_eq!(mode, FocusModeConfig::default());
    }

    #[test]
    fn some_days_are_listed_with_a_capital() {
        let text = days_text(&[false, true, false, true, false, false, false]);
        assert!(text.contains(", ") && text.chars().next().is_some_and(char::is_uppercase), "{text}");
        assert_eq!(days_text(&[true; 7]), t("settings_focus.every_day"));
    }
}
