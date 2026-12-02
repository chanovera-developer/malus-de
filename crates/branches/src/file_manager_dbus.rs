use gtk4::gio;
use gtk4::prelude::*;
use gtk4::Application;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::app_window::{self, BranchesWindow};
use crate::fs_backend::percent_decode_file_uri;
use crate::info_window;
use crate::{is_trash_uri, trash_files_dir};

pub const FILE_MANAGER_BUS_NAME: &str = "org.freedesktop.FileManager1";
pub const FILE_MANAGER_OBJECT_PATH: &str = "/org/freedesktop/FileManager1";
pub const FILE_MANAGER_INTERFACE_NAME: &str = "org.freedesktop.FileManager1";

pub const FILE_MANAGER_INTROSPECTION_XML: &str = r#"
<node>
  <interface name="org.freedesktop.FileManager1">
    <method name="ShowFolders">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
    <method name="ShowItems">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
    <method name="ShowItemProperties">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
  </interface>
</node>
"#;

struct FileManagerDbusRegistration {
    connection: gio::DBusConnection,
    registration_id: gio::RegistrationId,
    owner_id: gio::OwnerId,
}

thread_local! {
    static FILE_MANAGER_DBUS: RefCell<Option<FileManagerDbusRegistration>> =
        const { RefCell::new(None) };
}

fn normalize_path_separators(path: PathBuf) -> PathBuf {
    if path == Path::new("/") {
        return path;
    }
    let raw = path.to_string_lossy();
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        PathBuf::from("/")
    } else if trimmed.len() == raw.len() {
        path
    } else {
        PathBuf::from(trimmed)
    }
}

/// Resuelve una URI o ruta recibida vía `org.freedesktop.FileManager1` a una ruta local.
pub fn resolve_dbus_uri_to_path(
    raw_uri: &str,
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> Option<PathBuf> {
    let trimmed = raw_uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_trash_uri(trimmed) {
        return Some(trash_files_dir(home, xdg_data_home));
    }
    if trimmed.starts_with("file://") {
        let parsed = gio::File::for_uri(trimmed)
            .path()
            .or_else(|| percent_decode_file_uri(trimmed));
        return parsed.map(normalize_path_separators);
    }
    if trimmed.contains("://") {
        return gio::File::for_uri(trimmed)
            .path()
            .map(normalize_path_separators);
    }
    if trimmed == "~" {
        return Some(home.to_path_buf());
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return Some(normalize_path_separators(home.join(rest)));
    }
    Some(normalize_path_separators(PathBuf::from(trimmed)))
}

/// Construye la lista ordenada y sin duplicados de carpetas a abrir para `ShowFolders`.
/// Si una URI apunta a un archivo regular existente, abre su carpeta contenedora.
pub fn plan_show_folders(
    uris: &[String],
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    let mut seen = HashSet::new();

    for uri in uris {
        let Some(path) = resolve_dbus_uri_to_path(uri, home, xdg_data_home) else {
            continue;
        };
        let target = if path.is_dir() {
            path
        } else if path.exists() || path.symlink_metadata().is_ok() {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("/"))
        } else {
            path
        };
        if seen.insert(target.clone()) {
            folders.push(target);
        }
    }

    folders
}

/// Agrupa las URIs de `ShowItems` por directorio padre manteniendo el orden y eliminando duplicados.
/// Según la especificación FreeDesktop, si una URI es un directorio se abre su padre seleccionándolo
/// (salvo `/` que se abre directamente).
pub fn plan_show_items(
    uris: &[String],
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> Vec<(PathBuf, Vec<String>)> {
    let mut groups: Vec<(PathBuf, Vec<String>)> = Vec::new();
    let mut dir_to_idx: HashMap<PathBuf, usize> = HashMap::new();

    for uri in uris {
        let Some(path) = resolve_dbus_uri_to_path(uri, home, xdg_data_home) else {
            continue;
        };
        if path == Path::new("/") {
            if !dir_to_idx.contains_key(&path) {
                let idx = groups.len();
                dir_to_idx.insert(path.clone(), idx);
                groups.push((path, Vec::new()));
            }
            continue;
        }
        let Some(file_name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/"));

        if let Some(&idx) = dir_to_idx.get(&parent) {
            let names = &mut groups[idx].1;
            if !names.iter().any(|existing| existing == &file_name) {
                names.push(file_name);
            }
        } else {
            let idx = groups.len();
            dir_to_idx.insert(parent.clone(), idx);
            groups.push((parent, vec![file_name]));
        }
    }

    groups
}

/// Resuelve y deduplica las rutas a inspeccionar en `ShowItemProperties`.
pub fn plan_show_item_properties(
    uris: &[String],
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    for uri in uris {
        let Some(path) = resolve_dbus_uri_to_path(uri, home, xdg_data_home) else {
            continue;
        };
        if seen.insert(path.clone()) {
            paths.push(path);
        }
    }

    paths
}

fn handle_show_folders(
    app: &Application,
    uris: &[String],
    home: &Path,
    xdg_data_home: Option<&Path>,
) {
    let folders = plan_show_folders(uris, home, xdg_data_home);
    if folders.is_empty() {
        return;
    }

    let trash_dir = trash_files_dir(home, xdg_data_home);
    let open_in_tabs = malus_de_common::config::BranchesConfig::load().open_folders_in_tabs;

    for folder in folders {
        if folder == trash_dir {
            let _ = std::fs::create_dir_all(&folder);
        }
        if open_in_tabs {
            if let Some(existing) = app_window::active_open_window() {
                existing.open_or_focus_folder(folder);
                existing.present();
                continue;
            }
        }
        let window = BranchesWindow::new(app, folder);
        window.present();
    }
}

fn handle_show_items(
    app: &Application,
    uris: &[String],
    home: &Path,
    xdg_data_home: Option<&Path>,
) {
    let groups = plan_show_items(uris, home, xdg_data_home);
    if groups.is_empty() {
        return;
    }

    let trash_dir = trash_files_dir(home, xdg_data_home);
    let open_in_tabs = malus_de_common::config::BranchesConfig::load().open_folders_in_tabs;

    for (parent_dir, item_names) in groups {
        if parent_dir == trash_dir {
            let _ = std::fs::create_dir_all(&parent_dir);
        }
        if open_in_tabs {
            if let Some(existing) = app_window::active_open_window() {
                existing.open_folder_and_select_items(parent_dir, &item_names);
                existing.present();
                continue;
            }
        }
        let window = BranchesWindow::new(app, parent_dir);
        if !item_names.is_empty() {
            window.reveal_items_in_active_pane(&item_names);
        }
        window.present();
    }
}

fn handle_show_item_properties(
    app: &Application,
    uris: &[String],
    home: &Path,
    xdg_data_home: Option<&Path>,
) {
    let paths = plan_show_item_properties(uris, home, xdg_data_home);
    if paths.is_empty() {
        return;
    }

    for path in paths {
        if let Some(existing) = app_window::active_open_window() {
            existing.open_info_for_path(path);
        } else {
            info_window::show_get_info_standalone(app, path);
        }
    }
}

/// Registra el objeto `/org/freedesktop/FileManager1` y reclama el nombre D-Bus
/// `org.freedesktop.FileManager1` en el bus de sesión del usuario.
pub fn register_file_manager_service(
    app: &Application,
    home: PathBuf,
    xdg_data_home: Option<PathBuf>,
) {
    let already_registered = FILE_MANAGER_DBUS.with(|slot| slot.borrow().is_some());
    if already_registered {
        return;
    }

    let connection = match app
        .dbus_connection()
        .or_else(|| gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok())
    {
        Some(conn) => conn,
        None => {
            tracing::warn!(
                "No se pudo obtener conexión D-Bus de sesión para {}",
                FILE_MANAGER_BUS_NAME
            );
            return;
        }
    };

    let node_info = match gio::DBusNodeInfo::for_xml(FILE_MANAGER_INTROSPECTION_XML) {
        Ok(info) => info,
        Err(err) => {
            tracing::error!("XML de introspección inválido para FileManager1: {err}");
            return;
        }
    };
    let Some(interface_info) = node_info.lookup_interface(FILE_MANAGER_INTERFACE_NAME) else {
        tracing::error!(
            "No se encontró la interfaz {} en el XML de introspección",
            FILE_MANAGER_INTERFACE_NAME
        );
        return;
    };

    let app_for_calls = app.clone();
    let registration_id = match connection
        .register_object(FILE_MANAGER_OBJECT_PATH, &interface_info)
        .method_call(
            move |_conn, _sender, _path, _iface, method_name, parameters, invocation| {
                let parsed = parameters.get::<(Vec<String>, String)>();
                let Some((uris, _startup_id)) = parsed else {
                    invocation.return_error(
                        gio::DBusError::InvalidArgs,
                        "Se esperaban parámetros (as URIs, s StartupId)",
                    );
                    return;
                };

                tracing::info!(
                    "📂 [FileManager1] {} ({} URI(s))",
                    method_name,
                    uris.len()
                );

                match method_name {
                    "ShowFolders" => {
                        handle_show_folders(
                            &app_for_calls,
                            &uris,
                            &home,
                            xdg_data_home.as_deref(),
                        );
                        invocation.return_value(None);
                    }
                    "ShowItems" => {
                        handle_show_items(
                            &app_for_calls,
                            &uris,
                            &home,
                            xdg_data_home.as_deref(),
                        );
                        invocation.return_value(None);
                    }
                    "ShowItemProperties" => {
                        handle_show_item_properties(
                            &app_for_calls,
                            &uris,
                            &home,
                            xdg_data_home.as_deref(),
                        );
                        invocation.return_value(None);
                    }
                    other => {
                        invocation.return_error(
                            gio::DBusError::UnknownMethod,
                            &format!("Método desconocido en FileManager1: {other}"),
                        );
                    }
                }
            },
        )
        .build()
    {
        Ok(id) => id,
        Err(err) => {
            tracing::warn!(
                "No se pudo registrar {} en D-Bus: {err}",
                FILE_MANAGER_OBJECT_PATH
            );
            return;
        }
    };

    let owner_id = gio::bus_own_name_on_connection(
        &connection,
        FILE_MANAGER_BUS_NAME,
        gio::BusNameOwnerFlags::ALLOW_REPLACEMENT | gio::BusNameOwnerFlags::REPLACE,
        |_conn, name| {
            tracing::info!("✅ [FileManager1] Servicio D-Bus adquirido: {name}");
        },
        |_conn, name| {
            tracing::info!("ℹ️ [FileManager1] Nombre D-Bus liberado o reemplazado: {name}");
        },
    );

    FILE_MANAGER_DBUS.with(|slot| {
        *slot.borrow_mut() = Some(FileManagerDbusRegistration {
            connection,
            registration_id,
            owner_id,
        });
    });
}

/// Libera el registro D-Bus de `org.freedesktop.FileManager1` al cerrar la aplicación.
pub fn unregister_file_manager_service() {
    FILE_MANAGER_DBUS.with(|slot| {
        if let Some(reg) = slot.borrow_mut().take() {
            gio::bus_unown_name(reg.owner_id);
            let _ = reg.connection.unregister_object(reg.registration_id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dbus_introspection_xml_parses_all_three_methods() {
        let node = gio::DBusNodeInfo::for_xml(FILE_MANAGER_INTROSPECTION_XML)
            .expect("El XML de introspección de FileManager1 debe ser válido");
        let iface = node
            .lookup_interface(FILE_MANAGER_INTERFACE_NAME)
            .expect("Debe existir la interfaz org.freedesktop.FileManager1");

        for method_name in ["ShowFolders", "ShowItems", "ShowItemProperties"] {
            assert!(
                iface.lookup_method(method_name).is_some(),
                "Falta el método {method_name}"
            );
        }
    }

    #[test]
    fn resolve_dbus_uri_handles_file_uris_percent_encoding_trash_and_raw_paths() {
        let home = Path::new("/home/tester");
        let xdg_data = Some(Path::new("/home/tester/.local/share"));

        assert_eq!(
            resolve_dbus_uri_to_path("file:///home/tester/Descargas/mi%20archivo.pdf", home, xdg_data),
            Some(PathBuf::from("/home/tester/Descargas/mi archivo.pdf"))
        );
        assert_eq!(
            resolve_dbus_uri_to_path("file:///home/tester/Proyectos/", home, xdg_data),
            Some(PathBuf::from("/home/tester/Proyectos"))
        );
        assert_eq!(
            resolve_dbus_uri_to_path("trash:///", home, xdg_data),
            Some(PathBuf::from("/home/tester/.local/share/Trash/files"))
        );
        assert_eq!(
            resolve_dbus_uri_to_path("~/Documentos/notas.md", home, xdg_data),
            Some(PathBuf::from("/home/tester/Documentos/notas.md"))
        );
        assert_eq!(
            resolve_dbus_uri_to_path("/tmp/directo.txt", home, xdg_data),
            Some(PathBuf::from("/tmp/directo.txt"))
        );
        assert_eq!(
            resolve_dbus_uri_to_path("   ", home, xdg_data),
            None
        );
    }

    #[test]
    fn plan_show_items_groups_siblings_and_handles_directories_and_root() {
        let home = Path::new("/home/tester");
        let uris = vec![
            "file:///home/tester/Descargas/a%201.pdf".to_string(),
            "file:///home/tester/Descargas/b.png".to_string(),
            "file:///home/tester/Descargas/a%201.pdf".to_string(),
            "file:///home/tester/Proyectos/malus-de/".to_string(),
            "file:///".to_string(),
        ];

        let plan = plan_show_items(&uris, home, None);
        assert_eq!(
            plan,
            vec![
                (
                    PathBuf::from("/home/tester/Descargas"),
                    vec!["a 1.pdf".to_string(), "b.png".to_string()],
                ),
                (
                    PathBuf::from("/home/tester/Proyectos"),
                    vec!["malus-de".to_string()],
                ),
                (PathBuf::from("/"), Vec::new()),
            ]
        );
    }

    #[test]
    fn plan_show_folders_falls_back_to_parent_for_existing_files_and_deduplicates() {
        let tmp = std::env::temp_dir().join(format!(
            "malus_branches_fm1_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let sample_file = tmp.join("ejemplo.txt");
        let _ = std::fs::write(&sample_file, "ok");

        let home = Path::new("/home/tester");
        let uris = vec![
            format!("file://{}", tmp.display()),
            format!("file://{}", sample_file.display()),
            format!("file://{}/", tmp.display()),
        ];

        let folders = plan_show_folders(&uris, home, None);
        assert_eq!(folders, vec![tmp.clone()]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn plan_show_item_properties_deduplicates_and_preserves_order() {
        let home = Path::new("/home/tester");
        let uris = vec![
            "file:///home/tester/a.txt".to_string(),
            "file:///home/tester/b.txt".to_string(),
            "/home/tester/a.txt".to_string(),
        ];
        assert_eq!(
            plan_show_item_properties(&uris, home, None),
            vec![
                PathBuf::from("/home/tester/a.txt"),
                PathBuf::from("/home/tester/b.txt"),
            ]
        );
    }
}
