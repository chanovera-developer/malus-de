//! «Acerca de PollenDrop y la privacidad»: el modal de Ajustes > General > PollenDrop y
//! continuidad. Dos páginas que comparten el pie: el texto de PollenDrop y, desde «Consulta
//! cómo se utiliza tu información…», «Datos y la privacidad», con una lista desplegable por
//! función. Sólo se desplaza el texto; el pie queda fijo y el texto se desvanece bajo él.

use malus_de_ui::{button, surface};
use std::f64::consts::PI;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, DrawingArea, GestureClick, Label, Orientation,
    Overlay, PolicyType, Revealer, RevealerTransitionType, ScrolledWindow, Stack,
    StackTransitionType,
};
use malus_de_common::i18n::t;


const BODY_HEIGHT: i32 = 400;
const BLUE: (f64, f64, f64) = (0.04, 0.52, 1.0);

/// Párrafos del texto de PollenDrop (página 1 y fila «PollenDrop» de la página 2).
fn link_paragraphs() -> [&'static str; 5] {
    [
        t("settings_general.link_privacy_p1"),
        t("settings_general.link_privacy_p2"),
        t("settings_general.link_privacy_p3"),
        t("settings_general.link_privacy_p4"),
        t("settings_general.link_privacy_p5"),
    ]
}

pub(crate) fn paragraph(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["link-privacy-text"])
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .build()
}

pub(crate) fn title(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["link-privacy-title"])
        .xalign(0.0)
        .wrap(true)
        .build()
}

pub(crate) fn page_box() -> GtkBox {
    GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(24)
        .margin_bottom(28)
        .margin_start(24)
        .margin_end(24)
        .build()
}

fn link_page() -> GtkBox {
    let page = page_box();
    page.append(&title(t("settings_general.link_privacy_title")));
    for p in link_paragraphs() {
        page.append(&paragraph(p));
    }
    page
}

/// Dos personas azules, como el icono de «Datos y la privacidad».
fn draw_people(cr: &gtk4::cairo::Context, w: f64, h: f64) {
    let s = w.min(h) / 64.0;
    cr.scale(s, s);
    let person = |cr: &gtk4::cairo::Context, cx: f64, head_y: f64, r: f64, alpha: f64| {
        cr.set_source_rgba(BLUE.0, BLUE.1, BLUE.2, alpha);
        cr.arc(cx, head_y, r, 0.0, 2.0 * PI);
        let _ = cr.fill();
        let top = head_y + r * 1.45;
        let half = r * 1.85;
        cr.new_sub_path();
        cr.arc(cx, top + half, half, PI, 2.0 * PI);
        cr.line_to(cx + half, top + half + r * 0.6);
        cr.line_to(cx - half, top + half + r * 0.6);
        cr.close_path();
        let _ = cr.fill();
    };
    person(cr, 40.0, 19.0, 8.0, 0.55);
    person(cr, 25.0, 23.0, 9.5, 1.0);
}

pub(crate) fn people_icon() -> DrawingArea {
    let icon = DrawingArea::builder().content_width(56).content_height(56).halign(Align::Start).build();
    icon.set_draw_func(|_, cr, w, h| draw_people(cr, w as f64, h as f64));
    icon
}

/// Chevrón dentro de un círculo; `open` lo gira hacia abajo.
fn draw_chevron(area: &DrawingArea, cr: &gtk4::cairo::Context, w: i32, h: i32, open: bool) {
    let fg = area.color();
    let (w, h) = (w as f64, h as f64);
    let r = w.min(h) / 2.0 - 1.0;
    let (cx, cy) = (w / 2.0, h / 2.0);
    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.55);
    cr.set_line_width(1.2);
    cr.arc(cx, cy, r, 0.0, 2.0 * PI);
    let _ = cr.stroke();
    let a = r * 0.36;
    cr.set_line_width(1.6);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    if open {
        cr.move_to(cx - a, cy - a * 0.5);
        cr.line_to(cx, cy + a * 0.5);
        cr.line_to(cx + a, cy - a * 0.5);
    } else {
        cr.move_to(cx - a * 0.5, cy - a);
        cr.line_to(cx + a * 0.5, cy);
        cr.line_to(cx - a * 0.5, cy + a);
    }
    let _ = cr.stroke();
}

/// Fila desplegable: título en negrita con el chevrón; al pulsarla muestra `body` debajo.
fn accordion_row(heading: &str, body: &[&str]) -> GtkBox {
    let row = GtkBox::builder().orientation(Orientation::Vertical).build();
    let head = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["link-privacy-row"])
        .build();
    head.set_cursor_from_name(Some("pointer"));
    head.append(
        &Label::builder()
            .label(heading)
            .css_classes(["link-privacy-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build(),
    );
    let chevron = DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .valign(Align::Center)
        .build();
    head.append(&chevron);

    let texts = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_bottom(12)
        .build();
    for p in body {
        texts.append(&paragraph(p));
    }
    let revealer = Revealer::builder()
        .transition_type(RevealerTransitionType::SlideDown)
        .transition_duration(180)
        .child(&texts)
        .build();
    {
        let rev = revealer.clone();
        chevron.set_draw_func(move |a, cr, w, h| draw_chevron(a, cr, w, h, rev.reveals_child()));
    }
    let click = GestureClick::new();
    {
        let (rev, chev) = (revealer.clone(), chevron.clone());
        click.connect_released(move |_, _, _, _| {
            rev.set_reveal_child(!rev.reveals_child());
            chev.queue_draw();
        });
    }
    head.add_controller(click);
    row.append(&head);
    row.append(&revealer);
    row
}

fn data_page() -> GtkBox {
    let page = page_box();
    page.append(&people_icon());
    page.append(&title(t("settings_general.data_privacy_title")));
    page.append(&paragraph(t("settings_general.data_privacy_intro1")));
    page.append(&paragraph(t("settings_general.data_privacy_intro2")));

    let list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(6)
        .build();
    let link = link_paragraphs();
    let rows: [(&str, Vec<&str>); 5] = [
        (t("settings_general.airdrop_section"), link[1..].to_vec()),
        (
            t("settings_general.data_privacy_graft_title"),
            vec![
                t("settings_general.data_privacy_graft_p1"),
                t("settings_general.data_privacy_graft_p2"),
            ],
        ),
        (
            t("settings_general.data_privacy_phone_title"),
            vec![
                t("settings_general.data_privacy_phone_p1"),
                t("settings_general.data_privacy_phone_p2"),
            ],
        ),
        (
            t("settings_general.data_privacy_crash_title"),
            vec![t("settings_general.data_privacy_crash_body")],
        ),
        (
            t("settings_general.data_privacy_updates_title"),
            vec![t("settings_general.data_privacy_updates_body")],
        ),
    ];
    for (heading, body) in rows {
        list.append(&GtkBox::builder().css_classes(["link-privacy-sep"]).build());
        list.append(&accordion_row(heading, &body));
    }
    list.append(&GtkBox::builder().css_classes(["link-privacy-sep"]).build());
    page.append(&list);
    page
}

/// Hoja con un texto largo: solo se desplaza el texto, que se desvanece bajo el pie. `left` va en el pie, a
/// la izquierda de «OK».
pub(crate) fn text_sheet(parent: &ApplicationWindow, title: &str, content: &impl IsA<gtk4::Widget>, left: Option<&Overlay>) -> ScrolledWindow {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(title)
        .default_width(540)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_height(BODY_HEIGHT)
        .max_content_height(BODY_HEIGHT)
        .child(content)
        .build();
    let body = Overlay::builder().child(&scroll).build();
    let fade = GtkBox::builder()
        .css_classes(["link-privacy-fade"])
        .valign(Align::End)
        .height_request(36)
        .can_target(false)
        .build();
    body.add_overlay(&fade);

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(4)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    if let Some(left) = left {
        left.set_halign(Align::Start);
        footer.append(left);
    }
    let (ok_wrap, ok_btn) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
    ok_wrap.set_width_request(88);
    footer.append(&GtkBox::builder().hexpand(true).build());
    footer.append(&ok_wrap);
    let d = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d));

    let content = GtkBox::builder().orientation(Orientation::Vertical).build();
    content.append(&body);
    content.append(&footer);
    dialog.set_child(Some(&content));
    crate::present_attached_modal(&dialog, parent);
    scroll
}

/// «Datos y la privacidad», sola.
pub(crate) fn show_data_privacy(parent: &ApplicationWindow) {
    text_sheet(parent, t("settings_general.data_privacy_title"), &data_page(), None);
}

pub(crate) fn show_link_privacy(parent: &ApplicationWindow) {
    let stack = Stack::builder()
        .transition_type(StackTransitionType::Crossfade)
        .transition_duration(160)
        .vhomogeneous(false)
        .build();
    stack.add_named(&link_page(), Some("link"));
    stack.add_named(&data_page(), Some("data"));
    let (more_wrap, more_btn) = button::pill(t("settings_general.link_privacy_more"), surface::Pill::Soft);
    let scroll = text_sheet(parent, t("settings_general.link_privacy_title"), &stack, Some(&more_wrap));
    more_btn.connect_clicked(move |btn| {
        let to_data = stack.visible_child_name().as_deref() != Some("data");
        stack.set_visible_child_name(if to_data { "data" } else { "link" });
        btn.set_label(if to_data { t("common.back") } else { t("settings_general.link_privacy_more") });
        scroll.vadjustment().set_value(0.0);
    });
}
