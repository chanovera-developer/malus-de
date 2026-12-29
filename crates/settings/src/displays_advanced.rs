//! La hoja «Avanzado» de Pantallas: resoluciones en lista, escala exacta e igualar tamaños por
//! densidad de píxeles.

use std::cell::Cell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Entry, EventControllerFocus, Orientation, Overlay};
use malus_de_common::config::DisplaysConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list};

use crate::displays_pane::{friendly_display_name, save_displays_and_reload};
use crate::sharing_sheets::{heading, note, rows, Sheet};

/// «153», «153 %» o «1.53» → 1.53.
fn parse_scale(text: &str) -> Option<f64> {
    let value: f64 = text.trim().trim_end_matches('%').trim().replace(',', ".").parse().ok()?;
    let value = if value > 4.0 { value / 100.0 } else { value };
    (value > 0.0).then(|| (value.clamp(0.5, 3.0) * 10000.0).round() / 10000.0)
}

fn percent(scale: f64) -> String {
    let text = format!("{:.1}", scale * 100.0);
    format!("{}%", text.strip_suffix(".0").unwrap_or(&text))
}

/// `[ − | 153 % | + ]`
struct Stepper {
    root: Overlay,
    entry: Entry,
    down: Button,
    up: Button,
}

impl Stepper {
    fn new() -> Self {
        let row = GtkBox::builder().height_request(24).css_classes(["scale-stepper-shell"]).build();
        let side = |label: &str, tip: &str, class: &str| {
            Button::builder()
                .label(label)
                .has_frame(false)
                .tooltip_text(t(tip))
                .css_classes(["disp-stepper-inner-btn", class])
                .width_request(22)
                .height_request(22)
                .build()
        };
        let down = side("−", "settings_displays.scale_down_tip", "disp-stepper-left");
        let up = side("+", "settings_displays.scale_up_tip", "disp-stepper-right");
        let entry = Entry::builder()
            .width_chars(7)
            .max_width_chars(7)
            .height_request(22)
            .xalign(0.5)
            .css_classes(["scale-input-entry", "users-field"])
            .build();
        row.append(&down);
        row.append(&entry);
        row.append(&up);
        // Sin marco al recibir el foco: solo aparece el cursor.
        let root = surface::card(&row, 7.0, 0.05, 0.12);
        root.set_valign(Align::Center);
        Self { root, entry, down, up }
    }
}

/// `selected` es la pantalla elegida en la sección, y `refresh` la vuelve a leer entera.
pub(crate) fn show(window: &ApplicationWindow, selected: usize, refresh: Rc<dyn Fn()>) {
    let cfg = DisplaysConfig::load();
    let sheet = Sheet::new(window, t("settings_displays.advanced_title"), 500);

    let as_list = MacSwitch::new(cfg.show_resolutions_as_list);
    {
        let refresh = refresh.clone();
        as_list.connect_state_set(move |_, on| {
            let mut cfg = DisplaysConfig::load();
            cfg.show_resolutions_as_list = on;
            save_displays_and_reload(&cfg);
            refresh();
            gtk4::glib::Propagation::Proceed
        });
    }
    sheet.body.append(&rows(&[list::row(t("settings_displays.show_res_as_list"), None, as_list.widget())]));

    if let Some(output) = cfg.outputs.get(selected) {
        sheet.body.append(&heading(&tf("settings_displays.scale_of", &[("name", &friendly_display_name(output))])));
        let stepper = Rc::new(Stepper::new());
        let exact = list::row(t("settings_displays.exact_scale"), Some(t("settings_displays.scaled_res_warning")), &stepper.root);
        sheet.body.append(&rows(&[exact]));

        // Igualar por densidad solo tiene sentido entre dos.
        let linked = MacSwitch::new(cfg.linked_physical_1to1);
        let presets = [
            (1, button::pill(t("settings_displays.truesize_preset_1"), Pill::Soft)),
            (2, button::pill(t("settings_displays.truesize_preset_2"), Pill::Soft)),
        ];
        let ruler = note("");
        if cfg.outputs.len() > 1 {
            let choices = GtkBox::builder().spacing(8).build();
            for (_, (wrap, _)) in &presets {
                choices.append(wrap);
            }
            let detail = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).css_classes(["mui-row"]).build();
            detail.append(&choices);
            detail.append(&ruler);
            sheet.body.append(&rows(&[
                list::row(t("settings_displays.truesize_title"), Some(t("settings_displays.truesize_desc")), linked.widget()),
                detail,
            ]));
        }

        let quiet = Rc::new(Cell::new(false));
        let update: Rc<dyn Fn()> = {
            let (stepper, linked, ruler, quiet) = (stepper.clone(), linked.clone(), ruler.clone(), quiet.clone());
            let buttons = presets.each_ref().map(|(preset, (_, button))| (*preset, button.clone()));
            Rc::new(move || {
                let cfg = DisplaysConfig::load();
                if let Some(output) = cfg.outputs.get(selected) {
                    stepper.entry.set_text(&percent(output.scale));
                }
                quiet.set(true);
                linked.set_active(cfg.linked_physical_1to1);
                quiet.set(false);
                let active = cfg.current_linked_preset();
                for (preset, button) in &buttons {
                    if active == Some(*preset) {
                        button.add_css_class("truesize-preset-btn-active");
                    } else {
                        button.remove_css_class("truesize-preset-btn-active");
                    }
                }
                ruler.set_label(&physical_ruler(&cfg));
            })
        };
        update();

        // Cada cambio se guarda, se aplica y se vuelve a leer, aquí y en la sección.
        let change: Rc<dyn Fn(&dyn Fn(&mut DisplaysConfig))> = {
            let update = update.clone();
            Rc::new(move |edit| {
                let mut cfg = DisplaysConfig::load();
                edit(&mut cfg);
                save_displays_and_reload(&cfg);
                refresh();
                update();
            })
        };
        let apply_text: Rc<dyn Fn()> = {
            let (stepper, change, update) = (stepper.clone(), change.clone(), update.clone());
            Rc::new(move || {
                let now = DisplaysConfig::load().outputs.get(selected).map(|o| o.scale);
                match parse_scale(&stepper.entry.text()) {
                    Some(scale) if now.is_some_and(|now| percent(now) != percent(scale)) => {
                        change(&|cfg| cfg.set_output_scale_independent(selected, scale));
                    }
                    _ => update(),
                }
            })
        };
        {
            let apply_text = apply_text.clone();
            stepper.entry.connect_activate(move |_| apply_text());
        }
        let focus = EventControllerFocus::new();
        focus.connect_enter({
            let entry = stepper.entry.downgrade();
            move |_| {
                // Al entrar se elige todo, para escribir encima. Después del clic, que mueve el cursor.
                let entry = entry.clone();
                gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                    if let Some(entry) = entry.upgrade() {
                        entry.select_region(0, -1);
                    }
                });
            }
        });
        focus.connect_leave(move |_| apply_text());
        stepper.entry.add_controller(focus);
        for (button, delta) in [(&stepper.down, -5.0), (&stepper.up, 5.0)] {
            let change = change.clone();
            button.connect_clicked(move |_| {
                change(&|cfg| {
                    let Some(output) = cfg.outputs.get(selected) else { return };
                    let next = (output.scale * 100.0 + delta).round().clamp(50.0, 300.0) / 100.0;
                    cfg.set_output_scale_independent(selected, next);
                });
            });
        }
        {
            let change = change.clone();
            linked.connect_state_set(move |_, on| {
                if !quiet.get() {
                    change(&|cfg| {
                        cfg.linked_physical_1to1 = on;
                        if !on {
                            cfg.recalculate_layout();
                        } else if cfg.current_linked_preset().is_none() {
                            cfg.apply_linked_preset(1);
                        } else {
                            cfg.apply_1to1_link();
                        }
                    });
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        for (preset, (_, button)) in presets {
            let change = change.clone();
            button.connect_clicked(move |_| change(&|cfg| cfg.apply_linked_preset(preset)));
        }
    }

    sheet.closing_button(t("settings_displays.done_btn"), Pill::Accent);
    sheet.present();
}

/// Lo que miden 100 puntos en las dos primeras pantallas.
fn physical_ruler(cfg: &DisplaysConfig) -> String {
    let [a, b, ..] = cfg.outputs.as_slice() else { return String::new() };
    let (Some(ppi_a), Some(ppi_b)) = (a.ppi(), b.ppi()) else {
        return t("settings_displays.truesize_missing_edid").to_string();
    };
    let millimetres = |scale: f64, ppi: f64| format!("{:.1}", 100.0 * scale / ppi * 25.4);
    tf(
        "settings_displays.truesize_ruler",
        &[
            ("mm0", &millimetres(a.scale, ppi_a)),
            ("conn0", &a.connector),
            ("pct0", &format!("{:.0}", a.scale * 100.0)),
            ("mm1", &millimetres(b.scale, ppi_b)),
            ("conn1", &b.connector),
            ("pct1", &format!("{:.0}", b.scale * 100.0)),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_are_read_as_percent_or_factor() {
        assert_eq!(parse_scale("153"), Some(1.53));
        assert_eq!(parse_scale(" 153,5 % "), Some(1.535));
        assert_eq!(parse_scale("1.75"), Some(1.75));
        assert_eq!(parse_scale("900"), Some(3.0));
        assert_eq!(parse_scale("0"), None);
        assert_eq!(parse_scale("mucho"), None);
    }

    #[test]
    fn whole_percents_have_no_decimals() {
        assert_eq!(percent(1.75), "175%");
        assert_eq!(percent(1.525), "152.5%");
    }
}
