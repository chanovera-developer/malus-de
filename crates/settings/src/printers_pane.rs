//! Panel «Impresoras y escáneres»: la impresora y el papel predeterminados, las impresoras y los escáneres
//! que hay y la ficha de cada impresora. Agregar una es cosa de [`crate::printers_add`].

use crate::cups::{self, Printer, Scanner, Service, Snapshot, State};
use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::printers_add;
use crate::sharing::Failure;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{card, note, title, Sheet};
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, Popover};
use malus_de_common::config::{PrintersConfig, LAST_USED_PRINTER, PAPER_SIZES};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::{button, list, popover, surface};
use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;

pub const PRINTERS_PANEL_ID: &str = "printers";

struct Pane {
    window: ApplicationWindow,
    default: Rc<Select>,
    paper: Rc<Select>,
    list: GtkBox,
    add: Button,
    snapshot: RefCell<Snapshot>,
    /// Se está instalando o arrancando CUPS.
    busy: Cell<bool>,
}

/// Nombre de un papel: los que se llaman igual en todas partes van tal cual.
fn paper_name(key: &str) -> &str {
    match key {
        "Letter" => t("settings_printers.paper_letter"),
        "Legal" => "Legal",
        "B5" => "JIS B5",
        "ISOB5" => "B5",
        "Env10" => t("settings_printers.paper_env10"),
        "EnvDL" => t("settings_printers.paper_dl"),
        "Tabloid" => t("settings_printers.paper_tabloid"),
        "12x18" => t("settings_printers.paper_tabloid_extra"),
        "roc16k" => "ROC 16K",
        "EnvChou3" => t("settings_printers.paper_chou3"),
        "SuperB" => t("settings_printers.paper_super_b"),
        same => same,
    }
}

fn state_name(state: State) -> &'static str {
    t(match state {
        State::Idle => "settings_printers.status_idle",
        State::Printing => "settings_printers.status_printing",
        State::Paused => "settings_printers.status_paused",
    })
}

/// «Inactiva · Última utilizada»: el estado y por qué destaca, si destaca.
fn subtitle(printer: &Printer, preference: &str, snapshot: &Snapshot) -> String {
    let state = state_name(printer.state);
    let is = |queue: &Option<String>| queue.as_ref() == Some(&printer.queue);
    if preference == LAST_USED_PRINTER {
        if is(&snapshot.last_used) {
            return format!("{state} · {}", t("settings_printers.last_used"));
        }
    } else if is(&snapshot.default) {
        return format!("{state} · {}", t("settings_printers.is_default"));
    }
    state.to_string()
}

pub fn create_printers_pane(parent: &ApplicationWindow) -> (GtkBox, Rc<dyn Fn()>) {
    let container = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).css_classes(["wifi-content-pane"]).valign(Align::Start).build();

    let papers: Vec<&str> = PAPER_SIZES.iter().map(|(key, _)| paper_name(key)).collect();
    let default = Select::new(&[t("settings_printers.last_used_printer")], 0);
    let paper = Select::new(&papers, PrintersConfig::load().paper_index() as u32);
    let row = |text: &str, select: &Select| list::row(text, None, select.widget());
    container.append(&list::section(
        WIFI_CARD_SQUIRCLE_RADIUS,
        &[row(t("settings_printers.default_printer_label"), &default), row(t("settings_printers.default_paper_label"), &paper)],
    ));

    let list = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["wifi-card-compact"]).build();
    container.append(&card(&list));

    let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(2).build();
    let (add_wrap, add) = button::pill(t("settings_printers.add_printer_btn"), surface::Pill::Soft);
    let (help_wrap, help) = button::help(t("settings_printers.help_tooltip"));
    let help_text = Label::builder().label(t("settings_printers.help_body")).wrap(true).max_width_chars(38).xalign(0.0).build();
    let globe = Popover::new();
    popover::set_content(&globe, &help_text);
    help.set_popover(Some(&globe));
    footer.append(&add_wrap);
    footer.append(&help_wrap);
    container.append(&footer);

    let pane = Rc::new(Pane { window: parent.clone(), default, paper, list, add, snapshot: RefCell::default(), busy: Cell::new(false) });
    pane.show_list(&PrintersConfig::load());

    let me = Rc::downgrade(&pane);
    pane.default.connect_changed(move |index| {
        if let Some(pane) = me.upgrade() {
            pane.default_chosen(index as usize);
        }
    });
    let me = Rc::downgrade(&pane);
    pane.paper.connect_changed(move |index| {
        let (Some(pane), Some((key, _))) = (me.upgrade(), PAPER_SIZES.get(index as usize)) else { return };
        let mut config = PrintersConfig::load();
        config.default_paper_size = key.to_string();
        let _ = config.save();
        let queues: Vec<String> = pane.snapshot.borrow().printers.iter().map(|p| p.queue.clone()).collect();
        in_background(move || cups::set_paper(key, &queues), |()| {});
    });
    let me = Rc::downgrade(&pane);
    pane.add.connect_clicked(move |_| {
        if let Some(pane) = me.upgrade() {
            pane.add_printer();
        }
    });

    pane.refresh();
    (container, Rc::new(move || pane.refresh()))
}

impl Pane {
    fn refresh(self: &Rc<Self>) {
        let pane = Rc::downgrade(self);
        let work = || {
            let preference = PrintersConfig::load().default_printer;
            let mut snapshot = cups::snapshot();
            cups::follow_last_used(&preference, &mut snapshot);
            snapshot
        };
        in_background(work, move |snapshot| {
            let Some(pane) = pane.upgrade() else { return };
            *pane.snapshot.borrow_mut() = snapshot;
            let config = PrintersConfig::load();
            pane.paper.set_selected_silent(config.paper_index() as u32);
            pane.show_default(&config);
            pane.show_list(&config);
        });
    }

    fn show_default(&self, config: &PrintersConfig) {
        let snapshot = self.snapshot.borrow();
        let mut names = vec![t("settings_printers.last_used_printer").to_string()];
        names.extend(snapshot.printers.iter().map(|p| p.name.clone()));
        // Una impresora que ya no está cuenta como «la última utilizada».
        let index = snapshot.printers.iter().position(|p| p.queue == config.default_printer).map_or(0, |i| i + 1);
        self.default.set_items(names, index as u32);
    }

    fn default_chosen(self: &Rc<Self>, index: usize) {
        let queue = index.checked_sub(1).and_then(|i| self.snapshot.borrow().printers.get(i).map(|p| p.queue.clone()));
        let mut config = PrintersConfig::load();
        config.default_printer = queue.clone().unwrap_or_else(|| LAST_USED_PRINTER.to_string());
        let _ = config.save();
        let pane = self.clone();
        in_background(move || queue.iter().for_each(|queue| cups::set_default(queue)), move |()| pane.refresh());
    }

    fn show_list(self: &Rc<Self>, config: &PrintersConfig) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let snapshot = self.snapshot.borrow();
        let mut rows: Vec<gtk4::Widget> = Vec::new();
        for printer in &snapshot.printers {
            rows.push(self.printer_row(printer, &subtitle(printer, &config.default_printer, &snapshot)).upcast());
        }
        rows.extend(snapshot.scanners.iter().map(|scanner| scanner_row(scanner).upcast()));
        if rows.is_empty() {
            let empty = Label::builder().label(t("settings_printers.no_printers_empty")).css_classes(["card-section-sub"]).margin_top(10).margin_bottom(10).build();
            rows.push(empty.upcast());
        }
        for (index, row) in rows.iter().enumerate() {
            if index > 0 {
                self.list.append(&GtkBox::builder().css_classes(["wifi-row-separator"]).hexpand(true).build());
            }
            self.list.append(row);
        }
    }

    fn printer_row(self: &Rc<Self>, printer: &Printer, about: &str) -> Button {
        let row = item_row("printer-symbolic", &printer.name, about);
        row.append(&Image::builder().icon_name("go-next-symbolic").pixel_size(14).valign(Align::Center).build());
        let button = Button::builder().child(&row).has_frame(false).css_classes(["wifi-network-row"]).build();
        let (pane, printer) = (Rc::downgrade(self), printer.clone());
        button.connect_clicked(move |_| {
            if let Some(pane) = pane.upgrade() {
                pane.show_printer(&printer);
            }
        });
        button
    }

    // ---- Agregar ----

    /// Abre la ventana de agregar. Si falta CUPS o está parado, antes hay que ponerlo en marcha.
    fn add_printer(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let pane = self.clone();
        in_background(cups::service, move |service| {
            let (title, body, action) = match service {
                Service::Running => return pane.show_add(),
                Service::Missing => ("settings_printers.install_title", "settings_printers.install_body", "settings_general.sharing_install_btn"),
                Service::Stopped => ("settings_printers.start_title", "settings_printers.start_body", "settings_printers.start_btn"),
            };
            let me = pane.clone();
            show_mac_confirm(&pane.window, t(title), t(body), t(action), surface::Pill::Accent, move || me.start_cups());
        });
    }

    fn start_cups(self: &Rc<Self>) {
        self.set_busy(true);
        let pane = self.clone();
        in_background(cups::install, move |outcome| {
            pane.set_busy(false);
            pane.refresh();
            match outcome {
                Ok(()) => pane.show_add(),
                Err(Failure::Message(text)) => show_mac_alert(&pane.window, t("settings_printers.start_error"), &text),
                Err(_) => {}
            }
        });
    }

    fn set_busy(&self, busy: bool) {
        self.busy.set(busy);
        self.add.set_sensitive(!busy);
        button::set_text(&self.add, t(if busy { "settings_printers.installing" } else { "settings_printers.add_printer_btn" }));
    }

    fn show_add(self: &Rc<Self>) {
        let pane = Rc::downgrade(self);
        printers_add::show(
            &self.window,
            Rc::new(move || {
                if let Some(pane) = pane.upgrade() {
                    pane.refresh();
                }
            }),
        );
    }

    // ---- Ficha de una impresora ----

    fn show_printer(self: &Rc<Self>, printer: &Printer) {
        let sheet = Sheet::new(&self.window, &printer.name, 470);
        let about = subtitle(printer, &PrintersConfig::load().default_printer, &self.snapshot.borrow());
        let head = item_row("printer-symbolic", &printer.name, &about);
        head.remove_css_class("wifi-pref-row");
        sheet.body.append(&head);

        let place = if printer.location.is_empty() { "—" } else { &printer.location };
        let address = Label::builder()
            .label(&printer.uri)
            .tooltip_text(&printer.uri)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(36)
            .css_classes(["mui-row-subtitle"])
            .build();
        let place = Label::builder().label(place).css_classes(["mui-row-subtitle"]).build();
        let queue = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).css_classes(["mui-row"]).build();
        let jobs = note(t("settings_printers.querying_queue"));
        jobs.set_selectable(true);
        queue.append(&title(t("settings_printers.print_queue_label")));
        queue.append(&jobs);
        sheet.body.append(&list::section(
            WIFI_CARD_SQUIRCLE_RADIUS,
            &[
                list::row(t("settings_printers.location"), None, &place),
                list::row(t("settings_printers.connection"), None, &address),
                queue,
            ],
        ));

        let actions = GtkBox::builder().spacing(8).build();
        let action = |key: &str| {
            let (wrap, button) = button::pill(t(key), surface::Pill::Soft);
            actions.append(&wrap);
            button
        };
        let paused = printer.state == State::Paused;
        let test = action("settings_printers.test_page_btn");
        let pause = action(if paused { "settings_printers.resume_btn" } else { "settings_printers.pause_btn" });
        let clear = action("settings_printers.clear_queue_btn");
        sheet.body.append(&actions);
        let answer = note("");
        answer.set_visible(false);
        sheet.body.append(&answer);

        let read_jobs = {
            let (queue, jobs) = (printer.queue.clone(), jobs.downgrade());
            Rc::new(move || {
                let (queue, jobs) = (queue.clone(), jobs.clone());
                in_background(
                    move || cups::jobs(&queue),
                    move |text| {
                        if let Some(jobs) = jobs.upgrade() {
                            jobs.set_label(if text.is_empty() { t("settings_printers.queue_empty") } else { &text });
                        }
                    },
                );
            })
        };
        read_jobs();
        let say = {
            let answer = answer.downgrade();
            Rc::new(move |text: &str| {
                if let Some(answer) = answer.upgrade() {
                    answer.set_label(text);
                    answer.set_visible(true);
                }
            })
        };

        for (button, work, sent, failed) in [
            (&test, cups::print_test_page as fn(&str) -> bool, "settings_printers.test_page_sent", "settings_printers.test_page_error"),
            (&clear, cups::cancel_jobs, "settings_printers.jobs_cancelled", "settings_printers.jobs_error"),
        ] {
            let (queue, say, read_jobs) = (printer.queue.clone(), say.clone(), read_jobs.clone());
            button.connect_clicked(move |button| {
                button.set_sensitive(false);
                let (queue, say, read_jobs, button) = (queue.clone(), say.clone(), read_jobs.clone(), button.clone());
                in_background(
                    move || work(&queue),
                    move |ok| {
                        button.set_sensitive(true);
                        say(t(if ok { sent } else { failed }));
                        read_jobs();
                    },
                );
            });
        }

        // Los dos cambian CUPS: si sale bien se cierra la ficha, que ya no dice la verdad.
        let finish = {
            let (pane, dialog, say) = (self.clone(), sheet.dialog.clone(), say.clone());
            Rc::new(move |outcome: crate::sharing::Outcome| match outcome {
                Ok(()) => {
                    pane.refresh();
                    crate::close_attached_modal(&dialog);
                }
                Err(Failure::Message(text)) => say(&text),
                Err(_) => {}
            })
        };
        let (queue, done) = (printer.queue.clone(), finish.clone());
        pause.connect_clicked(move |_| {
            let (queue, done) = (queue.clone(), done.clone());
            in_background(move || cups::set_paused(&queue, !paused), move |outcome| done(outcome));
        });

        let remove = sheet.left_button(t("settings_printers.remove_printer_btn"));
        let (pane, queue, name) = (self.clone(), printer.queue.clone(), printer.name.clone());
        remove.connect_clicked(move |_| {
            let (queue, done) = (queue.clone(), finish.clone());
            show_mac_confirm(
                &pane.window,
                &tf("settings_printers.remove_title", &[("name", &name)]),
                t("settings_printers.remove_body"),
                t("settings_printers.remove_btn"),
                surface::Pill::Destructive,
                move || {
                    let (queue, done) = (queue.clone(), done.clone());
                    in_background(move || cups::remove(&queue), move |outcome| done(outcome));
                },
            );
        });
        sheet.closing_button(t("settings_printers.done_btn"), surface::Pill::Accent);
        sheet.present();
    }
}

/// Icono, nombre y una línea debajo.
fn item_row(icon: &str, name: &str, about: &str) -> GtkBox {
    let row = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).valign(Align::Center).build();
    row.append(&Image::builder().icon_name(icon).pixel_size(22).valign(Align::Center).build());
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
    for (text, class) in [(name, "wifi-row-title"), (about, "card-section-sub")] {
        texts.append(&Label::builder().label(text).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).css_classes([class]).build());
    }
    row.append(&texts);
    row
}

fn scanner_row(scanner: &Scanner) -> GtkBox {
    let row = item_row("scanner-symbolic", &scanner.name, &tf("settings_printers.scanner_subtitle", &[("id", &scanner.id)]));
    // Vista Previa también importa del escáner, desde su menú Archivo.
    let program = ["simple-scan", "malus-de-preview"].into_iter().find(|p| glib::find_program_in_path(p).is_some());
    if let Some(program) = program {
        let (wrap, open) = button::pill(t("settings_printers.open_scanner_btn"), surface::Pill::Soft);
        wrap.set_valign(Align::Center);
        open.connect_clicked(move |_| {
            let _ = Command::new(program).spawn();
        });
        row.append(&wrap);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subtitle_says_why_a_printer_stands_out() {
        malus_de_common::i18n::set_language(malus_de_common::i18n::Language::Es);
        let printer = |queue: &str| Printer { queue: queue.into(), name: queue.into(), location: String::new(), uri: String::new(), state: State::Idle };
        let snapshot = Snapshot { default: Some("A".into()), last_used: Some("B".into()), ..Snapshot::default() };
        assert_eq!(subtitle(&printer("A"), "A", &snapshot), "Inactiva · Predeterminada");
        assert_eq!(subtitle(&printer("B"), "A", &snapshot), "Inactiva");
        assert_eq!(subtitle(&printer("B"), LAST_USED_PRINTER, &snapshot), "Inactiva · Última utilizada");
        assert_eq!(subtitle(&printer("A"), LAST_USED_PRINTER, &snapshot), "Inactiva");
    }

    #[test]
    fn every_paper_has_its_own_name() {
        malus_de_common::i18n::set_language(malus_de_common::i18n::Language::Es);
        let mut names: Vec<&str> = PAPER_SIZES.iter().map(|(key, _)| paper_name(key)).collect();
        assert_eq!((names[0], names[4], names[13]), ("Carta (EE.UU.)", "JIS B5", "Súper B/A3"));
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PAPER_SIZES.len());
    }
}
