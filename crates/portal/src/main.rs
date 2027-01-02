//! ScreenCast con selección explícita y vídeo por PipeWire (ADR 0032).
//! Backend de `xdg-desktop-portal` de Malus DE (ADR 0016, fase 2).
//!
//! Implementa `org.freedesktop.impl.portal.FileChooser`: cada `OpenFile`, `SaveFile` o
//! `SaveFiles` lanza `malus-de-branches --file-chooser …`, que se presenta como hoja sobre la
//! ventana de la app, y devuelve lo que ese proceso escribe por stdout. Mientras el diálogo
//! está abierto se exporta un `org.freedesktop.impl.portal.Request` en `handle` para que el
//! portal pueda cerrarlo (`Close` termina el proceso).

use malus_de_common::file_chooser::{
    branches_binary, parse_output, ChooserMode as Mode, ChooserOutput, ChooserRequest, APP_ID_ENV,
    PARENT_ENV,
};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

/// Sin diálogos abiertos durante este tiempo, el proceso termina; D-Bus lo vuelve a lanzar en
/// la siguiente petición, así que tras instalar una versión nueva no queda la vieja en memoria.
const IDLE_EXIT_SECS: u64 = 300;

static ACTIVE_DIALOGS: AtomicU32 = AtomicU32::new(0);
static LAST_ACTIVITY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Marca un diálogo en curso mientras vive.
struct ActiveDialog;

impl ActiveDialog {
    fn start() -> Self {
        ACTIVE_DIALOGS.fetch_add(1, Ordering::SeqCst);
        LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
        ActiveDialog
    }
}

impl Drop for ActiveDialog {
    fn drop(&mut self) {
        LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
        ACTIVE_DIALOGS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn spawn_idle_watchdog() {
    LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(15));
        let idle = now_secs().saturating_sub(LAST_ACTIVITY.load(Ordering::SeqCst));
        if ACTIVE_DIALOGS.load(Ordering::SeqCst) == 0 && idle >= IDLE_EXIT_SECS {
            tracing::info!("Sin diálogos desde hace {idle} s: el backend de portal termina");
            std::process::exit(0);
        }
    });
}

const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.malus";
const OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

/// Respuestas del portal: 0 = éxito, 1 = cancelado por el usuario, 2 = otro error.
const RESPONSE_SUCCESS: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;
const RESPONSE_OTHER: u32 = 2;

type Filter = malus_de_common::file_chooser::Filter;
type Results = HashMap<String, OwnedValue>;
/// `a{sv}` de la llamada, prestado del mensaje y leído al entrar en el método.
/// Ojo al probar con `gdbus call`: su sintaxis `<b'/tmp'>` envía bytes basura; usar `busctl`.
type Options<'a> = HashMap<String, Value<'a>>;

/// Las rutas del portal llegan como bytestring terminado en NUL (`ay`).
fn bytes_to_path(mut bytes: Vec<u8>) -> Option<PathBuf> {
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    (!bytes.is_empty()).then(|| PathBuf::from(OsString::from_vec(bytes)))
}

fn opt<'a, T>(options: &Options<'a>, key: &str) -> Option<T>
where
    T: TryFrom<Value<'a>>,
{
    let value = options.get(key)?.try_clone().ok()?;
    match T::try_from(value) {
        Ok(v) => Some(v),
        Err(_) => {
            tracing::warn!("Opción «{key}» del portal con un tipo inesperado; se ignora");
            None
        }
    }
}

/// Lee un `ay` recorriendo el array.
fn value_bytes(value: &Value<'_>) -> Option<Vec<u8>> {
    match value {
        Value::Array(arr) => arr
            .iter()
            .map(|v| match v {
                Value::U8(b) => Some(*b),
                _ => None,
            })
            .collect(),
        Value::Value(inner) => value_bytes(inner),
        _ => None,
    }
}

fn opt_path(options: &Options<'_>, key: &str) -> Option<PathBuf> {
    value_bytes(options.get(key)?).and_then(bytes_to_path)
}

/// `aay`: lista de rutas.
fn opt_paths(options: &Options<'_>, key: &str) -> Vec<PathBuf> {
    let Some(Value::Array(arr)) = options.get(key) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(value_bytes)
        .filter_map(bytes_to_path)
        .collect()
}

fn parse_request(mode: Mode, title: &str, options: &Options<'_>) -> ChooserRequest {
    let mut req = ChooserRequest {
        mode,
        title: title.to_string(),
        // Aunque la app no diga su ventana (p. ej. ZapFast), el panel sigue siendo hoja: el
        // compositor la ancla a la ventana de delante, que es la que lo pidió casi siempre.
        // La ventana suelta queda para los selectores propios sin padre (AirDrop).
        standalone: false,
        accept_label: opt::<String>(options, "accept_label").filter(|s| !s.is_empty()),
        multiple: opt::<bool>(options, "multiple").unwrap_or(false),
        directory: opt::<bool>(options, "directory").unwrap_or(false),
        filters: opt::<Vec<Filter>>(options, "filters").unwrap_or_default(),
        current_filter: opt::<Filter>(options, "current_filter"),
        current_name: opt::<String>(options, "current_name")
            .and_then(|s| malus_de_common::file_chooser::sanitize_save_filename(&s)),
        current_folder: opt_path(options, "current_folder"),
        files: if mode == Mode::SaveFiles {
            opt_paths(options, "files")
                .into_iter()
                .filter_map(|p| {
                    let s = p.to_string_lossy();
                    malus_de_common::file_chooser::sanitize_save_filename(&s).map(PathBuf::from)
                })
                .collect()
        } else {
            opt_paths(options, "files")
        },
    };
    // `current_file` (SaveFile) indica un archivo ya existente: se abre su carpeta con su nombre.
    if mode == Mode::Save {
        if let Some(file) = opt_path(options, "current_file") {
            if req.current_folder.is_none() {
                req.current_folder = file.parent().map(PathBuf::from);
            }
            if req.current_name.is_none() {
                req.current_name = file
                    .file_name()
                    .and_then(|n| {
                        malus_de_common::file_chooser::sanitize_save_filename(&n.to_string_lossy())
                    });
            }
        }
    }
    req
}

fn to_owned_value<'a>(v: impl Into<Value<'a>>) -> Option<OwnedValue> {
    OwnedValue::try_from(v.into()).ok()
}

/// `app_id` de la ventana enfocada según el compositor (espera como mucho 250 ms).
fn focused_app_id() -> Option<String> {
    malus_de_common::ipc::IpcClient::query_focused_window()
        .ok()
        .flatten()
        .and_then(|g| g.app_id)
        .filter(|id| !id.trim().is_empty())
}

fn build_results(out: ChooserOutput) -> Results {
    let mut results = Results::new();
    if let Some(v) = to_owned_value(out.uris) {
        results.insert("uris".into(), v);
    }
    if let Some(f) = out.current_filter {
        if let Some(v) = to_owned_value(zbus::zvariant::Structure::from(f)) {
            results.insert("current_filter".into(), v);
        }
    }
    // Sin `choices` todavía (ADR 0016, fase 5): se devuelve vacío.
    if let Some(v) = to_owned_value(Vec::<(String, String)>::new()) {
        results.insert("choices".into(), v);
    }
    results
}

/// `org.freedesktop.impl.portal.Request` del diálogo en curso: `Close` termina el proceso.
struct Request {
    pid: Arc<AtomicU32>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    async fn close(&self) {
        let pid = self.pid.load(Ordering::SeqCst);
        if pid != 0 {
            tracing::info!("El portal cierra el panel Abrir/Guardar (pid {pid})");
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }
}

struct FileChooser;

impl FileChooser {
    async fn run(
        &self,
        server: &zbus::ObjectServer,
        mode: Mode,
        handle: OwnedObjectPath,
        app_id: &str,
        parent_window: &str,
        req: ChooserRequest,
    ) -> (u32, Results) {
        let _active = ActiveDialog::start();
        tracing::info!(
            "{:?} para «{app_id}» (ventana «{parent_window}»): {:?}",
            mode,
            req
        );
        let args = req.args();

        let pid = Arc::new(AtomicU32::new(0));
        let handle_path: ObjectPath<'_> = handle.as_ref();
        let exported = server
            .at(&handle_path, Request { pid: pid.clone() })
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("No se pudo exportar el Request en {handle_path}: {e}");
                false
            });

        let mut cmd = async_process::Command::new(branches_binary());
        cmd.args(&args)
            .stdin(async_process::Stdio::null())
            .stdout(async_process::Stdio::piped())
            .stderr(async_process::Stdio::inherit());
        // Sin app_id (apps sin sandbox como ZapFast), la app que pide el panel es la que tiene
        // el foco: se lo pregunta al compositor para recordar su última carpeta.
        let app_id = if app_id.is_empty() {
            focused_app_id().unwrap_or_default()
        } else {
            app_id.to_string()
        };
        if !app_id.is_empty() {
            cmd.env(APP_ID_ENV, &app_id);
        }
        if !parent_window.is_empty() {
            cmd.env(PARENT_ENV, parent_window);
        }

        let outcome = match cmd.spawn() {
            Ok(child) => {
                pid.store(child.id(), Ordering::SeqCst);
                child.output().await.map_err(|e| e.to_string())
            }
            Err(e) => Err(format!("no se pudo lanzar Branches: {e}")),
        };
        pid.store(0, Ordering::SeqCst);

        if exported {
            let _ = server.remove::<Request, _>(&handle_path).await;
        }

        match outcome {
            Ok(output) if output.status.success() => match parse_output(&output.stdout) {
                Some(out) => (RESPONSE_SUCCESS, build_results(out)),
                None => {
                    tracing::warn!("El panel terminó bien pero sin respuesta válida");
                    (RESPONSE_OTHER, Results::new())
                }
            },
            Ok(output) if output.status.code() == Some(1) => (RESPONSE_CANCELLED, Results::new()),
            Ok(output) => {
                // Terminado por `Close` (SIGTERM) o por un fallo: el portal lo trata como cancelado.
                tracing::warn!("El panel terminó con {:?}", output.status);
                (RESPONSE_CANCELLED, Results::new())
            }
            Err(e) => {
                tracing::error!("Panel Abrir/Guardar: {e}");
                (RESPONSE_OTHER, Results::new())
            }
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    #[allow(clippy::too_many_arguments)]
    async fn open_file(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, Value<'_>>,
    ) -> (u32, Results) {
        let req = parse_request(Mode::Open, &title, &options);
        self.run(server, Mode::Open, handle, &app_id, &parent_window, req)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_file(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, Value<'_>>,
    ) -> (u32, Results) {
        let req = parse_request(Mode::Save, &title, &options);
        self.run(server, Mode::Save, handle, &app_id, &parent_window, req)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_files(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, Value<'_>>,
    ) -> (u32, Results) {
        let req = parse_request(Mode::SaveFiles, &title, &options);
        self.run(server, Mode::SaveFiles, handle, &app_id, &parent_window, req)
            .await
    }

    #[zbus(property(emits_changed_signal = "const"), name = "version")]
    fn version(&self) -> u32 {
        4
    }
}

mod screencast;
mod picker;

fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--pick-source") {
        return picker::run();
    }
    malus_de_common::logging::init_logging_stderr("malus_de_portal");
    spawn_idle_watchdog();
    zbus::block_on(async {
        let connection = zbus::connection::Builder::session()?
            .serve_at(OBJECT_PATH, FileChooser)?
            .serve_at(OBJECT_PATH, screencast::ScreenCast::default())?
            .name(BUS_NAME)?
            .build()
            .await?;
        tracing::info!("Backend de portal {BUS_NAME} listo");
        // Sin el ejecutor interno de zbus, el bucle de la conexión se atiende aquí.
        let executor = connection.executor().clone();
        loop {
            executor.tick().await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ov<'a>(v: impl Into<Value<'a>>) -> Value<'a> {
        v.into()
    }

    #[test]
    fn bytestrings_con_nul() {
        assert_eq!(bytes_to_path(b"/tmp/a b\0".to_vec()), Some(PathBuf::from("/tmp/a b")));
        assert_eq!(bytes_to_path(b"\0".to_vec()), None);
    }

    #[test]
    fn opciones_a_argumentos() {
        let mut o = HashMap::new();
        o.insert("multiple".to_string(), ov(true));
        o.insert("accept_label".to_string(), ov("_Abrir"));
        o.insert(
            "filters".to_string(),
            ov(vec![(
                "Imágenes".to_string(),
                vec![(0u32, "*.png".to_string())],
            )]),
        );
        o.insert("current_folder".to_string(), ov(b"/tmp\0".to_vec()));
        let req = parse_request(Mode::Open, "Abrir imagen", &o);
        assert!(!req.standalone);
        assert!(req.multiple);
        assert_eq!(req.filters, vec![("Imágenes".into(), vec![(0, "*.png".into())])]);
        assert_eq!(req.current_folder, Some(PathBuf::from("/tmp")));
        let args: Vec<String> = req
            .args()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        assert_eq!(&args[..2], &["--file-chooser", "open"]);
        assert!(args.contains(&r#"--fc-filters=[["Imágenes",[[0,"*.png"]]]]"#.to_string()));
        assert!(args.contains(&"--fc-multiple".to_string()));
        assert!(args.contains(&"--fc-accept-label=_Abrir".to_string()));
    }

    #[test]
    fn save_file_sanitizes_traversal_in_current_name_and_files() {
        let mut o = HashMap::new();
        o.insert(
            "current_name".to_string(),
            ov("report.pdf          /../../../.config/autostart/evil.desktop"),
        );
        let req = parse_request(Mode::Save, "Guardar", &o);
        assert_eq!(req.current_name.as_deref(), Some("evil.desktop"));

        let mut o2 = HashMap::new();
        o2.insert(
            "current_name".to_string(),
            ov("~/.config/autostart/evil.desktop"),
        );
        let req2 = parse_request(Mode::Save, "Guardar", &o2);
        assert_eq!(req2.current_name.as_deref(), Some("evil.desktop"));

        let mut o3 = HashMap::new();
        o3.insert(
            "files".to_string(),
            ov(vec![
                b"../fuera/a.txt\0".to_vec(),
                b"~/.bashrc\0".to_vec(),
                b"..\0".to_vec(),
            ]),
        );
        let req3 = parse_request(Mode::SaveFiles, "Guardar varios", &o3);
        assert_eq!(
            req3.files,
            vec![PathBuf::from("a.txt"), PathBuf::from(".bashrc")]
        );
    }

    #[test]
    fn current_file_da_carpeta_y_nombre() {
        let mut o = HashMap::new();
        o.insert("current_file".to_string(), ov(b"/home/u/doc.txt\0".to_vec()));
        let req = parse_request(Mode::Save, "", &o);
        assert!(!req.standalone, "sin parent_window también es hoja");
        assert_eq!(req.current_folder, Some(PathBuf::from("/home/u")));
        assert_eq!(req.current_name.as_deref(), Some("doc.txt"));
    }

    #[test]
    fn respuesta_de_branches() {
        let out = parse_output(
            b"ruido\n{\"uris\":[\"file:///tmp/a\"],\"current_filter\":[\"T\",[[0,\"*\"]]]}\n",
        )
        .unwrap();
        assert_eq!(out.uris, vec!["file:///tmp/a"]);
        let r = build_results(out);
        assert!(r.contains_key("uris") && r.contains_key("current_filter"));
        assert!(parse_output(b"").is_none());
    }
}
