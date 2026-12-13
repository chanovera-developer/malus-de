use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CssProvider, DrawingArea, DropTarget, Fixed, GestureClick,
    GestureDrag, Image, Label, ListBox, ListBoxRow, Orientation, Overlay, PolicyType, Popover,
    ScrolledWindow,
};
use malus_de_common::i18n::{t, tf};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

thread_local! {
    static SIDEBAR_INSTANCES: RefCell<Vec<Weak<SidebarInner>>> = const { RefCell::new(Vec::new()) };
    static FAV_SHIFT_CSS_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static JUST_PINNED_FAVORITE_KEY: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn update_favorite_shift_css(step_px: f64) {
    let px = step_px.round().max(20.0) as i32;
    let css = format!(
        ".branches-sidebar-row-favorite.branches-fav-shift-up {{ transform: translateY(-{px}px); }}\n\
         .branches-sidebar-row-favorite.branches-fav-shift-down {{ transform: translateY({px}px); }}\n"
    );
    FAV_SHIFT_CSS_PROVIDER.with(|cell| {
        let mut guard = cell.borrow_mut();
        if let Some(provider) = guard.as_ref() {
            provider.load_from_string(&css);
            return;
        }
        let provider = CssProvider::new();
        provider.load_from_string(&css);
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER + 20,
            );
        }
        *guard = Some(provider);
    });
}

pub fn refresh_all_sidebars() {
    SIDEBAR_INSTANCES.with(|instances| {
        let mut list = instances.borrow_mut();
        list.retain(|weak| {
            if let Some(inner) = weak.upgrade() {
                inner.sync_default_rows_visibility();
                inner.rebuild_favorites();
                inner.rebuild_devices();
                inner.rebuild_tags();
                true
            } else {
                false
            }
        });
    });
    JUST_PINNED_FAVORITE_KEY.with(|cell| {
        cell.borrow_mut().take();
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarConfigSlot {
    Recents,
    Shared,
    Applications,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    Projects,
    Home,
    CloudStorage,
    Computer,
    MalusLink,
    Network,
    Trash,
}

impl SidebarConfigSlot {
    fn is_enabled_in(self, cfg: &malus_de_common::config::BranchesConfig) -> bool {
        match self {
            Self::Recents => cfg.sidebar_show_recents,
            Self::Shared => cfg.sidebar_show_shared,
            Self::Applications => cfg.sidebar_show_applications,
            Self::Desktop => cfg.sidebar_show_desktop,
            Self::Documents => cfg.sidebar_show_documents,
            Self::Downloads => cfg.sidebar_show_downloads,
            Self::Pictures => cfg.sidebar_show_pictures,
            Self::Music => cfg.sidebar_show_music,
            Self::Videos => cfg.sidebar_show_videos,
            Self::Projects => true,
            Self::CloudStorage => cfg.sidebar_show_cloud_storage,
            Self::Home => cfg.sidebar_show_home,
            Self::Computer => cfg.sidebar_show_computer || cfg.sidebar_show_hard_disks,
            Self::MalusLink => cfg.sidebar_show_malus_link,
            Self::Network => cfg.sidebar_show_local_network,
            Self::Trash => cfg.sidebar_show_trash,
        }
    }
    fn is_location(self) -> bool {
        matches!(
            self,
            Self::CloudStorage
                | Self::Home
                | Self::Computer
                | Self::MalusLink
                | Self::Network
                | Self::Trash
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarSection {
    Favorites = 0,
    Locations = 1,
    Tags = 2,
}

#[derive(Clone)]
struct SectionChevronControl {
    row: ListBoxRow,
    chevron: DrawingArea,
    angle: Rc<Cell<f64>>,
    anim_gen: Rc<Cell<u64>>,
}

impl SectionChevronControl {
    fn animate_to(&self, collapsed: bool) {
        if collapsed {
            self.row.add_css_class("collapsed");
        } else {
            self.row.remove_css_class("collapsed");
        }
        let target = if collapsed {
            -std::f64::consts::FRAC_PI_2
        } else {
            0.0
        };
        let start_angle = self.angle.get();
        if (target - start_angle).abs() < 0.001 || self.chevron.root().is_none() {
            self.angle.set(target);
            self.chevron.queue_draw();
            return;
        }
        let gen = self.anim_gen.get().wrapping_add(1);
        self.anim_gen.set(gen);
        let angle_cell = self.angle.clone();
        let gen_cell = self.anim_gen.clone();
        let start_us: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
        let duration_us = 180_000.0;
        self.chevron.add_tick_callback(move |area, clock| {
            if gen_cell.get() != gen {
                return glib::ControlFlow::Break;
            }
            let now = clock.frame_time();
            let t0 = match start_us.get() {
                Some(v) => v,
                None => {
                    start_us.set(Some(now));
                    now
                }
            };
            let raw = ((now - t0) as f64 / duration_us).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - raw).powi(3);
            angle_cell.set(start_angle + (target - start_angle) * eased);
            area.queue_draw();
            if raw >= 1.0 {
                angle_cell.set(target);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
}

#[derive(Clone)]
enum FavoriteBlueprint {
    Applications {
        title: String,
    },
    BuiltinFolder {
        slot: SidebarConfigSlot,
        title: String,
        icon_name: &'static str,
        path: PathBuf,
    },
    CustomFolder {
        title: String,
        path: PathBuf,
    },
}

impl FavoriteBlueprint {
    fn key(&self) -> String {
        match self {
            Self::Applications { .. } => "@applications".to_string(),
            Self::BuiltinFolder { path, .. } | Self::CustomFolder { path, .. } => {
                path.to_string_lossy().into_owned()
            }
        }
    }

    fn title(&self) -> &str {
        match self {
            Self::Applications { title }
            | Self::BuiltinFolder { title, .. }
            | Self::CustomFolder { title, .. } => title,
        }
    }

    fn icon_name(&self) -> &'static str {
        match self {
            Self::Applications { .. } => "system-software-install-symbolic",
            Self::BuiltinFolder { icon_name, .. } => icon_name,
            Self::CustomFolder { path, .. } => {
                if path.is_dir() {
                    "folder-symbolic"
                } else {
                    "text-x-generic-symbolic"
                }
            }
        }
    }
}

#[derive(Default)]
struct InsertionIndicatorState {
    current_y: Option<f64>,
    target_y: Option<f64>,
    insert_index: Option<usize>,
    owner_gen: u64,
    animating: bool,
}

#[derive(Clone)]
struct FavoriteRowMeta {
    key: String,
    title: String,
    icon_name: &'static str,
    row: ListBoxRow,
}

struct SidebarInner {
    list_box: ListBox,
    sidebar_overlay: Overlay,
    overlay_canvas: DrawingArea,
    ghost_fixed: Fixed,
    insertion_state: Rc<RefCell<InsertionIndicatorState>>,
    default_removable_rows: Vec<(SidebarConfigSlot, PathBuf, ListBoxRow)>,
    favorites_header: ListBoxRow,
    section_chevrons: [SectionChevronControl; 3],
    section_collapsed: Rc<Cell<[bool; 3]>>,
    section_anim_gen: Rc<Cell<[u64; 3]>>,
    builtin_favorites: Vec<FavoriteBlueprint>,
    favorite_rows: RefCell<Vec<FavoriteRowMeta>>,
    devices_anchor: ListBoxRow,
    device_rows: RefCell<Vec<ListBoxRow>>,
    tags_header: ListBoxRow,
    tag_rows: RefCell<Vec<ListBoxRow>>,
    volume_monitor: gio::VolumeMonitor,
    signal_ids: RefCell<Vec<glib::SignalHandlerId>>,
    on_navigate: Rc<dyn Fn(PathBuf)>,
    on_applications: Rc<dyn Fn()>,
    on_tag_selected: Rc<dyn Fn(String)>,
    on_files_dropped: Rc<dyn Fn()>,
    self_weak: RefCell<Weak<SidebarInner>>,
}

pub struct Sidebar {
    container: ScrolledWindow,
    list_box: ListBox,
    #[allow(dead_code)]
    inner: Rc<SidebarInner>,
}

struct SidebarEntry {
    title: String,
    icon_name: &'static str,
    path: PathBuf,
}

fn resolve_user_dir(home: &Path, xdg_key: &str, spanish_name: &str, english_name: &str) -> PathBuf {
    let config_file = home.join(".config/user-dirs.dirs");
    if let Ok(content) = std::fs::read_to_string(&config_file) {
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with(xdg_key) && trimmed.contains('=') {
                if let Some((_, raw_val)) = trimmed.split_once('=') {
                    let val = raw_val.trim().trim_matches('"');
                    let expanded = val.replace("$HOME", &home.to_string_lossy());
                    let p = PathBuf::from(expanded);
                    return p;
                }
            }
        }
    }

    let es_dir = home.join(spanish_name);
    if es_dir.exists() {
        return es_dir;
    }
    let en_dir = home.join(english_name);
    if en_dir.exists() {
        return en_dir;
    }

    if malus_de_common::is_spanish_locale() {
        es_dir
    } else {
        en_dir
    }
}

impl Sidebar {
    pub fn new<
        F: Fn(PathBuf) + 'static,
        R: Fn() + 'static,
        A: Fn() + 'static,
        T: Fn(String) + 'static,
        D: Fn() + 'static,
        C: Fn() -> PathBuf + 'static,
    >(
        on_navigate: F,
        on_recents: R,
        on_applications: A,
        on_tag_selected: T,
        on_files_dropped: D,
        get_current_folder: C,
    ) -> Self {
        let on_navigate: Rc<dyn Fn(PathBuf)> = Rc::new(on_navigate);
        let on_recents = Rc::new(on_recents);
        let on_applications = Rc::new(on_applications);
        let on_tag_selected = Rc::new(on_tag_selected);
        let on_files_dropped: Rc<dyn Fn()> = Rc::new(on_files_dropped);
        let get_current_folder: Rc<dyn Fn() -> PathBuf> = Rc::new(get_current_folder);

        let list_box = ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Single)
            .activate_on_single_click(true)
            .css_classes(["branches-sidebar"])
            .hexpand(true)
            .vexpand(false)
            .build();

        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/"));
        let shared_path = resolve_user_dir(&home, "XDG_PUBLICSHARE_DIR", "Público", "Public");

        // 0. Accesos superiores sin encabezado (Recientes y Compartidos, estilo Finder)
        let recents_row = create_virtual_row(
            t("branches.sidebar.recents"),
            "document-open-recent-symbolic",
            "target_recents",
        );
        attach_virtual_row_handlers(&recents_row, on_recents.clone(), "@recents");
        list_box.append(&recents_row);

        let mut default_removable_rows: Vec<(SidebarConfigSlot, PathBuf, ListBoxRow)> = Vec::new();
        default_removable_rows.push((
            SidebarConfigSlot::Recents,
            PathBuf::from("@recents"),
            recents_row,
        ));

        let shared_title = t("branches.sidebar.shared");
        let shared_row = create_sidebar_row(
            shared_title,
            "folder-publicshare-symbolic",
            shared_path.clone(),
            true,
        );
        attach_folder_navigation_handlers(
            &shared_row,
            &on_navigate,
            shared_path.clone(),
            shared_title.to_string(),
            "folder-publicshare-symbolic",
            SidebarRemovalKind::DefaultEntry,
        );
        attach_folder_drop_target(&shared_row, shared_path.clone(), &on_files_dropped);
        list_box.append(&shared_row);
        default_removable_rows.push((SidebarConfigSlot::Shared, shared_path, shared_row));

        // 1. Sección Favoritos (unificada: favoritos predeterminados + carpetas ancladas, reordenables)
        let (favorites_header, favorites_chevron) =
            add_section_title(&list_box, t("branches.sidebar.section_favorites"));
        let apps_title = t("branches.sidebar.applications").to_string();

        let desktop_path = resolve_user_dir(&home, "XDG_DESKTOP_DIR", "Escritorio", "Desktop");
        let docs_path = resolve_user_dir(&home, "XDG_DOCUMENTS_DIR", "Documentos", "Documents");
        let downloads_path = resolve_user_dir(&home, "XDG_DOWNLOAD_DIR", "Descargas", "Downloads");
        let pictures_path = resolve_user_dir(&home, "XDG_PICTURES_DIR", "Imágenes", "Pictures");
        let music_path = resolve_user_dir(&home, "XDG_MUSIC_DIR", "Música", "Music");
        let videos_path = resolve_user_dir(&home, "XDG_VIDEOS_DIR", "Vídeos", "Videos");
        let projects_path = resolve_user_dir(&home, "XDG_PROJECTS_DIR", "Proyectos", "Projects");
        let trash_path = home.join(".local/share/Trash/files");

        let builtin_favorites = vec![
            FavoriteBlueprint::Applications { title: apps_title },
            FavoriteBlueprint::BuiltinFolder {
                slot: SidebarConfigSlot::Desktop,
                title: t("branches.sidebar.desktop").to_string(),
                icon_name: "user-desktop-symbolic",
                path: desktop_path,
            },
            FavoriteBlueprint::BuiltinFolder {
                slot: SidebarConfigSlot::Documents,
                title: t("branches.sidebar.documents").to_string(),
                icon_name: "folder-documents-symbolic",
                path: docs_path,
            },
            FavoriteBlueprint::BuiltinFolder {
                slot: SidebarConfigSlot::Downloads,
                title: t("branches.sidebar.downloads").to_string(),
                icon_name: "folder-download-symbolic",
                path: downloads_path,
            },
            FavoriteBlueprint::BuiltinFolder {
                slot: SidebarConfigSlot::Pictures,
                title: t("branches.sidebar.pictures").to_string(),
                icon_name: "folder-pictures-symbolic",
                path: pictures_path,
            },
            FavoriteBlueprint::BuiltinFolder {
                slot: SidebarConfigSlot::Music,
                title: t("branches.sidebar.music").to_string(),
                icon_name: "folder-music-symbolic",
                path: music_path,
            },
            FavoriteBlueprint::BuiltinFolder {
                slot: SidebarConfigSlot::Videos,
                title: t("branches.sidebar.videos").to_string(),
                icon_name: "folder-videos-symbolic",
                path: videos_path,
            },
            FavoriteBlueprint::BuiltinFolder {
                slot: SidebarConfigSlot::Projects,
                title: t("branches.sidebar.projects").to_string(),
                icon_name: "folder-projects-symbolic",
                path: projects_path,
            },
        ];

        // 2. Sección Ubicaciones (estilo macOS Finder: usuario, equipo, red, papelera)
        let (locations_header, locations_chevron) =
            add_section_title(&list_box, t("branches.sidebar.section_locations"));
        let home_label = home
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| t("branches.sidebar.home").to_string());
        let cloud_path = crate::operations::cloud_storage_dir();
        let locations = [
            (
                SidebarConfigSlot::CloudStorage,
                SidebarEntry {
                    title: t("branches.settings.sidebar_cloud_storage").to_string(),
                    icon_name: "folder-remote-symbolic",
                    path: cloud_path.clone(),
                },
            ),
            (
                SidebarConfigSlot::Home,
                SidebarEntry {
                    title: home_label,
                    icon_name: "user-home-symbolic",
                    path: home.clone(),
                },
            ),
            (
                SidebarConfigSlot::Computer,
                SidebarEntry {
                    title: t("branches.sidebar.this_computer").to_string(),
                    icon_name: "drive-harddisk-symbolic",
                    path: PathBuf::from("/"),
                },
            ),
            (
                SidebarConfigSlot::MalusLink,
                SidebarEntry {
                    title: t("branches.settings.sidebar_malus_link").to_string(),
                    icon_name: "network-wireless-symbolic",
                    path: PathBuf::from("@malus-link"),
                },
            ),
            (
                SidebarConfigSlot::Network,
                SidebarEntry {
                    title: t("branches.sidebar.network").to_string(),
                    icon_name: "network-workgroup-symbolic",
                    path: PathBuf::from("/mnt"),
                },
            ),
            (
                SidebarConfigSlot::Trash,
                SidebarEntry {
                    title: t("branches.sidebar.trash").to_string(),
                    icon_name: "user-trash-symbolic",
                    path: trash_path,
                },
            ),
        ];

        let mut devices_anchor: Option<ListBoxRow> = None;
        for (slot, entry) in locations {
            let is_network_entry = slot == SidebarConfigSlot::Network;
            let is_malus_link_entry = slot == SidebarConfigSlot::MalusLink;
            let is_cloud_entry = slot == SidebarConfigSlot::CloudStorage;
            let is_trash_entry = entry.path.ends_with("Trash/files");
            let row = create_sidebar_row(&entry.title, entry.icon_name, entry.path.clone(), false);
            if is_malus_link_entry {
                unsafe {
                    row.set_data("target_malus_link", true);
                }
                let click = GestureClick::new();
                click.set_button(gdk::BUTTON_PRIMARY);
                let row_ref = row.clone();
                click.connect_released(move |_, _, _, _| {
                    let _ = row_ref.activate_action("win.show_malus_link", None);
                });
                row.add_controller(click);
                default_removable_rows.push((slot, PathBuf::from("@malus-link"), row.clone()));
            } else if is_cloud_entry {
                unsafe {
                    row.set_data("target_cloud", entry.path.clone());
                }
                let click = GestureClick::new();
                click.set_button(gdk::BUTTON_PRIMARY);
                let nav_cb = on_navigate.clone();
                let target_cloud = entry.path.clone();
                click.connect_released(move |_, _, _, _| {
                    let _ = std::fs::create_dir_all(&target_cloud);
                    let cfg = malus_de_common::config::BranchesConfig::load();
                    crate::operations::sync_desktop_and_documents_links(
                        cfg.sync_desktop_and_documents,
                    );
                    nav_cb(target_cloud.clone());
                });
                row.add_controller(click);
                attach_folder_drop_target(&row, entry.path.clone(), &on_files_dropped);
                default_removable_rows.push((slot, PathBuf::from("@cloud"), row.clone()));
            } else if is_network_entry {
                unsafe {
                    row.set_data("target_network", true);
                }
                let click = GestureClick::new();
                click.set_button(gdk::BUTTON_PRIMARY);
                let lb_ref = list_box.clone();
                let nav_cb = on_navigate.clone();
                click.connect_released(move |_, _, _, _| {
                    let win = lb_ref.root().and_downcast::<gtk4::Window>();
                    let cb = nav_cb.clone();
                    crate::network::open_network_location(win.as_ref(), move |p| cb(p));
                });
                row.add_controller(click);
                attach_network_context_menu(&row, &on_navigate);
                default_removable_rows.push((slot, PathBuf::from("@network"), row.clone()));
            } else if is_trash_entry {
                attach_primary_and_middle_folder_nav(&row, &on_navigate, entry.path.clone());
                attach_folder_drop_target(&row, entry.path.clone(), &on_files_dropped);
                attach_trash_context_menu(&row);
                default_removable_rows.push((slot, PathBuf::from("@trash"), row.clone()));
            } else {
                let removable = if entry.path == home {
                    SidebarRemovalKind::DefaultEntry
                } else {
                    SidebarRemovalKind::None
                };
                attach_folder_navigation_handlers(
                    &row,
                    &on_navigate,
                    entry.path.clone(),
                    entry.title.clone(),
                    entry.icon_name,
                    removable,
                );
                if entry.path != Path::new("/") {
                    attach_folder_drop_target(&row, entry.path.clone(), &on_files_dropped);
                }
                default_removable_rows.push((slot, entry.path, row.clone()));
            }
            list_box.append(&row);
            devices_anchor = Some(row);
        }
        let devices_anchor = devices_anchor.expect("locations no vacío");

        // 3. Sección Etiquetas (Tags)
        let (tags_header, tags_chevron) =
            add_section_title(&list_box, t("branches.sidebar.section_tags"));

        // Manejador centralizado de activación de filas del ListBox
        let nav_for_lb = on_navigate.clone();
        let recents_for_lb = on_recents.clone();
        let apps_for_lb = on_applications.clone();
        let tag_for_lb = on_tag_selected.clone();
        let lb_for_net = list_box.clone();
        list_box.connect_row_activated(move |_lb, row| {
            if unsafe { row.data::<bool>("target_recents") }.is_some() {
                recents_for_lb();
            } else if unsafe { row.data::<bool>("target_applications") }.is_some() {
                apps_for_lb();
            } else if unsafe { row.data::<bool>("target_malus_link") }.is_some() {
                let _ = row.activate_action("win.show_malus_link", None);
            } else if unsafe { row.data::<bool>("target_all_tags") }.is_some() {
                let _ = row.activate_action("win.show_all_tags", None);
            } else if let Some(sf_id_ptr) = unsafe { row.data::<i64>("smart_folder_id") } {
                let sf_id = unsafe { *sf_id_ptr.as_ref() };
                let _ = row.activate_action("win.open_smart_folder", Some(&sf_id.to_variant()));
            } else if let Some(cloud_obj) = unsafe { row.data::<PathBuf>("target_cloud") } {
                let p = unsafe { cloud_obj.as_ref() }.clone();
                let _ = std::fs::create_dir_all(&p);
                let cfg = malus_de_common::config::BranchesConfig::load();
                crate::operations::sync_desktop_and_documents_links(
                    cfg.sync_desktop_and_documents,
                );
                nav_for_lb(p);
            } else if unsafe { row.data::<bool>("target_network") }.is_some() {
                let win = lb_for_net.root().and_downcast::<gtk4::Window>();
                let cb = nav_for_lb.clone();
                crate::network::open_network_location(win.as_ref(), move |p| cb(p));
            } else if let Some(path_obj) = unsafe { row.data::<PathBuf>("target_path") } {
                let p = unsafe { path_obj.as_ref() }.clone();
                if p.is_dir() {
                    nav_for_lb(p);
                } else {
                    let _ = crate::fs_backend::open_file(&p);
                }
            } else if let Some(tag_obj) = unsafe { row.data::<String>("target_tag") } {
                let t = unsafe { tag_obj.as_ref() }.clone();
                tag_for_lb(t);
            }
        });

        let sidebar_content = GtkBox::new(Orientation::Vertical, 0);
        sidebar_content.set_vexpand(true);
        sidebar_content.set_hexpand(true);
        sidebar_content.append(&list_box);

        // Zona vacía exclusiva debajo de las filas: recibe carpetas arrastradas para anclarlas
        // al final de Favoritos.
        let empty_drop_zone = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .vexpand(true)
            .hexpand(true)
            .css_classes(["branches-sidebar-empty-drop"])
            .build();
        sidebar_content.append(&empty_drop_zone);

        let insertion_state = Rc::new(RefCell::new(InsertionIndicatorState::default()));
        let overlay_canvas = DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .can_target(false)
            .css_classes(["branches-sidebar-drop-overlay"])
            .build();
        {
            let st_draw = insertion_state.clone();
            overlay_canvas.set_draw_func(move |da, cr, w, _h| {
                let Some(y) = st_draw.borrow().current_y else {
                    return;
                };
                let accent = da.color();
                let line_left = 10.0;
                let ring_r = 3.2;
                let ring_cx = line_left + ring_r;
                let line_start = ring_cx + ring_r - 0.5;
                let line_end = (w as f64 - 10.0).max(line_start + 12.0);

                cr.set_source_rgba(
                    accent.red() as f64,
                    accent.green() as f64,
                    accent.blue() as f64,
                    0.96,
                );
                cr.set_line_width(2.0);
                cr.set_line_cap(gtk4::cairo::LineCap::Round);
                cr.move_to(line_start, y);
                cr.line_to(line_end, y);
                let _ = cr.stroke();

                cr.arc(ring_cx, y, ring_r, 0.0, std::f64::consts::TAU);
                if malus_de_common::config::is_dark_mode_active() {
                    cr.set_source_rgba(0.16, 0.16, 0.19, 0.96);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
                }
                let _ = cr.fill_preserve();
                cr.set_source_rgba(
                    accent.red() as f64,
                    accent.green() as f64,
                    accent.blue() as f64,
                    0.98,
                );
                cr.set_line_width(1.8);
                let _ = cr.stroke();
            });
        }

        let ghost_fixed = Fixed::new();
        ghost_fixed.set_can_target(false);
        ghost_fixed.set_hexpand(true);
        ghost_fixed.set_vexpand(true);

        let sidebar_overlay = Overlay::new();
        sidebar_overlay.set_hexpand(true);
        sidebar_overlay.set_vexpand(true);
        sidebar_overlay.set_child(Some(&sidebar_content));
        sidebar_overlay.add_overlay(&overlay_canvas);
        sidebar_overlay.add_overlay(&ghost_fixed);

        let container = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .overlay_scrolling(true)
            .css_classes(["branches-sidebar-scroll"])
            .hexpand(true)
            .vexpand(true)
            .child(&sidebar_overlay)
            .build();
        if let Some(vp) = container
            .child()
            .and_then(|c| c.downcast::<gtk4::Viewport>().ok())
        {
            vp.set_scroll_to_focus(false);
        }

        // Clic derecho en el área libre del sidebar permite añadir carpetas a Favoritos o restaurar predeterminados
        let bg_right_click = GestureClick::new();
        bg_right_click.set_button(gdk::BUTTON_SECONDARY);
        let empty_zone_menu = empty_drop_zone.clone();
        let get_cur_bg = get_current_folder.clone();
        bg_right_click.connect_pressed(move |g, _n, x, y| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            show_add_bookmark_popover(&empty_zone_menu, Some((x, y)), &get_cur_bg);
        });
        empty_drop_zone.add_controller(bg_right_click);

        let inner = Rc::new(SidebarInner {
            list_box: list_box.clone(),
            sidebar_overlay,
            overlay_canvas,
            ghost_fixed,
            insertion_state,
            default_removable_rows,
            favorites_header: favorites_header.clone(),
            section_chevrons: [
                favorites_chevron.clone(),
                locations_chevron.clone(),
                tags_chevron.clone(),
            ],
            section_collapsed: Rc::new(Cell::new([false; 3])),
            section_anim_gen: Rc::new(Cell::new([0; 3])),
            builtin_favorites,
            favorite_rows: RefCell::new(Vec::new()),
            devices_anchor,
            device_rows: RefCell::new(Vec::new()),
            tags_header: tags_header.clone(),
            tag_rows: RefCell::new(Vec::new()),
            volume_monitor: gio::VolumeMonitor::get(),
            signal_ids: RefCell::new(Vec::new()),
            on_navigate,
            on_applications,
            on_tag_selected,
            on_files_dropped,
            self_weak: RefCell::new(Weak::new()),
        });
        *inner.self_weak.borrow_mut() = Rc::downgrade(&inner);

        for (section, header_row) in [
            (SidebarSection::Favorites, &favorites_header),
            (SidebarSection::Locations, &locations_header),
            (SidebarSection::Tags, &tags_header),
        ] {
            let click = GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let inner_w = Rc::downgrade(&inner);
            click.connect_released(move |_, _, _, _| {
                if let Some(s) = inner_w.upgrade() {
                    s.toggle_section(section);
                }
            });
            header_row.add_controller(click);
        }

        attach_favorites_boundary_drop_target(&favorites_header, &inner, true);
        attach_favorites_boundary_drop_target(&locations_header, &inner, false);
        attach_favorites_boundary_drop_target(&empty_drop_zone, &inner, false);
        attach_favorites_drag_reorder(&inner);

        inner.sync_default_rows_visibility();
        inner.rebuild_favorites();
        inner.rebuild_devices();
        inner.rebuild_tags();
        inner.connect_volume_signals();

        SIDEBAR_INSTANCES.with(|instances| {
            instances.borrow_mut().push(Rc::downgrade(&inner));
        });

        Self {
            container,
            list_box,
            inner,
        }
    }

    pub fn widget(&self) -> &ScrolledWindow {
        &self.container
    }

    pub fn highlight_path(&self, current: &PathBuf) {
        // Recorrer las filas y marcar seleccionada la que coincida
        let mut child = self.list_box.first_child();
        while let Some(widget) = child {
            if let Some(row) = widget.downcast_ref::<ListBoxRow>() {
                if let Some(path_obj) = unsafe { row.data::<PathBuf>("target_path") } {
                    if unsafe { path_obj.as_ref() } == current {
                        self.list_box.select_row(Some(row));
                        return;
                    }
                }
            }
            child = widget.next_sibling();
        }
        self.list_box.unselect_all();
    }

    pub fn highlight_virtual(&self, data_key: &str) {
        let mut child = self.list_box.first_child();
        while let Some(widget) = child {
            if let Some(row) = widget.downcast_ref::<ListBoxRow>() {
                if unsafe { row.data::<bool>(data_key) }.is_some() {
                    self.list_box.select_row(Some(row));
                    return;
                }
            }
            child = widget.next_sibling();
        }
        self.list_box.unselect_all();
    }

    pub fn highlight_tag(&self, tag_id: &str) {
        let canonical = crate::db::canonical_tag_id(tag_id);
        let mut child = self.list_box.first_child();
        while let Some(widget) = child {
            if let Some(row) = widget.downcast_ref::<ListBoxRow>() {
                if let Some(tag_obj) = unsafe { row.data::<String>("target_tag") } {
                    if unsafe { tag_obj.as_ref() } == &canonical {
                        self.list_box.select_row(Some(row));
                        return;
                    }
                }
            }
            child = widget.next_sibling();
        }
        self.list_box.unselect_all();
    }

    /// Si la fila seleccionada en el sidebar es un marcador, activa su edición inline y devuelve `true`.
    pub fn rename_selected_bookmark(&self) -> bool {
        let Some(row) = self.list_box.selected_row() else {
            return false;
        };
        if unsafe { row.data::<bool>("is_bookmark") }.is_none() {
            return false;
        }
        let Some(path_obj) = (unsafe { row.data::<PathBuf>("target_path") }) else {
            return false;
        };
        let folder_path = unsafe { path_obj.as_ref() }.clone();
        let current_title = row
            .child()
            .and_then(|c| c.downcast::<GtkBox>().ok())
            .and_then(|hbox| {
                let mut child = hbox.first_child();
                while let Some(w) = child {
                    if let Ok(lbl) = w.clone().downcast::<Label>() {
                        return Some(lbl.text().to_string());
                    }
                    child = w.next_sibling();
                }
                None
            })
            .unwrap_or_default();
        if current_title.is_empty() {
            return false;
        }
        show_rename_bookmark_popover(&row, folder_path, current_title, None);
        true
    }
}

impl Drop for SidebarInner {
    fn drop(&mut self) {
        for id in self.signal_ids.borrow_mut().drain(..) {
            self.volume_monitor.disconnect(id);
        }
    }
}

/// Puntos de montaje del sistema que nunca deben mostrarse como "disco externo".
fn is_system_mount_path(path: &Path) -> bool {
    const SYSTEM: [&str; 13] = [
        "/",
        "/boot",
        "/boot/efi",
        "/efi",
        "/home",
        "/var",
        "/usr",
        "/tmp",
        "/proc",
        "/sys",
        "/dev",
        "/nix",
        "/snap",
    ];
    if SYSTEM.iter().any(|s| path == Path::new(s)) {
        return true;
    }
    // /run/* excepto /run/media/...
    path.starts_with("/run") && !path.starts_with("/run/media")
}

/// Montajes típicos de medios extraíbles (udisks / automontaje).
fn is_external_mount_path(path: &Path) -> bool {
    !is_system_mount_path(path)
        && (path.starts_with("/run/media") || path.starts_with("/media"))
        && path != Path::new("/run/media")
        && path != Path::new("/media")
}

fn eject_or_unmount(mount: &gio::Mount, parent: Option<gtk4::Window>) {
    let op = gtk4::MountOperation::new(parent.as_ref());
    let name = mount.name();
    let report = move |res: Result<(), glib::Error>| {
        if let Err(e) = res {
            tracing::warn!("No se pudo expulsar {}: {}", name, e);
        }
    };
    if mount.can_eject() {
        mount.eject_with_operation(
            gio::MountUnmountFlags::NONE,
            Some(&op),
            gio::Cancellable::NONE,
            report,
        );
    } else {
        mount.unmount_with_operation(
            gio::MountUnmountFlags::NONE,
            Some(&op),
            gio::Cancellable::NONE,
            report,
        );
    }
}

/// Busca el montaje expulsable o desmontable más específico que contiene `path`.
pub fn find_ejectable_mount_for_path(path: &Path) -> Option<gio::Mount> {
    let monitor = gio::VolumeMonitor::get();
    let mut best: Option<(usize, gio::Mount)> = None;
    for mount in monitor.mounts() {
        if mount.is_shadowed() || !(mount.can_eject() || mount.can_unmount()) {
            continue;
        }
        let Some(root) = mount
            .root()
            .path()
            .or_else(|| mount.default_location().path())
        else {
            continue;
        };
        let is_network = crate::network::is_network_gio_mount(&mount);
        if !is_network && is_system_mount_path(&root) {
            continue;
        }
        if path.starts_with(&root) {
            let depth = root.components().count();
            if best.as_ref().is_none_or(|(d, _)| depth > *d) {
                best = Some((depth, mount));
            }
        }
    }
    best.map(|(_, m)| m)
}

/// Expulsa o desmonta el volumen asociado a `path` si corresponde a un montaje removible o de red.
pub fn eject_mount_for_path(path: &Path, parent: Option<gtk4::Window>) -> bool {
    if let Some(mount) = find_ejectable_mount_for_path(path) {
        eject_or_unmount(&mount, parent);
        return true;
    }
    false
}

fn eject_volume(volume: &gio::Volume, parent: Option<gtk4::Window>) {
    let op = gtk4::MountOperation::new(parent.as_ref());
    volume.eject_with_operation(
        gio::MountUnmountFlags::NONE,
        Some(&op),
        gio::Cancellable::NONE,
        |res| {
            if let Err(e) = res {
                tracing::warn!("No se pudo expulsar el volumen: {}", e);
            }
        },
    );
}

fn add_eject_button(row: &ListBoxRow, on_click: impl Fn() + 'static) {
    let btn = Button::builder()
        .icon_name("media-eject-symbolic")
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("branches.sidebar.eject_tooltip"))
        .css_classes(["branches-sidebar-eject-btn"])
        .build();
    btn.connect_clicked(move |_| on_click());
    if let Some(hbox) = sidebar_row_content_box(row) {
        hbox.append(&btn);
    }
}

impl SidebarInner {
    fn is_section_collapsed(&self, section: SidebarSection) -> bool {
        self.section_collapsed.get()[section as usize]
    }

    fn toggle_section(self: &Rc<Self>, section: SidebarSection) {
        let next = !self.is_section_collapsed(section);
        self.set_section_collapsed(section, next);
    }

    fn collect_section_rows(&self, section: SidebarSection) -> Vec<ListBoxRow> {
        match section {
            SidebarSection::Favorites => self
                .favorite_rows
                .borrow()
                .iter()
                .map(|m| m.row.clone())
                .collect(),
            SidebarSection::Locations => {
                let cfg = malus_de_common::config::BranchesConfig::load();
                let hidden = crate::db::open_db()
                    .map(|conn| crate::db::get_hidden_sidebar_paths(&conn))
                    .unwrap_or_default();
                let mut rows: Vec<ListBoxRow> = self
                    .default_removable_rows
                    .iter()
                    .filter(|(slot, path, _)| {
                        slot.is_location() && slot.is_enabled_in(&cfg) && !hidden.contains(path)
                    })
                    .map(|(_, _, r)| r.clone())
                    .collect();
                rows.extend(self.device_rows.borrow().iter().cloned());
                rows
            }
            SidebarSection::Tags => self.tag_rows.borrow().iter().cloned().collect(),
        }
    }

    fn set_section_collapsed(self: &Rc<Self>, section: SidebarSection, collapsed: bool) {
        let idx = section as usize;
        let mut states = self.section_collapsed.get();
        if states[idx] == collapsed {
            return;
        }
        states[idx] = collapsed;
        self.section_collapsed.set(states);

        let mut gens = self.section_anim_gen.get();
        gens[idx] = gens[idx].wrapping_add(1);
        let expected_gen = gens[idx];
        self.section_anim_gen.set(gens);

        self.section_chevrons[idx].animate_to(collapsed);

        let rows = self.collect_section_rows(section);
        if collapsed {
            for row in &rows {
                row.add_css_class("branches-sidebar-row-collapsing");
                if let Some(rev) = sidebar_row_revealer(row) {
                    rev.set_reveal_child(false);
                }
            }
            let gens_ref = self.section_anim_gen.clone();
            let states_ref = self.section_collapsed.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                if gens_ref.get()[idx] == expected_gen && states_ref.get()[idx] {
                    for row in rows {
                        row.set_visible(false);
                    }
                }
            });
        } else {
            for row in &rows {
                if !row.is_visible() {
                    if let Some(rev) = sidebar_row_revealer(row) {
                        rev.set_transition_duration(0);
                        rev.set_reveal_child(false);
                        rev.set_transition_duration(190);
                    }
                    row.add_css_class("branches-sidebar-row-collapsing");
                    row.set_visible(true);
                }
            }
            let gens_ref = self.section_anim_gen.clone();
            let states_ref = self.section_collapsed.clone();
            glib::idle_add_local_once(move || {
                if gens_ref.get()[idx] == expected_gen && !states_ref.get()[idx] {
                    for row in rows {
                        row.remove_css_class("branches-sidebar-row-collapsing");
                        if let Some(rev) = sidebar_row_revealer(&row) {
                            rev.set_reveal_child(true);
                        }
                    }
                }
            });
        }
    }

    fn sync_default_rows_visibility(&self) {
        let cfg = malus_de_common::config::BranchesConfig::load();
        let hidden = crate::db::open_db()
            .map(|conn| crate::db::get_hidden_sidebar_paths(&conn))
            .unwrap_or_default();
        let locations_collapsed = self.is_section_collapsed(SidebarSection::Locations);
        for (slot, path, row) in &self.default_removable_rows {
            let enabled = slot.is_enabled_in(&cfg) && !hidden.contains(path);
            if slot.is_location() && locations_collapsed {
                set_row_collapsed_instant(row, true);
            } else if enabled {
                set_row_collapsed_instant(row, false);
            } else {
                row.set_visible(false);
            }
        }
    }

    fn connect_volume_signals(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let rebuild: Rc<dyn Fn()> = Rc::new(move || {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(inner) = weak.upgrade() {
                    inner.rebuild_devices();
                }
            });
        });
        let m = &self.volume_monitor;
        let mut ids = Vec::new();
        let r = rebuild.clone();
        ids.push(m.connect_mount_added(move |_, _| r()));
        let r = rebuild.clone();
        ids.push(m.connect_mount_removed(move |_, _| r()));
        let r = rebuild.clone();
        ids.push(m.connect_mount_changed(move |_, _| r()));
        let r = rebuild.clone();
        ids.push(m.connect_volume_added(move |_, _| r()));
        let r = rebuild.clone();
        ids.push(m.connect_volume_removed(move |_, _| r()));
        let r = rebuild.clone();
        ids.push(m.connect_volume_changed(move |_, _| r()));
        let r = rebuild.clone();
        ids.push(m.connect_drive_connected(move |_, _| r()));
        let r = rebuild;
        ids.push(m.connect_drive_disconnected(move |_, _| r()));
        *self.signal_ids.borrow_mut() = ids;
    }

    fn rebuild_devices(&self) {
        let selected_path = self.list_box.selected_row().and_then(|r| {
            unsafe { r.data::<PathBuf>("target_path") }.map(|p| unsafe { p.as_ref() }.clone())
        });

        for old in self.device_rows.borrow_mut().drain(..) {
            self.list_box.remove(&old);
        }
        let base_idx = self.devices_anchor.index();
        if base_idx < 0 {
            return;
        }

        let cfg = malus_de_common::config::BranchesConfig::load();
        let mut rows: Vec<ListBoxRow> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();

        // 1. Montajes activos (unidades extraíbles, ópticas y recursos de red GVfs)
        for mount in self.volume_monitor.mounts() {
            if mount.is_shadowed() {
                continue;
            }
            let is_network = crate::network::is_network_gio_mount(&mount);
            let Some(root) = mount
                .root()
                .path()
                .or_else(|| mount.default_location().path())
            else {
                continue;
            };
            if !is_network && is_system_mount_path(&root) {
                continue;
            }
            let uri_lower = mount.root().uri().to_ascii_lowercase();
            let root_lower = root.to_string_lossy().to_ascii_lowercase();
            let icon_hint = gio::prelude::IconExt::to_string(&mount.icon())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let is_optical_or_media = uri_lower.starts_with("cdda://")
                || uri_lower.starts_with("mtp://")
                || uri_lower.starts_with("gphoto2://")
                || uri_lower.starts_with("afc://")
                || root_lower.contains("mtp:")
                || root_lower.contains("gphoto2:")
                || icon_hint.contains("optical")
                || icon_hint.contains("cdrom")
                || icon_hint.contains("dvd");
            let removable = mount.drive().is_some_and(|d| d.is_removable());
            let is_external = !is_network && !is_optical_or_media && (is_external_mount_path(&root) || removable);
            let is_hard_disk = !is_network && !is_optical_or_media && !is_external;

            let allowed = if is_network {
                cfg.sidebar_show_connected_servers
            } else if is_optical_or_media {
                cfg.sidebar_show_optical_media
            } else if is_external {
                cfg.sidebar_show_external_disks
            } else if is_hard_disk {
                cfg.sidebar_show_hard_disks
            } else {
                false
            };
            if !allowed {
                continue;
            }
            if !seen.insert(root.clone()) {
                continue;
            }
            let icon = if is_network {
                "folder-remote-symbolic"
            } else if is_optical_or_media {
                "media-optical-symbolic"
            } else if removable || is_external {
                "drive-removable-media-symbolic"
            } else {
                "drive-harddisk-symbolic"
            };
            let mount_name = mount.name().to_string();
            let row = create_sidebar_row(&mount_name, icon, root.clone(), false);
            attach_folder_navigation_handlers(
                &row,
                &self.on_navigate,
                root.clone(),
                mount_name,
                icon,
                SidebarRemovalKind::None,
            );
            attach_folder_drop_target(&row, root, &self.on_files_dropped);
            if mount.can_eject() || mount.can_unmount() {
                let mount = mount.clone();
                let list_box = self.list_box.clone();
                add_eject_button(&row, move || {
                    eject_or_unmount(&mount, list_box.root().and_downcast::<gtk4::Window>());
                });
            }
            rows.push(row);
        }

        // 2. Volúmenes sin montar (se montan al hacer clic)
        if cfg.sidebar_show_external_disks {
            for volume in self.volume_monitor.volumes() {
            if volume.get_mount().is_some() || !volume.can_mount() {
                continue;
            }
            if !(volume.can_eject() || volume.drive().is_some_and(|d| d.is_removable())) {
                continue;
            }
            let row = create_sidebar_row(
                volume.name().as_str(),
                "drive-removable-media-symbolic",
                PathBuf::new(),
                false,
            );
            row.add_css_class("branches-sidebar-row-unmounted");
            let mount_action: Rc<dyn Fn()> = {
                let volume = volume.clone();
                let on_navigate = self.on_navigate.clone();
                let list_box = self.list_box.clone();
                Rc::new(move || {
                    let op = gtk4::MountOperation::new(
                        list_box.root().and_downcast::<gtk4::Window>().as_ref(),
                    );
                    let vol = volume.clone();
                    let on_navigate = on_navigate.clone();
                    volume.mount(
                        gio::MountMountFlags::NONE,
                        Some(&op),
                        gio::Cancellable::NONE,
                        move |res| match res {
                            Ok(()) => {
                                if let Some(path) = vol.get_mount().and_then(|m| m.root().path()) {
                                    on_navigate(path);
                                }
                            }
                            Err(e) => tracing::warn!("No se pudo montar el volumen: {}", e),
                        },
                    );
                })
            };
            let click = GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let ma = mount_action.clone();
            click.connect_released(move |_, _, _, _| ma());
            row.add_controller(click);
            row.connect_activate(move |_| mount_action());
            if volume.can_eject() {
                let volume = volume.clone();
                let list_box = self.list_box.clone();
                add_eject_button(&row, move || {
                    eject_volume(&volume, list_box.root().and_downcast::<gtk4::Window>());
                });
            }
            rows.push(row);
        }

        // 3. Respaldo: directorios de /run/media/$USER/* y /media/*
        let mut scan_dirs = vec![PathBuf::from("/media")];
        if let Ok(user) = std::env::var("USER") {
            scan_dirs.push(PathBuf::from("/run/media").join(user));
        }
        for dir in scan_dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() || !seen.insert(p.clone()) {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let row =
                    create_sidebar_row(&name, "drive-removable-media-symbolic", p.clone(), false);
                attach_folder_navigation_handlers(
                    &row,
                    &self.on_navigate,
                    p.clone(),
                    name,
                    "drive-removable-media-symbolic",
                    SidebarRemovalKind::None,
                );
                attach_folder_drop_target(&row, p, &self.on_files_dropped);
                rows.push(row);
            }
        }
        }

        let locations_collapsed = self.is_section_collapsed(SidebarSection::Locations);
        for (i, row) in rows.iter().enumerate() {
            if locations_collapsed {
                set_row_collapsed_instant(row, true);
            }
            self.list_box.insert(row, base_idx + 1 + i as i32);
        }
        if let Some(sel) = selected_path {
            for row in &rows {
                if let Some(p) = unsafe { row.data::<PathBuf>("target_path") } {
                    if unsafe { p.as_ref() } == &sel {
                        self.list_box.select_row(Some(row));
                    }
                }
            }
        }
        *self.device_rows.borrow_mut() = rows;
    }

    fn visible_favorite_keys(&self) -> Vec<String> {
        self.favorite_rows
            .borrow()
            .iter()
            .map(|m| m.key.clone())
            .collect()
    }

    fn builtin_favorite_paths(&self) -> Vec<PathBuf> {
        self.builtin_favorites
            .iter()
            .filter_map(|bp| match bp {
                FavoriteBlueprint::BuiltinFolder { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    fn show_insertion_line(&self, y: f64, insert_index: usize) -> u64 {
        let mut st = self.insertion_state.borrow_mut();
        st.owner_gen = st.owner_gen.wrapping_add(1);
        let gen = st.owner_gen;
        st.insert_index = Some(insert_index);
        st.target_y = Some(y);
        if st.current_y.is_none() {
            st.current_y = Some(y);
            drop(st);
            self.overlay_canvas.queue_draw();
            return gen;
        }
        let needs_anim = !st.animating;
        if needs_anim {
            st.animating = true;
        }
        drop(st);
        self.overlay_canvas.queue_draw();

        if needs_anim {
            let st_anim = self.insertion_state.clone();
            let canvas_anim = self.overlay_canvas.downgrade();
            glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                let Some(canvas) = canvas_anim.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let mut st = st_anim.borrow_mut();
                let (Some(curr), Some(target)) = (st.current_y, st.target_y) else {
                    st.animating = false;
                    return glib::ControlFlow::Break;
                };
                let delta = target - curr;
                if delta.abs() <= 0.6 {
                    st.current_y = Some(target);
                    st.animating = false;
                    drop(st);
                    canvas.queue_draw();
                    return glib::ControlFlow::Break;
                }
                st.current_y = Some(curr + delta * 0.42);
                drop(st);
                canvas.queue_draw();
                glib::ControlFlow::Continue
            });
        }
        gen
    }

    fn clear_insertion_line_if_gen(&self, expected_gen: u64) {
        let mut st = self.insertion_state.borrow_mut();
        if st.owner_gen == expected_gen {
            st.current_y = None;
            st.target_y = None;
            st.insert_index = None;
            st.animating = false;
            drop(st);
            self.overlay_canvas.queue_draw();
        }
    }

    fn clear_insertion_line_now(&self) {
        let mut st = self.insertion_state.borrow_mut();
        st.owner_gen = st.owner_gen.wrapping_add(1);
        st.current_y = None;
        st.target_y = None;
        st.insert_index = None;
        st.animating = false;
        drop(st);
        self.overlay_canvas.queue_draw();
    }

    fn pin_files_into_favorites_at(&self, files: &[gio::File], insert_index: usize) -> bool {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for file in files {
            if let Some(path) = file.path() {
                if path.is_dir() && can_bookmark_path(&path) && !dirs.iter().any(|p| p == &path) {
                    dirs.push(path);
                }
            }
        }
        if dirs.is_empty() {
            return false;
        }
        let Ok(mut conn) = crate::db::open_db() else {
            return false;
        };
        let builtins = self.builtin_favorite_paths();
        let mut visible_keys = self.visible_favorite_keys();
        let mut changed = false;
        let mut last_pinned_key: Option<String> = None;
        let mut target_idx = insert_index;
        for dir in dirs {
            if crate::db::pin_favorite_at(
                &mut conn,
                &dir,
                None,
                target_idx,
                &visible_keys,
                &builtins,
            )
            .unwrap_or(false)
            {
                let key = dir.to_string_lossy().into_owned();
                visible_keys =
                    crate::db::insert_or_move_favorite_key(&visible_keys, &key, target_idx);
                target_idx = (target_idx + 1).min(visible_keys.len());
                last_pinned_key = Some(key);
                changed = true;
            }
        }
        if changed {
            JUST_PINNED_FAVORITE_KEY.with(|cell| {
                *cell.borrow_mut() = last_pinned_key;
            });
            refresh_all_sidebars();
        }
        changed
    }

    fn rebuild_favorites(&self) {
        let selected_fav_key = self.list_box.selected_row().and_then(|row| {
            if unsafe { row.data::<bool>("target_applications") }.is_some() {
                Some("@applications".to_string())
            } else {
                unsafe { row.data::<PathBuf>("target_path") }
                    .map(|p| unsafe { p.as_ref() }.to_string_lossy().into_owned())
            }
        });

        for old in self.favorite_rows.borrow_mut().drain(..) {
            self.list_box.remove(&old.row);
        }

        let base_idx = self.favorites_header.index();
        if base_idx < 0 {
            return;
        }

        let cfg = malus_de_common::config::BranchesConfig::load();
        let (hidden, bookmarks, saved_order) = crate::db::open_db()
            .map(|conn| {
                (
                    crate::db::get_hidden_sidebar_paths(&conn),
                    crate::db::get_bookmarks(&conn),
                    crate::db::get_favorites_order(&conn),
                )
            })
            .unwrap_or_default();

        let mut entries: Vec<FavoriteBlueprint> = Vec::new();
        let mut seen_keys: HashSet<String> = HashSet::new();

        for bp in &self.builtin_favorites {
            let (slot, check_path) = match bp {
                FavoriteBlueprint::Applications { .. } => {
                    (SidebarConfigSlot::Applications, PathBuf::from("@applications"))
                }
                FavoriteBlueprint::BuiltinFolder { slot, path, .. } => (*slot, path.clone()),
                FavoriteBlueprint::CustomFolder { .. } => continue,
            };
            if slot.is_enabled_in(&cfg) && !hidden.contains(&check_path) {
                let key = bp.key();
                if seen_keys.insert(key) {
                    entries.push(bp.clone());
                }
            }
        }

        for bm in bookmarks {
            let key = bm.folder_path.to_string_lossy().into_owned();
            if seen_keys.insert(key) {
                entries.push(FavoriteBlueprint::CustomFolder {
                    title: bm.title,
                    path: bm.folder_path,
                });
            }
        }

        if !saved_order.is_empty() {
            let order_map: std::collections::HashMap<&str, usize> = saved_order
                .iter()
                .enumerate()
                .map(|(i, k)| (k.as_str(), i))
                .collect();
            let mut indexed: Vec<(usize, usize, FavoriteBlueprint)> = entries
                .into_iter()
                .enumerate()
                .map(|(orig, bp)| {
                    let rank = order_map
                        .get(bp.key().as_str())
                        .copied()
                        .unwrap_or(usize::MAX);
                    (rank, orig, bp)
                })
                .collect();
            indexed.sort_by_key(|(rank, orig, _)| (*rank, *orig));
            entries = indexed.into_iter().map(|(_, _, bp)| bp).collect();
        }

        self.favorites_header.set_visible(!entries.is_empty());

        let just_pinned = JUST_PINNED_FAVORITE_KEY.with(|cell| cell.borrow().clone());
        let inner_weak = self.self_weak.borrow().clone();
        let mut rows_meta: Vec<FavoriteRowMeta> = Vec::with_capacity(entries.len());

        for (offset, bp) in entries.into_iter().enumerate() {
            let key = bp.key();
            let title = bp.title().to_string();
            let icon_name = bp.icon_name();

            let (row, folder_dest) = match bp {
                FavoriteBlueprint::Applications { title: app_title } => {
                    let row = create_virtual_row(
                        &app_title,
                        "system-software-install-symbolic",
                        "target_applications",
                    );
                    attach_applications_row_handlers(
                        &row,
                        self.on_applications.clone(),
                        &self.on_navigate,
                        app_title,
                    );
                    (row, None)
                }
                FavoriteBlueprint::BuiltinFolder {
                    title: t_str,
                    icon_name: icon_id,
                    path,
                    ..
                } => {
                    let row = create_sidebar_row(&t_str, icon_id, path.clone(), true);
                    attach_folder_navigation_handlers(
                        &row,
                        &self.on_navigate,
                        path.clone(),
                        t_str,
                        icon_id,
                        SidebarRemovalKind::DefaultEntry,
                    );
                    (row, Some(path))
                }
                FavoriteBlueprint::CustomFolder {
                    title: bm_title,
                    path,
                } => {
                    let is_dir = path.is_dir();
                    let row = create_sidebar_row(&bm_title, icon_name, path.clone(), true);
                    unsafe {
                        row.set_data("is_bookmark", true);
                    }
                    attach_bookmark_activation_handlers(
                        &row,
                        &self.on_navigate,
                        path.clone(),
                        bm_title.clone(),
                    );
                    attach_bookmark_context_menu(&row, path.clone(), bm_title, &self.on_navigate);
                    (row, is_dir.then_some(path))
                }
            };

            attach_favorite_row_drop_target(
                &row,
                offset,
                folder_dest,
                &inner_weak,
                &self.on_files_dropped,
            );

            if just_pinned.as_deref() == Some(key.as_str()) {
                row.add_css_class("branches-fav-just-pinned");
                let r_clean = row.downgrade();
                glib::timeout_add_local_once(std::time::Duration::from_millis(260), move || {
                    if let Some(r) = r_clean.upgrade() {
                        r.remove_css_class("branches-fav-just-pinned");
                    }
                });
            }

            if just_pinned.is_none() && self.is_section_collapsed(SidebarSection::Favorites) {
                set_row_collapsed_instant(&row, true);
            }
            self.list_box.insert(&row, base_idx + 1 + offset as i32);
            if selected_fav_key.as_deref() == Some(key.as_str()) {
                self.list_box.select_row(Some(&row));
            }
            rows_meta.push(FavoriteRowMeta {
                key,
                title,
                icon_name,
                row,
            });
        }

        *self.favorite_rows.borrow_mut() = rows_meta;

        // Carpetas Inteligentes guardadas ancladas a Favoritos
        let smart_folders = crate::db::open_db()
            .map(|conn| crate::db::list_smart_folders(&conn))
            .unwrap_or_default();
        let fav_count = self.favorite_rows.borrow().len();
        let mut smart_offset = 0usize;
        for sf in smart_folders.into_iter().filter(|s| s.pinned_sidebar) {
            let row = create_virtual_row(
                &sf.name,
                "folder-saved-search-symbolic",
                "target_smart_folder",
            );
            unsafe {
                row.set_data("smart_folder_id", sf.id);
            }
            let click = GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let row_c = row.downgrade();
            let sf_id = sf.id;
            click.connect_released(move |_, _, _, _| {
                if let Some(r) = row_c.upgrade() {
                    let _ = r.activate_action("win.open_smart_folder", Some(&sf_id.to_variant()));
                }
            });
            row.add_controller(click);

            let rc = GestureClick::new();
            rc.set_button(gdk::BUTTON_SECONDARY);
            let row_rc = row.downgrade();
            let sf_id_rc = sf.id;
            rc.connect_pressed(move |g, _n, x, y| {
                let Some(r) = row_rc.upgrade() else { return };
                g.set_state(gtk4::EventSequenceState::Claimed);
                let pop = Popover::builder()
                    .has_arrow(false)
                    .css_classes(["malus-popover-menu"])
                    .build();
                pop.set_parent(&r);
                let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
                pop.set_pointing_to(Some(&rect));
                pop.connect_closed(|p| p.unparent());
                let vbox = GtkBox::new(Orientation::Vertical, 2);
                let del_btn =
                    make_sidebar_menu_item(t("branches.finder_extra.smart_folder_delete"));
                let pop_d = pop.downgrade();
                del_btn.connect_clicked(move |_| {
                    if let Some(p) = pop_d.upgrade() {
                        p.popdown();
                    }
                    if let Ok(conn) = crate::db::open_db() {
                        let _ = crate::db::delete_smart_folder(&conn, sf_id_rc);
                    }
                    refresh_all_sidebars();
                });
                vbox.append(&del_btn);
                pop.set_child(Some(&vbox));
                pop.popup();
            });
            row.add_controller(rc);

            if self.is_section_collapsed(SidebarSection::Favorites) {
                set_row_collapsed_instant(&row, true);
            }
            self.list_box
                .insert(&row, base_idx + 1 + (fav_count + smart_offset) as i32);
            self.favorite_rows.borrow_mut().push(FavoriteRowMeta {
                key: format!("@smart:{}", sf.id),
                title: sf.name,
                icon_name: "folder-saved-search-symbolic",
                row,
            });
            smart_offset += 1;
        }
        if smart_offset > 0 {
            self.favorites_header.set_visible(true);
        }

        if just_pinned.is_some() && self.is_section_collapsed(SidebarSection::Favorites) {
            if let Some(inner) = self.self_weak.borrow().upgrade() {
                inner.set_section_collapsed(SidebarSection::Favorites, false);
            }
        }
    }

    fn rebuild_tags(&self) {
        for old_row in self.tag_rows.borrow_mut().drain(..) {
            self.list_box.remove(&old_row);
        }

        let base_idx = self.tags_header.index();
        if base_idx < 0 {
            return;
        }

        if !malus_de_common::config::BranchesConfig::load().sidebar_show_recent_tags {
            self.tags_header.set_visible(false);
            return;
        }

        let es = malus_de_common::is_spanish_locale();
        let tags = crate::db::open_db()
            .map(|conn| crate::db::get_all_sidebar_tags(&conn, es))
            .unwrap_or_else(|_| {
                crate::db::TAG_CATALOG
                    .iter()
                    .map(|def| crate::db::TagMetadata {
                        tag_id: def.id.to_string(),
                        label: def.label().to_string(),
                        color_id: def.id.to_string(),
                        hidden_in_sidebar: false,
                    })
                    .collect()
            });

        self.tags_header.set_visible(!tags.is_empty());

        let mut rows = Vec::with_capacity(tags.len());
        for (offset, meta) in tags.into_iter().enumerate() {
            let row = create_tag_row(&meta.tag_id, &meta.color_id, &meta.label);
            let tag_cb = self.on_tag_selected.clone();
            let tag_id = meta.tag_id.clone();

            let click = GestureClick::new();
            let cb_c = tag_cb.clone();
            let t_c = tag_id.clone();
            click.connect_released(move |_, _, _, _| {
                cb_c(t_c.clone());
            });
            row.add_controller(click);

            let middle_click = GestureClick::new();
            middle_click.set_button(gdk::BUTTON_MIDDLE);
            let row_mid = row.downgrade();
            let t_mid = tag_id.clone();
            middle_click.connect_pressed(move |g, _n, _x, _y| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(r) = row_mid.upgrade() {
                    open_target_in_new_tab(&r, &format!("@tag:{}", t_mid));
                }
            });
            row.add_controller(middle_click);

            let t_a = tag_id.clone();
            row.connect_activate(move |_| {
                tag_cb(t_a.clone());
            });

            let color_hex = crate::db::tag_color_hex(&meta.color_id).to_string();
            attach_tag_drop_target(&row, tag_id, color_hex, &self.on_files_dropped);
            attach_tag_context_menu(
                &row,
                meta.tag_id,
                meta.label,
                meta.color_id,
                &self.on_files_dropped,
            );
            if self.is_section_collapsed(SidebarSection::Tags) {
                set_row_collapsed_instant(&row, true);
            }
            self.list_box.insert(&row, base_idx + 1 + offset as i32);
            rows.push(row);
        }

        // Entrada final «Todas las etiquetas…» estilo macOS Finder
        if !rows.is_empty() {
            let all_tags_row = create_all_tags_row();
            let click = GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let row_c = all_tags_row.downgrade();
            click.connect_released(move |_, _, _, _| {
                if let Some(r) = row_c.upgrade() {
                    let _ = r.activate_action("win.show_all_tags", None);
                }
            });
            all_tags_row.add_controller(click);
            if self.is_section_collapsed(SidebarSection::Tags) {
                set_row_collapsed_instant(&all_tags_row, true);
            }
            self.list_box
                .insert(&all_tags_row, base_idx + 1 + rows.len() as i32);
            rows.push(all_tags_row);
        }

        *self.tag_rows.borrow_mut() = rows;
    }
}

fn can_bookmark_path(path: &Path) -> bool {
    path != Path::new("/")
        && !path.ends_with("Trash/files")
        && !path.parent().is_some_and(|p| p.ends_with("Trash/files"))
        && (path.is_dir() || path.is_file())
}

fn add_section_title(list_box: &ListBox, title: &str) -> (ListBoxRow, SectionChevronControl) {
    let label = Label::builder()
        .label(title)
        .halign(Align::Start)
        .hexpand(true)
        .css_classes(["branches-sidebar-section-title"])
        .build();

    let angle = Rc::new(Cell::new(0.0_f64));
    let chevron = DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .halign(Align::End)
        .valign(Align::Center)
        .css_classes(["branches-sidebar-section-chevron"])
        .build();
    {
        let angle_draw = angle.clone();
        chevron.set_draw_func(move |area, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            if wf <= 1.0 || hf <= 1.0 {
                return;
            }
            let col = area.color();
            let _ = cr.save();
            cr.translate(wf * 0.5, hf * 0.5);
            cr.rotate(angle_draw.get());
            cr.set_source_rgba(
                col.red() as f64,
                col.green() as f64,
                col.blue() as f64,
                col.alpha() as f64,
            );
            cr.set_line_width(1.35);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            cr.move_to(-3.5, -1.6);
            cr.line_to(0.0, 1.9);
            cr.line_to(3.5, -1.6);
            let _ = cr.stroke();
            let _ = cr.restore();
        });
    }

    let header_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .hexpand(true)
        .css_classes(["branches-sidebar-section-header"])
        .build();
    header_box.append(&label);
    header_box.append(&chevron);

    let row = ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .css_classes(["branches-sidebar-section-header-row"])
        .child(&header_box)
        .build();

    let motion = gtk4::EventControllerMotion::new();
    {
        let r_enter = row.downgrade();
        motion.connect_enter(move |_, _, _| {
            if let Some(r) = r_enter.upgrade() {
                r.add_css_class("hovered");
            }
        });
        let r_leave = row.downgrade();
        motion.connect_leave(move |_| {
            if let Some(r) = r_leave.upgrade() {
                r.remove_css_class("hovered");
            }
        });
    }
    row.add_controller(motion);

    list_box.append(&row);
    let ctrl = SectionChevronControl {
        row: row.clone(),
        chevron,
        angle,
        anim_gen: Rc::new(Cell::new(0)),
    };
    (row, ctrl)
}

fn sidebar_row_revealer(row: &ListBoxRow) -> Option<gtk4::Revealer> {
    row.child().and_then(|c| c.downcast::<gtk4::Revealer>().ok())
}

fn sidebar_row_content_box(row: &ListBoxRow) -> Option<GtkBox> {
    let child = row.child()?;
    if let Ok(rev) = child.clone().downcast::<gtk4::Revealer>() {
        rev.child().and_then(|c| c.downcast::<GtkBox>().ok())
    } else {
        child.downcast::<GtkBox>().ok()
    }
}

fn wrap_row_in_revealer(hbox: &GtkBox) -> gtk4::Revealer {
    hbox.add_css_class("branches-sidebar-row-content");
    malus_de_common::sidebar_style::register_sidebar_row(hbox);
    gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(190)
        .reveal_child(true)
        .child(hbox)
        .build()
}

fn set_row_collapsed_instant(row: &ListBoxRow, collapsed: bool) {
    if let Some(rev) = sidebar_row_revealer(row) {
        let prev = rev.transition_duration();
        rev.set_transition_duration(0);
        rev.set_reveal_child(!collapsed);
        rev.set_transition_duration(prev);
    }
    if collapsed {
        row.add_css_class("branches-sidebar-row-collapsing");
        row.set_visible(false);
    } else {
        row.remove_css_class("branches-sidebar-row-collapsing");
        row.set_visible(true);
    }
}

fn show_add_bookmark_popover(
    anchor: &impl IsA<gtk4::Widget>,
    pointing_to: Option<(f64, f64)>,
    get_current_folder: &Rc<dyn Fn() -> PathBuf>,
) {
    let current = get_current_folder();
    let pop = Popover::builder()
        .has_arrow(false)
        .css_classes(["malus-popover-menu"])
        .build();
    pop.set_parent(anchor);
    if let Some((x, y)) = pointing_to {
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        pop.set_pointing_to(Some(&rect));
    }
    pop.connect_closed(|p| p.unparent());

    let vbox = GtkBox::new(Orientation::Vertical, 2);

    if can_bookmark_path(&current) {
        let folder_name = current
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| current.to_string_lossy().into_owned());
        let cur_lbl = tf(
            "branches.sidebar.bookmark_current_folder",
            &[("folder", &folder_name)],
        );
        let btn_cur = make_sidebar_menu_item(&cur_lbl);
        let pop_c = pop.downgrade();
        let cur_p = current;
        btn_cur.connect_clicked(move |_| {
            if let Some(p) = pop_c.upgrade() {
                p.popdown();
            }
            if let Ok(conn) = crate::db::open_db() {
                if !crate::db::unhide_sidebar_path(&conn, &cur_p).unwrap_or(false) {
                    let _ = crate::db::add_bookmark(&conn, &cur_p, None);
                }
                refresh_all_sidebars();
            }
        });
        vbox.append(&btn_cur);
    }

    let btn_pick = make_sidebar_menu_item(t("branches.sidebar.choose_folder"));
    let pop_p = pop.downgrade();
    let parent_for_dialog = anchor.clone().upcast::<gtk4::Widget>();
    btn_pick.connect_clicked(move |_| {
        if let Some(p) = pop_p.upgrade() {
            p.popdown();
        }
        let dialog = gtk4::FileDialog::builder()
            .title(t("branches.sidebar.select_bookmark_folder_title"))
            .modal(true)
            .build();
        let win = parent_for_dialog
            .root()
            .and_then(|r| r.downcast::<gtk4::Window>().ok());
        dialog.select_folder(win.as_ref(), gio::Cancellable::NONE, |res| {
            if let Ok(file) = res {
                if let Some(path) = file.path() {
                    if can_bookmark_path(&path) {
                        if let Ok(conn) = crate::db::open_db() {
                            if !crate::db::unhide_sidebar_path(&conn, &path).unwrap_or(false) {
                                let _ = crate::db::add_bookmark(&conn, &path, None);
                            }
                            refresh_all_sidebars();
                        }
                    }
                }
            }
        });
    });
    vbox.append(&btn_pick);

    let has_hidden = crate::db::open_db()
        .map(|conn| {
            !crate::db::get_hidden_sidebar_paths(&conn).is_empty()
                || !crate::db::get_hidden_sidebar_tags(&conn).is_empty()
        })
        .unwrap_or(false);
    if has_hidden {
        vbox.append(&make_sidebar_menu_separator());
        let btn_restore = make_sidebar_menu_item(t("branches.sidebar.restore_default_sidebar"));
        let pop_r = pop.downgrade();
        btn_restore.connect_clicked(move |_| {
            if let Some(p) = pop_r.upgrade() {
                p.popdown();
            }
            if let Ok(conn) = crate::db::open_db() {
                let _ = crate::db::restore_all_hidden_sidebar_paths(&conn);
                let _ = crate::db::restore_all_hidden_sidebar_tags(&conn);
                refresh_all_sidebars();
            }
        });
        vbox.append(&btn_restore);
    }

    pop.set_child(Some(&vbox));
    pop.popup();
}

fn make_sidebar_menu_item(label: &str) -> Button {
    let btn = Button::builder()
        .label(label)
        .has_frame(false)
        .css_classes(["popover-menu-item"])
        .build();
    if let Some(lbl) = btn.child().and_then(|c| c.downcast::<Label>().ok()) {
        lbl.set_xalign(0.0);
    }
    crate::app_window::attach_squircle_menu_hover(&btn);
    btn
}

fn open_target_in_new_tab(anchor: &impl IsA<gtk4::Widget>, target: &str) {
    let _ = anchor.activate_action("win.open_in_new_tab", Some(&target.to_variant()));
}

fn attach_middle_click_new_tab(row: &ListBoxRow, target: String) {
    let mid_click = GestureClick::new();
    mid_click.set_button(gdk::BUTTON_MIDDLE);
    mid_click.connect_pressed(|g, _n, _x, _y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
    });
    let row_mid = row.clone();
    mid_click.connect_released(move |g, _n, _x, _y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        open_target_in_new_tab(&row_mid, &target);
    });
    row.add_controller(mid_click);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarRemovalKind {
    None,
    DefaultEntry,
    Bookmark,
}

fn make_sidebar_menu_separator() -> gtk4::Separator {
    let sep = gtk4::Separator::new(Orientation::Horizontal);
    sep.set_margin_top(3);
    sep.set_margin_bottom(3);
    sep.set_margin_start(6);
    sep.set_margin_end(6);
    sep
}

fn encode_file_uri_for_dock(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut encoded = String::with_capacity(7 + raw.len());
    encoded.push_str("file://");
    for byte in raw.as_bytes() {
        let b = *byte;
        let is_unreserved = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{:02X}", b));
        }
    }
    encoded
}

fn dock_icon_for_sidebar_folder(sidebar_icon: &str) -> &'static str {
    match sidebar_icon {
        "user-desktop-symbolic" => "user-desktop",
        "folder-documents-symbolic" => "folder-documents",
        "folder-download-symbolic" => "folder-download",
        "folder-pictures-symbolic" => "folder-pictures",
        "folder-music-symbolic" => "folder-music",
        "folder-videos-symbolic" => "folder-videos",
        "folder-publicshare-symbolic" => "folder-publicshare",
        "user-home-symbolic" => "user-home",
        "drive-harddisk-symbolic" => "drive-harddisk",
        "drive-removable-media-symbolic" => "drive-removable-media",
        "folder-remote-symbolic" => "folder-remote",
        "system-software-install-symbolic" => "system-software-install",
        _ => "folder",
    }
}

fn applications_dock_app_config(title: &str) -> malus_de_common::config::DockAppConfig {
    let name = if title.trim().is_empty() {
        t("branches.sidebar.applications").to_string()
    } else {
        title.trim().to_string()
    };
    malus_de_common::config::DockAppConfig {
        name,
        icon: dock_icon_for_sidebar_folder("system-software-install-symbolic").to_string(),
        command: "malus-de-branches applications://".to_string(),
        matchers: Vec::new(),
        icon_appearance: malus_de_common::config::DockIconAppearance::Auto,
    }
}

fn folder_dock_app_config(
    path: &Path,
    title: &str,
    sidebar_icon: &str,
) -> malus_de_common::config::DockAppConfig {
    let fallback_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let name = if title.trim().is_empty() {
        fallback_name
    } else {
        title.trim().to_string()
    };
    malus_de_common::config::DockAppConfig {
        name,
        icon: dock_icon_for_sidebar_folder(sidebar_icon).to_string(),
        command: format!("malus-de-branches {}", encode_file_uri_for_dock(path)),
        matchers: Vec::new(),
        icon_appearance: malus_de_common::config::DockIconAppearance::Auto,
    }
}

fn is_folder_pinned_in_dock(
    cfg: &malus_de_common::config::DockConfig,
    app: &malus_de_common::config::DockAppConfig,
) -> bool {
    let in_apps = cfg
        .apps
        .iter()
        .any(|existing| !existing.command.is_empty() && existing.command == app.command);
    if in_apps {
        return true;
    }
    if let Some(uri) = app.command.strip_prefix("malus-de-branches ") {
        if let Some(path) = crate::fs_backend::percent_decode_file_uri(uri.trim()) {
            let norm = path.to_string_lossy();
            let norm_trimmed = norm.trim_end_matches('/');
            return cfg
                .folders
                .iter()
                .any(|f| f.path.trim_end_matches('/') == norm_trimmed);
        }
    }
    false
}

fn set_folder_pinned_in_dock(app: malus_de_common::config::DockAppConfig, pin: bool) {
    use malus_de_common::config::DockConfig;
    use malus_de_common::ipc::{send_ipc_message, IpcMessage};

    let ipc_msg = if pin {
        IpcMessage::PinAppToDock {
            name: app.name.clone(),
            icon: app.icon.clone(),
            command: app.command.clone(),
            matchers: app.matchers.clone(),
            insert_at_dock_x: None,
        }
    } else {
        IpcMessage::UnpinAppFromDock {
            name: app.name.clone(),
        }
    };

    if send_ipc_message(&ipc_msg).is_err() {
        let mut cfg = DockConfig::load_or_create_default();
        let changed = if pin {
            cfg.pin_app(app)
        } else {
            cfg.unpin_app(&app.name)
        };
        if changed {
            let _ = cfg.save();
        }
    }
}

fn attach_primary_and_middle_folder_nav(
    row: &ListBoxRow,
    on_navigate: &Rc<dyn Fn(PathBuf)>,
    path: PathBuf,
) {
    let cb = on_navigate.clone();
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let cb_c = cb.clone();
    let p_c = path.clone();
    click.connect_released(move |_, _, _, _| {
        cb_c(p_c.clone());
    });
    row.add_controller(click);

    attach_middle_click_new_tab(row, path.to_string_lossy().to_string());

    row.connect_activate(move |_| {
        cb(path.clone());
    });
}

fn attach_folder_context_menu(
    row: &ListBoxRow,
    on_navigate: &Rc<dyn Fn(PathBuf)>,
    path: PathBuf,
    title: String,
    sidebar_icon: &'static str,
    removal_kind: SidebarRemovalKind,
) {
    let right_click = GestureClick::new();
    right_click.set_button(gdk::BUTTON_SECONDARY);
    let row_ref = row.downgrade();
    let nav_menu = on_navigate.clone();
    let p_menu = path;
    right_click.connect_pressed(move |g, _n, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let Some(row_widget) = row_ref.upgrade() else {
            return;
        };
        let pop = Popover::builder()
            .has_arrow(false)
            .css_classes(["malus-popover-menu"])
            .build();
        pop.set_parent(&row_widget);
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        pop.set_pointing_to(Some(&rect));
        pop.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);

        // 1. Abrir en una pestaña nueva
        let new_tab_btn = make_sidebar_menu_item(t("branches.menu.open_in_new_tab"));
        {
            let p_tab = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            let target_str = p_menu.to_string_lossy().to_string();
            new_tab_btn.connect_clicked(move |_| {
                if let Some(p) = p_tab.upgrade() {
                    p.popdown();
                }
                if let Some(r) = r_anchor.upgrade() {
                    open_target_in_new_tab(&r, &target_str);
                }
            });
        }
        vbox.append(&new_tab_btn);

        // 2. Mostrar en la carpeta contenedora
        if let Some(parent) = p_menu.parent() {
            let parent_path = parent.to_path_buf();
            let enclosing_btn =
                make_sidebar_menu_item(t("branches.menu.show_in_enclosing_folder"));
            let p_enc = pop.downgrade();
            let nav = nav_menu.clone();
            enclosing_btn.connect_clicked(move |_| {
                if let Some(p) = p_enc.upgrade() {
                    p.popdown();
                }
                nav(parent_path.clone());
            });
            vbox.append(&enclosing_btn);
        }

        // 3. Eliminar de la barra lateral (separado por divisores estilo Finder)
        if removal_kind != SidebarRemovalKind::None {
            vbox.append(&make_sidebar_menu_separator());
            let remove_btn = make_sidebar_menu_item(t("branches.menu.remove_from_sidebar"));
            let p_rem = pop.downgrade();
            let target = p_menu.clone();
            remove_btn.connect_clicked(move |_| {
                if let Some(p) = p_rem.upgrade() {
                    p.popdown();
                }
                if let Ok(conn) = crate::db::open_db() {
                    let changed = match removal_kind {
                        SidebarRemovalKind::Bookmark => {
                            crate::db::remove_bookmark(&conn, &target).unwrap_or(false)
                        }
                        SidebarRemovalKind::DefaultEntry => {
                            crate::db::hide_sidebar_path(&conn, &target).unwrap_or(false)
                        }
                        SidebarRemovalKind::None => false,
                    };
                    if changed {
                        refresh_all_sidebars();
                    }
                }
            });
            vbox.append(&remove_btn);
        }

        vbox.append(&make_sidebar_menu_separator());

        // 4. Obtener información
        let info_btn = make_sidebar_menu_item(t("branches.menu.get_info"));
        {
            let p_info = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            let target_str = p_menu.to_string_lossy().to_string();
            info_btn.connect_clicked(move |_| {
                if let Some(p) = p_info.upgrade() {
                    p.popdown();
                }
                if let Some(r) = r_anchor.upgrade() {
                    let _ = r.activate_action("win.get_info_item", Some(&target_str.to_variant()));
                }
            });
        }
        vbox.append(&info_btn);

        // 5. Agregar al Dock / Quitar del Dock
        let dock_app = folder_dock_app_config(&p_menu, &title, sidebar_icon);
        let dock_cfg = malus_de_common::config::DockConfig::load_or_create_default();
        let currently_pinned = is_folder_pinned_in_dock(&dock_cfg, &dock_app);
        let dock_label = if currently_pinned {
            t("branches.menu.remove_from_dock")
        } else {
            t("branches.menu.add_to_dock")
        };
        let dock_btn = make_sidebar_menu_item(dock_label);
        {
            let p_dock = pop.downgrade();
            dock_btn.connect_clicked(move |_| {
                if let Some(p) = p_dock.upgrade() {
                    p.popdown();
                }
                set_folder_pinned_in_dock(dock_app.clone(), !currently_pinned);
            });
        }
        vbox.append(&dock_btn);

        pop.set_child(Some(&vbox));
        pop.popup();
    });
    row.add_controller(right_click);
}

fn attach_folder_navigation_handlers(
    row: &ListBoxRow,
    on_navigate: &Rc<dyn Fn(PathBuf)>,
    path: PathBuf,
    title: String,
    sidebar_icon: &'static str,
    removal_kind: SidebarRemovalKind,
) {
    attach_primary_and_middle_folder_nav(row, on_navigate, path.clone());
    attach_folder_context_menu(row, on_navigate, path, title, sidebar_icon, removal_kind);
}

fn attach_bookmark_activation_handlers(
    row: &ListBoxRow,
    on_navigate: &Rc<dyn Fn(PathBuf)>,
    path: PathBuf,
    title: String,
) {
    use std::cell::Cell;

    let cb = on_navigate.clone();
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let row_press = row.clone();
    let was_selected_on_press = Rc::new(Cell::new(false));
    let pending_slow_rename: Rc<Cell<Option<glib::SourceId>>> = Rc::new(Cell::new(None));

    {
        let was_sel = was_selected_on_press.clone();
        let pending = pending_slow_rename.clone();
        click.connect_pressed(move |_, n_press, _, _| {
            if let Some(source_id) = pending.take() {
                source_id.remove();
            }
            if n_press == 1 {
                was_sel.set(row_press.is_selected());
            } else {
                was_sel.set(false);
            }
        });
    }

    let cb_c = cb.clone();
    let p_c = path.clone();
    let row_rel = row.clone();
    let was_sel_rel = was_selected_on_press;
    let pending_rel = pending_slow_rename;
    click.connect_released(move |_, n_press, _, _| {
        if n_press == 1 {
            row_rel.grab_focus();
            if was_sel_rel.get() {
                let r_ren = row_rel.clone();
                let p_ren = p_c.clone();
                let t_ren = title.clone();
                let slot = pending_rel.clone();
                let id = glib::timeout_add_local_once(
                    std::time::Duration::from_millis(450),
                    move || {
                        slot.set(None);
                        if !r_ren.is_selected() {
                            return;
                        }
                        show_rename_bookmark_popover(&r_ren, p_ren, t_ren, None);
                    },
                );
                pending_rel.set(Some(id));
            } else if p_c.is_dir() {
                cb_c(p_c.clone());
            } else {
                let _ = crate::fs_backend::open_file(&p_c);
            }
        } else if n_press >= 2 {
            if p_c.is_dir() {
                cb_c(p_c.clone());
            } else {
                let _ = crate::fs_backend::open_file(&p_c);
            }
        }
    });
    row.add_controller(click);
    if path.is_dir() {
        attach_middle_click_new_tab(row, path.to_string_lossy().to_string());
    }
    row.connect_activate(move |_| {
        if path.is_dir() {
            cb(path.clone());
        } else {
            let _ = crate::fs_backend::open_file(&path);
        }
    });
}

fn attach_folder_drop_target(row: &ListBoxRow, dest_dir: PathBuf, on_files_dropped: &Rc<dyn Fn()>) {
    let drop_target = DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    let r_enter = row.clone();
    drop_target.connect_enter(move |_, _, _| {
        r_enter.add_css_class("folder-drop-hover");
        gdk::DragAction::MOVE
    });
    drop_target.connect_motion(move |_, _, _| gdk::DragAction::MOVE);
    let r_leave = row.clone();
    drop_target.connect_leave(move |_| {
        r_leave.remove_css_class("folder-drop-hover");
    });

    let r_drop = row.clone();
    let reload_cb = on_files_dropped.clone();
    drop_target.connect_drop(move |_, value, _, _| {
        r_drop.remove_css_class("folder-drop-hover");
        if let Ok(file_list) = value.get::<gdk::FileList>() {
            if crate::operations::drop_files_into_folder(&file_list.files(), &dest_dir) {
                refresh_all_sidebars();
                reload_cb();
                return true;
            }
        }
        false
    });
    row.add_controller(drop_target);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FavoriteRowDropZone {
    InsertBefore,
    InsertAfter,
    DropIntoFolder,
    Reject,
}

fn classify_favorite_row_drop_zone(
    y: f64,
    row_height: f64,
    is_folder_target: bool,
    dragged_has_folder: bool,
) -> FavoriteRowDropZone {
    let h = row_height.max(1.0);
    if !is_folder_target {
        if !dragged_has_folder {
            return FavoriteRowDropZone::Reject;
        }
        return if y < h * 0.5 {
            FavoriteRowDropZone::InsertBefore
        } else {
            FavoriteRowDropZone::InsertAfter
        };
    }

    if dragged_has_folder {
        let edge = (h * 0.32).clamp(8.0, 12.0);
        if y < edge {
            return FavoriteRowDropZone::InsertBefore;
        }
        if y > h - edge {
            return FavoriteRowDropZone::InsertAfter;
        }
    }
    FavoriteRowDropZone::DropIntoFolder
}

fn dragged_value_has_folder_or_pending(drop_target: &DropTarget) -> bool {
    let Some(val) = drop_target.value() else {
        // Si aún no termina la precarga del valor DnD, asumimos que puede contener carpeta.
        return true;
    };
    if let Ok(file_list) = val.get::<gdk::FileList>() {
        file_list
            .files()
            .iter()
            .any(|f| f.path().is_some_and(|p| p.is_dir() && can_bookmark_path(&p)))
    } else {
        false
    }
}

fn attach_favorite_row_drop_target(
    row: &ListBoxRow,
    row_index: usize,
    dest_dir: Option<PathBuf>,
    inner_weak: &Weak<SidebarInner>,
    on_files_dropped: &Rc<dyn Fn()>,
) {
    let drop_target = DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    drop_target.set_preload(true);

    let last_gen = Rc::new(Cell::new(0u64));
    let is_folder_target = dest_dir.is_some();

    let update_hover = {
        let r_ref = row.downgrade();
        let inner_w = inner_weak.clone();
        let gen_slot = last_gen.clone();
        move |dt: &DropTarget, y: f64| -> gdk::DragAction {
            let (Some(r), Some(inner)) = (r_ref.upgrade(), inner_w.upgrade()) else {
                return gdk::DragAction::empty();
            };
            let h = r.height().max(1) as f64;
            let has_folder = dragged_value_has_folder_or_pending(dt);
            match classify_favorite_row_drop_zone(y, h, is_folder_target, has_folder) {
                FavoriteRowDropZone::InsertBefore => {
                    r.remove_css_class("folder-drop-hover");
                    if let Some(bounds) = r.compute_bounds(&inner.sidebar_overlay) {
                        let line_y = (bounds.y() as f64 - 1.0).max(2.0);
                        gen_slot.set(inner.show_insertion_line(line_y, row_index));
                    }
                    gdk::DragAction::COPY
                }
                FavoriteRowDropZone::InsertAfter => {
                    r.remove_css_class("folder-drop-hover");
                    if let Some(bounds) = r.compute_bounds(&inner.sidebar_overlay) {
                        let line_y = bounds.y() as f64 + bounds.height() as f64 + 1.0;
                        gen_slot.set(inner.show_insertion_line(line_y, row_index + 1));
                    }
                    gdk::DragAction::COPY
                }
                FavoriteRowDropZone::DropIntoFolder => {
                    inner.clear_insertion_line_if_gen(gen_slot.get());
                    r.add_css_class("folder-drop-hover");
                    gdk::DragAction::MOVE
                }
                FavoriteRowDropZone::Reject => {
                    inner.clear_insertion_line_if_gen(gen_slot.get());
                    r.remove_css_class("folder-drop-hover");
                    gdk::DragAction::empty()
                }
            }
        }
    };

    {
        let upd = update_hover.clone();
        drop_target.connect_enter(move |dt, _, y| upd(dt, y));
    }
    {
        let upd = update_hover;
        drop_target.connect_motion(move |dt, _, y| upd(dt, y));
    }
    {
        let r_leave = row.downgrade();
        let inner_w = inner_weak.clone();
        let gen_slot = last_gen.clone();
        drop_target.connect_leave(move |_| {
            if let Some(r) = r_leave.upgrade() {
                r.remove_css_class("folder-drop-hover");
            }
            if let Some(inner) = inner_w.upgrade() {
                inner.clear_insertion_line_if_gen(gen_slot.get());
            }
        });
    }
    {
        let r_drop = row.downgrade();
        let inner_w = inner_weak.clone();
        let reload_cb = on_files_dropped.clone();
        drop_target.connect_drop(move |_, value, _, y| {
            let Some(r) = r_drop.upgrade() else {
                return false;
            };
            r.remove_css_class("folder-drop-hover");
            let Some(inner) = inner_w.upgrade() else {
                return false;
            };
            inner.clear_insertion_line_now();

            let Ok(file_list) = value.get::<gdk::FileList>() else {
                return false;
            };
            let files = file_list.files();
            let has_folder = files
                .iter()
                .any(|f| f.path().is_some_and(|p| p.is_dir() && can_bookmark_path(&p)));
            let h = r.height().max(1) as f64;
            match classify_favorite_row_drop_zone(y, h, dest_dir.is_some(), has_folder) {
                FavoriteRowDropZone::InsertBefore => {
                    inner.pin_files_into_favorites_at(&files, row_index)
                }
                FavoriteRowDropZone::InsertAfter => {
                    inner.pin_files_into_favorites_at(&files, row_index + 1)
                }
                FavoriteRowDropZone::DropIntoFolder => {
                    if let Some(ref dest) = dest_dir {
                        if crate::operations::drop_files_into_folder(&files, dest) {
                            refresh_all_sidebars();
                            reload_cb();
                            return true;
                        }
                    }
                    false
                }
                FavoriteRowDropZone::Reject => false,
            }
        });
    }
    row.add_controller(drop_target);
}

fn attach_favorites_boundary_drop_target(
    widget: &impl IsA<gtk4::Widget>,
    inner: &Rc<SidebarInner>,
    at_top: bool,
) {
    let drop_target = DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    drop_target.set_preload(true);
    let last_gen = Rc::new(Cell::new(0u64));

    let show_boundary = {
        let inner_w = Rc::downgrade(inner);
        let gen_slot = last_gen.clone();
        move |dt: &DropTarget| -> gdk::DragAction {
            if !dragged_value_has_folder_or_pending(dt) {
                if let Some(inner) = inner_w.upgrade() {
                    inner.clear_insertion_line_if_gen(gen_slot.get());
                }
                return gdk::DragAction::empty();
            }
            let Some(inner) = inner_w.upgrade() else {
                return gdk::DragAction::empty();
            };
            let favs = inner.favorite_rows.borrow();
            let (insert_idx, line_y) = if at_top {
                let y = favs
                    .first()
                    .and_then(|m| m.row.compute_bounds(&inner.sidebar_overlay))
                    .map(|b| (b.y() as f64 - 1.0).max(2.0))
                    .or_else(|| {
                        inner
                            .favorites_header
                            .compute_bounds(&inner.sidebar_overlay)
                            .map(|b| b.y() as f64 + b.height() as f64 + 1.0)
                    })
                    .unwrap_or(24.0);
                (0usize, y)
            } else {
                let y = favs
                    .last()
                    .and_then(|m| m.row.compute_bounds(&inner.sidebar_overlay))
                    .map(|b| b.y() as f64 + b.height() as f64 + 1.0)
                    .or_else(|| {
                        inner
                            .favorites_header
                            .compute_bounds(&inner.sidebar_overlay)
                            .map(|b| b.y() as f64 + b.height() as f64 + 1.0)
                    })
                    .unwrap_or(48.0);
                (favs.len(), y)
            };
            drop(favs);
            gen_slot.set(inner.show_insertion_line(line_y, insert_idx));
            gdk::DragAction::COPY
        }
    };

    {
        let show = show_boundary.clone();
        drop_target.connect_enter(move |dt, _, _| show(dt));
    }
    {
        let show = show_boundary;
        drop_target.connect_motion(move |dt, _, _| show(dt));
    }
    {
        let inner_w = Rc::downgrade(inner);
        let gen_slot = last_gen.clone();
        drop_target.connect_leave(move |_| {
            if let Some(inner) = inner_w.upgrade() {
                inner.clear_insertion_line_if_gen(gen_slot.get());
            }
        });
    }
    {
        let inner_w = Rc::downgrade(inner);
        drop_target.connect_drop(move |_, value, _, _| {
            let Some(inner) = inner_w.upgrade() else {
                return false;
            };
            inner.clear_insertion_line_now();
            let Ok(file_list) = value.get::<gdk::FileList>() else {
                return false;
            };
            let insert_idx = if at_top {
                0
            } else {
                inner.favorite_rows.borrow().len()
            };
            inner.pin_files_into_favorites_at(&file_list.files(), insert_idx)
        });
    }
    widget.add_controller(drop_target);
}

fn compute_reorder_target_index(
    row_midpoints: &[f64],
    from_idx: usize,
    dragged_center_y: f64,
) -> usize {
    if row_midpoints.is_empty() {
        return 0;
    }
    let mut target = from_idx.min(row_midpoints.len() - 1);
    for (idx, &mid) in row_midpoints.iter().enumerate() {
        if idx < from_idx && dragged_center_y < mid {
            target = idx;
            break;
        }
        if idx > from_idx && dragged_center_y > mid {
            target = idx;
        }
    }
    target
}

fn create_drag_ghost_widget(
    title: &str,
    icon_name: &str,
    width: i32,
    height: i32,
    is_selected: bool,
) -> GtkBox {
    let ghost = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .width_request(width.max(80))
        .height_request(height.max(28))
        .can_target(false)
        .css_classes(["branches-fav-drag-ghost"])
        .build();
    if is_selected {
        ghost.add_css_class("selected");
    }

    let inner_box = GtkBox::new(Orientation::Horizontal, 8);
    inner_box.set_margin_start(4);
    inner_box.set_margin_end(4);
    inner_box.set_hexpand(true);

    let icon = Image::from_icon_name(icon_name);
    icon.add_css_class("branches-sidebar-icon");
    malus_de_common::sidebar_style::register_sidebar_icon(&icon);

    let label = Label::builder()
        .label(title)
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-sidebar-label", "malus-sidebar-label"])
        .build();

    inner_box.append(&icon);
    inner_box.append(&label);
    ghost.append(&inner_box);
    ghost
}

struct ActiveFavoriteDrag {
    from_idx: usize,
    target_idx: usize,
    row_x: f64,
    row_top: f64,
    row_height: f64,
    row_width: f64,
    current_y: f64,
    min_y: f64,
    max_y: f64,
    row_tops: Vec<f64>,
    row_midpoints: Vec<f64>,
    title: String,
    icon_name: &'static str,
    is_selected: bool,
    activated: bool,
    ghost: Option<GtkBox>,
}

fn attach_favorites_drag_reorder(inner: &Rc<SidebarInner>) {
    let drag_gesture = GestureDrag::new();
    drag_gesture.set_button(gdk::BUTTON_PRIMARY);
    drag_gesture.set_propagation_phase(gtk4::PropagationPhase::Capture);

    let active_drag: Rc<RefCell<Option<ActiveFavoriteDrag>>> = Rc::new(RefCell::new(None));

    {
        let inner_w = Rc::downgrade(inner);
        let drag_state = active_drag.clone();
        drag_gesture.connect_drag_begin(move |_, start_x, start_y| {
            *drag_state.borrow_mut() = None;
            let Some(inner) = inner_w.upgrade() else {
                return;
            };
            let favs = inner.favorite_rows.borrow();
            if favs.len() < 2 {
                return;
            }
            let mut from_idx = None;
            let mut row_tops = Vec::with_capacity(favs.len());
            let mut row_midpoints = Vec::with_capacity(favs.len());
            let mut picked_bounds = None;

            for (idx, meta) in favs.iter().enumerate() {
                if let Some(lb_bounds) = meta.row.compute_bounds(&inner.list_box) {
                    let y0 = lb_bounds.y() as f64;
                    let y1 = y0 + lb_bounds.height() as f64;
                    let x0 = lb_bounds.x() as f64;
                    let x1 = x0 + lb_bounds.width() as f64;
                    if start_x >= x0 && start_x <= x1 && start_y >= y0 && start_y <= y1 {
                        from_idx = Some(idx);
                    }
                }
                if let Some(ov_bounds) = meta.row.compute_bounds(&inner.sidebar_overlay) {
                    let top = ov_bounds.y() as f64;
                    let h = ov_bounds.height() as f64;
                    row_tops.push(top);
                    row_midpoints.push(top + h * 0.5);
                    if from_idx == Some(idx) {
                        picked_bounds = Some(ov_bounds);
                    }
                } else {
                    row_tops.push(0.0);
                    row_midpoints.push(0.0);
                }
            }

            let (Some(idx), Some(bounds)) = (from_idx, picked_bounds) else {
                return;
            };
            let min_y = row_tops.first().copied().unwrap_or(bounds.y() as f64) - 4.0;
            let max_y = row_tops.last().copied().unwrap_or(bounds.y() as f64) + 4.0;
            let meta = &favs[idx];
            *drag_state.borrow_mut() = Some(ActiveFavoriteDrag {
                from_idx: idx,
                target_idx: idx,
                row_x: bounds.x() as f64,
                row_top: bounds.y() as f64,
                row_height: bounds.height() as f64,
                row_width: bounds.width() as f64,
                current_y: bounds.y() as f64,
                min_y,
                max_y,
                row_tops,
                row_midpoints,
                title: meta.title.clone(),
                icon_name: meta.icon_name,
                is_selected: meta.row.is_selected(),
                activated: false,
                ghost: None,
            });
        });
    }

    {
        let inner_w = Rc::downgrade(inner);
        let drag_state = active_drag.clone();
        drag_gesture.connect_drag_update(move |gesture, _offset_x, offset_y| {
            let Some(inner) = inner_w.upgrade() else {
                return;
            };
            let mut guard = drag_state.borrow_mut();
            let Some(drag) = guard.as_mut() else {
                return;
            };

            if !drag.activated {
                if offset_y.abs() < 5.0 {
                    return;
                }
                drag.activated = true;
                gesture.set_state(gtk4::EventSequenceState::Claimed);

                let pitch = if drag.row_tops.len() >= 2 {
                    (drag.row_tops[1] - drag.row_tops[0]).abs().max(drag.row_height)
                } else {
                    drag.row_height + 2.0
                };
                update_favorite_shift_css(pitch);

                let favs = inner.favorite_rows.borrow();
                if let Some(meta) = favs.get(drag.from_idx) {
                    meta.row.add_css_class("branches-fav-dragging-placeholder");
                }
                let ghost = create_drag_ghost_widget(
                    &drag.title,
                    drag.icon_name,
                    drag.row_width.round() as i32,
                    drag.row_height.round() as i32,
                    drag.is_selected,
                );
                inner.ghost_fixed.put(&ghost, drag.row_x, drag.row_top);
                drag.ghost = Some(ghost);
            }

            let next_y = (drag.row_top + offset_y).clamp(drag.min_y, drag.max_y);
            drag.current_y = next_y;
            if let Some(ref ghost) = drag.ghost {
                inner.ghost_fixed.move_(ghost, drag.row_x, next_y);
            }

            let center_y = next_y + drag.row_height * 0.5;
            let new_target =
                compute_reorder_target_index(&drag.row_midpoints, drag.from_idx, center_y);
            if new_target != drag.target_idx {
                drag.target_idx = new_target;
                let favs = inner.favorite_rows.borrow();
                for (i, meta) in favs.iter().enumerate() {
                    if i == drag.from_idx {
                        continue;
                    }
                    if drag.from_idx < new_target && i > drag.from_idx && i <= new_target {
                        meta.row.add_css_class("branches-fav-shift-up");
                        meta.row.remove_css_class("branches-fav-shift-down");
                    } else if new_target < drag.from_idx && i >= new_target && i < drag.from_idx {
                        meta.row.add_css_class("branches-fav-shift-down");
                        meta.row.remove_css_class("branches-fav-shift-up");
                    } else {
                        meta.row.remove_css_class("branches-fav-shift-up");
                        meta.row.remove_css_class("branches-fav-shift-down");
                    }
                }
            }
        });
    }

    {
        let inner_w = Rc::downgrade(inner);
        let drag_state = active_drag;
        drag_gesture.connect_drag_end(move |_, _, _| {
            let Some(drag) = drag_state.borrow_mut().take() else {
                return;
            };
            if !drag.activated {
                return;
            }
            let Some(inner) = inner_w.upgrade() else {
                return;
            };
            let end_y = drag
                .row_tops
                .get(drag.target_idx)
                .copied()
                .unwrap_or(drag.row_top);
            let start_y = drag.current_y;
            let row_x = drag.row_x;
            let from_idx = drag.from_idx;
            let target_idx = drag.target_idx;
            let ghost_opt = drag.ghost;

            let started = std::time::Instant::now();
            let duration_ms = 140.0_f64;
            let inner_finish = Rc::downgrade(&inner);
            glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                let Some(inner) = inner_finish.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let t = (started.elapsed().as_secs_f64() * 1000.0 / duration_ms).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                let y = start_y + (end_y - start_y) * eased;
                if let Some(ref ghost) = ghost_opt {
                    inner.ghost_fixed.move_(ghost, row_x, y);
                }
                if t < 1.0 {
                    return glib::ControlFlow::Continue;
                }

                if let Some(ref ghost) = ghost_opt {
                    inner.ghost_fixed.remove(ghost);
                }
                {
                    let favs = inner.favorite_rows.borrow();
                    for meta in favs.iter() {
                        meta.row.add_css_class("branches-fav-no-transition");
                        meta.row.remove_css_class("branches-fav-shift-up");
                        meta.row.remove_css_class("branches-fav-shift-down");
                        meta.row
                            .remove_css_class("branches-fav-dragging-placeholder");
                    }
                }

                if target_idx != from_idx {
                    let visible_keys = inner.visible_favorite_keys();
                    let moved = crate::db::move_favorite_item(&visible_keys, from_idx, target_idx);
                    if let Ok(mut conn) = crate::db::open_db() {
                        let mut final_order = moved;
                        for prev_key in crate::db::get_favorites_order(&conn) {
                            if !final_order.iter().any(|k| k == &prev_key) {
                                final_order.push(prev_key);
                            }
                        }
                        let _ = crate::db::save_favorites_order(&mut conn, &final_order);
                    }
                    refresh_all_sidebars();
                } else {
                    let inner_clean = Rc::downgrade(&inner);
                    glib::idle_add_local_once(move || {
                        if let Some(inner) = inner_clean.upgrade() {
                            for meta in inner.favorite_rows.borrow().iter() {
                                meta.row.remove_css_class("branches-fav-no-transition");
                            }
                        }
                    });
                }
                glib::ControlFlow::Break
            });
        });
    }

    inner.list_box.add_controller(drag_gesture);
}

fn attach_tag_drop_target(
    row: &ListBoxRow,
    tag_name: String,
    color_hex: String,
    on_files_dropped: &Rc<dyn Fn()>,
) {
    let drop_target = DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    let r_enter = row.clone();
    drop_target.connect_enter(move |_, _, _| {
        r_enter.add_css_class("folder-drop-hover");
        gdk::DragAction::COPY
    });
    drop_target.connect_motion(move |_, _, _| gdk::DragAction::COPY);
    let r_leave = row.clone();
    drop_target.connect_leave(move |_| {
        r_leave.remove_css_class("folder-drop-hover");
    });
    let r_drop = row.clone();
    let reload_cb = on_files_dropped.clone();
    drop_target.connect_drop(move |_, value, _, _| {
        r_drop.remove_css_class("folder-drop-hover");
        if let Ok(file_list) = value.get::<gdk::FileList>() {
            let mut tagged = false;
            if let Ok(conn) = crate::db::open_db() {
                for file in file_list.files() {
                    if let Some(path) = file.path() {
                        if crate::db::set_file_tag(&conn, &path, &tag_name, &color_hex).is_ok() {
                            tagged = true;
                        }
                    }
                }
            }
            if tagged {
                reload_cb();
                return true;
            }
        }
        false
    });
    row.add_controller(drop_target);
}

fn show_rename_bookmark_popover(
    anchor: &impl IsA<gtk4::Widget>,
    folder_path: PathBuf,
    current_title: String,
    _pointing_to: Option<(f64, f64)>,
) {
    use std::cell::Cell;

    if anchor.root().is_none() {
        return;
    }

    let anchor_widget = anchor.as_ref();
    let Some(hbox) = anchor_widget
        .downcast_ref::<ListBoxRow>()
        .and_then(sidebar_row_content_box)
    else {
        return;
    };

    let mut label_opt: Option<Label> = None;
    let mut child = hbox.first_child();
    while let Some(w) = child {
        if let Ok(lbl) = w.clone().downcast::<Label>() {
            label_opt = Some(lbl);
            break;
        }
        child = w.next_sibling();
    }
    let Some(label) = label_opt else {
        return;
    };
    if !label.is_visible() {
        return;
    }

    let label_w = label.width().max(24);
    let label_h = label.height().max(16);

    let entry = gtk4::Text::builder()
        .text(&current_title)
        .hexpand(true)
        .halign(Align::Fill)
        .valign(Align::Center)
        .width_chars(1)
        .max_width_chars(1)
        .css_classes(["branches-inline-rename-entry", "branches-inline-rename-row"])
        .build();
    entry.set_size_request(label_w, label_h);

    label.set_visible(false);
    hbox.insert_child_after(&entry, Some(&label));

    let finished = Rc::new(Cell::new(false));
    let finish_edit: Rc<dyn Fn(bool)> = {
        let finished = finished.clone();
        let entry_ref = entry.clone();
        let label_ref = label.clone();
        let hbox_ref = hbox.clone();
        let initial = current_title.clone();
        Rc::new(move |commit: bool| {
            if finished.replace(true) {
                return;
            }
            let new_title = entry_ref.text().to_string();
            let trimmed = new_title.trim();

            if entry_ref.parent().is_some() {
                hbox_ref.remove(&entry_ref);
            }
            label_ref.set_visible(true);
            if let Some(row) = label_ref.ancestor(ListBoxRow::static_type()) {
                row.grab_focus();
            }

            if !commit || trimmed.is_empty() || trimmed == initial {
                return;
            }
            label_ref.set_label(trimmed);
            if let Ok(conn) = crate::db::open_db() {
                if crate::db::rename_bookmark(&conn, &folder_path, trimmed).unwrap_or(false) {
                    refresh_all_sidebars();
                }
            }
        })
    };

    {
        let finish = finish_edit.clone();
        entry.connect_activate(move |_| {
            finish(true);
        });
    }

    {
        let key_ctrl = gtk4::EventControllerKey::new();
        let finish = finish_edit.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                finish(false);
                return glib::Propagation::Stop;
            }
            if matches!(
                key,
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter
            ) {
                finish(true);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        entry.add_controller(key_ctrl);
    }

    {
        let focus_ctrl = gtk4::EventControllerFocus::new();
        let finish = finish_edit;
        focus_ctrl.connect_leave(move |_| {
            let f = finish.clone();
            glib::idle_add_local_once(move || {
                f(true);
            });
        });
        entry.add_controller(focus_ctrl);
    }

    {
        let click_guard = GestureClick::new();
        click_guard.set_button(0);
        click_guard.connect_pressed(|g, _n, _x, _y| {
            g.set_state(gtk4::EventSequenceState::Claimed);
        });
        entry.add_controller(click_guard);
    }

    let entry_focus = entry;
    glib::idle_add_local_once(move || {
        entry_focus.grab_focus();
        entry_focus.select_region(0, -1);
    });
}

fn attach_bookmark_context_menu(
    row: &ListBoxRow,
    folder_path: PathBuf,
    current_title: String,
    on_navigate: &Rc<dyn Fn(PathBuf)>,
) {
    if folder_path.is_dir() {
        attach_folder_context_menu(
            row,
            on_navigate,
            folder_path,
            current_title,
            "folder-symbolic",
            SidebarRemovalKind::Bookmark,
        );
        return;
    }

    let right_click = GestureClick::new();
    right_click.set_button(gdk::BUTTON_SECONDARY);
    let row_ref = row.downgrade();
    let nav_cb = on_navigate.clone();
    right_click.connect_pressed(move |g, _n, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let Some(row_widget) = row_ref.upgrade() else {
            return;
        };
        let pop = Popover::builder()
            .has_arrow(false)
            .css_classes(["malus-popover-menu"])
            .build();
        pop.set_parent(&row_widget);
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        pop.set_pointing_to(Some(&rect));
        pop.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);

        let open_btn = make_sidebar_menu_item(t("branches.menu.open"));
        {
            let p_open = pop.downgrade();
            let target = folder_path.clone();
            open_btn.connect_clicked(move |_| {
                if let Some(p) = p_open.upgrade() {
                    p.popdown();
                }
                let _ = crate::fs_backend::open_file(&target);
            });
        }
        vbox.append(&open_btn);

        if let Some(parent) = folder_path.parent() {
            let parent_path = parent.to_path_buf();
            let enclosing_btn =
                make_sidebar_menu_item(t("branches.menu.show_in_enclosing_folder"));
            let p_enc = pop.downgrade();
            let nav = nav_cb.clone();
            enclosing_btn.connect_clicked(move |_| {
                if let Some(p) = p_enc.upgrade() {
                    p.popdown();
                }
                nav(parent_path.clone());
            });
            vbox.append(&enclosing_btn);
        }

        vbox.append(&make_sidebar_menu_separator());

        let remove_btn = make_sidebar_menu_item(t("branches.menu.remove_from_sidebar"));
        {
            let p_rem = pop.downgrade();
            let target = folder_path.clone();
            remove_btn.connect_clicked(move |_| {
                if let Some(p) = p_rem.upgrade() {
                    p.popdown();
                }
                if let Ok(conn) = crate::db::open_db() {
                    if crate::db::remove_bookmark(&conn, &target).unwrap_or(false) {
                        refresh_all_sidebars();
                    }
                }
            });
        }
        vbox.append(&remove_btn);

        vbox.append(&make_sidebar_menu_separator());

        let info_btn = make_sidebar_menu_item(t("branches.menu.get_info"));
        {
            let p_info = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            let target_str = folder_path.to_string_lossy().to_string();
            info_btn.connect_clicked(move |_| {
                if let Some(p) = p_info.upgrade() {
                    p.popdown();
                }
                if let Some(r) = r_anchor.upgrade() {
                    let _ = r.activate_action("win.get_info_item", Some(&target_str.to_variant()));
                }
            });
        }
        vbox.append(&info_btn);

        pop.set_child(Some(&vbox));
        pop.popup();
    });
    row.add_controller(right_click);
}

fn attach_applications_row_handlers(
    row: &ListBoxRow,
    cb: Rc<dyn Fn()>,
    on_navigate: &Rc<dyn Fn(PathBuf)>,
    title: String,
) {
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let cb_c = cb.clone();
    click.connect_released(move |_, _, _, _| {
        cb_c();
    });
    row.add_controller(click);

    attach_middle_click_new_tab(row, "@applications".to_string());

    let right_click = GestureClick::new();
    right_click.set_button(gdk::BUTTON_SECONDARY);
    let row_ref = row.downgrade();
    let nav_menu = on_navigate.clone();
    right_click.connect_pressed(move |g, _n, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let Some(row_widget) = row_ref.upgrade() else {
            return;
        };
        let pop = Popover::builder()
            .has_arrow(false)
            .css_classes(["malus-popover-menu"])
            .build();
        pop.set_parent(&row_widget);
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        pop.set_pointing_to(Some(&rect));
        pop.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);

        // 1. Abrir en una pestaña nueva
        let new_tab_btn = make_sidebar_menu_item(t("branches.menu.open_in_new_tab"));
        {
            let p_tab = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            new_tab_btn.connect_clicked(move |_| {
                if let Some(p) = p_tab.upgrade() {
                    p.popdown();
                }
                if let Some(r) = r_anchor.upgrade() {
                    open_target_in_new_tab(&r, "@applications");
                }
            });
        }
        vbox.append(&new_tab_btn);

        // 2. Mostrar en la carpeta contenedora
        let enclosing_path = if Path::new("/usr/share/applications").is_dir() {
            PathBuf::from("/usr/share/applications")
        } else {
            PathBuf::from("/")
        };
        let enclosing_btn = make_sidebar_menu_item(t("branches.menu.show_in_enclosing_folder"));
        {
            let p_enc = pop.downgrade();
            let nav = nav_menu.clone();
            enclosing_btn.connect_clicked(move |_| {
                if let Some(p) = p_enc.upgrade() {
                    p.popdown();
                }
                nav(enclosing_path.clone());
            });
        }
        vbox.append(&enclosing_btn);

        // 3. Eliminar de la barra lateral
        vbox.append(&make_sidebar_menu_separator());
        let remove_btn = make_sidebar_menu_item(t("branches.menu.remove_from_sidebar"));
        {
            let p_rem = pop.downgrade();
            remove_btn.connect_clicked(move |_| {
                if let Some(p) = p_rem.upgrade() {
                    p.popdown();
                }
                if let Ok(conn) = crate::db::open_db() {
                    if crate::db::hide_sidebar_path(&conn, Path::new("@applications"))
                        .unwrap_or(false)
                    {
                        refresh_all_sidebars();
                    }
                }
            });
        }
        vbox.append(&remove_btn);

        vbox.append(&make_sidebar_menu_separator());

        // 4. Obtener información
        let info_btn = make_sidebar_menu_item(t("branches.menu.get_info"));
        {
            let p_info = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            info_btn.connect_clicked(move |_| {
                if let Some(p) = p_info.upgrade() {
                    p.popdown();
                }
                if let Some(r) = r_anchor.upgrade() {
                    let _ = r.activate_action("win.get_info_item", Some(&"@applications".to_variant()));
                }
            });
        }
        vbox.append(&info_btn);

        // 5. Agregar al Dock / Quitar del Dock
        let dock_app = applications_dock_app_config(&title);
        let dock_cfg = malus_de_common::config::DockConfig::load_or_create_default();
        let currently_pinned = is_folder_pinned_in_dock(&dock_cfg, &dock_app);
        let dock_label = if currently_pinned {
            t("branches.menu.remove_from_dock")
        } else {
            t("branches.menu.add_to_dock")
        };
        let dock_btn = make_sidebar_menu_item(dock_label);
        {
            let p_dock = pop.downgrade();
            dock_btn.connect_clicked(move |_| {
                if let Some(p) = p_dock.upgrade() {
                    p.popdown();
                }
                set_folder_pinned_in_dock(dock_app.clone(), !currently_pinned);
            });
        }
        vbox.append(&dock_btn);

        pop.set_child(Some(&vbox));
        pop.popup();
    });
    row.add_controller(right_click);

    row.connect_activate(move |_| {
        cb();
    });
}

fn attach_virtual_row_handlers(row: &ListBoxRow, cb: Rc<dyn Fn()>, new_tab_target: &'static str) {
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let cb_c = cb.clone();
    click.connect_released(move |_, _, _, _| {
        cb_c();
    });
    row.add_controller(click);

    attach_middle_click_new_tab(row, new_tab_target.to_string());

    let right_click = GestureClick::new();
    right_click.set_button(gdk::BUTTON_SECONDARY);
    let row_ref = row.clone();
    let cb_menu = cb.clone();
    right_click.connect_pressed(move |g, _n, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let pop = Popover::builder()
            .has_arrow(false)
            .css_classes(["malus-popover-menu"])
            .build();
        pop.set_parent(&row_ref);
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        pop.set_pointing_to(Some(&rect));
        pop.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);

        let open_btn = make_sidebar_menu_item(t("branches.menu.open"));
        {
            let p_open = pop.clone();
            let cb_open = cb_menu.clone();
            open_btn.connect_clicked(move |_| {
                p_open.popdown();
                cb_open();
            });
        }
        vbox.append(&open_btn);

        let new_tab_btn = make_sidebar_menu_item(t("branches.menu.open_in_new_tab"));
        {
            let p_tab = pop.clone();
            let r_anchor = row_ref.clone();
            new_tab_btn.connect_clicked(move |_| {
                p_tab.popdown();
                open_target_in_new_tab(&r_anchor, new_tab_target);
            });
        }
        vbox.append(&new_tab_btn);

        pop.set_child(Some(&vbox));
        pop.popup();
    });
    row.add_controller(right_click);

    row.connect_activate(move |_| {
        cb();
    });
}

fn create_virtual_row(title: &str, icon_name: &str, data_key: &'static str) -> ListBoxRow {
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    hbox.set_margin_start(4);
    hbox.set_margin_end(4);

    let icon = Image::from_icon_name(icon_name);
    icon.add_css_class("branches-sidebar-icon");
    malus_de_common::sidebar_style::register_sidebar_icon(&icon);

    let label = Label::builder()
        .label(title)
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-sidebar-label", "malus-sidebar-label"])
        .build();

    hbox.append(&icon);
    hbox.append(&label);

    let rev = wrap_row_in_revealer(&hbox);
    let row = ListBoxRow::builder()
        .child(&rev)
        .activatable(true)
        .selectable(true)
        .css_classes(["branches-sidebar-row", "branches-sidebar-row-favorite"])
        .build();

    unsafe {
        row.set_data(data_key, true);
    }

    row
}

fn create_sidebar_row(
    title: &str,
    icon_name: &str,
    path: PathBuf,
    is_favorite: bool,
) -> ListBoxRow {
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    hbox.set_margin_start(4);
    hbox.set_margin_end(4);

    let icon = Image::from_icon_name(icon_name);
    icon.add_css_class("branches-sidebar-icon");
    malus_de_common::sidebar_style::register_sidebar_icon(&icon);

    let label = Label::builder()
        .label(title)
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-sidebar-label", "malus-sidebar-label"])
        .build();

    hbox.append(&icon);
    hbox.append(&label);

    let rev = wrap_row_in_revealer(&hbox);
    let row = ListBoxRow::builder()
        .child(&rev)
        .activatable(true)
        .selectable(true)
        .css_classes([
            "branches-sidebar-row",
            if is_favorite {
                "branches-sidebar-row-favorite"
            } else {
                "branches-sidebar-row-location"
            },
        ])
        .build();

    unsafe {
        row.set_data("target_path", path);
    }

    row
}

fn attach_network_context_menu(row: &ListBoxRow, on_navigate: &Rc<dyn Fn(PathBuf)>) {
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_SECONDARY);
    let row_ref = row.clone();
    let nav_ref = on_navigate.clone();
    click.connect_pressed(move |g, _n, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let popover = gtk4::Popover::builder()
            .has_arrow(false)
            .css_classes(["malus-popover-menu"])
            .build();
        popover.set_parent(&row_ref);
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        popover.set_pointing_to(Some(&rect));
        popover.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);

        let connect_btn = make_sidebar_menu_item(t("branches.menu.connect_to_server"));
        let anchor = row_ref.clone();
        let pop = popover.clone();
        connect_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = anchor.activate_action("win.connect_server", None);
        });
        vbox.append(&connect_btn);

        if let Some(gvfs_root) = crate::network::gvfs_mounts_root() {
            let gvfs_btn = make_sidebar_menu_item(t("branches.menu.open_gvfs_mounts"));
            let pop2 = popover.clone();
            let nav_c = nav_ref.clone();
            gvfs_btn.connect_clicked(move |_| {
                pop2.popdown();
                nav_c(gvfs_root.clone());
            });
            vbox.append(&gvfs_btn);
        }

        popover.set_child(Some(&vbox));
        popover.popup();
    });
    row.add_controller(click);
}

fn attach_trash_context_menu(row: &ListBoxRow) {
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_SECONDARY);
    let row_ref = row.clone();
    click.connect_pressed(move |g, _n, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let popover = gtk4::Popover::builder()
            .has_arrow(false)
            .css_classes(["malus-popover-menu"])
            .build();
        popover.set_parent(&row_ref);
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        popover.set_pointing_to(Some(&rect));
        popover.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);
        let empty_btn = make_sidebar_menu_item(t("branches.menu.empty_trash_ellipsis"));
        let anchor = row_ref.clone();
        let pop = popover.clone();
        empty_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = anchor.activate_action("win.empty_trash", None);
        });
        vbox.append(&empty_btn);
        popover.set_child(Some(&vbox));
        popover.popup();
    });
    row.add_controller(click);
}

pub(crate) fn create_cairo_tag_dot(color_id: &str, size: i32) -> gtk4::DrawingArea {
    let cid = color_id.to_string();
    let area = gtk4::DrawingArea::new();
    area.set_content_width(size);
    area.set_content_height(size);
    area.set_size_request(size, size);
    area.set_valign(Align::Center);
    area.set_halign(Align::Center);
    area.set_can_target(false);
    area.set_draw_func(move |_, cr, w, h| {
        let cx = w as f64 / 2.0;
        let cy = h as f64 / 2.0;
        let r = (w.min(h) as f64 / 2.0) - 1.0;
        if r <= 0.5 {
            return;
        }
        cr.arc(cx, cy, r, 0.0, std::f64::consts::PI * 2.0);
        let rgba: Option<(f64, f64, f64)> = match cid.as_str() {
            "red" => Some((1.0, 0.231, 0.188)),
            "orange" => Some((1.0, 0.584, 0.0)),
            "yellow" => Some((1.0, 0.8, 0.0)),
            "green" => Some((0.204, 0.78, 0.349)),
            "blue" => Some((0.0, 0.478, 1.0)),
            "purple" => Some((0.686, 0.322, 0.871)),
            "gray" => Some((0.557, 0.557, 0.576)),
            _ => None,
        };
        if let Some((red, green, blue)) = rgba {
            cr.set_source_rgba(red, green, blue, 1.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.18);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        } else {
            cr.set_source_rgba(0.55, 0.55, 0.58, 0.75);
            cr.set_line_width(1.3);
            let _ = cr.stroke();
        }
    });
    area
}

fn make_tag_color_menu_item(color_id: &str, label: &str) -> Button {
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    hbox.set_margin_start(2);
    hbox.set_margin_end(4);

    let dot = create_cairo_tag_dot(color_id, 12);

    let text = Label::builder()
        .label(label)
        .halign(Align::Start)
        .hexpand(true)
        .build();

    hbox.append(&dot);
    hbox.append(&text);

    Button::builder()
        .child(&hbox)
        .has_frame(false)
        .css_classes(["flat", "malus-menu-item"])
        .build()
}

fn show_delete_tag_dialog(
    parent_win: Option<&gtk4::Window>,
    tag_id: &str,
    tag_label: &str,
    on_changed: &Rc<dyn Fn()>,
) {
    let mut builder = gtk4::Window::builder()
        .modal(true)
        .resizable(false)
        .destroy_with_parent(true)
        .default_width(360)
        .title(tf("branches.dialogs.delete_tag_title", &[("tag", tag_label)]));
    if let Some(w) = parent_win {
        builder = builder.transient_for(w);
    }
    let dialog = builder.build();

    let vbox = GtkBox::new(Orientation::Vertical, 12);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    let body = Label::builder()
        .label(tf("branches.dialogs.delete_tag_body", &[("tag", tag_label)]))
        .wrap(true)
        .xalign(0.0)
        .build();
    vbox.append(&body);

    let btns = GtkBox::new(Orientation::Horizontal, 8);
    btns.set_halign(Align::End);
    let cancel_btn = Button::with_label(t("branches.dialogs.cancel"));
    let delete_btn = Button::builder()
        .label(t("branches.dialogs.delete"))
        .css_classes(["destructive-action"])
        .build();
    btns.append(&cancel_btn);
    btns.append(&delete_btn);
    vbox.append(&btns);
    dialog.set_child(Some(&vbox));

    let d_cancel = dialog.downgrade();
    cancel_btn.connect_clicked(move |_| {
        if let Some(d) = d_cancel.upgrade() {
            d.close();
        }
    });

    let d_ok = dialog.downgrade();
    let tid = tag_id.to_string();
    let cb = on_changed.clone();
    delete_btn.connect_clicked(move |_| {
        if let Some(d) = d_ok.upgrade() {
            d.close();
        }
        if let Ok(conn) = crate::db::open_db() {
            let _ = crate::db::delete_tag_globally(&conn, &tid);
            refresh_all_sidebars();
            cb();
        }
    });

    dialog.present();
}

fn show_rename_tag_dialog(
    parent_win: Option<&gtk4::Window>,
    tag_id: &str,
    current_label: &str,
    on_changed: &Rc<dyn Fn()>,
) {
    let mut builder = gtk4::Window::builder()
        .modal(true)
        .resizable(false)
        .destroy_with_parent(true)
        .default_width(340)
        .title(t("branches.dialogs.rename_tag_title"));
    if let Some(w) = parent_win {
        builder = builder.transient_for(w);
    }
    let dialog = builder.build();

    let vbox = GtkBox::new(Orientation::Vertical, 12);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    let entry = gtk4::Entry::builder().text(current_label).build();
    entry.select_region(0, -1);
    vbox.append(&entry);

    let btns = GtkBox::new(Orientation::Horizontal, 8);
    btns.set_halign(Align::End);
    let cancel_btn = Button::with_label(t("branches.dialogs.cancel"));
    let save_btn = Button::builder()
        .label(t("branches.dialogs.rename"))
        .css_classes(["suggested-action"])
        .build();
    btns.append(&cancel_btn);
    btns.append(&save_btn);
    vbox.append(&btns);
    dialog.set_child(Some(&vbox));

    let d_cancel = dialog.downgrade();
    cancel_btn.connect_clicked(move |_| {
        if let Some(d) = d_cancel.upgrade() {
            d.close();
        }
    });

    let apply_rename = {
        let d_ok = dialog.downgrade();
        let entry_c = entry.downgrade();
        let tid = tag_id.to_string();
        let cb = on_changed.clone();
        Rc::new(move || {
            let Some(e) = entry_c.upgrade() else {
                return;
            };
            let new_name = e.text().to_string();
            if new_name.trim().is_empty() {
                return;
            }
            if let Some(d) = d_ok.upgrade() {
                d.close();
            }
            if let Ok(conn) = crate::db::open_db() {
                if crate::db::rename_tag(&conn, &tid, &new_name).unwrap_or(false) {
                    refresh_all_sidebars();
                    cb();
                }
            }
        })
    };

    let apply_btn = apply_rename.clone();
    save_btn.connect_clicked(move |_| apply_btn());
    entry.connect_activate(move |_| apply_rename());

    dialog.present();
    entry.grab_focus();
}

fn attach_tag_context_menu(
    row: &ListBoxRow,
    tag_id: String,
    tag_label: String,
    _color_id: String,
    on_changed: &Rc<dyn Fn()>,
) {
    let right_click = GestureClick::new();
    right_click.set_button(gdk::BUTTON_SECONDARY);
    let row_ref = row.downgrade();
    let on_changed = on_changed.clone();

    right_click.connect_pressed(move |g, _n, x, y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let Some(row_widget) = row_ref.upgrade() else {
            return;
        };
        let pop = Popover::builder()
            .has_arrow(false)
            .css_classes(["malus-popover-menu"])
            .build();
        pop.set_parent(&row_widget);
        let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
        pop.set_pointing_to(Some(&rect));
        pop.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);

        // 1. Abrir en una pestaña nueva
        let new_tab_btn = make_sidebar_menu_item(t("branches.menu.open_in_new_tab"));
        {
            let p_tab = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            let spec = format!("@tag:{}", tag_id);
            new_tab_btn.connect_clicked(move |_| {
                if let Some(p) = p_tab.upgrade() {
                    p.popdown();
                }
                if let Some(r) = r_anchor.upgrade() {
                    open_target_in_new_tab(&r, &spec);
                }
            });
        }
        vbox.append(&new_tab_btn);

        vbox.append(&make_sidebar_menu_separator());

        // 2. Eliminar de la barra lateral
        let remove_sidebar_btn = make_sidebar_menu_item(t("branches.menu.remove_from_sidebar"));
        {
            let p_rem = pop.downgrade();
            let tid = tag_id.clone();
            remove_sidebar_btn.connect_clicked(move |_| {
                if let Some(p) = p_rem.upgrade() {
                    p.popdown();
                }
                if let Ok(conn) = crate::db::open_db() {
                    let _ = crate::db::set_tag_hidden_in_sidebar(&conn, &tid, true);
                    refresh_all_sidebars();
                }
            });
        }
        vbox.append(&remove_sidebar_btn);

        // 3. Eliminar etiqueta “<Nombre>”…
        let delete_tag_btn = make_sidebar_menu_item(&tf(
            "branches.menu.delete_tag_ellipsis",
            &[("tag", &tag_label)],
        ));
        {
            let p_del = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            let tid = tag_id.clone();
            let lbl = tag_label.clone();
            let cb = on_changed.clone();
            delete_tag_btn.connect_clicked(move |_| {
                if let Some(p) = p_del.upgrade() {
                    p.popdown();
                }
                let parent_win = r_anchor
                    .upgrade()
                    .and_then(|r| r.root())
                    .and_downcast::<gtk4::Window>();
                show_delete_tag_dialog(parent_win.as_ref(), &tid, &lbl, &cb);
            });
        }
        vbox.append(&delete_tag_btn);

        vbox.append(&make_sidebar_menu_separator());

        // 4. Renombrar “<Nombre>”
        let rename_btn = make_sidebar_menu_item(&tf(
            "branches.menu.rename_quoted",
            &[("name", &tag_label)],
        ));
        {
            let p_ren = pop.downgrade();
            let r_anchor = row_widget.downgrade();
            let tid = tag_id.clone();
            let lbl = tag_label.clone();
            let cb = on_changed.clone();
            rename_btn.connect_clicked(move |_| {
                if let Some(p) = p_ren.upgrade() {
                    p.popdown();
                }
                let parent_win = r_anchor
                    .upgrade()
                    .and_then(|r| r.root())
                    .and_downcast::<gtk4::Window>();
                show_rename_tag_dialog(parent_win.as_ref(), &tid, &lbl, &cb);
            });
        }
        vbox.append(&rename_btn);

        vbox.append(&make_sidebar_menu_separator());

        // 5. Selector de color de etiqueta (Sin color + 7 colores estándar)
        let no_color_btn = make_tag_color_menu_item("none", t("branches.sidebar.tag_no_color"));
        {
            let p_col = pop.downgrade();
            let tid = tag_id.clone();
            let cb = on_changed.clone();
            no_color_btn.connect_clicked(move |_| {
                if let Some(p) = p_col.upgrade() {
                    p.popdown();
                }
                if let Ok(conn) = crate::db::open_db() {
                    let _ = crate::db::set_tag_color(&conn, &tid, "none");
                    refresh_all_sidebars();
                    cb();
                }
            });
        }
        vbox.append(&no_color_btn);

        for def in crate::db::TAG_CATALOG.iter() {
            let color_btn = make_tag_color_menu_item(def.id, def.label());
            let p_col = pop.downgrade();
            let tid = tag_id.clone();
            let cid = def.id.to_string();
            let cb = on_changed.clone();
            color_btn.connect_clicked(move |_| {
                if let Some(p) = p_col.upgrade() {
                    p.popdown();
                }
                if let Ok(conn) = crate::db::open_db() {
                    let _ = crate::db::set_tag_color(&conn, &tid, &cid);
                    refresh_all_sidebars();
                    cb();
                }
            });
            vbox.append(&color_btn);
        }

        pop.set_child(Some(&vbox));
        pop.popup();
    });

    row.add_controller(right_click);
}

fn create_all_tags_row() -> ListBoxRow {
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    hbox.set_margin_start(4);
    hbox.set_margin_end(4);

    // Icono de círculos superpuestos estilo macOS Finder para «Todas las etiquetas…»
    let icon = DrawingArea::builder()
        .content_width(14)
        .content_height(14)
        .valign(Align::Center)
        .halign(Align::Center)
        .build();
    icon.set_draw_func(|da, cr, w, h| {
        let col = da.color();
        let cy = h as f64 * 0.5;
        let r = 3.8;
        cr.set_source_rgba(
            col.red() as f64,
            col.green() as f64,
            col.blue() as f64,
            0.55 * col.alpha() as f64,
        );
        cr.set_line_width(1.25);
        cr.arc(w as f64 * 0.36, cy, r, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        cr.arc(w as f64 * 0.64, cy, r, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
    });

    let label = Label::builder()
        .label(t("branches.finder_extra.all_tags_sidebar"))
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-sidebar-label", "malus-sidebar-label"])
        .build();

    hbox.append(&icon);
    hbox.append(&label);

    let rev = wrap_row_in_revealer(&hbox);
    let row = ListBoxRow::builder()
        .child(&rev)
        .activatable(true)
        .selectable(true)
        .css_classes(["branches-sidebar-row", "branches-sidebar-row-location"])
        .build();
    unsafe {
        row.set_data("target_all_tags", true);
    }
    row
}

fn create_tag_row(tag_id: &str, color_id: &str, title: &str) -> ListBoxRow {
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    hbox.set_margin_start(4);
    hbox.set_margin_end(4);

    let dot = create_cairo_tag_dot(color_id, 11);

    let label = Label::builder()
        .label(title)
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-sidebar-label", "malus-sidebar-label"])
        .build();

    hbox.append(&dot);
    hbox.append(&label);

    let rev = wrap_row_in_revealer(&hbox);
    let row = ListBoxRow::builder()
        .child(&rev)
        .activatable(true)
        .selectable(true)
        .css_classes(["branches-sidebar-row"])
        .build();

    unsafe {
        row.set_data("target_tag", tag_id.to_string());
    }

    row
}

#[cfg(test)]
mod device_path_tests {
    use super::*;

    #[test]
    fn system_paths_are_not_external() {
        for p in ["/", "/boot", "/boot/efi", "/home", "/run/user/1000/gvfs"] {
            assert!(!is_external_mount_path(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn media_paths_are_external() {
        assert!(is_external_mount_path(Path::new("/run/media/cristian/USB")));
        assert!(is_external_mount_path(Path::new("/media/disk")));
        assert!(!is_external_mount_path(Path::new("/media")));
    }

    #[test]
    fn folder_dock_app_config_encodes_spaces_and_maps_icons() {
        let cfg = folder_dock_app_config(
            Path::new("/home/cristian/Mis Documentos/Imágenes"),
            "Imágenes",
            "folder-pictures-symbolic",
        );
        assert_eq!(cfg.name, "Imágenes");
        assert_eq!(cfg.icon, "folder-pictures");
        assert_eq!(
            cfg.command,
            "malus-de-branches file:///home/cristian/Mis%20Documentos/Im%C3%A1genes"
        );
        assert!(cfg.matchers.is_empty());
        assert_eq!(dock_icon_for_sidebar_folder("user-desktop-symbolic"), "user-desktop");
        assert_eq!(
            dock_icon_for_sidebar_folder("system-software-install-symbolic"),
            "system-software-install"
        );
        assert_eq!(dock_icon_for_sidebar_folder("unknown-symbolic"), "folder");

        let apps_cfg = applications_dock_app_config("Aplicaciones");
        assert_eq!(apps_cfg.name, "Aplicaciones");
        assert_eq!(apps_cfg.icon, "system-software-install");
        assert_eq!(apps_cfg.command, "malus-de-branches applications://");
    }

    #[test]
    fn hidden_sidebar_defaults_roundtrip_in_sqlite() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute(
            "CREATE TABLE sidebar_hidden_defaults (folder_path TEXT PRIMARY KEY)",
            [],
        )
        .unwrap();
        let desktop = Path::new("/home/cristian/Escritorio");
        assert!(crate::db::hide_sidebar_path(&conn, desktop).unwrap());
        assert!(crate::db::get_hidden_sidebar_paths(&conn).contains(desktop));
        assert!(crate::db::unhide_sidebar_path(&conn, desktop).unwrap());
        assert!(!crate::db::get_hidden_sidebar_paths(&conn).contains(desktop));

        assert!(crate::db::hide_sidebar_path(&conn, desktop).unwrap());
        assert_eq!(crate::db::restore_all_hidden_sidebar_paths(&conn).unwrap(), 1);
        assert!(crate::db::get_hidden_sidebar_paths(&conn).is_empty());
    }

    #[test]
    fn favorite_drop_zone_distinguishes_pin_edges_and_folder_center() {
        // Carpeta arrastrada sobre fila de carpeta (h = 34): bordes insertan en Favoritos, centro mueve dentro.
        assert_eq!(
            classify_favorite_row_drop_zone(4.0, 34.0, true, true),
            FavoriteRowDropZone::InsertBefore
        );
        assert_eq!(
            classify_favorite_row_drop_zone(17.0, 34.0, true, true),
            FavoriteRowDropZone::DropIntoFolder
        );
        assert_eq!(
            classify_favorite_row_drop_zone(30.0, 34.0, true, true),
            FavoriteRowDropZone::InsertAfter
        );
        // Archivo normal (no carpeta) sobre fila de carpeta siempre mueve dentro, nunca muestra línea de anclaje.
        assert_eq!(
            classify_favorite_row_drop_zone(2.0, 34.0, true, false),
            FavoriteRowDropZone::DropIntoFolder
        );
        // Carpeta sobre Aplicaciones (virtual): mitad superior inserta antes, mitad inferior después.
        assert_eq!(
            classify_favorite_row_drop_zone(10.0, 34.0, false, true),
            FavoriteRowDropZone::InsertBefore
        );
        assert_eq!(
            classify_favorite_row_drop_zone(24.0, 34.0, false, true),
            FavoriteRowDropZone::InsertAfter
        );
        assert_eq!(
            classify_favorite_row_drop_zone(10.0, 34.0, false, false),
            FavoriteRowDropZone::Reject
        );
    }

    #[test]
    fn reorder_target_index_tracks_up_and_down_drag_smoothly() {
        let mids = [17.0, 51.0, 85.0, 119.0, 153.0];
        // Arrastrando índice 3 (119.0) hacia arriba
        assert_eq!(compute_reorder_target_index(&mids, 3, 115.0), 3);
        assert_eq!(compute_reorder_target_index(&mids, 3, 70.0), 2);
        assert_eq!(compute_reorder_target_index(&mids, 3, 40.0), 1);
        assert_eq!(compute_reorder_target_index(&mids, 3, 5.0), 0);
        // Arrastrando índice 1 (51.0) hacia abajo
        assert_eq!(compute_reorder_target_index(&mids, 1, 60.0), 1);
        assert_eq!(compute_reorder_target_index(&mids, 1, 95.0), 2);
        assert_eq!(compute_reorder_target_index(&mids, 1, 165.0), 4);
    }
}
