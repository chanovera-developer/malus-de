//! Diálogos de Branches con el diseño de macOS: «Nueva carpeta», «¿Reemplazar?» e «Ir a la
//! carpeta» (ADR 0016).
//!
//! Son ventanas modales hijas (transient) de la ventana que los pide. El compositor las centra
//! sobre ella y, en el panel Abrir/Guardar (que tiene app_id de hoja), además la oscurece, como
//! una hoja sobre otra hoja.

use gtk4::prelude::*;
use gtk4::{gdk, glib, Align, Box as GtkBox, Button, Entry, Image, Label, Orientation, Window};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn es() -> bool {
    malus_de_common::is_spanish_locale()
}

/// Ventana del diálogo: sin decoración ni título visible; el compositor dibuja esquinas y sombra.
fn dialog_window(parent: &Window, class: &str, title: &str) -> Window {
    let window = Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(title)
        .css_classes(["malus-sheet-dialog", class])
        .build();
    if let Some(app) = parent.application() {
        window.set_application(Some(&app));
    }
    window
}

/// Esc cierra el diálogo.
fn close_on_escape(window: &Window) {
    let keys = gtk4::EventControllerKey::new();
    let w = window.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            if let Some(w) = w.upgrade() {
                w.close();
            }
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CapsuleKind {
    Secondary,
    Destructive,
}

/// Botón ancho de alerta de macOS: cápsula gris o, el destructivo, rojo claro con texto rojo.
fn alert_button(label: &str, kind: CapsuleKind) -> (gtk4::Overlay, Button) {
    let btn = Button::builder()
        .label(label)
        .has_frame(false)
        .hexpand(true)
        .css_classes([match kind {
            CapsuleKind::Secondary => "malus-alert-btn",
            CapsuleKind::Destructive => "malus-alert-btn-destructive",
        }])
        .build();
    let bg = gtk4::DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let (width, height) = (w as f64, h as f64);
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let flags = btn_weak
            .upgrade()
            .map(|b| b.state_flags())
            .unwrap_or(gtk4::StateFlags::empty());
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let active = flags.contains(gtk4::StateFlags::ACTIVE);
        let dark = libadwaita::StyleManager::default().is_dark();
        crate::app_window::squircle_path(cr, width, height, height / 2.0);
        match kind {
            CapsuleKind::Secondary => {
                let base = if dark { 1.0 } else { 0.0 };
                let a = match (dark, active, hovered) {
                    (true, true, _) => 0.24,
                    (true, false, true) => 0.18,
                    (true, false, false) => 0.12,
                    (false, true, _) => 0.16,
                    (false, false, true) => 0.11,
                    (false, false, false) => 0.075,
                };
                cr.set_source_rgba(base, base, base, a);
            }
            CapsuleKind::Destructive => {
                let a = if active {
                    0.34
                } else if hovered {
                    0.26
                } else {
                    0.18
                };
                cr.set_source_rgba(1.0, 0.23, 0.19, a);
            }
        }
        let _ = cr.fill();
    });
    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| bg_state.queue_draw());
    let overlay = gtk4::Overlay::builder().hexpand(true).build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&btn);
    overlay.set_measure_overlay(&btn, true);
    (overlay, btn)
}

/// Campo de texto squircle con anillo de foco de acento (como «Guardar como»).
fn squircle_entry(entry: &Entry, height: i32, radius: f64) -> gtk4::Overlay {
    entry.add_css_class("branches-search-entry");
    let shell = crate::app_window::create_squircle_input_shell(entry, height, Some(radius));
    shell.set_hexpand(true);
    shell
}

/// «Nueva carpeta»: título, «Nombre de la nueva carpeta dentro de “X”:», campo con «carpeta
/// sin título» seleccionado y [Cancelar] [Crear]. `on_create` recibe el nombre escrito.
pub(crate) fn new_folder(parent: &Window, folder: &Path, on_create: impl Fn(String) + 'static) {
    let es = es();
    let title = if es { "Nueva carpeta" } else { "New Folder" };
    let window = dialog_window(parent, "malus-new-folder-dialog", title);
    let folder_name = folder
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| folder.to_string_lossy().to_string());

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .width_request(380)
        .css_classes(["malus-sheet-dialog-content"])
        .build();
    content.append(
        &Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["malus-sheet-dialog-title"])
            .build(),
    );
    content.append(
        &Label::builder()
            .label(if es {
                format!("Nombre de la nueva carpeta dentro de “{folder_name}”:")
            } else {
                format!("Name of new folder inside “{folder_name}”:")
            })
            .xalign(0.0)
            .wrap(true)
            .css_classes(["malus-sheet-dialog-text"])
            .build(),
    );
    let entry = Entry::builder()
        .text(if es { "carpeta sin título" } else { "untitled folder" })
        .hexpand(true)
        .build();
    entry.add_css_class("malus-sheet-dialog-entry");
    let shell = squircle_entry(&entry, 30, 8.0);
    shell.set_margin_top(10);
    content.append(&shell);

    let buttons = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(20)
        .build();
    let (cancel_wrap, cancel) =
        crate::file_chooser::footer_button(if es { "Cancelar" } else { "Cancel" }, false);
    let (create_wrap, create) =
        crate::file_chooser::footer_button(if es { "Crear" } else { "Create" }, true);
    cancel_wrap.set_width_request(78);
    create_wrap.set_width_request(78);
    buttons.append(&cancel_wrap);
    buttons.append(&create_wrap);
    content.append(&buttons);
    window.set_child(Some(&content));

    let w = window.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = w.upgrade() {
            w.close();
        }
    });
    let on_create = Rc::new(on_create);
    let submit = {
        let w = window.downgrade();
        let entry = entry.clone();
        move || {
            let name = entry.text().trim().to_string();
            if name.is_empty() || name.contains('/') {
                entry.error_bell();
                return;
            }
            if let Some(w) = w.upgrade() {
                w.close();
            }
            on_create(name);
        }
    };
    let submit = Rc::new(submit);
    {
        let s = submit.clone();
        create.connect_clicked(move |_| s());
        let s = submit.clone();
        entry.connect_activate(move |_| s());
    }
    {
        let create = create.clone();
        entry.connect_changed(move |e| create.set_sensitive(!e.text().trim().is_empty()));
    }
    close_on_escape(&window);
    window.present();
    entry.grab_focus();
    entry.select_region(0, -1);
}

/// «“X” ya existe. ¿Quieres reemplazarlo?»: icono de aviso, texto y [Cancelar] [Reemplazar]
/// anchos, el segundo en rojo. Cancelar es el botón por omisión, como en macOS.
pub(crate) fn confirm_replace(parent: &Window, target: &Path, on_replace: impl Fn() + 'static) {
    let es = es();
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let folder = target
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "/".to_string());
    let window = dialog_window(
        parent,
        "malus-replace-dialog",
        if es { "Reemplazar" } else { "Replace" },
    );

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .width_request(300)
        .css_classes(["malus-sheet-dialog-content", "malus-alert-content"])
        .build();
    let icon = Image::builder()
        .icon_name("dialog-warning")
        .pixel_size(64)
        .halign(Align::Start)
        .build();
    content.append(&icon);
    content.append(
        &Label::builder()
            .label(if es {
                format!("“{name}” ya existe. ¿Quieres reemplazarlo?")
            } else {
                format!("“{name}” already exists. Do you want to replace it?")
            })
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(34)
            .css_classes(["malus-sheet-dialog-title", "malus-alert-title"])
            .build(),
    );
    content.append(
        &Label::builder()
            .label(if es {
                format!(
                    "Ya existe un archivo o una carpeta con este nombre en {folder}. Si lo reemplazas, se borrará el contenido actual."
                )
            } else {
                format!(
                    "A file or folder with the same name already exists in {folder}. Replacing it will overwrite its current contents."
                )
            })
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(38)
            .css_classes(["malus-sheet-dialog-text", "malus-alert-text"])
            .build(),
    );
    let buttons = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .homogeneous(true)
        .margin_top(18)
        .build();
    let (cancel_wrap, cancel) =
        alert_button(if es { "Cancelar" } else { "Cancel" }, CapsuleKind::Secondary);
    let (replace_wrap, replace) = alert_button(
        if es { "Reemplazar" } else { "Replace" },
        CapsuleKind::Destructive,
    );
    buttons.append(&cancel_wrap);
    buttons.append(&replace_wrap);
    content.append(&buttons);
    window.set_child(Some(&content));
    window.set_default_widget(Some(&cancel));

    let w = window.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = w.upgrade() {
            w.close();
        }
    });
    let w = window.downgrade();
    replace.connect_clicked(move |_| {
        if let Some(w) = w.upgrade() {
            w.close();
        }
        on_replace();
    });
    close_on_escape(&window);
    window.present();
    cancel.grab_focus();
}

// ---------- Ir a la carpeta ----------

/// Filas de sugerencias visibles (alto fijo: la ventana no cambia de tamaño al escribir).
const GOTO_ROWS: usize = 8;
const GOTO_ROW_HEIGHT: i32 = 28;
const GOTO_MAX_RECENTS: usize = GOTO_ROWS;

fn goto_recents_path() -> PathBuf {
    crate::file_chooser::malus_config_dir().join("go-to-folder-recent")
}

fn load_goto_recents() -> Vec<PathBuf> {
    std::fs::read_to_string(goto_recents_path())
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .take(GOTO_MAX_RECENTS)
        .collect()
}

fn remember_goto(path: &Path) {
    let mut recents = load_goto_recents();
    recents.retain(|p| p != path);
    recents.insert(0, path.to_path_buf());
    recents.truncate(GOTO_MAX_RECENTS);
    let file = goto_recents_path();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body: String = recents
        .iter()
        .map(|p| format!("{}\n", p.to_string_lossy()))
        .collect();
    let _ = std::fs::write(file, body);
}

/// Convierte lo escrito en una ruta: `~`, `~/…`, absoluta o relativa a `base`.
pub(crate) fn expand_path(raw: &str, base: &Path) -> PathBuf {
    let raw = raw.trim();
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    if raw == "~" {
        home
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else if raw.starts_with('/') {
        PathBuf::from(raw)
    } else {
        base.join(raw)
    }
}

/// Sugerencias para lo escrito: el contenido de la carpeta hasta la última «/» cuyo nombre
/// empieza por lo que sigue (sin distinguir mayúsculas). Carpetas primero; los ocultos sólo si
/// se escribe el punto.
pub(crate) fn goto_suggestions(raw: &str, base: &Path, limit: usize) -> Vec<PathBuf> {
    let raw = raw.trim();
    // Lo que va tras la última «/» es el prefijo; lo anterior, la carpeta. Se parte el texto
    // y no la ruta: `Path` descarta un «.» final y no se podrían pedir los ocultos.
    let (dir, prefix) = if raw == "~" {
        (expand_path(raw, base), String::new())
    } else {
        match raw.rfind('/') {
            Some(i) => (expand_path(&raw[..=i], base), raw[i + 1..].to_lowercase()),
            None => (base.to_path_buf(), raw.to_lowercase()),
        }
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<(bool, String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && !prefix.starts_with('.') {
                return None;
            }
            if !name.to_lowercase().starts_with(&prefix) {
                return None;
            }
            let path = e.path();
            Some((!path.is_dir(), name.to_lowercase(), path))
        })
        .collect();
    found.sort();
    found.into_iter().take(limit).map(|(_, _, p)| p).collect()
}

/// «Ir a la carpeta» como en macOS: campo con icono de carpeta y, debajo, sugerencias que se
/// completan al escribir (al abrir, las carpetas recientes). ↑/↓ eligen, Tab completa, Intro
/// va y Esc cierra. `on_go` recibe la ruta (carpeta o archivo) que existe.
pub(crate) fn go_to_folder(parent: &Window, base: &Path, on_go: impl Fn(PathBuf) + 'static) {
    let es = es();
    let window = dialog_window(
        parent,
        "malus-goto-dialog",
        if es { "Ir a la carpeta" } else { "Go to Folder" },
    );
    let base = base.to_path_buf();

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .width_request(520)
        .css_classes(["malus-goto-content"])
        .build();
    let field = GtkBox::new(Orientation::Horizontal, 8);
    field.append(
        &Image::builder()
            .icon_name("folder")
            .pixel_size(20)
            .valign(Align::Center)
            .build(),
    );
    let entry = Entry::builder()
        .placeholder_text(if es {
            "Ir a la carpeta: ~/Descargas, /etc…"
        } else {
            "Go to folder: ~/Downloads, /etc…"
        })
        .hexpand(true)
        .valign(Align::Center)
        .css_classes(["malus-goto-entry"])
        .build();
    field.append(&entry);
    field.set_margin_start(10);
    field.set_margin_end(10);
    let field_shell = squircle_entry_box(&field, &entry);
    content.append(&field_shell);

    let header = Label::builder()
        .xalign(0.0)
        .css_classes(["malus-goto-header"])
        .build();
    content.append(&header);
    let list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .height_request(GOTO_ROWS as i32 * GOTO_ROW_HEIGHT)
        .css_classes(["malus-goto-list"])
        .build();
    content.append(&list);
    window.set_child(Some(&content));

    let rows: Rc<RefCell<Vec<(Button, PathBuf)>>> = Rc::new(RefCell::new(Vec::new()));
    let selected: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    let on_go = Rc::new(on_go);

    let go = {
        let w = window.downgrade();
        let on_go = on_go.clone();
        let entry = entry.clone();
        Rc::new(move |path: PathBuf| {
            if !path.exists() {
                entry.error_bell();
                return;
            }
            remember_goto(&path);
            if let Some(w) = w.upgrade() {
                w.close();
            }
            on_go(path);
        })
    };

    let paint_selection = {
        let rows = rows.clone();
        let selected = selected.clone();
        Rc::new(move || {
            for (i, (btn, _)) in rows.borrow().iter().enumerate() {
                if selected.get() == Some(i) {
                    btn.set_state_flags(gtk4::StateFlags::PRELIGHT, false);
                    btn.add_css_class("selected");
                } else {
                    btn.unset_state_flags(gtk4::StateFlags::PRELIGHT);
                    btn.remove_css_class("selected");
                }
            }
        })
    };

    let refresh = {
        let rows = rows.clone();
        let selected = selected.clone();
        let list = list.clone();
        let header = header.clone();
        let base = base.clone();
        let go = go.clone();
        let paint = paint_selection.clone();
        Rc::new(move |raw: &str| {
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            rows.borrow_mut().clear();
            let (items, title) = if raw.trim().is_empty() {
                (
                    load_goto_recents(),
                    if es { "Recientes" } else { "Recents" },
                )
            } else {
                (goto_suggestions(raw, &base, GOTO_ROWS), "")
            };
            header.set_label(title);
            header.set_visible(!title.is_empty());
            for path in items {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                row.append(
                    &Image::builder()
                        .icon_name(if path.is_dir() { "folder" } else { "text-x-generic" })
                        .pixel_size(16)
                        .build(),
                );
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string());
                row.append(&Label::builder().label(&name).xalign(0.0).build());
                let dir = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                row.append(
                    &Label::builder()
                        .label(&dir)
                        .xalign(1.0)
                        .hexpand(true)
                        .ellipsize(gtk4::pango::EllipsizeMode::Start)
                        .css_classes(["malus-goto-row-path"])
                        .build(),
                );
                let btn = Button::builder()
                    .child(&row)
                    .has_frame(false)
                    .height_request(GOTO_ROW_HEIGHT)
                    .css_classes(["popover-menu-item", "malus-goto-row"])
                    .build();
                crate::app_window::attach_squircle_menu_hover(&btn);
                let go = go.clone();
                let p = path.clone();
                btn.connect_clicked(move |_| go(p.clone()));
                list.append(&btn);
                rows.borrow_mut().push((btn, path));
            }
            // Con texto escrito, la primera sugerencia queda elegida (Intro va a ella).
            selected.set(if raw.trim().is_empty() || rows.borrow().is_empty() {
                None
            } else {
                Some(0)
            });
            paint();
        })
    };
    {
        let refresh = refresh.clone();
        entry.connect_changed(move |e| refresh(e.text().as_str()));
    }
    {
        let go = go.clone();
        let rows = rows.clone();
        let selected = selected.clone();
        let base = base.clone();
        entry.connect_activate(move |e| {
            let typed = expand_path(e.text().as_str(), &base);
            // Lo escrito manda si existe; si no, la sugerencia elegida.
            let target = if typed.exists() && !e.text().trim().is_empty() {
                Some(typed)
            } else {
                selected
                    .get()
                    .and_then(|i| rows.borrow().get(i).map(|(_, p)| p.clone()))
            };
            match target {
                Some(p) => go(p),
                None => e.error_bell(),
            }
        });
    }

    // ↑/↓ mueven la elección, Tab completa con ella, Esc cierra.
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let w = window.downgrade();
        let rows = rows.clone();
        let selected = selected.clone();
        let paint = paint_selection.clone();
        let entry = entry.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            let n = rows.borrow().len();
            match key {
                gdk::Key::Escape => {
                    if let Some(w) = w.upgrade() {
                        w.close();
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::Down | gdk::Key::Up if n > 0 => {
                    let next = match (selected.get(), key == gdk::Key::Down) {
                        (None, true) => 0,
                        (None, false) => n - 1,
                        (Some(i), true) => (i + 1).min(n - 1),
                        (Some(i), false) => i.saturating_sub(1),
                    };
                    selected.set(Some(next));
                    paint();
                    glib::Propagation::Stop
                }
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab => {
                    let choice = selected
                        .get()
                        .or(if n > 0 { Some(0) } else { None })
                        .and_then(|i| rows.borrow().get(i).map(|(_, p)| p.clone()));
                    if let Some(p) = choice {
                        let mut text = display_path(&p);
                        if p.is_dir() {
                            text.push('/');
                        }
                        entry.set_text(&text);
                        entry.set_position(-1);
                    }
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
    }
    window.add_controller(keys);

    refresh("");
    window.present();
    entry.grab_focus();
}

/// Ruta con `~` en lugar de la carpeta personal, como la escribe la gente.
fn display_path(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rest) = path.strip_prefix(&home) {
            return if rest.as_os_str().is_empty() {
                "~".to_string()
            } else {
                format!("~/{}", rest.to_string_lossy())
            };
        }
    }
    path.to_string_lossy().to_string()
}

/// Campo grande de «Ir a la carpeta»: icono + entrada dentro de la cápsula squircle de cristal.
fn squircle_entry_box(field: &GtkBox, entry: &Entry) -> gtk4::Overlay {
    entry.add_css_class("branches-search-entry");
    let shell = crate::app_window::create_squircle_input_shell(field, 38, Some(10.0));
    shell.set_hexpand(true);
    // El anillo de foco sigue al campo de texto, no a la caja.
    let _ = entry;
    shell
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rutas_y_sugerencias() {
        let tmp = std::env::temp_dir().join(format!("malus-goto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("Documentos")).unwrap();
        std::fs::create_dir_all(tmp.join("Descargas")).unwrap();
        std::fs::create_dir_all(tmp.join(".oculta")).unwrap();
        std::fs::write(tmp.join("datos.txt"), b"x").unwrap();

        assert_eq!(expand_path("Documentos", &tmp), tmp.join("Documentos"));
        assert_eq!(expand_path("/etc", &tmp), PathBuf::from("/etc"));

        let base = format!("{}/", tmp.display());
        // Carpetas primero, sin ocultos.
        assert_eq!(
            goto_suggestions(&base, &tmp, 8),
            vec![tmp.join("Descargas"), tmp.join("Documentos"), tmp.join("datos.txt")]
        );
        // Prefijo sin distinguir mayúsculas.
        assert_eq!(
            goto_suggestions(&format!("{base}do"), &tmp, 8),
            vec![tmp.join("Documentos")]
        );
        // Los ocultos sólo si se escribe el punto.
        assert_eq!(
            goto_suggestions(&format!("{base}."), &tmp, 8),
            vec![tmp.join(".oculta")]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
