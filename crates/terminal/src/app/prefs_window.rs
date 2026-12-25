//! Ventana de Configuración de Terminal (`⌘,`) construida con `malus-de-ui` (ADR 0022).

use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, Box as GtkBox, Button, Entry, Label, Orientation, Scale, ScrolledWindow,
    Window, WindowHandle,
};
use malus_de_ui::button::{self, Look};
use malus_de_ui::field;
use malus_de_ui::lights::{self, Lights};
use malus_de_ui::select::Select;
use malus_de_ui::surface;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::tokens;
use std::cell::RefCell;
use std::rc::Rc;
use terminal_core::profile::{
    builtin_palettes, CursorStyle, Rgb, TabTitleMode, TerminalConfig, ThemeMode,
};

fn make_row(title: &str, subtitle: Option<&str>, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .margin_start(14)
        .margin_end(14)
        .margin_top(10)
        .margin_bottom(10)
        .build();
    let left = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    let t = Label::builder()
        .label(title)
        .halign(Align::Start)
        .css_classes(["malus-terminal-prefs-row-title"])
        .build();
    left.append(&t);
    if let Some(sub) = subtitle {
        let s = Label::builder()
            .label(sub)
            .halign(Align::Start)
            .wrap(true)
            .css_classes(["malus-terminal-prefs-row-sub"])
            .build();
        left.append(&s);
    }
    row.append(&left);
    row.append(control);
    row
}

fn section_label(text: &str) -> Label {
    Label::builder()
        .label(text)
        .halign(Align::Start)
        .css_classes(["malus-terminal-prefs-section"])
        .build()
}

pub fn open_preferences_window(
    parent: &impl IsA<Window>,
    config: Rc<RefCell<TerminalConfig>>,
    on_changed: Rc<dyn Fn()>,
) -> Window {
    let win = Window::builder()
        .transient_for(parent)
        .title("Configuración de Terminal")
        .default_width(540)
        .default_height(640)
        .decorated(false)
        .resizable(true)
        .css_classes(["malus-terminal-prefs"])
        .build();

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    // Cabecera arrastrable con semáforo de ventana auxiliar (puntos apagados)
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["malus-terminal-prefs-header"])
        .build();
    header.append(&lights::traffic_lights(Lights::CloseWithDimmed));
    let title = Label::builder()
        .label("Configuración de Terminal")
        .hexpand(true)
        .halign(Align::Center)
        .css_classes(["malus-terminal-prefs-title"])
        .build();
    header.append(&title);
    let spacer = GtkBox::builder().width_request(54).build();
    header.append(&spacer);
    let handle = WindowHandle::builder().child(&header).build();
    root.append(&handle);

    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_start(18)
        .margin_end(18)
        .margin_top(6)
        .margin_bottom(20)
        .build();

    // --- 1. Apariencia y Perfiles de Color ---
    body.append(&section_label("APARIENCIA Y COLOR"));
    let app_card_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    // Selector emergente estilo macOS (`malus_de_ui::select::Select`, el mismo de Ajustes)
    let mut profile_ids: Vec<String> = vec!["auto".to_string()];
    let mut profile_labels: Vec<String> = vec!["Automático (Malus Glass)".to_string()];
    for pal in builtin_palettes() {
        profile_ids.push(pal.id.to_string());
        profile_labels.push(pal.label.to_string());
    }
    let current_pid = config.borrow().profile_id.clone();
    let initial_idx = profile_ids
        .iter()
        .position(|id| id == &current_pid)
        .unwrap_or(0) as u32;
    let label_refs: Vec<&str> = profile_labels.iter().map(String::as_str).collect();
    let profile_select = Select::new(&label_refs, initial_idx).with_separator_before(1);
    {
        let ids_c = profile_ids.clone();
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        profile_select.connect_changed(move |idx| {
            let Some(id) = ids_c.get(idx as usize) else {
                return;
            };
            {
                let mut c = cfg_c.borrow_mut();
                c.profile_id = id.clone();
                if id == "auto" {
                    c.theme_mode = ThemeMode::System;
                }
                c.custom_bg = None;
                c.custom_fg = None;
                let _ = c.save();
            }
            cb_c();
        });
    }

    // Modo de tema (Sistema / Claro / Oscuro)
    let mode_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    for (label, mode) in [
        ("Sistema", ThemeMode::System),
        ("Claro", ThemeMode::Light),
        ("Oscuro", ThemeMode::Dark),
    ] {
        let btn = Button::with_label(label);
        button::style(&btn, Look::Soft, 10, 5);
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        let sel_c = profile_select.clone();
        btn.connect_clicked(move |_| {
            let mut switched_auto = false;
            {
                let mut c = cfg_c.borrow_mut();
                c.theme_mode = mode;
                if mode == ThemeMode::System
                    && matches!(c.profile_id.as_str(), "malus_glass_dark" | "malus_glass_light")
                {
                    c.profile_id = "auto".to_string();
                    switched_auto = true;
                }
                let _ = c.save();
            }
            if switched_auto {
                sel_c.set_selected_silent(0);
            }
            cb_c();
        });
        mode_box.append(&btn);
    }
    app_card_box.append(&make_row(
        "Modo de tema",
        Some("Sigue Claro/Oscuro del sistema o fija un modo para Terminal"),
        &mode_box,
    ));

    app_card_box.append(&make_row(
        "Perfil de color",
        Some("Paleta independiente del tema del sistema"),
        profile_select.widget(),
    ));

    // Color de fondo y texto personalizados independientes
    let custom_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    let bg_entry = Entry::builder()
        .placeholder_text("#101218")
        .css_classes(["malus-terminal-color-entry"])
        .build();
    if let Some(ref bg) = config.borrow().custom_bg {
        bg_entry.set_text(bg);
    }
    let fg_entry = Entry::builder()
        .placeholder_text("#ecf0f8")
        .css_classes(["malus-terminal-color-entry"])
        .build();
    if let Some(ref fg) = config.borrow().custom_fg {
        fg_entry.set_text(fg);
    }
    let apply_colors_btn = Button::with_label("Aplicar");
    button::style(&apply_colors_btn, Look::Soft, 10, 5);
    {
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        let bg_e = bg_entry.clone();
        let fg_e = fg_entry.clone();
        apply_colors_btn.connect_clicked(move |_| {
            let mut c = cfg_c.borrow_mut();
            let btxt = bg_e.text().trim().to_string();
            c.custom_bg = if btxt.is_empty() {
                None
            } else {
                Rgb::from_hex(&btxt).map(Rgb::to_hex)
            };
            let ftxt = fg_e.text().trim().to_string();
            c.custom_fg = if ftxt.is_empty() {
                None
            } else {
                Rgb::from_hex(&ftxt).map(Rgb::to_hex)
            };
            let _ = c.save();
            drop(c);
            cb_c();
        });
    }
    custom_box.append(&field::wrap(&bg_entry, Some(malus_de_ui::tokens::radius::FIELD)));
    custom_box.append(&field::wrap(&fg_entry, Some(malus_de_ui::tokens::radius::FIELD)));
    custom_box.append(&apply_colors_btn);
    app_card_box.append(&make_row(
        "Colores personalizados (fondo / texto)",
        Some("Hex #rrggbb independiente del tema; vacío usa el perfil"),
        &custom_box,
    ));

    // Opacidad del fondo
    let init_opacity_pct = (config.borrow().opacity * 100.0).round();
    let opacity_adj = Adjustment::new(init_opacity_pct, 45.0, 100.0, 1.0, 5.0, 0.0);
    let opacity_scale = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&opacity_adj)
        .width_request(150)
        .draw_value(false)
        .valign(Align::Center)
        .build();
    malus_de_ui::range::style(&opacity_scale);
    let opacity_val_lbl = Label::builder()
        .label(&format!("{init_opacity_pct:.0} %"))
        .width_chars(5)
        .xalign(1.0)
        .valign(Align::Center)
        .css_classes(["malus-terminal-prefs-slider-val"])
        .build();
    {
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        let val_c = opacity_val_lbl.clone();
        opacity_scale.connect_value_changed(move |s| {
            let pct = s.value().round().clamp(45.0, 100.0);
            val_c.set_label(&format!("{pct:.0} %"));
            let mut c = cfg_c.borrow_mut();
            c.opacity = (pct / 100.0).clamp(0.45, 1.0);
            let _ = c.save();
            drop(c);
            cb_c();
        });
    }
    let opacity_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .valign(Align::Center)
        .build();
    opacity_row.append(&opacity_scale);
    opacity_row.append(&opacity_val_lbl);
    app_card_box.append(&make_row(
        "Opacidad del fondo",
        Some("Controla cuánta luz del fondo esmerilado atraviesa la terminal"),
        &opacity_row,
    ));

    // Esmerilado Liquid Glass
    let blur_sw = MacSwitch::new(config.borrow().blur_enabled);
    {
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        blur_sw.connect_state_set(move |_, active| {
            let mut c = cfg_c.borrow_mut();
            c.blur_enabled = active;
            let _ = c.save();
            drop(c);
            cb_c();
            gtk4::glib::Propagation::Proceed
        });
    }
    app_card_box.append(&make_row(
        "Fondo esmerilado Liquid Glass",
        Some("Se desactiva automáticamente si «Reducir transparencia» está activo"),
        blur_sw.widget(),
    ));

    body.append(&surface::card(
        &app_card_box,
        tokens::radius::CARD,
        tokens::alpha::CARD,
        tokens::alpha::CARD_BORDER,
    ));

    // --- 2. Tipografía y Cursor ---
    body.append(&section_label("TIPOGRAFÍA Y CURSOR"));
    let font_card_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let init_font_pt = config.borrow().font_size.round();
    let size_adj = Adjustment::new(init_font_pt, 9.0, 26.0, 1.0, 2.0, 0.0);
    let size_scale = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&size_adj)
        .width_request(150)
        .draw_value(false)
        .valign(Align::Center)
        .build();
    malus_de_ui::range::style(&size_scale);
    let size_val_lbl = Label::builder()
        .label(&format!("{init_font_pt:.0} pt"))
        .width_chars(5)
        .xalign(1.0)
        .valign(Align::Center)
        .css_classes(["malus-terminal-prefs-slider-val"])
        .build();
    {
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        let val_c = size_val_lbl.clone();
        size_scale.connect_value_changed(move |s| {
            let pt = s.value().round().clamp(9.0, 26.0);
            val_c.set_label(&format!("{pt:.0} pt"));
            let mut c = cfg_c.borrow_mut();
            c.font_size = pt;
            let _ = c.save();
            drop(c);
            cb_c();
        });
    }
    let size_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .valign(Align::Center)
        .build();
    size_row.append(&size_scale);
    size_row.append(&size_val_lbl);
    font_card_box.append(&make_row("Tamaño de fuente", None, &size_row));

    let cur_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    for (label, style) in [
        ("Bloque", CursorStyle::Block),
        ("Barra", CursorStyle::Bar),
        ("Subrayado", CursorStyle::Underline),
    ] {
        let b = Button::with_label(label);
        button::style(&b, Look::Soft, 10, 5);
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        b.connect_clicked(move |_| {
            let mut c = cfg_c.borrow_mut();
            c.cursor_style = style;
            let _ = c.save();
            drop(c);
            cb_c();
        });
        cur_box.append(&b);
    }
    font_card_box.append(&make_row("Estilo del cursor", None, &cur_box));
    body.append(&surface::card(
        &font_card_box,
        tokens::radius::CARD,
        tokens::alpha::CARD,
        tokens::alpha::CARD_BORDER,
    ));

    // --- 3. Inteligencia y Pestañas ---
    body.append(&section_label("INTELIGENCIA Y PESTAÑAS"));
    let smart_card_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let sug_sw = MacSwitch::new(config.borrow().autosuggestions_enabled);
    {
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        sug_sw.connect_state_set(move |_, active| {
            let mut c = cfg_c.borrow_mut();
            c.autosuggestions_enabled = active;
            let _ = c.save();
            drop(c);
            cb_c();
            gtk4::glib::Propagation::Proceed
        });
    }
    smart_card_box.append(&make_row(
        "Recordatorio fantasma de comandos",
        Some("Sugiere comandos previos al escribir (→ aceptar todo, ⌥→ palabra, ⌥↑/↓ cambiar)"),
        sug_sw.widget(),
    ));

    let syn_sw = MacSwitch::new(config.borrow().syntax_highlighting_enabled);
    {
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        syn_sw.connect_state_set(move |_, active| {
            let mut c = cfg_c.borrow_mut();
            c.syntax_highlighting_enabled = active;
            let _ = c.save();
            drop(c);
            cb_c();
            gtk4::glib::Propagation::Proceed
        });
    }
    smart_card_box.append(&make_row(
        "Resaltado de sintaxis en tiempo real",
        Some("Colorea comandos válidos/inválidos, flags, cadenas, variables y rutas existentes"),
        syn_sw.widget(),
    ));

    let marq_sw = MacSwitch::new(config.borrow().marquee_enabled);
    {
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        marq_sw.connect_state_set(move |_, active| {
            let mut c = cfg_c.borrow_mut();
            c.marquee_enabled = active;
            let _ = c.save();
            drop(c);
            cb_c();
            gtk4::glib::Propagation::Proceed
        });
    }
    smart_card_box.append(&make_row(
        "Marquesina en pestañas largas",
        Some("Desplaza suavemente rutas o nombres largos solo en la pestaña activa"),
        marq_sw.widget(),
    ));

    let title_mode_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    for (label, mode) in [
        ("Carpeta · App", TabTitleMode::FolderAndProcess),
        ("Carpeta", TabTitleMode::FolderName),
        ("Ruta", TabTitleMode::ShortPath),
        ("App", TabTitleMode::ProcessOnly),
    ] {
        let b = Button::with_label(label);
        button::style(&b, Look::Soft, 8, 5);
        let cfg_c = config.clone();
        let cb_c = on_changed.clone();
        b.connect_clicked(move |_| {
            let mut c = cfg_c.borrow_mut();
            c.tab_title_mode = mode;
            let _ = c.save();
            drop(c);
            cb_c();
        });
        title_mode_box.append(&b);
    }
    smart_card_box.append(&make_row(
        "Formato de título de pestaña",
        None,
        &title_mode_box,
    ));

    body.append(&surface::card(
        &smart_card_box,
        tokens::radius::CARD,
        tokens::alpha::CARD,
        tokens::alpha::CARD_BORDER,
    ));

    let scroll = ScrolledWindow::builder()
        .child(&body)
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .build();
    root.append(&scroll);
    win.set_child(Some(&root));
    win.present();
    win
}
