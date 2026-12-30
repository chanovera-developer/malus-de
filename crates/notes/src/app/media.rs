//! Adjuntos: imágenes a la vista, audio con su reproductor y los demás como una tarjeta.

use super::editor::{Embed, NoteView, Object};
use super::widgets::{self, Menu};
use super::{audio, sheets, Ui};
use gtk4::prelude::*;
use gtk4::{gdk, gdk_pixbuf, gio, glib, Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Overlay};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::tokens::Rgba;
use notes_core::doc::{Attachment, Block, Kind, View};
use notes_core::store;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

const RADIUS: f64 = 11.0;
const CARD: i32 = 320;
const SMALL: (i32, i32) = (220, 150);
const TALLEST: i32 = 900;
/// Lado mayor al que se lee una foto: basta para el ancho de la nota en una pantalla densa.
const PIXELS: i32 = 2400;

/// Una imagen ya leída, en el formato de cairo.
pub struct Pixels {
    pub width: i32,
    pub height: i32,
    data: Vec<u8>,
}

impl Pixels {
    /// Lee una imagen reducida. Tarda: fuera del hilo de la ventana.
    pub fn load(path: &Path, side: i32) -> Option<Self> {
        let (_, w, h) = gdk_pixbuf::Pixbuf::file_info(path)?;
        let raw = if w.max(h) > side { gdk_pixbuf::Pixbuf::from_file_at_scale(path, side, side, true) } else { gdk_pixbuf::Pixbuf::from_file(path) };
        Self::from_pixbuf(&raw.ok()?)
    }

    /// El primer fotograma de un video.
    pub fn frame(path: &Path, side: i32) -> Option<Self> {
        let f = malus_de_ui::video_thumb::extract_video_thumbnail_rgba(path, side)?;
        let raw = gdk_pixbuf::Pixbuf::from_bytes(&f.bytes, gdk_pixbuf::Colorspace::Rgb, true, 8, f.width, f.height, f.rowstride as i32);
        Self::from_pixbuf(&raw)
    }

    fn from_pixbuf(raw: &gdk_pixbuf::Pixbuf) -> Option<Self> {
        let raw = raw.apply_embedded_orientation().unwrap_or_else(|| raw.clone());
        let raw = if raw.has_alpha() { raw } else { raw.add_alpha(false, 0, 0, 0).ok()? };
        let (width, height, stride) = (raw.width(), raw.height(), raw.rowstride() as usize);
        let bytes = raw.read_pixel_bytes();
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        for row in bytes.chunks(stride).take(height as usize) {
            for p in row[..width as usize * 4].chunks_exact(4) {
                let a = u32::from(p[3]);
                let by = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
                data.extend_from_slice(&u32::from_be_bytes([p[3], by(p[0]), by(p[1]), by(p[2])]).to_ne_bytes());
            }
        }
        Some(Self { width, height, data })
    }

    pub fn surface(self) -> Option<gtk4::cairo::ImageSurface> {
        gtk4::cairo::ImageSurface::create_for_data(self.data, gtk4::cairo::Format::ARgb32, self.width, self.height, self.width * 4).ok()
    }
}

/// Dibuja una imagen llenando un hueco con esquinas squircle.
pub fn cover(cr: &gtk4::cairo::Context, image: &gtk4::cairo::ImageSurface, w: f64, h: f64, radius: f64) {
    let (iw, ih) = (f64::from(image.width()), f64::from(image.height()));
    let scale = (w / iw).max(h / ih);
    malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, radius);
    if cr.save().is_ok() {
        cr.clip();
        cr.translate((w - iw * scale) / 2.0, (h - ih * scale) / 2.0);
        cr.scale(scale, scale);
        if cr.set_source_surface(image, 0.0, 0.0).is_ok() {
            cr.source().set_filter(gtk4::cairo::Filter::Good);
            let _ = cr.paint();
        }
        let _ = cr.restore();
    }
    cr.new_path();
}

pub fn mime_of(path: &Path) -> String {
    gio::File::for_path(path)
        .query_info("standard::content-type", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
        .ok()
        .and_then(|i| i.content_type())
        .and_then(|c| gio::content_type_get_mime_type(&c))
        .map_or_else(|| "application/octet-stream".into(), |m| m.to_string())
}

/// `PDF · 1,2 MB`.
fn details(path: Option<&Path>, a: &Attachment) -> String {
    let kind = gio::content_type_get_description(&a.mime).to_string();
    match path.and_then(|p| std::fs::metadata(p).ok()) {
        Some(m) => format!("{kind} · {}", glib::format_size(m.len())),
        None => t("notes.file_missing").to_string(),
    }
}

struct Media {
    me: Weak<Media>,
    ui: Weak<Ui>,
    view: glib::WeakRef<NoteView>,
    data: RefCell<Attachment>,
    path: Option<PathBuf>,
    root: Overlay,
    /// Lo que se ve: la imagen o la tarjeta.
    area: DrawingArea,
    name: Label,
    image: RefCell<Option<gtk4::cairo::ImageSurface>>,
    natural: Cell<Option<(i32, i32)>>,
    width: Cell<i32>,
    player: RefCell<Option<Rc<Player>>>,
}

pub fn make(ui: &Weak<Ui>, view: &NoteView, path: Option<PathBuf>, a: &Attachment) -> Object {
    let media = Rc::new_cyclic(|me| Media {
        me: me.clone(),
        ui: ui.clone(),
        view: view.downgrade(),
        data: RefCell::new(a.clone()),
        path: path.filter(|p| p.exists()),
        root: Overlay::builder().halign(Align::Start).focusable(true).css_classes(["nt-media"]).build(),
        area: DrawingArea::builder().can_target(false).build(),
        name: widgets::line(&a.name, "nt-media-name"),
        image: RefCell::default(),
        natural: Cell::new(None),
        width: Cell::new(0),
        player: RefCell::default(),
    });
    media.root.set_child(Some(&media.area));
    media.build();
    media.wire();
    Object { widget: media.root.clone().upcast(), embed: media }
}

impl Embed for Media {
    fn read(&self) -> Block {
        Block::Attachment(self.data.borrow().clone())
    }

    fn fit(&self, width: i32) {
        self.width.set(width);
        self.resize();
    }

    fn enter(&self, _from: super::editor::Enter) -> bool {
        self.root.grab_focus()
    }
}

impl Media {
    fn is_picture(&self) -> bool {
        self.natural.get().is_some()
    }

    fn build(self: &Rc<Self>) {
        let data = self.data.borrow().clone();
        if data.kind() == Kind::Image {
            // Las medidas están en la cabecera: así ya nace con su tamaño.
            self.natural.set(self.path.as_ref().and_then(gdk_pixbuf::Pixbuf::file_info).map(|(_, w, h)| (w.max(1), h.max(1))));
        }
        if self.is_picture() {
            self.root.set_tooltip_text(Some(&data.name));
            self.load();
        } else {
            self.root.add_overlay(&self.card(&data));
        }
        let weak = self.me.clone();
        self.area.set_draw_func(move |area, cr, w, h| {
            if let Some(m) = weak.upgrade() {
                m.draw(area, cr, f64::from(w), f64::from(h));
            }
        });
    }

    fn card(self: &Rc<Self>, data: &Attachment) -> GtkBox {
        let row = GtkBox::builder().spacing(10).margin_start(10).margin_end(12).build();
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).valign(Align::Center).hexpand(true).build();
        texts.append(&self.name);
        let audio = data.kind() == Kind::Audio && self.path.is_some();
        if let Some(path) = self.path.clone().filter(|_| audio) {
            let player = Player::new(path);
            row.append(&player.button);
            texts.append(&player.bar);
            row.append(&texts);
            row.append(&player.time);
            *self.player.borrow_mut() = Some(player);
            return row;
        }
        let icon = gtk4::Image::builder().pixel_size(34).valign(Align::Center).build();
        icon.set_from_gicon(&gio::content_type_get_icon(&data.mime));
        row.append(&icon);
        texts.append(&widgets::line(&details(self.path.as_deref(), data), "nt-media-details"));
        row.append(&texts);
        if data.kind() == Kind::Video {
            self.load();
        }
        row
    }

    fn load(self: &Rc<Self>) {
        let Some(path) = self.path.clone() else { return };
        let (weak, video) = (self.me.clone(), self.data.borrow().kind() == Kind::Video);
        // La miniatura de un video se guarda en la caché del sistema: la de una nota bloqueada, no.
        if video && self.ui.upgrade().is_none_or(|ui| ui.is_private()) {
            return;
        }
        glib::spawn_future_local(async move {
            let read = gio::spawn_blocking(move || if video { Pixels::frame(&path, 512) } else { Pixels::load(&path, PIXELS) }).await;
            let Some(m) = weak.upgrade() else { return };
            *m.image.borrow_mut() = read.ok().flatten().and_then(Pixels::surface);
            if video {
                m.show_frame();
            }
            m.area.queue_draw();
        });
    }

    /// Con su primer fotograma, un video ocupa como una foto pequeña.
    fn show_frame(self: &Rc<Self>) {
        let size = self.image.borrow().as_ref().map(|i| (i.width(), i.height()));
        if let Some((w, h)) = size {
            self.natural.set(Some((w, h)));
            if let Some(card) = self.root.last_child().filter(|c| *c != self.area) {
                self.root.remove_overlay(&card);
            }
            let play = GtkBox::builder().halign(Align::Center).valign(Align::Center).can_target(false).css_classes(["nt-video-play"]).build();
            let icon = widgets::image("play", 18);
            icon.set_hexpand(true);
            play.append(&icon);
            self.root.add_overlay(&play);
            self.root.set_tooltip_text(Some(&self.data.borrow().name));
            self.resize();
        }
    }

    fn resize(&self) {
        let room = self.width.get() - 4;
        if room <= 0 {
            return;
        }
        let (w, h) = match self.natural.get() {
            Some((w, h)) => {
                let small = self.data.borrow().view == View::Small;
                let (max_w, max_h) = if small { (SMALL.0.min(room), SMALL.1) } else { (room, TALLEST) };
                let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h)).min(1.0);
                ((f64::from(w) * scale).round().max(24.0) as i32, (f64::from(h) * scale).round().max(24.0) as i32)
            }
            None => (CARD.min(room), 56),
        };
        self.root.set_size_request(w, h);
    }

    fn draw(&self, area: &DrawingArea, cr: &gtk4::cairo::Context, w: f64, h: f64) {
        let c = area.color();
        let fg = |a: f64| Rgba::new(c.red().into(), c.green().into(), c.blue().into(), a);
        let image = self.image.borrow();
        match image.as_ref().filter(|_| self.is_picture()) {
            Some(i) => cover(cr, i, w, h, RADIUS),
            None => {
                malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, RADIUS);
                malus_de_ui::shape::fill(cr, fg(0.055));
            }
        }
        malus_de_ui::shape::hairline(cr, 0.0, 0.0, w, h, RADIUS, fg(0.12));
        if self.root.has_focus() {
            let a = malus_de_ui::tokens::accent();
            malus_de_ui::shape::squircle(cr, 1.0, 1.0, w - 2.0, h - 2.0, RADIUS - 1.0);
            cr.set_source_rgba(a.r, a.g, a.b, 1.0);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
        }
    }

    fn wire(self: &Rc<Self>) {
        let area = self.area.downgrade();
        self.root.connect_has_focus_notify(move |_| {
            if let Some(a) = area.upgrade() {
                a.queue_draw();
            }
        });
        let click = gtk4::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
        let me = self.me.clone();
        click.connect_released(move |_, n, _, _| {
            if let Some(m) = me.upgrade() {
                m.root.grab_focus();
                if n == 2 {
                    m.open();
                }
            }
        });
        self.root.add_controller(click);
        let me = self.me.clone();
        widgets::on_context(&self.root, move |x, y| {
            if let Some(m) = me.upgrade() {
                m.root.grab_focus();
                m.menu(x, y);
            }
        });
        let keys = gtk4::EventControllerKey::new();
        let me = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(m) = me.upgrade() else { return glib::Propagation::Proceed };
            if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK | gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let leave = |down: bool| {
                if let Some((view, line)) = m.line() {
                    view.step_out(line, down);
                }
            };
            match key {
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => match m.player.borrow().as_ref() {
                    Some(p) => p.toggle(),
                    None => m.open(),
                },
                gdk::Key::Delete | gdk::Key::BackSpace => m.remove(),
                gdk::Key::Up | gdk::Key::Left => leave(false),
                gdk::Key::Down | gdk::Key::Right => leave(true),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(keys);
        // Se puede sacar a otra app.
        if let Some(path) = self.path.clone() {
            let drag = gtk4::DragSource::builder().actions(gdk::DragAction::COPY).build();
            drag.connect_prepare(move |_, _, _| {
                let files = gdk::FileList::from_array(&[gio::File::for_path(&path)]);
                Some(gdk::ContentProvider::for_value(&files.to_value()))
            });
            self.root.add_controller(drag);
        }
    }

    fn line(&self) -> Option<(NoteView, usize)> {
        let view = self.view.upgrade()?;
        let line = view.note().line_of(&self.root)?;
        Some((view, line))
    }

    fn remove(&self) {
        if let Some((view, line)) = self.line().filter(|(v, _)| v.is_editable()) {
            view.rewrite((line, 0), |blocks| {
                blocks.remove(line);
            });
            view.grab_focus();
        }
    }

    /// Cambia sus datos como una orden que se puede deshacer.
    fn change(&self, f: impl FnOnce(&mut Attachment)) {
        if let Some((view, line)) = self.line().filter(|(v, _)| v.is_editable()) {
            view.rewrite((line, 0), |blocks| {
                if let Some(Block::Attachment(a)) = blocks.get_mut(line) {
                    f(a);
                }
            });
        }
    }

    fn window(&self) -> Option<gtk4::Window> {
        self.root.root().and_downcast()
    }

    fn open(&self) {
        if let Some(path) = &self.path {
            gtk4::FileLauncher::new(Some(&gio::File::for_path(path))).launch(self.window().as_ref(), gio::Cancellable::NONE, |r| {
                if let Err(e) = r {
                    tracing::warn!("No se pudo abrir el adjunto: {e}");
                }
            });
        }
    }

    fn menu(self: &Rc<Self>, x: f64, y: f64) {
        let m = Menu::new();
        let run = |f: fn(&Rc<Media>)| {
            let me = self.me.clone();
            move || {
                if let Some(m) = me.upgrade() {
                    f(&m);
                }
            }
        };
        let editable = self.view.upgrade().is_some_and(|v| v.is_editable());
        if self.path.is_some() {
            m.item(t("notes.file_open"), "", false, run(|m| m.open()));
            m.item(t("notes.file_open_with"), "", false, run(|m| {
                if let Some(path) = &m.path {
                    let l = gtk4::FileLauncher::new(Some(&gio::File::for_path(path)));
                    l.set_always_ask(true);
                    l.launch(m.window().as_ref(), gio::Cancellable::NONE, |_| {});
                }
            }));
            m.item(t("notes.file_save"), "", false, run(Media::save_copy));
            m.item(t("notes.menu_copy"), "", false, run(|m| {
                if let Some(path) = &m.path {
                    let val = gdk::FileList::from_array(&[gio::File::for_path(path)]).to_value();
                    let _ = m.root.clipboard().set_content(Some(&gdk::ContentProvider::for_value(&val)));
                }
            }));
            m.sep();
        }
        if editable {
            m.item(t("notes.file_rename"), "", false, run(|m| {
                let Some(ui) = m.ui.upgrade() else { return };
                let me = m.me.clone();
                sheets::ask_name(&ui.shell.parent(), t("notes.file_rename"), &m.data.borrow().name, move |name| {
                    if let Some(m) = me.upgrade() {
                        m.change(|a| a.name = name.to_string());
                    }
                });
            }));
            if self.is_picture() {
                let now = self.data.borrow().view;
                m.sub(t("notes.file_size"), "", false, |sub| {
                    for (key, view) in [("notes.size_small", View::Small), ("notes.size_large", View::Large)] {
                        let me = self.me.clone();
                        sub.item(t(key), "", now == view, move || {
                            if let Some(m) = me.upgrade() {
                                m.change(|a| a.view = view);
                            }
                        });
                    }
                });
            }
            m.sep();
            m.item(t("notes.file_delete"), "trash", false, run(|m| m.remove()));
        }
        m.popup(&self.root, Some((x, y)));
    }

    fn save_copy(self: &Rc<Self>) {
        let Some(from) = self.path.clone() else { return };
        let dialog = gtk4::FileDialog::builder().initial_name(self.data.borrow().name.clone()).build();
        let ui = self.ui.clone();
        dialog.save(self.window().as_ref(), gio::Cancellable::NONE, move |r| {
            let Some(to) = r.ok().and_then(|f| f.path()) else { return };
            glib::spawn_future_local(async move {
                let done = gio::spawn_blocking(move || std::fs::copy(from, to)).await;
                if let (Ok(Err(e)), Some(ui)) = (done, ui.upgrade()) {
                    ui.shell.toast.show(&tf("notes.save_failed", &[("error", &e.to_string())]));
                }
            });
        });
    }
}

/// Reproductor de un audio: botón, barra y tiempo.
struct Player {
    path: PathBuf,
    button: Button,
    icon: gtk4::Image,
    bar: DrawingArea,
    time: Label,
    total: Cell<f64>,
    at: Cell<f64>,
    playing: RefCell<Option<audio::Playing>>,
}

thread_local! {
    /// El que suena: uno a la vez.
    static SOUNDING: RefCell<Weak<Player>> = const { RefCell::new(Weak::new()) };
}

impl Player {
    fn new(path: PathBuf) -> Rc<Self> {
        let icon = widgets::image("play", 15);
        let button = Button::builder().child(&icon).has_frame(false).valign(Align::Center).tooltip_text(t("notes.audio_play")).css_classes(["nt-play"]).build();
        button.set_focus_on_click(false);
        let player = Rc::new(Self {
            path: path.clone(),
            button,
            icon,
            bar: DrawingArea::builder().height_request(14).hexpand(true).build(),
            time: widgets::label("", "nt-media-time"),
            total: Cell::new(0.0),
            at: Cell::new(0.0),
            playing: RefCell::default(),
        });
        let weak = Rc::downgrade(&player);
        player.button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.toggle();
            }
        });
        let weak = Rc::downgrade(&player);
        player.bar.set_draw_func(move |bar, cr, w, h| {
            let Some(p) = weak.upgrade() else { return };
            let c = bar.color();
            let (w, y) = (f64::from(w), f64::from(h) / 2.0 - 2.0);
            let part = if p.total.get() > 0.0 { (p.at.get() / p.total.get()).clamp(0.0, 1.0) } else { 0.0 };
            malus_de_ui::shape::squircle(cr, 0.0, y, w, 4.0, 2.0);
            cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.16);
            let _ = cr.fill();
            if part > 0.0 {
                let a = malus_de_ui::tokens::accent();
                malus_de_ui::shape::squircle(cr, 0.0, y, (w * part).max(4.0), 4.0, 2.0);
                cr.set_source_rgba(a.r, a.g, a.b, 1.0);
                let _ = cr.fill();
            }
        });
        let drag = gtk4::GestureClick::new();
        let weak = Rc::downgrade(&player);
        drag.connect_pressed(move |g, _, x, _| {
            if let Some(p) = weak.upgrade() {
                g.set_state(gtk4::EventSequenceState::Claimed);
                p.seek(x / f64::from(p.bar.width().max(1)));
            }
        });
        player.bar.add_controller(drag);
        player.show_time();
        let weak = Rc::downgrade(&player);
        glib::spawn_future_local(async move {
            let total = gio::spawn_blocking(move || audio::duration(&path)).await.ok().flatten();
            if let Some(p) = weak.upgrade() {
                p.total.set(total.unwrap_or(0.0));
                p.show_time();
            }
        });
        player
    }

    fn show_time(&self) {
        let on = self.playing.borrow().is_some() || self.at.get() > 0.0;
        self.time.set_label(&audio::clock(if on { self.at.get() } else { self.total.get() }));
        self.bar.queue_draw();
    }

    fn pause(&self) {
        if let Some(p) = self.playing.take() {
            self.at.set(p.position().min(self.total.get().max(0.0)));
        }
        self.icon.set_icon_name(Some("notes-play-symbolic"));
        self.show_time();
    }

    fn toggle(self: &Rc<Self>) {
        if self.playing.borrow().is_some() { self.pause() } else { self.play() }
    }

    fn seek(self: &Rc<Self>, part: f64) {
        let was = self.playing.borrow().is_some();
        self.pause();
        self.at.set(self.total.get() * part.clamp(0.0, 1.0));
        self.show_time();
        if was {
            self.play();
        }
    }

    fn play(self: &Rc<Self>) {
        let other = SOUNDING.replace(Rc::downgrade(self)).upgrade().filter(|p| !Rc::ptr_eq(p, self));
        if let Some(p) = other {
            p.pause();
        }
        if self.at.get() >= self.total.get() - 0.05 {
            self.at.set(0.0);
        }
        match audio::Playing::start(&self.path, self.at.get()) {
            Ok(p) => *self.playing.borrow_mut() = Some(p),
            Err(e) => {
                tracing::warn!("No se puede reproducir (¿falta ffplay?): {e}");
                return;
            }
        }
        self.icon.set_icon_name(Some("notes-pause-symbolic"));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            let Some(p) = weak.upgrade() else { return glib::ControlFlow::Break };
            let state = p.playing.borrow_mut().as_mut().map(|s| (s.position(), s.is_over()));
            let Some((at, over)) = state else { return glib::ControlFlow::Break };
            p.at.set(at.min(p.total.get().max(at.min(1.0))));
            if over {
                p.playing.take();
                p.at.set(0.0);
                p.icon.set_icon_name(Some("notes-play-symbolic"));
            }
            p.show_time();
            if over { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }
}

// ---- Adjuntar ----

impl Ui {
    /// Copia unos archivos a la nota y los pone donde está el cursor. `own`: sobran después.
    pub fn attach(&self, files: Vec<PathBuf>, own: bool) {
        let Some(id) = self.note.borrow().clone().filter(|_| !files.is_empty()) else { return };
        let dir = self.files_dir(&id);
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let copied = gio::spawn_blocking(move || copy_in(&dir, files, own)).await.unwrap_or_default();
            let Some(ui) = me.upgrade() else { return };
            let failed = copied.iter().find_map(|r| r.as_ref().err().map(ToString::to_string));
            let blocks: Vec<Block> = copied.into_iter().flatten().map(Block::Attachment).collect();
            if let Some(e) = failed {
                ui.shell.toast.show(&tf("notes.attach_failed", &[("error", &e)]));
            }
            if blocks.is_empty() || ui.note.borrow().as_deref() != Some(&id) {
                return;
            }
            ui.shell.view.insert_objects(blocks);
            ui.shell.view.grab_focus();
        });
    }

    pub fn choose_files(&self, pictures: bool) {
        let dialog = gtk4::FileDialog::builder().title(t(if pictures { "notes.attach_photo" } else { "notes.attach_file" })).modal(true).build();
        if pictures {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some(t("notes.photos_videos")));
            filter.add_mime_type("image/*");
            filter.add_mime_type("video/*");
            let filters = gio::ListStore::new::<gtk4::FileFilter>();
            filters.append(&filter);
            dialog.set_filters(Some(&filters));
        }
        let me = self.me.clone();
        dialog.open_multiple(Some(&self.shell.window), gio::Cancellable::NONE, move |r| {
            if let (Ok(list), Some(ui)) = (r, me.upgrade()) {
                let files = (0..list.n_items()).filter_map(|i| list.item(i).and_downcast::<gio::File>()?.path()).collect();
                ui.attach(files, false);
            }
        });
    }

    pub fn attach_menu(&self, anchor: &Button) {
        let m = Menu::new();
        let run = |f: fn(&Ui)| {
            let me = self.me.clone();
            move || {
                if let Some(ui) = me.upgrade() {
                    f(&ui);
                }
            }
        };
        m.item(t("notes.attach_photo"), "image", false, run(|ui| ui.choose_files(true)));
        m.item(t("notes.menu_record"), "record", false, run(|ui| ui.run("record")));
        m.item(t("notes.attach_file"), "file", false, run(|ui| ui.choose_files(false)));
        m.popup(anchor, None);
    }

    /// Lo que hay en el portapapeles, si no es texto. Dice si se ha encargado.
    pub fn paste_media(&self) -> bool {
        let clipboard = self.shell.view.clipboard();
        let formats = clipboard.formats();
        let me = self.me.clone();
        if formats.contains_type(gdk::FileList::static_type()) || formats.contain_mime_type("text/uri-list") {
            glib::spawn_future_local(async move {
                let value = clipboard.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await;
                let files: Vec<PathBuf> = value.ok().and_then(|v| v.get::<gdk::FileList>().ok()).map(|l| l.files().iter().filter_map(gio::prelude::FileExt::path).collect()).unwrap_or_default();
                let Some(ui) = me.upgrade() else { return };
                if files.is_empty() { ui.active_view().paste_text(false) } else { ui.attach(files, false) }
            });
            return true;
        }
        let text = formats.contain_mime_type("text/plain") || formats.contain_mime_type("text/plain;charset=utf-8") || formats.contains_type(glib::Type::STRING);
        if text || !formats.contains_type(gdk::Texture::static_type()) {
            return false;
        }
        glib::spawn_future_local(async move {
            let Ok(Some(texture)) = clipboard.read_texture_future().await else { return };
            let path = std::env::temp_dir().join(format!("{}-{}.png", t("notes.pasted_image"), &notes_core::new_id()[..6]));
            let to = path.clone();
            let saved = gio::spawn_blocking(move || texture.save_to_png(&to).is_ok()).await;
            if let (Ok(true), Some(ui)) = (saved, me.upgrade()) {
                ui.attach(vec![path], true);
            }
        });
        true
    }

    /// Archivos que se sueltan en la nota.
    pub fn accept_drops(&self) {
        let drop = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = self.me.clone();
        drop.connect_drop(move |_, value, x, y| {
            let (Some(ui), Ok(list)) = (me.upgrade().filter(|ui| ui.shell.view.is_editable() && ui.note.borrow().is_some()), value.get::<gdk::FileList>()) else { return false };
            let files: Vec<PathBuf> = list.files().iter().filter_map(gio::prelude::FileExt::path).collect();
            // El propio adjunto, movido un poco sin querer.
            let own = ui.note.borrow().as_ref().map(|id| ui.files_dir(id));
            if files.is_empty() || files.iter().any(|f| f.parent() == own.as_deref()) {
                return false;
            }
            ui.shell.view.place_cursor_at(x, y);
            ui.attach(files, false);
            true
        });
        self.shell.view.add_controller(drop);
    }

    // ---- Grabar ----

    pub fn toggle_recording(&self) {
        if audio::is_recording() {
            self.finish_recording();
            return;
        }
        if let Err(e) = audio::start() {
            self.shell.toast.show(&tf("notes.record_failed", &[("error", &e.to_string())]));
            return;
        }
        let bar = GtkBox::builder().spacing(9).halign(Align::Center).css_classes(["nt-recorder"]).build();
        bar.append(&GtkBox::builder().valign(Align::Center).css_classes(["nt-red-dot"]).build());
        let time = widgets::label("0:00", "nt-media-time");
        bar.append(&widgets::label(t("notes.recording"), "nt-recorder-text"));
        bar.append(&time);
        let (pill, stop) = malus_de_ui::button::pill(t("notes.record_stop"), malus_de_ui::surface::Pill::Accent);
        bar.append(&pill);
        self.shell.under_bar.append(&bar);
        let me = self.me.clone();
        stop.connect_clicked(move |_| {
            if let Some(ui) = me.upgrade() {
                ui.finish_recording();
            }
        });
        let (me, bar) = (self.me.clone(), bar.downgrade());
        glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            let (Some(bar), Some(ui)) = (bar.upgrade(), me.upgrade()) else { return glib::ControlFlow::Break };
            if !audio::is_recording() {
                ui.shell.under_bar.remove(&bar);
                return glib::ControlFlow::Break;
            }
            if audio::has_failed() {
                ui.finish_recording();
            }
            time.set_label(&audio::clock(audio::elapsed().as_secs_f64()));
            glib::ControlFlow::Continue
        });
        self.refresh_state();
    }

    pub fn finish_recording(&self) {
        let Some(finish) = audio::stop() else { return };
        let me = self.me.clone();
        let id = self.note.borrow().clone();
        self.refresh_state();
        glib::spawn_future_local(async move {
            let file = gio::spawn_blocking(finish).await.ok().flatten();
            let Some(ui) = me.upgrade() else { return };
            let Some(file) = file else {
                ui.shell.toast.show(t("notes.record_empty"));
                return;
            };
            // Con su fecha por nombre.
            let name = malus_de_common::screenshot::dated_file_name(t("notes.recording_name"));
            let to = file.with_file_name(format!("{name}.{}", file.extension().and_then(|e| e.to_str()).unwrap_or("wav")));
            let file = if std::fs::rename(&file, &to).is_ok() { to } else { file };
            if ui.note.borrow().is_none() || *ui.note.borrow() != id {
                match &id {
                    Some(id) if ui.store.borrow().note(id).is_some() => ui.open_note(Some(id)),
                    _ => ui.new_note(),
                }
            }
            ui.attach(vec![file], true);
        });
    }
}

/// Copia archivos a la carpeta de una nota, con nombres que no se pisan.
fn copy_in(dir: &Path, files: Vec<PathBuf>, own: bool) -> Vec<std::io::Result<Attachment>> {
    files
        .into_iter()
        .map(|from| {
            store::private_dir(dir)?;
            if from.is_dir() {
                return Err(std::io::Error::other(t("notes.attach_folder")));
            }
            let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let file = store::free_name(dir, &name);
            let to = dir.join(&file);
            if let Err(e) = std::fs::copy(&from, &to) {
                let _ = std::fs::remove_file(&to);
                return Err(e);
            }
            let mime = mime_of(&to);
            if own {
                let _ = std::fs::remove_file(&from);
            }
            Ok(Attachment { file, name, mime, view: View::default() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_copied_with_free_names() {
        let base = std::env::temp_dir().join(format!("malus-notas-{}", notes_core::new_id()));
        let (from, to) = (base.join("de"), base.join("a/files"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("x.txt"), "hola").unwrap();
        let out = copy_in(&to, vec![from.join("x.txt"), from.join("x.txt"), from.join("nada"), from.clone()], false);
        assert_eq!(out[0].as_ref().unwrap().file, "x.txt");
        assert_eq!((out[1].as_ref().unwrap().file.as_str(), out[1].as_ref().unwrap().name.as_str()), ("x 2.txt", "x.txt"));
        assert!(out[2].is_err() && out[3].is_err() && !to.join("nada").exists());
        assert_eq!(out[0].as_ref().unwrap().kind(), Kind::Document);
        copy_in(&to, vec![from.join("x.txt")], true);
        assert!(!from.join("x.txt").exists() && to.join("x 3.txt").exists());
        std::fs::remove_dir_all(base).unwrap();
    }
}
