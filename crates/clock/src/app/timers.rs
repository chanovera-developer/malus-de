//! Pestaña «Temporizadores»: múltiples temporizadores simultáneos, modo Pomodoro cíclico
//! integrado con sincronización automática de «No molestar», barra lateral con activos
//! (anillo circular en miniatura + pausa/reanudar) y «Recientes», gran anillo a 60 fps
//! con hora de finalización, selector de duración/Pomodoro y menú `+`.

use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use clock_core::model::{
    format_duration_long, format_duration_short, format_timer_compact, format_timer_countdown,
    sound_index, sound_label, ActiveTimer, ClockData, PomodoroConfig, PomodoroPhase,
    PomodoroSession, SOUNDS, TIMER_PRESETS_SECS,
};
use clock_core::sound;
use gtk4::cairo;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, Entry, EventControllerMotion, Grid, Label,
    Orientation, Overlay, PolicyType, PositionType, ScrolledWindow, Stack, Window,
};
use malus_de_common::config::{DisplaysConfig, MenuBarConfig};
use malus_de_common::focus::{FocusConfig, DO_NOT_DISTURB};
use malus_de_common::i18n::{t, tf};
use malus_de_common::is_spanish_locale;
use malus_de_ui::bubble::{self, Bubble};
use malus_de_ui::select::Select;
use malus_de_ui::tokens::{concentric_radius, radius};

use super::squircle_action_button;
use super::time_input::{TimeInput, TimeMode, TimeSize};
use super::ModalParent;

const ORANGE: (f64, f64, f64) = (1.0, 0.584, 0.0);
const GREEN: (f64, f64, f64) = (0.188, 0.820, 0.345);

/// Evento emitido cuando termina una fase de Pomodoro.
pub struct PomodoroPhaseEvent {
    pub timer_id: u64,
    pub sound: String,
    pub completed_focus: bool,
    pub next_phase_label: String,
    pub auto_started: bool,
}

pub struct TimersView {
    pub root: GtkBox,
    sidebar_wrap: GtkBox,
    sidebar_list: GtkBox,
    main_stack: Stack,
    // Selector de modo dentro del picker ("timer" | "pomodoro")
    picker_mode_stack: Stack,
    mode_timer_btn: Button,
    mode_pomo_btn: Button,
    // Panel picker — temporizador normal
    picker_time: Rc<TimeInput>,
    picker_label: Entry,
    picker_sound: Rc<RefCell<String>>,
    picker_sound_sel: Rc<Select>,
    picker_start: Button,
    // Panel picker — Pomodoro
    pomo_chip_classic: Button,
    pomo_chip_deep: Button,
    pomo_chip_sprint: Button,
    pomo_focus_val: Label,
    pomo_short_val: Label,
    pomo_long_val: Label,
    pomo_cycles_val: Label,
    pomo_sound_sel: Rc<Select>,
    pomo_today_lbl: Label,
    pomo_bgs: Vec<DrawingArea>,
    // Panel anillo activo
    ring_area: DrawingArea,
    ring_phase_lbl: Label,
    ring_eta: Label,
    ring_time: Label,
    ring_label: Entry,
    ring_label_wrap: Overlay,
    ring_dots: DrawingArea,
    ring_sound_sel: Rc<Select>,
    ring_pause: Button,
    ring_pause_bg: DrawingArea,
    ring_skip_wrap: Overlay,
    action_bgs: Vec<DrawingArea>,
    updating_ring_controls: Cell<bool>,
    // Estado
    data: Rc<RefCell<ClockData>>,
    active: Rc<RefCell<Vec<ActiveTimer>>>,
    selected_id: Cell<Option<u64>>,
    focus_owned_by_pomodoro: Cell<bool>,
    row_slots: RefCell<Vec<SidebarTimerSlot>>,
    row_bgs: RefCell<Vec<DrawingArea>>,
    modal_parent: ModalParent,
    on_save: Rc<dyn Fn()>,
    on_recents_changed: Rc<dyn Fn()>,
    on_finished: Rc<dyn Fn(String, String, u64)>,
    on_pomodoro_phase: Rc<dyn Fn(PomodoroPhaseEvent)>,
}

struct SidebarTimerSlot {
    id: u64,
    time_lbl: Label,
    ring: DrawingArea,
}

fn today_local_day() -> i64 {
    glib::DateTime::now_local()
        .map(|dt| (dt.to_unix() + dt.utc_offset().as_seconds()).div_euclid(86_400))
        .unwrap_or(0)
}

fn pomodoro_phase_title(p: &PomodoroSession) -> String {
    match p.phase {
        PomodoroPhase::Focus => tf(
            "clock.pomodoro_focus_cycle",
            &[
                ("n", &p.cycle.to_string()),
                ("total", &p.config.cycles_before_long.to_string()),
            ],
        ),
        PomodoroPhase::ShortBreak => t("clock.pomodoro_short_break").to_string(),
        PomodoroPhase::LongBreak => t("clock.pomodoro_long_break").to_string(),
    }
}

fn timer_accent(tm: &ActiveTimer) -> (f64, f64, f64) {
    if tm.pomodoro.as_ref().is_some_and(|p| p.phase.is_break()) {
        GREEN
    } else {
        ORANGE
    }
}

fn wrap_squircle_step_btn(btn: &Button) -> (Overlay, DrawingArea) {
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
        let hover = flags.contains(gtk4::StateFlags::PRELIGHT);
        let pressed = flags.contains(gtk4::StateFlags::ACTIVE);
        let win_r = DisplaysConfig::current_window_corner_radius();
        let card_r = concentric_radius(win_r, 14.0, 68.0);
        let r = (card_r - 10.0).clamp(5.0, wf.min(hf) * 0.46);
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, r);
        if pressed {
            cr.set_source_rgba(ORANGE.0, ORANGE.1, ORANGE.2, 0.46);
        } else if hover {
            cr.set_source_rgba(ORANGE.0, ORANGE.1, ORANGE.2, 0.30);
        } else if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
        }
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

fn build_stepper(title: &str, init_text: &str) -> (Overlay, Label, Button, Button, Vec<DrawingArea>) {
    let wrap = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .halign(Align::Fill)
        .hexpand(true)
        .css_classes(["clk-pomo-step"])
        .build();
    wrap.append(
        &Label::builder()
            .label(title)
            .halign(Align::Center)
            .css_classes(["clk-hms-caption"])
            .build(),
    );
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    let minus = Button::builder()
        .label("−")
        .has_frame(false)
        .halign(Align::Start)
        .valign(Align::Center)
        .css_classes(["clk-step-btn"])
        .build();
    let val = Label::builder()
        .label(init_text)
        .width_chars(3)
        .hexpand(true)
        .halign(Align::Center)
        .css_classes(["clk-pomo-step-val"])
        .build();
    let plus = Button::builder()
        .label("+")
        .has_frame(false)
        .halign(Align::End)
        .valign(Align::Center)
        .css_classes(["clk-step-btn"])
        .build();
    let (minus_ov, minus_bg) = wrap_squircle_step_btn(&minus);
    let (plus_ov, plus_bg) = wrap_squircle_step_btn(&plus);
    row.append(&minus_ov);
    row.append(&val);
    row.append(&plus_ov);
    wrap.append(&row);

    let card_bg = DrawingArea::builder()
        .can_target(false)
        .hexpand(true)
        .vexpand(false)
        .build();
    card_bg.set_draw_func(|area, cr, w, h| {
        let (wf, hf) = (w as f64, h as f64);
        if wf < 4.0 || hf < 4.0 {
            return;
        }
        let dark = malus_de_ui::glass::widget_is_dark(area);
        let win_r = DisplaysConfig::current_window_corner_radius();
        let r = concentric_radius(win_r, 14.0, hf);
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, r);
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.06);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.055);
        }
        let _ = cr.fill();
        malus_de_ui::shape::squircle(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, (r - 0.5).max(0.0));
        if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.075);
        }
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });

    let card_ov = Overlay::builder()
        .hexpand(true)
        .halign(Align::Fill)
        .build();
    card_ov.set_child(Some(&card_bg));
    card_ov.add_overlay(&wrap);
    card_ov.set_measure_overlay(&wrap, true);

    (card_ov, val, minus, plus, vec![card_bg, minus_bg, plus_bg])
}

impl TimersView {
    pub fn new(
        data: Rc<RefCell<ClockData>>,
        modal_parent: ModalParent,
        on_save: Rc<dyn Fn()>,
        on_recents_changed: Rc<dyn Fn()>,
        on_finished: Rc<dyn Fn(String, String, u64)>,
        on_pomodoro_phase: Rc<dyn Fn(PomodoroPhaseEvent)>,
    ) -> Rc<Self> {
        let spanish = is_spanish_locale();

        let root = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .hexpand(true)
            .vexpand(true)
            .build();

        // Barra lateral izquierda (visible cuando hay activos o recientes)
        let sidebar_list = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .build();
        let sidebar_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .vexpand(true)
            .child(&sidebar_list)
            .build();
        let sidebar_wrap = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["clk-timer-sidebar"])
            .visible(false)
            .build();
        sidebar_wrap.append(&sidebar_scroll);

        // Panel derecho: Stack entre "picker" y "active"
        let main_stack = Stack::builder()
            .hexpand(true)
            .vexpand(true)
            .build();

        // --- Vista "picker" con selector Temporizador | Pomodoro ---
        let picker_page = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .margin_bottom(22)
            .build();

        let mode_switch = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(2)
            .halign(Align::Center)
            .margin_top(14)
            .css_classes(["clk-pomo-switch"])
            .build();
        let mode_timer_btn = Button::builder()
            .label(t("clock.timer_default_label"))
            .has_frame(false)
            .css_classes(["clk-pomo-mode", "active"])
            .build();
        let mode_pomo_btn = Button::builder()
            .label(t("clock.pomodoro"))
            .has_frame(false)
            .css_classes(["clk-pomo-mode"])
            .build();
        mode_switch.append(&mode_timer_btn);
        mode_switch.append(&mode_pomo_btn);

        let picker_mode_stack = Stack::builder()
            .hexpand(true)
            .vexpand(true)
            .transition_type(gtk4::StackTransitionType::None)
            .build();

        // Subvista 1: Temporizador clásico
        let picker_center = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .halign(Align::Center)
            .valign(Align::Center)
            .vexpand(true)
            .build();

        let captions = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .homogeneous(true)
            .width_request(280)
            .halign(Align::Center)
            .build();
        for key in ["clock.hours", "clock.minutes", "clock.seconds"] {
            captions.append(
                &Label::builder()
                    .label(t(key))
                    .halign(Align::Center)
                    .css_classes(["clk-hms-caption"])
                    .build(),
            );
        }

        let init_secs = data.borrow().last_timer_secs.max(1);
        let init_h = ((init_secs / 3600).min(23)) as u8;
        let init_m = ((init_secs % 3600) / 60) as u8;
        let init_s = (init_secs % 60) as u8;
        let picker_time = TimeInput::new(TimeMode::Duration, TimeSize::Large, [init_h, init_m, init_s]);

        let picker_label = Entry::builder()
            .placeholder_text(t("clock.timer_default_label"))
            .hexpand(true)
            .css_classes(["clk-field-entry"])
            .build();
        let picker_label_wrap = malus_de_ui::field::wrap(&picker_label, Some(radius::FIELD));
        picker_label_wrap.set_width_request(202);
        picker_label_wrap.set_halign(Align::Center);

        let sound_labels: Vec<&str> = SOUNDS.iter().map(|s| sound_label(s.id, spanish)).collect();
        let init_sound = data.borrow().last_timer_sound.clone();
        let picker_sound = Rc::new(RefCell::new(init_sound.clone()));
        let picker_sound_sel = Select::wide(&sound_labels, sound_index(&init_sound) as u32);
        let picker_sound_wrap = GtkBox::builder()
            .width_request(196)
            .halign(Align::Center)
            .build();
        picker_sound_wrap.append(picker_sound_sel.widget());

        picker_center.append(&captions);
        picker_center.append(&picker_time.widget);
        picker_center.append(&picker_label_wrap);
        picker_center.append(&picker_sound_wrap);
        picker_mode_stack.add_named(&picker_center, Some("timer"));

        // Subvista 2: Pomodoro integrado
        let pomo_cfg = data.borrow().pomodoro.clone();
        let pomo_center = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .halign(Align::Center)
            .valign(Align::Center)
            .vexpand(true)
            .build();

        let chips_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::Center)
            .build();
        let pomo_chip_classic = Button::builder()
            .label(t("clock.pomodoro_classic"))
            .has_frame(false)
            .css_classes(["clk-pomo-chip"])
            .build();
        let pomo_chip_deep = Button::builder()
            .label(t("clock.pomodoro_deep"))
            .has_frame(false)
            .css_classes(["clk-pomo-chip"])
            .build();
        let pomo_chip_sprint = Button::builder()
            .label(t("clock.pomodoro_sprint"))
            .has_frame(false)
            .css_classes(["clk-pomo-chip"])
            .build();
        chips_row.append(&pomo_chip_classic);
        chips_row.append(&pomo_chip_deep);
        chips_row.append(&pomo_chip_sprint);

        let steppers_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .homogeneous(true)
            .spacing(8)
            .halign(Align::Center)
            .build();
        let mut pomo_bgs = Vec::new();
        let (focus_box, pomo_focus_val, focus_minus, focus_plus, bgs0) =
            build_stepper(t("clock.pomodoro_focus"), &format!("{}m", pomo_cfg.focus_minutes));
        let (short_box, pomo_short_val, short_minus, short_plus, bgs1) =
            build_stepper(t("clock.pomodoro_short_break"), &format!("{}m", pomo_cfg.short_break_minutes));
        let (long_box, pomo_long_val, long_minus, long_plus, bgs2) =
            build_stepper(t("clock.pomodoro_long_break"), &format!("{}m", pomo_cfg.long_break_minutes));
        let (cycles_box, pomo_cycles_val, cycles_minus, cycles_plus, bgs3) =
            build_stepper(t("clock.pomodoro_cycles"), &pomo_cfg.cycles_before_long.to_string());
        pomo_bgs.extend(bgs0);
        pomo_bgs.extend(bgs1);
        pomo_bgs.extend(bgs2);
        pomo_bgs.extend(bgs3);
        steppers_row.append(&focus_box);
        steppers_row.append(&short_box);
        steppers_row.append(&long_box);
        steppers_row.append(&cycles_box);

        let pomo_sound_sel = Select::wide(&sound_labels, sound_index(&pomo_cfg.sound) as u32);
        let pomo_sound_wrap = GtkBox::builder()
            .width_request(240)
            .halign(Align::Center)
            .build();
        pomo_sound_wrap.append(pomo_sound_sel.widget());

        let pomo_checks = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .halign(Align::Center)
            .build();
        let dnd_check = malus_de_ui::checkbox::new(t("clock.pomodoro_enable_dnd"), pomo_cfg.enable_focus_mode);
        let auto_check = malus_de_ui::checkbox::new(t("clock.pomodoro_auto_advance"), pomo_cfg.auto_advance);
        pomo_checks.append(&dnd_check);
        pomo_checks.append(&auto_check);

        let today_count = data.borrow().pomodoros_today(today_local_day());
        let pomo_today_lbl = Label::builder()
            .label(tf("clock.pomodoro_today", &[("n", &today_count.to_string())]))
            .halign(Align::Center)
            .css_classes(["clk-pomo-today"])
            .build();

        pomo_center.append(&chips_row);
        pomo_center.append(&steppers_row);
        pomo_center.append(&pomo_sound_wrap);
        pomo_center.append(&pomo_checks);
        pomo_center.append(&pomo_today_lbl);
        picker_mode_stack.add_named(&pomo_center, Some("pomodoro"));

        let picker_foot = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(16)
            .halign(Align::Center)
            .build();
        let picker_cancel = Button::builder()
            .label(t("common.cancel"))
            .has_frame(false)
            .sensitive(false)
            .css_classes(["clk-action-btn", "neutral"])
            .build();
        let picker_start = Button::builder()
            .label(t("clock.start"))
            .has_frame(false)
            .css_classes(["clk-action-btn", "green"])
            .build();
        let (picker_cancel_wrap, picker_cancel_bg) = squircle_action_button(&picker_cancel);
        let (picker_start_wrap, picker_start_bg) = squircle_action_button(&picker_start);
        picker_foot.append(&picker_cancel_wrap);
        picker_foot.append(&picker_start_wrap);

        picker_page.append(&mode_switch);
        picker_page.append(&picker_mode_stack);
        picker_page.append(&picker_foot);
        main_stack.add_named(&picker_page, Some("picker"));

        // --- Vista "active" (anillo grande naranja o verde) ---
        let active_page = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .margin_bottom(22)
            .build();
        let ring_overlay = Overlay::builder()
            .halign(Align::Center)
            .valign(Align::Center)
            .vexpand(true)
            .build();
        let ring_area = DrawingArea::builder()
            .content_width(292)
            .content_height(292)
            .build();
        ring_overlay.set_child(Some(&ring_area));

        let ring_inner = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(5)
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        let ring_phase_lbl = Label::builder()
            .label("")
            .halign(Align::Center)
            .visible(false)
            .css_classes(["clk-pomo-phase"])
            .build();
        let ring_eta = Label::builder()
            .label("")
            .halign(Align::Center)
            .css_classes(["clk-ring-eta"])
            .build();
        let ring_time = Label::builder()
            .label("00:00")
            .halign(Align::Center)
            .css_classes(["clk-ring-countdown"])
            .build();
        let ring_label = Entry::builder()
            .placeholder_text(t("clock.timer_default_label"))
            .hexpand(true)
            .css_classes(["clk-field-entry", "clk-ring-field"])
            .build();
        let ring_label_wrap = malus_de_ui::field::wrap(&ring_label, Some(radius::FIELD));
        ring_label_wrap.set_width_request(164);
        ring_label_wrap.set_halign(Align::Center);
        let ring_dots = DrawingArea::builder()
            .content_width(140)
            .content_height(16)
            .halign(Align::Center)
            .visible(false)
            .build();
        let ring_sound_sel = Select::wide(&sound_labels, 0);
        let ring_sound_wrap = GtkBox::builder()
            .width_request(158)
            .halign(Align::Center)
            .build();
        ring_sound_wrap.append(ring_sound_sel.widget());

        ring_inner.append(&ring_phase_lbl);
        ring_inner.append(&ring_eta);
        ring_inner.append(&ring_time);
        ring_inner.append(&ring_label_wrap);
        ring_inner.append(&ring_dots);
        ring_inner.append(&ring_sound_wrap);
        ring_overlay.add_overlay(&ring_inner);

        let active_foot = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(14)
            .halign(Align::Center)
            .build();
        let ring_cancel = Button::builder()
            .label(t("common.cancel"))
            .has_frame(false)
            .css_classes(["clk-action-btn", "neutral"])
            .build();
        let ring_skip = Button::builder()
            .label(t("clock.pomodoro_skip"))
            .has_frame(false)
            .css_classes(["clk-action-btn", "neutral"])
            .build();
        let ring_pause = Button::builder()
            .label(t("clock.pause"))
            .has_frame(false)
            .css_classes(["clk-action-btn", "orange"])
            .build();
        let (ring_cancel_wrap, ring_cancel_bg) = squircle_action_button(&ring_cancel);
        let (ring_skip_wrap, ring_skip_bg) = squircle_action_button(&ring_skip);
        ring_skip_wrap.set_visible(false);
        let (ring_pause_wrap, ring_pause_bg) = squircle_action_button(&ring_pause);
        active_foot.append(&ring_cancel_wrap);
        active_foot.append(&ring_skip_wrap);
        active_foot.append(&ring_pause_wrap);
        let action_bgs = vec![
            picker_cancel_bg,
            picker_start_bg,
            ring_cancel_bg,
            ring_skip_bg,
            ring_pause_bg.clone(),
        ];

        active_page.append(&ring_overlay);
        active_page.append(&active_foot);
        main_stack.add_named(&active_page, Some("active"));

        root.append(&sidebar_wrap);
        root.append(&main_stack);

        let active = Rc::new(RefCell::new(Vec::new()));
        let view = Rc::new(Self {
            root,
            sidebar_wrap,
            sidebar_list,
            main_stack,
            picker_mode_stack,
            mode_timer_btn,
            mode_pomo_btn,
            picker_time,
            picker_label,
            picker_sound,
            picker_sound_sel,
            picker_start,
            pomo_chip_classic,
            pomo_chip_deep,
            pomo_chip_sprint,
            pomo_focus_val,
            pomo_short_val,
            pomo_long_val,
            pomo_cycles_val,
            pomo_sound_sel,
            pomo_today_lbl,
            pomo_bgs,
            ring_area,
            ring_phase_lbl,
            ring_eta,
            ring_time,
            ring_label,
            ring_label_wrap,
            ring_dots,
            ring_sound_sel,
            ring_pause,
            ring_pause_bg,
            ring_skip_wrap,
            action_bgs,
            updating_ring_controls: Cell::new(false),
            data,
            active,
            selected_id: Cell::new(None),
            focus_owned_by_pomodoro: Cell::new(false),
            row_slots: RefCell::new(Vec::new()),
            row_bgs: RefCell::new(Vec::new()),
            modal_parent,
            on_save,
            on_recents_changed,
            on_finished,
            on_pomodoro_phase,
        });

        // Dibujo del anillo grande
        {
            let weak = Rc::downgrade(&view);
            view.ring_area.set_draw_func(move |area, cr, w, h| {
                let dark = malus_de_ui::glass::widget_is_dark(area);
                let (prog, accent) = weak
                    .upgrade()
                    .and_then(|v| v.selected_timer())
                    .map(|t| (t.progress(), timer_accent(&t)))
                    .unwrap_or((0.0, ORANGE));
                draw_progress_ring(cr, w as f64, h as f64, 5.5, prog, accent, dark);
            });
        }

        // Dibujo de puntos de ciclo Pomodoro dentro del anillo
        {
            let weak = Rc::downgrade(&view);
            view.ring_dots.set_draw_func(move |_area, cr, w, h| {
                let Some(tm) = weak.upgrade().and_then(|v| v.selected_timer()) else {
                    return;
                };
                let Some(p) = tm.pomodoro.as_ref() else {
                    return;
                };
                let total = p.config.cycles_before_long.clamp(1, 8) as usize;
                let filled = p.cycle.clamp(1, total as u32) as usize;
                let accent = timer_accent(&tm);
                draw_cycle_dots(cr, w as f64, h as f64, total, filled, p.phase.is_break(), accent);
            });
        }

        // Selector de modo Temporizador | Pomodoro
        {
            let weak = Rc::downgrade(&view);
            view.mode_timer_btn.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.set_picker_mode("timer");
                }
            });
        }
        {
            let weak = Rc::downgrade(&view);
            view.mode_pomo_btn.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.set_picker_mode("pomodoro");
                }
            });
        }

        // Chips de presets Pomodoro
        for (btn, preset) in [
            (&view.pomo_chip_classic, PomodoroConfig::classic()),
            (&view.pomo_chip_deep, PomodoroConfig::deep()),
            (&view.pomo_chip_sprint, PomodoroConfig::sprint()),
        ] {
            let weak = Rc::downgrade(&view);
            btn.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    {
                        let mut d = v.data.borrow_mut();
                        d.pomodoro.focus_minutes = preset.focus_minutes;
                        d.pomodoro.short_break_minutes = preset.short_break_minutes;
                        d.pomodoro.long_break_minutes = preset.long_break_minutes;
                        d.pomodoro.cycles_before_long = preset.cycles_before_long;
                    }
                    (v.on_save)();
                    v.sync_pomodoro_controls();
                }
            });
        }

        // Steppers de Pomodoro
        let wire_stepper = |btn: &Button, delta: i32, field: u8| {
            let weak = Rc::downgrade(&view);
            btn.connect_clicked(move |_| {
                let Some(v) = weak.upgrade() else { return };
                {
                    let mut d = v.data.borrow_mut();
                    let p = &mut d.pomodoro;
                    match field {
                        0 => p.focus_minutes = (p.focus_minutes as i32 + delta).clamp(5, 120) as u32,
                        1 => p.short_break_minutes = (p.short_break_minutes as i32 + delta).clamp(1, 30) as u32,
                        2 => p.long_break_minutes = (p.long_break_minutes as i32 + delta).clamp(5, 60) as u32,
                        _ => p.cycles_before_long = (p.cycles_before_long as i32 + delta).clamp(1, 8) as u32,
                    }
                }
                (v.on_save)();
                v.sync_pomodoro_controls();
            });
        };
        wire_stepper(&focus_minus, -5, 0);
        wire_stepper(&focus_plus, 5, 0);
        wire_stepper(&short_minus, -1, 1);
        wire_stepper(&short_plus, 1, 1);
        wire_stepper(&long_minus, -5, 2);
        wire_stepper(&long_plus, 5, 2);
        wire_stepper(&cycles_minus, -1, 3);
        wire_stepper(&cycles_plus, 1, 3);

        // Sonido y casillas de Pomodoro
        {
            let weak = Rc::downgrade(&view);
            view.pomo_sound_sel.connect_changed(move |idx| {
                let Some(v) = weak.upgrade() else { return };
                if let Some(def) = SOUNDS.get(idx as usize) {
                    v.data.borrow_mut().pomodoro.sound = def.id.to_string();
                    (v.on_save)();
                    sound::preview(def.id);
                }
            });
        }
        {
            let weak = Rc::downgrade(&view);
            dnd_check.connect_toggled(move |cb| {
                if let Some(v) = weak.upgrade() {
                    v.data.borrow_mut().pomodoro.enable_focus_mode = cb.is_active();
                    (v.on_save)();
                }
            });
        }
        {
            let weak = Rc::downgrade(&view);
            auto_check.connect_toggled(move |cb| {
                if let Some(v) = weak.upgrade() {
                    v.data.borrow_mut().pomodoro.auto_advance = cb.is_active();
                    (v.on_save)();
                }
            });
        }

        // Selector de sonido del picker clásico
        {
            let sound_rc = view.picker_sound.clone();
            view.picker_sound_sel.connect_changed(move |idx| {
                if let Some(def) = SOUNDS.get(idx as usize) {
                    *sound_rc.borrow_mut() = def.id.to_string();
                    sound::preview(def.id);
                }
            });
        }

        // Botón Iniciar del picker (Temporizador o Pomodoro)
        {
            let weak = Rc::downgrade(&view);
            view.picker_start.connect_clicked(move |_| {
                let Some(v) = weak.upgrade() else { return };
                if v.picker_mode_stack.visible_child_name().as_deref() == Some("pomodoro") {
                    let cfg = v.data.borrow().pomodoro.clone();
                    v.start_pomodoro(cfg);
                    return;
                }
                let secs = v.picker_time.total_seconds();
                if secs == 0 {
                    return;
                }
                let label = v.picker_label.text().trim().to_string();
                let sound_id = v.picker_sound.borrow().clone();
                v.start_timer(secs, label, sound_id);
            });
        }

        // Deshabilitar Iniciar si la duración es 0 (solo en modo Temporizador)
        {
            let weak = Rc::downgrade(&view);
            view.picker_time.set_on_change(move || {
                if let Some(v) = weak.upgrade() {
                    if v.picker_mode_stack.visible_child_name().as_deref() != Some("pomodoro") {
                        v.picker_start.set_sensitive(v.picker_time.total_seconds() > 0);
                    }
                }
            });
        }

        // Edición en vivo de etiqueta y sonido dentro del anillo activo
        {
            let weak = Rc::downgrade(&view);
            view.ring_label.connect_changed(move |entry| {
                let Some(v) = weak.upgrade() else { return };
                if v.updating_ring_controls.get() {
                    return;
                }
                if let Some(id) = v.selected_id.get() {
                    if let Some(tm) = v.active.borrow_mut().iter_mut().find(|t| t.id == id) {
                        tm.label = entry.text().trim().to_string();
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(&view);
            view.ring_sound_sel.connect_changed(move |idx| {
                let Some(v) = weak.upgrade() else { return };
                if v.updating_ring_controls.get() {
                    return;
                }
                if let (Some(id), Some(def)) = (v.selected_id.get(), SOUNDS.get(idx as usize)) {
                    if let Some(tm) = v.active.borrow_mut().iter_mut().find(|t| t.id == id) {
                        tm.sound = def.id.to_string();
                        if let Some(p) = tm.pomodoro.as_mut() {
                            p.config.sound = def.id.to_string();
                        }
                    }
                    sound::preview(def.id);
                }
            });
        }

        // Botones Cancelar, Saltar y Pausar/Reanudar del anillo activo
        {
            let weak = Rc::downgrade(&view);
            ring_cancel.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    if let Some(id) = v.selected_id.get() {
                        v.cancel_timer(id);
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(&view);
            ring_skip.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    if let Some(id) = v.selected_id.get() {
                        v.skip_phase(id);
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(&view);
            view.ring_pause.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    if let Some(id) = v.selected_id.get() {
                        v.toggle_timer(id);
                    }
                }
            });
        }

        view.sync_pomodoro_controls();
        view.rebuild_ui();
        view
    }

    fn set_picker_mode(&self, mode: &str) {
        self.picker_mode_stack.set_visible_child_name(mode);
        let is_pomo = mode == "pomodoro";
        if is_pomo {
            self.mode_timer_btn.remove_css_class("active");
            self.mode_pomo_btn.add_css_class("active");
            self.picker_start.set_sensitive(true);
            self.sync_pomodoro_controls();
        } else {
            self.mode_pomo_btn.remove_css_class("active");
            self.mode_timer_btn.add_css_class("active");
            self.picker_start.set_sensitive(self.picker_time.total_seconds() > 0);
        }
    }

    fn sync_pomodoro_controls(&self) {
        let (cfg, today) = {
            let d = self.data.borrow();
            (d.pomodoro.clone(), d.pomodoros_today(today_local_day()))
        };
        self.pomo_focus_val.set_label(&format!("{}m", cfg.focus_minutes));
        self.pomo_short_val.set_label(&format!("{}m", cfg.short_break_minutes));
        self.pomo_long_val.set_label(&format!("{}m", cfg.long_break_minutes));
        self.pomo_cycles_val.set_label(&cfg.cycles_before_long.to_string());
        self.pomo_today_lbl
            .set_label(&tf("clock.pomodoro_today", &[("n", &today.to_string())]));

        let set_chip = |btn: &Button, preset: PomodoroConfig| {
            let matches = cfg.focus_minutes == preset.focus_minutes
                && cfg.short_break_minutes == preset.short_break_minutes
                && cfg.long_break_minutes == preset.long_break_minutes
                && cfg.cycles_before_long == preset.cycles_before_long;
            if matches {
                btn.add_css_class("active");
            } else {
                btn.remove_css_class("active");
            }
        };
        set_chip(&self.pomo_chip_classic, PomodoroConfig::classic());
        set_chip(&self.pomo_chip_deep, PomodoroConfig::deep());
        set_chip(&self.pomo_chip_sprint, PomodoroConfig::sprint());
    }

    pub fn show_pomodoro_picker(self: &Rc<Self>) {
        self.selected_id.set(None);
        self.set_picker_mode("pomodoro");
        self.rebuild_ui();
    }

    pub fn queue_redraw_cards(&self) {
        self.picker_time.queue_redraw();
        for bg in &self.pomo_bgs {
            bg.queue_draw();
        }
        for bg in &self.action_bgs {
            bg.queue_draw();
        }
        for bg in self.row_bgs.borrow().iter() {
            bg.queue_draw();
        }
    }

    pub fn has_running(&self) -> bool {
        self.active.borrow().iter().any(|t| t.running)
    }

    fn selected_timer(&self) -> Option<ActiveTimer> {
        let id = self.selected_id.get()?;
        self.active.borrow().iter().find(|t| t.id == id).cloned()
    }

    /// Sincroniza el modo «No molestar» de Malus DE mientras haya una fase de enfoque activa.
    fn sync_focus_mode(&self) {
        let max_rem_secs = self
            .active
            .borrow()
            .iter()
            .filter(|t| t.is_pomodoro_focus_running())
            .map(|t| t.remaining_ms().div_ceil(1000))
            .max();

        if let Some(rem_secs) = max_rem_secs {
            let now_unix = glib::DateTime::now_local()
                .map(|dt| dt.to_unix())
                .unwrap_or(0);
            let until = now_unix + rem_secs.max(1) as i64;
            let can_take = if self.focus_owned_by_pomodoro.get() {
                true
            } else {
                FocusConfig::load().active_focus_id.is_none()
            };
            if can_take {
                if let Err(e) = FocusConfig::turn(Some(DO_NOT_DISTURB), Some(until)) {
                    tracing::warn!("No se pudo activar No molestar para Pomodoro: {e}");
                } else {
                    self.focus_owned_by_pomodoro.set(true);
                }
            }
        } else {
            self.release_focus_if_owned();
        }
    }

    /// Desactiva «No molestar» si fue activado por una sesión Pomodoro de Reloj.
    pub fn release_focus_if_owned(&self) {
        if self.focus_owned_by_pomodoro.replace(false) {
            if let Err(e) = FocusConfig::turn(None, None) {
                tracing::warn!("No se pudo desactivar No molestar al cerrar Pomodoro: {e}");
            }
        }
    }

    pub fn start_timer(self: &Rc<Self>, duration_secs: u64, label: String, sound_id: String) {
        let secs = duration_secs.max(1);
        let id = {
            let mut d = self.data.borrow_mut();
            let id = d.alloc_id();
            d.last_timer_secs = secs;
            d.last_timer_sound = sound_id.clone();
            d.push_recent_timer(secs, label.clone(), sound_id.clone());
            id
        };
        (self.on_save)();
        (self.on_recents_changed)();

        let timer = ActiveTimer::start_new(id, secs, label, sound_id);
        self.active.borrow_mut().insert(0, timer);
        self.selected_id.set(Some(id));
        self.picker_time.set_total_seconds(secs);
        self.rebuild_ui();
    }

    pub fn start_pomodoro(self: &Rc<Self>, config: PomodoroConfig) {
        let id = {
            let mut d = self.data.borrow_mut();
            d.pomodoro = config.clone();
            d.alloc_id()
        };
        (self.on_save)();

        let timer = ActiveTimer::start_pomodoro(id, config);
        self.active.borrow_mut().insert(0, timer);
        self.selected_id.set(Some(id));
        self.sync_focus_mode();
        self.sync_pomodoro_controls();
        self.rebuild_ui();
    }

    pub fn cancel_timer(self: &Rc<Self>, id: u64) {
        self.active.borrow_mut().retain(|t| t.id != id);
        if self.selected_id.get() == Some(id) {
            let next = self.active.borrow().first().map(|t| t.id);
            self.selected_id.set(next);
        }
        self.sync_focus_mode();
        self.rebuild_ui();
    }

    pub fn toggle_timer(self: &Rc<Self>, id: u64) {
        if let Some(tm) = self.active.borrow_mut().iter_mut().find(|t| t.id == id) {
            tm.toggle();
        }
        self.sync_focus_mode();
        self.rebuild_ui();
    }

    pub fn resume_timer(self: &Rc<Self>, id: u64) {
        if let Some(tm) = self.active.borrow_mut().iter_mut().find(|t| t.id == id) {
            tm.resume();
        }
        self.sync_focus_mode();
        self.rebuild_ui();
    }

    pub fn skip_phase(self: &Rc<Self>, id: u64) {
        let mut changed = false;
        if let Some(tm) = self.active.borrow_mut().iter_mut().find(|t| t.id == id) {
            if let Some(p) = tm.pomodoro.as_mut() {
                let (_, next_secs, _) = p.advance();
                tm.reset_phase(next_secs, true);
                changed = true;
            }
        }
        if changed {
            self.sync_focus_mode();
            self.rebuild_ui();
        }
    }

    pub fn tick(self: &Rc<Self>) {
        let mut normal_finished: Vec<ActiveTimer> = Vec::new();
        let mut pomo_events: Vec<PomodoroPhaseEvent> = Vec::new();
        let mut completed_focus_count: u32 = 0;

        {
            let mut list = self.active.borrow_mut();
            let mut remove_ids = Vec::new();
            for tm in list.iter_mut() {
                if !tm.is_finished() {
                    continue;
                }
                if let Some(p) = tm.pomodoro.as_mut() {
                    let (_, next_secs, completed_focus) = p.advance();
                    let auto_advance = p.config.auto_advance;
                    let next_label = pomodoro_phase_title(p);
                    if completed_focus {
                        completed_focus_count += 1;
                    }
                    tm.reset_phase(next_secs, auto_advance);
                    pomo_events.push(PomodoroPhaseEvent {
                        timer_id: tm.id,
                        sound: tm.sound.clone(),
                        completed_focus,
                        next_phase_label: next_label,
                        auto_started: auto_advance,
                    });
                } else {
                    remove_ids.push(tm.id);
                    normal_finished.push(tm.clone());
                }
            }
            if !remove_ids.is_empty() {
                list.retain(|t| !remove_ids.contains(&t.id));
                if self.selected_id.get().is_some_and(|s| remove_ids.contains(&s)) {
                    self.selected_id.set(list.first().map(|t| t.id));
                }
            }
        }

        if completed_focus_count > 0 {
            let day = today_local_day();
            {
                let mut d = self.data.borrow_mut();
                for _ in 0..completed_focus_count {
                    d.record_pomodoro_completed(day);
                }
            }
            (self.on_save)();
            self.sync_pomodoro_controls();
        }

        if !normal_finished.is_empty() || !pomo_events.is_empty() {
            if !pomo_events.is_empty() {
                self.sync_focus_mode();
            }
            for tm in normal_finished {
                let title = if tm.label.trim().is_empty() {
                    t("clock.timer_default_label").to_string()
                } else {
                    tm.label.clone()
                };
                (self.on_finished)(title, tm.sound, tm.duration_secs);
            }
            for ev in pomo_events {
                (self.on_pomodoro_phase)(ev);
            }
            self.rebuild_ui();
        }

        // Actualizar etiquetas y anillos en vivo
        let clock_24h = MenuBarConfig::load().clock_24h;
        if let Some(tm) = self.selected_timer() {
            self.ring_time.set_label(&format_timer_countdown(tm.remaining_ms()));
            if tm.running {
                self.ring_eta.set_label(&format!("🔔 {}", tm.finish_time_label(clock_24h)));
            } else {
                self.ring_eta.set_label(t("clock.paused"));
            }
            self.ring_area.queue_draw();
        }

        let active_list = self.active.borrow();
        for slot in self.row_slots.borrow().iter() {
            if let Some(tm) = active_list.iter().find(|t| t.id == slot.id) {
                slot.time_lbl.set_label(&format_timer_countdown(tm.remaining_ms()));
                slot.ring.queue_draw();
            }
        }
    }

    pub fn rebuild_ui(self: &Rc<Self>) {
        while let Some(c) = self.sidebar_list.first_child() {
            self.sidebar_list.remove(&c);
        }
        self.row_slots.borrow_mut().clear();
        self.row_bgs.borrow_mut().clear();

        let active_list = self.active.borrow().clone();
        let recents = self.data.borrow().recent_timers.clone();
        let spanish = is_spanish_locale();
        let show_sidebar = !active_list.is_empty() || !recents.is_empty();
        self.sidebar_wrap.set_visible(show_sidebar);

        let selected = self.selected_id.get();

        // Filas de temporizadores activos
        for tm in &active_list {
            let tid = tm.id;
            let is_selected = selected == Some(tid);
            let row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(8)
                .css_classes(["clk-timer-row"])
                .build();

            let left = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .hexpand(true)
                .valign(Align::Center)
                .build();
            let time_lbl = Label::builder()
                .label(format_timer_countdown(tm.remaining_ms()))
                .xalign(0.0)
                .css_classes(["clk-timer-row-time"])
                .build();
            let sub_text = if let Some(p) = tm.pomodoro.as_ref() {
                pomodoro_phase_title(p)
            } else if tm.label.trim().is_empty() {
                format_duration_short(tm.duration_secs, spanish)
            } else {
                format!("{} · {}", tm.label, format_duration_short(tm.duration_secs, spanish))
            };
            let sub_lbl = Label::builder()
                .label(&sub_text)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(["clk-timer-row-sub"])
                .build();
            left.append(&time_lbl);
            left.append(&sub_lbl);

            // Botón circular gris en la esquina superior izquierda (al pasar el cursor)
            let del = Button::builder()
                .icon_name("window-close-symbolic")
                .has_frame(false)
                .halign(Align::Start)
                .valign(Align::Start)
                .css_classes(["clk-row-close"])
                .visible(false)
                .build();
            {
                let weak = Rc::downgrade(self);
                del.connect_clicked(move |_| {
                    if let Some(v) = weak.upgrade() {
                        v.cancel_timer(tid);
                    }
                });
            }

            // Botón circular con mini anillo de progreso (naranja en enfoque/temporizador, verde en descanso)
            let mini_ov = Overlay::builder()
                .width_request(34)
                .height_request(34)
                .valign(Align::Center)
                .build();
            let mini_ring = DrawingArea::builder()
                .content_width(34)
                .content_height(34)
                .build();
            {
                let active_rc = self.active.clone();
                mini_ring.set_draw_func(move |area, cr, w, h| {
                    let dark = malus_de_ui::glass::widget_is_dark(area);
                    let (prog, running, accent) = active_rc
                        .borrow()
                        .iter()
                        .find(|t| t.id == tid)
                        .map(|t| (t.progress(), t.running, timer_accent(t)))
                        .unwrap_or((0.0, false, ORANGE));
                    draw_progress_ring(cr, w as f64, h as f64, 2.2, prog, accent, dark);
                    draw_mini_glyph(cr, w as f64, h as f64, running, accent);
                });
            }
            let mini_btn = Button::builder()
                .has_frame(false)
                .css_classes(["clk-mini-circle"])
                .build();
            {
                let weak = Rc::downgrade(self);
                mini_btn.connect_clicked(move |_| {
                    if let Some(v) = weak.upgrade() {
                        v.toggle_timer(tid);
                    }
                });
            }
            mini_ov.set_child(Some(&mini_ring));
            mini_ov.add_overlay(&mini_btn);

            row.append(&left);
            row.append(&mini_ov);

            // Clic en fila selecciona el temporizador en el anillo grande
            {
                let click = gtk4::GestureClick::new();
                let weak = Rc::downgrade(self);
                let btn_c = mini_ov.clone();
                let row_c = row.clone();
                click.connect_released(move |_, _, x, _y| {
                    if let Some(b) = btn_c.compute_bounds(&row_c) {
                        if x >= f64::from(b.x()) && x <= f64::from(b.x() + b.width()) {
                            return;
                        }
                    }
                    if let Some(v) = weak.upgrade() {
                        v.selected_id.set(Some(tid));
                        v.rebuild_ui();
                    }
                });
                row.add_controller(click);
            }

            let (row_ov, row_bg) = wrap_squircle_timer_row(&row, is_selected, &del);
            self.sidebar_list.append(&row_ov);
            self.row_bgs.borrow_mut().push(row_bg);
            self.row_slots.borrow_mut().push(SidebarTimerSlot {
                id: tid,
                time_lbl,
                ring: mini_ring,
            });
        }

        // Sección «Recientes»
        if !recents.is_empty() {
            self.sidebar_list.append(
                &Label::builder()
                    .label(t("clock.recents"))
                    .xalign(0.0)
                    .css_classes(["clk-timer-section"])
                    .build(),
            );
            for (idx, rec) in recents.into_iter().enumerate() {
                let row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(8)
                    .css_classes(["clk-timer-row"])
                    .build();
                let left = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .spacing(1)
                    .hexpand(true)
                    .valign(Align::Center)
                    .build();
                left.append(
                    &Label::builder()
                        .label(format_timer_compact(rec.duration_secs))
                        .xalign(0.0)
                        .css_classes(["clk-timer-row-time", "recent"])
                        .build(),
                );
                let sub = if rec.label.trim().is_empty() {
                    format_duration_short(rec.duration_secs, spanish)
                } else {
                    format!("{} · {}", rec.label, format_duration_short(rec.duration_secs, spanish))
                };
                left.append(
                    &Label::builder()
                        .label(&sub)
                        .xalign(0.0)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .css_classes(["clk-timer-row-sub"])
                        .build(),
                );

                // Botón gris circular en la esquina superior izquierda para quitar de Recientes
                let del = Button::builder()
                    .icon_name("window-close-symbolic")
                    .has_frame(false)
                    .halign(Align::Start)
                    .valign(Align::Start)
                    .css_classes(["clk-row-close"])
                    .visible(false)
                    .build();
                {
                    let weak = Rc::downgrade(self);
                    del.connect_clicked(move |_| {
                        if let Some(v) = weak.upgrade() {
                            let mut d = v.data.borrow_mut();
                            if idx < d.recent_timers.len() {
                                d.recent_timers.remove(idx);
                            }
                            drop(d);
                            (v.on_save)();
                            (v.on_recents_changed)();
                            v.rebuild_ui();
                        }
                    });
                }

                let play = Button::builder()
                    .icon_name("media-playback-start-symbolic")
                    .has_frame(false)
                    .valign(Align::Center)
                    .css_classes(["clk-recent-play"])
                    .build();
                {
                    let weak = Rc::downgrade(self);
                    let r = rec.clone();
                    play.connect_clicked(move |_| {
                        if let Some(v) = weak.upgrade() {
                            v.start_timer(r.duration_secs, r.label.clone(), r.sound.clone());
                        }
                    });
                }

                row.append(&left);
                row.append(&play);

                let (row_ov, row_bg) = wrap_squircle_timer_row(&row, false, &del);
                self.sidebar_list.append(&row_ov);
                self.row_bgs.borrow_mut().push(row_bg);
            }
        }

        // Panel derecho: anillo activo o picker
        if let Some(tm) = self.selected_timer() {
            self.main_stack.set_visible_child_name("active");
            self.updating_ring_controls.set(true);
            if self.ring_label.text().as_str() != tm.label {
                self.ring_label.set_text(&tm.label);
            }
            self.ring_sound_sel.set_selected(sound_index(&tm.sound) as u32);
            self.updating_ring_controls.set(false);

            if let Some(p) = tm.pomodoro.as_ref() {
                self.ring_phase_lbl.set_label(&pomodoro_phase_title(p));
                self.ring_phase_lbl.set_visible(true);
                if p.phase.is_break() {
                    self.ring_phase_lbl.add_css_class("break");
                } else {
                    self.ring_phase_lbl.remove_css_class("break");
                }
                self.ring_label_wrap.set_visible(false);
                self.ring_dots.set_visible(true);
                self.ring_dots.queue_draw();
                self.ring_skip_wrap.set_visible(true);
            } else {
                self.ring_phase_lbl.set_visible(false);
                self.ring_label_wrap.set_visible(true);
                self.ring_dots.set_visible(false);
                self.ring_skip_wrap.set_visible(false);
            }

            self.ring_pause.remove_css_class("orange");
            self.ring_pause.remove_css_class("green");
            if tm.running {
                self.ring_pause.set_label(t("clock.pause"));
                self.ring_pause.add_css_class("orange");
            } else {
                self.ring_pause.set_label(t("clock.resume"));
                self.ring_pause.add_css_class("green");
            }
            self.ring_pause_bg.queue_draw();
            let clock_24h = MenuBarConfig::load().clock_24h;
            self.ring_time.set_label(&format_timer_countdown(tm.remaining_ms()));
            if tm.running {
                self.ring_eta.set_label(&format!("🔔 {}", tm.finish_time_label(clock_24h)));
            } else {
                self.ring_eta.set_label(t("clock.paused"));
            }
            self.ring_area.queue_draw();
        } else {
            self.main_stack.set_visible_child_name("picker");
            self.sync_pomodoro_controls();
        }
    }

    /// Menú del botón `+` en Temporizadores: «Temporizador personalizado...»,
    /// submenú «Preconfiguraciones» y submenú «Sesión Pomodoro».
    pub fn open_plus_menu(self: &Rc<Self>, anchor: &Button) {
        let spanish = is_spanish_locale();
        let bubble = Bubble::menu();
        let popover = bubble.popover.clone();
        popover.set_position(PositionType::Bottom);
        popover.set_parent(anchor);
        popover.set_offset(0, 6);

        let custom_btn = malus_de_ui::button::menu_row(t("clock.custom_timer"));
        {
            let weak = Rc::downgrade(self);
            let pop = popover.clone();
            custom_btn.connect_clicked(move |_| {
                pop.popdown();
                if let Some(v) = weak.upgrade() {
                    v.open_custom_modal();
                }
            });
        }
        bubble.body.append(&custom_btn);

        // Fila «Preconfiguraciones ›» con submenú
        let presets_btn = Button::builder().has_frame(false).build();
        let presets_row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).build();
        presets_row.append(&Label::builder().label(t("clock.presets")).xalign(0.0).hexpand(true).build());
        presets_row.append(&Label::builder().label("›").build());
        presets_btn.set_child(Some(&presets_row));
        malus_de_ui::button::style_menu_row(&presets_btn, 10, 5);

        let sub_bubble = Bubble::menu();
        let sub_pop = sub_bubble.popover.clone();
        sub_pop.set_position(PositionType::Right);
        sub_pop.set_parent(&presets_btn);
        for &secs in TIMER_PRESETS_SECS {
            let item = malus_de_ui::button::menu_row(&format_duration_long(secs, spanish));
            let weak = Rc::downgrade(self);
            let pop_main = popover.clone();
            let pop_sub = sub_pop.clone();
            item.connect_clicked(move |_| {
                pop_sub.popdown();
                pop_main.popdown();
                if let Some(v) = weak.upgrade() {
                    let snd = v.data.borrow().last_timer_sound.clone();
                    v.start_timer(secs, String::new(), snd);
                }
            });
            sub_bubble.body.append(&item);
        }

        // Fila «Sesión Pomodoro ›» con submenú
        let pomo_btn = Button::builder().has_frame(false).build();
        let pomo_row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).build();
        pomo_row.append(&Label::builder().label(t("clock.pomodoro_session")).xalign(0.0).hexpand(true).build());
        pomo_row.append(&Label::builder().label("›").build());
        pomo_btn.set_child(Some(&pomo_row));
        malus_de_ui::button::style_menu_row(&pomo_btn, 10, 5);

        let pomo_sub_bubble = Bubble::menu();
        let pomo_sub_pop = pomo_sub_bubble.popover.clone();
        pomo_sub_pop.set_position(PositionType::Right);
        pomo_sub_pop.set_parent(&pomo_btn);
        for (key, preset) in [
            ("clock.pomodoro_classic", PomodoroConfig::classic()),
            ("clock.pomodoro_deep", PomodoroConfig::deep()),
            ("clock.pomodoro_sprint", PomodoroConfig::sprint()),
        ] {
            let item = malus_de_ui::button::menu_row(t(key));
            let weak = Rc::downgrade(self);
            let pop_main = popover.clone();
            let pop_sub = pomo_sub_pop.clone();
            item.connect_clicked(move |_| {
                pop_sub.popdown();
                pop_main.popdown();
                if let Some(v) = weak.upgrade() {
                    let base = v.data.borrow().pomodoro.clone();
                    let cfg = PomodoroConfig {
                        focus_minutes: preset.focus_minutes,
                        short_break_minutes: preset.short_break_minutes,
                        long_break_minutes: preset.long_break_minutes,
                        cycles_before_long: preset.cycles_before_long,
                        auto_advance: base.auto_advance,
                        enable_focus_mode: base.enable_focus_mode,
                        sound: base.sound,
                    };
                    v.start_pomodoro(cfg);
                }
            });
            pomo_sub_bubble.body.append(&item);
        }
        pomo_sub_bubble.body.append(&bubble::separator());
        let custom_pomo_item = malus_de_ui::button::menu_row(t("clock.pomodoro_custom"));
        {
            let weak = Rc::downgrade(self);
            let pop_main = popover.clone();
            let pop_sub = pomo_sub_pop.clone();
            custom_pomo_item.connect_clicked(move |_| {
                pop_sub.popdown();
                pop_main.popdown();
                if let Some(v) = weak.upgrade() {
                    v.show_pomodoro_picker();
                }
            });
        }
        pomo_sub_bubble.body.append(&custom_pomo_item);

        {
            let sp = sub_pop.clone();
            let pp = pomo_sub_pop.clone();
            presets_btn.connect_clicked(move |_| {
                pp.popdown();
                sp.popup();
            });
            let hover = EventControllerMotion::new();
            let sp2 = sub_pop.clone();
            let pp2 = pomo_sub_pop.clone();
            hover.connect_enter(move |_, _, _| {
                pp2.popdown();
                sp2.popup();
            });
            presets_btn.add_controller(hover);
        }
        {
            let pp = pomo_sub_pop.clone();
            let sp = sub_pop.clone();
            pomo_btn.connect_clicked(move |_| {
                sp.popdown();
                pp.popup();
            });
            let hover = EventControllerMotion::new();
            let pp2 = pomo_sub_pop.clone();
            let sp2 = sub_pop.clone();
            hover.connect_enter(move |_, _, _| {
                sp2.popdown();
                pp2.popup();
            });
            pomo_btn.add_controller(hover);
        }

        bubble.body.append(&presets_btn);
        bubble.body.append(&bubble::separator());
        bubble.body.append(&pomo_btn);
        popover.connect_closed(move |p| {
            sub_pop.unparent();
            pomo_sub_pop.unparent();
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }

    /// Modal nativo «Temporizador»: botón ×, título, play verde, `HH:MM:SS`, Etiqueta, Sonido.
    pub fn open_custom_modal(self: &Rc<Self>) {
        let spanish = is_spanish_locale();

        let dialog = Window::builder()
            .modal(true)
            .decorated(false)
            .resizable(false)
            .default_width(348)
            .title(t("clock.timer_default_label"))
            .transient_for(&self.modal_parent.window)
            .css_classes(["clk-dialog"])
            .build();

        let modal = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .margin_top(16)
            .margin_bottom(18)
            .margin_start(18)
            .margin_end(18)
            .build();

        let head = Overlay::new();
        let close = Button::builder()
            .icon_name("window-close-symbolic")
            .has_frame(false)
            .halign(Align::Start)
            .valign(Align::Center)
            .css_classes(["clk-circle-close"])
            .build();
        let title = Label::builder()
            .label(t("clock.timer_default_label"))
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["clk-modal-title"])
            .build();
        let play = Button::builder()
            .icon_name("media-playback-start-symbolic")
            .has_frame(false)
            .halign(Align::End)
            .valign(Align::Center)
            .tooltip_text(t("clock.start"))
            .css_classes(["clk-circle-play"])
            .build();
        head.set_child(Some(&title));
        head.add_overlay(&close);
        head.add_overlay(&play);

        let captions = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .homogeneous(true)
            .width_request(210)
            .halign(Align::Center)
            .margin_top(6)
            .build();
        for key in ["clock.hours", "clock.minutes", "clock.seconds"] {
            captions.append(
                &Label::builder()
                    .label(t(key))
                    .halign(Align::Center)
                    .css_classes(["clk-hms-caption"])
                    .build(),
            );
        }

        let time_input = TimeInput::new(TimeMode::Duration, TimeSize::Compact, [0, 1, 0]);
        {
            let play_c = play.clone();
            let ti = Rc::downgrade(&time_input);
            time_input.set_on_change(move || {
                if let Some(t) = ti.upgrade() {
                    play_c.set_sensitive(t.total_seconds() > 0);
                }
            });
        }

        let form = Grid::builder()
            .column_spacing(10)
            .row_spacing(8)
            .margin_top(6)
            .build();
        form.attach(
            &Label::builder()
                .label(t("clock.label"))
                .xalign(1.0)
                .css_classes(["clk-field-label"])
                .build(),
            0,
            0,
            1,
            1,
        );
        let label_entry = Entry::builder()
            .placeholder_text(t("clock.timer_default_label"))
            .hexpand(true)
            .css_classes(["clk-field-entry"])
            .build();
        let label_field = malus_de_ui::field::wrap(&label_entry, Some(radius::FIELD));
        form.attach(&label_field, 1, 0, 1, 1);

        form.attach(
            &Label::builder()
                .label(t("clock.sound"))
                .xalign(1.0)
                .css_classes(["clk-field-label"])
                .build(),
            0,
            1,
            1,
            1,
        );
        let init_sound = self.data.borrow().last_timer_sound.clone();
        let chosen_sound = Rc::new(RefCell::new(init_sound.clone()));
        let sound_labels: Vec<&str> = SOUNDS.iter().map(|s| sound_label(s.id, spanish)).collect();
        let sound_select = Select::wide(&sound_labels, sound_index(&init_sound) as u32);
        {
            let chosen = chosen_sound.clone();
            sound_select.connect_changed(move |idx| {
                if let Some(def) = SOUNDS.get(idx as usize) {
                    *chosen.borrow_mut() = def.id.to_string();
                    sound::preview(def.id);
                }
            });
        }
        form.attach(sound_select.widget(), 1, 1, 1, 1);

        modal.append(&head);
        modal.append(&captions);
        modal.append(&time_input.widget);
        modal.append(&form);
        dialog.set_child(Some(&modal));

        dialog.connect_close_request(|_| {
            sound::stop_all();
            glib::Propagation::Proceed
        });

        let dlg_w = dialog.downgrade();
        let dismiss: Rc<dyn Fn()> = Rc::new(move || {
            sound::stop_all();
            if let Some(d) = dlg_w.upgrade() {
                d.close();
            }
        });
        {
            let dismiss = dismiss.clone();
            close.connect_clicked(move |_| dismiss());
        }
        malus_de_ui::modal::keys(&dialog, Some(&play));
        {
            let weak = Rc::downgrade(self);
            let dismiss = dismiss.clone();
            let ti = time_input.clone();
            play.connect_clicked(move |_| {
                let secs = ti.total_seconds();
                if secs == 0 {
                    return;
                }
                let label = label_entry.text().trim().to_string();
                let snd = chosen_sound.borrow().clone();
                dismiss();
                if let Some(v) = weak.upgrade() {
                    v.start_timer(secs, label, snd);
                }
            });
        }
        self.modal_parent.scrim.present(&dialog);
        time_input.widget.grab_focus();
    }
}

fn wrap_squircle_timer_row(
    row: &GtkBox,
    selected: bool,
    close_btn: &Button,
) -> (Overlay, DrawingArea) {
    // Holgura superior/izquierda de 6 px para que el botón × se apoye en la esquina
    // superior izquierda de la tarjeta squircle sin solaparse con los dígitos.
    const INSET_LEFT: f64 = 6.0;
    const INSET_TOP: f64 = 6.0;
    const INSET_BOTTOM: f64 = 2.0;

    let hovered = Rc::new(Cell::new(false));
    let bg = DrawingArea::builder()
        .can_target(false)
        .hexpand(true)
        .vexpand(false)
        .build();
    {
        let hovered = hovered.clone();
        bg.set_draw_func(move |area, cr, w, h| {
            let is_hov = hovered.get();
            if !selected && !is_hov {
                return;
            }
            let rw = w as f64 - INSET_LEFT;
            let rh = h as f64 - INSET_TOP - INSET_BOTTOM;
            if rw < 4.0 || rh < 4.0 {
                return;
            }
            let dark = malus_de_ui::glass::widget_is_dark(area);
            let win_r = DisplaysConfig::current_window_corner_radius();
            let r = concentric_radius(win_r, 12.0, rh);
            malus_de_ui::shape::squircle(cr, INSET_LEFT, INSET_TOP, rw, rh, r);
            let alpha = match (selected, is_hov, dark) {
                (true, true, true) => 0.15,
                (true, false, true) => 0.125,
                (false, true, true) => 0.08,
                (true, true, false) => 0.11,
                (true, false, false) => 0.09,
                (false, true, false) => 0.06,
                _ => 0.0,
            };
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
            }
            let _ = cr.fill();
        });
    }

    let ov = Overlay::new();
    ov.set_child(Some(&bg));
    ov.add_overlay(row);
    ov.set_measure_overlay(row, true);
    ov.add_overlay(close_btn);

    let motion = EventControllerMotion::new();
    {
        let hovered = hovered.clone();
        let bg_c = bg.clone();
        let del = close_btn.clone();
        motion.connect_enter(move |_, _, _| {
            hovered.set(true);
            del.set_visible(true);
            bg_c.queue_draw();
        });
    }
    {
        let hovered = hovered;
        let bg_c = bg.clone();
        let del = close_btn.clone();
        motion.connect_leave(move |_| {
            hovered.set(false);
            del.set_visible(false);
            bg_c.queue_draw();
        });
    }
    ov.add_controller(motion);
    (ov, bg)
}

fn draw_progress_ring(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    stroke: f64,
    progress: f64,
    accent: (f64, f64, f64),
    dark: bool,
) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.5 - stroke * 0.6 - 1.0).max(4.0);

    // Pista de fondo
    if dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.12);
    }
    cr.set_line_width(stroke);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.stroke();

    // Arco restante con el color de fase (naranja o verde)
    let p = progress.clamp(0.0, 1.0);
    if p > 0.001 {
        let start = -FRAC_PI_2;
        let end = start + TAU * p;
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_source_rgb(accent.0, accent.1, accent.2);
        cr.set_line_width(stroke);
        cr.arc(cx, cy, r, start, end);
        let _ = cr.stroke();
    }
}

fn draw_cycle_dots(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    total: usize,
    current_cycle: usize,
    is_break: bool,
    accent: (f64, f64, f64),
) {
    let r = 3.5;
    let gap = 13.0;
    let span = (total.saturating_sub(1) as f64) * gap;
    let start_x = w * 0.5 - span * 0.5;
    let cy = h * 0.5;

    for i in 0..total {
        let x = start_x + (i as f64) * gap;
        let idx = i + 1;
        let active = idx < current_cycle || (idx == current_cycle && is_break);
        let current = idx == current_cycle && !is_break;

        if active {
            cr.set_source_rgba(accent.0, accent.1, accent.2, 1.0);
            cr.arc(x, cy, r, 0.0, TAU);
            let _ = cr.fill();
        } else if current {
            cr.set_source_rgba(accent.0, accent.1, accent.2, 0.35);
            cr.arc(x, cy, r, 0.0, TAU);
            let _ = cr.fill();
            cr.set_source_rgba(accent.0, accent.1, accent.2, 1.0);
            cr.set_line_width(1.4);
            cr.arc(x, cy, r, 0.0, TAU);
            let _ = cr.stroke();
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
            cr.arc(x, cy, r, 0.0, TAU);
            let _ = cr.fill();
        }
    }
}

fn draw_mini_glyph(cr: &cairo::Context, w: f64, h: f64, running: bool, accent: (f64, f64, f64)) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    cr.set_source_rgb(accent.0, accent.1, accent.2);
    if running {
        // Dos barras verticales de pausa
        cr.rectangle(cx - 4.0, cy - 5.0, 2.8, 10.0);
        cr.rectangle(cx + 1.2, cy - 5.0, 2.8, 10.0);
        let _ = cr.fill();
    } else {
        // Triángulo de reanudar
        cr.move_to(cx - 3.2, cy - 5.2);
        cr.line_to(cx + 5.2, cy);
        cr.line_to(cx - 3.2, cy + 5.2);
        cr.close_path();
        let _ = cr.fill();
    }
}
