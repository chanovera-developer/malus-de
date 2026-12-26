//! «Ajustar color…»: histograma con sus topes y los reguladores, con la imagen cambiando detrás.

use super::widgets;
use super::window::Win;
use super::work;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Orientation, Scale};
use malus_de_common::i18n::t;
use preview_core::document::Source;
use preview_core::raster::{Adjust, Raster};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Get = fn(&mut Adjust) -> &mut f64;

const SLIDERS: [(&str, f64, Get); 10] = [
    ("exposure", -1.0, |a| &mut a.exposure),
    ("contrast", -1.0, |a| &mut a.contrast),
    ("highlights", -1.0, |a| &mut a.highlights),
    ("shadows", -1.0, |a| &mut a.shadows),
    ("saturation", -1.0, |a| &mut a.saturation),
    ("temperature", -1.0, |a| &mut a.temperature),
    ("tint", -1.0, |a| &mut a.tint),
    ("sepia", 0.0, |a| &mut a.sepia),
    ("sharpness", -1.0, |a| &mut a.sharpness),
    ("gamma", -1.0, |a| &mut a.gamma),
];

struct Panel {
    win: Rc<Win>,
    doc: u64,
    page: u64,
    original: Raster,
    /// Versión pequeña con la que se responde mientras se arrastra.
    now: RefCell<Adjust>,
    busy: Cell<bool>,
    again: Cell<bool>,
    quiet: Cell<bool>,
    scales: RefCell<Vec<Scale>>,
    graph: DrawingArea,
    done: Cell<bool>,
}

impl Panel {
    fn apply(self: &Rc<Self>) {
        self.graph.queue_draw();
        if self.busy.replace(true) {
            self.again.set(true);
            return;
        }
        let (img, a) = (self.original.clone(), *self.now.borrow());
        let me = self.clone();
        work::background(
            move || if a == Adjust::default() { img } else { img.adjusted(&a) },
            move |new| {
                me.busy.set(false);
                me.put(new);
                if me.again.replace(false) {
                    me.apply();
                }
            },
        );
    }

    fn put(&self, img: Raster) {
        if self.done.get() && self.now.borrow().eq(&Adjust::default()) {
            return;
        }
        self.win.with(self.doc, |d| {
            if let Some(p) = d.page_mut(self.page) {
                p.source = Source::Image(img);
            }
        });
        self.win.canvas.sync();
    }

    fn show(&self) {
        self.quiet.set(true);
        let mut a = *self.now.borrow();
        for (s, (_, _, get)) in self.scales.borrow().iter().zip(SLIDERS) {
            s.set_value(*get(&mut a));
        }
        self.quiet.set(false);
    }
}

pub fn show(win: &Rc<Win>) {
    let Some(p) = win.canvas.current_page() else { return };
    let Some(img) = p.image().cloned() else { return };
    win.canvas.commit_editor();
    let window = gtk4::Window::builder().title(t("preview.adjust_title")).transient_for(&win.window).resizable(false).default_width(300).css_classes(["pv-dialog", "pv-panel"]).build();
    window.set_application(Some(&win.app.gtk));
    let bar = GtkBox::builder().css_classes(["pv-panel-bar"]).build();
    bar.append(&malus_de_ui::lights::traffic_lights(malus_de_ui::lights::Lights::CloseWithDimmed));
    let l = widgets::label(t("preview.adjust_title"), "pv-panel-title");
    l.set_hexpand(true);
    l.set_halign(Align::Center);
    l.set_margin_end(54);
    bar.append(&l);
    window.set_titlebar(Some(&gtk4::WindowHandle::builder().child(&bar).build()));
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).margin_start(14).margin_end(14).margin_top(4).margin_bottom(14).build();

    let graph = DrawingArea::builder().content_height(96).css_classes(["pv-histogram"]).build();
    let panel = Rc::new(Panel {
        win: win.clone(),
        doc: win.doc_id(),
        page: p.id,
        original: img.clone(),
        now: RefCell::default(),
        busy: Cell::default(),
        again: Cell::default(),
        quiet: Cell::default(),
        scales: RefCell::default(),
        graph: graph.clone(),
        done: Cell::default(),
    });
    // Un solo paso atrás para todo lo que se toque aquí.
    win.with(panel.doc, |d| d.checkpoint(t("preview.undo_color")));

    let bins = img.histogram();
    let top = bins.iter().flat_map(|c| c[2..254].iter()).copied().max().unwrap_or(1).max(1) as f64;
    {
        let me = panel.clone();
        graph.set_draw_func(move |a, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h) - 12.0);
            let fg = a.color();
            let ink = |k: f64| (f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), k);
            let (r, g, b, al) = ink(0.06);
            malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, 8.0);
            cr.set_source_rgba(r, g, b, al);
            let _ = cr.fill_preserve();
            let _ = cr.save();
            cr.clip();
            cr.set_operator(cairo::Operator::Over);
            for (c, col) in bins.iter().zip([(0.95, 0.30, 0.28), (0.32, 0.78, 0.38), (0.30, 0.52, 0.96)]) {
                cr.move_to(0.0, h);
                for (i, v) in c.iter().enumerate() {
                    cr.line_to(i as f64 / 255.0 * w, h - (f64::from(*v) / top).min(1.0).sqrt() * (h - 6.0));
                }
                cr.line_to(w, h);
                cr.close_path();
                cr.set_source_rgba(col.0, col.1, col.2, 0.42);
                let _ = cr.fill();
            }
            let _ = cr.restore();
            let a = *me.now.borrow();
            for (x, v) in [(a.black, 0.12), (a.white, 0.95)] {
                let x = (x * w).clamp(5.0, w - 5.0);
                cr.move_to(x, h + 1.0);
                cr.line_to(x + 5.0, h + 10.0);
                cr.line_to(x - 5.0, h + 10.0);
                cr.close_path();
                cr.set_source_rgb(v, v, v);
                let _ = cr.fill_preserve();
                let (r, g, b, al) = ink(0.45);
                cr.set_source_rgba(r, g, b, al);
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            }
        });
    }
    // Arrastrar el tope más cercano.
    let drag = gtk4::GestureDrag::new();
    let which = Rc::new(Cell::new(false));
    {
        let (me, w) = (panel.clone(), which.clone());
        drag.connect_drag_begin(move |g, x, _| {
            let width = g.widget().map_or(1, |w| w.width()).max(1);
            let v = x / f64::from(width);
            let a = *me.now.borrow();
            w.set((v - a.white).abs() < (v - a.black).abs());
        });
        let me = panel.clone();
        drag.connect_drag_update(move |g, dx, _| {
            let width = f64::from(g.widget().map_or(1, |w| w.width()).max(1));
            let v = ((g.start_point().map_or(0.0, |p| p.0) + dx) / width).clamp(0.0, 1.0);
            {
                let mut a = me.now.borrow_mut();
                if which.get() { a.white = v.max(a.black + 0.02).min(1.0) } else { a.black = v.min(a.white - 0.02).max(0.0) }
            }
            me.apply();
        });
    }
    graph.add_controller(drag);
    root.append(&graph);

    let auto = Button::builder().label(t("preview.auto_levels")).has_frame(false).halign(Align::Center).build();
    malus_de_ui::button::style(&auto, malus_de_ui::button::Look::Soft, 12, 3);
    let (me, im) = (panel.clone(), img);
    auto.connect_clicked(move |_| {
        let (b, w) = im.auto_levels();
        {
            let mut a = me.now.borrow_mut();
            (a.black, a.white) = (b, w);
        }
        me.apply();
    });
    root.append(&auto);
    let grid = gtk4::Grid::builder().column_spacing(10).row_spacing(5).build();
    for (i, (key, lo, get)) in SLIDERS.into_iter().enumerate() {
        let l = widgets::label(t(&format!("preview.adjust_{key}")), "pv-form-label");
        let s = malus_de_ui::range::new(lo, 1.0, 0.01);
        s.set_hexpand(true);
        s.set_value(0.0);
        let me = panel.clone();
        s.connect_value_changed(move |s| {
            if me.quiet.get() {
                return;
            }
            // Cerca del centro, el centro.
            let v = if s.value().abs() < 0.03 { 0.0 } else { s.value() };
            *get(&mut me.now.borrow_mut()) = v;
            me.apply();
        });
        grid.attach(&l, 0, i as i32, 1, 1);
        grid.attach(&s, 1, i as i32, 1, 1);
        panel.scales.borrow_mut().push(s);
    }
    root.append(&grid);
    let reset = Button::builder().label(t("preview.reset_all")).has_frame(false).halign(Align::End).margin_top(4).build();
    malus_de_ui::button::style(&reset, malus_de_ui::button::Look::Soft, 12, 3);
    let me = panel.clone();
    reset.connect_clicked(move |_| {
        *me.now.borrow_mut() = Adjust::default();
        me.show();
        me.apply();
    });
    root.append(&reset);
    window.set_child(Some(&root));
    malus_de_ui::modal::keys(&window, None);
    let me = panel;
    window.connect_close_request(move |_| {
        me.done.set(true);
        if *me.now.borrow() == Adjust::default() {
            // No se tocó nada: como si no se hubiera abierto.
            me.win.with(me.doc, |d| d.cancel_checkpoint());
        }
        me.win.pages_changed();
        // Los reguladores guardan el panel: soltarlos rompe el ciclo.
        me.scales.borrow_mut().clear();
        me.graph.unset_draw_func();
        glib::Propagation::Proceed
    });
    // Si el documento se cierra antes, el panel se va con él.
    window.set_destroy_with_parent(true);
    window.present();
}
