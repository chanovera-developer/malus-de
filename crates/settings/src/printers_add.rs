//! Ventana «Agregar impresora», como la de macOS Tahoe: las que se encuentran solas, una por su dirección
//! IP o una que comparte otro equipo con Windows. Debajo, su nombre, su ubicación y el controlador («Uso»).

use crate::cups::{self, Device, DeviceKind, Driver, NewPrinter, Protocol, Share, SharesError};
use crate::sharing::Failure;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{card, list_row, note, ListCard, ListOptions, INSET, TABLE_HEAD};
use gtk4::prelude::*;
use gtk4::{
    gio, Align, ApplicationWindow, Box as GtkBox, Button, CenterBox, Entry, Image, Label, Orientation, Popover, SearchEntry,
    Spinner, Stack, StateFlags, Window, WindowHandle,
};
use malus_de_common::config::PrintersConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::lights::{traffic_lights, Lights};
use malus_de_ui::select::{Select, SelectAction};
use malus_de_ui::{button, field, glass, modal, paint, popover, surface, tokens};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const ROW_HEIGHT: i32 = 22;
const KIND_WIDTH: i32 = 170;
/// Descanso entre dos búsquedas de impresoras con la ventana abierta.
const SEARCH_EVERY: Duration = Duration::from_secs(8);
/// Lo que se espera desde la última tecla para comprobar una dirección.
const TYPING: Duration = Duration::from_millis(500);

const DEFAULT: usize = 0;
const IP: usize = 1;
const WINDOWS: usize = 2;

thread_local! {
    static OPEN: RefCell<Option<glib::WeakRef<Window>>> = const { RefCell::new(None) };
}

/// La impresora elegida en la pestaña que se ve.
#[derive(Clone, Default, PartialEq, Eq)]
struct Target {
    uri: String,
    name: String,
    location: String,
    model: String,
    asks_password: bool,
}

struct AddWindow {
    window: Window,
    mode: Cell<usize>,
    target: RefCell<Option<Target>>,
    busy: Cell<bool>,
    // Predeterminado
    search: SearchEntry,
    table: ListCard,
    devices: RefCell<Vec<Device>>,
    /// Lo que enseña la tabla, en orden.
    shown: RefCell<Vec<Device>>,
    chosen: RefCell<Option<String>>,
    by_kind: Cell<bool>,
    descending: Cell<bool>,
    /// La tabla se está rellenando: la selección que cambia no es de quien la usa.
    filling: Cell<bool>,
    // IP
    address: Entry,
    protocol: Rc<Select>,
    queue: Entry,
    hint: Label,
    /// Cambia con cada tecla: la respuesta de una dirección anterior no cuenta.
    typed: Cell<u32>,
    // Windows
    windows: Stack,
    computer: Entry,
    computers: ListCard,
    found: RefCell<Vec<String>>,
    shares: ListCard,
    shared: RefCell<Vec<Share>>,
    share_pages: Stack,
    share_note: Label,
    user: Entry,
    password: Entry,
    /// Equipo cuyas impresoras se ven, y si las enseñó con contraseña.
    connected: RefCell<Option<(String, bool)>>,
    // Abajo
    name: Entry,
    location: Entry,
    /// El nombre y la ubicación los ha escrito quien la agrega: no se cambian solos.
    own_name: Cell<bool>,
    own_location: Cell<bool>,
    writing: Cell<bool>,
    driver: Rc<Select>,
    drivers: RefCell<Vec<Driver>>,
    driver_ids: RefCell<Vec<String>>,
    spinner: Spinner,
    status: Label,
    add: Button,
    /// Dirección cifrada que falló: agregarla otra vez la usa sin cifrar.
    unencrypted: RefCell<Option<String>>,
    on_added: Rc<dyn Fn()>,
}

fn column(spacing: i32) -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).spacing(spacing).build()
}

fn entry() -> Entry {
    Entry::builder().css_classes(["sharing-entry"]).hexpand(true).build()
}

fn wrapped(entry: &Entry) -> gtk4::Overlay {
    field::wrap(entry, Some(tokens::radius::BUTTON))
}

/// Fila de un formulario: la etiqueta a la derecha de su columna y el control a todo lo ancho.
fn form_row(text: &str, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::builder().spacing(6).build();
    let label = Label::builder().label(tf("settings_printers.label", &[("name", text)])).css_classes(["mui-row-title"]).xalign(1.0).build();
    label.set_width_request(78);
    row.append(&label);
    control.set_hexpand(true);
    row.append(control);
    row
}

fn form(rows: &[GtkBox]) -> GtkBox {
    let form = column(3);
    for (set, margin) in [(GtkBox::set_margin_top as fn(&GtkBox, i32), 10), (GtkBox::set_margin_bottom, 10), (GtkBox::set_margin_start, 6), (GtkBox::set_margin_end, 12)] {
        set(&form, margin);
    }
    rows.iter().for_each(|row| form.append(row));
    form
}

fn plain_list(min_height: i32, header: Option<&GtkBox>) -> ListCard {
    ListCard::scrolling(ListOptions { header, min_height, accent: true, selectable: true, bar: None })
}

fn message(text: &str) -> Label {
    let label = note(text);
    label.set_justify(gtk4::Justification::Center);
    label.set_xalign(0.5);
    label.set_halign(Align::Center);
    label.set_valign(Align::Center);
    label.set_vexpand(true);
    label.set_max_width_chars(44);
    label
}

/// Título de una columna de la tabla, que la ordena; el triángulo lo lleva la que manda.
fn column_title(text: &str) -> (Button, Image) {
    let content = GtkBox::builder().spacing(6).build();
    content.append(&Label::builder().label(text).xalign(0.0).hexpand(true).build());
    let arrow = Image::builder().icon_name("pan-up-symbolic").pixel_size(11).build();
    content.append(&arrow);
    (Button::builder().child(&content).has_frame(false).css_classes(["printer-column"]).build(), arrow)
}

pub(crate) fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Usb => "USB",
        DeviceKind::Bonjour => "Bonjour",
        DeviceKind::Network => t("settings_printers.kind_network"),
    }
}

/// Abre la ventana, o la trae delante si ya lo está. `on_added` se llama al agregar una impresora.
pub(crate) fn show(parent: &ApplicationWindow, on_added: Rc<dyn Fn()>) {
    if let Some(window) = OPEN.with(|open| open.borrow().as_ref().and_then(|w| w.upgrade())) {
        window.present();
        return;
    }
    let add_window = AddWindow::build(parent, on_added);
    OPEN.with(|open| *open.borrow_mut() = Some(add_window.window.downgrade()));
    add_window.window.present();
    add_window.search_devices();
    let weak = Rc::downgrade(&add_window);
    in_background(cups::drivers, move |drivers| {
        if let Some(me) = weak.upgrade() {
            *me.drivers.borrow_mut() = drivers;
            me.fill_drivers();
        }
    });
    // La ventana mantiene vivo su estado hasta que se cierra.
    let keep = RefCell::new(Some(add_window.clone()));
    add_window.window.connect_close_request(move |_| {
        keep.borrow_mut().take();
        OPEN.with(|open| *open.borrow_mut() = None);
        glib::Propagation::Proceed
    });
}

impl AddWindow {
    fn build(parent: &ApplicationWindow, on_added: Rc<dyn Fn()>) -> Rc<Self> {
        let title = t("settings_printers.add_title");
        let window = Window::builder()
            .title(title)
            .transient_for(parent)
            .destroy_with_parent(true)
            .default_width(700)
            .default_height(512)
            .css_classes(["printer-add"])
            .build();
        window.set_size_request(560, 460);

        // Predeterminado
        let search = SearchEntry::builder().placeholder_text(t("settings_printers.search")).css_classes(["sharing-search"]).hexpand(true).build();
        let head = GtkBox::builder().css_classes([TABLE_HEAD]).height_request(26).build();
        let (name_title, name_arrow) = column_title(t("settings_printers.column_name"));
        let (kind_title, kind_arrow) = column_title(t("settings_printers.column_kind"));
        name_title.set_hexpand(true);
        kind_title.set_hexpand(false);
        kind_title.set_width_request(KIND_WIDTH);
        kind_arrow.set_opacity(0.0);
        head.append(&name_title);
        head.append(&GtkBox::builder().css_classes(["sharing-column-line"]).margin_top(5).margin_bottom(5).build());
        head.append(&kind_title);
        let table = plain_list(150, Some(&head));
        let default_page = column(10);
        default_page.append(&glass::input_shell(&search, 26, None));
        default_page.append(&table.root);

        // IP
        let (address, queue) = (entry(), entry());
        let protocols: Vec<&str> = ["AirPrint", t("settings_printers.proto_ipp"), t("settings_printers.proto_lpd"), "HP Jetdirect - Socket"].to_vec();
        let protocol = Select::wide(&protocols, 1);
        let hint = note(t("settings_printers.address_hint"));
        hint.set_margin_start(88);
        hint.set_margin_bottom(6);
        let address_box = column(0);
        address_box.append(&form_row(t("settings_printers.address"), &wrapped(&address)));
        address_box.append(&hint);
        let ip_form = form(&[address_box, form_row(t("settings_printers.protocol"), protocol.widget()), form_row(t("settings_printers.queue"), &wrapped(&queue))]);
        let ip_page = card(&ip_form);
        ip_page.set_vexpand(true);
        ip_page.set_valign(Align::Fill);

        // Windows
        let computer = entry();
        computer.set_placeholder_text(Some(t("settings_printers.computer")));
        let (computers, shares) = (plain_list(120, None), plain_list(120, None));
        let left = column(8);
        left.set_width_request(215);
        left.append(&wrapped(&computer));
        left.append(&computers.root);
        let (user, password) = (entry(), entry());
        password.set_visibility(false);
        password.set_input_purpose(gtk4::InputPurpose::Password);
        let login = column(8);
        login.set_valign(Align::Center);
        let login_note = message(t("settings_printers.login_note"));
        login_note.set_vexpand(false);
        login.append(&login_note);
        login.append(&form(&[form_row(t("settings_printers.user"), &wrapped(&user)), form_row(t("settings_printers.password"), &wrapped(&password))]));
        let (connect_wrap, connect) = button::pill(t("settings_printers.connect"), surface::Pill::Soft);
        connect_wrap.set_halign(Align::End);
        connect_wrap.set_margin_end(12);
        login.append(&connect_wrap);
        let share_note = message(t("settings_printers.choose_computer"));
        let share_pages = Stack::builder().hexpand(true).build();
        share_pages.add_named(&share_note, Some("note"));
        share_pages.add_named(&shares.root, Some("list"));
        share_pages.add_named(&login, Some("login"));
        let columns = GtkBox::builder().spacing(12).build();
        columns.append(&left);
        columns.append(&GtkBox::builder().css_classes(["sharing-column-line"]).build());
        columns.append(&share_pages);
        let (install_wrap, install) = button::pill(t("settings_printers.windows_install"), surface::Pill::Soft);
        install_wrap.set_halign(Align::Center);
        let missing = column(12);
        missing.set_valign(Align::Center);
        let missing_note = message(t("settings_printers.windows_missing"));
        missing_note.set_vexpand(false);
        missing.append(&missing_note);
        missing.append(&install_wrap);
        let windows = Stack::new();
        windows.add_named(&columns, Some("browse"));
        windows.add_named(&missing, Some("missing"));
        if !cups::has_windows_client() {
            windows.set_visible_child_name("missing");
        }

        let pages = Stack::builder().vexpand(true).build();
        pages.add_named(&default_page, Some("0"));
        pages.add_named(&ip_page, Some("1"));
        pages.add_named(&windows, Some("2"));

        // Abajo
        let (name, location) = (entry(), entry());
        let driver = Select::wide(&[""], 0);
        driver.set_sensitive(false);
        let details = card(&form(&[
            form_row(t("settings_printers.name"), &wrapped(&name)),
            form_row(t("settings_printers.location"), &wrapped(&location)),
            form_row(t("settings_printers.use"), driver.widget()),
        ]));

        let footer = GtkBox::builder().spacing(10).build();
        let (help_wrap, help) = button::help(t("settings_printers.help_tooltip"));
        let help_text = Label::builder().label(t("settings_printers.add_help")).wrap(true).max_width_chars(40).xalign(0.0).build();
        let globe = Popover::new();
        popover::set_content(&globe, &help_text);
        help.set_popover(Some(&globe));
        let spinner = Spinner::builder().spinning(false).visible(false).build();
        let status = note("");
        status.set_hexpand(true);
        status.set_lines(2);
        status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let (add_wrap, add) = button::pill(t("settings_printers.add_btn"), surface::Pill::Accent);
        add.set_width_request(76);
        add.set_sensitive(false);
        for widget in [help_wrap.upcast_ref::<gtk4::Widget>(), spinner.upcast_ref(), status.upcast_ref(), add_wrap.upcast_ref()] {
            widget.set_valign(Align::Center);
            footer.append(widget);
        }

        let body = column(12);
        body.set_margin_top(18);
        body.set_margin_bottom(14);
        body.set_margin_start(24);
        body.set_margin_end(24);
        body.append(&pages);
        body.append(&details);
        body.append(&footer);

        let me = Rc::new(Self {
            window,
            mode: Cell::new(DEFAULT),
            target: RefCell::default(),
            busy: Cell::new(false),
            search,
            table,
            devices: RefCell::default(),
            shown: RefCell::default(),
            chosen: RefCell::default(),
            by_kind: Cell::new(false),
            descending: Cell::new(false),
            filling: Cell::new(false),
            address,
            protocol,
            queue,
            hint,
            typed: Cell::new(0),
            windows,
            computer,
            computers,
            found: RefCell::default(),
            shares,
            shared: RefCell::default(),
            share_pages,
            share_note,
            user,
            password,
            connected: RefCell::default(),
            name,
            location,
            own_name: Cell::new(false),
            own_location: Cell::new(false),
            writing: Cell::new(false),
            driver,
            drivers: RefCell::default(),
            driver_ids: RefCell::default(),
            spinner,
            status,
            add,
            unencrypted: RefCell::default(),
            on_added,
        });
        me.build_header(title, &pages);
        me.window.set_child(Some(&body));
        modal::keys(&me.window, None);

        for (by_kind, title) in [(false, &name_title), (true, &kind_title)] {
            let (weak, arrows) = (Rc::downgrade(&me), [name_arrow.clone(), kind_arrow.clone()]);
            title.connect_clicked(move |_| {
                let Some(me) = weak.upgrade() else { return };
                me.descending.set(me.by_kind.replace(by_kind) == by_kind && !me.descending.get());
                for (i, arrow) in arrows.iter().enumerate() {
                    arrow.set_opacity(if (i == 1) == by_kind { 1.0 } else { 0.0 });
                    arrow.set_icon_name(Some(if me.descending.get() { "pan-down-symbolic" } else { "pan-up-symbolic" }));
                }
                me.fill_table();
            });
        }
        me.connect(&connect, &install);
        me
    }

    /// Título, semáforo y pestañas con icono, en una sola cabecera de la que se arrastra la ventana.
    fn build_header(self: &Rc<Self>, title: &str, pages: &Stack) {
        let bar = CenterBox::builder().height_request(38).build();
        bar.set_start_widget(Some(&traffic_lights(Lights::CloseWithDimmed)));
        bar.set_center_widget(Some(&Label::builder().label(title).css_classes(["printer-add-title"]).build()));
        let tabs = GtkBox::builder().spacing(4).halign(Align::Center).margin_bottom(8).build();
        let made: Rc<RefCell<Vec<Button>>> = Rc::default();
        let icons = [("printer-symbolic", t("settings_printers.tab_default")), ("web-browser-symbolic", "IP"), ("sharing-printers-symbolic", "Windows")];
        for (index, (icon, text)) in icons.into_iter().enumerate() {
            let content = column(1);
            content.append(&Image::builder().icon_name(icon).pixel_size(20).build());
            content.append(&Label::new(Some(text)));
            for (set, margin) in [(GtkBox::set_margin_top as fn(&GtkBox, i32), 4), (GtkBox::set_margin_bottom, 4), (GtkBox::set_margin_start, 9), (GtkBox::set_margin_end, 9)] {
                set(&content, margin);
            }
            let (face, bg) = surface::backdrop(&content, tokens::radius::BUTTON, |area| {
                let flags = area.ancestor(Button::static_type()).map_or(StateFlags::empty(), |b| b.state_flags());
                let alpha = if flags.contains(StateFlags::CHECKED) { 0.07 } else if flags.contains(StateFlags::PRELIGHT) { 0.04 } else { 0.0 };
                paint::foreground(area).with_alpha(alpha)
            });
            let tab = Button::builder().child(&face).has_frame(false).css_classes(["printer-tab"]).build();
            tab.connect_state_flags_changed(move |_, _| bg.queue_draw());
            if index == DEFAULT {
                tab.set_state_flags(StateFlags::CHECKED, false);
            }
            let (weak, pages, others) = (Rc::downgrade(self), pages.clone(), Rc::downgrade(&made));
            tab.connect_clicked(move |tab| {
                let (Some(me), Some(others)) = (weak.upgrade(), others.upgrade()) else { return };
                others.borrow().iter().for_each(|b| b.unset_state_flags(StateFlags::CHECKED));
                tab.set_state_flags(StateFlags::CHECKED, false);
                pages.set_visible_child_name(&index.to_string());
                me.show_tab(index);
            });
            tabs.append(&tab);
            made.borrow_mut().push(tab);
        }
        let header = column(0);
        header.append(&bar);
        header.append(&tabs);
        header.append(&gtk4::Separator::new(Orientation::Horizontal));
        // Las pestañas viven lo que la cabecera.
        header.connect_destroy(move |_| made.borrow_mut().clear());
        self.window.set_titlebar(Some(&WindowHandle::builder().child(&header).build()));
    }

    /// Conecta `signal` a un método sin que la ventana se mantenga viva a sí misma.
    fn on(self: &Rc<Self>, f: impl Fn(&Rc<Self>) + 'static) -> impl Fn() + 'static {
        let weak: Weak<Self> = Rc::downgrade(self);
        move || {
            if let Some(me) = weak.upgrade() {
                f(&me);
            }
        }
    }

    fn connect(self: &Rc<Self>, connect: &Button, install: &Button) {
        let f = self.on(|me| me.fill_table());
        self.search.connect_search_changed(move |_| f());
        let f = self.on(|me| me.device_chosen());
        self.table.list.connect_selected_rows_changed(move |_| f());
        let f = self.on(|me| {
            if me.add.is_sensitive() {
                me.start_adding();
            }
        });
        let f = Rc::new(f);
        for entry in [&self.name, &self.location, &self.address, &self.queue] {
            let f = f.clone();
            entry.connect_activate(move |_| f());
        }
        self.add.connect_clicked(move |_| f());

        for entry in [&self.address, &self.queue] {
            let f = self.on(|me| me.address_changed());
            entry.connect_changed(move |_| f());
        }
        let f = self.on(|me| me.address_changed());
        self.protocol.connect_changed(move |_| f());

        let f = self.on(|me| {
            if !me.writing.get() {
                me.own_name.set(!me.name.text().trim().is_empty());
            }
            me.refresh_add();
        });
        self.name.connect_changed(move |_| f());
        let f = self.on(|me| {
            if !me.writing.get() {
                me.own_location.set(!me.location.text().trim().is_empty());
            }
        });
        self.location.connect_changed(move |_| f());

        let f = self.on(|me| me.open_computer(me.computer.text().trim(), None));
        self.computer.connect_activate(move |_| f());
        let f = self.on(|me| {
            let Some(row) = me.computers.list.selected_row() else { return };
            let name = me.found.borrow().get(row.index() as usize).cloned();
            if let Some(name) = name {
                me.computer.set_text(&name);
                me.open_computer(&name, None);
            }
        });
        self.computers.list.connect_selected_rows_changed(move |_| f());
        let f = self.on(|me| me.share_chosen());
        self.shares.list.connect_selected_rows_changed(move |_| f());
        let f = Rc::new(self.on(|me| {
            let login = (me.user.text().trim().to_string(), me.password.text().to_string());
            me.open_computer(me.computer.text().trim(), Some(login));
        }));
        let on_enter = f.clone();
        self.password.connect_activate(move |_| on_enter());
        connect.connect_clicked(move |_| f());
        let f = self.on(|me| {
            me.set_busy(true, t("settings_printers.installing"));
            let done = Rc::downgrade(me);
            in_background(cups::install_windows_client, move |outcome| {
                let Some(me) = done.upgrade() else { return };
                me.set_busy(false, "");
                match outcome {
                    Ok(()) => {
                        me.windows.set_visible_child_name("browse");
                        me.find_computers();
                    }
                    Err(Failure::Message(text)) => me.show_error(&text),
                    Err(_) => {}
                }
            });
        });
        install.connect_clicked(move |_| f());
    }

    fn show_tab(self: &Rc<Self>, index: usize) {
        self.mode.set(index);
        self.show_status("");
        match index {
            DEFAULT => self.device_chosen(),
            IP => {
                self.address.grab_focus();
                self.address_changed();
            }
            _ => {
                self.share_chosen();
                if self.found.borrow().is_empty() && cups::has_windows_client() {
                    self.find_computers();
                }
            }
        }
    }

    // ---- Predeterminado ----

    fn search_devices(self: &Rc<Self>) {
        self.spinner.set_visible(true);
        self.spinner.set_spinning(true);
        let weak = Rc::downgrade(self);
        in_background(cups::devices, move |devices| {
            let Some(me) = weak.upgrade() else { return };
            if !me.busy.get() {
                me.spinner.set_visible(false);
                me.spinner.set_spinning(false);
            }
            if *me.devices.borrow() != devices {
                *me.devices.borrow_mut() = devices;
                me.fill_table();
            }
            let again = Rc::downgrade(&me);
            glib::timeout_add_local_once(SEARCH_EVERY, move || {
                if let Some(me) = again.upgrade() {
                    // Mientras se agrega una, CUPS ya está ocupado.
                    if me.busy.get() || me.mode.get() != DEFAULT {
                        me.wait_and_search();
                    } else {
                        me.search_devices();
                    }
                }
            });
        });
    }

    fn wait_and_search(self: &Rc<Self>) {
        let f = self.on(|me| if me.busy.get() || me.mode.get() != DEFAULT { me.wait_and_search() } else { me.search_devices() });
        glib::timeout_add_local_once(Duration::from_secs(2), f);
    }

    fn fill_table(self: &Rc<Self>) {
        let wanted = self.search.text().trim().to_lowercase();
        let mut shown: Vec<Device> = self.devices.borrow().clone();
        shown.retain(|d| [&d.name, &d.model, &d.location].iter().any(|text| text.to_lowercase().contains(&wanted)));
        shown.sort_by_key(|d| (if self.by_kind.get() { kind_name(d.kind).to_string() } else { String::new() }, d.name.to_lowercase()));
        if self.descending.get() {
            shown.reverse();
        }
        self.filling.set(true);
        self.table.set_rows(
            shown
                .iter()
                .map(|device| {
                    let row = list_row(None, &device.name, ROW_HEIGHT);
                    if !device.model.is_empty() && device.model != device.name {
                        row.set_tooltip_text(Some(&device.model));
                    }
                    row.append(&Label::builder().label(kind_name(device.kind)).css_classes(["mui-row-title"]).xalign(0.0).width_request(KIND_WIDTH - 2 * INSET).build());
                    row
                })
                .collect(),
        );
        let chosen = self.chosen.borrow().clone();
        if let Some(index) = shown.iter().position(|d| Some(&d.uri) == chosen.as_ref()) {
            self.table.list.select_row(self.table.list.row_at_index(index as i32).as_ref());
        }
        *self.shown.borrow_mut() = shown;
        self.filling.set(false);
        self.device_chosen();
    }

    fn device_chosen(self: &Rc<Self>) {
        if self.filling.get() || self.mode.get() != DEFAULT {
            return;
        }
        let device = self.table.list.selected_row().and_then(|row| self.shown.borrow().get(row.index() as usize).cloned());
        *self.chosen.borrow_mut() = device.as_ref().map(|d| d.uri.clone());
        self.set_target(device.map(|d| Target { uri: d.uri, name: d.name, location: d.location, model: d.model, asks_password: false }));
    }

    // ---- IP ----

    fn address_changed(self: &Rc<Self>) {
        if self.mode.get() != IP {
            return;
        }
        let protocol = Protocol::ALL[self.protocol.selected() as usize];
        // AirPrint siempre usa la misma cola, y Jetdirect no tiene.
        self.queue.set_sensitive(matches!(protocol, Protocol::Ipp | Protocol::Lpd));
        let address = self.address.text();
        let uri = cups::ip_uri(&address, protocol, &self.queue.text());
        let turn = self.typed.get().wrapping_add(1);
        self.typed.set(turn);
        self.hint.set_label(t(match (&uri, address.trim().is_empty()) {
            (_, true) => "settings_printers.address_hint",
            (None, _) => "settings_printers.address_bad",
            (Some(_), _) => "settings_printers.address_checking",
        }));
        self.set_target(uri.clone().map(|uri| Target { uri, name: address.trim().to_string(), ..Target::default() }));
        let Some(uri) = uri else { return };
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(TYPING, move || {
            if weak.upgrade().is_none_or(|me| me.typed.get() != turn) {
                return;
            }
            in_background(
                move || cups::responds(&uri),
                move |responds| {
                    if let Some(me) = weak.upgrade().filter(|me| me.typed.get() == turn) {
                        me.hint.set_label(t(if responds { "settings_printers.address_ok" } else { "settings_printers.address_silent" }));
                    }
                },
            );
        });
    }

    // ---- Windows ----

    /// Los equipos que se anuncian en la red, como los enseña el sistema de archivos virtual.
    fn find_computers(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let root = gio::File::for_uri("network:///");
            let flags = gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS;
            let Ok(children) = root.enumerate_children_future("standard::target-uri", flags, glib::Priority::DEFAULT).await else { return };
            let mut found: Vec<String> = Vec::new();
            while let Ok(infos) = children.next_files_future(32, glib::Priority::DEFAULT).await {
                if infos.is_empty() {
                    break;
                }
                found.extend(infos.iter().filter_map(|info| computer_of(&info.attribute_string("standard::target-uri")?)));
            }
            found.sort_by_key(|name| name.to_lowercase());
            found.dedup();
            let Some(me) = weak.upgrade() else { return };
            let icon = || Image::builder().icon_name("computer-symbolic").pixel_size(14).build();
            me.computers.set_rows(found.iter().map(|name| list_row(Some(&icon()), name, ROW_HEIGHT)).collect());
            *me.found.borrow_mut() = found;
        });
    }

    fn open_computer(self: &Rc<Self>, computer: &str, login: Option<(String, String)>) {
        if computer.is_empty() || self.busy.get() {
            return;
        }
        let (computer, with_login) = (computer.to_string(), login.is_some());
        *self.connected.borrow_mut() = None;
        self.show_shares(Vec::new());
        self.show_note(&tf("settings_printers.connecting", &[("name", &computer)]));
        let (weak, name) = (Rc::downgrade(self), computer.clone());
        in_background(
            move || cups::windows_printers(&computer, login.as_ref().map(|(user, password)| (user.as_str(), password.as_str()))),
            move |result| {
                // Mientras tanto se pudo escribir otro equipo.
                let Some(me) = weak.upgrade().filter(|me| me.computer.text().trim() == name) else { return };
                me.password.set_text("");
                match result {
                    Ok(shares) if shares.is_empty() => me.show_note(&tf("settings_printers.no_shares", &[("name", &name)])),
                    Ok(shares) => {
                        *me.connected.borrow_mut() = Some((name, with_login));
                        me.show_shares(shares);
                        me.share_pages.set_visible_child_name("list");
                    }
                    Err(SharesError::NeedsPassword) => {
                        me.show_status(if with_login { t("settings_printers.login_bad") } else { "" });
                        me.share_pages.set_visible_child_name("login");
                        me.user.grab_focus();
                    }
                    Err(SharesError::Unreachable) => me.show_note(&tf("settings_printers.computer_silent", &[("name", &name)])),
                    Err(SharesError::Message(text)) => me.show_note(&text),
                }
            },
        );
    }

    fn show_note(&self, text: &str) {
        self.show_status("");
        self.share_note.set_label(text);
        self.share_pages.set_visible_child_name("note");
    }

    fn show_shares(self: &Rc<Self>, shares: Vec<Share>) {
        let icon = || Image::builder().icon_name("printer-symbolic").pixel_size(14).build();
        self.shares.set_rows(
            shares
                .iter()
                .map(|share| {
                    let row = list_row(Some(&icon()), &share.name, ROW_HEIGHT);
                    row.append(&Label::builder().label(&share.comment).css_classes(["mui-row-subtitle"]).ellipsize(gtk4::pango::EllipsizeMode::End).build());
                    row
                })
                .collect(),
        );
        *self.shared.borrow_mut() = shares;
        self.share_chosen();
    }

    fn share_chosen(self: &Rc<Self>) {
        if self.mode.get() != WINDOWS {
            return;
        }
        let share = self.shares.list.selected_row().and_then(|row| self.shared.borrow().get(row.index() as usize).cloned());
        let connected = self.connected.borrow().clone();
        self.set_target(share.zip(connected).map(|(share, (computer, with_login))| Target {
            uri: cups::windows_uri(&computer, &share.name),
            name: if share.comment.is_empty() { share.name } else { share.comment },
            location: computer,
            model: String::new(),
            asks_password: with_login,
        }));
    }

    // ---- Abajo ----

    fn set_target(self: &Rc<Self>, target: Option<Target>) {
        if *self.target.borrow() == target {
            return self.refresh_add();
        }
        let same_printer = matches!((&*self.target.borrow(), &target), (Some(old), Some(new)) if old.uri == new.uri);
        let text = |get: fn(&Target) -> &String| target.as_ref().map(get).cloned().unwrap_or_default();
        self.writing.set(true);
        if !self.own_name.get() {
            self.name.set_text(&text(|t| &t.name));
        }
        if !self.own_location.get() {
            self.location.set_text(&text(|t| &t.location));
        }
        self.writing.set(false);
        *self.target.borrow_mut() = target;
        if !same_printer {
            *self.unencrypted.borrow_mut() = None;
            self.show_status("");
            self.fill_drivers();
        }
        self.refresh_add();
    }

    /// Opciones de «Uso» para la impresora elegida: sin controlador si habla IPP, el suyo si CUPS lo tiene,
    /// los genéricos y la lista completa.
    fn fill_drivers(self: &Rc<Self>) {
        let target = self.target.borrow().clone();
        let Some(target) = target else {
            self.driver.set_items(vec![String::new()], 0);
            self.driver.set_actions(Vec::new());
            self.driver.set_sensitive(false);
            self.driver_ids.borrow_mut().clear();
            return;
        };
        let drivers = self.drivers.borrow();
        let mut options: Vec<(String, String)> = Vec::new();
        if cups::is_ipp(&target.uri) {
            options.push((cups::DRIVERLESS.into(), t("settings_printers.driver_airprint").into()));
        }
        if let Some(driver) = cups::best_driver(&target.model, &drivers) {
            options.push((driver.id.clone(), driver.name.clone()));
        }
        options.push((cups::GENERIC_POSTSCRIPT.into(), t("settings_printers.driver_postscript").into()));
        options.push((cups::GENERIC_PCL.into(), t("settings_printers.driver_pcl").into()));
        let (ids, names): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        *self.driver_ids.borrow_mut() = ids;
        self.driver.set_items(names, 0);
        self.driver.set_actions(vec![SelectAction {
            label: t("settings_printers.driver_choose").to_string(),
            enabled: !drivers.is_empty(),
            on_activate: Rc::new(self.on(|me| me.choose_driver())),
        }]);
        self.driver.set_sensitive(true);
    }

    /// Ventana con todos los controladores de CUPS y un buscador.
    fn choose_driver(self: &Rc<Self>) {
        let dialog = Window::builder()
            .title(t("settings_printers.driver_title"))
            .transient_for(&self.window)
            .destroy_with_parent(true)
            .modal(true)
            .default_width(460)
            .default_height(420)
            .css_classes(["printer-add"])
            .build();
        let bar = CenterBox::builder().height_request(38).build();
        bar.set_start_widget(Some(&traffic_lights(Lights::CloseWithDimmed)));
        bar.set_center_widget(Some(&Label::builder().label(t("settings_printers.driver_title")).css_classes(["printer-add-title"]).build()));
        dialog.set_titlebar(Some(&WindowHandle::builder().child(&bar).build()));
        let search = SearchEntry::builder().placeholder_text(t("settings_printers.search")).css_classes(["sharing-search"]).hexpand(true).build();
        let list = Rc::new(plain_list(240, None));
        let buttons = GtkBox::builder().spacing(10).halign(Align::End).build();
        let (cancel_wrap, cancel) = button::pill(t("common.cancel"), surface::Pill::Soft);
        let (ok_wrap, ok) = button::pill(t("settings_printers.driver_use"), surface::Pill::Accent);
        ok.set_sensitive(false);
        for (wrap, button) in [(&cancel_wrap, &cancel), (&ok_wrap, &ok)] {
            button.set_width_request(76);
            buttons.append(wrap);
        }
        let body = column(12);
        body.set_margin_top(6);
        for (set, margin) in [(GtkBox::set_margin_bottom as fn(&GtkBox, i32), 14), (GtkBox::set_margin_start, 18), (GtkBox::set_margin_end, 18)] {
            set(&body, margin);
        }
        body.append(&glass::input_shell(&search, 26, None));
        body.append(&list.root);
        body.append(&buttons);
        dialog.set_child(Some(&body));
        modal::keys(&dialog, Some(&ok));

        let all = self.drivers.borrow().clone();
        let shown: Rc<RefCell<Vec<Driver>>> = Rc::default();
        let fill = {
            let (list, shown, search) = (list.clone(), shown.clone(), search.clone());
            move || {
                let wanted = search.text().to_lowercase();
                let words: Vec<&str> = wanted.split_whitespace().collect();
                let found: Vec<Driver> = all.iter().filter(|d| words.iter().all(|w| d.name.to_lowercase().contains(w))).cloned().collect();
                list.set_rows(found.iter().map(|d| list_row(None, &d.name, ROW_HEIGHT)).collect());
                *shown.borrow_mut() = found;
            }
        };
        fill();
        search.connect_search_changed(move |_| fill());
        let enable = ok.clone();
        list.list.connect_selected_rows_changed(move |list| enable.set_sensitive(list.selected_row().is_some()));
        let close = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = close.upgrade() {
                dialog.close();
            }
        });
        let (weak, close, rows) = (Rc::downgrade(self), dialog.downgrade(), list.list.downgrade());
        ok.connect_clicked(move |_| {
            let (Some(me), Some(dialog), Some(rows)) = (weak.upgrade(), close.upgrade(), rows.upgrade()) else { return };
            let picked = rows.selected_row().and_then(|row| shown.borrow().get(row.index() as usize).cloned());
            if let Some(driver) = picked {
                me.use_driver(driver);
            }
            dialog.close();
        });
        dialog.present();
        search.grab_focus();
    }

    /// Pone `driver` entre las opciones, si no estaba, y lo elige.
    fn use_driver(&self, driver: Driver) {
        let mut ids = self.driver_ids.borrow_mut();
        let index = ids.iter().position(|id| *id == driver.id).unwrap_or_else(|| {
            ids.push(driver.id.clone());
            ids.len() - 1
        });
        let mut names = vec![String::new(); ids.len()];
        for (name, id) in names.iter_mut().zip(ids.iter()) {
            *name = match id.as_str() {
                cups::DRIVERLESS => t("settings_printers.driver_airprint").to_string(),
                cups::GENERIC_POSTSCRIPT => t("settings_printers.driver_postscript").to_string(),
                cups::GENERIC_PCL => t("settings_printers.driver_pcl").to_string(),
                id => self.drivers.borrow().iter().find(|d| d.id == id).map(|d| d.name.clone()).unwrap_or_default(),
            };
        }
        self.driver.set_items(names, index as u32);
    }

    fn refresh_add(&self) {
        let ready = self.target.borrow().is_some() && !self.name.text().trim().is_empty() && !self.busy.get();
        self.add.set_sensitive(ready);
    }

    fn show_status(&self, text: &str) {
        self.status.remove_css_class("printer-error");
        self.status.set_label(text);
        self.status.set_tooltip_text((!text.is_empty()).then_some(text));
    }

    fn show_error(&self, text: &str) {
        self.show_status(text);
        self.status.add_css_class("printer-error");
    }

    fn set_busy(&self, busy: bool, text: &str) {
        self.busy.set(busy);
        self.show_status(text);
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
        if let Some(body) = self.window.child() {
            body.set_sensitive(!busy);
        }
        self.refresh_add();
    }

    fn start_adding(self: &Rc<Self>) {
        let Some(target) = self.target.borrow().clone() else { return };
        let Some(driver) = self.driver_ids.borrow().get(self.driver.selected() as usize).cloned() else { return };
        let uri = self.unencrypted.borrow().clone().unwrap_or_else(|| target.uri.clone());
        let name = self.name.text().trim().to_string();
        let new = NewPrinter {
            name: name.clone(),
            location: self.location.text().trim().to_string(),
            uri: uri.clone(),
            driver,
            asks_password: target.asks_password,
            paper: PrintersConfig::load().default_paper_size,
        };
        self.set_busy(true, &tf("settings_printers.adding", &[("name", &name)]));
        let weak = Rc::downgrade(self);
        // Lo que se avisa al panel no depende de que la ventana siga abierta.
        let on_added = self.on_added.clone();
        in_background(
            move || cups::add(&new),
            move |outcome| {
                if outcome.is_ok() {
                    on_added();
                }
                let Some(me) = weak.upgrade() else { return };
                me.set_busy(false, "");
                match outcome {
                    Ok(()) => me.window.close(),
                    Err(Failure::Message(text)) => match cups::without_encryption(&uri) {
                        // Muchas impresoras anuncian un cifrado que no funciona. Que lo decida quien la agrega.
                        Some(plain) if cups::is_encryption_failure(&text) => {
                            *me.unencrypted.borrow_mut() = Some(plain);
                            me.show_error(t("settings_printers.no_encryption"));
                        }
                        _ => me.show_error(&tf("settings_printers.add_failed", &[("error", &text)])),
                    },
                    Err(_) => {}
                }
            },
        );
    }
}

/// `smb://PC-DE-ANA:445/` → `PC-DE-ANA`; lo que no sea un equipo con Windows, nada.
fn computer_of(uri: &str) -> Option<String> {
    let host = uri.strip_prefix("smb://")?.split('/').next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = host.split(':').next()?;
    cups::is_computer(host).then(|| host.to_string())
}

#[cfg(test)]
mod tests {
    use super::computer_of;

    #[test]
    fn only_windows_computers_are_listed() {
        assert_eq!(computer_of("smb://PC-DE-ANA/").as_deref(), Some("PC-DE-ANA"));
        assert_eq!(computer_of("smb://ana@nas.local:445/").as_deref(), Some("nas.local"));
        assert_eq!(computer_of("smb:///"), None);
        assert_eq!(computer_of("sftp://nas.local/"), None);
    }
}
