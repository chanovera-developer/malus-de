//! Ajustes de Vista Previa: General, Imágenes, PDF y 3D.

use super::widgets::{self, Form};
use super::AppRc;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Orientation, Stack};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use preview_core::settings::{Engine, FullScale, OpenIn, PageLayout, Settings};
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static OPEN: RefCell<Option<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(None) };
}

/// Cambia una preferencia y la aplica a las ventanas abiertas.
fn change(app: &AppRc, f: impl FnOnce(&mut Settings)) {
    app.set(f);
    let windows = app.windows.borrow().clone();
    windows.iter().for_each(|w| w.apply_settings());
    app.refresh_menu();
}

fn page() -> (GtkBox, Form) {
    let b = GtkBox::builder().orientation(Orientation::Vertical).halign(Align::Center).css_classes(["pv-prefs-page"]).build();
    let f = Form::new();
    f.grid.set_row_spacing(12);
    b.append(&f.grid);
    (b, f)
}

fn select<T: Copy + PartialEq + 'static>(app: &AppRc, form: &Form, label: &str, items: &[(&str, T)], now: T, set: fn(&mut Settings, T)) {
    let names: Vec<&str> = items.iter().map(|i| t(&format!("preview.{}", i.0))).collect();
    let values: Vec<T> = items.iter().map(|i| i.1).collect();
    let s = Select::new(&names, values.iter().position(|v| *v == now).unwrap_or(0) as u32);
    form.add(t(&format!("preview.{label}")), s.widget());
    let app = app.clone();
    s.connect_changed(move |i| {
        if let Some(v) = values.get(i as usize) {
            change(&app, |s| set(s, *v));
        }
    });
}

fn toggle(app: &AppRc, form: &Form, label: &str, now: bool, set: fn(&mut Settings, bool)) {
    let s = MacSwitch::new(now);
    form.add(t(&format!("preview.{label}")), s.widget());
    let app = app.clone();
    s.connect_state_set(move |_, on| {
        change(&app, |s| set(s, on));
        glib::Propagation::Proceed
    });
}

pub fn show(app: &AppRc) {
    if let Some(w) = OPEN.with(|o| o.borrow().as_ref().and_then(|w| w.upgrade())) {
        w.present();
        return;
    }
    let window = gtk4::Window::builder().title(tf("preview.prefs_title", &[("app", t("preview.app_name"))])).resizable(false).default_width(540).css_classes(["pv-dialog", "pv-prefs"]).build();
    window.set_application(Some(&app.gtk));
    if let Some(w) = app.active() {
        window.set_transient_for(Some(&w.window));
    }
    let bar = GtkBox::builder().css_classes(["pv-panel-bar"]).build();
    bar.append(&malus_de_ui::lights::traffic_lights(malus_de_ui::lights::Lights::CloseWithDimmed));
    let title = widgets::label(t("preview.prefs_general"), "pv-panel-title");
    title.set_hexpand(true);
    title.set_halign(Align::Center);
    title.set_margin_end(54);
    bar.append(&title);
    window.set_titlebar(Some(&gtk4::WindowHandle::builder().child(&bar).build()));
    let stack = Stack::builder().vhomogeneous(false).interpolate_size(true).build();
    let s = app.settings.borrow().clone();
    let scales = [("scale_pixel", FullScale::Pixel), ("scale_print", FullScale::Print)];

    // General
    let (p, f) = page();
    let row = GtkBox::builder().spacing(8).build();
    let well = gtk4::Button::builder().has_frame(false).tooltip_text(t("preview.prefs_background")).css_classes(["pv-dot"]).build();
    let paint = {
        let well = well.clone();
        move |c: Option<(f64, f64, f64)>| well.set_child(Some(&widgets::swatch(Some(c.map_or((0.5, 0.5, 0.52, 1.0), |c| (c.0, c.1, c.2, 1.0))), 26)))
    };
    paint(s.background);
    let (a, w, pt) = (app.clone(), window.downgrade(), paint.clone());
    well.connect_clicked(move |_| {
        let c = a.settings.borrow().background.unwrap_or((0.5, 0.5, 0.52));
        let (a, pt) = (a.clone(), pt.clone());
        widgets::choose_color(w.upgrade().as_ref(), (c.0, c.1, c.2, 1.0), move |c| {
            let c = Some((c.0, c.1, c.2));
            pt(c);
            change(&a, |s| s.background = c);
        });
    });
    let reset = gtk4::Button::builder().label(t("preview.reset")).has_frame(false).valign(Align::Center).build();
    malus_de_ui::button::style(&reset, malus_de_ui::button::Look::Soft, 10, 3);
    let a = app.clone();
    reset.connect_clicked(move |_| {
        paint(None);
        change(&a, |s| s.background = None);
    });
    row.append(&well);
    row.append(&reset);
    f.add(t("preview.prefs_background"), &row);
    toggle(app, &f, "prefs_sign", s.sign_annotations, |s, v| s.sign_annotations = v);
    let (field, e) = widgets::entry(&s.author, 24);
    f.add(t("preview.prefs_name"), &field);
    let a = app.clone();
    e.connect_changed(move |e| {
        let v = e.text().trim().to_string();
        change(&a, |s| s.author = v);
    });
    stack.add_named(&p, Some("general"));

    // Imágenes
    let (p, f) = page();
    select(app, &f, "prefs_open_in", &[("open_same", OpenIn::SameWindow), ("open_own", OpenIn::OwnWindow)], s.open_in, |s, v| s.open_in = v);
    select(app, &f, "prefs_full_scale", &scales, s.image_scale, |s, v| s.image_scale = v);
    stack.add_named(&p, Some("images"));

    // PDF
    let (p, f) = page();
    select(app, &f, "prefs_full_scale", &scales, s.pdf_scale, |s, v| s.pdf_scale = v);
    toggle(app, &f, "prefs_resume", s.resume_last_page, |s, v| s.resume_last_page = v);
    select(app, &f, "prefs_layout", &[("menu_continuous", PageLayout::Continuous), ("menu_single_page", PageLayout::Single), ("menu_two_pages", PageLayout::Two)], s.layout, |s, v| s.layout = v);
    toggle(app, &f, "prefs_slideshow", s.slideshow_fullscreen, |s, v| s.slideshow_fullscreen = v);
    toggle(app, &f, "prefs_logical", s.logical_pages, |s, v| s.logical_pages = v);
    stack.add_named(&p, Some("pdf"));

    // 3D
    let (p, f) = page();
    select(app, &f, "prefs_engine", &[("menu_engine_standard", Engine::Standard), ("menu_engine_fast", Engine::Fast), ("menu_engine_rays", Engine::RayTracer)], s.engine, |s, v| s.engine = v);
    toggle(app, &f, "prefs_double", s.double_sided, |s, v| s.double_sided = v);
    stack.add_named(&p, Some("model"));

    let tabs = GtkBox::builder().spacing(4).halign(Align::Center).css_classes(["pv-prefs-tabs"]).build();
    let made: Rc<RefCell<Vec<(String, gtk4::Button)>>> = Rc::default();
    for (id, icon) in [("general", "emblem-system-symbolic".to_string()), ("images", "image-x-generic-symbolic".into()), ("pdf", widgets::icon_name("document")), ("model", widgets::icon_name("model"))] {
        let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
        col.append(&gtk4::Image::builder().icon_name(icon).pixel_size(20).build());
        col.append(&gtk4::Label::new(Some(t(&format!("preview.prefs_{id}")))));
        let b = gtk4::Button::builder().child(&col).has_frame(false).css_classes(["pv-prefs-tab"]).build();
        malus_de_ui::button::style(&b, malus_de_ui::button::Look::Icon, 12, 5);
        widgets::set_on(&b, id == "general");
        let (st, m, ti) = (stack.clone(), made.clone(), title.clone());
        b.connect_clicked(move |_| {
            st.set_visible_child_name(id);
            ti.set_text(t(&format!("preview.prefs_{id}")));
            m.borrow().iter().for_each(|(i, b)| widgets::set_on(b, i == id));
        });
        tabs.append(&b);
        made.borrow_mut().push((id.into(), b));
    }
    let root = GtkBox::new(Orientation::Vertical, 0);
    root.append(&tabs);
    root.append(&gtk4::Separator::new(Orientation::Horizontal));
    root.append(&stack);
    window.set_child(Some(&root));
    malus_de_ui::modal::keys(&window, None);
    let m = made;
    window.connect_close_request(move |_| {
        m.borrow_mut().clear();
        OPEN.with(|o| *o.borrow_mut() = None);
        glib::Propagation::Proceed
    });
    OPEN.with(|o| *o.borrow_mut() = Some(window.downgrade()));
    window.present();
}
