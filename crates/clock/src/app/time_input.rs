//! Selector numérico de hora estilo macOS (`HH:MM` para Alarmas o `HH:MM:SS` para Temporizadores):
//! el segmento activo se resalta en naranja y acepta escritura directa con el teclado, flechas ↑/↓,
//! ←/→, Tab y rueda del ratón.

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerKey, EventControllerScroll,
    EventControllerScrollFlags, Label, Orientation, Overlay,
};
use malus_de_common::config::DisplaysConfig;
use malus_de_ui::tokens::concentric_radius;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ORANGE: (f64, f64, f64) = (1.0, 0.584, 0.0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TimeSize {
    Medium,
    Compact,
    Large,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TimeMode {
    /// `HH:MM` con rango de hora `1..=12` (12h) o `0..=23` (24h).
    Alarm { clock_24h: bool },
    /// `HH:MM:SS` con horas `0..=23`, minutos `0..=59`, segundos `0..=59`.
    Duration,
}

pub struct TimeInput {
    pub widget: Overlay,
    bg: DrawingArea,
    mode: TimeMode,
    values: Rc<RefCell<[u8; 3]>>,
    buttons: Vec<Button>,
    active: Rc<Cell<usize>>,
    typing_buf: Rc<Cell<Option<u8>>>,
    on_change: Rc<RefCell<Option<Box<dyn Fn()>>>>,
}

impl TimeInput {
    pub fn new(mode: TimeMode, size: TimeSize, initial: [u8; 3]) -> Rc<Self> {
        let count = match mode {
            TimeMode::Alarm { .. } => 2,
            TimeMode::Duration => 3,
        };
        let size_cls = match size {
            TimeSize::Medium => "medium",
            TimeSize::Compact => "compact",
            TimeSize::Large => "large",
        };
        let inner = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Center)
            .valign(Align::Center)
            .spacing(2)
            .css_classes(["clk-time-edit", size_cls])
            .build();

        let values = Rc::new(RefCell::new(initial));
        let active = Rc::new(Cell::new(0usize));
        let typing_buf = Rc::new(Cell::new(None::<u8>));
        let on_change: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let mut buttons = Vec::with_capacity(count);

        for i in 0..count {
            if i > 0 {
                let colon = Label::builder()
                    .label(":")
                    .css_classes(["clk-time-colon"])
                    .build();
                inner.append(&colon);
            }
            let btn = Button::builder()
                .label(format_seg(mode, i, initial[i]))
                .has_frame(false)
                .css_classes(["clk-time-seg"])
                .build();
            inner.append(&btn);
            buttons.push(btn);
        }

        let bg = DrawingArea::builder()
            .can_target(false)
            .hexpand(true)
            .vexpand(false)
            .build();
        let widget = Overlay::builder()
            .halign(Align::Center)
            .valign(Align::Center)
            .focusable(true)
            .build();
        widget.set_child(Some(&bg));
        widget.add_overlay(&inner);
        widget.set_measure_overlay(&inner, true);

        let this = Rc::new(Self {
            widget,
            bg,
            mode,
            values,
            buttons,
            active,
            typing_buf,
            on_change,
        });
        {
            let weak = Rc::downgrade(&this);
            this.bg.set_draw_func(move |area, cr, w, h| {
                let (wf, hf) = (w as f64, h as f64);
                if wf < 4.0 || hf < 4.0 {
                    return;
                }
                let dark = malus_de_ui::glass::widget_is_dark(area);
                let win_r = DisplaysConfig::current_window_corner_radius();
                let outer_r = concentric_radius(win_r, 10.0, hf);

                malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, outer_r);
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.045);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.045);
                }
                let _ = cr.fill();

                malus_de_ui::shape::squircle(
                    cr,
                    0.5,
                    0.5,
                    wf - 1.0,
                    hf - 1.0,
                    (outer_r - 0.5).max(0.0),
                );
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
                }
                cr.set_line_width(1.0);
                let _ = cr.stroke();

                // Resaltado squircle naranja detrás del segmento activo (en coordenadas de `area`).
                if let Some(t) = weak.upgrade() {
                    if let Some(btn) = t.buttons.get(t.active.get()) {
                        if let Some(b) = btn.compute_bounds(area) {
                            let (bx, by, bw, bh) = (
                                f64::from(b.x()),
                                f64::from(b.y()),
                                f64::from(b.width()),
                                f64::from(b.height()),
                            );
                            if bw > 2.0 && bh > 2.0 {
                                let seg_r = (outer_r - 14.0).clamp(6.0, bh * 0.42);
                                malus_de_ui::shape::squircle(cr, bx, by, bw, bh, seg_r);
                                cr.set_source_rgb(ORANGE.0, ORANGE.1, ORANGE.2);
                                let _ = cr.fill();
                            }
                        }
                    }
                }
            });
        }
        this.refresh();

        for (i, btn) in this.buttons.iter().enumerate() {
            let weak = Rc::downgrade(&this);
            btn.connect_clicked(move |_| {
                if let Some(t) = weak.upgrade() {
                    t.set_active(i);
                    t.widget.grab_focus();
                }
            });

            let scroll = EventControllerScroll::new(
                EventControllerScrollFlags::VERTICAL | EventControllerScrollFlags::DISCRETE,
            );
            let weak = Rc::downgrade(&this);
            scroll.connect_scroll(move |_, _, dy| {
                if let Some(t) = weak.upgrade() {
                    t.set_active(i);
                    t.step(i, if dy < 0.0 { 1 } else { -1 });
                }
                glib::Propagation::Stop
            });
            btn.add_controller(scroll);
        }

        let key = EventControllerKey::new();
        let weak = Rc::downgrade(&this);
        key.connect_key_pressed(move |_, keyval, _, _| {
            let Some(t) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            t.handle_key(keyval)
        });
        this.widget.add_controller(key);

        // Si el foco cae sobre cualquiera de los botones hijos, capturamos también las teclas.
        for btn in &this.buttons {
            let key = EventControllerKey::new();
            let weak = Rc::downgrade(&this);
            key.connect_key_pressed(move |_, keyval, _, _| {
                let Some(t) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                t.handle_key(keyval)
            });
            btn.add_controller(key);
        }

        this
    }

    pub fn set_on_change(&self, f: impl Fn() + 'static) {
        *self.on_change.borrow_mut() = Some(Box::new(f));
    }

    pub fn values(&self) -> [u8; 3] {
        *self.values.borrow()
    }

    pub fn set_values(&self, vals: [u8; 3]) {
        *self.values.borrow_mut() = vals;
        self.typing_buf.set(None);
        self.refresh();
    }

    pub fn total_seconds(&self) -> u64 {
        let [h, m, s] = *self.values.borrow();
        u64::from(h) * 3600 + u64::from(m) * 60 + u64::from(s)
    }

    pub fn set_total_seconds(&self, secs: u64) {
        let h = ((secs / 3600).min(23)) as u8;
        let m = ((secs % 3600) / 60) as u8;
        let s = (secs % 60) as u8;
        self.set_values([h, m, s]);
    }

    pub fn set_active(&self, idx: usize) {
        let idx = idx.min(self.buttons.len().saturating_sub(1));
        self.active.set(idx);
        self.typing_buf.set(None);
        self.refresh();
    }

    fn bounds(&self, idx: usize) -> (u8, u8) {
        match (self.mode, idx) {
            (TimeMode::Alarm { clock_24h: false }, 0) => (1, 12),
            (TimeMode::Alarm { clock_24h: true }, 0) => (0, 23),
            (TimeMode::Duration, 0) => (0, 23),
            _ => (0, 59),
        }
    }

    fn step(&self, idx: usize, delta: i32) {
        let (min, max) = self.bounds(idx);
        let span = i32::from(max - min) + 1;
        let cur = i32::from(self.values.borrow()[idx]) - i32::from(min);
        let next = (cur + delta).rem_euclid(span) + i32::from(min);
        self.values.borrow_mut()[idx] = next as u8;
        self.typing_buf.set(None);
        self.refresh();
        self.notify();
    }

    fn push_digit(&self, digit: u8) {
        let idx = self.active.get();
        let (min, max) = self.bounds(idx);
        let next = if let Some(prev) = self.typing_buf.get() {
            let combined = prev.saturating_mul(10).saturating_add(digit);
            if combined <= max && combined >= min {
                self.typing_buf.set(None);
                // Al completar dos dígitos pasamos al siguiente segmento automáticamente.
                let next_idx = (idx + 1).min(self.buttons.len() - 1);
                self.values.borrow_mut()[idx] = combined;
                self.active.set(next_idx);
                self.refresh();
                self.notify();
                return;
            }
            // Si no cabe con el dígito anterior, empieza de cero con este dígito.
            self.typing_buf.set(Some(digit));
            digit.clamp(min, max)
        } else {
            self.typing_buf.set(Some(digit));
            if digit == 0 && min == 1 {
                // Escribir '0' en hora 12h prepara '01'..'09' sin romper el rango.
                self.values.borrow()[idx]
            } else {
                digit.clamp(min, max)
            }
        };
        self.values.borrow_mut()[idx] = next;
        self.refresh();
        self.notify();
    }

    fn handle_key(&self, keyval: gdk::Key) -> glib::Propagation {
        let idx = self.active.get();
        match keyval {
            gdk::Key::Up => {
                self.step(idx, 1);
                glib::Propagation::Stop
            }
            gdk::Key::Down => {
                self.step(idx, -1);
                glib::Propagation::Stop
            }
            gdk::Key::Left => {
                self.set_active(idx.saturating_sub(1));
                glib::Propagation::Stop
            }
            gdk::Key::Right | gdk::Key::colon => {
                self.set_active((idx + 1).min(self.buttons.len() - 1));
                glib::Propagation::Stop
            }
            gdk::Key::BackSpace => {
                let (min, _) = self.bounds(idx);
                self.values.borrow_mut()[idx] = min;
                self.typing_buf.set(None);
                self.refresh();
                self.notify();
                glib::Propagation::Stop
            }
            k => {
                if let Some(ch) = k.to_unicode() {
                    if let Some(d) = ch.to_digit(10) {
                        self.push_digit(d as u8);
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            }
        }
    }

    pub fn queue_redraw(&self) {
        self.bg.queue_draw();
    }

    fn refresh(&self) {
        let vals = *self.values.borrow();
        let active = self.active.get();
        for (i, btn) in self.buttons.iter().enumerate() {
            btn.set_label(&format_seg(self.mode, i, vals[i]));
            if i == active {
                btn.add_css_class("active");
            } else {
                btn.remove_css_class("active");
            }
        }
        self.bg.queue_draw();
    }

    fn notify(&self) {
        if let Some(f) = self.on_change.borrow().as_ref() {
            f();
        }
    }
}

fn format_seg(mode: TimeMode, idx: usize, val: u8) -> String {
    match (mode, idx) {
        (TimeMode::Alarm { clock_24h: false }, 0) => format!("{val}"),
        _ => format!("{val:02}"),
    }
}
