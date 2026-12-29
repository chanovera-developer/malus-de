//! «Ordenar pantallas»: se arrastran a su sitio, una sobre otra con Control para duplicarla, y la
//! barra de menús a la que tenga que ser la principal.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::cairo::Context;
use gtk4::prelude::*;
use gtk4::{gdk, pango, ApplicationWindow, Box as GtkBox, DrawingArea, EventControllerMotion, GestureDrag, Label};
use malus_de_common::config::DisplaysConfig;
use malus_de_common::display_layout::{snap, Rect};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::{button, list, paint, shape};

use crate::displays_pane::{friendly_display_name, load_hero_wallpaper_pixbuf, save_displays_and_reload};
use crate::sharing_sheets::{note, rows, title, Sheet};

/// Encaje al arrastrar, en píxeles del dibujo.
const REACH: f64 = 9.0;
const RADIUS: f64 = 7.0;
const BAR: f64 = 6.0;
/// Cuánto asoma una duplicada por detrás de la que copia.
const PEEK: f64 = 13.0;

/// De píxeles del escritorio a los del dibujo.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct View {
    zoom: f64,
    x: f64,
    y: f64,
}

impl View {
    /// Todas las pantallas centradas, con sitio alrededor para moverlas.
    fn of(cfg: &DisplaysConfig, width: f64, height: f64) -> Self {
        let rects: Vec<Rect> = cfg.desktop_outputs().into_iter().map(|i| cfg.outputs[i].rect()).collect();
        let edge = |f: fn(&Rect) -> i32, most: bool| {
            let values = rects.iter().map(f);
            f64::from(if most { values.max() } else { values.min() }.unwrap_or(0))
        };
        let (left, top) = (edge(|r| r.x, false), edge(|r| r.y, false));
        let (w, h) = ((edge(|r| r.x + r.w, true) - left).max(1.0), (edge(|r| r.y + r.h, true) - top).max(1.0));
        let zoom = (width * 0.7 / w).min(height * 0.62 / h);
        Self { zoom, x: (width - w * zoom) / 2.0 - left * zoom, y: (height - h * zoom) / 2.0 - top * zoom }
    }

    fn place(&self, r: &Rect) -> (f64, f64, f64, f64) {
        let z = self.zoom;
        (self.x + f64::from(r.x) * z, self.y + f64::from(r.y) * z, f64::from(r.w) * z, f64::from(r.h) * z)
    }
}

/// Lo que se está arrastrando.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    /// Una pantalla, dónde estaba, dónde va y si se está a punto de duplicar otra con ella.
    Screen { index: usize, from: Rect, at: Rect, copies: Option<usize> },
    /// La barra de menús, con el puntero encima de `over`.
    Bar { x: f64, y: f64, over: Option<usize> },
}

struct Board {
    window: ApplicationWindow,
    area: DrawingArea,
    cfg: RefCell<DisplaysConfig>,
    names: RefCell<Vec<String>>,
    view: Cell<View>,
    selected: Cell<usize>,
    grab: Cell<Option<Grab>>,
    wallpaper: Option<gdk_pixbuf::Pixbuf>,
    spot: Label,
    /// Lo que solo vale para una pantalla del escritorio, no para una duplicada.
    tools: RefCell<Vec<gtk4::Widget>>,
    changed: Rc<dyn Fn()>,
}

impl Board {
    fn width(&self) -> f64 {
        f64::from(self.area.width().max(1))
    }

    fn sync(&self) {
        let cfg = DisplaysConfig::load();
        self.selected.set(self.selected.get().min(cfg.outputs.len().saturating_sub(1)));
        *self.names.borrow_mut() = cfg.outputs.iter().map(friendly_display_name).collect();
        self.view.set(View::of(&cfg, self.width(), f64::from(self.area.height().max(1))));
        if let Some(output) = cfg.outputs.get(self.selected.get()) {
            let name = &self.names.borrow()[self.selected.get()];
            self.spot.set_label(&if output.is_mirror() {
                tf("settings_displays.arrange_mirrored", &[("name", name)])
            } else {
                tf("settings_displays.arrange_spot", &[("name", name), ("x", &output.x.to_string()), ("y", &output.y.to_string())])
            });
            for tool in self.tools.borrow().iter() {
                tool.set_sensitive(!output.is_mirror());
            }
        }
        *self.cfg.borrow_mut() = cfg;
        self.area.queue_draw();
    }

    fn change(&self, edit: impl FnOnce(&mut DisplaysConfig)) {
        let mut cfg = DisplaysConfig::load();
        edit(&mut cfg);
        save_displays_and_reload(&cfg);
        self.sync();
        (self.changed)();
    }

    /// Dónde se dibuja cada pantalla, de atrás adelante: las duplicadas asoman tras la que copian.
    fn places(&self) -> Vec<(usize, (f64, f64, f64, f64))> {
        let (cfg, view) = (self.cfg.borrow(), self.view.get());
        let mut out = Vec::new();
        for (i, output) in cfg.outputs.iter().enumerate().filter(|(_, o)| o.is_mirror()) {
            let source = cfg.outputs.iter().find(|o| Some(o.connector.as_str()) == output.mirror_of.as_deref());
            if let Some((x, y, w, h)) = source.map(|s| view.place(&s.rect())) {
                out.push((i, (x + PEEK, y + PEEK, w, h)));
            }
        }
        for i in cfg.desktop_outputs() {
            out.push((i, view.place(&cfg.outputs[i].rect())));
        }
        out
    }

    fn screen_at(&self, x: f64, y: f64, except: Option<usize>) -> Option<usize> {
        let inside = |&(i, (px, py, w, h)): &(usize, (f64, f64, f64, f64))| Some(i) != except && x >= px && x <= px + w && y >= py && y <= py + h;
        self.places().iter().rev().find(|p| inside(p)).map(|p| p.0)
    }

    fn on_bar(&self, x: f64, y: f64) -> bool {
        let cfg = self.cfg.borrow();
        let Some(main) = cfg.outputs.iter().position(|o| o.primary) else { return false };
        let (px, py, w, _) = self.view.get().place(&cfg.outputs[main].rect());
        cfg.desktop_outputs().len() > 1 && x >= px && x <= px + w && y >= py - 4.0 && y <= py + BAR + 4.0
    }

    fn begin(&self, x: f64, y: f64) {
        if self.on_bar(x, y) {
            self.grab.set(Some(Grab::Bar { x, y, over: None }));
        } else if let Some(index) = self.screen_at(x, y, None) {
            self.selected.set(index);
            let from = {
                let cfg = self.cfg.borrow();
                let own = cfg.outputs[index].rect();
                // Una duplicada sale de donde está la otra.
                let source = cfg.outputs.iter().find(|o| Some(o.connector.as_str()) == cfg.outputs[index].mirror_of.as_deref());
                source.map_or(own, |s| Rect { x: s.x, y: s.y, ..own })
            };
            self.sync();
            self.grab.set(Some(Grab::Screen { index, from, at: from, copies: None }));
        }
        self.area.queue_draw();
    }

    fn drag(&self, (x, y): (f64, f64), (dx, dy): (f64, f64), copying: bool) {
        let next = match self.grab.get() {
            Some(Grab::Bar { .. }) => {
                let over = self.screen_at(x + dx, y + dy, None).filter(|i| !self.cfg.borrow().outputs[*i].is_mirror());
                Grab::Bar { x: x + dx, y: y + dy, over }
            }
            Some(Grab::Screen { index, from, .. }) => {
                let zoom = self.view.get().zoom;
                let mut at = Rect { x: from.x + (dx / zoom).round() as i32, y: from.y + (dy / zoom).round() as i32, ..from };
                let under = self.screen_at(x + dx, y + dy, Some(index)).filter(|i| !self.cfg.borrow().outputs[*i].is_mirror());
                let copies = under.filter(|_| copying);
                if copies.is_none() {
                    let cfg = self.cfg.borrow();
                    let others: Vec<Rect> = cfg.desktop_outputs().into_iter().filter(|i| *i != index).map(|i| cfg.outputs[i].rect()).collect();
                    at = snap(at, &others, (REACH / zoom).round() as i32);
                }
                Grab::Screen { index, from, at, copies }
            }
            None => return,
        };
        self.grab.set(Some(next));
        self.area.queue_draw();
    }

    fn release(&self) {
        match self.grab.take() {
            Some(Grab::Bar { over: Some(index), .. }) if !self.cfg.borrow().outputs[index].primary => {
                self.selected.set(index);
                self.change(|cfg| cfg.set_primary_output(index));
            }
            Some(Grab::Screen { index, copies: Some(source), .. }) => self.change(|cfg| cfg.set_mirror(index, Some(source))),
            Some(Grab::Screen { index, from, at, .. }) if (at.x - from.x).abs() + (at.y - from.y).abs() > 8 => self.change(|cfg| {
                if cfg.outputs.get(index).is_some_and(|o| o.is_mirror()) {
                    cfg.set_mirror(index, None);
                }
                cfg.move_output(index, at.x, at.y);
            }),
            _ => self.area.queue_draw(),
        }
    }

    fn draw(&self, cr: &Context, w: f64, h: f64) {
        let dark = malus_de_ui::glass::widget_is_dark(&self.area);
        shape::squircle(cr, 0.0, 0.0, w, h, 14.0);
        shape::fill(cr, paint::foreground(&self.area).with_alpha(if dark { 0.06 } else { 0.05 }));
        let (cfg, accent) = (self.cfg.borrow(), paint::theme_accent(&self.area));
        let grab = self.grab.get();
        let mut places = self.places();
        if let Some(Grab::Screen { index, at, .. }) = grab {
            // La que se mueve, encima de las demás.
            places.retain(|p| p.0 != index);
            places.push((index, self.view.get().place(&at)));
        }
        for (i, (x, y, pw, ph)) in places {
            let output = &cfg.outputs[i];
            let moving = matches!(grab, Some(Grab::Screen { index, .. }) if index == i);
            let target = matches!(grab, Some(Grab::Screen { copies: Some(to), .. } | Grab::Bar { over: Some(to), .. }) if to == i);
            let copying = moving && matches!(grab, Some(Grab::Screen { copies: Some(_), .. }));
            // Encima de la que va a copiar, se transparenta para que se vea cuál es.
            if copying {
                cr.push_group();
            }
            let _ = cr.save();
            if moving {
                shape::soft_shadow(cr, x, y, pw, ph, RADIUS, 10.0);
            }
            shape::squircle(cr, x, y, pw, ph, RADIUS);
            cr.set_source_rgb(0.13, 0.15, 0.19);
            let _ = cr.fill_preserve();
            cr.clip();
            if let Some(picture) = &self.wallpaper {
                let (iw, ih) = (f64::from(picture.width()), f64::from(picture.height()));
                let zoom = (pw / iw).max(ph / ih);
                let _ = cr.save();
                cr.translate(x + (pw - iw * zoom) / 2.0, y + (ph - ih * zoom) / 2.0);
                cr.scale(zoom, zoom);
                cr.set_source_pixbuf(picture, 0.0, 0.0);
                let _ = cr.paint();
                let _ = cr.restore();
            }
            if output.is_mirror() {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
                let _ = cr.paint();
            }
            if output.primary && !matches!(grab, Some(Grab::Bar { .. })) {
                cr.rectangle(x, y, pw, BAR);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
                let _ = cr.fill();
            }
            let _ = cr.restore();
            shape::squircle(cr, x, y, pw, ph, RADIUS);
            let (color, line) = if target || i == self.selected.get() { (accent, 2.5) } else { (malus_de_ui::tokens::Rgba::new(1.0, 1.0, 1.0, 0.35), 1.0) };
            cr.set_line_width(line);
            shape::stroke_preserve(cr, color);
            cr.new_path();
            if copying {
                let _ = cr.pop_group_to_source();
                let _ = cr.paint_with_alpha(0.6);
            }
            if (output.is_mirror() && !moving) || (target && matches!(grab, Some(Grab::Screen { .. }))) {
                continue;
            }
            let label = if copying {
                t("settings_displays.arrange_will_mirror").to_string()
            } else {
                self.names.borrow().get(i).cloned().unwrap_or_default()
            };
            self.tag(cr, &label, x + pw / 2.0, y + ph / 2.0, pw - 12.0);
        }
        if let Some(Grab::Bar { x, y, .. }) = grab {
            if let Some(main) = cfg.outputs.iter().find(|o| o.primary) {
                let width = self.view.get().place(&main.rect()).2;
                shape::squircle(cr, x - width / 2.0, y - BAR / 2.0, width, BAR, 2.0);
                shape::fill(cr, malus_de_ui::tokens::Rgba::new(1.0, 1.0, 1.0, 0.95));
            }
        }
    }

    /// El nombre, en una pastilla oscura para que se lea sobre cualquier fondo.
    fn tag(&self, cr: &Context, text: &str, cx: f64, cy: f64, most: f64) {
        let layout = self.area.create_pango_layout(Some(text));
        let mut font = self.area.pango_context().font_description().unwrap_or_default();
        font.set_absolute_size(11.5 * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
        layout.set_ellipsize(pango::EllipsizeMode::End);
        let room = (most - 16.0).max(10.0);
        if f64::from(layout.pixel_size().0) > room {
            layout.set_width((room * f64::from(pango::SCALE)) as i32);
        }
        let (tw, th) = layout.pixel_size();
        let (tw, th) = (f64::from(tw), f64::from(th));
        shape::squircle(cr, cx - tw / 2.0 - 8.0, cy - th / 2.0 - 3.0, tw + 16.0, th + 6.0, 8.0);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.5);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.move_to(cx - tw / 2.0, cy - th / 2.0);
        pangocairo::functions::show_layout(cr, &layout);
    }
}

pub(crate) fn show(window: &ApplicationWindow, selected: usize, changed: Rc<dyn Fn()>) {
    let sheet = Sheet::new(window, t("settings_displays.arrange_title"), 640);
    sheet.body.append(&title(t("settings_displays.arrange_title")));
    sheet.body.append(&note(t("settings_displays.arrange_desc")));

    let area = DrawingArea::builder().content_height(270).hexpand(true).build();
    paint::repaint_on_accent_change(&area);
    let board = Rc::new(Board {
        window: window.clone(),
        area: area.clone(),
        cfg: RefCell::default(),
        names: RefCell::default(),
        view: Cell::default(),
        selected: Cell::new(selected),
        grab: Cell::new(None),
        wallpaper: load_hero_wallpaper_pixbuf(),
        spot: Label::builder().css_classes(["card-section-sub"]).hexpand(true).xalign(0.0).wrap(true).build(),
        tools: RefCell::default(),
        changed,
    });
    {
        let weak = Rc::downgrade(&board);
        area.set_draw_func(move |_, cr, w, h| {
            if let Some(board) = weak.upgrade() {
                board.draw(cr, f64::from(w), f64::from(h));
            }
        });
        let weak = Rc::downgrade(&board);
        area.connect_resize(move |_, _, _| {
            if let Some(board) = weak.upgrade() {
                board.sync();
            }
        });
    }
    let drag = GestureDrag::new();
    {
        let board = board.clone();
        drag.connect_drag_begin(move |gesture, x, y| {
            // Si no, arrastrar movería también la ventana.
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            board.begin(x, y);
        });
    }
    {
        let board = board.clone();
        drag.connect_drag_update(move |gesture, dx, dy| {
            let keys = gesture.current_event_state();
            // Alt es la tecla de macOS, pero al pulsar con ella el escritorio mueve la ventana: solo
            // llega si se aprieta con el arrastre ya empezado.
            let copying = keys.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK);
            if let Some(start) = gesture.start_point() {
                board.drag(start, (dx, dy), copying);
            }
        });
    }
    {
        let board = board.clone();
        drag.connect_drag_end(move |_, _, _| board.release());
    }
    area.add_controller(drag);
    let motion = EventControllerMotion::new();
    {
        let weak = Rc::downgrade(&board);
        motion.connect_motion(move |_, x, y| {
            let Some(board) = weak.upgrade() else { return };
            let over = board.on_bar(x, y) || board.screen_at(x, y, None).is_some();
            board.area.set_cursor_from_name(over.then_some(if board.grab.get().is_some() { "grabbing" } else { "grab" }));
        });
    }
    area.add_controller(motion);
    sheet.body.append(&area);

    let stacked = DisplaysConfig::load().is_stacked();
    let line = GtkBox::builder().spacing(5).build();
    line.append(&board.spot);
    let arrows = if stacked { ["←", "→"] } else { ["↑", "↓"] };
    for by in [-50, -10, -1, 1, 10, 50] {
        let arrow = arrows[usize::from(by > 0)];
        let (wrap, step) = button::pill(&format!("{arrow} {}", i32::abs(by)), Pill::Soft);
        let tip = match (stacked, by > 0) {
            (false, false) => "settings_displays.arrange_up_tip",
            (false, true) => "settings_displays.arrange_down_tip",
            (true, false) => "settings_displays.arrange_left_tip",
            (true, true) => "settings_displays.arrange_right_tip",
        };
        step.set_tooltip_text(Some(&tf(tip, &[("px", &i32::abs(by).to_string())])));
        let board_c = board.clone();
        step.connect_clicked(move |_| {
            let index = board_c.selected.get();
            board_c.change(|cfg| {
                if !cfg.is_stacked() {
                    cfg.adjust_vertical_offset(index, by);
                } else if let Some(output) = cfg.outputs.get(index) {
                    let (x, y) = (output.x + by, output.y);
                    cfg.move_output(index, x, y);
                }
            });
        });
        board.tools.borrow_mut().push(wrap.clone().upcast());
        line.append(&wrap);
    }
    sheet.body.append(&line);

    let align = GtkBox::builder().spacing(6).build();
    let names = if stacked {
        ["settings_displays.arrange_align_left", "settings_displays.arrange_align_center", "settings_displays.arrange_align_right"]
    } else {
        ["settings_displays.arrange_align_top", "settings_displays.arrange_align_center", "settings_displays.arrange_align_bottom"]
    };
    for (name, mode) in names.into_iter().zip(["top", "center", "bottom"]) {
        let (wrap, pick) = button::pill(t(name), Pill::Soft);
        let board = board.clone();
        pick.connect_clicked(move |_| board.change(|cfg| cfg.set_vertical_alignment(mode)));
        align.append(&wrap);
    }
    let (swap_wrap, swap) = button::pill(t("settings_displays.arrange_swap"), Pill::Soft);
    swap.set_tooltip_text(Some(t("settings_displays.arrange_swap_tip")));
    {
        let board = board.clone();
        swap.connect_clicked(move |_| board.change(DisplaysConfig::swap_horizontal_order));
    }
    align.append(&swap_wrap);

    let (match_wrap, by_eye) = button::pill(t("settings_displays.match_open"), surface::Pill::Soft);
    {
        let board = board.clone();
        by_eye.connect_clicked(move |_| {
            let back = board.clone();
            crate::displays_match::show(&board.window, board.selected.get(), Rc::new(move || {
                back.sync();
                (back.changed)();
            }));
        });
    }
    board.tools.borrow_mut().push(match_wrap.clone().upcast());
    sheet.body.append(&rows(&[
        list::row(t("settings_displays.arrange_align"), None, &align),
        list::row(t("settings_displays.match_title"), Some(t("settings_displays.match_row")), &match_wrap),
    ]));
    sheet.closing_button(t("settings_displays.done_btn"), Pill::Accent);
    board.sync();
    sheet.present();
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::config::DisplayOutputConfig;

    #[test]
    fn the_drawing_leaves_room_to_move_the_screens() {
        let screen = |x, y, primary| DisplayOutputConfig { connector: format!("DP-{x}"), width: 1920, height: 1080, scale: 1.0, x, y, primary, ..Default::default() };
        let cfg = DisplaysConfig { outputs: vec![screen(0, 0, true), screen(1920, 200, false)], ..Default::default() };
        let view = View::of(&cfg, 600.0, 270.0);
        let (a, b) = (view.place(&cfg.outputs[0].rect()), view.place(&cfg.outputs[1].rect()));
        assert!(a.0 >= 60.0 && b.0 + b.2 <= 540.0 && a.1 >= 40.0 && b.1 + b.3 <= 230.0);
        // El conjunto queda centrado.
        assert!((a.0 - (600.0 - b.0 - b.2)).abs() < 0.01);
    }
}
