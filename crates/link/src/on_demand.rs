//! Arranque a demanda (ADR 0027, fase 6).
//!
//! Al empezar la sesión, `--session-start` registra el servicio en el bus y solo sigue en marcha
//! si hay algo que atender: otro equipo propio o un teléfono enlazados. Si no, lo arranca D-Bus
//! (`--on-demand`) con la primera llamada, y se cierra solo tras un rato sin uso.
//!
//! El registro va en la carpeta de la sesión (`$XDG_RUNTIME_DIR/dbus-1/services`): no hay que
//! instalar nada, y apunta a este mismo ejecutable. Si el bus no lo admite, el programa se queda
//! en marcha toda la sesión, como antes.

use crate::graft_pairing::load_my_devices;
use crate::kdeconnect::load_paired_devices;
use malus_de_common::link::BUS_NAME;
use malus_de_common::phone::PhoneContinuityPrefs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};
use zbus::message::{Flags, Type};

/// Tiempo sin uso tras el que se cierra. Da para elegir con calma el archivo que se va a enviar.
const IDLE_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Cada cuánto se mira si ya no hace falta.
const CHECK_EVERY: Duration = Duration::from_secs(5);
/// Tiempo de margen, en segundos, para las pruebas.
const IDLE_ENV: &str = "MALUS_DE_LINK_IDLE_SECS";

/// Cómo se ha lanzado el programa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// Sin opciones: en marcha hasta que lo cierren.
    Resident,
    /// Lo ha arrancado D-Bus.
    OnDemand,
    SessionStart,
    SessionEnd,
}

impl Launch {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        args.into_iter()
            .find_map(|arg| match arg.as_str() {
                "--on-demand" => Some(Self::OnDemand),
                "--session-start" => Some(Self::SessionStart),
                "--session-end" => Some(Self::SessionEnd),
                _ => None,
            })
            .unwrap_or(Self::Resident)
    }
}

fn service_path(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("dbus-1/services").join(format!("{BUS_NAME}.service"))
}

/// Contenido del archivo de servicio. La ruta va entre comillas, por si lleva espacios.
fn service_file(exe: &Path) -> String {
    let mut quoted = String::new();
    for c in exe.to_string_lossy().chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    format!("[D-BUS Service]\nName={BUS_NAME}\nExec=\"{quoted}\" --on-demand\n")
}

fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute())
}

/// Hace que D-Bus sepa arrancar este ejecutable. `false` si no se ha podido.
pub fn register() -> bool {
    let try_register = || -> anyhow::Result<bool> {
        let dir = runtime_dir().ok_or_else(|| anyhow::anyhow!("sin XDG_RUNTIME_DIR"))?;
        let path = service_path(&dir);
        std::fs::create_dir_all(path.parent().expect("tiene carpeta"))?;
        std::fs::write(&path, service_file(&std::env::current_exe()?))?;
        let conn = malus_de_common::dbus::session_blocking()?;
        let bus = zbus::blocking::fdo::DBusProxy::new(&conn)?;
        bus.reload_config()?;
        Ok(bus.list_activatable_names()?.iter().any(|name| name.as_str() == BUS_NAME))
    };
    match try_register() {
        Ok(true) => true,
        Ok(false) => {
            warn!("El bus de sesión no admite arrancar PollenDrop a demanda; se queda en marcha");
            false
        }
        Err(err) => {
            warn!("No se pudo registrar PollenDrop en el bus de sesión ({err}); se queda en marcha");
            false
        }
    }
}

/// Deshace [`register`] al salir de Malus DE, para que otro escritorio no lo arranque.
pub fn unregister() {
    if let Some(dir) = runtime_dir() {
        if std::fs::remove_file(service_path(&dir)).is_ok() {
            let _ = malus_de_common::dbus::session_blocking()
                .and_then(|conn| zbus::blocking::fdo::DBusProxy::new(&conn)?.reload_config().map_err(Into::into));
        }
    }
}

/// Si hay equipos propios o un teléfono enlazados, que esperan encontrar este equipo.
pub fn wanted_at_startup(data_dir: &Path, phone: &PhoneContinuityPrefs) -> bool {
    !load_my_devices(data_dir).is_empty()
        || (phone.kdeconnect_enabled && !load_paired_devices(data_dir).is_empty())
}

/// Envíos en curso: duran lo que tarde el archivo, sin más llamadas por medio.
static SENDING: AtomicUsize = AtomicUsize::new(0);

/// Mientras existe, hay un envío en curso.
pub struct Sending(());

impl Sending {
    pub fn start() -> Self {
        SENDING.fetch_add(1, Ordering::SeqCst);
        Self(())
    }

    pub fn any() -> bool {
        SENDING.load(Ordering::SeqCst) > 0
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        SENDING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Cuándo se usó por última vez.
#[derive(Clone)]
struct LastUse(Arc<Mutex<Instant>>);

impl LastUse {
    fn now() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn touch(&self) {
        *self.0.lock().unwrap() = Instant::now();
    }

    fn get(&self) -> Instant {
        *self.0.lock().unwrap()
    }
}

/// Si una llamada cuenta como uso. Las que piden no arrancar el servicio tampoco lo mantienen
/// despierto: una app avisa a cada cambio de carpeta y el portapapeles, a cada copia.
fn counts_as_use(message: &zbus::Message) -> bool {
    message.message_type() == Type::MethodCall
        && !message.primary_header().flags().contains(Flags::NoAutoStart)
}

fn idle_limit() -> Duration {
    std::env::var(IDLE_ENV)
        .ok()
        .and_then(|secs| secs.parse().ok())
        .map_or(IDLE_LIMIT, Duration::from_secs)
}

/// Cierra el programa cuando lleva un rato sin uso y `needed` dice que no hace falta.
pub fn exit_when_idle(
    connection: zbus::Connection,
    needed: impl Fn() -> bool + Send + 'static,
    before_exit: impl FnOnce() + Send + 'static,
) {
    let last_use = LastUse::now();
    let calls = zbus::blocking::MessageIterator::from(zbus::blocking::Connection::from(connection.clone()));
    {
        let last_use = last_use.clone();
        std::thread::spawn(move || {
            for message in calls.flatten() {
                if counts_as_use(&message) {
                    last_use.touch();
                }
            }
        });
    }
    std::thread::spawn(move || {
        let limit = idle_limit();
        let bus = zbus::blocking::Connection::from(connection);
        loop {
            std::thread::sleep(CHECK_EVERY.min(limit));
            if needed() {
                last_use.touch();
                continue;
            }
            let seen = last_use.get();
            if seen.elapsed() < limit {
                continue;
            }
            // Se suelta el nombre antes de salir: lo que llegue después arranca otro proceso. Si
            // justo antes entró una llamada, se atiende y se sigue.
            let _ = bus.release_name(BUS_NAME);
            std::thread::sleep(Duration::from_millis(30));
            if last_use.get() != seen && bus.request_name(BUS_NAME).is_ok() {
                continue;
            }
            info!("PollenDrop lleva {} s sin uso y nada lo necesita: se cierra", limit.as_secs());
            before_exit();
            std::process::exit(0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("malus-link-demanda-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn launch_modes_come_from_the_arguments() {
        let parse = |args: &[&str]| Launch::from_args(args.iter().map(|a| a.to_string()));
        assert_eq!(parse(&["malus-de-link"]), Launch::Resident);
        assert_eq!(parse(&["malus-de-link", "--on-demand"]), Launch::OnDemand);
        assert_eq!(parse(&["malus-de-link", "--session-start"]), Launch::SessionStart);
        assert_eq!(parse(&["malus-de-link", "--session-end"]), Launch::SessionEnd);
    }

    #[test]
    fn the_service_file_survives_odd_paths() {
        assert_eq!(
            service_file(Path::new("/usr/local/bin/malus-de-link")),
            "[D-BUS Service]\nName=org.malus_de.Link\nExec=\"/usr/local/bin/malus-de-link\" --on-demand\n"
        );
        assert!(service_file(Path::new("/a b/$c\"d/link")).contains("Exec=\"/a b/\\$c\\\"d/link\" --on-demand"));
        assert_eq!(
            service_path(Path::new("/run/user/1")),
            Path::new("/run/user/1/dbus-1/services/org.malus_de.Link.service")
        );
    }

    #[test]
    fn it_only_starts_with_the_session_when_something_is_linked() {
        let phone = |on| PhoneContinuityPrefs { kdeconnect_enabled: on, ..PhoneContinuityPrefs::default() };
        let dir = data_dir("inicio");
        assert!(!wanted_at_startup(&dir, &phone(true)), "sin nada enlazado no hace falta");

        std::fs::write(
            dir.join("kdeconnect_devices.json"),
            r#"[{"device_id":"0123456789abcdef0123456789abcdef","name":"T","device_type":"phone","cert_fingerprint":"aa","added":0}]"#,
        )
        .unwrap();
        assert!(wanted_at_startup(&dir, &phone(true)));
        assert!(!wanted_at_startup(&dir, &phone(false)), "con KDE Connect apagado no hace falta");

        std::fs::write(
            dir.join("my_devices.json"),
            r#"[{"fingerprint":"aa","alias":"Otro","device_model":"","device_type":"","added":0}]"#,
        )
        .unwrap();
        assert!(wanted_at_startup(&dir, &phone(false)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn calls_that_do_not_start_it_do_not_keep_it_awake() {
        let call = |flags: Option<Flags>| {
            let builder = zbus::Message::method("/a", "GetAirDropMode").unwrap();
            match flags {
                Some(flag) => builder.with_flags(flag).unwrap(),
                None => builder,
            }
            .build(&())
            .unwrap()
        };
        assert!(counts_as_use(&call(None)));
        assert!(!counts_as_use(&call(Some(Flags::NoAutoStart))));
        assert!(!counts_as_use(&zbus::Message::signal("/a", "a.b", "C").unwrap().build(&()).unwrap()));
    }

    #[test]
    fn a_send_counts_until_it_ends() {
        let sending = Sending::start();
        assert!(Sending::any());
        drop(sending);
        assert!(!Sending::any());
    }
}
