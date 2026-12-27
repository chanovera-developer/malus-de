//! Modales de Barra de menús: opciones del reloj (con su voz) y de la batería.

use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, Label, Orientation, SizeGroup, SizeGroupMode};
use malus_de_common::config::MenuBarConfig;
use malus_de_common::i18n::{current_language, t, Language};
use malus_de_common::speech::{self, Voice};
use malus_de_ui::{button, range, select, surface};
use std::cell::RefCell;
use std::rc::Rc;

use crate::menubar_pane::{build_dropdown_row, build_switch_row, hairline, save_menubar_and_reload};
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;

type SharedConfig = Rc<RefCell<MenuBarConfig>>;

/// Modal sin título, con el contenido, una línea de lado a lado y «Listo».
struct Sheet {
    dialog: gtk4::Window,
    outer: GtkBox,
    body: GtkBox,
}

impl Sheet {
    fn new(parent: &impl IsA<gtk4::Window>, width: i32) -> Self {
        let dialog = gtk4::Window::builder()
            .transient_for(parent)
            .destroy_with_parent(true)
            .modal(true)
            .resizable(false)
            .decorated(false)
            .default_width(width)
            .build();
        let body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .margin_top(20)
            .margin_bottom(20)
            .margin_start(20)
            .margin_end(20)
            .build();
        let outer = GtkBox::builder().orientation(Orientation::Vertical).build();
        outer.append(&body);
        Self { dialog, outer, body }
    }

    fn section(&self, title: &str) {
        let first = self.body.first_child().is_none();
        self.body.append(
            &Label::builder()
                .label(title)
                .css_classes(["wifi-section-title"])
                .xalign(0.0)
                .margin_top(if first { 0 } else { 12 })
                .build(),
        );
    }

    fn card(&self, rows: &[&GtkBox]) {
        let card = GtkBox::builder().orientation(Orientation::Vertical).build();
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                card.append(&hairline());
            }
            card.append(*row);
        }
        self.body.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
    }

    fn present(self, parent: &impl IsA<gtk4::Window>) {
        let line = hairline();
        line.set_margin_start(0);
        line.set_margin_end(0);
        self.outer.append(&line);
        let (done, done_btn) = button::pill(t("settings_menubar.btn_done"), surface::Pill::Accent);
        done.set_halign(Align::End);
        done.set_margin_top(16);
        done.set_margin_bottom(16);
        done.set_margin_end(20);
        let dialog = self.dialog.clone();
        done_btn.connect_clicked(move |_| crate::close_attached_modal(&dialog));
        self.outer.append(&done);
        self.dialog.set_child(Some(&self.outer));
        crate::present_attached_modal(&self.dialog, parent);
    }
}

fn change(cfg: &SharedConfig, edit: impl FnOnce(&mut MenuBarConfig)) {
    let mut cfg = cfg.borrow_mut();
    edit(&mut cfg);
    save_menubar_and_reload(&cfg);
}

fn switch_row(
    cfg: &SharedConfig,
    title: &str,
    get: fn(&MenuBarConfig) -> bool,
    set: fn(&mut MenuBarConfig, bool),
) -> GtkBox {
    let initial = get(&cfg.borrow());
    let cfg = cfg.clone();
    build_switch_row(title, initial, move |on| change(&cfg, |c| set(c, on))).0
}

pub fn open_clock_options(parent: &ApplicationWindow, cfg: &SharedConfig) {
    let sheet = Sheet::new(parent, 520);

    sheet.section(t("settings_menubar.clock_section_date"));
    sheet.card(&[
        &switch_row(
            cfg,
            t("settings_menubar.clock_show_date"),
            |c| c.clock_show_date != 2,
            |c, on| c.clock_show_date = if on { 1 } else { 2 },
        ),
        &switch_row(
            cfg,
            t("settings_menubar.clock_show_dow"),
            |c| c.clock_show_day_of_week,
            |c, on| c.clock_show_day_of_week = on,
        ),
    ]);

    sheet.section(t("settings_menubar.clock_section_time"));
    let am_pm = switch_row(
        cfg,
        t("settings_menubar.clock_am_pm"),
        |c| c.clock_show_am_pm,
        |c, on| c.clock_show_am_pm = on,
    );
    let flash = switch_row(
        cfg,
        t("settings_menubar.clock_flash_sep"),
        |c| c.clock_flash_separators,
        |c, on| c.clock_flash_separators = on,
    );
    let seconds = switch_row(
        cfg,
        t("settings_menubar.clock_seconds"),
        |c| c.clock_show_seconds,
        |c, on| c.clock_show_seconds = on,
    );
    // Solo tienen efecto en el reloj de cifras, y «a. m./p. m.» en el de 12 horas.
    let enable: Rc<dyn Fn()> = {
        let (cfg, am_pm, flash, seconds) = (cfg.clone(), am_pm.clone(), flash.clone(), seconds.clone());
        Rc::new(move || {
            let cfg = cfg.borrow();
            am_pm.set_sensitive(!cfg.clock_analog && !cfg.clock_24h);
            am_pm.set_tooltip_text(cfg.clock_24h.then(|| t("settings_menubar.clock_am_pm_24h")));
            flash.set_sensitive(!cfg.clock_analog);
            seconds.set_sensitive(!cfg.clock_analog);
        })
    };
    enable();
    sheet.card(&[&style_row(cfg, enable), &am_pm, &flash, &seconds]);
    announce_section(&sheet, cfg);
    sheet.present(parent);
}

fn row(title: &str) -> GtkBox {
    let row = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    row
}

fn style_row(cfg: &SharedConfig, changed: Rc<dyn Fn()>) -> GtkBox {
    let row = row(t("settings_menubar.clock_style"));
    let digital = CheckButton::with_label(t("settings_menubar.clock_digital"));
    let analog = CheckButton::with_label(t("settings_menubar.clock_analog"));
    analog.set_group(Some(&digital));
    if cfg.borrow().clock_analog {
        analog.set_active(true);
    } else {
        digital.set_active(true);
    }
    let cfg = cfg.clone();
    analog.connect_toggled(move |radio| {
        change(&cfg, |c| c.clock_analog = radio.is_active());
        changed();
    });
    for radio in [&digital, &analog] {
        radio.add_css_class("macos-radio");
        radio.set_valign(Align::Center);
        row.append(radio);
    }
    row
}

/// «Pronunciar la hora», con su intervalo y su voz.
fn announce_section(sheet: &Sheet, cfg: &SharedConfig) {
    let voices: Rc<RefCell<Vec<Voice>>> = Rc::default();

    let (interval, _) = build_dropdown_row(
        t("settings_menubar.clock_interval"),
        &[
            t("settings_menubar.clock_every_hour"),
            t("settings_menubar.clock_every_half"),
            t("settings_menubar.clock_every_quarter"),
        ],
        usize::from(cfg.borrow().clock_announce_interval),
        {
            let cfg = cfg.clone();
            move |i| change(&cfg, |c| c.clock_announce_interval = i as u8)
        },
    );

    let voice = row(t("settings_menubar.clock_voice"));
    voice.set_spacing(6);
    voice.append(&voice_selector(cfg, &voices));
    let info = button::info(t("settings_menubar.clock_voice_info"));
    let dialog = sheet.dialog.clone();
    info.connect_clicked(move |_| {
        crate::close_attached_modal(&dialog);
        crate::navigate_to_panel("a11y-spoken");
    });
    voice.append(&info);

    let (customize, customize_btn) =
        button::pill(t("settings_menubar.clock_customize_voice"), surface::Pill::Soft);
    customize.set_halign(Align::End);
    {
        let (dialog, cfg) = (sheet.dialog.clone(), cfg.clone());
        customize_btn.connect_clicked(move |_| open_voice_options(&dialog, &cfg));
    }

    let enable: Rc<dyn Fn(bool)> = {
        let (interval, voice, btn) = (interval.clone(), voice.clone(), customize_btn.clone());
        Rc::new(move |on| {
            interval.set_sensitive(on);
            voice.set_sensitive(on);
            btn.set_sensitive(on);
        })
    };
    enable(cfg.borrow().clock_announce);
    let (announce, _) = {
        let (cfg, initial) = (cfg.clone(), cfg.borrow().clock_announce);
        build_switch_row(t("settings_menubar.clock_announce"), initial, move |on| {
            change(&cfg, |c| c.clock_announce = on);
            enable(on);
        })
    };
    sheet.card(&[&announce, &interval, &voice]);
    sheet.body.append(&customize);

    // Las voces tardan en listarse. Sin ninguna no hay con qué decir la hora.
    let announce = announce.downgrade();
    glib::spawn_future_local(async move {
        let found = gtk4::gio::spawn_blocking(|| speech::voices(&["es", "en"])).await.unwrap_or_default();
        if let (true, Some(row)) = (found.is_empty(), announce.upgrade()) {
            row.set_sensitive(false);
            row.set_tooltip_text(Some(t("settings_menubar.clock_no_voices")));
        }
        voices.replace(found);
    });
}

/// Selector de voz: la del sistema y las instaladas, por idioma y con el de Malus DE primero.
fn voice_selector(cfg: &SharedConfig, voices: &Rc<RefCell<Vec<Voice>>>) -> Button {
    let shown = |voice: &str| match voice {
        "" => t("settings_menubar.clock_voice_system").to_string(),
        name => name.to_string(),
    };
    let value = Label::new(Some(&shown(&cfg.borrow().clock_voice)));
    let trigger = select::trigger(None, &value, select::Size::Regular);
    let (cfg, voices) = (cfg.clone(), voices.clone());
    trigger.connect_clicked(move |anchor| {
        let current = cfg.borrow().clock_voice.clone();
        let menu = select::Menu::new(false);
        let option = |name: &str| {
            let (cfg, value, picked) = (cfg.clone(), value.clone(), name.to_string());
            menu.append_option(&shown(name), None, name == current, move || {
                value.set_label(&shown(&picked));
                change(&cfg, |c| c.clock_voice = picked.clone());
                say_now(&cfg.borrow());
            });
        };
        option("");
        let languages = match current_language() {
            Language::En => [("en", "settings_menubar.voices_en"), ("es", "settings_menubar.voices_es")],
            _ => [("es", "settings_menubar.voices_es"), ("en", "settings_menubar.voices_en")],
        };
        for (code, heading) in languages {
            let voices = voices.borrow();
            let mut of_language = voices.iter().filter(|v| v.language.split('-').next() == Some(code)).peekable();
            if of_language.peek().is_none() {
                continue;
            }
            menu.append_separator();
            menu.append_heading(t(heading));
            for voice in of_language {
                option(&voice.name);
            }
        }
        menu.popup(anchor, &value);
    });
    trigger
}

/// Dice la hora actual con la voz elegida, de muestra.
fn say_now(cfg: &MenuBarConfig) {
    let Ok(now) = glib::DateTime::now_local() else { return };
    let text = speech::spoken_time(now.hour() as u32, now.minute() as u32);
    if let Err(err) = speech::say(&text, &cfg.clock_voice, cfg.clock_voice_rate, cfg.clock_voice_volume) {
        tracing::warn!("No se pudo probar la voz: {err}");
    }
}

/// «Personalizar voz…»: velocidad, volumen y una muestra.
fn open_voice_options(parent: &gtk4::Window, cfg: &SharedConfig) {
    let sheet = Sheet::new(parent, 420);
    // Los rótulos de cada lado comparten ancho, y así los dos rangos quedan en columna.
    let (starts, ends) = (SizeGroup::new(SizeGroupMode::Horizontal), SizeGroup::new(SizeGroupMode::Horizontal));
    let slider = |title: &str, (slow, fast): (&str, &str), initial: i32, set: fn(&mut MenuBarConfig, i32)| {
        let row = row(title);
        let scale = range::new(-100.0, 100.0, 5.0);
        scale.set_width_request(170);
        scale.set_valign(Align::Center);
        scale.set_value(f64::from(initial));
        let cfg = cfg.clone();
        scale.connect_value_changed(move |s| change(&cfg, |c| set(c, s.value().round() as i32)));
        let end = |text: &str, xalign: f32, group: &SizeGroup| {
            let label =
                Label::builder().label(text).xalign(xalign).valign(Align::Center).css_classes(["card-section-sub"]).build();
            group.add_widget(&label);
            label
        };
        row.append(&end(slow, 1.0, &starts));
        row.append(&scale);
        row.append(&end(fast, 0.0, &ends));
        row
    };
    let (rate, volume) = (cfg.borrow().clock_voice_rate, cfg.borrow().clock_voice_volume);
    sheet.card(&[
        &slider(
            t("settings_menubar.voice_rate"),
            (t("settings_menubar.voice_slow"), t("settings_menubar.voice_fast")),
            rate,
            |c, v| c.clock_voice_rate = v,
        ),
        &slider(
            t("settings_menubar.voice_volume"),
            (t("settings_menubar.voice_quiet"), t("settings_menubar.voice_loud")),
            volume,
            |c, v| c.clock_voice_volume = v,
        ),
    ]);
    let (listen, listen_btn) = button::pill(t("settings_menubar.voice_listen"), surface::Pill::Soft);
    listen.set_halign(Align::End);
    let cfg = cfg.clone();
    listen_btn.connect_clicked(move |_| say_now(&cfg.borrow()));
    sheet.body.append(&listen);
    sheet.present(parent);
}

pub fn open_battery_options(parent: &ApplicationWindow, cfg: &SharedConfig) {
    let sheet = Sheet::new(parent, 520);
    sheet.section(t("settings_menubar.battery_section_options"));
    let percentage = switch_row(
        cfg,
        t("settings_menubar.battery_show_pct"),
        |c| c.battery_show_percentage,
        |c, on| c.battery_show_percentage = on,
    );
    let (mode, _) = build_dropdown_row(
        t("settings_menubar.battery_energy_mode"),
        &[t("settings_menubar.battery_mode_always"), t("settings_menubar.battery_mode_active")],
        usize::from(cfg.borrow().battery_energy_mode),
        {
            let cfg = cfg.clone();
            move |i| change(&cfg, |c| c.battery_energy_mode = i as u8)
        },
    );
    sheet.card(&[&percentage, &mode]);
    sheet.present(parent);
}
