//! Iconos de apps externas en la barra de menús (StatusNotifierItem).
//!
//! `services::status_notifier` hace de watcher/host y manda los cambios; aquí cada barra
//! (principal y secundarias) tiene su caja de iconos, que se actualiza en el sitio para no
//! cerrar un menú abierto. Clic izquierdo: `Activate` (o el menú si la app solo tiene menú);
//! central: `SecondaryActivate`; derecho: el menú `com.canonical.dbusmenu` de la app, con el
//! mismo aspecto que el menú global; rueda: `Scroll`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib, Box as GtkBox, Button, Image, Orientation, Popover};
use tracing::warn;

use malus_de_common::menubar_apps::{MenuBarApp, MenuBarApps};

use crate::services::dbusmenu::DbusMenuService;
use crate::services::status_notifier::{self as sni, SniEvent, SniItem, SniPixmap, SniStatus};

const ICON_SIZE: i32 = 16;
const FALLBACK_ICON: &str = "application-x-executable-symbolic";

struct TrayButton {
    button: Button,
    image: Image,
    item: Rc<RefCell<SniItem>>,
}

struct Tray {
    container: glib::WeakRef<GtkBox>,
    buttons: RefCell<HashMap<String, TrayButton>>,
}

thread_local! {
    static ITEMS: RefCell<Vec<SniItem>> = const { RefCell::new(Vec::new()) };
    static TRAYS: RefCell<Vec<Rc<Tray>>> = const { RefCell::new(Vec::new()) };
    static SEARCH_PATHS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static STARTED: Cell<bool> = const { Cell::new(false) };
    /// Apps conocidas y cuáles se dejan ver en la barra.
    static APPS: RefCell<MenuBarApps> = RefCell::new(MenuBarApps::load());
}

/// Arranca el watcher (una vez por proceso) y aplica sus cambios a todas las barras.
pub fn start() {
    if STARTED.with(|s| s.replace(true)) {
        return;
    }
    let rx = sni::start();
    glib::spawn_future_local(async move {
        while let Ok(event) = rx.recv().await {
            handle_event(event);
        }
    });
}

fn handle_event(event: SniEvent) {
    // Las barras cerradas (pantallas desconectadas) se olvidan.
    TRAYS.with(|t| t.borrow_mut().retain(|tray| tray.container.upgrade().is_some()));
    match event {
        SniEvent::Upsert(item) => {
            remember_app(&item);
            ITEMS.with(|items| {
                let mut items = items.borrow_mut();
                match items.iter_mut().find(|i| i.key == item.key) {
                    Some(existing) => *existing = item.clone(),
                    None => items.push(item.clone()),
                }
            });
            let trays = TRAYS.with(|t| t.borrow().clone());
            for tray in trays {
                tray.upsert(&item);
            }
        }
        SniEvent::Remove(key) => {
            ITEMS.with(|items| items.borrow_mut().retain(|i| i.key != key));
            let trays = TRAYS.with(|t| t.borrow().clone());
            for tray in trays {
                tray.remove(&key);
            }
        }
    }
}

/// Apunta la app la primera vez que pone un icono, para que Ajustes la ofrezca.
fn remember_app(item: &SniItem) {
    if item.app.is_empty() || APPS.with(|a| a.borrow().apps.contains_key(&item.app)) {
        return;
    }
    let mut apps = MenuBarApps::load();
    apps.apps.entry(item.app.clone()).or_insert_with(|| {
        let (name, icon) = describe_app(item);
        MenuBarApp { name, icon, allowed: true }
    });
    if let Err(err) = apps.save() {
        warn!("No se pudo guardar la app {} de la barra: {err}", item.app);
    }
    APPS.with(|a| a.replace(apps));
}

/// Lee `g_app_info_get_executable` comprobando `NULL`: en `gio` 0.20, `AppInfoExt::executable`
/// asume puntero no nulo y provoca `SIGSEGV` en `strlen()` con archivos `.desktop` sin clave `Exec`.
fn safe_app_info_executable(app_info: &impl glib::object::IsA<gtk4::gio::AppInfo>) -> Option<PathBuf> {
    use glib::translate::ToGlibPtr;
    use std::os::unix::ffi::OsStrExt;
    unsafe {
        let ptr = gtk4::gio::ffi::g_app_info_get_executable(app_info.as_ref().to_glib_none().0);
        if ptr.is_null() {
            None
        } else {
            let bytes = std::ffi::CStr::from_ptr(ptr).to_bytes();
            Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
        }
    }
}

/// Nombre e icono de la app: los de su lanzador o, si no se encuentra, los que da su icono.
fn describe_app(item: &SniItem) -> (String, String) {
    let same = |other: &str| other.eq_ignore_ascii_case(&item.app);
    let launcher = gtk4::gio::AppInfo::all().into_iter().find(|info| {
        info.id().is_some_and(|id| same(id.trim_end_matches(".desktop")))
            || safe_app_info_executable(info)
                .and_then(|path| path.file_name().map(|exe| same(&exe.to_string_lossy())))
                .unwrap_or(false)
    });
    match launcher {
        Some(info) => {
            let icon = info.icon().and_then(|icon| IconExt::to_string(&icon));
            (info.name().to_string(), icon.map(String::from).unwrap_or_default())
        }
        None => {
            let name = [&item.title, &item.tooltip, &item.app].into_iter().find(|s| !s.trim().is_empty());
            (name.cloned().unwrap_or_default(), item.icon_name.clone())
        }
    }
}

/// Muestra u oculta los iconos según lo elegido en Ajustes.
pub fn refresh_allowed() {
    APPS.with(|a| a.replace(MenuBarApps::load()));
    let trays = TRAYS.with(|t| t.borrow().clone());
    for tray in trays {
        for entry in tray.buttons.borrow().values() {
            entry.button.set_visible(is_shown(&entry.item.borrow()));
        }
        if let Some(container) = tray.container.upgrade() {
            tray.update_visibility(&container);
        }
    }
}

fn is_shown(item: &SniItem) -> bool {
    item.status != SniStatus::Passive && APPS.with(|a| a.borrow().is_allowed(&item.app))
}

/// Caja de iconos de apps para una barra.
pub fn create_sni_tray_box() -> GtkBox {
    let container = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .css_classes(["sni-tray"])
        .valign(gtk4::Align::Center)
        .visible(false)
        .build();
    let tray = Rc::new(Tray {
        container: container.downgrade(),
        buttons: RefCell::new(HashMap::new()),
    });
    let items = ITEMS.with(|i| i.borrow().clone());
    for item in &items {
        tray.upsert(item);
    }
    TRAYS.with(|t| t.borrow_mut().push(tray));
    container
}

impl Tray {
    fn upsert(&self, item: &SniItem) {
        let Some(container) = self.container.upgrade() else {
            return;
        };
        let mut buttons = self.buttons.borrow_mut();
        if let Some(existing) = buttons.get(&item.key) {
            *existing.item.borrow_mut() = item.clone();
            apply_item(&existing.button, &existing.image, item);
        } else {
            let entry = build_button(item);
            container.append(&entry.button);
            buttons.insert(item.key.clone(), entry);
        }
        drop(buttons);
        self.update_visibility(&container);
    }

    fn remove(&self, key: &str) {
        let Some(container) = self.container.upgrade() else {
            return;
        };
        if let Some(entry) = self.buttons.borrow_mut().remove(key) {
            container.remove(&entry.button);
        }
        self.update_visibility(&container);
    }

    fn update_visibility(&self, container: &GtkBox) {
        // `is_visible` también cuenta a los padres, y la caja está oculta hasta el primer icono.
        let any = self.buttons.borrow().values().any(|b| b.button.get_visible());
        container.set_visible(any);
    }
}

fn build_button(item: &SniItem) -> TrayButton {
    let button = Button::builder()
        .css_classes(["topbar-btn", "sni-tray-btn"])
        .has_frame(false)
        .build();
    let image = Image::builder().pixel_size(ICON_SIZE).build();
    button.set_child(Some(&image));
    let item_rc = Rc::new(RefCell::new(item.clone()));

    {
        let item_rc = item_rc.clone();
        button.connect_clicked(move |btn| {
            let item = item_rc.borrow().clone();
            activate(item, btn.clone());
        });
    }
    {
        let item_rc = item_rc.clone();
        let click = gtk4::GestureClick::new();
        click.set_button(0);
        let btn_weak = button.downgrade();
        click.connect_pressed(move |gesture, _, _, _| {
            let Some(btn) = btn_weak.upgrade() else {
                return;
            };
            let item = item_rc.borrow().clone();
            match gesture.current_button() {
                2 => {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    call(item, "SecondaryActivate", (0i32, 0i32));
                }
                3 => {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    show_menu(item, btn);
                }
                _ => {}
            }
        });
        button.add_controller(click);
    }
    {
        let item_rc = item_rc.clone();
        let scroll = gtk4::EventControllerScroll::new(
            gtk4::EventControllerScrollFlags::BOTH_AXES | gtk4::EventControllerScrollFlags::DISCRETE,
        );
        scroll.connect_scroll(move |_, dx, dy| {
            let item = item_rc.borrow().clone();
            let (delta, orientation) = if dy.abs() >= dx.abs() {
                (dy, "vertical")
            } else {
                (dx, "horizontal")
            };
            // La especificación usa pasos de rueda de 120 (como Qt); arriba es positivo.
            call(item, "Scroll", (-(delta * 120.0) as i32, orientation.to_string()));
            glib::Propagation::Stop
        });
        button.add_controller(scroll);
    }

    apply_item(&button, &image, item);
    TrayButton {
        button,
        image,
        item: item_rc,
    }
}

fn apply_item(button: &Button, image: &Image, item: &SniItem) {
    let tooltip = item.tooltip_text();
    button.set_tooltip_text((!tooltip.is_empty()).then_some(tooltip));
    button.set_visible(is_shown(item));
    apply_icon(image, item);
}

fn apply_icon(image: &Image, item: &SniItem) {
    let attention = item.status == SniStatus::NeedsAttention
        && (!item.attention_icon_name.is_empty() || item.attention_pixmap.is_some());
    let (name, pixmap) = if attention {
        (&item.attention_icon_name, &item.attention_pixmap)
    } else {
        (&item.icon_name, &item.icon_pixmap)
    };

    if !item.icon_theme_path.is_empty() && is_safe_icon_theme_path(&item.icon_theme_path) {
        add_search_path(&item.icon_theme_path);
    }
    if !name.is_empty() {
        if name.starts_with('/') && Path::new(name).is_file() {
            image.set_from_file(Some(name));
            return;
        }
        let in_theme = gdk::Display::default()
            .map(|d| gtk4::IconTheme::for_display(&d).has_icon(name))
            .unwrap_or(false);
        if in_theme {
            image.set_icon_name(Some(name));
            return;
        }
    }
    // Mostrar pixmap o respaldo de inmediato sin bloquear el hilo principal; si la app indicó
    // un IconThemePath seguro, buscar el icono en segundo plano con límites estrictos (ADR 0024, M12).
    if let Some(texture) = pixmap.as_ref().and_then(pixmap_texture) {
        image.set_paintable(Some(&texture));
    } else {
        image.set_icon_name(Some(FALLBACK_ICON));
    }
    if !name.is_empty() && is_safe_icon_theme_path(&item.icon_theme_path) {
        let dir = item.icon_theme_path.clone();
        let icon_name = name.clone();
        let weak_img = image.downgrade();
        glib::spawn_future_local(async move {
            let found = gtk4::gio::spawn_blocking(move || find_icon_file(&dir, &icon_name))
                .await
                .ok()
                .flatten();
            if let (Some(file), Some(img)) = (found, weak_img.upgrade()) {
                img.set_from_file(Some(file));
            }
        });
    }
}

fn add_search_path(path: &str) {
    let is_new = SEARCH_PATHS.with(|s| s.borrow_mut().insert(path.to_string()));
    if !is_new {
        return;
    }
    if let Some(display) = gdk::Display::default() {
        gtk4::IconTheme::for_display(&display).add_search_path(path);
    }
}

/// Descarta rutas amplias o virtuales (`/`, `/home`, `/tmp`, `/proc`, `/sys`, `/dev`, `$HOME`)
/// para que un `StatusNotifierItem` no provoque recorridos masivos de disco (ADR 0024, M12).
fn is_safe_icon_theme_path(dir: &str) -> bool {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return false;
    }
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    if !real.is_dir() {
        return false;
    }
    for forbidden in ["/proc", "/sys", "/dev"] {
        if real.starts_with(forbidden) {
            return false;
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(real_home) = std::fs::canonicalize(home) {
            if real == real_home {
                return false;
            }
        }
    }
    // Exigir al menos dos segmentos bajo `/` (p. ej. `/usr/share/icons` o `/opt/app/icons`).
    real.components().count() >= 3
}

/// Apps que traen sus iconos sueltos en `IconThemePath` (sin estructura de tema).
/// Acota profundidad y total de entradas visitadas, y no sigue enlaces simbólicos de carpetas.
fn find_icon_file(dir: &str, name: &str) -> Option<PathBuf> {
    const MAX_ICON_WALK_ENTRIES: usize = 256;

    fn walk(dir: &Path, name: &str, depth: u8, budget: &mut usize) -> Option<PathBuf> {
        if *budget == 0 {
            return None;
        }
        let entries = std::fs::read_dir(dir).ok()?;
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            if *budget == 0 {
                break;
            }
            *budget -= 1;
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if ft.is_dir() {
                subdirs.push(path);
            } else if ft.is_file()
                && path.file_stem().is_some_and(|s| s == name)
                && path
                    .extension()
                    .is_some_and(|e| e == "png" || e == "svg" || e == "xpm")
            {
                return Some(path);
            }
        }
        if depth == 0 {
            return None;
        }
        subdirs
            .into_iter()
            .find_map(|d| walk(&d, name, depth - 1, budget))
    }
    if !is_safe_icon_theme_path(dir) {
        return None;
    }
    let mut budget = MAX_ICON_WALK_ENTRIES;
    walk(Path::new(dir), name, 3, &mut budget)
}

fn pixmap_texture(pixmap: &SniPixmap) -> Option<gdk::MemoryTexture> {
    let len = sni::validated_pixmap_byte_len(pixmap.width, pixmap.height)?;
    if pixmap.data.len() < len {
        return None;
    }
    let stride = usize::try_from(pixmap.width).ok()?.checked_mul(4)?;
    let bytes = glib::Bytes::from(&pixmap.data[..len]);
    Some(gdk::MemoryTexture::new(
        pixmap.width,
        pixmap.height,
        gdk::MemoryFormat::A8r8g8b8,
        &bytes,
        stride,
    ))
}

fn call<B>(item: SniItem, method: &'static str, body: B)
where
    B: serde::Serialize + zbus::zvariant::DynamicType + 'static,
{
    glib::spawn_future_local(async move {
        if let Err(err) = sni::call_item(&item, method, &body).await {
            warn!("La app del icono {} no aceptó {method}: {err}", item.key);
        }
    });
}

fn activate(item: SniItem, anchor: Button) {
    if item.item_is_menu && item.menu.is_some() {
        show_menu(item, anchor);
        return;
    }
    glib::spawn_future_local(async move {
        if let Err(err) = sni::call_item(&item, "Activate", &(0i32, 0i32)).await {
            // Algunas apps (libappindicator) no implementan Activate: se abre su menú.
            if item.menu.is_some() {
                show_menu(item, anchor);
            } else {
                warn!("La app del icono {} no aceptó Activate: {err}", item.key);
            }
        }
    });
}

fn show_menu(item: SniItem, anchor: Button) {
    let Some(menu_path) = item.menu.clone() else {
        call(item, "ContextMenu", (0i32, 0i32));
        return;
    };
    glib::spawn_future_local(async move {
        let service = item.service.clone();
        let _ = DbusMenuService::about_to_show(&service, &menu_path, 0).await;
        match DbusMenuService::fetch_items(&service, &menu_path).await {
            Ok(entries) if !entries.is_empty() => {
                if anchor.root().is_none() {
                    return;
                }
                let popover = Popover::builder()
                    .css_classes(["malus-popover-menu"])
                    .has_arrow(false)
                    .position(gtk4::PositionType::Bottom)
                    .build();
                popover.set_offset(0, 4);
                popover.set_parent(&anchor);
                crate::ui::theme::register_popover(&popover);
                let menu_box = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .spacing(1)
                    .build();
                crate::ui::dbus_rows::append_items(
                    &menu_box,
                    &entries,
                    &crate::ui::dbus_rows::Target::dbusmenu(&service, &menu_path),
                    &popover,
                );
                malus_de_ui::popover::set_content(&popover, &menu_box);
                popover.set_offset(0, 4);
                popover.connect_closed(|p| {
                    let p = p.clone();
                    glib::idle_add_local_once(move || p.unparent());
                });
                popover.popup();
            }
            Ok(_) => call(item, "ContextMenu", (0i32, 0i32)),
            Err(err) => {
                warn!("No se pudo leer el menú del icono {}: {err}", item.key);
                call(item, "ContextMenu", (0i32, 0i32));
            }
        }
    });
}
