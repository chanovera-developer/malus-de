use gtk4::gdk;
use gtk4::gdk_pixbuf;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, DrawingArea, DropDown, DropTarget, FlowBox, GestureClick, Label,
    Orientation, ScrolledWindow, SelectionMode, Stack, StackTransitionType, StringList,
};
use malus_de_common::i18n::t;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;

const LINK_BUS_NAME: &str = "org.malus_de.Link";
const LINK_OBJ_PATH: &str = "/org/malus_de/Link";
const LINK_IFACE: &str = "org.malus_de.Link";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
    pub id: String,
    pub name: String,
    pub subtitle: String,
}

#[derive(Debug, Clone)]
struct LinkPollSnapshot {
    mode: Option<String>,
    peers: Vec<DiscoveredPeer>,
}

pub struct MalusLinkView {
    root: GtkBox,
    center_stack: Stack,
    peers_flow: FlowBox,
    mode_dropdown: DropDown,
    syncing_mode: Rc<Cell<bool>>,
    session_gen: Rc<Cell<u64>>,
    peers_cache: Rc<RefCell<Vec<DiscoveredPeer>>>,
    avatar_area: DrawingArea,
}

impl MalusLinkView {
    pub fn new() -> Rc<Self> {
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .css_classes(["branches-link-view", "branches-content-area"])
            .build();

        // 1. Cabecera de identidad del usuario (avatar circular 48x48 + badge azul Malus Link + nombre)
        let header = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .valign(Align::Center)
            .css_classes(["branches-link-header"])
            .build();

        let username = current_username();
        let display_name = resolve_user_full_name(&username);
        let avatar_pixbuf = Rc::new(load_user_avatar_pixbuf(&username));
        let user_initials = peer_initials(&display_name);

        let avatar_area = DrawingArea::builder()
            .content_width(54)
            .content_height(54)
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["branches-link-avatar"])
            .build();
        {
            let pb_ref = avatar_pixbuf.clone();
            let initials_ref = user_initials.clone();
            avatar_area.set_draw_func(move |_area, cr, width, height| {
                draw_user_avatar_with_badge(
                    cr,
                    width as f64,
                    height as f64,
                    pb_ref.as_ref().as_ref(),
                    &initials_ref,
                );
            });
        }
        header.append(&avatar_area);

        let identity_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .valign(Align::Center)
            .build();
        let using_as_lbl = Label::builder()
            .label(t("branches.malus_link_view.using_as"))
            .halign(Align::Start)
            .css_classes(["branches-link-subtitle"])
            .build();
        let name_lbl = Label::builder()
            .label(&display_name)
            .halign(Align::Start)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["branches-link-username"])
            .build();
        identity_box.append(&using_as_lbl);
        identity_box.append(&name_lbl);
        header.append(&identity_box);

        root.append(&header);

        // Divisor sutil bajo la cabecera (inset lateral como en macOS Finder)
        let top_divider = GtkBox::builder()
            .hexpand(true)
            .height_request(1)
            .css_classes(["branches-link-divider"])
            .build();
        root.append(&top_divider);

        // 2. Área central de descubrimiento (estado vacío o cuadrícula de dispositivos cercanos)
        let center_stack = Stack::builder()
            .hexpand(true)
            .vexpand(true)
            .transition_type(StackTransitionType::Crossfade)
            .transition_duration(180)
            .css_classes(["branches-link-center"])
            .build();

        let empty_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["branches-link-empty"])
            .build();
        let empty_title = Label::builder()
            .label(t("branches.malus_link_view.no_one_found"))
            .halign(Align::Center)
            .css_classes(["branches-link-empty-title"])
            .build();
        let empty_sub = Label::builder()
            .label(t("branches.malus_link_view.no_one_nearby"))
            .halign(Align::Center)
            .css_classes(["branches-link-empty-sub"])
            .build();
        empty_box.append(&empty_title);
        empty_box.append(&empty_sub);
        center_stack.add_named(&empty_box, Some("empty"));

        let peers_flow = FlowBox::builder()
            .selection_mode(SelectionMode::None)
            .homogeneous(false)
            .column_spacing(24)
            .row_spacing(20)
            .halign(Align::Center)
            .valign(Align::Center)
            .max_children_per_line(5)
            .min_children_per_line(1)
            .css_classes(["branches-link-peers-flow"])
            .build();
        let peers_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .child(&peers_flow)
            .css_classes(["branches-link-peers-scroll"])
            .build();
        center_stack.add_named(&peers_scroll, Some("peers"));
        center_stack.set_visible_child_name("empty");

        root.append(&center_stack);

        // 3. Pie de visibilidad inferior (separador completo + texto + selector de visibilidad)
        let footer = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .css_classes(["branches-link-footer"])
            .build();

        let footer_desc = Label::builder()
            .label(t("branches.malus_link_view.footer_desc"))
            .halign(Align::Start)
            .wrap(true)
            .css_classes(["branches-link-footer-desc"])
            .build();
        footer.append(&footer_desc);

        let discover_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .valign(Align::Center)
            .css_classes(["branches-link-discover-row"])
            .build();

        let discover_lbl = Label::builder()
            .label(t("branches.malus_link_view.allow_discover"))
            .halign(Align::Start)
            .valign(Align::Center)
            .css_classes(["branches-link-discover-label"])
            .build();
        discover_row.append(&discover_lbl);

        let mode_items = StringList::new(&[
            t("branches.malus_link_view.mode_off"),
            t("branches.malus_link_view.mode_contacts"),
            t("branches.malus_link_view.mode_everyone"),
        ]);
        let mode_dropdown = DropDown::builder()
            .model(&mode_items)
            .selected(2)
            .valign(Align::Center)
            .css_classes(["branches-link-mode-dropdown"])
            .build();
        discover_row.append(&mode_dropdown);
        footer.append(&discover_row);

        root.append(&footer);

        let syncing_mode = Rc::new(Cell::new(false));
        let session_gen = Rc::new(Cell::new(0u64));
        let peers_cache = Rc::new(RefCell::new(Vec::new()));

        let view = Rc::new(Self {
            root,
            center_stack,
            peers_flow,
            mode_dropdown,
            syncing_mode,
            session_gen,
            peers_cache,
            avatar_area,
        });

        // Redibujar avatar/badge cuando cambia el tema claro/oscuro o el color de énfasis
        {
            let av_weak = view.avatar_area.downgrade();
            libadwaita::StyleManager::default().connect_dark_notify(move |_| {
                if let Some(av) = av_weak.upgrade() {
                    av.queue_draw();
                }
            });
        }

        // Conectar cambio de visibilidad al servicio D-Bus org.malus_de.Link
        {
            let view_weak = Rc::downgrade(&view);
            view.mode_dropdown.connect_selected_notify(move |dd| {
                let Some(v) = view_weak.upgrade() else {
                    return;
                };
                if v.syncing_mode.get() {
                    return;
                }
                let mode = index_to_airdrop_mode(dd.selected()).to_string();
                let view_after = Rc::downgrade(&v);
                let expected_gen = v.session_gen.get();
                let (tx, rx) = mpsc::channel::<()>();
                std::thread::spawn(move || {
                    let _ = set_airdrop_mode_dbus_sync(&mode);
                    let _ = tx.send(());
                });
                glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
                    if rx.try_recv().is_ok() {
                        if let Some(v_now) = view_after.upgrade() {
                            if v_now.session_gen.get() == expected_gen {
                                v_now.trigger_peer_scan(expected_gen);
                            }
                        }
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            });
        }

        view
    }

    pub fn widget(&self) -> &gtk4::Widget {
        self.root.upcast_ref()
    }

    pub fn is_visible(&self) -> bool {
        self.root.is_visible()
    }

    pub fn set_top_inset(&self, inset: i32) {
        self.root.set_margin_top(inset.max(0));
    }

    pub fn set_bottom_inset(&self, inset: i32) {
        self.root.set_margin_bottom(inset.max(0));
    }

    pub fn set_sidebar_inset(&self, inset: i32) {
        self.root.set_margin_start(inset.max(0));
    }

    /// Activa la vista: muestra el widget, sincroniza el modo actual y lanza escaneo de pares en segundo plano.
    pub fn activate(self: &Rc<Self>) {
        self.root.set_visible(true);
        self.avatar_area.queue_draw();
        let next_gen = self.session_gen.get().wrapping_add(1);
        self.session_gen.set(next_gen);

        // 1. Consulta rápida inicial (modo + dispositivos conectados en caché)
        self.poll_initial_state(next_gen);
        // 2. Escaneo activo inicial
        self.trigger_peer_scan(next_gen);

        // 3. Re-escaneo periódico mientras la vista siga abierta
        let view_weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_secs(7), move || {
            let Some(v) = view_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if v.session_gen.get() != next_gen || !v.root.is_visible() {
                return glib::ControlFlow::Break;
            }
            v.trigger_peer_scan(next_gen);
            glib::ControlFlow::Continue
        });
    }

    /// Desactiva la vista y cancela cualquier escaneo o actualización pendiente.
    pub fn deactivate(&self) {
        let next_gen = self.session_gen.get().wrapping_add(1);
        self.session_gen.set(next_gen);
        self.root.set_visible(false);
    }

    fn poll_initial_state(self: &Rc<Self>, gen_id: u64) {
        let (tx, rx) = mpsc::channel::<LinkPollSnapshot>();
        std::thread::spawn(move || {
            let mode = get_airdrop_mode_dbus_sync();
            let peers = get_connected_peers_dbus_sync();
            let _ = tx.send(LinkPollSnapshot { mode, peers });
        });

        let view_weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            let Some(v) = view_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if v.session_gen.get() != gen_id {
                return glib::ControlFlow::Break;
            }
            match rx.try_recv() {
                Ok(snap) => {
                    if let Some(mode) = snap.mode.as_deref() {
                        v.apply_mode_from_daemon(mode);
                    }
                    v.apply_peers(snap.peers);
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }

    fn trigger_peer_scan(self: &Rc<Self>, gen_id: u64) {
        let (tx, rx) = mpsc::channel::<LinkPollSnapshot>();
        std::thread::spawn(move || {
            let mode = get_airdrop_mode_dbus_sync();
            let mut peers = scan_airdrop_peers_dbus_sync(3);
            if peers.is_empty() {
                peers = get_connected_peers_dbus_sync();
            }
            let _ = tx.send(LinkPollSnapshot { mode, peers });
        });

        let view_weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
            let Some(v) = view_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if v.session_gen.get() != gen_id {
                return glib::ControlFlow::Break;
            }
            match rx.try_recv() {
                Ok(snap) => {
                    if let Some(mode) = snap.mode.as_deref() {
                        v.apply_mode_from_daemon(mode);
                    }
                    v.apply_peers(snap.peers);
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }

    fn apply_mode_from_daemon(&self, mode: &str) {
        let idx = airdrop_mode_to_index(mode);
        if self.mode_dropdown.selected() != idx {
            self.syncing_mode.set(true);
            self.mode_dropdown.set_selected(idx);
            self.syncing_mode.set(false);
        }
    }

    fn apply_peers(&self, peers: Vec<DiscoveredPeer>) {
        if *self.peers_cache.borrow() == peers {
            let target = if peers.is_empty() { "empty" } else { "peers" };
            if self.center_stack.visible_child_name().as_deref() != Some(target) {
                self.center_stack.set_visible_child_name(target);
            }
            return;
        }
        *self.peers_cache.borrow_mut() = peers.clone();

        while let Some(child) = self.peers_flow.first_child() {
            self.peers_flow.remove(&child);
        }

        if peers.is_empty() {
            self.center_stack.set_visible_child_name("empty");
            return;
        }

        for peer in peers {
            let card = build_peer_card(&peer);
            self.peers_flow.append(&card);
        }
        self.center_stack.set_visible_child_name("peers");
    }
}

fn build_peer_card(peer: &DiscoveredPeer) -> GtkBox {
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .halign(Align::Center)
        .valign(Align::Start)
        .tooltip_text(t("branches.malus_link_view.drop_hint"))
        .css_classes(["branches-link-peer-card"])
        .build();

    let initials = peer_initials(&peer.name);
    let avatar = DrawingArea::builder()
        .content_width(64)
        .content_height(64)
        .halign(Align::Center)
        .css_classes(["branches-link-peer-avatar"])
        .build();
    avatar.set_draw_func(move |_area, cr, w, h| {
        draw_peer_circle_avatar(cr, w as f64, h as f64, &initials);
    });
    card.append(&avatar);

    let name_lbl = Label::builder()
        .label(&peer.name)
        .halign(Align::Center)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(16)
        .css_classes(["branches-link-peer-name"])
        .build();
    card.append(&name_lbl);

    let status_lbl = Label::builder()
        .label(&peer.subtitle)
        .halign(Align::Center)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(18)
        .css_classes(["branches-link-peer-sub"])
        .build();
    card.append(&status_lbl);

    // Drag & Drop de archivos directo sobre la tarjeta del dispositivo
    let drop_target = DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    {
        let card_enter = card.clone();
        drop_target.connect_enter(move |_, _, _| {
            card_enter.add_css_class("drop-hover");
            gdk::DragAction::COPY
        });
    }
    {
        let card_leave = card.clone();
        drop_target.connect_leave(move |_| {
            card_leave.remove_css_class("drop-hover");
        });
    }
    {
        let peer_id = peer.id.clone();
        let default_sub = peer.subtitle.clone();
        let status_drop = status_lbl.clone();
        let card_drop = card.clone();
        drop_target.connect_drop(move |_, value, _, _| {
            card_drop.remove_css_class("drop-hover");
            let Ok(file_list) = value.get::<gdk::FileList>() else {
                return false;
            };
            let paths: Vec<PathBuf> = file_list
                .files()
                .into_iter()
                .filter_map(|f| f.path())
                .collect();
            if paths.is_empty() {
                return false;
            }
            send_files_to_peer(peer_id.clone(), paths, status_drop.clone(), default_sub.clone());
            true
        });
    }
    card.add_controller(drop_target);

    // Clic sobre el dispositivo para elegir archivos a enviar
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    {
        let peer_id = peer.id.clone();
        let default_sub = peer.subtitle.clone();
        let status_click = status_lbl.clone();
        let card_ref = card.clone();
        click.connect_released(move |_, _, _, _| {
            let parent = card_ref.root().and_downcast::<gtk4::Window>();
            let dialog = gtk4::FileDialog::builder()
                .title(t("branches.malus_link_view.choose_files_title"))
                .modal(true)
                .build();
            let pid = peer_id.clone();
            let st = status_click.clone();
            let dsub = default_sub.clone();
            dialog.open_multiple(parent.as_ref(), gio::Cancellable::NONE, move |res| {
                let Ok(list) = res else {
                    return;
                };
                let mut paths = Vec::new();
                for i in 0..list.n_items() {
                    if let Some(obj) = list.item(i) {
                        if let Ok(file) = obj.downcast::<gio::File>() {
                            if let Some(p) = file.path() {
                                paths.push(p);
                            }
                        }
                    }
                }
                if !paths.is_empty() {
                    send_files_to_peer(pid.clone(), paths, st.clone(), dsub.clone());
                }
            });
        });
    }
    card.add_controller(click);

    card
}

fn send_files_to_peer(peer_id: String, paths: Vec<PathBuf>, status_lbl: Label, default_sub: String) {
    status_lbl.set_label(t("branches.malus_link_view.sending"));
    let (tx, rx) = mpsc::channel::<bool>();
    std::thread::spawn(move || {
        let mut all_ok = true;
        for p in paths {
            if !send_airdrop_file_dbus_sync(&p, &peer_id) {
                all_ok = false;
            }
        }
        let _ = tx.send(all_ok);
    });

    glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
        match rx.try_recv() {
            Ok(ok) => {
                status_lbl.set_label(if ok {
                    t("branches.malus_link_view.sent_ok")
                } else {
                    t("branches.malus_link_view.send_failed")
                });
                let st_reset = status_lbl.clone();
                let dsub = default_sub.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
                    st_reset.set_label(&dsub);
                });
                glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        }
    });
}

fn draw_user_avatar_with_badge(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    pixbuf: Option<&gdk_pixbuf::Pixbuf>,
    initials: &str,
) {
    let avatar_d = 46.0;
    let cx = avatar_d * 0.5 + 1.0;
    let cy = h * 0.5;
    let r = avatar_d * 0.5;

    // 1. Círculo de avatar del usuario
    let _ = cr.save();
    cr.arc(cx, cy, r, 0.0, 2.0 * PI);
    cr.clip();

    if let Some(pb) = pixbuf {
        let pw = pb.width() as f64;
        let ph = pb.height() as f64;
        let scale = (avatar_d / pw).max(avatar_d / ph);
        let draw_w = pw * scale;
        let draw_h = ph * scale;
        let ox = cx - draw_w * 0.5;
        let oy = cy - draw_h * 0.5;
        let _ = cr.save();
        cr.translate(ox, oy);
        cr.scale(scale, scale);
        cr.set_source_pixbuf(pb, 0.0, 0.0);
        let _ = cr.paint();
        let _ = cr.restore();
    } else {
        let is_dark = libadwaita::StyleManager::default().is_dark();
        if is_dark {
            cr.set_source_rgba(0.32, 0.34, 0.38, 1.0);
        } else {
            cr.set_source_rgba(0.56, 0.58, 0.62, 1.0);
        }
        let _ = cr.paint();

        cr.set_source_rgba(1.0, 1.0, 1.0, 0.94);
        cr.select_font_face(
            "Inter",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Bold,
        );
        cr.set_font_size(17.0);
        if let Ok(ext) = cr.text_extents(initials) {
            cr.move_to(
                cx - ext.width() * 0.5 - ext.x_bearing(),
                cy - ext.height() * 0.5 - ext.y_bearing(),
            );
            let _ = cr.show_text(initials);
        }
    }
    let _ = cr.restore();

    // Borde sutil alrededor del avatar
    let is_dark = libadwaita::StyleManager::default().is_dark();
    if is_dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
    } else {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.09);
    }
    cr.set_line_width(1.0);
    cr.arc(cx, cy, r - 0.5, 0.0, 2.0 * PI);
    let _ = cr.stroke();

    // 2. Badge azul redondeado de Malus Link en la esquina inferior derecha
    let badge_s = 18.0;
    let bx = (w - badge_s - 2.0).max(cx + r - badge_s * 0.68);
    let by = (cy + r - badge_s + 2.0).min(h - badge_s - 1.0);
    let br = 5.0;

    // Halo exterior del color del fondo para separar el badge del avatar
    if is_dark {
        cr.set_source_rgba(0.12, 0.12, 0.13, 1.0);
    } else {
        cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
    }
    rounded_rect_path(cr, bx - 1.2, by - 1.2, badge_s + 2.4, badge_s + 2.4, br + 1.0);
    let _ = cr.fill();

    // Fondo del badge con el color de énfasis (azul Tahoe por defecto)
    let (ar, ag, ab) = malus_de_common::config::load_accent_color();
    cr.set_source_rgba(ar, ag, ab, 1.0);
    rounded_rect_path(cr, bx, by, badge_s, badge_s, br);
    let _ = cr.fill();

    // Ondas concéntricas blancas estilo AirDrop / Malus Link
    let icx = bx + badge_s * 0.5;
    let icy = by + badge_s * 0.54;
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_width(1.35);

    for radius in [5.5, 3.6, 1.8] {
        cr.new_sub_path();
        cr.arc(icx, icy, radius, 0.72 * PI, 2.28 * PI);
        let _ = cr.stroke();
    }
    // Punto/base central inferior
    cr.arc(icx, icy + 0.6, 1.0, 0.0, 2.0 * PI);
    let _ = cr.fill();
}

fn draw_peer_circle_avatar(cr: &gtk4::cairo::Context, w: f64, h: f64, initials: &str) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.5) - 2.0;
    let (ar, ag, ab) = malus_de_common::config::load_accent_color();

    cr.arc(cx, cy, r, 0.0, 2.0 * PI);
    cr.set_source_rgba(ar, ag, ab, 0.16);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(ar, ag, ab, 0.45);
    cr.set_line_width(1.5);
    let _ = cr.stroke();

    cr.set_source_rgba(ar, ag, ab, 0.95);
    cr.select_font_face(
        "Inter",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Bold,
    );
    cr.set_font_size(20.0);
    if let Ok(ext) = cr.text_extents(initials) {
        cr.move_to(
            cx - ext.width() * 0.5 - ext.x_bearing(),
            cy - ext.height() * 0.5 - ext.y_bearing(),
        );
        let _ = cr.show_text(initials);
    }
}

fn rounded_rect_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let rad = r.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -0.5 * PI, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, 0.5 * PI);
    cr.arc(x + rad, y + h - rad, rad, 0.5 * PI, PI);
    cr.arc(x + rad, y + rad, rad, PI, 1.5 * PI);
    cr.close_path();
}

fn current_username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".to_string())
}

fn resolve_user_full_name(username: &str) -> String {
    if let Ok(passwd) = std::fs::read_to_string("/etc/passwd") {
        if let Some(name) = parse_passwd_gecos_for_user(&passwd, username) {
            return name;
        }
    }
    username.to_string()
}

pub(crate) fn parse_passwd_gecos_for_user(passwd_contents: &str, username: &str) -> Option<String> {
    for line in passwd_contents.lines() {
        let mut parts = line.split(':');
        let user = parts.next()?;
        if user == username {
            let _pw = parts.next();
            let _uid = parts.next();
            let _gid = parts.next();
            let gecos = parts.next().unwrap_or("");
            let full = gecos.split(',').next().unwrap_or("").trim();
            if !full.is_empty() {
                return Some(full.to_string());
            }
            return None;
        }
    }
    None
}

fn load_user_avatar_pixbuf(username: &str) -> Option<gdk_pixbuf::Pixbuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut candidates = vec![PathBuf::from(format!(
        "/var/lib/AccountsService/icons/{username}"
    ))];
    if let Some(h) = home {
        candidates.push(h.join(".face"));
        candidates.push(h.join(".face.icon"));
    }
    for path in candidates {
        if path.is_file() {
            if let Ok(pb) = gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 96, 96, true) {
                return Some(pb);
            }
        }
    }
    None
}

pub(crate) fn peer_initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().filter(|w| !w.is_empty()).collect();
    match words.len() {
        0 => "?".to_string(),
        1 => words[0]
            .chars()
            .take(2)
            .collect::<String>()
            .to_uppercase(),
        _ => {
            let a = words[0].chars().next().unwrap_or('?');
            let b = words[words.len() - 1].chars().next().unwrap_or('?');
            format!("{a}{b}").to_uppercase()
        }
    }
}

pub(crate) fn airdrop_mode_to_index(mode: &str) -> u32 {
    match mode.trim().to_ascii_lowercase().as_str() {
        "off" | "disabled" | "none" => 0,
        "contacts" | "contacts_only" => 1,
        _ => 2,
    }
}

pub(crate) fn index_to_airdrop_mode(idx: u32) -> &'static str {
    match idx {
        0 => "off",
        1 => "contacts",
        _ => "everyone",
    }
}

fn get_airdrop_mode_dbus_sync() -> Option<String> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = conn
        .call_sync(
            Some(LINK_BUS_NAME),
            LINK_OBJ_PATH,
            LINK_IFACE,
            "GetAirDropMode",
            None,
            Some(glib::VariantTy::new("(s)").expect("valid variant")),
            gio::DBusCallFlags::NONE,
            1500,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let (mode,) = reply.get::<(String,)>()?;
    Some(mode)
}

fn set_airdrop_mode_dbus_sync(mode: &str) -> bool {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    conn.call_sync(
        Some(LINK_BUS_NAME),
        LINK_OBJ_PATH,
        LINK_IFACE,
        "SetAirDropMode",
        Some(&(mode,).to_variant()),
        Some(glib::VariantTy::new("(b)").expect("valid variant")),
        gio::DBusCallFlags::NONE,
        2500,
        gio::Cancellable::NONE,
    )
    .is_ok()
}

fn get_connected_peers_dbus_sync() -> Vec<DiscoveredPeer> {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return Vec::new();
    };
    let Ok(reply) = conn.call_sync(
        Some(LINK_BUS_NAME),
        LINK_OBJ_PATH,
        LINK_IFACE,
        "GetConnectedDevices",
        None,
        Some(glib::VariantTy::new("(a(ssu))").expect("valid variant")),
        gio::DBusCallFlags::NONE,
        1500,
        gio::Cancellable::NONE,
    ) else {
        return Vec::new();
    };
    let Some((devices,)) = reply.get::<(Vec<(String, String, u32)>,)>() else {
        return Vec::new();
    };
    devices
        .into_iter()
        .map(|(id, name, _signal)| {
            let subtitle = if id.starts_with("localsend:") {
                "LocalSend".to_string()
            } else {
                "AirDrop".to_string()
            };
            DiscoveredPeer { id, name, subtitle }
        })
        .collect()
}

fn scan_airdrop_peers_dbus_sync(seconds: u32) -> Vec<DiscoveredPeer> {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return Vec::new();
    };
    let Ok(reply) = conn.call_sync(
        Some(LINK_BUS_NAME),
        LINK_OBJ_PATH,
        LINK_IFACE,
        "ScanAirDropPeers",
        Some(&(seconds,).to_variant()),
        Some(glib::VariantTy::new("(a(sss))").expect("valid variant")),
        gio::DBusCallFlags::NONE,
        ((seconds + 4) * 1000) as i32,
        gio::Cancellable::NONE,
    ) else {
        return Vec::new();
    };
    let Some((peers,)) = reply.get::<(Vec<(String, String, String)>,)>() else {
        return Vec::new();
    };
    peers
        .into_iter()
        .map(|(id, name, model_or_addr)| DiscoveredPeer {
            id,
            name,
            subtitle: model_or_addr,
        })
        .collect()
}

fn send_airdrop_file_dbus_sync(path: &Path, target_id: &str) -> bool {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    let Ok(reply) = conn.call_sync(
        Some(LINK_BUS_NAME),
        LINK_OBJ_PATH,
        LINK_IFACE,
        "SendAirDropFile",
        Some(&(target_id.to_string(), path.to_string_lossy().to_string()).to_variant()),
        Some(glib::VariantTy::new("(bs)").expect("valid variant")),
        gio::DBusCallFlags::NONE,
        15_000,
        gio::Cancellable::NONE,
    ) else {
        return false;
    };
    reply
        .get::<(bool, String)>()
        .map(|(ok, _)| ok)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_passwd_gecos_extracts_full_name() {
        let sample = "root:x:0:0:root:/root:/bin/bash\ncristian:x:1000:1000:Cristian Graciano Vera González,,,:/home/cristian:/bin/bash\nnobody:x:65534:65534::/nonexistent:/usr/sbin/nologin\n";
        assert_eq!(
            parse_passwd_gecos_for_user(sample, "cristian").as_deref(),
            Some("Cristian Graciano Vera González")
        );
        assert_eq!(parse_passwd_gecos_for_user(sample, "nobody"), None);
        assert_eq!(parse_passwd_gecos_for_user(sample, "missing"), None);
    }

    #[test]
    fn airdrop_mode_roundtrip() {
        assert_eq!(airdrop_mode_to_index("off"), 0);
        assert_eq!(airdrop_mode_to_index("contacts"), 1);
        assert_eq!(airdrop_mode_to_index("everyone"), 2);
        assert_eq!(index_to_airdrop_mode(0), "off");
        assert_eq!(index_to_airdrop_mode(1), "contacts");
        assert_eq!(index_to_airdrop_mode(2), "everyone");
    }

    #[test]
    fn peer_initials_handles_single_and_multi_word_names() {
        assert_eq!(peer_initials("Cristian Graciano Vera González"), "CG");
        assert_eq!(peer_initials("iPhone"), "IP");
        assert_eq!(peer_initials("   "), "?");
    }
}
