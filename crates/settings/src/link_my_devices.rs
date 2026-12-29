//! «Mis equipos» (Graft, ADR 0018 Fase 1): modal de Ajustes > General > PollenDrop y continuidad
//! para gestionar los equipos propios emparejados y añadir uno nuevo mediante código de 6 dígitos
//! (SPAKE2 sobre TLS mutuo, sin cuentas en la nube).

use crate::general_pane::link_dbus_call;
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Entry, Image, Label, Orientation, PolicyType,
    ScrolledWindow, Stack, StackTransitionType,
};
use malus_de_common::graft::MyDevice;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::{button, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const LIST_MAX_HEIGHT: i32 = 300;

fn link_dbus_call_long(
    method: &str,
    args: Option<&glib::Variant>,
    reply: &str,
    timeout_ms: i32,
) -> Option<glib::Variant> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    conn.call_sync(
        Some("org.malus_de.Link"),
        "/org/malus_de/Link",
        "org.malus_de.Link",
        method,
        args,
        Some(glib::VariantTy::new(reply).ok()?),
        gio::DBusCallFlags::NONE,
        timeout_ms,
        gio::Cancellable::NONE,
    )
    .ok()
}

fn fetch_my_devices() -> Option<Vec<MyDevice>> {
    let (json,) = link_dbus_call("ListMyDevicesJson", None, "(s)")?.get::<(String,)>()?;
    serde_json::from_str(&json).ok()
}

fn remove_my_device(fingerprint: &str) -> Option<Vec<MyDevice>> {
    link_dbus_call("RemoveMyDevice", Some(&(fingerprint,).to_variant()), "(b)")?;
    fetch_my_devices()
}

fn start_pairing_dbus() -> Option<(String, u32)> {
    link_dbus_call("StartPairing", None, "(su)")?.get::<(String, u32)>()
}

fn cancel_pairing_dbus() {
    let _ = link_dbus_call("CancelPairing", None, "(b)");
}

fn scan_peers_dbus() -> Vec<(String, String, String)> {
    link_dbus_call_long("ScanAirDropPeers", Some(&(2u32,).to_variant()), "(a(sss))", 8000)
        .and_then(|v| v.get::<(Vec<(String, String, String)>,)>())
        .map(|(list,)| list)
        .unwrap_or_default()
}

fn join_pairing_dbus(target: &str, code: &str) -> Result<String, String> {
    let Some(res) = link_dbus_call_long(
        "JoinPairing",
        Some(&(target, code).to_variant()),
        "(bs)",
        12_000,
    ) else {
        return Err(t("settings_general.airdrop_link_unavailable").to_string());
    };
    let Some((ok, msg)) = res.get::<(bool, String)>() else {
        return Err(t("settings_general.airdrop_link_unavailable").to_string());
    };
    if ok {
        Ok(msg)
    } else {
        Err(msg)
    }
}

fn device_name(dev: &MyDevice) -> &str {
    if dev.alias.is_empty() {
        t("settings_general.airdrop_known_unnamed")
    } else {
        &dev.alias
    }
}

fn device_detail(dev: &MyDevice) -> String {
    let mut parts = Vec::new();
    if !dev.device_model.is_empty() {
        parts.push(dev.device_model.clone());
    }
    if dev.added > 0 {
        let date = glib::DateTime::from_unix_local(dev.added).and_then(|d| d.format("%d/%m/%y"));
        if let Ok(date) = date {
            parts.push(tf(
                "settings_general.airdrop_known_added_fmt",
                &[("date", &date)],
            ));
        }
    }
    if parts.is_empty() {
        parts.push(dev.fingerprint.chars().take(12).collect());
    }
    parts.join(" · ")
}

fn device_icon(dev: &MyDevice) -> &'static str {
    if dev.device_type.eq_ignore_ascii_case("mobile") {
        "phone-symbolic"
    } else {
        "computer-symbolic"
    }
}

fn format_code_spaced(code: &str) -> String {
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 6 {
        format!("{} {}", &digits[..3], &digits[3..])
    } else {
        digits
    }
}

fn note(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .margin_top(12)
        .margin_bottom(12)
        .build()
}

fn refresh(list: &GtkBox, work: impl FnOnce() -> Option<Vec<MyDevice>> + Send + 'static) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    let list = list.clone();
    glib::spawn_future_local(async move {
        fill(&list, rx.recv().await.ok().flatten().as_deref());
    });
}

fn fill(list: &GtkBox, devices: Option<&[MyDevice]>) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    match devices {
        None => list.append(&note(t("settings_general.airdrop_link_unavailable"))),
        Some([]) => list.append(&note(t("settings_general.graft_my_devices_empty"))),
        Some(devs) => {
            for (i, dev) in devs.iter().enumerate() {
                if i > 0 {
                    list.append(&GtkBox::builder().css_classes(["link-privacy-sep"]).build());
                }
                list.append(&device_row(list, dev));
            }
        }
    }
}

fn device_row(list: &GtkBox, dev: &MyDevice) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["link-privacy-row"])
        .build();
    row.append(
        &Image::builder()
            .icon_name(device_icon(dev))
            .pixel_size(22)
            .build(),
    );

    let texts = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    for (text, class) in [
        (device_name(dev), "wifi-row-title"),
        (&device_detail(dev), "card-section-sub"),
    ] {
        texts.append(
            &Label::builder()
                .label(text)
                .css_classes([class])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build(),
        );
    }
    row.append(&texts);

    let (wrap, btn) = button::pill(t("common.remove"), surface::Pill::Soft);
    wrap.set_valign(Align::Center);
    let label = tf(
        "settings_general.airdrop_known_remove_a11y_fmt",
        &[("name", device_name(dev))],
    );
    btn.update_property(&[gtk4::accessible::Property::Label(&label)]);
    {
        let (list, fp) = (list.clone(), dev.fingerprint.clone());
        btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            let fp = fp.clone();
            refresh(&list, move || remove_my_device(&fp));
        });
    }
    row.append(&wrap);
    row
}

/// `on_close` se llama al cerrarla, por si se añadió o se quitó algún equipo.
pub(crate) fn show_my_devices(parent: &ApplicationWindow, on_close: Rc<dyn Fn()>) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(t("settings_general.graft_my_devices_title"))
        .default_width(480)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(20)
        .margin_end(20)
        .build();
    content.append(
        &Label::builder()
            .label(t("settings_general.graft_my_devices_title"))
            .css_classes(["link-privacy-title"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    content.append(
        &Label::builder()
            .label(t("settings_general.graft_my_devices_desc"))
            .css_classes(["link-privacy-text"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );

    let list = GtkBox::builder().orientation(Orientation::Vertical).build();
    content.append(
        &ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .min_content_height(64)
            .max_content_height(LIST_MAX_HEIGHT)
            .propagate_natural_height(true)
            .child(&list)
            .build(),
    );
    refresh(&list, fetch_my_devices);
    list.connect_unmap(move |_| on_close());

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .margin_top(8)
        .build();
    let (add_wrap, add_btn) =
        button::pill(t("settings_general.graft_add_device_btn"), surface::Pill::Soft);
    {
        let parent_win = parent.clone();
        let list_c = list.clone();
        let main_dialog = dialog.clone();
        add_btn.connect_clicked(move |_| {
            let list_r = list_c.clone();
            show_add_device_modal(&parent_win, &main_dialog, move || {
                refresh(&list_r, fetch_my_devices);
            });
        });
    }
    footer.append(&add_wrap);

    let spacer = GtkBox::builder().hexpand(true).build();
    footer.append(&spacer);

    let (ok_wrap, ok_btn) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
    ok_wrap.set_width_request(88);
    {
        let d = dialog.clone();
        ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d));
    }
    footer.append(&ok_wrap);
    content.append(&footer);

    dialog.set_child(Some(&content));
    crate::present_attached_modal(&dialog, parent);
}

fn show_add_device_modal(
    parent: &ApplicationWindow,
    owner: &gtk4::Window,
    on_paired: impl Fn() + 'static,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(owner)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(t("settings_general.graft_pair_modal_title"))
        .default_width(450)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let on_paired = Rc::new(on_paired);
    let pairing_active = Rc::new(Cell::new(false));
    let remaining_secs = Rc::new(Cell::new(0u32));
    let initial_device_count = Rc::new(Cell::new(usize::MAX));

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(20)
        .margin_end(20)
        .build();
    content.append(
        &Label::builder()
            .label(t("settings_general.graft_pair_modal_title"))
            .css_classes(["link-privacy-title"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );

    // Selector de rol: mostrar código en este equipo o introducir el código de otro equipo.
    let mode_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    let (tab_show_wrap, tab_show_btn) =
        button::pill(t("settings_general.graft_pair_tab_show"), surface::Pill::Accent);
    let (tab_enter_wrap, tab_enter_btn) =
        button::pill(t("settings_general.graft_pair_tab_enter"), surface::Pill::Soft);
    mode_row.append(&tab_show_wrap);
    mode_row.append(&tab_enter_wrap);
    content.append(&mode_row);

    let stack = Stack::builder()
        .transition_type(StackTransitionType::Crossfade)
        .transition_duration(140)
        .vhomogeneous(false)
        .build();

    // --- Página 1: Mostrar código de 6 dígitos ---
    let show_page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(6)
        .build();
    show_page.append(
        &Label::builder()
            .label(t("settings_general.graft_pair_show_desc"))
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    let code_lbl = Label::builder()
        .label("··· ···")
        .css_classes(["title-1"])
        .halign(Align::Center)
        .margin_top(8)
        .margin_bottom(4)
        .build();
    show_page.append(&code_lbl);
    let countdown_lbl = Label::builder()
        .label("")
        .css_classes(["card-section-sub"])
        .halign(Align::Center)
        .build();
    show_page.append(&countdown_lbl);
    let (regen_wrap, regen_btn) =
        button::pill(t("settings_general.graft_pair_regen_btn"), surface::Pill::Soft);
    regen_wrap.set_halign(Align::Center);
    show_page.append(&regen_wrap);

    let request_new_code: Rc<dyn Fn()> = {
        let code_lbl = code_lbl.clone();
        let countdown_lbl = countdown_lbl.clone();
        let pairing_active = pairing_active.clone();
        let remaining_secs = remaining_secs.clone();
        let initial_count = initial_device_count.clone();
        Rc::new(move || {
            code_lbl.set_label("··· ···");
            if malus_de_common::privacy::lockdown() {
                pairing_active.set(false);
                countdown_lbl.set_label(t("link.err_lockdown"));
                return;
            }
            let (tx, rx) = async_channel::bounded::<(Option<(String, u32)>, usize)>(1);
            std::thread::spawn(move || {
                let count = fetch_my_devices().map(|v| v.len()).unwrap_or(0);
                let res = start_pairing_dbus();
                let _ = tx.send_blocking((res, count));
            });
            let code_lbl = code_lbl.clone();
            let countdown_lbl = countdown_lbl.clone();
            let pairing_active = pairing_active.clone();
            let remaining_secs = remaining_secs.clone();
            let initial_count = initial_count.clone();
            glib::spawn_future_local(async move {
                if let Ok((Some((code, secs)), count)) = rx.recv().await {
                    initial_count.set(count);
                    code_lbl.set_label(&format_code_spaced(&code));
                    remaining_secs.set(secs);
                    pairing_active.set(true);
                    countdown_lbl.set_label(&tf(
                        "settings_general.graft_pair_expires_fmt",
                        &[("time", &format!("{}:{:02}", secs / 60, secs % 60))],
                    ));
                } else {
                    pairing_active.set(false);
                    countdown_lbl.set_label(t("settings_general.airdrop_link_unavailable"));
                }
            });
        })
    };
    {
        let req = request_new_code.clone();
        regen_btn.connect_clicked(move |_| req());
    }
    stack.add_named(&show_page, Some("show"));

    // --- Página 2: Introducir código de otro equipo ---
    let enter_page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(6)
        .build();
    enter_page.append(
        &Label::builder()
            .label(t("settings_general.graft_pair_enter_desc"))
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );

    let peers_list: Rc<RefCell<Vec<(String, String, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let peer_select = Select::new(&[t("settings_general.graft_pair_scanning")], 0);
    let peer_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    peer_select.widget().set_hexpand(true);
    peer_row.append(peer_select.widget());
    let (rescan_wrap, rescan_btn) =
        button::pill(t("settings_general.graft_pair_rescan_btn"), surface::Pill::Soft);
    peer_row.append(&rescan_wrap);
    enter_page.append(&peer_row);

    let manual_ip_entry = Entry::builder()
        .placeholder_text(t("settings_general.graft_pair_ip_placeholder"))
        .build();
    enter_page.append(&manual_ip_entry);

    let code_entry = Entry::builder()
        .placeholder_text(t("settings_general.graft_pair_code_placeholder"))
        .max_length(7)
        .build();
    enter_page.append(&code_entry);

    let join_status = Label::builder()
        .label("")
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    enter_page.append(&join_status);

    let (join_wrap, join_btn) =
        button::pill(t("settings_general.graft_pair_submit_btn"), surface::Pill::Accent);
    join_wrap.set_halign(Align::End);
    enter_page.append(&join_wrap);

    let run_scan: Rc<dyn Fn()> = {
        let peer_select = peer_select.clone();
        let peers_list = peers_list.clone();
        let rescan_btn = rescan_btn.clone();
        Rc::new(move || {
            rescan_btn.set_sensitive(false);
            peer_select.set_items(
                vec![t("settings_general.graft_pair_scanning").to_string()],
                0,
            );
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(scan_peers_dbus());
            });
            let peer_select = peer_select.clone();
            let peers_list = peers_list.clone();
            let rescan_btn = rescan_btn.clone();
            glib::spawn_future_local(async move {
                let found = rx.recv().await.unwrap_or_default();
                let mut labels: Vec<String> = found
                    .iter()
                    .map(|(_, name, sub)| format!("{name} ({sub})"))
                    .collect();
                if labels.is_empty() {
                    labels.push(t("settings_general.graft_pair_no_peers").to_string());
                }
                *peers_list.borrow_mut() = found;
                peer_select.set_items(labels, 0);
                rescan_btn.set_sensitive(true);
            });
        })
    };
    {
        let scan = run_scan.clone();
        rescan_btn.connect_clicked(move |_| scan());
    }
    {
        let peers_list = peers_list.clone();
        let peer_select = peer_select.clone();
        let manual_ip = manual_ip_entry.clone();
        let code_entry = code_entry.clone();
        let join_status = join_status.clone();
        let dialog_c = dialog.clone();
        let on_paired = on_paired.clone();
        join_btn.connect_clicked(move |btn| {
            let code = code_entry.text().to_string();
            let manual = manual_ip.text().trim().to_string();
            let target = if !manual.is_empty() {
                manual
            } else {
                let idx = peer_select.selected() as usize;
                peers_list
                    .borrow()
                    .get(idx)
                    .map(|(id, _, _)| id.clone())
                    .unwrap_or_default()
            };
            if target.is_empty() {
                join_status.set_label(t("settings_general.graft_pair_need_target"));
                join_status.set_visible(true);
                return;
            }
            btn.set_sensitive(false);
            join_status.set_label(t("settings_general.graft_pair_connecting"));
            join_status.set_visible(true);
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(join_pairing_dbus(&target, &code));
            });
            let btn = btn.clone();
            let join_status = join_status.clone();
            let dialog_c = dialog_c.clone();
            let on_paired = on_paired.clone();
            glib::spawn_future_local(async move {
                match rx.recv().await.unwrap_or_else(|e| Err(e.to_string())) {
                    Ok(_) => {
                        on_paired();
                        crate::close_attached_modal(&dialog_c);
                    }
                    Err(err) => {
                        join_status.set_label(&err);
                        join_status.set_visible(true);
                        btn.set_sensitive(true);
                    }
                }
            });
        });
    }
    stack.add_named(&enter_page, Some("enter"));
    content.append(&stack);

    // Cambio entre pestañas
    {
        let st = stack.clone();
        let req = request_new_code.clone();
        tab_show_btn.connect_clicked(move |_| {
            st.set_visible_child_name("show");
            req();
        });
    }
    {
        let st = stack.clone();
        let scan = run_scan.clone();
        let active = pairing_active.clone();
        tab_enter_btn.connect_clicked(move |_| {
            if active.replace(false) {
                std::thread::spawn(cancel_pairing_dbus);
            }
            st.set_visible_child_name("enter");
            scan();
        });
    }

    // Pie de cierre
    let (close_wrap, close_btn) = button::pill(t("common.cancel"), surface::Pill::Soft);
    close_wrap.set_halign(Align::End);
    {
        let d = dialog.clone();
        let active = pairing_active.clone();
        close_btn.connect_clicked(move |_| {
            if active.replace(false) {
                std::thread::spawn(cancel_pairing_dbus);
            }
            crate::close_attached_modal(&d);
        });
    }
    content.append(&close_wrap);

    // Temporizador de cuenta atrás + comprobación cada 2s de si otro equipo completó el emparejamiento.
    let tick_counter = Rc::new(Cell::new(0u32));
    {
        let dialog_weak = dialog.downgrade();
        let pairing_active = pairing_active.clone();
        let remaining_secs = remaining_secs.clone();
        let countdown_lbl = countdown_lbl.clone();
        let initial_count = initial_device_count.clone();
        let on_paired = on_paired.clone();
        let tick = tick_counter.clone();
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(dlg) = dialog_weak.upgrade().filter(crate::attached_modal_is_open) else {
                if pairing_active.replace(false) {
                    std::thread::spawn(cancel_pairing_dbus);
                }
                return glib::ControlFlow::Break;
            };
            if pairing_active.get() {
                let rem = remaining_secs.get().saturating_sub(1);
                remaining_secs.set(rem);
                if rem == 0 {
                    pairing_active.set(false);
                    countdown_lbl.set_label(t("settings_general.graft_pair_expired"));
                } else {
                    countdown_lbl.set_label(&tf(
                        "settings_general.graft_pair_expires_fmt",
                        &[("time", &format!("{}:{:02}", rem / 60, rem % 60))],
                    ));
                    let t_num = tick.get().wrapping_add(1);
                    tick.set(t_num);
                    if t_num % 2 == 0 {
                        let base = initial_count.get();
                        let (tx, rx) = async_channel::bounded(1);
                        std::thread::spawn(move || {
                            let _ = tx.send_blocking(fetch_my_devices().map(|v| v.len()));
                        });
                        let dlg_c = dlg.clone();
                        let active_c = pairing_active.clone();
                        let on_paired_c = on_paired.clone();
                        glib::spawn_future_local(async move {
                            if let Ok(Some(now_count)) = rx.recv().await {
                                if now_count > base {
                                    active_c.set(false);
                                    on_paired_c();
                                    crate::close_attached_modal(&dlg_c);
                                }
                            }
                        });
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    dialog.set_child(Some(&content));
    crate::present_attached_modal(&dialog, parent);
    request_new_code();
}
