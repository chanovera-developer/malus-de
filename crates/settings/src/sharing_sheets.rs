//! Piezas de las hojas de Compartir ([`crate::sharing_details`]), con las medidas de macOS Tahoe:
//! la hoja con su pie, la tarjeta de cabecera de un servicio, la lista con barra `+ | −`, el
//! selector ancho y el panel para elegir usuarios.

use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, DrawingArea, Image, Label, ListBox, ListBoxRow,
    Orientation, Overlay, Popover, ScrolledWindow, SearchEntry, SelectionMode, Window,
};
use malus_de_common::i18n::t;
use malus_de_ui::select::{up_down, Menu, Select};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{badge, button, glass, list, paint, popover, shape, surface};
use std::cell::Cell;
use std::rc::Rc;

pub(crate) use crate::general_pane::make_pending_badge as pending;

/// Del borde de una tarjeta a su texto.
pub(crate) const INSET: i32 = 10;

type Rgb = (f64, f64, f64);
pub(crate) type Icon = (&'static str, [Rgb; 2]);

/// La insignia de un servicio, en su fila y en la cabecera de su hoja.
pub(crate) fn service_badge((icon, [top, bottom]): Icon) -> Overlay {
    badge::badge(26, icon, 16, 14.0, top, bottom)
}

pub(crate) fn title(text: &str) -> Label {
    Label::builder().label(text).css_classes(["mui-row-title"]).xalign(0.0).wrap(true).build()
}

/// Texto pequeño y gris de una explicación.
pub(crate) fn note(text: &str) -> Label {
    Label::builder().label(text).css_classes(["mui-row-subtitle"]).wrap(true).xalign(0.0).build()
}

/// Título de una columna, metido lo mismo que el texto de su tarjeta.
pub(crate) fn heading(text: &str) -> Label {
    Label::builder().label(text).css_classes(["wifi-section-title"]).xalign(0.0).margin_start(INSET).build()
}

pub(crate) fn card(content: &impl IsA<gtk4::Widget>) -> Overlay {
    surface::section_card(content, WIFI_CARD_SQUIRCLE_RADIUS)
}

/// Tarjeta de filas con los separadores a la altura del texto (10 px), como en macOS.
pub(crate) fn rows(rows: &[GtkBox]) -> Overlay {
    let group = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    for row in rows {
        group.append(row);
    }
    let mut child = group.body().first_child();
    while let Some(widget) = child {
        if widget.has_css_class("mui-separator") {
            widget.set_margin_start(INSET);
            widget.set_margin_end(INSET);
        }
        child = widget.next_sibling();
    }
    group.root
}

pub(crate) fn separator() -> GtkBox {
    GtkBox::builder().css_classes(["wifi-details-footer-sep"]).build()
}

/// Botón `?` que explica la hoja.
pub(crate) fn help(text: &str) -> Overlay {
    let (wrap, button) = button::help(t("settings_general.sharing_help"));
    let label = Label::builder()
        .label(text)
        .wrap(true)
        .max_width_chars(42)
        .xalign(0.0)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(10)
        .margin_end(10)
        .build();
    let pop = Popover::new();
    popover::set_content(&pop, &label);
    button.set_popover(Some(&pop));
    wrap
}

/// Fila «título … selector», con el texto al tamaño de la fila y no al de un botón.
pub(crate) fn select_row(text: &str, select: &Select) -> GtkBox {
    let holder = GtkBox::builder().css_classes(["wifi-compact-dropdown"]).build();
    holder.append(select.widget());
    list::row(text, None, &holder)
}

/// Interruptor de algo que todavía no hace nada: no se puede tocar.
pub(crate) fn inert_switch(active: bool) -> MacSwitch {
    let switch = MacSwitch::new(active);
    switch.set_sensitive(false);
    switch
}

/// Fila «título … interruptor» sin función todavía. `badge` la marca; en la hoja de un servicio que
/// está entero por implementar basta con la etiqueta de la cabecera.
pub(crate) fn inert_row(text: &str, subtitle: Option<&str>, active: bool, badge: bool) -> GtkBox {
    let end = GtkBox::builder().spacing(10).build();
    if badge {
        end.append(&pending());
    }
    end.append(inert_switch(active).widget());
    list::row(text, subtitle, &end)
}

pub(crate) fn inert_check(text: &str, active: bool) -> CheckButton {
    CheckButton::builder().label(text).active(active).sensitive(false).css_classes(["menubar-check", "sharing-check"]).build()
}

/// Selector con forma de botón y ancho fijo («Leer y escribir ⌃⌄»).
pub(crate) fn popup_button(items: &[&str], selected: u32, width: i32, on_change: impl Fn(u32) + 'static) -> (Overlay, Button) {
    let items: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    let selected = Rc::new(Cell::new(selected));
    let value = Label::builder().label(&items[selected.get() as usize]).xalign(0.0).hexpand(true).build();
    let content = GtkBox::builder().spacing(6).build();
    content.append(&value);
    content.append(&up_down());
    let button = Button::builder().child(&content).has_frame(false).width_request(width).css_classes(["sharing-popup"]).build();
    let wrap = surface::pill(&button, surface::Pill::Soft);
    let on_change = Rc::new(on_change);
    button.connect_clicked(move |button| {
        let menu = Menu::new(false);
        for (i, item) in items.iter().enumerate() {
            let (value, selected, on_change, text) = (value.clone(), selected.clone(), on_change.clone(), item.clone());
            menu.append_option(item, None, i as u32 == selected.get(), move || {
                value.set_label(&text);
                if selected.replace(i as u32) != i as u32 {
                    on_change(i as u32);
                }
            });
        }
        menu.popup(button, &value);
    });
    (wrap, button)
}

// ---- Hoja --------------------------------------------------------------------------------

/// Hoja con su contenido y su pie: `?` y botones a la izquierda, los de cerrar a la derecha.
pub(crate) struct Sheet {
    pub dialog: Window,
    pub body: GtkBox,
    pub left: GtkBox,
    window: ApplicationWindow,
    right: GtkBox,
    line: bool,
    sidebar: Option<(gtk4::Widget, i32)>,
    /// La barra lateral, más oscura que el resto de la hoja.
    pub tinted: bool,
}

impl Sheet {
    /// Hoja de un servicio, con una línea sobre el pie.
    pub(crate) fn new(window: &ApplicationWindow, title: &str, width: i32) -> Self {
        let dialog = Window::builder()
            .transient_for(window)
            .destroy_with_parent(true)
            .modal(true)
            .resizable(false)
            .decorated(false)
            .title(title)
            .default_width(width)
            .build();
        crate::attach_modal_scrim(&dialog, window);
        let column = |spacing| GtkBox::builder().orientation(Orientation::Vertical).spacing(spacing);
        let body = column(10).margin_top(20).margin_bottom(20).margin_start(20).margin_end(20).build();
        let left = GtkBox::builder().spacing(8).valign(Align::Center).hexpand(true).build();
        let right = GtkBox::builder().spacing(12).valign(Align::Center).build();
        Self { dialog, body, left, window: window.clone(), right, line: true, sidebar: None, tinted: true }
    }

    /// Hoja pequeña que sale de otra: el pie va sin línea.
    pub(crate) fn plain(window: &ApplicationWindow, title: &str, width: i32) -> Self {
        Self { line: false, ..Self::new(window, title, width) }
    }

    /// Pone una barra lateral a la izquierda del contenido y del pie; la hoja mide `height`.
    pub(crate) fn with_sidebar(mut self, sidebar: &impl IsA<gtk4::Widget>, width: i32, height: i32) -> Self {
        sidebar.set_size_request(width, height);
        self.body.set_vexpand(true);
        self.sidebar = Some((sidebar.clone().upcast(), width));
        self
    }

    pub(crate) fn help(&self, text: &str) {
        self.left.prepend(&help(text));
    }

    pub(crate) fn left_button(&self, text: &str) -> Button {
        let (wrap, button) = button::pill(text, surface::Pill::Soft);
        button.add_css_class("sharing-button");
        self.left.append(&wrap);
        button
    }

    pub(crate) fn button(&self, text: &str, look: surface::Pill) -> Button {
        let (wrap, button) = button::pill(text, look);
        button.add_css_class("sharing-button");
        button.set_width_request(if self.line { 64 } else { 78 });
        self.right.append(&wrap);
        button
    }

    /// Botón que solo cierra la hoja.
    pub(crate) fn closing_button(&self, text: &str, look: surface::Pill) -> Button {
        let (button, dialog) = (self.button(text, look), self.dialog.clone());
        button.connect_clicked(move |_| crate::close_attached_modal(&dialog));
        button
    }

    /// Pie de unas opciones que todavía no se pueden guardar.
    pub(crate) fn inert_footer(&self) {
        self.left.append(&pending());
        self.closing_button(t("common.cancel"), surface::Pill::Soft);
        self.button(t("settings_wifi.ok_short"), surface::Pill::Accent).set_sensitive(false);
    }

    pub(crate) fn present(&self) {
        let column = GtkBox::builder().orientation(Orientation::Vertical).build();
        column.append(&self.body);
        let footer = GtkBox::builder().spacing(12).css_classes(["wifi-details-footer"]).build();
        footer.append(&self.left);
        footer.append(&self.right);
        if self.line {
            column.append(&separator());
        } else {
            footer.add_css_class("sharing-plain-footer");
        }
        column.append(&footer);
        if let Some((sidebar, width)) = &self.sidebar {
            column.set_hexpand(true);
            let columns = GtkBox::builder().build();
            columns.append(sidebar);
            columns.append(&column);
            let root = Overlay::builder().child(&crate::wifi_pane::sidebar_background_with(*width, self.tinted)).build();
            root.add_overlay(&columns);
            root.set_measure_overlay(&columns, true);
            self.dialog.set_child(Some(&root));
        } else {
            self.dialog.set_child(Some(&column));
        }
        crate::present_attached_modal(&self.dialog, &self.window);
    }
}

/// Tarjeta de cabecera: insignia, «Servicio: desactivado», explicación e interruptor.
pub(crate) fn service_header(icon: Icon, state: &Label, description: &Label, switch: &MacSwitch, badge: bool) -> Overlay {
    let row = GtkBox::builder().spacing(13).margin_start(12).margin_end(10).margin_top(10).margin_bottom(11).build();
    let icon = service_badge(icon);
    icon.set_margin_top(2);
    row.append(&icon);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
    let top = GtkBox::builder().spacing(8).build();
    top.append(state);
    if badge {
        top.append(&pending());
    }
    texts.append(&top);
    description.set_max_width_chars(74);
    texts.append(description);
    row.append(&texts);
    switch.set_valign(Align::Start);
    row.append(switch.widget());
    card(&row)
}

/// Cabecera de las hojas sin tarjetas: un punto gris (apagado) y el estado.
pub(crate) fn plain_header(state: &str) -> GtkBox {
    let dot = DrawingArea::builder().content_width(11).content_height(11).valign(Align::Center).build();
    dot.set_draw_func(|area, cr, w, h| {
        let fg = paint::foreground(area);
        cr.arc(w as f64 / 2.0, h as f64 / 2.0, w.min(h) as f64 / 2.0 - 0.5, 0.0, std::f64::consts::TAU);
        shape::fill_preserve(cr, fg.with_alpha(0.13));
        cr.set_line_width(1.0);
        shape::stroke_preserve(cr, fg.with_alpha(0.22));
        cr.new_path();
    });
    let row = GtkBox::builder().spacing(10).build();
    row.append(&dot);
    row.append(&title(state));
    row.append(&pending());
    row
}

// ---- Listas ------------------------------------------------------------------------------

const BAR_HEIGHT: i32 = 24;
/// Donde empieza el nombre de una [`list_row`] con icono de 20 px.
pub(crate) const LINE_START: f64 = 39.0;
/// Clase de una cabecera con los nombres de las columnas: va sobre una franja gris, como la barra.
pub(crate) const TABLE_HEAD: &str = "list-table-head";

/// Tarjeta con una lista de filas alternas y, si se pide, la barra `+ | −` debajo.
///
/// Todo el fondo (franjas, selección y barra) lo dibuja un solo `DrawingArea` recortado con el
/// squircle de la tarjeta: las filas de los extremos siguen sus esquinas.
pub(crate) struct ListCard {
    pub root: Overlay,
    pub list: ListBox,
    pub add: Button,
    pub remove: Button,
    area: DrawingArea,
}

pub(crate) struct ListOptions<'a> {
    /// Fila fija sobre la lista («Permitir acceso a»).
    pub header: Option<&'a GtkBox>,
    pub min_height: i32,
    /// La fila elegida va en el color de acento; si no, en gris.
    pub accent: bool,
    pub selectable: bool,
    /// Barra `+ | −`; con `Some(true)` lleva la etiqueta «por implementar».
    pub bar: Option<bool>,
}

impl ListCard {
    pub(crate) fn new(options: ListOptions) -> Self {
        Self::build(options, false, false)
    }

    /// Con una línea entre las filas en vez de franjas, como las listas de permisos.
    pub(crate) fn lined(options: ListOptions) -> Self {
        Self::build(options, false, true)
    }

    /// Lista que se desplaza dentro de su tarjeta, con las franjas hasta el final aunque falten filas.
    pub(crate) fn scrolling(options: ListOptions) -> Self {
        Self::build(options, true, false)
    }

    fn build(options: ListOptions, scrolls: bool, lined: bool) -> Self {
        let column = GtkBox::builder().orientation(Orientation::Vertical).build();
        if let Some(header) = options.header {
            column.append(header);
        }
        let list = ListBox::builder()
            .selection_mode(if options.selectable { SelectionMode::Single } else { SelectionMode::None })
            .css_classes(["mui-list", "sharing-list"])
            .height_request(if scrolls { -1 } else { options.min_height })
            .build();
        if options.accent {
            list.add_css_class("sharing-list-accent");
        }
        let scroller = scrolls.then(|| {
            ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .min_content_height(options.min_height)
                .vexpand(true)
                .child(&list)
                .build()
        });
        let holder: gtk4::Widget = scroller.as_ref().map_or_else(|| list.clone().upcast(), |s| s.clone().upcast());
        column.append(&holder);

        let tool = |icon: &str, tooltip: &str| {
            let image = Image::builder().icon_name(icon).pixel_size(11).build();
            let b = Button::builder().child(&image).tooltip_text(tooltip).has_frame(false).width_request(24).height_request(20).build();
            button::style(&b, button::Look::Icon, 0, 0);
            b
        };
        let add = tool("list-add-symbolic", t("settings_general.sharing_add"));
        let remove = tool("list-remove-symbolic", t("settings_general.sharing_remove"));
        remove.set_sensitive(false);
        if let Some(badge) = options.bar {
            let bar = GtkBox::builder().height_request(BAR_HEIGHT).margin_start(3).margin_end(8).build();
            for tool in [&add, &remove] {
                tool.set_valign(Align::Center);
            }
            bar.append(&add);
            bar.append(&GtkBox::builder().css_classes(["fw-apps-tool-sep"]).valign(Align::Center).build());
            bar.append(&remove);
            if badge {
                let badge = pending();
                badge.set_hexpand(true);
                badge.set_halign(Align::End);
                bar.append(&badge);
            }
            column.append(&bar);
        }

        let area = DrawingArea::builder().can_target(false).build();
        let place = holder.downgrade();
        let (weak, header, bar, accent) = (list.downgrade(), options.header.is_some(), options.bar.is_some(), options.accent);
        let table = options.header.is_some_and(|h| h.has_css_class(TABLE_HEAD));
        area.set_draw_func(move |area, cr, w, h| {
            let Some(list) = weak.upgrade() else { return };
            let (w, h) = (w as f64, h as f64);
            let fg = paint::foreground(area);
            let fill = |y: f64, height: f64, color| {
                cr.rectangle(0.0, y, w, height);
                shape::fill(cr, color);
            };
            let _ = cr.save();
            shape::squircle(cr, 1.0, 1.0, w - 2.0, h - 2.0, WIFI_CARD_SQUIRCLE_RADIUS - 1.0);
            cr.clip();
            // Dónde se ven las filas: las desplazadas no pueden pintar la cabecera ni la barra.
            let place = place.upgrade().and_then(|p| p.compute_bounds(area));
            let (top, bottom) = place.map_or((0.0, h), |at| (at.y() as f64, (at.y() + at.height()) as f64));
            let _ = cr.save();
            cr.rectangle(0.0, top, w, bottom - top);
            cr.clip();
            let mut index = 0;
            let (mut end, mut last) = (top, 22.0);
            while let Some(row) = list.row_at_index(index) {
                if let Some(at) = row.compute_bounds(area) {
                    let (y, height) = (at.y() as f64, at.height() as f64);
                    if row.is_selected() {
                        fill(y, height, if accent { paint::theme_accent(area) } else { fg.with_alpha(0.09) });
                    } else if index % 2 == 1 && !lined {
                        fill(y, height, fg.with_alpha(0.03));
                    }
                    if lined && index > 0 {
                        // A la altura del nombre: el icono queda fuera.
                        cr.rectangle(LINE_START, y, w - LINE_START - INSET as f64, 1.0);
                        shape::fill(cr, fg.with_alpha(0.08));
                    }
                    (end, last) = (y + height, height.max(1.0));
                }
                index += 1;
            }
            while scrolls && end < bottom {
                if index % 2 == 1 {
                    fill(end, last, fg.with_alpha(0.03));
                }
                (end, index) = (end + last, index + 1);
            }
            let _ = cr.restore();
            if header {
                if table {
                    fill(0.0, top, fg.with_alpha(0.03));
                }
                fill(top - 1.0, 1.0, fg.with_alpha(0.08));
            }
            if bar {
                let y = h - BAR_HEIGHT as f64;
                fill(y, BAR_HEIGHT as f64, fg.with_alpha(0.03));
                fill(y, 1.0, fg.with_alpha(0.08));
            }
            let _ = cr.restore();
        });
        paint::repaint_on_accent_change(&area);
        let content = Overlay::builder().child(&area).build();
        content.add_overlay(&column);
        content.set_measure_overlay(&column, true);
        let root = card(&content);
        if let Some(scroller) = scroller {
            // La tarjeta se ajusta a su contenido; esta llena lo que haya.
            for widget in [content.upcast_ref::<gtk4::Widget>(), root.upcast_ref()] {
                widget.set_vexpand(true);
                widget.set_valign(Align::Fill);
            }
            let redraw = area.downgrade();
            scroller.vadjustment().connect_value_changed(move |_| {
                if let Some(area) = redraw.upgrade() {
                    area.queue_draw();
                }
            });
        }
        let redraw = area.downgrade();
        list.connect_selected_rows_changed(move |_| {
            if let Some(area) = redraw.upgrade() {
                area.queue_draw();
            }
        });
        Self { root, list, add, remove, area }
    }

    /// Cambia las filas.
    pub(crate) fn set_rows(&self, rows: Vec<GtkBox>) {
        // Solo las filas: el texto de lista vacía también es hijo suyo.
        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }
        for row in rows {
            self.list.append(&ListBoxRow::builder().child(&row).build());
        }
        self.area.queue_draw();
    }
}

/// Fila de una [`ListCard`]: icono y nombre. Lo que vaya a la derecha se añade después.
pub(crate) fn list_row(icon: Option<&Image>, name: &str, height: i32) -> GtkBox {
    let row = GtkBox::builder().spacing(9).height_request(height).margin_start(10).margin_end(10).build();
    if let Some(icon) = icon {
        row.append(icon);
    }
    let name = Label::builder()
        .label(name)
        .css_classes(["mui-row-title"])
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .build();
    row.append(&name);
    row
}

// ---- Usuarios ----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    User,
    Group,
    Everyone,
}

pub(crate) fn who_icon(who: Who) -> Image {
    let name = match who {
        Who::User => "sharing-user-symbolic",
        Who::Group => "sharing-group-symbolic",
        Who::Everyone => "sharing-everyone-symbolic",
    };
    Image::builder().icon_name(name).pixel_size(18).build()
}

/// Los usuarios de este equipo por su nombre completo.
pub(crate) fn users() -> Vec<String> {
    crate::users::people().into_iter().map(|(user, full)| if full.is_empty() { user } else { full }).collect()
}

/// Tarjeta «Permitir acceso a» con la lista de quién puede entrar. Elegir usuarios todavía no hace
/// nada; `badge` lo marca si el servicio sí funciona. Con `everyone` entran todos los del equipo.
pub(crate) fn access_card(window: &ApplicationWindow, everyone: bool, badge: bool, contacts: bool) -> Overlay {
    let who = Select::new(
        &[t("settings_general.sharing_all_users"), t("settings_general.sharing_only_these")],
        u32::from(!everyone),
    );
    who.set_sensitive(false);
    let header = select_row(t("settings_general.sharing_allow_access"), &who);
    header.add_css_class("sharing-access-header");
    let access = ListCard::new(ListOptions {
        header: Some(&header),
        min_height: 117,
        accent: false,
        selectable: false,
        bar: Some(badge),
    });
    let administrators = t("settings_general.sharing_administrators");
    access.set_rows(if everyone {
        users().iter().map(|name| list_row(Some(&who_icon(Who::User)), name, 26)).collect()
    } else {
        vec![list_row(Some(&who_icon(Who::Group)), administrators, 26)]
    });
    let listed: Vec<String> = if everyone { users() } else { vec![administrators.to_string()] };
    let window = window.clone();
    access.add.connect_clicked(move |_| show_picker(&window, &listed, contacts));
    access.root
}

const PICKER_ROWS: usize = 8;

/// Panel para elegir un usuario o un grupo; los de `listed` ya están y salen atenuados. Todavía
/// no se puede confirmar.
pub(crate) fn show_picker(window: &ApplicationWindow, listed: &[String], contacts: bool) {
    let sheet = Sheet::new(window, t("settings_general.sharing_picker_title"), 357);
    let search = SearchEntry::builder().placeholder_text(t("settings_general.sharing_search")).css_classes(["sharing-search"]).build();
    let shell = glass::input_shell(&search, 26, None);
    shell.set_width_request(136);
    shell.set_halign(Align::End);
    shell.set_margin_top(7);
    shell.set_margin_bottom(7);
    shell.set_margin_end(7);
    let page = GtkBox::builder().orientation(Orientation::Vertical).build();
    page.append(&shell);
    page.append(&separator());

    let new_list = || ListBox::builder().css_classes(["mui-list", "sharing-list"]).selection_mode(SelectionMode::Browse).build();
    let sources = new_list();
    sources.set_width_request(108);
    let people = new_list();
    people.add_css_class("sharing-list-accent");
    people.set_hexpand(true);
    for side in [&sources, &people] {
        side.set_margin_top(6);
        side.set_margin_bottom(2);
        side.set_margin_start(10);
        side.set_margin_end(10);
    }
    let columns = GtkBox::builder().build();
    columns.append(&sources);
    columns.append(&GtkBox::builder().css_classes(["sharing-column-line"]).build());
    columns.append(&people);
    page.append(&columns);
    for side in ["top", "bottom", "start", "end"] {
        sheet.body.set_property(&format!("margin-{side}"), 0);
    }
    sheet.body.append(&page);

    // Cada fila lleva su fondo squircle: gris o de acento si está elegida y, en la lista, alterno.
    let append = |list: &ListBox, content: &GtkBox, stripe: bool, accent: bool| {
        content.set_margin_start(8);
        content.set_margin_end(6);
        let holder = GtkBox::builder().height_request(19).build();
        content.set_hexpand(true);
        content.set_height_request(19);
        holder.append(content);
        let (root, bg) = surface::backdrop(&holder, 7.0, move |area| {
            let fg = paint::foreground(area);
            let selected = area.ancestor(ListBoxRow::static_type()).and_downcast::<ListBoxRow>().is_some_and(|r| r.is_selected());
            match (selected, accent) {
                (true, true) => paint::theme_accent(area),
                (true, false) => fg.with_alpha(0.13),
                _ => fg.with_alpha(if stripe { 0.045 } else { 0.0 }),
            }
        });
        let row = ListBoxRow::builder().child(&root).build();
        row.connect_state_flags_changed(move |_, _| bg.queue_draw());
        list.append(&row);
        row
    };
    let users_row = list_row(Some(&who_icon(Who::Group)), t("settings_general.sharing_picker_users"), 19);
    let users_row = append(&sources, &users_row, false, false);
    if contacts {
        let icon = Image::builder().icon_name("x-office-address-book-symbolic").pixel_size(16).build();
        append(&sources, &list_row(Some(&icon), t("settings_general.sharing_picker_contacts"), 19), false, false);
    }

    let mut all: Vec<(Who, String)> = users().into_iter().map(|name| (Who::User, name)).collect();
    all.push((Who::Group, t("settings_general.sharing_administrators").to_string()));
    all.sort_by_key(|(_, name)| name.to_lowercase());
    let listed = listed.to_vec();
    let fill = Rc::new({
        let (people, search, users_row) = (people.clone(), search.clone(), users_row.clone());
        move || {
            while let Some(row) = people.first_child() {
                people.remove(&row);
            }
            let wanted = search.text().to_lowercase();
            let found: Vec<_> =
                all.iter().filter(|(_, name)| users_row.is_selected() && name.to_lowercase().contains(&wanted)).collect();
            for index in 0..found.len().max(PICKER_ROWS) {
                let entry = found.get(index);
                let content = match entry {
                    Some((who, name)) => list_row(Some(&who_icon(*who)), name, 19),
                    None => GtkBox::builder().build(),
                };
                let row = append(&people, &content, index % 2 == 1, true);
                let free = entry.is_some_and(|(_, name)| !listed.contains(name));
                row.set_selectable(free);
                row.set_activatable(free);
                row.set_sensitive(free);
            }
        }
    });
    sources.select_row(Some(&users_row));
    fill();
    let refill = fill.clone();
    search.connect_search_changed(move |_| refill());
    sources.connect_row_selected(move |_, _| fill());

    sheet.left.append(&pending());
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    sheet.button(t("settings_general.sharing_select"), surface::Pill::Accent).set_sensitive(false);
    sheet.present();
}
