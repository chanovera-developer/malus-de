//! Las hojas ⓘ de Compartir, una por servicio, y las que salen de ellas («Opciones…»).
//!
//! Lo que funciona: las carpetas y su permiso, la contraseña de Samba, SSH, las impresoras, la red
//! Wi-Fi que comparte Internet y el nombre del equipo. Lo demás está dibujado como en macOS pero no se
//! puede tocar, con la etiqueta «por implementar» en la cabecera (el servicio entero) o junto a la
//! opción.
//!
//! Los cambios en las carpetas se aplican con «Listo», para pedir la contraseña de administrador
//! una sola vez.

use crate::mac_dialogs::show_mac_alert;
use crate::sharing::{self, Status};
use crate::sharing_pane::{in_background, user, Kind, OpenSheet, Pane};
use crate::sharing_sheets::{
    access_card, heading, inert_check, inert_row, inert_switch, list_row, note, pending, plain_header, popup_button,
    rows, select_row, separator, service_header, show_picker, title, who_icon, ListCard, ListOptions, Sheet, Who, INSET,
};
use crate::vpn_l2tp::field_row;
use gtk4::prelude::*;
use gtk4::{gio, glib, Align, ApplicationWindow, Box as GtkBox, Entry, Grid, Image, Label, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{field, list, range, surface};
use std::rc::Rc;

/// Ancho de las hojas de macOS: la normal y la de dos columnas.
const WIDTH: i32 = 549;
const WIDE: i32 = 672;

fn vertical(spacing: i32) -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).spacing(spacing).build()
}

/// Columna con título y lista, para las hojas anchas.
fn list_column(text: &str, list: &ListCard, width: i32) -> GtkBox {
    let column = vertical(10);
    column.set_width_request(width);
    // Las tarjetas se ensanchan: sin esto las dos columnas saldrían iguales.
    column.set_hexpand(false);
    column.append(&heading(text));
    column.append(&list.root);
    column
}

fn folder_icon(path: &std::path::Path) -> Image {
    let icon = gio::ThemedIcon::new("folder");
    let image = Image::builder().gicon(&icon).pixel_size(18).build();
    malus_de_ui::folder_icon::apply_tinted_folder_icon_for_path(&image, path, icon.upcast_ref(), 18);
    image
}

/// «título … valor», donde el valor se copia con un clic.
fn copy_row(text: &str) -> (GtkBox, Label) {
    let label = Label::builder().css_classes(["mui-row-value"]).ellipsize(gtk4::pango::EllipsizeMode::Middle).xalign(1.0).build();
    let value = label.downgrade();
    let copy = list::copy_on_click(&label, t("settings_general.sharing_copied"), move || {
        if let (Some(display), Some(value)) = (gtk4::gdk::Display::default(), value.upgrade()) {
            display.clipboard().set_text(&value.label());
        }
    });
    copy.set_tooltip_text(Some(t("settings_general.sharing_copy")));
    (list::row(text, None, &copy), label)
}

impl Pane {
    pub(crate) fn open_details(self: &Rc<Self>, kind: Kind) {
        let pane = self.clone();
        match kind {
            Kind::Files => self.show_files(),
            Kind::Media => self.show_media(),
            Kind::Screen => self.show_screen(),
            Kind::Cache => self.show_cache(),
            Kind::Bluetooth => self.show_bluetooth(),
            Kind::Printers => in_background(sharing::printers, move |names| pane.show_printers(&names)),
            Kind::Internet => in_background(sharing::load_hotspot, move |hotspot| pane.show_internet(hotspot)),
            Kind::Management => self.show_management(),
            Kind::Login => self.show_login(),
            Kind::Scripts => self.show_scripts(),
        }
    }

    /// Hoja de un servicio que funciona. `update` recibe el estado al abrirla y cada vez que cambie.
    fn live_sheet(self: &Rc<Self>, kind: Kind, width: i32, description: &Label) -> (Sheet, OpenSheet) {
        let sheet = Sheet::new(&self.window, kind.title(), width);
        let (state, switch) = (title(&kind.state(false)), MacSwitch::new(false));
        self.connect_switch(kind, &switch);
        sheet.body.append(&service_header(kind.icon(), &state, description, &switch, false));
        // Al cerrarla, el panel suelta sus widgets (si no se ha abierto ya otra).
        let (weak, mine) = (Rc::downgrade(self), switch.widget().downgrade());
        sheet.dialog.connect_destroy(move |_| {
            let Some(pane) = weak.upgrade() else { return };
            let current = pane.open.borrow().as_ref().map(|open| open.switch.widget().clone());
            if current.is_some() && current == mine.upgrade() {
                pane.open.replace(None);
            }
        });
        (sheet, OpenSheet { kind, state, switch, update: Box::new(|_| {}) })
    }

    fn present_live(&self, sheet: &Sheet, open: OpenSheet, update: impl Fn(&Status) + 'static) {
        self.open.replace(Some(OpenSheet { update: Box::new(update), ..open }));
        self.sync_open_sheet();
        sheet.present();
    }

    /// Hoja de un servicio por implementar, con tarjetas.
    fn inert_sheet(&self, kind: Kind, description: &str) -> Sheet {
        let sheet = Sheet::new(&self.window, kind.title(), WIDTH);
        sheet.body.append(&service_header(kind.icon(), &title(&kind.state(false)), &note(description), &inert_switch(false), true));
        sheet.help(t("settings_general.sharing_help_pending"));
        sheet
    }

    /// Botón del pie que lleva a otro panel de Ajustes.
    fn link_button(&self, sheet: &Sheet, text: &str, panel: &'static str) {
        let dialog = sheet.dialog.clone();
        sheet.left_button(text).connect_clicked(move |_| {
            crate::close_attached_modal(&dialog);
            crate::navigate_to_panel(panel);
        });
    }

    // ---- Compartir archivos ----

    fn show_files(self: &Rc<Self>) {
        if Kind::Files.is_active(&self.status.borrow()) {
            // Lo que quedara a medias la última vez: se parte de lo que se comparte de verdad.
            self.draft.replace(None);
        }
        let description = note("");
        let (sheet, open) = self.live_sheet(Kind::Files, WIDE, &description);
        let (address_row, address) = copy_row(t("settings_general.sharing_files_address"));
        let address_card = rows(&[address_row]);
        sheet.body.append(&address_card);
        sheet.body.append(&rows(&[inert_row(
            t("settings_general.sharing_full_disk"),
            Some(t("settings_general.sharing_full_disk_desc")),
            false,
            true,
        )]));

        let options = |accent, bar| ListOptions { header: None, min_height: 145, accent, selectable: accent, bar: Some(bar) };
        let folders = Rc::new(ListCard::new(options(true, false)));
        let people = Rc::new(ListCard::new(options(false, true)));
        let columns = GtkBox::builder().spacing(20).margin_top(8).build();
        columns.append(&list_column(t("settings_general.sharing_files_folders"), &folders, 273));
        let right = list_column(t("settings_general.sharing_users"), &people, 0);
        right.set_hexpand(true);
        columns.append(&right);
        sheet.body.append(&columns);

        let selected = {
            let list = folders.list.downgrade();
            move || list.upgrade()?.selected_row().map(|row| row.index() as usize)
        };
        // Los usuarios son los de la carpeta elegida: su dueño, y nadie más.
        let show_people = Rc::new({
            let (pane, people, selected) = (Rc::downgrade(self), people.clone(), selected.clone());
            move || {
                let Some(pane) = pane.upgrade() else { return };
                let share = selected().and_then(|i| Some((i, pane.shares().get(i)?.clone())));
                let Some((index, share)) = share else { return people.set_rows(Vec::new()) };
                let access = [
                    t("settings_general.sharing_files_read_write"),
                    t("settings_general.sharing_files_read_only"),
                    t("settings_general.sharing_no_access"),
                ];
                let owner_name = crate::users_pane::login_accounts().into_iter().find(|(user, _)| *user == share.owner);
                let owner_name = owner_name.map(|(_, full)| full).filter(|full| !full.is_empty()).unwrap_or(share.owner);
                let owner = list_row(Some(&who_icon(Who::User)), &owner_name, 32);
                let weak = Rc::downgrade(&pane);
                let (popup, _) = popup_button(&access[..2], u32::from(!share.writable), 146, move |choice| {
                    let Some(pane) = weak.upgrade() else { return };
                    let mut shares = pane.shares();
                    if let Some(share) = shares.get_mut(index) {
                        share.writable = choice == 0;
                    }
                    pane.draft.replace(Some(shares));
                });
                owner.append(&popup);
                let everyone = list_row(Some(&who_icon(Who::Everyone)), t("settings_general.sharing_everyone"), 32);
                let (popup, button) = popup_button(&access, 2, 146, |_| {});
                button.set_sensitive(false);
                everyone.append(&popup);
                people.set_rows(vec![owner, everyone]);
            }
        });
        // Con el servicio activado siempre queda una carpeta: para no compartir ninguna está el
        // interruptor.
        let show_remove = Rc::new({
            let (pane, folders, selected) = (Rc::downgrade(self), Rc::downgrade(&folders), selected.clone());
            move || {
                let (Some(pane), Some(folders)) = (pane.upgrade(), folders.upgrade()) else { return };
                let least = usize::from(Kind::Files.is_active(&pane.status.borrow()));
                folders.remove.set_sensitive(selected().is_some() && pane.shares().len() > least);
            }
        });
        let show_folders = Rc::new({
            let (pane, folders) = (Rc::downgrade(self), Rc::downgrade(&folders));
            move |select: usize| {
                let (Some(pane), Some(folders)) = (pane.upgrade(), folders.upgrade()) else { return };
                let shares = pane.shares();
                folders.set_rows(
                    shares
                        .iter()
                        .map(|share| {
                            let row = list_row(Some(&folder_icon(&share.path)), &share.name, 29);
                            row.set_tooltip_text(Some(&share.path.to_string_lossy()));
                            row
                        })
                        .collect(),
                );
                let row = folders.list.row_at_index(select.min(shares.len().saturating_sub(1)) as i32);
                folders.list.select_row(row.as_ref());
            }
        });
        {
            let show_remove = show_remove.clone();
            folders.list.connect_row_selected(move |_, _| {
                show_people();
                show_remove();
            });
        }
        show_folders(0);

        {
            let (pane, show_folders) = (Rc::downgrade(self), show_folders.clone());
            folders.add.connect_clicked(move |_| {
                let Some(pane) = pane.upgrade() else { return };
                let request = malus_de_common::file_chooser::ChooserRequest::open_folder(t("settings_general.sharing_files_choose"))
                    .accept_label(t("settings_general.sharing_files_choose_btn"))
                    .folder(Some(glib::home_dir()));
                let (window, show_folders) = (pane.window.clone(), show_folders.clone());
                malus_de_ui::file_chooser::choose(Some(window.upcast_ref()), request, move |paths| {
                    let Some(path) = paths.into_iter().next() else { return };
                    let mut shares = pane.shares();
                    match sharing::new_share(&path, &glib::home_dir(), &user(), &shares) {
                        Ok(share) => {
                            shares.push(share);
                            let last = shares.len() - 1;
                            pane.draft.replace(Some(shares));
                            show_folders(last);
                        }
                        Err(message) => show_mac_alert(&pane.window, t("settings_general.sharing_files_err_title"), &message),
                    }
                });
            });
        }
        {
            let (pane, show_remove) = (Rc::downgrade(self), show_remove.clone());
            folders.remove.connect_clicked(move |_| {
                let (Some(pane), Some(index)) = (pane.upgrade(), selected()) else { return };
                let mut shares = pane.shares();
                if index < shares.len() {
                    shares.remove(index);
                    pane.draft.replace(Some(shares));
                    show_folders(index);
                    show_remove();
                }
            });
        }
        {
            let window = self.window.clone();
            people.add.connect_clicked(move |_| show_picker(&window, &[], true));
        }

        sheet.help(t("settings_general.sharing_help_files"));
        let weak = Rc::downgrade(self);
        sheet.left_button(t("settings_general.sharing_options")).connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.show_files_options();
            }
        });
        let (weak, dialog) = (Rc::downgrade(self), sheet.dialog.clone());
        sheet.button(t("settings_general.sharing_done"), surface::Pill::Accent).connect_clicked(move |_| {
            crate::close_attached_modal(&dialog);
            let Some(pane) = weak.upgrade() else { return };
            let (active, saved) = {
                let status = pane.status.borrow();
                (Kind::Files.is_active(&status), status.shares.clone())
            };
            let shares = pane.shares();
            if active && !shares.is_empty() && shares != saved {
                pane.start_files(shares);
            }
        });
        self.present_live(&sheet, open, move |status| {
            let active = Kind::Files.is_active(status);
            address_card.set_visible(active);
            address.set_label(&format!("smb://{}", status.address));
            description.set_label(t(if active {
                "settings_general.sharing_files_on_desc"
            } else {
                "settings_general.sharing_files_off_desc"
            }));
            show_remove();
            // La lista vive mientras la hoja esté abierta.
            let _ = &folders;
        });
    }

    fn show_files_options(self: &Rc<Self>) {
        let sheet = Sheet::plain(&self.window, t("settings_general.sharing_options"), 480);
        sheet.body.append(&heading(t("settings_general.sharing_smb_title")));
        let connected = pending();
        sheet.body.append(&rows(&[
            // Samba es la única forma de compartir carpetas: no se puede quitar.
            inert_row(t("settings_general.sharing_smb_use"), None, true, false),
            list::row(t("settings_general.sharing_smb_connected"), None, &connected),
        ]));
        let windows = heading(t("settings_general.sharing_windows_title"));
        windows.set_margin_top(10);
        sheet.body.append(&windows);
        let text = note(t("settings_general.sharing_windows_desc"));
        text.set_margin_start(INSET);
        text.set_margin_end(INSET);
        sheet.body.append(&text);

        let columns = |first: &gtk4::Widget, second: &str| {
            let row = GtkBox::builder().height_request(28).margin_start(12).margin_end(12).build();
            first.set_size_request(72, -1);
            row.append(first);
            row.append(&title(second));
            row
        };
        let head = columns(title(t("settings_general.sharing_windows_on")).upcast_ref(), t("settings_general.sharing_windows_account"));
        head.add_css_class("sharing-table-head");
        let table = ListCard::new(ListOptions { header: Some(&head), min_height: 87, accent: false, selectable: false, bar: None });
        // Samba solo guarda la contraseña de quien comparte.
        let known = self.has_files_password();
        table.set_rows(vec![columns(inert_check("", known).upcast_ref(), &user())]);
        sheet.body.append(&table.root);

        let change = sheet.left_button(t("settings_general.sharing_files_change_password"));
        change.set_sensitive(known && Kind::Files.is_active(&self.status.borrow()));
        let weak = Rc::downgrade(self);
        change.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                let saved = pane.status.borrow().shares.clone();
                pane.ask_password(saved);
            }
        });
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        sheet.present();
    }

    // ---- Compartir contenido ----

    fn show_media(&self) {
        let sheet = Sheet::new(&self.window, Kind::Media.title(), 474);
        sheet.body.append(&plain_header(&Kind::Media.state(false)));
        sheet.body.append(&title(t("settings_general.sharing_media_desc")));

        let name_row = GtkBox::builder().spacing(4).build();
        name_row.append(&title(t("settings_general.sharing_media_library")));
        let library = tf("settings_general.sharing_media_library_of", &[("name", &glib::real_name().to_string_lossy())]);
        let entry = Entry::builder().text(&library).hexpand(true).sensitive(false).css_classes(["sharing-entry"]).build();
        name_row.append(&field::wrap(&entry, Some(malus_de_ui::tokens::radius::FIELD)));
        sheet.body.append(&name_row);
        let line = || {
            let line = separator();
            line.set_margin_top(6);
            line.set_margin_bottom(2);
            line
        };
        sheet.body.append(&line());

        sheet.body.append(&inert_check(t("settings_general.sharing_media_home"), false));
        let sub = vertical(8);
        sub.set_margin_start(22);
        sub.append(&title(t("settings_general.sharing_media_home_desc")));
        sub.append(&inert_check(t("settings_general.sharing_media_counters"), false));
        let photos = GtkBox::builder().spacing(8).build();
        let check = inert_check(t("settings_general.sharing_media_photos"), false);
        check.set_hexpand(true);
        photos.append(&check);
        let (choose, choose_btn) = malus_de_ui::button::pill(t("settings_general.sharing_media_choose"), surface::Pill::Soft);
        choose_btn.add_css_class("sharing-button");
        choose_btn.set_sensitive(false);
        photos.append(&choose);
        sub.append(&photos);
        sheet.body.append(&sub);
        sheet.body.append(&line());

        let guests = GtkBox::builder().spacing(8).build();
        let check = inert_check(t("settings_general.sharing_media_guests"), false);
        check.set_hexpand(true);
        guests.append(&check);
        let (wrap, options) = malus_de_ui::button::pill(t("settings_general.sharing_options"), surface::Pill::Soft);
        options.add_css_class("sharing-button");
        let window = self.window.clone();
        options.connect_clicked(move |_| show_media_options(&window));
        guests.append(&wrap);
        sheet.body.append(&guests);

        sheet.help(t("settings_general.sharing_help_pending"));
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        sheet.present();
    }

    // ---- Compartir pantalla y administración remota ----

    fn screen_control_rows(&self) -> Vec<GtkBox> {
        vec![
            inert_row(t("settings_general.sharing_screen_ask"), None, false, false),
            inert_row(t("settings_general.sharing_screen_vnc"), None, false, false),
            list::value_row(t("settings_general.sharing_internet_password"), "••••••••").0,
        ]
    }

    fn show_screen(&self) {
        let sheet = self.inert_sheet(Kind::Screen, t("settings_general.sharing_screen_desc"));
        sheet.body.append(&rows(&self.screen_control_rows()));
        sheet.body.append(&access_card(&self.window, false, false, false));
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        sheet.present();
    }

    fn show_management(&self) {
        let sheet = self.inert_sheet(Kind::Management, t("settings_general.sharing_mgmt_desc"));
        let mut options = vec![inert_row(t("settings_general.sharing_mgmt_menubar"), None, false, false)];
        options.extend(self.screen_control_rows());
        sheet.body.append(&rows(&options));
        sheet.body.append(&access_card(&self.window, true, false, false));
        let (wrap, button) = malus_de_ui::button::pill(t("settings_general.sharing_options"), surface::Pill::Soft);
        button.add_css_class("sharing-button");
        wrap.set_halign(Align::End);
        let window = self.window.clone();
        button.connect_clicked(move |_| show_management_options(&window));
        sheet.body.append(&wrap);
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        sheet.present();
    }

    fn show_scripts(&self) {
        let sheet = self.inert_sheet(Kind::Scripts, t("settings_general.sharing_scripts_desc"));
        sheet.body.append(&access_card(&self.window, false, false, true));
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        sheet.present();
    }

    // ---- Contenido en caché ----

    fn show_cache(&self) {
        let sheet = Sheet::new(&self.window, Kind::Cache.title(), 555);
        sheet.body.append(&plain_header(&Kind::Cache.state(false)));
        let small = |text: &str| {
            let label = note(text);
            label.add_css_class("sharing-plain-note");
            label
        };
        sheet.body.append(&small(t("settings_general.sharing_cache_desc")));

        let grid = form_grid();
        grid.set_margin_top(6);
        let (popup, button) = popup_button(&[t("settings_general.sharing_cache_all")], 0, 211, |_| {});
        button.set_sensitive(false);
        popup.set_halign(Align::Start);
        attach(&grid, 0, t("settings_general.sharing_cache_label"), &popup);
        grid.attach(&small(t("settings_general.sharing_cache_all_desc")), 1, 1, 1, 1);
        let internet = inert_check(t("settings_general.sharing_cache_internet"), false);
        internet.set_margin_top(12);
        attach(&grid, 2, t("settings_general.sharing_cache_share"), &internet);
        grid.attach(&small(t("settings_general.sharing_cache_internet_desc")), 1, 3, 1, 1);
        sheet.body.append(&grid);

        let (wrap, options) = malus_de_ui::button::pill(t("settings_general.sharing_options"), surface::Pill::Soft);
        options.add_css_class("sharing-button");
        wrap.set_halign(Align::End);
        wrap.set_margin_top(56);
        let window = self.window.clone();
        options.connect_clicked(move |_| show_cache_options(&window));
        sheet.body.append(&wrap);
        sheet.help(t("settings_general.sharing_help_pending"));
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        sheet.present();
    }

    // ---- Compartir Bluetooth ----

    fn show_bluetooth(&self) {
        let sheet = self.inert_sheet(Kind::Bluetooth, t("settings_general.sharing_bt_desc"));
        let choice = |text: &str| {
            let select = Select::new(&[t("settings_general.sharing_bt_accept")], 0);
            select.set_sensitive(false);
            select_row(text, &select)
        };
        let folder = |text: &str, dir: glib::UserDirectory, fallback: &str| {
            let path = glib::user_special_dir(dir).unwrap_or_else(|| glib::home_dir().join(fallback));
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let select = Select::new(&[&name], 0);
            select.prepend(&folder_icon(&path));
            select.set_sensitive(false);
            select_row(text, &select)
        };
        sheet.body.append(&rows(&[
            choice(t("settings_general.sharing_bt_receive")),
            folder(t("settings_general.sharing_bt_receive_folder"), glib::UserDirectory::Downloads, "Downloads"),
        ]));
        sheet.body.append(&rows(&[
            choice(t("settings_general.sharing_bt_browse")),
            folder(t("settings_general.sharing_bt_browse_folder"), glib::UserDirectory::PublicShare, "Public"),
        ]));
        self.link_button(&sheet, t("settings_general.sharing_bt_settings"), "bluetooth");
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        sheet.present();
    }

    // ---- Compartir impresora ----

    fn show_printers(self: &Rc<Self>, names: &[String]) {
        let (sheet, open) = self.live_sheet(Kind::Printers, WIDE, &note(t("settings_general.sharing_printers_desc")));
        let options = |min_height, bar| ListOptions { header: None, min_height, accent: false, selectable: false, bar };
        let printers = ListCard::new(options(169, None));
        printers.set_rows(
            names
                .iter()
                .map(|name| list_row(Some(&Image::builder().icon_name("printer-symbolic").pixel_size(16).build()), name, 29))
                .collect(),
        );
        // Quien esté en la red puede imprimir en todas.
        let people = ListCard::new(options(145, Some(true)));
        if !names.is_empty() {
            let everyone = list_row(Some(&who_icon(Who::Everyone)), t("settings_general.sharing_everyone"), 32);
            everyone.append(&Label::builder().label(t("settings_general.sharing_can_print")).css_classes(["mui-row-value"]).build());
            people.set_rows(vec![everyone]);
        }
        let window = self.window.clone();
        people.add.connect_clicked(move |_| show_picker(&window, &[], false));
        let columns = GtkBox::builder().spacing(20).homogeneous(true).margin_top(8).build();
        columns.append(&list_column(t("settings_general.sharing_printers_list"), &printers, 0));
        columns.append(&list_column(t("settings_general.sharing_users"), &people, 0));
        sheet.body.append(&columns);
        sheet.help(t("settings_general.sharing_help_printers"));
        self.link_button(&sheet, t("settings_general.sharing_printers_settings"), "printers");
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        self.present_live(&sheet, open, |_| {});
    }

    // ---- Compartir Internet ----

    fn show_internet(self: &Rc<Self>, hotspot: sharing::Hotspot) {
        self.wifi.borrow_mut().get_or_insert_with(|| (hotspot.ssid.clone(), hotspot.password.clone()));
        let (sheet, open) = self.live_sheet(Kind::Internet, WIDTH, &note(t("settings_general.sharing_internet_desc")));
        if let Some(block) = &hotspot.block {
            // Por qué no se puede activar ahora.
            let row = list::empty_row();
            row.append(&Image::builder().icon_name("dialog-warning-symbolic").pixel_size(16).valign(Align::Start).build());
            row.append(&note(t(block.message())));
            sheet.body.append(&rows(&[row]));
        }
        let uplink = match &hotspot.block {
            Some(sharing::HotspotBlock::InternetIsWifi) => "Wi-Fi",
            _ if hotspot.uplink.is_empty() => t("settings_general.sharing_internet_none"),
            _ => &hotspot.uplink,
        };
        // NetworkManager comparte la conexión que esté en uso: no hay otra que elegir.
        let from = Select::new(&[uplink], 0);
        sheet.body.append(&rows(&[select_row(t("settings_general.sharing_internet_from"), &from)]));

        let head = list::empty_row();
        head.append(&title(t("settings_general.sharing_internet_to")));
        let devices = ListCard::new(ListOptions { header: Some(&head), min_height: 0, accent: false, selectable: false, bar: None });
        let wifi = list_row(None, "Wi-Fi", 26);
        wifi.append(inert_switch(true).widget());
        let mut all = vec![wifi];
        for name in &hotspot.wired {
            let row = list_row(None, &tf("settings_general.sharing_internet_wired", &[("name", name)]), 26);
            row.append(&pending());
            row.append(inert_switch(false).widget());
            all.push(row);
        }
        devices.set_rows(all);
        sheet.body.append(&devices.root);

        sheet.help(t("settings_general.sharing_help_internet"));
        let weak = Rc::downgrade(self);
        sheet.left_button(t("settings_general.sharing_internet_wifi_options")).connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.show_wifi_options();
            }
        });
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        self.present_live(&sheet, open, |_| {});
    }

    /// Nombre y contraseña de la red. Con el servicio activado, «OK» la vuelve a crear.
    fn show_wifi_options(self: &Rc<Self>) {
        let saved = self.wifi.borrow().clone().unwrap_or_default();
        let sheet = Sheet::plain(&self.window, t("settings_general.sharing_internet_wifi_options"), 440);
        let (ssid_row, ssid) = field_row(t("settings_general.sharing_internet_name"), "", &saved.0, false);
        let (password_row, password) = field_row(t("settings_general.sharing_internet_password"), "", &saved.1, false);
        password.set_input_purpose(gtk4::InputPurpose::Password);
        sheet.body.append(&rows(&[ssid_row, password_row]));
        let text = note(t("settings_general.sharing_internet_note"));
        text.set_margin_start(INSET);
        text.set_margin_end(INSET);
        sheet.body.append(&text);
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let ok = sheet.button(t("settings_wifi.ok_short"), surface::Pill::Accent);
        let sync = Rc::new({
            let (ssid, password, ok) = (ssid.clone(), password.clone(), ok.clone());
            move || ok.set_sensitive(sharing::valid_hotspot(&ssid.text(), &password.text()))
        });
        sync();
        for entry in [&ssid, &password] {
            let sync = sync.clone();
            entry.connect_changed(move |_| sync());
        }
        let (weak, dialog) = (Rc::downgrade(self), sheet.dialog.clone());
        ok.connect_clicked(move |_| {
            crate::close_attached_modal(&dialog);
            let Some(pane) = weak.upgrade() else { return };
            let new = (ssid.text().to_string(), password.text().to_string());
            let changed = new != saved;
            pane.wifi.replace(Some(new));
            let active = pane.status.borrow().internet;
            if changed && active {
                pane.start_hotspot();
            }
        });
        sheet.present();
    }

    // ---- Sesión remota ----

    fn show_login(self: &Rc<Self>) {
        let (sheet, open) = self.live_sheet(Kind::Login, WIDTH, &note(t("settings_general.sharing_login_desc")));
        let (command_row, command) = copy_row(t("settings_general.sharing_login_command"));
        let command_card = rows(&[command_row]);
        sheet.body.append(&command_card);
        sheet.body.append(&rows(&[inert_row(t("settings_general.sharing_login_full_disk"), None, false, true)]));
        // SSH deja entrar a todas las cuentas del equipo.
        sheet.body.append(&access_card(&self.window, true, true, false));
        sheet.help(t("settings_general.sharing_help_login"));
        sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);
        self.present_live(&sheet, open, move |status| {
            command_card.set_visible(status.login.active);
            command.set_label(&format!("ssh {}@{}", user(), status.address));
        });
    }

    // ---- Nombre del host local ----

    pub(crate) fn show_hostname(self: &Rc<Self>) {
        let sheet = Sheet::new(&self.window, t("settings_general.sharing_hostname_title"), 584);
        let text = list::empty_row();
        text.append(&title(t("settings_general.sharing_hostname_edit")));
        let current = self.status.borrow().hostname.clone();
        let announced = self.status.borrow().local_name.is_some();
        let (name_row, name) = field_row(t("settings_general.sharing_hostname_title"), "", &current, false);
        name_row.append(&Label::builder().label(".local").css_classes(["mui-row-value"]).build());
        name_row.set_spacing(0);
        name.set_margin_start(12);
        sheet.body.append(&rows(&[text, name_row]));
        sheet.body.append(&rows(&[inert_row(t("settings_general.sharing_hostname_dynamic"), None, false, true)]));
        sheet.help(t("settings_general.sharing_help_hostname"));
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft).set_width_request(78);
        let ok = sheet.button(t("settings_wifi.ok_short"), surface::Pill::Accent);
        ok.set_width_request(78);
        ok.set_sensitive(sharing::valid_hostname(&current));
        {
            let ok = ok.clone();
            name.connect_changed(move |name| ok.set_sensitive(sharing::valid_hostname(name.text().trim())));
        }
        let (weak, dialog, entry) = (Rc::downgrade(self), sheet.dialog.clone(), name.clone());
        let submit = Rc::new(move || {
            let new = entry.text().trim().to_string();
            if !sharing::valid_hostname(&new) {
                return;
            }
            crate::close_attached_modal(&dialog);
            if let Some(pane) = weak.upgrade().filter(|_| new != current || !announced) {
                pane.set_hostname(new);
            }
        });
        let on_enter = submit.clone();
        name.connect_activate(move |_: &Entry| on_enter());
        ok.connect_clicked(move |_| submit());
        sheet.present();
        name.grab_focus();
    }
}

/// Formulario «etiqueta: control», con las etiquetas a la derecha de su columna.
fn form_grid() -> Grid {
    Grid::builder().column_spacing(8).row_spacing(6).build()
}

fn attach(grid: &Grid, row: i32, label: &str, control: &impl IsA<gtk4::Widget>) {
    let label = Label::builder().label(label).css_classes(["mui-row-title"]).xalign(1.0).halign(Align::End).build();
    label.set_margin_top(control.as_ref().margin_top());
    grid.attach(&label, 0, row, 1, 1);
    grid.attach(control, 1, row, 1, 1);
}

fn show_media_options(window: &ApplicationWindow) {
    let sheet = Sheet::plain(window, t("settings_general.sharing_options"), 416);
    let password = GtkBox::builder().spacing(4).build();
    password.append(&inert_check(t("settings_general.sharing_media_ask_password"), false));
    let entry = Entry::builder().hexpand(true).sensitive(false).css_classes(["sharing-entry"]).build();
    password.append(&field::wrap(&entry, Some(malus_de_ui::tokens::radius::FIELD)));
    sheet.body.append(&password);

    let radios = vertical(2);
    radios.set_margin_top(12);
    let radio = |text: &str| gtk4::CheckButton::builder().label(text).sensitive(false).build();
    let all = radio(t("settings_general.sharing_media_everything"));
    let chosen = radio(t("settings_general.sharing_media_playlists"));
    chosen.set_group(Some(&all));
    chosen.set_active(true);
    radios.append(&all);
    radios.append(&chosen);
    sheet.body.append(&radios);

    let lists = ListCard::new(ListOptions { header: None, min_height: 140, accent: false, selectable: false, bar: None });
    let items = [
        ("settings_general.sharing_media_music", true),
        ("settings_general.sharing_media_movies", true),
        ("settings_general.sharing_media_shows", true),
        ("settings_general.sharing_media_rentals", false),
        ("settings_general.sharing_media_home_videos", true),
    ];
    lists.set_rows(
        items
            .iter()
            .map(|(key, active)| {
                let row = GtkBox::builder().height_request(24).margin_start(10).margin_end(10).build();
                row.append(&inert_check(t(key), *active));
                row
            })
            .collect(),
    );
    sheet.body.append(&lists.root);
    sheet.inert_footer();
    sheet.present();
}

fn show_management_options(window: &ApplicationWindow) {
    let sheet = Sheet::plain(window, t("settings_general.sharing_options"), 479);
    sheet.body.append(&heading(t("settings_general.sharing_mgmt_allow")));
    let options = [
        "settings_general.sharing_mgmt_observe",
        "settings_general.sharing_mgmt_control",
        "settings_general.sharing_mgmt_reports",
        "settings_general.sharing_mgmt_apps",
        "settings_general.sharing_mgmt_settings",
        "settings_general.sharing_mgmt_delete",
        "settings_general.sharing_mgmt_chat",
        "settings_general.sharing_mgmt_restart",
        "settings_general.sharing_mgmt_copy",
    ];
    sheet.body.append(&rows(&options.iter().map(|key| inert_row(t(key), None, false, false)).collect::<Vec<_>>()));
    sheet.inert_footer();
    sheet.present();
}

fn show_cache_options(window: &ApplicationWindow) {
    let sheet = Sheet::plain(window, t("settings_general.sharing_options"), 541);
    let grid = form_grid();
    grid.set_row_spacing(10);
    attach(&grid, 0, t("settings_general.sharing_cache_used"), &title(t("settings_general.sharing_cache_used_none")));
    let size = GtkBox::builder().spacing(4).build();
    let entry = Entry::builder().text("245").width_chars(6).max_width_chars(6).sensitive(false).css_classes(["sharing-entry"]).build();
    size.append(&field::wrap(&entry, Some(malus_de_ui::tokens::radius::FIELD)));
    let (unit, button) = popup_button(&["GB"], 0, 72, |_| {});
    button.set_sensitive(false);
    size.append(&unit);
    attach(&grid, 1, t("settings_general.sharing_cache_size"), &size);
    let scale = range::new(0.0, 4.0, 1.0);
    let unlimited = t("settings_general.sharing_cache_unlimited");
    range::add_marks(
        &scale,
        &[(0.0, Some("2 GB")), (1.0, Some("60 GB")), (2.0, Some("120 GB")), (3.0, Some("180 GB")), (4.0, Some(unlimited))],
    );
    scale.set_value(4.0);
    // Atenuado a mano: desactivado, GTK casi borra los rótulos.
    scale.set_can_target(false);
    scale.set_focusable(false);
    scale.set_opacity(0.5);
    scale.set_hexpand(true);
    grid.attach(&scale, 1, 2, 1, 1);
    sheet.body.append(&grid);
    sheet.help(t("settings_general.sharing_help_pending"));
    sheet.inert_footer();
    sheet.present();
}

/// Pide dos veces la contraseña con la que otros equipos abrirán las carpetas.
pub(crate) fn show_password_prompt(window: &ApplicationWindow, install: bool, on_ok: impl Fn(String) + 'static) {
    let sheet = Sheet::plain(window, t("settings_general.sharing_password_title"), 480);
    sheet.body.append(&heading(t("settings_general.sharing_password_title")));
    let text = |text: &str| {
        let label = note(text);
        label.set_margin_start(INSET);
        label.set_margin_end(INSET);
        sheet.body.append(&label);
    };
    text(&tf("settings_general.sharing_password_body", &[("user", &user())]));
    if install {
        text(&tf("settings_general.sharing_install_body", &[("service", Kind::Files.title()), ("package", "Samba")]));
    }
    let (first_row, first) = field_row(t("settings_general.sharing_password_new"), "", "", true);
    let (second_row, second) = field_row(t("settings_general.sharing_password_repeat"), "", "", true);
    sheet.body.append(&rows(&[first_row, second_row]));
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let ok = sheet.button(t("settings_wifi.ok_short"), surface::Pill::Accent);

    let ready = {
        let (first, second) = (first.clone(), second.clone());
        move || sharing::valid_password(&first.text()) && first.text() == second.text()
    };
    ok.set_sensitive(false);
    for entry in [&first, &second] {
        let (ok, ready) = (ok.clone(), ready.clone());
        entry.connect_changed(move |_| ok.set_sensitive(ready()));
    }
    let dialog = sheet.dialog.clone();
    let password = first.clone();
    let submit = Rc::new(move || {
        if ready() {
            crate::close_attached_modal(&dialog);
            on_ok(password.text().into());
        }
    });
    let on_enter = submit.clone();
    second.connect_activate(move |_: &Entry| on_enter());
    ok.connect_clicked(move |_| submit());
    sheet.present();
    first.grab_focus();
}
