//! Galería de `malus-de-ui` (ADR 0022): cada componente en todos sus estados, en claro y
//! oscuro, para revisarlos de un vistazo: valores comunes y controles.
//!
//! `malus-de-ui-gallery --screenshot <carpeta>` guarda la galería entera en `claro.png` y
//! `oscuro.png` dentro de `<carpeta>` y sale: sirve para comparar antes y después de migrar.

use gtk4::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use gtk4::{glib, Align, Application, ApplicationWindow, DrawingArea, Label, Orientation};
use malus_de_ui::modal::Scrim;
use malus_de_ui::shape::{self, Arrow, Side};
use malus_de_ui::{button, field, list, popover};
use malus_de_ui::tokens::{self, alpha, color, radius, text, Rgba};

const APP_ID: &str = "dev.malus.UiGallery";

fn main() -> glib::ExitCode {
    let mut args: Vec<String> = std::env::args().collect();
    let shots = match args.iter().position(|a| a == "--screenshot") {
        Some(i) if i + 1 < args.len() => {
            let dir = PathBuf::from(args.remove(i + 1));
            args.remove(i);
            Some(dir)
        }
        Some(_) => {
            eprintln!("uso: malus-de-ui-gallery [--screenshot <carpeta>]");
            return glib::ExitCode::FAILURE;
        }
        None => None,
    };
    // En modo captura, sin id: que no se junte con una galería ya abierta.
    let mut builder = Application::builder();
    if shots.is_none() {
        builder = builder.application_id(APP_ID);
    }
    let app = builder.build();
    // Como las apps de Malus: libadwaita define los colores del tema (`window_fg_color`…) que
    // usan las hojas del crate.
    app.connect_startup(|_| {
        if let Err(err) = libadwaita::init() {
            eprintln!("No se pudo iniciar libadwaita: {err}");
        }
    });
    app.connect_activate(move |app| {
        let (window, page) = build(app);
        if let Some(dir) = shots.clone() {
            screenshots(window, page, dir);
        }
    });
    app.run_with_args(&args)
}

/// Pone la galería en claro o en oscuro, con libadwaita como las apps de Malus.
fn set_dark(dark: bool) {
    let scheme = if dark { libadwaita::ColorScheme::ForceDark } else { libadwaita::ColorScheme::ForceLight };
    libadwaita::StyleManager::default().set_color_scheme(scheme);
}

/// Si la galería está en oscuro.
fn is_dark() -> bool {
    libadwaita::StyleManager::default().is_dark()
}

/// Captura `page` entera (también lo que queda fuera del desplazamiento) en claro y en oscuro,
/// con el fondo de la ventana, y cierra la galería.
fn screenshots(window: ApplicationWindow, page: gtk4::Box, dir: PathBuf) {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("no se pudo crear {}: {e}", dir.display());
        window.close();
        return;
    }
    let modes = Rc::new(RefCell::new(vec![(false, "claro.png"), (true, "oscuro.png")]));
    // Tiempo para que el cambio de tema y los `DrawingArea` se asienten antes de cada captura.
    fn next(window: ApplicationWindow, page: gtk4::Box, dir: PathBuf, modes: Rc<RefCell<Vec<(bool, &'static str)>>>) {
        let Some((dark, name)) = modes.borrow_mut().first().copied() else {
            window.close();
            return;
        };
        modes.borrow_mut().remove(0);
        set_dark(dark);
        glib::timeout_add_local_once(Duration::from_millis(600), move || {
            let path = dir.join(name);
            match capture(&page, &path) {
                Ok(()) => println!("{}", path.display()),
                Err(e) => eprintln!("{}: {e}", path.display()),
            }
            next(window, page, dir, modes);
        });
    }
    next(window, page, dir, modes);
}

fn capture(widget: &gtk4::Box, path: &std::path::Path) -> Result<(), String> {
    let (w, h) = (widget.width(), widget.height());
    if w <= 0 || h <= 0 {
        return Err("la galería no tiene tamaño todavía".into());
    }
    let renderer = widget.native().and_then(|n| n.renderer()).ok_or("sin renderizador")?;
    let snapshot = gtk4::Snapshot::new();
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
    gtk4::WidgetPaintable::new(Some(widget)).snapshot(&snapshot, w as f64, h as f64);
    let node = snapshot.to_node().ok_or("captura vacía")?;
    renderer.render_texture(node, Some(&bounds)).save_to_png(path).map_err(|e| e.to_string())
}

fn build(app: &Application) -> (ApplicationWindow, gtk4::Box) {
    let page = gtk4::Box::new(Orientation::Vertical, 22);
    // La página pinta un fondo opaco para que las capturas lo lleven (el `window_bg_color` de
    // Malus es transparente: el cristal lo pone el compositor).
    page.add_css_class("gallery-page");
    let provider = gtk4::CssProvider::new();
    provider.load_from_string("box.gallery-page { background-color: @theme_bg_color; }");
    gtk4::style_context_add_provider_for_display(&page.display(), &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER + 20);
    page.set_margin_top(28);
    page.set_margin_bottom(28);
    page.set_margin_start(28);
    page.set_margin_end(28);

    // Conmutador de modo claro u oscuro.
    let dark = malus_de_ui::switch::MacSwitch::new(is_dark());
    dark.connect_state_set(|_, on| {
        set_dark(on);
        glib::Propagation::Proceed
    });
    let mode = gtk4::Box::new(Orientation::Horizontal, 10);
    mode.set_halign(Align::End);
    mode.append(&Label::new(Some("Modo oscuro")));
    mode.append(dark.widget());
    page.append(&mode);

    let scrim = Scrim::new();
    let toast = malus_de_ui::toast::Toast::new();
    page.append(&section("Controles", controls(&scrim, &toast)));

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
    let overlay = gtk4::Overlay::builder().child(&scroller).build();
    overlay.add_overlay(toast.widget());
    overlay.add_overlay(scrim.widget());
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Malus UI")
        .default_width(820)
        .default_height(860)
        .child(&overlay)
        .build();
    window.present();
    (window, page)
}

fn row(children: &[&gtk4::Widget]) -> gtk4::Box {
    let b = gtk4::Box::new(Orientation::Horizontal, 10);
    for c in children {
        b.append(*c);
    }
    b
}

fn controls(scrim: &Scrim, toast: &malus_de_ui::toast::Toast) -> gtk4::Box {
    let col = gtk4::Box::new(Orientation::Vertical, 16);

    // Botones: suave, de icono y de menú con filas.
    let soft = button::soft("Listo");
    let disabled = button::soft("Desactivado");
    disabled.set_sensitive(false);
    let copy = button::icon("edit-copy-symbolic", "Copiar");
    let reveal = button::icon("view-reveal-symbolic", "Mostrar");
    reveal.connect_clicked(|b| {
        if let Some(img) = button::content(b).and_downcast::<gtk4::Image>() {
            let shown = img.icon_name().is_some_and(|n| n == "view-conceal-symbolic");
            img.set_icon_name(Some(if shown { "view-reveal-symbolic" } else { "view-conceal-symbolic" }));
        }
    });
    // Menú con columna de ✓ (como el «⋯» de una red en Wi-Fi) y separadores.
    let menu_box = gtk4::Box::new(Orientation::Vertical, 0);
    menu_box.append(&button::check_row("Conexión automática", true));
    menu_box.append(&malus_de_ui::bubble::separator());
    for text in ["Copiar contraseña", "Configuración de la red…"] {
        menu_box.append(&button::check_row(text, false));
    }
    menu_box.append(&malus_de_ui::bubble::separator());
    menu_box.append(&button::check_row("Olvidar esta red…", false));
    let pop = gtk4::Popover::builder().child(&menu_box).build();
    popover::style(&pop);
    let menu = gtk4::MenuButton::builder().icon_name("view-sort-descending-symbolic").popover(&pop).build();
    button::style_menu_button(&menu, button::Look::Icon, 6, 5);
    // Globo con pico (compartir) y su contenido de ejemplo.
    let bubble = malus_de_ui::bubble::Bubble::with_arrow();
    bubble.set_width(220);
    bubble.body.append(&malus_de_ui::bubble::heading("Compartir"));
    for text in ["Correo", "Código QR", "Copiar"] {
        bubble.body.append(&button::menu_row(text));
    }
    let share = gtk4::MenuButton::builder().icon_name("send-to-symbolic").tooltip_text("Compartir").popover(&bubble.popover).build();
    button::style_menu_button(&share, button::Look::Icon, 6, 5);
    let modal = button::soft("Abrir modal");
    {
        let scrim = scrim.clone();
        modal.connect_clicked(move |b| open_modal(b, &scrim));
    }
    let notice = button::soft("Mostrar aviso");
    {
        let toast = toast.clone();
        notice.connect_clicked(move |_| toast.show("Copiado"));
    }
    col.append(&row(&[soft.upcast_ref(), disabled.upcast_ref(), copy.upcast_ref(), reveal.upcast_ref(), menu.upcast_ref(), share.upcast_ref(), modal.upcast_ref(), notice.upcast_ref()]));

    // Interruptores y cápsula de cristal.
    let on = malus_de_ui::switch::MacSwitch::new(true);
    let off = malus_de_ui::switch::MacSwitch::new(false);
    let locked = malus_de_ui::switch::MacSwitch::builder().active(true).sensitive(false).build();
    let pill = malus_de_ui::glass::GlassPill::new_box();
    for (icon, tip) in [("go-previous-symbolic", "Atrás"), ("go-next-symbolic", "Adelante")] {
        pill.append(&gtk4::Button::builder().icon_name(icon).tooltip_text(tip).has_frame(false).build());
    }
    pill.set_valign(Align::Center);
    col.append(&row(&[on.widget().upcast_ref(), off.widget().upcast_ref(), locked.widget().upcast_ref(), pill.upcast_ref()]));

    // Semáforos: completo, solo cerrar, y cerrar con puntos apagados.
    use malus_de_ui::lights::{traffic_lights, Lights};
    col.append(&row(&[
        traffic_lights(Lights::Full).upcast_ref(),
        traffic_lights(Lights::CloseOnly).upcast_ref(),
        traffic_lights(Lights::CloseWithDimmed).upcast_ref(),
    ]));

    // Lo de Ajustes: insignias, cápsulas (gris, de acento, destructiva, desactivada y con menú) y controles
    // redondos (ayuda, «⋯» y recargar).
    use malus_de_ui::badge;
    use malus_de_ui::surface::{self, Pill, Round};
    let wifi = badge::blue(26, "network-wireless-symbolic", 15, 7.5);
    let vpn = badge::badge(26, "network-vpn-symbolic", 15, 7.5, color::GREEN, color::GREEN.scaled(0.9));
    let (advanced, _) = button::pill("Avanzado…", Pill::Soft);
    let (connect, _) = button::pill("Conectar", Pill::Accent);
    let (delete, _) = button::pill("Eliminar", Pill::Destructive);
    let tag_dots = gtk4::Box::new(Orientation::Horizontal, 6);
    for id in ["red", "orange", "yellow", "green", "blue", "purple", "gray", "sin-color"] {
        tag_dots.append(&button::dot(malus_de_ui::tokens::color::tag(id), 16, Some(id)));
    }
    let (off_pill, off_btn) = button::pill("Desactivado", Pill::Accent);
    off_btn.set_sensitive(false);
    let more_menu = gtk4::MenuButton::builder().icon_name("view-more-symbolic").has_frame(false).height_request(22).build();
    let more = surface::pill(&more_menu, Pill::Soft);
    // Sin popover, GTK desactiva un MenuButton: cada uno lleva el suyo.
    let menu_of = |rows: &[&str]| {
        let b = malus_de_ui::bubble::Bubble::menu();
        for r in rows {
            b.body.append(&button::menu_row(r));
        }
        b.popover
    };
    let (help, help_btn) = button::help("Ayuda");
    let help_bubble = malus_de_ui::bubble::Bubble::menu();
    help_bubble.body.append(&Label::builder().label("Texto de ayuda del panel.").margin_top(8).margin_bottom(8).margin_start(12).margin_end(12).build());
    help_btn.set_popover(Some(&help_bubble.popover));
    let (more_pill, more_pill_btn) = button::menu_pill("view-more-symbolic", "Acciones");
    more_pill_btn.set_popover(Some(&menu_of(&["Desactivar servicio", "Cambiar nombre…"])));
    let (add_pill, add_pill_btn) = button::menu_pill("list-add-symbolic", "Añadir");
    add_pill_btn.set_popover(Some(&menu_of(&["Añadir configuración VPN…"])));
    more_menu.set_popover(Some(&menu_of(&["Opción"])));
    let dots = surface::round(&gtk4::Button::builder().icon_name("view-more-horizontal-symbolic").has_frame(false).build(), 22, Round::Outline);
    let reload = surface::round(&gtk4::Button::builder().icon_name("view-refresh-symbolic").has_frame(false).build(), 26, Round::Subtle);
    col.append(&row(&[
        wifi.upcast_ref(),
        vpn.upcast_ref(),
        advanced.upcast_ref(),
        connect.upcast_ref(),
        delete.upcast_ref(),
        tag_dots.upcast_ref(),
        off_pill.upcast_ref(),
        more.upcast_ref(),
        help.upcast_ref(),
        more_pill.upcast_ref(),
        add_pill.upcast_ref(),
        dots.upcast_ref(),
        reload.upcast_ref(),
    ]));

    // Filas de la barra lateral (las de Ajustes): normal, elegida y desactivada. El fondo
    // squircle aparece también con el ratón encima.
    let nav = gtk4::Box::new(Orientation::Vertical, 0);
    nav.set_width_request(malus_de_ui::sidebar_window::SIDEBAR_WIDTH);
    nav.set_halign(Align::Start);
    use malus_de_ui::sidebar_window::nav_button;
    let nav_wifi = nav_button("network-wireless-symbolic", "Wi-Fi");
    let nav_bt = nav_button("bluetooth-symbolic", "Bluetooth");
    nav_bt.add_css_class("sidebar-btn-active");
    let nav_off = nav_button("network-vpn-symbolic", "VPN");
    nav_off.set_sensitive(false);
    for b in [&nav_wifi, &nav_bt, &nav_off] {
        nav.append(b);
    }
    col.append(&nav);

    // Tarjeta de sección de Ajustes (con «Teñir el panel de contenido», se tiñe de acento).
    let card_body = gtk4::Box::new(Orientation::Horizontal, 12);
    card_body.set_margin_start(12);
    card_body.set_margin_end(12);
    card_body.set_margin_top(10);
    card_body.set_margin_bottom(10);
    card_body.append(&badge::blue(26, "network-wireless-symbolic", 15, 7.5));
    card_body.append(&Label::builder().label("Wi-Fi").xalign(0.0).hexpand(true).valign(Align::Center).build());
    card_body.append(malus_de_ui::switch::MacSwitch::new(true).widget());
    let card = surface::section_card(&card_body, 19.0);
    col.append(&card);

    // Selectores: normal, con separador, opción oculta y acción al final, con un punto delante
    // del valor, y desactivado.
    use malus_de_ui::select::{Select, SelectAction};
    let plain = Select::new(&["Automático", "Claro", "Oscuro"], 0);
    let rich = Select::new(&["Usar DHCP", "Manualmente", "Desactivado", "Personalizado"], 3)
        .with_separator_before(2)
        .with_hidden(3);
    rich.set_actions(vec![SelectAction { label: "Agregar configuración…".into(), enabled: true, on_activate: Rc::new(|| {}) }]);
    let dotted = Select::new(&["Permitir", "Bloquear"], 0);
    let dot = Label::builder().label("●").valign(Align::Center).build();
    dot.add_css_class("success");
    dotted.prepend(&dot);
    {
        let dot = dot.clone();
        dotted.connect_changed(move |i| {
            dot.set_css_classes(&[if i == 0 { "success" } else { "error" }]);
        });
    }
    let off_select = Select::new(&["Desactivado"], 0);
    off_select.set_sensitive(false);
    col.append(&row(&[plain.widget().upcast_ref(), rich.widget().upcast_ref(), dotted.widget().upcast_ref(), off_select.widget().upcast_ref()]));

    // Rangos: normal, con marcas y por pasos (la recarga de la batería), con iconos a los lados
    // (tamaño de los iconos del escritorio) y desactivado.
    use malus_de_ui::range;
    let ranges = gtk4::Box::new(Orientation::Horizontal, 24);
    ranges.set_homogeneous(true);
    let plain_range = range::new(0.0, 100.0, 1.0);
    plain_range.set_value(40.0);
    let stepped = range::new(80.0, 100.0, 5.0);
    let stops = [80.0, 85.0, 90.0, 95.0, 100.0];
    let labels: Vec<String> = stops.iter().map(|v| format!("{v} %")).collect();
    let marks: Vec<(f64, Option<&str>)> = stops.iter().zip(&labels).map(|(v, l)| (*v, Some(l.as_str()))).collect();
    range::add_marks(&stepped, &marks);
    range::snap_to(&stepped, &stops);
    stepped.set_value(90.0);
    let sized = range::new(32.0, 96.0, 4.0);
    sized.set_value(64.0);
    let icons = range::with_icons(&sized, "folder-symbolic", "folder-symbolic");
    let locked_range = range::new(0.0, 100.0, 1.0);
    locked_range.set_value(70.0);
    locked_range.set_sensitive(false);
    for w in [plain_range.upcast_ref::<gtk4::Widget>(), stepped.upcast_ref(), icons.upcast_ref(), locked_range.upcast_ref()] {
        w.set_valign(Align::Center);
        ranges.append(w);
    }
    col.append(&ranges);

    // Campos.
    let entry = gtk4::Entry::builder().placeholder_text("Campo").width_chars(18).build();
    let search = gtk4::SearchEntry::builder().placeholder_text("Buscar").width_chars(18).build();
    // Campo de cristal (el buscador de Branches); el relleno del texto lo pone cada app.
    let glass_search = gtk4::SearchEntry::builder().placeholder_text("Buscar en Branches").width_chars(18).build();
    glass_search.set_margin_start(8);
    let glass = malus_de_ui::glass::input_shell(&glass_search, 30, None);
    col.append(&row(&[field::wrap(&entry, Some(radius::FIELD)).upcast_ref(), field::wrap(&search, None).upcast_ref(), glass.upcast_ref()]));

    // Lista con selección y lista agrupada.
    let lists = gtk4::Box::new(Orientation::Horizontal, 20);
    lists.set_homogeneous(true);
    let selection = gtk4::ListBox::builder().selection_mode(gtk4::SelectionMode::Single).build();
    list::style(&selection);
    for (name, user) in [("github.com", "cristian"), ("correo.example", "yo@example"), ("banco.example", "cuenta")] {
        let content = gtk4::Box::new(Orientation::Vertical, 2);
        content.set_margin_start(10);
        content.set_margin_end(10);
        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.append(&Label::builder().label(name).xalign(0.0).build());
        content.append(&Label::builder().label(user).xalign(0.0).css_classes(["dim-label"]).build());
        list::append(&selection, &content);
    }
    lists.append(&selection);
    let grouped = list::Grouped::new(radius::CARD, true, 12);
    for (label, value) in [("Nombre", "LaCebolla"), ("Contraseña", "••••••••••"), ("Tipo", "WPA2 personal")] {
        let r = gtk4::Box::new(Orientation::Horizontal, 16);
        r.set_margin_start(14);
        r.set_margin_end(14);
        r.set_margin_top(9);
        r.set_margin_bottom(9);
        r.append(&Label::builder().label(label).xalign(0.0).hexpand(true).build());
        let v = Label::builder().label(value).css_classes(["dim-label"]).build();
        r.append(&list::copy_on_click(&v, "Copiado", || {}));
        grouped.append(&r);
    }
    grouped.root.set_valign(Align::Start);
    lists.append(&grouped.root);
    col.append(&lists);

    // Tarjeta de sección de Ajustes con filas «título … control», «clave … valor», una fila
    // sangrada y una oculta (su separador se oculta con ella).
    let auto = list::row("Conectarse automáticamente", None, malus_de_ui::switch::MacSwitch::new(true).widget());
    let limited = list::row(
        "Modo de datos reducidos",
        Some("Ayuda a reducir el uso de datos en redes de pago."),
        malus_de_ui::switch::MacSwitch::new(false).widget(),
    );
    let (ip, _) = list::value_row("Dirección IP", "192.168.1.34");
    let (router, _) = list::value_row("Router", "192.168.1.1");
    list::indent(&router);
    let (mask, _) = list::value_row("Máscara de subred", "255.255.255.0");
    list::indent(&mask);
    let (hidden, _) = list::value_row("Oculta", "no se ve");
    hidden.set_visible(false);
    col.append(&list::section(19.0, &[auto, limited, ip, router, mask, hidden]));
    col
}

/// Modal de ejemplo: el velo oscurece la galería mientras está abierto. Sin radio propio: lo
/// pone el compositor, el de la ventana padre.
fn open_modal(from: &gtk4::Button, scrim: &Scrim) {
    let parent = from.root().and_downcast::<gtk4::Window>();
    let body = gtk4::Box::new(Orientation::Vertical, 18);
    body.set_margin_top(28);
    body.set_margin_bottom(20);
    body.set_margin_start(28);
    body.set_margin_end(28);
    body.append(&Label::builder().label("Modal con velo · Esc cierra, Intro pulsa Listo").css_classes(["title-3"]).build());
    let done = button::soft("Listo");
    done.set_halign(Align::End);
    body.append(&done);
    let dialog = gtk4::Window::builder().modal(true).resizable(false).child(&body).build();
    dialog.set_transient_for(parent.as_ref());
    {
        let d = dialog.downgrade();
        done.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }
    // Esc cierra; Intro pulsa «Listo».
    malus_de_ui::modal::keys(&dialog, Some(&done));
    scrim.present(&dialog);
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
        ("Panel", radius::PANEL),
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
    // El pico apunta al botón: «pico arriba» es un globo que se abre debajo de su botón.
    for (name, side) in [
        ("Pico arriba", Side::Top),
        ("Pico abajo", Side::Bottom),
        ("Pico a la izquierda", Side::Left),
        ("Pico a la derecha", Side::Right),
    ] {
        f.insert(
            &swatch(name, 150, 110, move |cr, w, h, fg| {
                // Margen para el pico y la sombra.
                let (x, y, bw, bh) = (20.0, 20.0, w - 40.0, h - 40.0);
                let along = match side {
                    Side::Top | Side::Bottom => bw / 2.0,
                    Side::Left | Side::Right => bh / 2.0,
                };
                let arrow = Arrow::standard(side, along);
                shape::soft_bubble_shadow(cr, x, y, bw, bh, radius::POPOVER, arrow, 8.0);
                shape::bubble(cr, x, y, bw, bh, radius::POPOVER, arrow);
                let dark = fg.r > 0.5;
                shape::fill(cr, if dark { Rgba::hex(0x2c2c2e) } else { Rgba::hex(0xffffff) });
            }),
            -1,
        );
    }
    f
}
