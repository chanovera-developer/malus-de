//! El editor de la imagen de una cuenta: emojis, iniciales, cámara, fotos y sugerencias, con las medidas del de
//! macOS Tahoe. La imagen elegida se ve grande abajo a la izquierda, donde se amplía y se mueve.

use crate::avatar_picture::{self as pictures, Picture, Raw, Subject, COLORS, EMOJIS, MAX_ZOOM};
use crate::camera::{self, Camera};
use crate::mac_dialogs::show_mac_alert;
use crate::sharing::Failure;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::Sheet;
use crate::sheet_nav::Nav;
use crate::users_sheets::show_failure;
use crate::users::{self, User};
use gdk_pixbuf::Pixbuf;
use gtk4::cairo::Context;
use gtk4::gdk::prelude::GdkCairoContextExt;
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, DrawingArea, GestureDrag, Grid, Image, Label, Orientation, Overlay, PolicyType, Scale,
    ScrolledWindow, Widget,
};
use malus_de_common::file_chooser::ChooserRequest;
use malus_de_common::i18n::t;
use malus_de_ui::{button, paint, range, surface};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const WIDTH: i32 = 580;
const HEIGHT: i32 = 548;
const SIDEBAR: i32 = 191;
const PREVIEW: i32 = 148;
/// Un círculo de una cuadrícula y lo que hay de uno a otro.
const SMALL: (i32, i32) = (50, 10);
const LARGE: (i32, i32) = (68, 16);
const MAX_PHOTOS: usize = 240;
/// El círculo de la cámara: radio y centro.
const LENS: (f64, f64, f64) = (165.0, 195.0, 204.0);

#[derive(Clone, PartialEq, Eq)]
enum Page {
    Emoji,
    Initials,
    Camera,
    Photos(Option<PathBuf>),
    Suggestions,
}

impl Page {
    fn icon(&self) -> &'static str {
        match self {
            Self::Emoji => "face-smile-symbolic",
            Self::Initials => "preview-draw-symbolic",
            Self::Camera => "applets-screenshooter-symbolic",
            Self::Photos(None) => "preview-thumbnails-symbolic",
            Self::Photos(Some(_)) | Self::Suggestions => "document-open-symbolic",
        }
    }

    fn name(&self) -> String {
        t(match self {
            Self::Emoji => "settings_users.picture_emoji",
            Self::Initials => "settings_users.picture_initials",
            Self::Camera => "settings_users.picture_camera",
            Self::Photos(None) => "settings_users.picture_photos",
            Self::Photos(Some(album)) => return album.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            Self::Suggestions => "settings_users.picture_suggestions",
        })
        .to_string()
    }
}

struct Editor {
    window: ApplicationWindow,
    user: User,
    nav: Rc<Nav>,
    pages: RefCell<Vec<Page>>,
    albums: RefCell<Vec<PathBuf>>,
    albums_open: Cell<bool>,
    filling: Cell<bool>,
    stage: GtkBox,
    /// Cambia al pasar de página: las fotos que aún se estuvieran leyendo ya no cuentan.
    turn: Rc<Cell<u32>>,
    camera: RefCell<Option<Camera>>,
    picture: RefCell<Picture>,
    preview: DrawingArea,
    zoom: Scale,
    save: Button,
    /// La pestaña «Estilo», que espera a que haya un emoji.
    style_tab: RefCell<Option<Button>>,
}

pub(crate) fn show(window: &ApplicationWindow, user: &User, saved: impl Fn() + 'static) {
    let nav = Nav::quiet();
    nav.column.add_css_class("avatar-nav");
    let sidebar = GtkBox::builder().orientation(Orientation::Vertical).build();
    let albums = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).child(&nav.column).build();
    sidebar.append(&albums);
    let preview = DrawingArea::builder()
        .content_width(PREVIEW)
        .content_height(PREVIEW)
        .halign(Align::Center)
        .css_classes(["avatar-preview"])
        .tooltip_text(t("settings_users.picture_move"))
        .build();
    sidebar.append(&preview);
    let zoom = range::new(1.0, MAX_ZOOM, 0.01);
    zoom.set_halign(Align::Center);
    zoom.set_width_request(114);
    zoom.set_margin_top(8);
    zoom.set_margin_bottom(16);
    zoom.set_tooltip_text(Some(t("settings_users.picture_zoom")));
    sidebar.append(&zoom);

    let mut sheet = Sheet::new(window, t("settings_users.picture_title"), WIDTH).with_sidebar(&sidebar, SIDEBAR, HEIGHT);
    sheet.tinted = false;
    for side in ["margin-top", "margin-bottom", "margin-start", "margin-end"] {
        sheet.body.set_property(side, 0);
    }
    sheet.body.set_spacing(0);
    let cancel = sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let save = sheet.button(t("settings_users.picture_save"), surface::Pill::Accent);
    cancel.set_width_request(93);
    save.set_width_request(93);
    save.add_css_class(surface::PILL_GRAY_OFF);
    save.set_sensitive(false);

    let current = malus_de_ui::avatar::find(&user.name, &user.home).and_then(|path| Raw::read(&path, 1024));
    let picture = match current {
        Some(photo) => Picture::new(Subject::Photo(photo.pixbuf()), 0),
        None => Picture::new(Subject::Initials(pictures::initials(&user.full_name)), 0),
    };
    let editor = Rc::new(Editor {
        window: window.clone(),
        user: user.clone(),
        nav,
        pages: RefCell::default(),
        albums: RefCell::default(),
        albums_open: Cell::new(false),
        filling: Cell::new(false),
        stage: sheet.body.clone(),
        turn: Rc::default(),
        camera: RefCell::default(),
        picture: RefCell::new(picture),
        preview,
        zoom,
        save,
        style_tab: RefCell::default(),
    });
    editor.connect(&sheet, saved);
    editor.fill_nav(&Page::Emoji);
    sheet.present();
    editor.nav.select(0);
    cancel.grab_focus();
    // La hoja mantiene viva su lógica, y la cámara, hasta que se cierra.
    let keep = RefCell::new(Some(editor));
    sheet.body.connect_unrealize(move |_| {
        if let Some(editor) = keep.take() {
            editor.turn.set(editor.turn.get() + 1);
            editor.camera.take();
        }
    });
}

fn round(cr: &Context, side: f64) {
    cr.arc(side / 2.0, side / 2.0, side / 2.0, 0.0, std::f64::consts::TAU);
    cr.clip();
}

/// Un círculo que se puede pulsar.
fn circle(side: i32, draw: impl Fn(&DrawingArea, &Context, f64) + 'static) -> Button {
    let area = DrawingArea::builder().content_width(side).content_height(side).build();
    area.set_draw_func(move |area, cr, w, _| {
        round(cr, f64::from(w));
        draw(area, cr, f64::from(w));
    });
    Button::builder().child(&area).has_frame(false).css_classes(["avatar-circle"]).build()
}

fn plus_circle(tooltip: &str) -> Button {
    let button = circle(SMALL.0, |area, cr, side| {
        let ink = paint::foreground(area);
        malus_de_ui::shape::fill(cr, ink.with_alpha(0.0));
        cr.rectangle(0.0, 0.0, side, side);
        malus_de_ui::shape::fill(cr, ink.with_alpha(0.09));
        for (w, h) in [(18.0, 2.0), (2.0, 18.0)] {
            cr.rectangle((side - w) / 2.0, (side - h) / 2.0, w, h);
        }
        malus_de_ui::shape::fill(cr, ink.with_alpha(0.6));
    });
    button.set_tooltip_text(Some(tooltip));
    button
}

fn grid((_, gap): (i32, i32), top: i32) -> Grid {
    let grid = Grid::builder().column_spacing(gap).row_spacing(gap + 2).margin_top(top).margin_bottom(20).halign(Align::Center).valign(Align::Start);
    grid.build()
}

fn message(text: &str) -> Label {
    Label::builder().label(text).css_classes(["avatar-message"]).wrap(true).justify(gtk4::Justification::Center).vexpand(true).valign(Align::Center).margin_start(30).margin_end(30).build()
}

impl Editor {
    fn connect(self: &Rc<Self>, sheet: &Sheet, saved: impl Fn() + 'static) {
        let me = Rc::downgrade(self);
        self.preview.set_draw_func(move |_, cr, w, _| {
            if let Some(editor) = me.upgrade() {
                round(cr, f64::from(w));
                editor.picture.borrow().draw(cr, f64::from(w));
            }
        });
        let me = Rc::downgrade(self);
        self.zoom.connect_value_changed(move |zoom| {
            let Some(editor) = me.upgrade().filter(|editor| editor.picture.borrow().zoom != zoom.value()) else { return };
            editor.picture.borrow_mut().set_zoom(zoom.value());
            editor.changed();
        });
        let drag = GestureDrag::new();
        let start = Rc::new(Cell::new((0.0, 0.0)));
        let (me, from) = (Rc::downgrade(self), start.clone());
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(editor) = me.upgrade() {
                from.set(editor.picture.borrow().shift);
            }
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |_, x, y| {
            let Some(editor) = me.upgrade() else { return };
            let (side, from) = (f64::from(PREVIEW), start.get());
            let before = editor.picture.borrow().shift;
            editor.picture.borrow_mut().set_shift(from.0 + x / side, from.1 + y / side);
            if editor.picture.borrow().shift != before {
                editor.changed();
            }
        });
        self.preview.add_controller(drag);

        let me = Rc::downgrade(self);
        self.nav.connect_select(move |index| {
            if let Some(editor) = me.upgrade().filter(|editor| !editor.filling.get()) {
                editor.open(index);
            }
        });
        let (me, dialog, saved) = (Rc::downgrade(self), sheet.dialog.clone(), Rc::new(saved));
        self.save.connect_clicked(move |save| {
            let Some(editor) = me.upgrade() else { return };
            let Some(png) = editor.picture.borrow().png() else { return };
            save.set_sensitive(false);
            let name = editor.user.name.clone();
            let (dialog, saved) = (dialog.clone(), saved.clone());
            let work = move || {
                let outcome = users::set_picture(&name, &png);
                if outcome.is_ok() {
                    pictures::remember(&png);
                }
                outcome
            };
            in_background(work, move |outcome| match outcome {
                Ok(()) => {
                    saved();
                    crate::close_attached_modal(&dialog);
                }
                Err(failure) => {
                    editor.save.set_sensitive(true);
                    if let Failure::Message(text) = failure {
                        show_mac_alert(&editor.window, t("settings_users.err_picture_title"), &text);
                    }
                }
            });
        });
    }

    fn changed(&self) {
        self.preview.queue_draw();
        self.save.set_sensitive(true);
    }

    fn choose(&self, picture: Picture) {
        self.picture.replace(picture);
        self.zoom.set_value(1.0);
        self.changed();
        self.style_ready();
    }

    // ---- Barra lateral ----

    fn fill_nav(&self, page: &Page) {
        let mut pages = vec![Page::Emoji, Page::Initials, Page::Camera, Page::Photos(None)];
        if self.albums_open.get() {
            pages.extend(self.albums.borrow().iter().map(|album| Page::Photos(Some(album.clone()))));
        }
        pages.push(Page::Suggestions);
        self.nav.clear();
        for page in &pages {
            // Delante, el hueco del triángulo de Fotos.
            let leading = GtkBox::builder().spacing(3).margin_end(3).build();
            let arrow = Image::builder().pixel_size(9).width_request(9).css_classes(["avatar-arrow"]).build();
            match page {
                Page::Photos(None) => arrow.set_icon_name(Some(if self.albums_open.get() { "pan-down-symbolic" } else { "pan-end-symbolic" })),
                Page::Photos(Some(_)) => leading.set_margin_start(12),
                _ => {}
            }
            leading.append(&arrow);
            leading.append(&Image::builder().icon_name(page.icon()).pixel_size(17).build());
            self.nav.add(Some(leading.upcast_ref()), &page.name());
        }
        let index = pages.iter().position(|p| p == page).unwrap_or(0);
        self.pages.replace(pages);
        self.filling.set(true);
        self.nav.select(index);
        self.filling.set(false);
    }

    fn open(self: &Rc<Self>, index: usize) {
        let Some(page) = self.pages.borrow().get(index).cloned() else { return };
        if page == Page::Photos(None) {
            // Los álbumes se abren y se cierran con la fila de Fotos.
            let open = !self.albums_open.get();
            self.albums_open.set(open);
            if open {
                let me = Rc::downgrade(self);
                in_background(
                    || pictures::albums(&pictures_dir()),
                    move |albums| {
                        let Some(editor) = me.upgrade().filter(|editor| editor.albums_open.get()) else { return };
                        editor.albums.replace(albums);
                        let page = editor.pages.borrow().get(editor.nav.selected()).cloned().unwrap_or(Page::Emoji);
                        editor.fill_nav(&page);
                    },
                );
            }
            self.fill_nav(&page);
        }
        self.show(&page);
    }

    // ---- Páginas ----

    fn show(self: &Rc<Self>, page: &Page) {
        self.turn.set(self.turn.get() + 1);
        self.camera.take();
        while let Some(child) = self.stage.first_child() {
            self.stage.remove(&child);
        }
        match page {
            Page::Emoji => self.emoji(),
            Page::Initials => self.colors(43, {
                let text = pictures::initials(&self.user.full_name);
                move |_| Subject::Initials(text.clone())
            }),
            Page::Camera => self.camera(),
            Page::Photos(album) => {
                let (folder, depth) = (album.clone().unwrap_or_else(pictures_dir), if album.is_some() { 2 } else { 3 });
                let add = album.is_none().then(|| self.file_button());
                self.photos(move || pictures::photos(&folder, depth, MAX_PHOTOS), add);
            }
            Page::Suggestions => self.photos(pictures::suggestions, None),
        }
    }

    fn scroll(&self, content: &impl IsA<Widget>) -> ScrolledWindow {
        let scroll = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).hexpand(true).child(content).build();
        self.stage.append(&scroll);
        scroll
    }

    fn emoji(self: &Rc<Self>) {
        let place = GtkBox::builder().orientation(Orientation::Vertical).vexpand(true).build();
        let tabs = GtkBox::builder().spacing(8).halign(Align::Center).margin_top(11).margin_bottom(9).build();
        let chosen = Rc::new(Cell::new(0));
        let mut areas = Vec::new();
        for (index, (icon, text)) in [("face-smile-symbolic", "settings_users.picture_emoji"), ("preferences-color-symbolic", "settings_users.picture_style")].into_iter().enumerate() {
            let label = GtkBox::builder().spacing(8).build();
            label.append(&Image::builder().icon_name(icon).pixel_size(15).build());
            label.append(&Label::new(Some(t(text))));
            let button = Button::builder().child(&label).has_frame(false).css_classes(["avatar-tab"]).build();
            let state = chosen.clone();
            let (wrap, area) = surface::backdrop(&button, malus_de_ui::tokens::radius::FIELD, move |area| {
                if state.get() == index { paint::theme_accent(area) } else { paint::foreground(area).with_alpha(0.0) }
            });
            paint::repaint_on_accent_change(&area);
            tabs.append(&wrap);
            areas.push((button, area));
        }
        let mark = |areas: &[(Button, DrawingArea)], index: usize| {
            for (i, (button, area)) in areas.iter().enumerate() {
                if i == index {
                    button.add_css_class("selected");
                } else {
                    button.remove_css_class("selected");
                }
                area.queue_draw();
            }
        };
        mark(&areas, 0);
        self.style_tab.replace(areas.get(1).map(|(button, _)| button.clone()));
        self.style_ready();
        for (index, (button, _)) in areas.iter().enumerate() {
            let (me, inside, chosen) = (Rc::downgrade(self), place.clone(), chosen.clone());
            let all: Vec<_> = areas.iter().map(|(button, area)| (button.downgrade(), area.downgrade())).collect();
            button.connect_clicked(move |_| {
                if chosen.replace(index) == index {
                    return;
                }
                let all: Vec<_> = all.iter().filter_map(|(button, area)| Some((button.upgrade()?, area.upgrade()?))).collect();
                mark(&all, index);
                if let Some(editor) = me.upgrade() {
                    editor.emoji_tab(&inside, index);
                }
            });
        }
        self.stage.append(&tabs);
        self.stage.append(&crate::sharing_sheets::separator());
        self.stage.append(&place);
        self.emoji_tab(&place, 0);
    }

    /// El estilo es el color de detrás de un emoji: sin emoji no hay nada que elegir.
    fn style_ready(&self) {
        if let Some(tab) = self.style_tab.borrow().as_ref() {
            tab.set_sensitive(matches!(self.picture.borrow().subject, Subject::Emoji(_)) && pictures::has_emoji());
        }
    }

    fn emoji_tab(self: &Rc<Self>, place: &GtkBox, tab: usize) {
        while let Some(child) = place.first_child() {
            place.remove(&child);
        }
        if !pictures::has_emoji() {
            place.append(&self.emoji_missing());
            return;
        }
        let content: Widget = if tab == 0 {
            self.emoji_grid().upcast()
        } else {
            let chosen = match &self.picture.borrow().subject {
                Subject::Emoji(text) => text.clone(),
                _ => EMOJIS[0].0.to_string(),
            };
            self.color_grid(30, move |_| Subject::Emoji(chosen.clone())).upcast()
        };
        place.append(&ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).child(&content).build());
    }

    /// En lugar de los emojis, cuando no hay con qué dibujarlos.
    fn emoji_missing(self: &Rc<Self>) -> GtkBox {
        let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(14).vexpand(true).valign(Align::Center).build();
        let about = message(t("settings_users.picture_no_emoji"));
        about.set_vexpand(false);
        column.append(&about);
        let (wrap, install) = button::pill(t("settings_users.picture_install"), surface::Pill::Soft);
        wrap.set_halign(Align::Center);
        column.append(&wrap);
        let me = Rc::downgrade(self);
        install.connect_clicked(move |install| {
            install.set_sensitive(false);
            let (me, install) = (me.clone(), install.clone());
            in_background(users::install_emoji, move |outcome| {
                install.set_sensitive(true);
                let Some(editor) = me.upgrade() else { return };
                if let Err(failure) = outcome {
                    return show_failure(&editor.window, t("settings_users.err_emoji_title"), failure);
                }
                // GTK vuelve a mirar qué fuentes hay; el mapa de Pango se queda con las de antes y se hace otro.
                if let Some(settings) = gtk4::Settings::default() {
                    settings.set_gtk_fontconfig_timestamp(settings.gtk_fontconfig_timestamp() + 1);
                }
                pangocairo::FontMap::set_default(None);
                if install.is_mapped() {
                    editor.show(&Page::Emoji);
                }
            });
        });
        column
    }

    fn emoji_grid(self: &Rc<Self>) -> Grid {
        let grid = grid(SMALL, 30);
        let more = plus_circle(t("settings_users.picture_more_emoji"));
        let chooser = gtk4::EmojiChooser::new();
        chooser.set_parent(&more);
        let me = Rc::downgrade(self);
        chooser.connect_emoji_picked(move |_, text| {
            if let Some(editor) = me.upgrade() {
                // Se queda con el color que ya hubiera, si era de otro emoji.
                let color = editor.picture.borrow().color;
                editor.choose(Picture::new(Subject::Emoji(text.to_string()), color));
            }
        });
        let panel = chooser.downgrade();
        more.connect_clicked(move |_| {
            if let Some(panel) = panel.upgrade() {
                panel.popup();
            }
        });
        more.connect_destroy(move |_| chooser.unparent());
        grid.attach(&more, 0, 0, 1, 1);
        for (index, (text, color)) in EMOJIS.into_iter().enumerate() {
            let picture = Picture::new(Subject::Emoji(text.to_string()), color);
            let place = index as i32 + 1;
            grid.attach(&self.option(SMALL.0, picture), place % 6, place / 6, 1, 1);
        }
        grid
    }

    /// Una imagen ya hecha que se elige al pulsarla.
    fn option(self: &Rc<Self>, side: i32, picture: Picture) -> Button {
        let shown = picture.clone();
        let button = circle(side, move |_, cr, side| shown.draw(cr, side));
        let me = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(editor) = me.upgrade() {
                editor.choose(picture.clone());
            }
        });
        button
    }

    fn colors(self: &Rc<Self>, top: i32, subject: impl Fn(usize) -> Subject) {
        let grid = self.color_grid(top, subject);
        self.scroll(&grid);
    }

    fn color_grid(self: &Rc<Self>, top: i32, subject: impl Fn(usize) -> Subject) -> Grid {
        let grid = grid(LARGE, top);
        for color in 0..COLORS.len() {
            let place = color as i32;
            grid.attach(&self.option(LARGE.0, Picture::new(subject(color), color)), place % 4, place / 4, 1, 1);
        }
        grid
    }

    // ---- Fotos ----

    /// Las fotos se leen en otro hilo y van apareciendo.
    fn photos(self: &Rc<Self>, find: impl FnOnce() -> Vec<PathBuf> + Send + 'static, first: Option<Button>) {
        let grid = grid(SMALL, 20);
        let offset = i32::from(first.is_some());
        if let Some(first) = &first {
            grid.attach(first, 0, 0, 1, 1);
        }
        self.scroll(&grid);
        let turn = self.turn.get();
        let (tx, rx) = async_channel::bounded::<(PathBuf, Raw)>(8);
        std::thread::spawn(move || {
            for path in find() {
                if let Some(photo) = Raw::read(&path, SMALL.0 * 2) {
                    if tx.send_blocking((path, photo)).is_err() {
                        return;
                    }
                }
            }
        });
        let (me, stage) = (Rc::downgrade(self), self.stage.clone());
        glib::spawn_future_local(async move {
            let mut count = 0;
            while let Ok((path, photo)) = rx.recv().await {
                let Some(editor) = me.upgrade().filter(|editor| editor.turn.get() == turn) else { return };
                let Some(thumb) = pictures::square(&photo.pixbuf(), SMALL.0 * 2) else { continue };
                let place = offset + count;
                grid.attach(&editor.photo_button(&path, thumb), place % 6, place / 6, 1, 1);
                count += 1;
            }
            let current = me.upgrade().is_some_and(|editor| editor.turn.get() == turn);
            if current && count == 0 {
                stage.append(&message(t("settings_users.picture_no_photos")));
                if let Some(scroll) = grid.ancestor(ScrolledWindow::static_type()) {
                    scroll.set_vexpand(false);
                    scroll.set_visible(offset > 0);
                    scroll.set_size_request(-1, 90);
                }
            }
        });
    }

    fn photo_button(self: &Rc<Self>, path: &Path, thumb: Pixbuf) -> Button {
        let button = circle(SMALL.0, move |_, cr, side| Picture::new(Subject::Photo(thumb.clone()), 0).draw(cr, side));
        // El nombre de las que trae Malus no dice nada.
        if !path.starts_with(pictures::bundled_dir()) {
            button.set_tooltip_text(path.file_name().map(|name| name.to_string_lossy().into_owned()).as_deref());
        }
        let (me, path) = (Rc::downgrade(self), path.to_path_buf());
        button.connect_clicked(move |_| {
            if let Some(editor) = me.upgrade() {
                editor.choose_file(&path);
            }
        });
        button
    }

    fn choose_file(self: &Rc<Self>, path: &Path) {
        let (me, path) = (Rc::downgrade(self), path.to_path_buf());
        in_background(
            move || Raw::read(&path, 1024),
            move |photo| {
                let Some(editor) = me.upgrade() else { return };
                match photo {
                    Some(photo) => editor.choose(Picture::new(Subject::Photo(photo.pixbuf()), 0)),
                    None => show_mac_alert(&editor.window, t("settings_users.err_picture_title"), t("settings_users.err_picture")),
                }
            },
        );
    }

    fn file_button(self: &Rc<Self>) -> Button {
        let button = plus_circle(t("settings_users.picture_choose"));
        let me = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            let Some(editor) = me.upgrade() else { return };
            let mimes: Vec<(u32, &str)> = ["image/jpeg", "image/png", "image/webp", "image/gif"].map(|mime| (1, mime)).to_vec();
            let request = ChooserRequest::open(t("settings_users.picture_choose"))
                .folder(Some(pictures_dir()).filter(|dir| dir.is_dir()))
                .filter(t("settings_users.picture_photos"), &mimes);
            let window = editor.window.clone();
            let me = Rc::downgrade(&editor);
            malus_de_ui::file_chooser::choose(Some(window.upcast_ref()), request, move |paths| {
                if let (Some(editor), Some(path)) = (me.upgrade(), paths.into_iter().next()) {
                    editor.choose_file(&path);
                }
            });
        });
        button
    }

    // ---- Cámara ----

    fn camera(self: &Rc<Self>) {
        let Some(device) = camera::device() else {
            self.stage.append(&message(t("settings_users.picture_no_camera")));
            return;
        };
        let frame: Rc<RefCell<Option<Pixbuf>>> = Rc::default();
        let view = DrawingArea::builder().hexpand(true).vexpand(true).build();
        let shown = frame.clone();
        view.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            cr.set_source_rgb(0.08, 0.08, 0.08);
            let _ = cr.paint();
            let Some(frame) = shown.borrow().clone() else { return };
            let (scale, x, y) = cover(&frame, w, h);
            let _ = cr.save();
            cr.translate(x, y);
            cr.scale(scale, scale);
            cr.set_source_pixbuf(&frame, 0.0, 0.0);
            let _ = cr.paint();
            let _ = cr.restore();
            // Fuera del círculo no sale en la foto.
            cr.rectangle(0.0, 0.0, w, h);
            cr.new_sub_path();
            cr.arc_negative(LENS.1, LENS.2, LENS.0, std::f64::consts::TAU, 0.0);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.45);
            let _ = cr.fill();
        });
        let stage = Overlay::builder().child(&view).vexpand(true).build();
        let icon = Image::builder().icon_name("applets-screenshooter-symbolic").pixel_size(20).build();
        let shoot = Button::builder()
            .child(&icon)
            .has_frame(false)
            .css_classes(["avatar-shutter"])
            .tooltip_text(t("settings_users.picture_shoot"))
            .halign(Align::Center)
            .valign(Align::End)
            .margin_bottom(22)
            .sensitive(false)
            .build();
        stage.add_overlay(&shoot);
        self.stage.append(&stage);

        let (me, last, area) = (Rc::downgrade(self), frame.clone(), view.clone());
        shoot.connect_clicked(move |_| {
            let (Some(editor), Some(frame)) = (me.upgrade(), last.borrow().clone()) else { return };
            // Lo que se ve dentro del círculo, en píxeles de la cámara.
            let (scale, x, y) = cover(&frame, f64::from(area.width()), f64::from(area.height()));
            let side = ((LENS.0 * 2.0 / scale) as i32).min(frame.width()).min(frame.height());
            let left = (((LENS.1 - LENS.0 - x) / scale) as i32).clamp(0, frame.width() - side);
            let top = (((LENS.2 - LENS.0 - y) / scale) as i32).clamp(0, frame.height() - side);
            if let Some(photo) = frame.new_subpixbuf(left, top, side, side).copy() {
                editor.choose(Picture::new(Subject::Photo(photo), 0));
            }
        });
        let (me, view, turn) = (Rc::downgrade(self), view.downgrade(), self.turn.get());
        let camera = Camera::start(&device, move |image| {
            let Some(editor) = me.upgrade().filter(|editor| editor.turn.get() == turn) else { return };
            match image {
                Some(image) => {
                    frame.replace(Some(image));
                    shoot.set_sensitive(true);
                    if let Some(view) = view.upgrade() {
                        view.queue_draw();
                    }
                }
                None => editor.camera_failed(),
            }
        });
        match camera {
            Ok(camera) => drop(self.camera.replace(Some(camera))),
            Err(_) => self.camera_failed(),
        }
    }

    fn camera_failed(&self) {
        while let Some(child) = self.stage.first_child() {
            self.stage.remove(&child);
        }
        self.stage.append(&message(t("settings_users.picture_camera_error")));
    }
}

/// Escala y posición con las que `photo` cubre `w` × `h`.
fn cover(photo: &Pixbuf, w: f64, h: f64) -> (f64, f64, f64) {
    let (pw, ph) = (f64::from(photo.width()), f64::from(photo.height()));
    let scale = (w / pw).max(h / ph);
    (scale, (w - pw * scale) / 2.0, (h - ph * scale) / 2.0)
}

fn pictures_dir() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Pictures).unwrap_or_else(|| glib::home_dir().join("Pictures"))
}
