//! Pestaña inteligente con etiqueta `MarqueeLabel` (pausa + desplazamiento suave con desvanecido
//! lateral y `0 % GPU` cuando el texto cabe o la ventana no tiene foco).

use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerMotion, GestureClick, Image,
    Orientation,
};
use malus_de_ui::shape;
use malus_de_ui::tokens::Rgba;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use terminal_core::marquee::MarqueeState;
use terminal_core::profile::Rgb;

#[link(name = "pangocairo-1.0")]
extern "C" {
    fn pango_cairo_show_layout(cr: *mut libc::c_void, layout: *mut libc::c_void);
}

fn pango_show_layout(cr: &gtk4::cairo::Context, layout: &pango::Layout) {
    use gtk4::glib::object::ObjectType;
    unsafe {
        pango_cairo_show_layout(
            cr.to_raw_none() as *mut libc::c_void,
            layout.as_ptr() as *mut libc::c_void,
        );
    }
}

pub struct MarqueeTab {
    root: gtk4::Overlay,
    bg_area: DrawingArea,
    label_area: DrawingArea,
    title: Rc<RefCell<String>>,
    active: Rc<Cell<bool>>,
    hovered: Rc<Cell<bool>>,
    window_focused: Rc<Cell<bool>>,
    marquee_enabled: Rc<Cell<bool>>,
    unread_done: Rc<Cell<bool>>,
    fg_rgb: Rc<Cell<Rgb>>,
    marquee: Rc<RefCell<MarqueeState>>,
    /// Espera hasta el paso siguiente de la marquesina.
    marquee_timer: RefCell<Option<glib::SourceId>>,
}

impl MarqueeTab {
    pub fn new(
        initial_title: &str,
        marquee_enabled: bool,
        fg_rgb: Rgb,
        on_select: impl Fn() + 'static,
        on_close: impl Fn() + 'static,
    ) -> Rc<Self> {
        let title = Rc::new(RefCell::new(initial_title.to_string()));
        let active = Rc::new(Cell::new(false));
        let hovered = Rc::new(Cell::new(false));
        let window_focused = Rc::new(Cell::new(true));
        let marquee_enabled_cell = Rc::new(Cell::new(marquee_enabled));
        let unread_done = Rc::new(Cell::new(false));
        let fg_cell = Rc::new(Cell::new(fg_rgb));
        let marquee = Rc::new(RefCell::new(MarqueeState::default()));

        let bg_area = DrawingArea::builder()
            .hexpand(false)
            .vexpand(false)
            .width_request(196)
            .height_request(30)
            .can_target(false)
            .build();

        let label_area = DrawingArea::builder()
            .hexpand(true)
            .vexpand(false)
            .height_request(30)
            .width_request(146)
            .build();

        let close_icon = Image::from_icon_name("window-close-symbolic");
        close_icon.set_pixel_size(10);
        let close_btn = Button::builder()
            .child(&close_icon)
            .has_frame(false)
            .can_focus(false)
            .valign(Align::Center)
            .css_classes(["malus-terminal-tab-close"])
            .build();
        close_btn.connect_clicked(move |_| on_close());

        let right_spacer = GtkBox::builder()
            .width_request(14)
            .height_request(14)
            .can_target(false)
            .valign(Align::Center)
            .css_classes(["malus-terminal-tab-spacer"])
            .build();

        let inner = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .margin_start(7)
            .margin_end(7)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        inner.append(&close_btn);
        inner.append(&label_area);
        inner.append(&right_spacer);

        let root = gtk4::Overlay::builder()
            .child(&bg_area)
            .hexpand(false)
            .width_request(196)
            .valign(Align::Center)
            .css_classes(["malus-terminal-tab"])
            .build();
        root.add_overlay(&inner);
        root.set_measure_overlay(&inner, true);

        let tab = Rc::new(Self {
            root,
            bg_area,
            label_area,
            title,
            active,
            hovered,
            window_focused,
            marquee_enabled: marquee_enabled_cell,
            unread_done,
            fg_rgb: fg_cell,
            marquee,
            marquee_timer: RefCell::new(None),
        });

        // Fondo squircle translúcido de la pestaña (superelipse n = 4.2)
        {
            let active_c = tab.active.clone();
            let hover_c = tab.hovered.clone();
            let fg_c = tab.fg_rgb.clone();
            tab.bg_area.set_draw_func(move |_, cr, w, h| {
                let (w, h) = (w as f64, h as f64);
                if w <= 2.0 || h <= 2.0 {
                    return;
                }
                const TAB_SQUIRCLE_RADIUS: f64 = 11.0;
                let (r, g, b) = fg_c.get().as_f64();
                let alpha = if active_c.get() {
                    0.075
                } else if hover_c.get() {
                    0.045
                } else {
                    0.015
                };
                shape::squircle(cr, 0.0, 0.0, w, h, TAB_SQUIRCLE_RADIUS);
                shape::fill(cr, Rgba::new(r, g, b, alpha));
                if active_c.get() {
                    shape::hairline(cr, 0.0, 0.0, w, h, TAB_SQUIRCLE_RADIUS, Rgba::new(r, g, b, 0.11));
                } else if hover_c.get() {
                    shape::hairline(cr, 0.0, 0.0, w, h, TAB_SQUIRCLE_RADIUS, Rgba::new(r, g, b, 0.05));
                }
            });
        }

        // Dibujo de texto con marquesina suave + desvanecido lateral
        {
            let tab_w = Rc::downgrade(&tab);
            tab.label_area.set_draw_func(move |area, cr, w, h| {
                let Some(t) = tab_w.upgrade() else {
                    return;
                };
                let (vw, vh) = (w as f64, h as f64);
                if vw <= 4.0 || vh <= 4.0 {
                    return;
                }

                let prefix_x = t.unread_dot_width();
                if prefix_x > 0.0 {
                    cr.set_source_rgba(0.18, 0.58, 1.0, 0.95);
                    cr.arc(4.0, vh / 2.0, 3.0, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }

                let avail_w = (vw - prefix_x).max(4.0);
                let layout = t.title_layout(area);
                let (tw_i, th_i) = layout.pixel_size();
                let text_w = tw_i as f64;
                let text_h = th_i as f64;

                let offset = t.marquee.borrow().offset();
                let x = if text_w <= avail_w {
                    prefix_x + (avail_w - text_w) * 0.5
                } else {
                    prefix_x - offset
                };
                let y = (vh - text_h) * 0.5;

                cr.save().ok();
                cr.rectangle(prefix_x, 0.0, avail_w, vh);
                cr.clip();

                let (r, g, b) = t.fg_rgb.get().as_f64();
                let alpha = if t.active.get() { 0.95 } else { 0.66 };
                cr.set_source_rgba(r, g, b, alpha);
                cr.move_to(x, y);
                pango_show_layout(cr, &layout);
                cr.restore().ok();

                // Si desborda y está activa/hover con ventana enfocada, arrancar la marquesina
                if text_w > avail_w + 1.0
                    && t.marquee_enabled.get()
                    && t.window_focused.get()
                    && (t.active.get() || t.hovered.get())
                {
                    t.start_marquee();
                }
            });
        }

        // Selección al hacer clic en la etiqueta
        let click = GestureClick::new();
        click.connect_pressed(move |_, _, _, _| on_select());
        tab.label_area.add_controller(click);

        // Hover
        let motion = EventControllerMotion::new();
        {
            let tab_w = Rc::downgrade(&tab);
            motion.connect_enter(move |_, _, _| {
                if let Some(t) = tab_w.upgrade() {
                    t.hovered.set(true);
                    t.bg_area.queue_draw();
                    t.label_area.queue_draw();
                }
            });
        }
        {
            let tab_w = Rc::downgrade(&tab);
            motion.connect_leave(move |_| {
                if let Some(t) = tab_w.upgrade() {
                    t.hovered.set(false);
                    if !t.active.get() {
                        t.reset_marquee();
                    }
                    t.bg_area.queue_draw();
                    t.label_area.queue_draw();
                }
            });
        }
        tab.root.add_controller(motion);

        tab
    }

    pub fn widget(&self) -> &gtk4::Overlay {
        &self.root
    }

    pub fn set_title(&self, next: &str) {
        let mut cur = self.title.borrow_mut();
        if *cur != next {
            *cur = next.to_string();
            drop(cur);
            self.reset_marquee();
            self.label_area.queue_draw();
        }
    }

    pub fn set_active(&self, active: bool) {
        if self.active.replace(active) != active {
            if active {
                self.unread_done.set(false);
            } else {
                self.reset_marquee();
            }
            self.bg_area.queue_draw();
            self.label_area.queue_draw();
        }
    }

    pub fn set_window_focused(&self, focused: bool) {
        if self.window_focused.replace(focused) != focused {
            if !focused {
                self.reset_marquee();
            }
            self.label_area.queue_draw();
        }
    }

    pub fn set_marquee_enabled(&self, enabled: bool) {
        if self.marquee_enabled.replace(enabled) != enabled {
            if !enabled {
                self.reset_marquee();
            }
            self.label_area.queue_draw();
        }
    }

    pub fn set_fg_rgb(&self, fg: Rgb) {
        if self.fg_rgb.replace(fg) != fg {
            self.bg_area.queue_draw();
            self.label_area.queue_draw();
        }
    }

    pub fn set_unread_done(&self, unread: bool) {
        if self.unread_done.replace(unread) != unread {
            self.label_area.queue_draw();
        }
    }

    /// Ancho que ocupa el punto de «comando terminado» delante del título.
    fn unread_dot_width(&self) -> f64 {
        if self.unread_done.get() && !self.active.get() {
            12.0
        } else {
            0.0
        }
    }

    fn title_layout(&self, area: &DrawingArea) -> pango::Layout {
        let layout = pango::Layout::new(&area.pango_context());
        let mut fd = pango::FontDescription::from_string("Sans 11.5");
        if self.active.get() {
            fd.set_weight(pango::Weight::Medium);
        }
        layout.set_font_description(Some(&fd));
        layout.set_text(&self.title.borrow());
        layout
    }

    /// Vuelve al principio. Si sigue sin caber, el siguiente dibujado la arranca de nuevo.
    fn reset_marquee(&self) {
        if let Some(id) = self.marquee_timer.take() {
            id.remove();
        }
        self.marquee.borrow_mut().reset();
    }

    fn start_marquee(self: &Rc<Self>) {
        if self.marquee_timer.borrow().is_none() {
            self.step_marquee(0.0);
        }
    }

    /// Avanza la marquesina y programa el paso siguiente. Solo redibuja si el texto se movió, así
    /// que las pausas no cuestan nada.
    fn step_marquee(self: &Rc<Self>, dt_secs: f64) {
        let area = &self.label_area;
        let before = self.marquee.borrow().offset();
        let wait = self.marquee.borrow_mut().step(
            dt_secs,
            f64::from(self.title_layout(area).pixel_size().0),
            f64::from(area.width()) - self.unread_dot_width(),
            self.active.get() || self.hovered.get(),
            // Sin verse no avanza; al volver a mostrarse se redibuja y arranca de nuevo.
            self.window_focused.get() && area.is_mapped(),
            self.marquee_enabled.get(),
        );
        if self.marquee.borrow().offset() != before {
            area.queue_draw();
        }
        let Some(wait) = wait else {
            return;
        };
        let tab_w = Rc::downgrade(self);
        let since = Instant::now();
        let id = glib::timeout_add_local_once(wait, move || {
            if let Some(t) = tab_w.upgrade() {
                t.marquee_timer.take();
                t.step_marquee(since.elapsed().as_secs_f64());
            }
        });
        self.marquee_timer.replace(Some(id));
    }
}
