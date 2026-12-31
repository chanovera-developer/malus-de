//! Ventana principal y ciclo de vida de Reloj (`dev.malus.Clock`).

mod alarms;
mod menu;
mod stopwatch;
mod time_input;
mod timers;
mod world_clock;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use clock_core::model::{StopwatchStyle, Tab, Weekday};
use clock_core::{sound, store};
use gtk4::gdk;
use gtk4::gio::SimpleAction;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, DrawingArea, Label,
    Orientation, Overlay, PackType, Stack, StateFlags, WindowControls, WindowHandle,
};
use libadwaita as adw;
use malus_de_common::config::DisplaysConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::about::{self, About};
use malus_de_ui::glass::GlassPill;
use malus_de_ui::modal::Scrim;
use malus_de_ui::surface::Pill;
use malus_de_ui::tokens::concentric_radius;

use self::alarms::AlarmsView;
use self::menu::{MenuExport, MenuState};
use self::stopwatch::StopwatchView;
use self::timers::{PomodoroPhaseEvent, TimersView};
use self::world_clock::WorldClockView;

pub const APP_ID: &str = "dev.malus.Clock";
const CLOCK_LOGO_SVG: &str = include_str!("../../../../data/icons/clock-logo.svg");

/// Ventana padre y velo (`modal::Scrim`) compartidos para abrir los modales nativos con la
/// animación y recorte squircle del compositor.
#[derive(Clone)]
pub struct ModalParent {
    pub window: ApplicationWindow,
    pub scrim: Scrim,
}

/// Envuelve un botón de acción inferior (`clk-action-btn` de Cronómetro o Temporizadores) con un
/// fondo squircle dibujado en Cairo enlazado al radio de esquinas de las ventanas.
pub fn squircle_action_button(btn: &Button) -> (Overlay, DrawingArea) {
    let bg = DrawingArea::builder()
        .can_target(false)
        .hexpand(false)
        .vexpand(false)
        .build();
    let btn_w = btn.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(b) = btn_w.upgrade() else { return };
        let (wf, hf) = (w as f64, h as f64);
        if wf < 2.0 || hf < 2.0 {
            return;
        }
        let dark = malus_de_ui::glass::widget_is_dark(area);
        let flags = b.state_flags();
        let hover = flags.contains(StateFlags::PRELIGHT);
        let pressed = flags.contains(StateFlags::ACTIVE);
        let disabled = !b.is_sensitive();
        let win_r = DisplaysConfig::current_window_corner_radius();
        let r = concentric_radius(win_r, 14.0, hf);

        malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, r);
        let (rr, gg, bb, aa) = if b.has_css_class("green") {
            if disabled {
                (0.188, 0.820, 0.345, 0.36)
            } else if pressed {
                (0.153, 0.722, 0.294, 1.0)
            } else if hover {
                (0.227, 0.878, 0.388, 1.0)
            } else {
                (0.188, 0.820, 0.345, 1.0)
            }
        } else if b.has_css_class("red") {
            if disabled {
                (1.0, 0.231, 0.188, 0.36)
            } else if pressed {
                (0.878, 0.184, 0.149, 1.0)
            } else if hover {
                (1.0, 0.318, 0.278, 1.0)
            } else {
                (1.0, 0.231, 0.188, 1.0)
            }
        } else if b.has_css_class("orange") {
            if disabled {
                (1.0, 0.584, 0.0, 0.36)
            } else if pressed {
                (0.878, 0.510, 0.0, 1.0)
            } else if hover {
                (1.0, 0.647, 0.149, 1.0)
            } else {
                (1.0, 0.584, 0.0, 1.0)
            }
        } else if dark {
            let a = if disabled {
                0.06
            } else if pressed {
                0.24
            } else if hover {
                0.18
            } else {
                0.12
            };
            (1.0, 1.0, 1.0, a)
        } else {
            let a = if disabled {
                0.04
            } else if pressed {
                0.18
            } else if hover {
                0.13
            } else {
                0.08
            };
            (0.0, 0.0, 0.0, a)
        };
        cr.set_source_rgba(rr, gg, bb, aa);
        let _ = cr.fill();
    });
    {
        let bg_c = bg.clone();
        btn.connect_state_flags_changed(move |_, _| bg_c.queue_draw());
    }
    let ov = Overlay::builder()
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    ov.set_child(Some(&bg));
    ov.add_overlay(btn);
    ov.set_measure_overlay(btn, true);
    (ov, bg)
}

#[derive(Clone)]
enum RingingAlert {
    Alarm {
        title: String,
        sound: String,
        snooze_minutes: Option<u32>,
    },
    Timer {
        title: String,
        sound: String,
        duration_secs: u64,
    },
    Pomodoro {
        title: String,
        subtitle: String,
        sound: String,
        timer_id: u64,
    },
}

pub fn run() -> glib::ExitCode {
    let _ = malus_de_common::config::setup_isolated_session_environment();
    if let Err(err) = adw::init() {
        tracing::warn!("Aviso al inicializar libadwaita: {:?}", err);
    }
    // macOS Reloj utiliza siempre interfaz oscura (como en el video de referencia).
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);

    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &Application) {
    if let Some(win) = app.active_window() {
        win.present();
        return;
    }

    if let Some(display) = gdk::Display::default() {
        malus_de_ui::sidebar_style::install_sidebar_size_sync(&display);
        let css = CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk4::style_context_add_provider_for_display(
            &display,
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
    }

    let data = Rc::new(RefCell::new(store::load()));
    let window = ApplicationWindow::builder()
        .application(app)
        .title(t("clock.app_name"))
        .default_width(780)
        .default_height(620)
        .width_request(640)
        .height_request(480)
        .css_classes(["malus-clock-window"])
        .build();
    window.set_titlebar(Some(&GtkBox::builder().visible(false).build()));

    // Raíz envuelta en Overlay con `modal::Scrim` para el fundido al abrir/cerrar modales.
    let root_overlay = Overlay::new();
    let main_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .hexpand(true)
        .vexpand(true)
        .build();
    let scrim = Scrim::new();
    root_overlay.set_child(Some(&main_col));
    root_overlay.add_overlay(scrim.widget());
    window.set_child(Some(&root_overlay));
    let modal_parent = ModalParent {
        window: window.clone(),
        scrim,
    };

    // ---- Barra superior: semáforo | pestañas centradas Liquid Glass | botón + ----
    let header_overlay = Overlay::new();
    let header_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["clk-header"])
        .build();

    let lights = WindowControls::builder()
        .side(PackType::Start)
        .valign(Align::Center)
        .build();
    header_box.append(&lights);
    header_box.append(&GtkBox::builder().hexpand(true).build());

    let plus_pill = GlassPill::new_box();
    plus_pill.add_css_class("clk-plus-pill");
    let plus_btn = Button::builder()
        .icon_name("list-add-symbolic")
        .has_frame(false)
        .tooltip_text(t("clock.add"))
        .css_classes(["clk-plus-btn"])
        .build();
    plus_pill.append(&plus_btn);
    header_box.append(&plus_pill);

    // Cápsula segmentada de 4 pestañas exactamente centrada en la cabecera
    let tab_pill = GlassPill::new_box();
    tab_pill.add_css_class("clk-tab-pill");
    tab_pill.set_spacing(4);
    tab_pill.set_halign(Align::Center);
    tab_pill.set_valign(Align::Center);

    let tab_keys = [
        (Tab::WorldClock, "clock.tab_world"),
        (Tab::Alarms, "clock.tab_alarms"),
        (Tab::Stopwatch, "clock.tab_stopwatch"),
        (Tab::Timers, "clock.tab_timers"),
    ];
    let mut tab_buttons: Vec<(Tab, Button)> = Vec::new();
    for (tab, key) in tab_keys {
        let b = Button::builder()
            .label(t(key))
            .has_frame(false)
            .css_classes(["clk-tab-btn"])
            .build();
        tab_pill.append(&b);
        tab_buttons.push((tab, b));
    }

    let handle = WindowHandle::builder().child(&header_box).build();
    header_overlay.set_child(Some(&handle));
    header_overlay.add_overlay(&tab_pill);
    main_col.append(&header_overlay);

    // ---- Banner interactivo cuando suena una alarma o temporizador ----
    let ring_bar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["clk-ring-bar"])
        .visible(false)
        .build();
    let ring_text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    let ring_title = Label::builder()
        .xalign(0.0)
        .css_classes(["clk-ring-title"])
        .build();
    let ring_sub = Label::builder()
        .xalign(0.0)
        .css_classes(["clk-ring-sub"])
        .build();
    ring_text_col.append(&ring_title);
    ring_text_col.append(&ring_sub);
    let (ring_alt_pill, ring_alt_btn) = malus_de_ui::button::pill(t("clock.snooze"), Pill::Soft);
    let (ring_stop_pill, ring_stop_btn) = malus_de_ui::button::pill(t("clock.stop"), Pill::Accent);
    ring_bar.append(&ring_text_col);
    ring_bar.append(&ring_alt_pill);
    ring_bar.append(&ring_stop_pill);
    main_col.append(&ring_bar);

    // ---- Contenido de las 4 pestañas ----
    let stack = Stack::builder()
        .hexpand(true)
        .vexpand(true)
        .transition_type(gtk4::StackTransitionType::None)
        .build();
    main_col.append(&stack);

    let on_save: Rc<dyn Fn()> = {
        let data = data.clone();
        Rc::new(move || store::save(&data.borrow()))
    };

    let menu_export = Rc::new(MenuExport::new());
    let sync_menu: Rc<dyn Fn()> = {
        let data = data.clone();
        let menu_export = menu_export.clone();
        Rc::new(move || {
            let d = data.borrow();
            menu_export.set_state(MenuState {
                active_tab: d.active_tab,
                stopwatch_style: d.stopwatch_style,
                recents: d.recent_timers.clone(),
            });
        })
    };

    let active_ring: Rc<RefCell<Option<RingingAlert>>> = Rc::new(RefCell::new(None));
    let show_ring: Rc<dyn Fn(RingingAlert)> = {
        let active_ring = active_ring.clone();
        let ring_bar = ring_bar.clone();
        let ring_title = ring_title.clone();
        let ring_sub = ring_sub.clone();
        let ring_alt_pill = ring_alt_pill.clone();
        let ring_alt_btn = ring_alt_btn.clone();
        let win = window.clone();
        Rc::new(move |alert: RingingAlert| {
            match &alert {
                RingingAlert::Alarm {
                    title,
                    sound: snd,
                    snooze_minutes,
                } => {
                    ring_title.set_label(title);
                    ring_sub.set_label(t("clock.alarm_ringing"));
                    if let Some(m) = snooze_minutes {
                        malus_de_ui::button::set_text(
                            &ring_alt_btn,
                            &tf("clock.snooze_btn", &[("m", &m.to_string())]),
                        );
                        ring_alt_pill.set_visible(true);
                    } else {
                        ring_alt_pill.set_visible(false);
                    }
                    sound::play_ringing(snd);
                    send_desktop_notification(t("clock.app_name"), title);
                }
                RingingAlert::Timer {
                    title,
                    sound: snd,
                    ..
                } => {
                    ring_title.set_label(title);
                    ring_sub.set_label(t("clock.timer_done"));
                    malus_de_ui::button::set_text(&ring_alt_btn, t("clock.repeat_timer"));
                    ring_alt_pill.set_visible(true);
                    sound::play_ringing(snd);
                    send_desktop_notification(t("clock.app_name"), title);
                }
                RingingAlert::Pomodoro {
                    title,
                    subtitle,
                    sound: snd,
                    ..
                } => {
                    ring_title.set_label(title);
                    ring_sub.set_label(subtitle);
                    malus_de_ui::button::set_text(&ring_alt_btn, t("clock.pomodoro_next_phase"));
                    ring_alt_pill.set_visible(true);
                    sound::play_ringing(snd);
                    send_desktop_notification(title, subtitle);
                }
            }
            *active_ring.borrow_mut() = Some(alert);
            ring_bar.set_visible(true);
            win.present();
        })
    };

    let world_view = WorldClockView::new(data.clone(), on_save.clone());
    let alarms_view = AlarmsView::new(data.clone(), on_save.clone(), modal_parent.clone());
    let stopwatch_view = StopwatchView::new(data.borrow().stopwatch_style);
    let timers_view = TimersView::new(
        data.clone(),
        modal_parent.clone(),
        on_save.clone(),
        sync_menu.clone(),
        {
            let show_ring = show_ring.clone();
            Rc::new(move |title, snd, duration_secs| {
                show_ring(RingingAlert::Timer {
                    title,
                    sound: snd,
                    duration_secs,
                });
            })
        },
        {
            let show_ring = show_ring.clone();
            Rc::new(move |ev: PomodoroPhaseEvent| {
                let subtitle = if ev.completed_focus {
                    t("clock.pomodoro_focus_done")
                } else {
                    t("clock.pomodoro_break_done")
                };
                if ev.auto_started {
                    sound::preview(&ev.sound);
                    send_desktop_notification(&ev.next_phase_label, subtitle);
                } else {
                    show_ring(RingingAlert::Pomodoro {
                        title: ev.next_phase_label,
                        subtitle: subtitle.to_string(),
                        sound: ev.sound,
                        timer_id: ev.timer_id,
                    });
                }
            })
        },
    );

    stack.add_named(&world_view.root, Some("world"));
    stack.add_named(&alarms_view.root, Some("alarms"));
    stack.add_named(&stopwatch_view.root, Some("stopwatch"));
    stack.add_named(&timers_view.root, Some("timers"));

    // Programador de posponer alarmas (instante -> alarma temporal)
    let snoozed_alarms: Rc<RefCell<Vec<(Instant, String, String, u32)>>> =
        Rc::new(RefCell::new(Vec::new()));

    {
        let active_ring = active_ring.clone();
        let ring_bar = ring_bar.clone();
        ring_stop_btn.connect_clicked(move |_| {
            sound::stop_all();
            *active_ring.borrow_mut() = None;
            ring_bar.set_visible(false);
        });
    }
    {
        let active_ring = active_ring.clone();
        let ring_bar = ring_bar.clone();
        let timers_view = timers_view.clone();
        let snoozed_alarms = snoozed_alarms.clone();
        ring_alt_btn.connect_clicked(move |_| {
            sound::stop_all();
            ring_bar.set_visible(false);
            let Some(alert) = active_ring.borrow_mut().take() else {
                return;
            };
            match alert {
                RingingAlert::Alarm {
                    title,
                    sound: snd,
                    snooze_minutes: Some(mins),
                } => {
                    let due = Instant::now() + Duration::from_secs(u64::from(mins) * 60);
                    snoozed_alarms.borrow_mut().push((due, title, snd, mins));
                }
                RingingAlert::Timer {
                    title,
                    sound: snd,
                    duration_secs,
                } => {
                    timers_view.start_timer(duration_secs, title, snd);
                }
                RingingAlert::Pomodoro { timer_id, .. } => {
                    timers_view.resume_timer(timer_id);
                }
                _ => {}
            }
        });
    }

    // Cambio de pestaña unificado
    let current_tab = Rc::new(Cell::new(data.borrow().active_tab));
    let tab_buttons = Rc::new(tab_buttons);
    let select_tab: Rc<dyn Fn(Tab)> = {
        let current_tab = current_tab.clone();
        let data = data.clone();
        let stack = stack.clone();
        let plus_pill = plus_pill.clone();
        let tab_pill = tab_pill.clone();
        let tab_buttons = tab_buttons.clone();
        let on_save = on_save.clone();
        let sync_menu = sync_menu.clone();
        Rc::new(move |tab: Tab| {
            current_tab.set(tab);
            data.borrow_mut().active_tab = tab;
            let name = match tab {
                Tab::WorldClock => "world",
                Tab::Alarms => "alarms",
                Tab::Stopwatch => "stopwatch",
                Tab::Timers => "timers",
            };
            stack.set_visible_child_name(name);
            plus_pill.set_visible(tab != Tab::Stopwatch);
            for (t_id, b) in tab_buttons.iter() {
                if *t_id == tab {
                    b.add_css_class("active");
                } else {
                    b.remove_css_class("active");
                }
            }
            tab_pill.queue_draw();
            on_save();
            sync_menu();
        })
    };

    for (tab, btn) in tab_buttons.iter() {
        let select_tab = select_tab.clone();
        let tab = *tab;
        btn.connect_clicked(move |_| select_tab(tab));
    }

    // Acción del botón `+` según pestaña activa
    {
        let current_tab = current_tab.clone();
        let world_view = world_view.clone();
        let alarms_view = alarms_view.clone();
        let timers_view = timers_view.clone();
        let modal_parent = modal_parent.clone();
        plus_btn.connect_clicked(move |btn| match current_tab.get() {
            Tab::WorldClock => world_view.open_city_picker(&modal_parent),
            Tab::Alarms => alarms_view.open_editor(None),
            Tab::Timers => timers_view.open_plus_menu(btn),
            Tab::Stopwatch => {}
        });
    }

    // Acciones globales (menú + atajos)
    fn register_action(app: &Application, name: &str, f: impl Fn() + 'static) {
        let a = SimpleAction::new(name, None);
        a.connect_activate(move |_, _| f());
        app.add_action(&a);
    }
    {
        let win = window.clone();
        register_action(app, "about", move || {
            about::show(
                win.upcast_ref(),
                &About {
                    app_id: APP_ID,
                    title: &tf("clock.menu_about", &[("app", t("clock.app_name"))]),
                    name: t("clock.app_name"),
                    version: &tf("clock.version", &[("v", env!("CARGO_PKG_VERSION"))]),
                    copyright: t("clock.copyright"),
                    logo: CLOCK_LOGO_SVG,
                },
            );
        });
    }
    {
        let win = window.clone();
        register_action(app, "hide", move || win.minimize());
    }
    register_action(app, "hide-others", || {
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::HideOtherWindows,
        );
    });
    {
        let app_c = app.clone();
        let timers_view = timers_view.clone();
        register_action(app, "quit", move || {
            sound::stop_all();
            timers_view.release_focus_if_owned();
            app_c.quit();
        });
    }
    {
        let data = data.clone();
        let timers_view = timers_view.clone();
        let select_tab = select_tab.clone();
        register_action(app, "start-pomodoro", move || {
            select_tab(Tab::Timers);
            let cfg = data.borrow().pomodoro.clone();
            timers_view.start_pomodoro(cfg);
        });
    }
    {
        let win = window.clone();
        register_action(app, "close", move || win.close());
    }
    {
        let win = window.clone();
        register_action(app, "minimize", move || win.minimize());
    }
    {
        let win = window.clone();
        register_action(app, "maximize", move || {
            if win.is_maximized() {
                win.unmaximize();
            } else {
                win.maximize();
            }
        });
    }
    {
        let win = window.clone();
        register_action(app, "present", move || win.present());
    }
    for (name, tab) in [
        ("tab-world", Tab::WorldClock),
        ("tab-alarms", Tab::Alarms),
        ("tab-stopwatch", Tab::Stopwatch),
        ("tab-timers", Tab::Timers),
    ] {
        let select_tab = select_tab.clone();
        register_action(app, name, move || select_tab(tab));
    }
    for (name, st) in [
        ("sw-digital", StopwatchStyle::Digital),
        ("sw-analog", StopwatchStyle::Analog),
    ] {
        let sw = stopwatch_view.clone();
        let data = data.clone();
        let on_save = on_save.clone();
        let sync_menu = sync_menu.clone();
        register_action(app, name, move || {
            data.borrow_mut().stopwatch_style = st;
            sw.set_style(st);
            on_save();
            sync_menu();
        });
    }

    // Acciones de edición estándar (actúan sobre cualquier Entry enfocado)
    for (name, sig) in [
        ("edit-cut", "cut-clipboard"),
        ("edit-copy", "copy-clipboard"),
        ("edit-paste", "paste-clipboard"),
    ] {
        let win = window.clone();
        register_action(app, name, move || {
            if let Some(w) = gtk4::prelude::GtkWindowExt::focus(&win) {
                w.emit_by_name::<()>(sig, &[]);
            }
        });
    }
    {
        let win = window.clone();
        register_action(app, "edit-select-all", move || {
            if let Some(w) = gtk4::prelude::GtkWindowExt::focus(&win) {
                if let Ok(e) = w.downcast::<gtk4::Editable>() {
                    e.select_region(0, -1);
                }
            }
        });
    }

    // Atajos de teclado
    app.set_accels_for_action("app.tab-world", &["<Primary>1"]);
    app.set_accels_for_action("app.tab-alarms", &["<Primary>2"]);
    app.set_accels_for_action("app.tab-stopwatch", &["<Primary>3"]);
    app.set_accels_for_action("app.tab-timers", &["<Primary>4"]);
    app.set_accels_for_action("app.start-pomodoro", &["<Primary>p"]);
    app.set_accels_for_action("app.close", &["<Primary>w"]);
    app.set_accels_for_action("app.minimize", &["<Primary>m"]);
    app.set_accels_for_action("app.quit", &["<Primary>q"]);

    // Barra espaciadora y 'L' en Cronómetro (si no hay un campo de texto enfocado)
    {
        let key = gtk4::EventControllerKey::new();
        let current_tab = current_tab.clone();
        let sw = stopwatch_view.clone();
        let win = window.clone();
        key.connect_key_pressed(move |_, keyval, _, _| {
            if current_tab.get() != Tab::Stopwatch {
                return glib::Propagation::Proceed;
            }
            if gtk4::prelude::GtkWindowExt::focus(&win)
                .is_some_and(|w| w.is::<gtk4::Editable>())
            {
                return glib::Propagation::Proceed;
            }
            match keyval {
                gdk::Key::space => {
                    sw.toggle_start_stop();
                    glib::Propagation::Stop
                }
                gdk::Key::l | gdk::Key::L => {
                    sw.lap_or_reset();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        window.add_controller(key);
    }

    // Exportar menú global
    {
        let data = data.clone();
        let timers_view = timers_view.clone();
        let select_tab = select_tab.clone();
        menu_export.start(
            app,
            Rc::new(move |idx| {
                let rec = data.borrow().recent_timers.get(idx).cloned();
                if let Some(r) = rec {
                    select_tab(Tab::Timers);
                    timers_view.start_timer(r.duration_secs, r.label, r.sound);
                }
            }),
        );
    }

    // Selección inicial
    let initial_tab = data.borrow().active_tab;
    select_tab(initial_tab);

    // Bucle rápido (60 fps cuando hay cronómetro/temporizador activo o reloj mundial visible)
    {
        let current_tab = current_tab.clone();
        let world_view = world_view.clone();
        let stopwatch_view = stopwatch_view.clone();
        let timers_view = timers_view.clone();
        glib::timeout_add_local(Duration::from_millis(33), move || {
            if stopwatch_view.is_running() {
                stopwatch_view.tick();
            }
            if timers_view.has_running() {
                timers_view.tick();
            }
            if current_tab.get() == Tab::WorldClock {
                world_view.tick();
            }
            glib::ControlFlow::Continue
        });
    }

    // Comprobador de alarmas y alarmas pospuestas cada segundo
    {
        let data = data.clone();
        let alarms_view = alarms_view.clone();
        let on_save = on_save.clone();
        let show_ring = show_ring.clone();
        let snoozed_alarms = snoozed_alarms.clone();
        let last_fired: Rc<RefCell<HashMap<u64, i64>>> = Rc::new(RefCell::new(HashMap::new()));
        glib::timeout_add_seconds_local(1, move || {
            let now_inst = Instant::now();
            let due_snoozed: Vec<(String, String, u32)> = {
                let mut list = snoozed_alarms.borrow_mut();
                let mut ready = Vec::new();
                list.retain(|(due, title, snd, mins)| {
                    if *due <= now_inst {
                        ready.push((title.clone(), snd.clone(), *mins));
                        false
                    } else {
                        true
                    }
                });
                ready
            };
            for (title, snd, mins) in due_snoozed {
                show_ring(RingingAlert::Alarm {
                    title,
                    sound: snd,
                    snooze_minutes: Some(mins),
                });
            }

            if let Ok(now) = glib::DateTime::now_local() {
                let minute_key = now.to_unix() / 60;
                let h = now.hour() as u8;
                let m = now.minute() as u8;
                let dow = Weekday::from_glib_dow(now.day_of_week());

                let mut to_disable = Vec::new();
                let mut triggered = Vec::new();
                {
                    let d = data.borrow();
                    let mut fired = last_fired.borrow_mut();
                    for a in &d.alarms {
                        if a.should_ring_at(h, m, dow) && fired.get(&a.id).copied() != Some(minute_key) {
                            fired.insert(a.id, minute_key);
                            let title = if a.label.trim().is_empty() {
                                t("clock.alarm_default_label").to_string()
                            } else {
                                a.label.clone()
                            };
                            triggered.push((
                                title,
                                a.sound.clone(),
                                a.snooze.then_some(a.snooze_minutes),
                            ));
                            if a.repeat.is_empty() {
                                to_disable.push(a.id);
                            }
                        }
                    }
                }
                if !to_disable.is_empty() {
                    {
                        let mut d = data.borrow_mut();
                        for a in &mut d.alarms {
                            if to_disable.contains(&a.id) {
                                a.enabled = false;
                            }
                        }
                    }
                    on_save();
                    alarms_view.rebuild();
                }
                for (title, snd, snooze_minutes) in triggered {
                    show_ring(RingingAlert::Alarm {
                        title,
                        sound: snd,
                        snooze_minutes,
                    });
                }
            }
            glib::ControlFlow::Continue
        });
    }

    // Redibujar cápsulas y tarjetas squircle en vivo al cambiar el radio de esquinas de ventanas.
    {
        let last_r = Cell::new(malus_de_common::config::DisplaysConfig::current_window_corner_radius());
        let win_w = window.downgrade();
        let world_w = Rc::downgrade(&world_view);
        let alarms_w = Rc::downgrade(&alarms_view);
        let sw_w = Rc::downgrade(&stopwatch_view);
        let timers_w = Rc::downgrade(&timers_view);
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let cur = malus_de_common::config::DisplaysConfig::current_window_corner_radius();
            if (cur - last_r.get()).abs() > 0.05 {
                last_r.set(cur);
                if let Some(w) = win_w.upgrade() {
                    malus_de_ui::glass::redraw_pills_in(w.upcast_ref());
                }
                if let Some(v) = world_w.upgrade() {
                    v.queue_redraw_cards();
                }
                if let Some(v) = alarms_w.upgrade() {
                    v.queue_redraw_cards();
                }
                if let Some(v) = sw_w.upgrade() {
                    v.queue_redraw_buttons();
                }
                if let Some(v) = timers_w.upgrade() {
                    v.queue_redraw_cards();
                }
            }
            glib::ControlFlow::Continue
        });
    }

    {
        let timers_view = timers_view.clone();
        window.connect_close_request(move |_| {
            sound::stop_all();
            timers_view.release_focus_if_owned();
            glib::Propagation::Proceed
        });
    }

    window.present();
}

/// Envía una notificación de escritorio estándar (`org.freedesktop.Notifications`) al sonar un
/// temporizador o alarma, idéntico al banner de macOS en la esquina superior derecha.
fn send_desktop_notification(summary: &str, body: &str) {
    let summary = summary.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        let Ok(conn) = zbus::blocking::Connection::session() else {
            return;
        };
        let actions: Vec<&str> = Vec::new();
        let mut hints: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
        hints.insert("desktop-entry", zbus::zvariant::Value::from(APP_ID));
        hints.insert("suppress-sound", zbus::zvariant::Value::from(true));
        let _ = conn.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(APP_ID, 0u32, APP_ID, summary.as_str(), body.as_str(), actions, hints, 6000i32),
        );
    });
}
