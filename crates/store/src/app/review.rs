//! Calificaciones y reseñas: la sección de la ficha, la página con todas y la ventana para escribir
//! una.

use super::cards::{self, compact, label, line, stars};
use super::{account, ago, lang, UiRc, PADDING};
use gtk4::prelude::*;
use gtk4::{gio, glib, Align, Box as GtkBox, Button, Entry, Image, Orientation, TextView};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::shelf::Shelf;
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::tokens::{alpha, radius};
use malus_de_ui::{button, field, modal, shape};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use store_core::appstream::UrlKind;
use store_core::catalog::App;
use store_core::reviews::{self, Draft, Rating, Review};

/// Alto mínimo del contenido de una tarjeta; crecen hasta la más larga de las que se ven juntas.
const CARD_HEIGHT: i32 = 100;
const CARD_PAD: i32 = 20;
const STAR: i32 = 26;

/// Si el servicio puede saber de qué app se habla: hace falta un identificador de AppStream.
fn has_reviews(app: &App) -> bool {
    !app.info.is_addon() && !app.id().starts_with("rpm.")
}

/// Las reseñas de una app, de la red la primera vez.
async fn list(ui: &UiRc, app: &App) -> Rc<Vec<Review>> {
    let known = ui.reviews.borrow().get(app.id()).cloned();
    if let Some(list) = known {
        return list;
    }
    let ids: Vec<String> = std::iter::once(&app.info.id).chain(&app.info.aliases).take(4).flat_map(|id| [id.clone(), format!("{id}.desktop")]).collect();
    match gio::spawn_blocking(move || reviews::reviews(&ids, lang())).await {
        Ok(Ok(list)) => {
            let list = Rc::new(list);
            ui.reviews.borrow_mut().insert(app.id().to_string(), list.clone());
            list
        }
        _ => Rc::default(),
    }
}

/// La sección de la ficha.
pub fn section(ui: &UiRc, page: &GtkBox, app: &Arc<App>) {
    if !has_reviews(app) {
        return;
    }
    let rating = ui.rating(app);
    let all = cards::link_to(ui, t("store.see_all"), format!("reviews:{}", app.id()));
    all.set_visible(false);
    page.append(&cards::section_with(t("store.ratings"), Some(&all)));
    if rating.total() > 0 {
        page.append(&summary(ui, &rating));
    } else {
        let none = label(t("store.no_ratings"), "store-note");
        none.set_margin_start(PADDING);
        page.append(&none);
    }
    page.append(&rate_row(ui, app));
    if rating.total() == 0 {
        return;
    }
    let slot = cards::column();
    page.append(&slot);
    let (weak, slot, all, app) = (Rc::downgrade(ui), slot.downgrade(), all.downgrade(), app.clone());
    glib::spawn_future_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        let list = list(&ui, &app).await;
        let (Some(slot), Some(all)) = (slot.upgrade(), all.upgrade()) else { return };
        if list.is_empty() {
            return;
        }
        all.set_visible(list.len() > 2);
        let shelf = Shelf::new(1, 360);
        shelf.set_margin_top(20);
        for r in list.iter().take(12) {
            shelf.append(&card(&ui, r));
        }
        slot.append(&shelf);
    });
}

/// Página con todas las reseñas; devuelve su título.
pub fn page(ui: &UiRc, page: &GtkBox, id: &str) -> String {
    let app = ui.data.borrow().catalog.get(id).cloned();
    let Some(app) = app else { return String::new() };
    let title = t("store.ratings");
    page.append(&cards::page_title(title, None));
    let rating = ui.rating(&app);
    page.append(&summary(ui, &rating));
    page.append(&rate_row(ui, &app));
    let grid = cards::grid();
    grid.set_row_spacing(super::GAP as u32);
    grid.set_margin_top(20);
    page.append(&grid);
    let note = cards::lines(t("store.reviews_note"), "store-fact-note", 2);
    cards::margins(&note);
    note.set_margin_top(18);
    page.append(&note);
    let (weak, grid) = (Rc::downgrade(ui), grid.downgrade());
    let name = app.info.name.clone();
    glib::spawn_future_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        let list = list(&ui, &app).await;
        let Some(grid) = grid.upgrade() else { return };
        for r in list.iter().take(120) {
            cards::grid_append(&grid, &card(&ui, r));
        }
    });
    format!("{name} · {title}")
}

/// La nota en grande, cuántas hay y cómo se reparten.
fn summary(ui: &UiRc, rating: &Rating) -> GtkBox {
    let wide = ui.content_width() - 2 * PADDING > 700;
    let row = GtkBox::builder().spacing(super::GAP).homogeneous(wide).build();
    cards::margins(&row);
    let left = GtkBox::builder().spacing(10).build();
    let big = label(&format!("{:.1}", rating.average()), "store-rating-big");
    left.append(&big);
    let of = label(t("store.out_of_5"), "store-rating-of");
    of.set_valign(Align::Baseline);
    big.set_valign(Align::Baseline);
    left.append(&of);
    let count = label(&count(rating), "store-rating-count");
    count.set_hexpand(true);
    count.set_halign(Align::End);
    count.set_valign(Align::Baseline);
    left.append(&count);
    row.append(&left);

    let bars = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).valign(Align::Center).hexpand(true).build();
    let total = f64::from(rating.total().max(1));
    for n in (1..=5usize).rev() {
        let share = f64::from(rating.0[n - 1]) / total;
        let line = GtkBox::builder().spacing(10).build();
        let marks = GtkBox::builder().spacing(1).halign(Align::End).css_classes(["store-stars"]).build();
        for _ in 0..n {
            marks.append(&Image::builder().icon_name("starred-symbolic").pixel_size(8).build());
        }
        // Las estrellas acaban todas a la misma altura.
        let side = GtkBox::builder().width_request(5 * 9).build();
        marks.set_hexpand(true);
        side.append(&marks);
        side.set_hexpand(false);
        line.append(&side);
        let bar = gtk4::DrawingArea::builder().hexpand(true).content_height(3).valign(Align::Center).build();
        bar.set_draw_func(move |area, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let fg = malus_de_ui::paint::foreground(area);
            for (width, a) in [(w, 0.10), (if share > 0.0 { (w * share).max(h) } else { 0.0 }, 0.72)] {
                if width > 0.0 {
                    shape::squircle(cr, 0.0, 0.0, width, h, h / 2.0);
                    shape::fill(cr, fg.with_alpha(a));
                }
            }
        });
        line.append(&bar);
        bars.append(&line);
    }
    row.append(&bars);
    row
}

/// «220 k calificaciones».
pub fn count(rating: &Rating) -> String {
    match rating.total() {
        1 => t("store.one_rating").into(),
        n => tf("store.n_ratings", &[("n", &compact(n.into()))]),
    }
}

fn set_stars(images: &[Image], on: usize) {
    for (i, image) in images.iter().enumerate() {
        image.set_icon_name(Some(if i < on { "starred-symbolic" } else { "non-starred-symbolic" }));
    }
}

/// Cinco estrellas que se llenan con el cursor. `value` es cuántas quedan puestas; al pulsar una se
/// llama a `on_pick` con su número, y lo que devuelve es lo que queda.
fn picker(value: usize, on_pick: impl Fn(usize) -> usize + 'static) -> GtkBox {
    let row = GtkBox::builder().valign(Align::Center).css_classes(["store-picker"]).build();
    let images: Rc<Vec<Image>> = Rc::new((0..5).map(|_| Image::builder().pixel_size(STAR).build()).collect());
    let (value, on_pick) = (Rc::new(Cell::new(value)), Rc::new(on_pick));
    set_stars(&images, value.get());
    for (i, image) in images.iter().enumerate() {
        image.set_margin_start(12);
        image.set_margin_end(12);
        let b = Button::builder().child(image).has_frame(false).css_classes(["mui-button"]).tooltip_text(tf("store.n_stars", &[("n", &(i + 1).to_string())])).build();
        let (images, value, on_pick) = (images.clone(), value.clone(), on_pick.clone());
        {
            let images = images.clone();
            let hover = gtk4::EventControllerMotion::new();
            hover.connect_enter(move |_, _, _| set_stars(&images, i + 1));
            b.add_controller(hover);
        }
        b.connect_clicked(move |_| {
            value.set(on_pick(i + 1));
            set_stars(&images, value.get());
        });
        row.append(&b);
    }
    let out = gtk4::EventControllerMotion::new();
    out.connect_leave(move |_| set_stars(&images, value.get()));
    row.add_controller(out);
    row
}

/// «Haz clic para calificar», con los enlaces a la derecha.
fn rate_row(ui: &UiRc, app: &Arc<App>) -> GtkBox {
    let row = GtkBox::builder().spacing(4).margin_top(22).build();
    cards::margins(&row);
    row.append(&label(t("store.tap_to_rate"), "store-rate"));
    let (weak, a) = (Rc::downgrade(ui), app.clone());
    row.append(&picker(0, move |n| {
        if let Some(ui) = weak.upgrade() {
            open(&ui, &a, n);
        }
        0
    }));
    let links = GtkBox::builder().spacing(20).hexpand(true).halign(Align::End).build();
    let (weak, a) = (Rc::downgrade(ui), app.clone());
    links.append(&cards::icon_link("store-write-symbolic", t("store.write_review"), move || {
        if let Some(ui) = weak.upgrade() {
            open(&ui, &a, 0);
        }
    }));
    let help = app.url(UrlKind::Help).or_else(|| app.url(UrlKind::Bugs)).filter(|u| u.starts_with("http"));
    if let Some(url) = help.map(String::from) {
        let weak = Rc::downgrade(ui);
        links.append(&cards::icon_link("store-support-symbolic", t("store.app_support"), move || {
            if let Some(ui) = weak.upgrade() {
                ui.open_link(&url);
            }
        }));
    }
    row.append(&links);
    row
}

fn card(ui: &UiRc, r: &Review) -> gtk4::Overlay {
    let b = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).margin_start(CARD_PAD).margin_end(CARD_PAD).margin_top(16).margin_bottom(16).height_request(CARD_HEIGHT).build();
    let head = GtkBox::builder().spacing(8).build();
    let title = cards::short(&r.title, "store-review-title");
    head.append(&title);
    head.append(&label(&ago(r.date), "store-review-note"));
    b.append(&head);
    let under = GtkBox::builder().spacing(8).build();
    let s = stars(f64::from(r.stars), 14);
    s.add_css_class("store-stars-color");
    s.set_hexpand(true);
    s.set_accessible_role(gtk4::AccessibleRole::Img);
    s.update_property(&[gtk4::accessible::Property::Label(&tf("store.n_stars", &[("n", &r.stars.to_string())]))]);
    under.append(&s);
    let author = line(&r.author, "store-review-note");
    author.set_max_width_chars(24);
    under.append(&author);
    b.append(&under);
    let (weak, title, full) = (Rc::downgrade(ui), r.title.clone(), r.text.clone());
    let text = cards::clipped(&r.text, "store-body", cards::column_width(ui) - 2 * CARD_PAD, 7, move |_, _| {
        if let Some(ui) = weak.upgrade() {
            account::read(&ui, &title, &full);
        }
    });
    text.set_margin_top(6);
    b.append(&text);
    surface::card(&b, radius::CARD + 8.0, alpha::CARD, 0.0)
}

/// La ventana para escribir una reseña, con `stars` ya puestas. Nada sale del equipo hasta «Publicar».
pub fn open(ui: &UiRc, app: &Arc<App>, stars: usize) {
    let version = {
        let installed = ui.installed.borrow();
        installed.offer(app).and_then(|o| installed.find(&o.package)).map(|(v, _)| v)
    };
    let Some(version) = version else {
        ui.toast.show(t("store.review_need_app"));
        return;
    };
    let w = account::window(ui, 480, -1);
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
    let form = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_start(account::MARGIN).margin_end(account::MARGIN).margin_top(20).build();
    form.append(&cards::lines(&tf("store.review_title", &[("app", &app.info.name)]), "store-dialog-title", 2));

    let title = Entry::builder().placeholder_text(t("store.review_field_title")).max_length(reviews::TITLE_MAX as i32).build();
    let text = TextView::builder().wrap_mode(gtk4::WrapMode::WordChar).accepts_tab(false).top_margin(6).bottom_margin(6).left_margin(8).right_margin(8).css_classes(["store-review-text"]).build();
    text.update_property(&[gtk4::accessible::Property::Label(t("store.review_field_text"))]);
    let scroll = gtk4::ScrolledWindow::builder().child(&text).min_content_height(130).hscrollbar_policy(gtk4::PolicyType::Never).build();
    let (_, real, _) = account::user();
    let name = Entry::builder().text(real.split(' ').next().unwrap_or("")).max_length(60).hexpand(true).build();
    let error = cards::lines("", "store-error", 3);
    error.set_visible(false);

    let (send_pill, send) = button::pill(t("store.review_send"), Pill::Accent);
    let (cancel_pill, cancel) = button::pill(t("common.cancel"), Pill::Soft);
    let chosen = Rc::new(Cell::new(stars));
    let draft = {
        let (chosen, title, text, name) = (chosen.clone(), title.clone(), text.clone(), name.clone());
        let app = app.id().to_string();
        let locale = malus_de_common::apps::session_locale_codes().0;
        move || {
            let buffer = text.buffer();
            Draft {
                app: app.clone(),
                version: version.clone(),
                stars: chosen.get() as u8,
                title: title.text().into(),
                text: buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).into(),
                author: name.text().into(),
                locale: if locale.is_empty() { "en_US".into() } else { locale.clone() },
            }
        }
    };
    let check = {
        let (send, draft) = (send.downgrade(), draft.clone());
        Rc::new(move || {
            if let Some(send) = send.upgrade() {
                send.set_sensitive(draft().is_ready());
            }
        })
    };
    check();

    let picked = check.clone();
    let picker = picker(stars, move |n| {
        chosen.set(n);
        picked();
        n
    });
    picker.set_halign(Align::Center);
    form.append(&picker);
    form.append(&field::wrap(&title, Some(radius::BUTTON)));
    let hint = label(t("store.review_field_text"), "store-note");
    hint.set_can_target(false);
    hint.set_halign(Align::Start);
    hint.set_valign(Align::Start);
    hint.set_margin_start(12);
    hint.set_margin_top(9);
    let area = gtk4::Overlay::builder().child(&field::wrap(&scroll, Some(radius::BUTTON))).build();
    area.add_overlay(&hint);
    form.append(&area);
    let sign = GtkBox::builder().spacing(10).build();
    sign.append(&label(t("store.review_field_name"), "store-note"));
    sign.append(&field::wrap(&name, Some(radius::BUTTON)));
    form.append(&sign);
    form.append(&cards::lines(t("store.review_public"), "store-fact-note", 6));
    form.append(&error);
    root.append(&form);
    root.append(&account::footer(&[&cancel_pill, &send_pill]));
    w.set_child(Some(&gtk4::WindowHandle::builder().child(&root).build()));

    for entry in [&title, &name] {
        let check = check.clone();
        entry.connect_changed(move |_| check());
    }
    text.buffer().connect_changed(move |b| {
        hint.set_visible(b.char_count() == 0);
        check();
    });
    let weak = w.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
    });
    let (weak, window) = (Rc::downgrade(ui), w.downgrade());
    send.connect_clicked(move |send| {
        let (weak, window, send, error, draft) = (weak.clone(), window.clone(), send.clone(), error.clone(), draft());
        send.set_sensitive(false);
        button::set_text(&send, t("store.review_sending"));
        error.set_visible(false);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || reviews::submit(&draft)).await.unwrap_or_else(|_| Err(String::new()));
            match result {
                Ok(()) => {
                    if let Some(w) = window.upgrade() {
                        w.close();
                    }
                    if let Some(ui) = weak.upgrade() {
                        ui.toast.show(t("store.review_sent"));
                    }
                }
                Err(e) => {
                    error.set_label(&tf("store.review_failed", &[("error", &e)]));
                    error.set_visible(true);
                    button::set_text(&send, t("store.review_send"));
                    send.set_sensitive(true);
                }
            }
        });
    });
    modal::keys(&w, None);
    ui.scrim.present(&w);
    title.grab_focus();
}
