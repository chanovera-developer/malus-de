//! Pestaña «Cronómetro»: modo digital (`00:00.00`) y modo análogo (esfera de precisión con
//! aguja naranja, subesfera de 30 min y aguja azul de vuelta), tabla Vuelta / Tramo / Total con
//! mejor vuelta en verde y peor en rojo, y botones inferiores Vuelta/Reiniciar e Iniciar/Detener.

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;

use clock_core::model::{format_stopwatch, StopwatchState, StopwatchStyle};
use gtk4::cairo;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, PolicyType, ScrolledWindow,
    Stack,
};
use malus_de_common::i18n::{t, tf};

use super::squircle_action_button;

const ORANGE: (f64, f64, f64) = (1.0, 0.584, 0.0);
const LAP_BLUE: (f64, f64, f64) = (0.04, 0.52, 1.0);

pub struct StopwatchView {
    pub root: GtkBox,
    state: Rc<RefCell<StopwatchState>>,
    style: Rc<Cell<StopwatchStyle>>,
    face_stack: Stack,
    digital_label: Label,
    analog_dial: DrawingArea,
    laps_box: GtkBox,
    current_split_lbl: Rc<RefCell<Option<Label>>>,
    current_total_lbl: Rc<RefCell<Option<Label>>>,
    left_btn: Button,
    right_btn: Button,
    left_bg: DrawingArea,
    right_bg: DrawingArea,
}

impl StopwatchView {
    pub fn new(initial_style: StopwatchStyle) -> Rc<Self> {
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .hexpand(true)
            .vexpand(true)
            .margin_top(12)
            .margin_bottom(22)
            .build();

        let state = Rc::new(RefCell::new(StopwatchState::default()));
        let style = Rc::new(Cell::new(initial_style));

        let face_stack = Stack::builder()
            .halign(Align::Center)
            .valign(Align::Center)
            .build();

        let digital_label = Label::builder()
            .label("00:00.00")
            .halign(Align::Center)
            .css_classes(["clk-sw-readout"])
            .build();
        face_stack.add_named(&digital_label, Some("digital"));

        let analog_dial = DrawingArea::builder()
            .content_width(216)
            .content_height(216)
            .halign(Align::Center)
            .build();
        {
            let state = state.clone();
            analog_dial.set_draw_func(move |area, cr, w, h| {
                let dark = malus_de_ui::glass::widget_is_dark(area);
                let st = state.borrow();
                draw_analog_stopwatch(cr, w as f64, h as f64, dark, st.total_ms(), st.current_lap_ms(), !st.laps.is_empty());
            });
        }
        face_stack.add_named(&analog_dial, Some("analog"));
        face_stack.set_visible_child_name(match initial_style {
            StopwatchStyle::Digital => "digital",
            StopwatchStyle::Analog => "analog",
        });

        // Cabecera y lista de vueltas centradas (ancho 340 px como en macOS Reloj)
        let table_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .width_request(340)
            .halign(Align::Center)
            .vexpand(true)
            .build();

        let lap_head = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["clk-lap-header"])
            .build();
        let h_lap = Label::builder()
            .label(t("clock.lap"))
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["clk-lap-col-head"])
            .build();
        let h_split = Label::builder()
            .label(t("clock.split"))
            .xalign(1.0)
            .width_request(100)
            .css_classes(["clk-lap-col-head"])
            .build();
        let h_total = Label::builder()
            .label(t("clock.total"))
            .xalign(1.0)
            .width_request(100)
            .css_classes(["clk-lap-col-head"])
            .build();
        lap_head.append(&h_lap);
        lap_head.append(&h_split);
        lap_head.append(&h_total);

        let laps_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .build();
        let laps_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .vexpand(true)
            .child(&laps_box)
            .build();

        table_col.append(&lap_head);
        table_col.append(&laps_scroll);

        // Botones inferiores: Vuelta/Reiniciar + Iniciar/Detener
        let actions = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(16)
            .halign(Align::Center)
            .margin_top(6)
            .build();
        let left_btn = Button::builder()
            .label(t("clock.lap"))
            .has_frame(false)
            .sensitive(false)
            .css_classes(["clk-action-btn", "neutral"])
            .build();
        let right_btn = Button::builder()
            .label(t("clock.start"))
            .has_frame(false)
            .css_classes(["clk-action-btn", "green"])
            .build();
        let (left_wrap, left_bg) = squircle_action_button(&left_btn);
        let (right_wrap, right_bg) = squircle_action_button(&right_btn);
        actions.append(&left_wrap);
        actions.append(&right_wrap);

        root.append(&face_stack);
        root.append(&table_col);
        root.append(&actions);

        let view = Rc::new(Self {
            root,
            state,
            style,
            face_stack,
            digital_label,
            analog_dial,
            laps_box,
            current_split_lbl: Rc::new(RefCell::new(None)),
            current_total_lbl: Rc::new(RefCell::new(None)),
            left_btn,
            right_btn,
            left_bg,
            right_bg,
        });

        {
            let v = Rc::downgrade(&view);
            view.right_btn.connect_clicked(move |_| {
                if let Some(v) = v.upgrade() {
                    v.toggle_start_stop();
                }
            });
        }
        {
            let v = Rc::downgrade(&view);
            view.left_btn.connect_clicked(move |_| {
                if let Some(v) = v.upgrade() {
                    v.lap_or_reset();
                }
            });
        }

        view
    }

    pub fn set_style(&self, st: StopwatchStyle) {
        self.style.set(st);
        self.face_stack.set_visible_child_name(match st {
            StopwatchStyle::Digital => "digital",
            StopwatchStyle::Analog => "analog",
        });
        self.analog_dial.queue_draw();
    }

    pub fn is_running(&self) -> bool {
        self.state.borrow().running
    }

    pub fn toggle_start_stop(self: &Rc<Self>) {
        let mut st = self.state.borrow_mut();
        if st.running {
            st.stop();
        } else {
            st.start();
        }
        drop(st);
        self.sync_buttons();
        self.rebuild_laps();
        self.tick();
    }

    pub fn lap_or_reset(self: &Rc<Self>) {
        let mut st = self.state.borrow_mut();
        if st.running {
            st.lap();
        } else if !st.is_pristine() {
            st.reset();
        }
        drop(st);
        self.sync_buttons();
        self.rebuild_laps();
        self.tick();
    }

    pub fn tick(&self) {
        let st = self.state.borrow();
        let total = st.total_ms();
        let cur = st.current_lap_ms();
        drop(st);

        self.digital_label.set_label(&format_stopwatch(total));
        if let Some(lbl) = self.current_split_lbl.borrow().as_ref() {
            lbl.set_label(&format_stopwatch(cur));
        }
        if let Some(lbl) = self.current_total_lbl.borrow().as_ref() {
            lbl.set_label(&format_stopwatch(total));
        }
        if self.style.get() == StopwatchStyle::Analog {
            self.analog_dial.queue_draw();
        }
    }

    pub fn queue_redraw_buttons(&self) {
        self.left_bg.queue_draw();
        self.right_bg.queue_draw();
    }

    fn sync_buttons(&self) {
        let st = self.state.borrow();
        self.right_btn.remove_css_class("green");
        self.right_btn.remove_css_class("red");
        if st.running {
            self.right_btn.set_label(t("clock.stop"));
            self.right_btn.add_css_class("red");
            self.left_btn.set_label(t("clock.lap"));
            self.left_btn.set_sensitive(true);
        } else if st.is_pristine() {
            self.right_btn.set_label(t("clock.start"));
            self.right_btn.add_css_class("green");
            self.left_btn.set_label(t("clock.lap"));
            self.left_btn.set_sensitive(false);
        } else {
            self.right_btn.set_label(t("clock.start"));
            self.right_btn.add_css_class("green");
            self.left_btn.set_label(t("clock.reset"));
            self.left_btn.set_sensitive(true);
        }
        self.queue_redraw_buttons();
    }

    fn rebuild_laps(&self) {
        while let Some(c) = self.laps_box.first_child() {
            self.laps_box.remove(&c);
        }
        *self.current_split_lbl.borrow_mut() = None;
        *self.current_total_lbl.borrow_mut() = None;

        let st = self.state.borrow();
        if st.is_pristine() {
            return;
        }
        let best_worst = st.best_and_worst_laps();

        // Fila superior en vivo (vuelta en curso)
        let cur_num = st.laps.len() + 1;
        let (row, split_lbl, total_lbl) = make_lap_row(
            &tf("clock.lap_n", &[("n", &cur_num.to_string())]),
            &format_stopwatch(st.current_lap_ms()),
            &format_stopwatch(st.total_ms()),
            None,
        );
        self.laps_box.append(&row);
        *self.current_split_lbl.borrow_mut() = Some(split_lbl);
        *self.current_total_lbl.borrow_mut() = Some(total_lbl);

        // Vueltas completadas (más reciente primero)
        for lap in st.laps.iter().rev() {
            let class = match best_worst {
                Some((best, _)) if lap.number == best => Some("best"),
                Some((_, worst)) if lap.number == worst => Some("worst"),
                _ => None,
            };
            let (row, _, _) = make_lap_row(
                &tf("clock.lap_n", &[("n", &lap.number.to_string())]),
                &format_stopwatch(lap.split_ms),
                &format_stopwatch(lap.total_ms),
                class,
            );
            self.laps_box.append(&row);
        }
    }
}

fn make_lap_row(title: &str, split: &str, total: &str, highlight: Option<&str>) -> (GtkBox, Label, Label) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["clk-lap-row"])
        .build();
    if let Some(cls) = highlight {
        row.add_css_class(cls);
    }
    let l_num = Label::builder()
        .label(title)
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["clk-lap-cell"])
        .build();
    let l_split = Label::builder()
        .label(split)
        .xalign(1.0)
        .width_request(100)
        .css_classes(["clk-lap-cell"])
        .build();
    let l_total = Label::builder()
        .label(total)
        .xalign(1.0)
        .width_request(100)
        .css_classes(["clk-lap-cell"])
        .build();
    row.append(&l_num);
    row.append(&l_split);
    row.append(&l_total);
    (row, l_split, l_total)
}

/// Esfera analógica de precisión del cronómetro de macOS (60s principal + subesfera de 30m + lectura digital).
fn draw_analog_stopwatch(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    dark: bool,
    total_ms: u64,
    lap_ms: u64,
    has_laps: bool,
) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.5 - 4.0).max(20.0);
    let ink = if dark { (0.94, 0.94, 0.96) } else { (0.12, 0.12, 0.14) };

    // 240 marcas (0.25 s) en el borde principal
    for i in 0..240 {
        let ang = f64::from(i) * TAU / 240.0;
        let (s, c) = ang.sin_cos();
        let major = i % 20 == 0;
        let second = i % 4 == 0;
        let r0 = r * if major { 0.85 } else if second { 0.89 } else { 0.93 };
        let r1 = r * 0.98;
        cr.set_source_rgba(ink.0, ink.1, ink.2, if major { 0.92 } else if second { 0.55 } else { 0.25 });
        cr.set_line_width(if major { 1.6 } else if second { 1.1 } else { 0.7 });
        cr.move_to(cx + s * r0, cy - c * r0);
        cr.line_to(cx + s * r1, cy - c * r1);
        let _ = cr.stroke();
    }

    // Números 5..60
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
    cr.set_font_size(r * 0.145);
    for n in (5..=60).step_by(5) {
        let ang = f64::from(n % 60) * TAU / 60.0;
        let (s, c) = ang.sin_cos();
        let txt = n.to_string();
        if let Ok(ext) = cr.text_extents(&txt) {
            let nr = r * 0.72;
            let tx = cx + s * nr - ext.width() * 0.5 - ext.x_bearing();
            let ty = cy - c * nr + ext.height() * 0.5;
            cr.set_source_rgb(ink.0, ink.1, ink.2);
            cr.move_to(tx, ty);
            let _ = cr.show_text(&txt);
        }
    }

    // Subesfera superior de 30 minutos
    let sub_cy = cy - r * 0.30;
    let sub_r = r * 0.22;
    for i in 0..60 {
        let ang = f64::from(i) * TAU / 60.0;
        let (s, c) = ang.sin_cos();
        let major = i % 10 == 0;
        let r0 = sub_r * if major { 0.72 } else { 0.84 };
        cr.set_source_rgba(ink.0, ink.1, ink.2, if major { 0.75 } else { 0.35 });
        cr.set_line_width(if major { 1.2 } else { 0.7 });
        cr.move_to(cx + s * r0, sub_cy - c * r0);
        cr.line_to(cx + s * sub_r, sub_cy - c * sub_r);
        let _ = cr.stroke();
    }
    let mins = (total_ms as f64 / 60_000.0) % 30.0;
    let min_ang = mins * TAU / 30.0;
    let (ms, mc) = min_ang.sin_cos();
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_width(1.8);
    cr.set_source_rgb(ORANGE.0, ORANGE.1, ORANGE.2);
    cr.move_to(cx, sub_cy);
    cr.line_to(cx + ms * sub_r * 0.78, sub_cy - mc * sub_r * 0.78);
    let _ = cr.stroke();
    cr.arc(cx, sub_cy, 2.5, 0.0, TAU);
    let _ = cr.fill();

    // Lectura digital pequeña debajo del centro
    let text = format_stopwatch(total_ms);
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
    cr.set_font_size(r * 0.16);
    if let Ok(ext) = cr.text_extents(&text) {
        cr.set_source_rgba(ink.0, ink.1, ink.2, 0.85);
        cr.move_to(cx - ext.width() * 0.5 - ext.x_bearing(), cy + r * 0.38);
        let _ = cr.show_text(&text);
    }

    // Aguja azul de vuelta en curso (si hay vueltas)
    if has_laps {
        let lap_sec = (lap_ms as f64 / 1000.0) % 60.0;
        let lang = lap_sec * TAU / 60.0;
        let (ls, lc) = lang.sin_cos();
        cr.set_line_width(2.0);
        cr.set_source_rgb(LAP_BLUE.0, LAP_BLUE.1, LAP_BLUE.2);
        cr.move_to(cx - ls * r * 0.16, cy + lc * r * 0.16);
        cr.line_to(cx + ls * r * 0.90, cy - lc * r * 0.90);
        let _ = cr.stroke();
    }

    // Aguja principal naranja
    let sec = (total_ms as f64 / 1000.0) % 60.0;
    let sang = sec * TAU / 60.0;
    let (ss, sc) = sang.sin_cos();
    cr.set_line_width(2.2);
    cr.set_source_rgb(ORANGE.0, ORANGE.1, ORANGE.2);
    cr.move_to(cx - ss * r * 0.18, cy + sc * r * 0.18);
    cr.line_to(cx + ss * r * 0.92, cy - sc * r * 0.92);
    let _ = cr.stroke();

    // Eje central hueco
    cr.set_source_rgb(ORANGE.0, ORANGE.1, ORANGE.2);
    cr.arc(cx, cy, 4.5, 0.0, TAU);
    let _ = cr.fill();
    cr.set_source_rgb(if dark { 0.12 } else { 0.96 }, if dark { 0.12 } else { 0.96 }, if dark { 0.13 } else { 0.97 });
    cr.arc(cx, cy, 2.0, 0.0, TAU);
    let _ = cr.fill();
}
