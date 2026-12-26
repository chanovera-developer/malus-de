//! Presentación: las páginas de la ventana, una a una, sobre negro.

use super::canvas::texture;
use super::widgets;
use super::window::Win;
use super::work;
use gtk4::prelude::*;
use gtk4::{gdk, Align, Button, Overlay, Picture, Stack};
use malus_de_common::i18n::t;
use preview_core::document::{Page, Renderer, Source, Values};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const SECONDS: u32 = 5;

struct Show {
    window: gtk4::Window,
    stack: Stack,
    pages: Vec<(Arc<Page>, Arc<Values>)>,
    at: Cell<usize>,
    turn: Cell<u64>,
    playing: RefCell<Option<glib::SourceId>>,
    play: Button,
    bar: gtk4::Revealer,
    idle: RefCell<Option<glib::SourceId>>,
}

impl Show {
    fn go(self: &Rc<Self>, i: usize) {
        self.at.set(i);
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let (page, values) = self.pages[i].clone();
        let scale = self.window.surface().map_or(1.0, |s| s.scale());
        let (w, h) = (f64::from(self.window.width().max(800)) * scale, f64::from(self.window.height().max(600)) * scale);
        let me = self.clone();
        work::background(
            move || {
                if let Source::Model(s, v) = &page.source {
                    return Some(preview_core::model::render::render(s, v, w as usize, h as usize));
                }
                let mut r = Renderer::new();
                r.set_values((*values).clone());
                let (pw, ph) = page.size();
                let k = (w / pw).min(h / ph);
                // Una imagen no se dibuja más grande de lo que es: la estira la pantalla.
                let k = page.image().map_or(k, |i| k.min(i.density));
                r.render_page(&page, k, true).ok()
            },
            move |img| {
                // Entretanto se pudo pasar a otra.
                let Some(img) = img.filter(|_| me.turn.get() == turn) else { return };
                let pic = Picture::builder().content_fit(gtk4::ContentFit::Contain).paintable(&texture(&img)).build();
                // Antes de añadirla: la primera pasa a ser la visible nada más entrar.
                let old = me.stack.visible_child();
                me.stack.add_child(&pic);
                me.stack.set_visible_child(&pic);
                if let Some(old) = old {
                    let s = me.stack.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
                        if old.parent().is_some() {
                            s.remove(&old);
                        }
                    });
                }
            },
        );
    }

    fn step(self: &Rc<Self>, forward: bool) {
        let n = self.pages.len();
        self.go(if forward { (self.at.get() + 1) % n } else { (self.at.get() + n - 1) % n });
    }

    fn set_playing(self: &Rc<Self>, on: bool) {
        if let Some(id) = self.playing.borrow_mut().take() {
            id.remove();
        }
        if on {
            let me = Rc::downgrade(self);
            let id = glib::timeout_add_seconds_local(SECONDS, move || {
                let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
                me.step(true);
                glib::ControlFlow::Continue
            });
            *self.playing.borrow_mut() = Some(id);
        }
        self.play.set_child(Some(&widgets::image(if on { "pause" } else { "play" }, 18)));
        self.play.set_tooltip_text(Some(t(if on { "preview.pause" } else { "preview.play" })));
    }

    /// Enseña los mandos y los esconde si el ratón se queda quieto.
    fn wake(self: &Rc<Self>) {
        self.bar.set_reveal_child(true);
        self.window.set_cursor(None);
        if let Some(id) = self.idle.borrow_mut().take() {
            id.remove();
        }
        let me = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(2200), move || {
            if let Some(me) = me.upgrade() {
                me.idle.borrow_mut().take();
                me.bar.set_reveal_child(false);
                me.window.set_cursor_from_name(Some("none"));
            }
        });
        *self.idle.borrow_mut() = Some(id);
    }
}

pub fn show(win: &Rc<Win>) {
    win.canvas.commit_editor();
    let cur = win.canvas.current_page().map(|p| p.id);
    let mut pages = Vec::new();
    for d in win.docs.borrow().iter() {
        let v = Arc::new(d.values.clone());
        pages.extend(d.pages.iter().map(|p| (p.clone(), v.clone())));
    }
    if pages.is_empty() {
        return;
    }
    let first = pages.iter().position(|p| Some(p.0.id) == cur).unwrap_or(0);
    let window = gtk4::Window::builder().title(t("preview.tool_slideshow")).decorated(false).default_width(1200).default_height(760).css_classes(["pv-slideshow"]).build();
    window.set_application(Some(&win.app.gtk));
    window.set_transient_for(Some(&win.window));
    let stack = Stack::builder().transition_type(gtk4::StackTransitionType::Crossfade).transition_duration(450).hexpand(true).vexpand(true).build();
    let bar = gtk4::Box::builder().spacing(4).css_classes(["pv-show-bar"]).build();
    let btn = |icon: &str, key: &str| Button::builder().child(&widgets::image(icon, 18)).has_frame(false).tooltip_text(t(&format!("preview.{key}"))).css_classes(["pv-show-btn"]).build();
    let (prev, play, next, sheet) = (btn("back", "previous"), btn("play", "play"), btn("forward", "next"), btn("contact-sheet", "menu_contact_sheet"));
    let close = Button::builder().icon_name("window-close-symbolic").has_frame(false).tooltip_text(t("common.close")).css_classes(["pv-show-btn"]).build();
    for b in [&prev, &play, &next, &sheet, &close] {
        bar.append(b);
    }
    let rev = gtk4::Revealer::builder().transition_type(gtk4::RevealerTransitionType::Crossfade).halign(Align::Center).valign(Align::End).margin_bottom(36).child(&malus_de_ui::surface::card(&bar, 16.0, 0.0, 0.0)).build();
    let over = Overlay::new();
    over.set_child(Some(&stack));
    over.add_overlay(&rev);
    window.set_child(Some(&over));
    let s = Rc::new(Show { window: window.clone(), stack, pages, at: Cell::new(first), turn: Cell::default(), playing: RefCell::default(), play: play.clone(), bar: rev, idle: RefCell::default() });

    for (b, forward) in [(&prev, false), (&next, true)] {
        let me = s.clone();
        b.connect_clicked(move |_| me.step(forward));
    }
    let me = s.clone();
    play.connect_clicked(move |_| {
        let on = me.playing.borrow().is_none();
        me.set_playing(on);
    });
    let (w, wd) = (Rc::downgrade(win), window.downgrade());
    sheet.connect_clicked(move |_| {
        if let Some(w) = wd.upgrade() {
            w.close();
        }
        if let Some(w) = w.upgrade() {
            w.set_sheet(true);
        }
    });
    let wd = window.downgrade();
    close.connect_clicked(move |_| {
        if let Some(w) = wd.upgrade() {
            w.close();
        }
    });
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let me = s.clone();
    keys.connect_key_pressed(move |_, k, _, _| {
        match k {
            gdk::Key::Escape | gdk::Key::q => me.window.close(),
            gdk::Key::Right | gdk::Key::Down | gdk::Key::Page_Down => me.step(true),
            gdk::Key::Left | gdk::Key::Up | gdk::Key::Page_Up => me.step(false),
            gdk::Key::space => {
                let on = me.playing.borrow().is_none();
                me.set_playing(on);
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    window.add_controller(keys);
    let motion = gtk4::EventControllerMotion::new();
    let me = s.clone();
    let last = Cell::new((-1.0, -1.0));
    motion.connect_motion(move |_, x, y| {
        // El fundido también manda movimientos sin que nadie toque el ratón.
        let (a, b) = last.replace((x, y));
        if a >= 0.0 && (x - a).hypot(y - b) > 0.5 {
            me.wake();
        }
    });
    window.add_controller(motion);
    let click = gtk4::GestureClick::new();
    let me = s.clone();
    click.connect_released(move |_, _, _, _| me.step(true));
    s.stack.add_controller(click);

    let me = s.clone();
    let source = win.clone();
    window.connect_close_request(move |w| {
        me.set_playing(false);
        if let Some(id) = me.idle.borrow_mut().take() {
            id.remove();
        }
        // Al volver, la ventana enseña la página en la que se quedó.
        let id = me.pages[me.at.get()].0.id;
        let doc = source.docs.borrow().iter().find(|d| d.index_of(id).is_some()).map(|d| d.id);
        if let Some(d) = doc {
            source.show_document(d, Some(id));
        }
        // Suelta los controladores, que guardan la presentación.
        let w = w.clone();
        glib::idle_add_local_once(move || w.destroy());
        glib::Propagation::Proceed
    });
    if win.app.settings.borrow().slideshow_fullscreen {
        window.fullscreen();
    }
    window.present();
    s.set_playing(true);
    s.wake();
    let me = s;
    // Con el tamaño definitivo ya puesto.
    glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || me.go(first));
}
