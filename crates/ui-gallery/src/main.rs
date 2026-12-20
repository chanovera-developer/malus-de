//! Galería de `malus-de-ui` (ADR 0022): cada componente en todos sus estados, en claro y
//! oscuro, para revisarlos de un vistazo. Fase 0: la página de valores comunes.

use gtk4::prelude::*;
use gtk4::{glib, Align, Application, ApplicationWindow, DrawingArea, Label, Orientation};
use malus_de_ui::shape::{self, Arrow, Side};
use malus_de_ui::tokens::{self, alpha, color, radius, text, Rgba};

const APP_ID: &str = "dev.malus.UiGallery";

fn main() -> glib::ExitCode {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build);
    app.run()
}

fn build(app: &Application) {
    let page = gtk4::Box::new(Orientation::Vertical, 22);
    page.set_margin_top(28);
    page.set_margin_bottom(28);
    page.set_margin_start(28);
    page.set_margin_end(28);

    let title = Label::new(Some("Valores comunes"));
    title.set_halign(Align::Start);
    title.set_markup(&format!("<span size='{}pt' weight='bold'>Valores comunes</span>", text::TITLE_LARGE * 0.75));
    page.append(&title);

    page.append(&section("Radios squircle (n = 4.2)", radius_swatches()));
    page.append(&section("Texto", text_scale()));
    page.append(&section("Opacidades sobre el primer plano", alpha_swatches()));
    page.append(&section("Colores", color_swatches()));
    page.append(&section("Globos", bubbles()));

    let scroller = gtk4::ScrolledWindow::builder().child(&page).hscrollbar_policy(gtk4::PolicyType::Never).build();
    ApplicationWindow::builder()
        .application(app)
        .title("Malus UI")
        .default_width(820)
        .default_height(760)
        .child(&scroller)
        .build()
        .present();
}

fn section(name: &str, content: impl IsA<gtk4::Widget>) -> gtk4::Box {
    let b = gtk4::Box::new(Orientation::Vertical, 10);
    let label = Label::new(None);
    label.set_markup(&format!("<span size='{}pt' weight='600'>{}</span>", text::TITLE_SMALL * 0.75, glib::markup_escape_text(name)));
    label.set_halign(Align::Start);
    b.append(&label);
    b.append(&content);
    b
}

/// Muestra con su rótulo debajo.
fn swatch(caption: &str, w: i32, h: i32, draw: impl Fn(&gtk4::cairo::Context, f64, f64, Rgba) + 'static) -> gtk4::Box {
    let b = gtk4::Box::new(Orientation::Vertical, 6);
    let area = DrawingArea::new();
    area.set_content_width(w);
    area.set_content_height(h);
    area.set_draw_func(move |area, cr, w, h| draw(cr, w as f64, h as f64, foreground(area)));
    b.append(&area);
    let label = Label::new(Some(caption));
    label.add_css_class("dim-label");
    label.add_css_class("caption");
    b.append(&label);
    b
}

/// Color del texto del widget: claro u oscuro según el tema.
#[allow(deprecated)]
fn foreground(widget: &impl IsA<gtk4::Widget>) -> Rgba {
    let c = widget.style_context().color();
    Rgba::new(c.red() as f64, c.green() as f64, c.blue() as f64, 1.0)
}

fn flow() -> gtk4::FlowBox {
    let f = gtk4::FlowBox::new();
    f.set_selection_mode(gtk4::SelectionMode::None);
    f.set_column_spacing(14);
    f.set_row_spacing(14);
    f.set_max_children_per_line(8);
    f.set_homogeneous(false);
    f
}

fn radius_swatches() -> gtk4::FlowBox {
    let f = flow();
    let window = tokens::window_radius();
    let items = [
        ("Campo", radius::FIELD),
        ("Botón", radius::BUTTON),
        ("Fila", radius::ROW),
        ("Tarjeta", radius::CARD),
        ("Menú", radius::POPOVER),
        ("Mosaico", radius::TILE),
        ("Ventana", window),
    ];
    for (name, r) in items {
        f.insert(
            &swatch(&format!("{name} · {r:.0}"), 88, 88, move |cr, w, h, fg| {
                shape::squircle(cr, 1.0, 1.0, w - 2.0, h - 2.0, r);
                shape::fill(cr, fg.with_alpha(alpha::CARD * 2.0));
                shape::hairline(cr, 1.0, 1.0, w - 2.0, h - 2.0, r, fg.with_alpha(alpha::SURFACE_BORDER));
            }),
            -1,
        );
    }
    f
}

fn text_scale() -> gtk4::Box {
    let b = gtk4::Box::new(Orientation::Vertical, 6);
    for (name, px) in [
        ("Título grande", text::TITLE_LARGE),
        ("Título", text::TITLE),
        ("Título de modal", text::TITLE_SMALL),
        ("Cuerpo", text::BODY),
        ("Secundario", text::SECONDARY),
        ("Diminuto", text::CAPTION),
    ] {
        let l = Label::new(None);
        // Pango mide en puntos: 1 px = 0.75 pt a 96 ppp.
        l.set_markup(&format!("<span size='{}pt'>{name} · {px:.0} px</span>", px * 0.75));
        l.set_halign(Align::Start);
        b.append(&l);
    }
    b
}

fn alpha_swatches() -> gtk4::FlowBox {
    let f = flow();
    let items = [
        ("Tarjeta", alpha::CARD),
        ("Filo tarjeta", alpha::CARD_BORDER),
        ("Suave", alpha::SOFT),
        ("Suave encima", alpha::SOFT_HOVER),
        ("Suave pulsado", alpha::SOFT_PRESSED),
        ("Icono encima", alpha::ICON_HOVER),
        ("Icono pulsado", alpha::ICON_PRESSED),
        ("Fila encima", alpha::ROW_HOVER),
        ("Fila elegida", alpha::ROW_SELECTED),
        ("Separador", alpha::SEPARATOR),
        ("Filo superficie", alpha::SURFACE_BORDER),
    ];
    for (name, a) in items {
        f.insert(
            &swatch(&format!("{name} · {a}"), 96, 40, move |cr, w, h, fg| {
                shape::squircle(cr, 0.0, 0.0, w, h, radius::BUTTON);
                shape::fill(cr, fg.with_alpha(a));
            }),
            -1,
        );
    }
    f.insert(
        &swatch(&format!("Velo · {}", alpha::SCRIM), 96, 40, |cr, w, h, _| {
            shape::squircle(cr, 0.0, 0.0, w, h, radius::BUTTON);
            shape::fill(cr, Rgba::new(0.0, 0.0, 0.0, alpha::SCRIM));
        }),
        -1,
    );
    f
}

fn color_swatches() -> gtk4::FlowBox {
    let f = flow();
    let items = [
        ("Acento", tokens::accent()),
        ("Rojo", color::RED),
        ("Naranja", color::ORANGE),
        ("Amarillo", color::YELLOW),
        ("Verde", color::GREEN),
        ("Turquesa", color::TEAL),
        ("Azul", color::BLUE),
        ("Tinta", color::INK),
    ];
    for (name, c) in items {
        f.insert(
            &swatch(name, 64, 64, move |cr, w, h, _| {
                shape::squircle(cr, 0.0, 0.0, w, h, radius::CARD);
                shape::fill(cr, c);
            }),
            -1,
        );
    }
    f
}

fn bubbles() -> gtk4::FlowBox {
    let f = flow();
    for (name, side) in [("Arriba", Side::Top), ("Abajo", Side::Bottom), ("Izquierda", Side::Left), ("Derecha", Side::Right)] {
        f.insert(
            &swatch(name, 150, 110, move |cr, w, h, fg| {
                // Margen para el pico y la sombra.
                let (x, y, bw, bh) = (18.0, 18.0, w - 36.0, h - 36.0);
                let along = match side {
                    Side::Top | Side::Bottom => bw / 2.0,
                    Side::Left | Side::Right => bh / 2.0,
                };
                shape::soft_shadow(cr, x, y, bw, bh, radius::POPOVER, 8.0);
                shape::bubble(cr, x, y, bw, bh, radius::POPOVER, Arrow { side, offset: along, base: 22.0, height: 9.0 });
                let dark = fg.r > 0.5;
                shape::fill(cr, if dark { Rgba::hex(0x2c2c2e) } else { Rgba::hex(0xffffff) });
            }),
            -1,
        );
    }
    f
}
