//! Cliente GTK4 y `xdg_foreign` Wayland para el selector de archivos de Malus (ADR 0016).
//!
//! Los tipos serializables y argumentos CLI viven en [`malus_de_common::file_chooser`].

pub use gtk_client::choose;
pub use wayland_foreign::{drop_exported_handle, export_toplevel_handle, set_transient_for_exported};

/// `xdg_foreign` de GDK sobre Wayland, por FFI: las funciones están en libgtk-4, que ya se
/// enlaza, y así no hace falta el crate `gdk4-wayland`.
mod wayland_foreign {
    use gtk4::glib::object::ObjectType;
    use gtk4::prelude::*;
    use std::ffi::{c_char, c_int, c_void, CStr, CString};

    type ExportedFn = unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void);
    type DestroyFn = unsafe extern "C" fn(*mut c_void);

    #[link(name = "gtk-4")]
    extern "C" {
        fn gdk_wayland_toplevel_export_handle(
            toplevel: *mut c_void,
            callback: Option<ExportedFn>,
            user_data: *mut c_void,
            destroy: Option<DestroyFn>,
        ) -> c_int;
        fn gdk_wayland_toplevel_drop_exported_handle(toplevel: *mut c_void, handle: *const c_char);
        fn gdk_wayland_toplevel_set_transient_for_exported(
            toplevel: *mut c_void,
            parent_handle: *const c_char,
        ) -> c_int;
    }

    type Slot = Option<Box<dyn FnOnce(Option<String>)>>;

    unsafe extern "C" fn exported(_toplevel: *mut c_void, handle: *const c_char, data: *mut c_void) {
        let slot = &mut *(data as *mut Slot);
        if let Some(cb) = slot.take() {
            let handle = (!handle.is_null())
                .then(|| CStr::from_ptr(handle).to_string_lossy().into_owned());
            cb(handle);
        }
    }

    unsafe extern "C" fn destroy(data: *mut c_void) {
        drop(Box::from_raw(data as *mut Slot));
    }

    /// Superficie Wayland de la ventana, o `None` (sin realizar, X11…).
    fn wayland_toplevel(window: &gtk4::Window) -> Option<gtk4::gdk::Surface> {
        window
            .surface()
            .filter(|s| s.type_().name() == "GdkWaylandToplevel")
    }

    /// Exporta la ventana y llama a `done` con el handle (o `None` si no se puede).
    pub fn export_toplevel_handle<F: FnOnce(Option<String>) + 'static>(window: &gtk4::Window, done: F) {
        let Some(surface) = wayland_toplevel(window) else {
            done(None);
            return;
        };
        let data = Box::into_raw(Box::new(Some(Box::new(done) as Box<dyn FnOnce(Option<String>)>)));
        let ok = unsafe {
            gdk_wayland_toplevel_export_handle(
                surface.as_ptr() as *mut c_void,
                Some(exported),
                data as *mut c_void,
                Some(destroy),
            )
        };
        if ok == 0 {
            let mut slot = unsafe { Box::from_raw(data) };
            if let Some(cb) = slot.take() {
                cb(None);
            }
        }
    }

    pub fn drop_exported_handle(window: &gtk4::Window, handle: &str) {
        let (Some(surface), Ok(c)) = (wayland_toplevel(window), CString::new(handle)) else {
            return;
        };
        unsafe { gdk_wayland_toplevel_drop_exported_handle(surface.as_ptr() as *mut c_void, c.as_ptr()) };
    }

    /// Hace la ventana (ya realizada) hija de la de otro proceso. `parent` admite el formato
    /// del portal, `wayland:<handle>`. Devuelve `false` si no es Wayland o el handle no vale.
    pub fn set_transient_for_exported(window: &gtk4::Window, parent: &str) -> bool {
        let Some(handle) = parent.strip_prefix("wayland:").filter(|h| !h.is_empty()) else {
            return false;
        };
        let (Some(surface), Ok(c)) = (wayland_toplevel(window), CString::new(handle)) else {
            return false;
        };
        unsafe {
            gdk_wayland_toplevel_set_transient_for_exported(surface.as_ptr() as *mut c_void, c.as_ptr())
                != 0
        }
    }
}

mod gtk_client {
    use gtk4::gio;
    use gtk4::prelude::*;
    use malus_de_common::file_chooser::{
        branches_binary, parse_output, ChooserMode, ChooserRequest, APP_ID_ENV, PARENT_ENV,
    };
    use std::ffi::OsStr;
    use std::path::PathBuf;

    /// Abre el panel Abrir/Guardar de Malus y llama a `done` con las rutas elegidas (vacío si se
    /// cancela). Con `parent`, el compositor lo presenta como hoja sobre esa ventana; sin él, como
    /// ventana suelta. Si Branches falla al arrancar o no conoce el modo, usa `gtk4::FileDialog`.
    pub fn choose<F>(parent: Option<&gtk4::Window>, mut req: ChooserRequest, done: F)
    where
        F: FnOnce(Vec<PathBuf>) + 'static,
    {
        let Some(parent) = parent.cloned() else {
            req.standalone = true;
            spawn(None, None, req, done);
            return;
        };
        let window = parent.clone();
        super::export_toplevel_handle(&window, move |handle| {
            spawn(Some(parent), handle, req, done);
        });
    }

    fn spawn<F>(parent: Option<gtk4::Window>, handle: Option<String>, req: ChooserRequest, done: F)
    where
        F: FnOnce(Vec<PathBuf>) + 'static,
    {
        let mut argv = vec![branches_binary()];
        argv.extend(req.args());
        let argv_ref: Vec<&OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE);
        if let Some(h) = &handle {
            launcher.setenv(PARENT_ENV, format!("wayland:{h}"), true);
        }
        if let Some(app_id) = gio::Application::default().and_then(|a| a.application_id()) {
            launcher.setenv(APP_ID_ENV, app_id.as_str(), true);
        }
        let release = {
            let parent = parent.clone();
            move || {
                if let (Some(w), Some(h)) = (parent.as_ref(), handle.as_deref()) {
                    super::drop_exported_handle(w, h);
                }
            }
        };
        let proc = match launcher.spawn(&argv_ref) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("No se pudo abrir el panel de Branches ({e}); se usa GTK");
                release();
                fallback(parent, req, done);
                return;
            }
        };
        let proc_ref = proc.clone();
        proc.communicate_async(None, gio::Cancellable::NONE, move |res| {
            release();
            let stdout = match res {
                Ok((out, _)) => out.map(|b| b.to_vec()).unwrap_or_default(),
                Err(e) => {
                    tracing::warn!("Panel de Branches: {e}; se usa GTK");
                    fallback(parent, req, done);
                    return;
                }
            };
            let code = if proc_ref.has_exited() {
                proc_ref.exit_status()
            } else {
                -1
            };
            match code {
                0 => done(parse_output(&stdout).map(|o| o.paths()).unwrap_or_default()),
                1 => done(Vec::new()),
                _ => {
                    tracing::warn!("El panel de Branches terminó con {code}; se usa GTK");
                    fallback(parent, req, done);
                }
            }
        });
    }

    fn fallback<F>(parent: Option<gtk4::Window>, req: ChooserRequest, done: F)
    where
        F: FnOnce(Vec<PathBuf>) + 'static,
    {
        let dialog = gtk4::FileDialog::builder().title(&req.title).modal(true).build();
        if let Some(l) = &req.accept_label {
            dialog.set_accept_label(Some(l));
        }
        if let Some(n) = &req.current_name {
            dialog.set_initial_name(Some(n));
        }
        if let Some(f) = &req.current_folder {
            dialog.set_initial_folder(Some(&gio::File::for_path(f)));
        }
        if !req.filters.is_empty() {
            let store = gio::ListStore::new::<gtk4::FileFilter>();
            for (name, rules) in &req.filters {
                let ff = gtk4::FileFilter::new();
                ff.set_name(Some(name));
                for (kind, value) in rules {
                    if *kind == 1 {
                        ff.add_mime_type(value);
                    } else {
                        ff.add_pattern(value);
                    }
                }
                store.append(&ff);
            }
            dialog.set_filters(Some(&store));
        }
        let parent = parent.as_ref();
        let one = |res: Result<gio::File, gtk4::glib::Error>| -> Vec<PathBuf> {
            res.ok().and_then(|f| f.path()).into_iter().collect()
        };
        let many = |res: Result<gio::ListModel, gtk4::glib::Error>| -> Vec<PathBuf> {
            let Ok(list) = res else { return Vec::new() };
            (0..list.n_items())
                .filter_map(|i| list.item(i).and_downcast::<gio::File>())
                .filter_map(|f| f.path())
                .collect()
        };
        let none = gio::Cancellable::NONE;
        match req.mode {
            ChooserMode::Open if req.directory && req.multiple => {
                dialog.select_multiple_folders(parent, none, move |r| done(many(r)))
            }
            ChooserMode::Open if req.directory => {
                dialog.select_folder(parent, none, move |r| done(one(r)))
            }
            ChooserMode::Open if req.multiple => {
                dialog.open_multiple(parent, none, move |r| done(many(r)))
            }
            ChooserMode::Open => dialog.open(parent, none, move |r| done(one(r))),
            ChooserMode::Save => dialog.save(parent, none, move |r| done(one(r))),
            ChooserMode::SaveFiles => {
                let files = req.files.clone();
                dialog.select_folder(parent, none, move |r| {
                    let folder = one(r);
                    done(match folder.first() {
                        Some(dir) => files
                            .iter()
                            .filter_map(|f| f.file_name().map(|n| dir.join(n)))
                            .collect(),
                        None => Vec::new(),
                    })
                })
            }
        }
    }
}
