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
        let any = self.buttons.borrow().values().any(|b| b.button.is_visible());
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
    button.set_visible(item.status != SniStatus::Passive);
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

    if !item.icon_theme_path.is_empty() {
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
        if let Some(file) = find_icon_file(&item.icon_theme_path, name) {
            image.set_from_file(Some(file));
            return;
        }
    }
    if let Some(texture) = pixmap.as_ref().map(pixmap_texture) {
        image.set_paintable(Some(&texture));
        return;
    }
    image.set_icon_name(Some(FALLBACK_ICON));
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

/// Apps que traen sus iconos sueltos en `IconThemePath` (sin estructura de tema).
fn find_icon_file(dir: &str, name: &str) -> Option<PathBuf> {
    fn walk(dir: &Path, name: &str, depth: u8) -> Option<PathBuf> {
        let entries = std::fs::read_dir(dir).ok()?;
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                subdirs.push(path);
            } else if path.file_stem().is_some_and(|s| s == name)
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
        subdirs.into_iter().find_map(|d| walk(&d, name, depth - 1))
    }
    if dir.is_empty() {
        return None;
    }
    walk(Path::new(dir), name, 3)
}

fn pixmap_texture(pixmap: &SniPixmap) -> gdk::MemoryTexture {
    let len = (pixmap.width * pixmap.height * 4) as usize;
    let bytes = glib::Bytes::from(&pixmap.data[..len]);
    gdk::MemoryTexture::new(
        pixmap.width,
        pixmap.height,
        gdk::MemoryFormat::A8r8g8b8,
        &bytes,
        (pixmap.width * 4) as usize,
    )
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
                for entry in &entries {
                    crate::ui::global_menu::append_dbus_menu_item(
                        &menu_box,
                        entry,
                        &service,
                        &menu_path,
                        &popover,
                    );
                }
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
