//! Qué aplicaciones usan ahora la cámara o el micrófono, y silenciar a las que no tienen permiso
//! (Ajustes > Privacidad y seguridad). Lo que cada una usó se apunta para esa pantalla.
//!
//! Sin sondeos: el micrófono avisa por `pactl subscribe` y la cámara, por inotify al abrirse o
//! cerrarse un `/dev/video*`. Aquí no se abre ninguno de los dos.

use malus_de_common::apps::{application_for_window, DesktopAppEntry};
use malus_de_common::config::PrivacyConfig;
use malus_de_common::privacy::{app_key, now as unix_now, Sensor, Usage, OWN_NAME};
use serde_json::Value;
use std::collections::HashSet;
use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tracing::{debug, warn};

/// Una aplicación y lo que está usando.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInUse {
    pub name: String,
    pub icon: String,
    pub microphone: bool,
    pub camera: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kick {
    Microphone,
    /// Alguien empieza a grabar: si no tiene permiso, no se espera para silenciarlo.
    NewStream,
    Camera,
    /// Han cambiado los permisos.
    Config,
}

/// Al buscar cámaras, las apps las abren un instante: solo cuenta la que sigue abierta.
const CAMERA_SETTLE: Duration = Duration::from_millis(600);
const MICROPHONE_SETTLE: Duration = Duration::from_millis(200);
/// Lo que tarda PipeWire en enlazar una cámara recién abierta con quien la pidió.
const PIPEWIRE_LINK: Duration = Duration::from_millis(1500);
/// Intervalo de comprobación de enlaces PipeWire únicamente mientras la cámara del teléfono
/// sin `v4l2loopback` está emitiendo (0 sondeos en reposo).
const PHONE_CAMERA_POLL: Duration = Duration::from_secs(2);

static SOUND_ACTIVITY_TX: OnceLock<async_channel::Sender<()>> = OnceLock::new();

/// Registra un canal ligero que recibe un aviso cuando PipeWire/PulseAudio notifica cambios en
/// flujos de salida (`sink-input`) o dispositivos (`sink`), reutilizando el `pactl subscribe` ya
/// activo para privacidad (sin hilos ni procesos adicionales).
pub fn subscribe_sound_activity() -> async_channel::Receiver<()> {
    let (tx, rx) = async_channel::bounded(4);
    let _ = SOUND_ACTIVITY_TX.set(tx);
    rx
}

fn is_sound_activity_event(line: &str) -> bool {
    line.contains(" on sink-input ") || line.contains(" on sink ")
}

/// Dónde están las cámaras. En compilaciones de desarrollo se puede cambiar para las pruebas.
fn device_dir() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("MALUS_TEST_VIDEO_DIR") {
        return dir.into();
    }
    PathBuf::from("/dev")
}

/// Avisa por `tx` de la lista completa cada vez que cambia. Vive lo que la barra.
pub fn watch(tx: async_channel::Sender<Vec<AppInUse>>) {
    let (kick, kicks) = mpsc::channel();
    let (mic_kick, config_kick) = (kick.clone(), kick.clone());
    let spawned = [
        thread("privacy-mic", move || watch_microphone(&mic_kick)),
        thread("privacy-config", move || watch_config(&config_kick)),
        thread("privacy-cam", move || watch_cameras(&device_dir(), &kick)),
        thread("privacy", move || collect(&kicks, &tx)),
    ];
    for err in spawned.into_iter().filter_map(Result::err) {
        warn!("Los indicadores de privacidad no pueden arrancar: {err}");
    }
}

fn thread(name: &str, f: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(f).map(drop)
}

/// Junta los avisos seguidos y vuelve a mirar solo lo que ha cambiado.
fn collect(kicks: &mpsc::Receiver<Kick>, tx: &async_channel::Sender<Vec<AppInUse>>) {
    let (mut mic, mut cam) = (Vec::new(), Vec::new());
    let mut last = Vec::new();
    let mut rules = Rules::load();
    let mut link_checked = false;
    let (mut mic_due, mut cam_due): (Option<Instant>, Option<Instant>) = (None, None);
    loop {
        let kick = match [mic_due, cam_due].into_iter().flatten().min() {
            Some(due) => match kicks.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(kick) => Some(kick),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            },
            None => match kicks.recv() {
                Ok(kick) => Some(kick),
                Err(_) => return,
            },
        };
        let now = Instant::now();
        match kick {
            Some(Kick::Microphone) => {
                mic_due.get_or_insert(now + MICROPHONE_SETTLE);
            }
            Some(kick @ (Kick::NewStream | Kick::Config)) => {
                if kick == Kick::Config {
                    rules.config = PrivacyConfig::load();
                }
                mic_due = Some(now);
            }
            Some(Kick::Camera) => {
                cam_due.get_or_insert(now + CAMERA_SETTLE);
                link_checked = false;
            }
            None => {}
        }
        if mic_due.is_some_and(|due| due <= now) {
            mic_due = None;
            mic = rules.enforce(audio_streams());
        }
        if cam_due.is_some_and(|due| due <= now) {
            let (apps, unlinked, phone_active) = camera_apps(&device_dir());
            cam = apps;
            rules.note(cam.iter().map(|app| (app, Sensor::Camera)));
            // Una vez más, por si aún no estaba enlazada; mientras la cámara del teléfono
            // emita por PipeWire sin `/dev/video*`, vigila qué app se enlaza a ella.
            cam_due = if unlinked && !link_checked {
                Some(now + PIPEWIRE_LINK)
            } else if phone_active {
                Some(now + PHONE_CAMERA_POLL)
            } else {
                None
            };
            link_checked = unlinked;
        }
        let apps = merge(&mic, &cam);
        if apps != last {
            debug!("Cámara y micrófono en uso: {apps:?}");
            if tx.send_blocking(apps.clone()).is_err() {
                return;
            }
            last = apps;
        }
    }
}

/// Una fila por aplicación, aunque use las dos cosas o tenga varios flujos.
fn merge(mic: &[App], cam: &[App]) -> Vec<AppInUse> {
    let mut out: Vec<AppInUse> = Vec::new();
    for (app, is_camera) in cam.iter().map(|a| (a, true)).chain(mic.iter().map(|a| (a, false))) {
        let at = out.iter().position(|o| o.name.eq_ignore_ascii_case(&app.name)).unwrap_or_else(|| {
            out.push(AppInUse {
                name: app.name.clone(),
                icon: app.icon.clone(),
                microphone: false,
                camera: false,
            });
            out.len() - 1
        });
        out[at].camera |= is_camera;
        out[at].microphone |= !is_camera;
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

// ---------------------------------------------------------------- Aplicaciones

#[derive(Debug, Clone, PartialEq, Eq)]
struct App {
    name: String,
    icon: String,
    /// Con la que se guarda su permiso ([`app_key`]).
    key: String,
}

/// La primera aplicación instalada que responda a una de las `candidates`; si no hay, `fallback`.
fn resolve_app(candidates: &[String], fallback: &str) -> App {
    let mut seen = HashSet::new();
    candidates
        .iter()
        .filter(|c| !c.is_empty() && seen.insert(c.to_lowercase()))
        .find_map(|c| application_for_window(c))
        .map(|DesktopAppEntry { name, icon, desktop_file, .. }| {
            let key = app_key(Some(&desktop_file), &name);
            App { name, icon, key }
        })
        .unwrap_or_else(|| App { name: fallback.to_string(), icon: String::new(), key: app_key(None, fallback) })
}

/// Nombres con los que buscar la aplicación de un proceso, del más fiable al menos.
/// Si el proceso es un auxiliar sin `.desktop` (p. ej. `ffmpeg` lanzado por `malus-de-camera`),
/// se añaden también los candidatos de su proceso padre.
fn process_candidates(pid: u32) -> Vec<String> {
    let mut out = direct_process_candidates(pid);
    let mut cur = pid;
    for _ in 0..2 {
        let Some(ppid) = parent_pid(cur) else { break };
        if ppid <= 1 || ppid == cur {
            break;
        }
        out.extend(direct_process_candidates(ppid));
        cur = ppid;
    }
    out
}

fn direct_process_candidates(pid: u32) -> Vec<String> {
    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    let mut out = Vec::new();
    if let Ok(info) = std::fs::read_to_string(proc_dir.join("root/.flatpak-info")) {
        out.extend(info.lines().find_map(|l| l.strip_prefix("name=")).map(str::to_string));
    }
    if let Ok(exe) = std::fs::read_link(proc_dir.join("exe")) {
        out.extend(executable_candidates(&exe));
    }
    out
}

fn parse_ppid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("PPid:"))
        .and_then(|v| v.trim().parse().ok())
}

fn parent_pid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    parse_ppid(&status)
}

/// `/opt/google/chrome/chrome` → `chrome`, `google-chrome`: el lanzador no siempre se llama como el
/// programa, pero sí como su carpeta.
fn executable_candidates(exe: &Path) -> Vec<String> {
    let parts: Vec<&str> = exe
        .iter()
        .filter_map(|p| p.to_str())
        .filter(|p| !matches!(*p, "/" | "usr" | "bin" | "sbin" | "lib" | "lib64" | "libexec" | "opt" | "local" | "app"))
        .map(|p| p.trim_end_matches(" (deleted)"))
        .collect();
    let mut out: Vec<String> = parts.last().map(|p| p.to_string()).into_iter().collect();
    if let [.., folder, _] = parts[..] {
        out.push(folder.to_string());
    }
    if let [.., vendor, folder, _] = parts[..] {
        out.push(format!("{vendor}-{folder}"));
    }
    out
}

fn process_name(pid: u32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim().to_string()
}

// ---------------------------------------------------------------- Permisos

/// Una app grabando sonido.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stream {
    index: u64,
    app: App,
    /// El micrófono, o lo que suena en el equipo.
    sensor: Sensor,
    paused: bool,
    muted: bool,
}

struct Rules {
    config: PrivacyConfig,
    usage: Usage,
}

impl Rules {
    fn load() -> Self {
        Self { config: PrivacyConfig::load(), usage: Usage::load() }
    }

    fn allows(&self, stream: &Stream) -> bool {
        let access = match stream.sensor {
            Sensor::SystemAudio => &self.config.system_audio,
            _ => &self.config.microphone,
        };
        stream.app.name == OWN_NAME || access.allows(&stream.app.key, self.config.lockdown_mode)
    }

    /// Los flujos que hay que silenciar o volver a oír. Los que silenció otro no se tocan.
    fn changes(&self, streams: &[Stream]) -> Vec<(u64, bool)> {
        let ours = |s: &Stream| self.usage.0.get(&s.app.key).is_some_and(|u| u.muted);
        streams
            .iter()
            .filter_map(|s| match self.allows(s) {
                false => (!s.muted).then_some((s.index, true)),
                true => (s.muted && ours(s)).then_some((s.index, false)),
            })
            .collect()
    }

    /// Hace cumplir los permisos y devuelve quién usa el micrófono de verdad.
    fn enforce(&mut self, streams: Vec<Stream>) -> Vec<App> {
        let changes = self.changes(&streams);
        self.note(streams.iter().filter(|s| !s.paused).map(|s| (&s.app, s.sensor)));
        let mut marks = Vec::new();
        for (index, mute) in changes {
            let (index_arg, mute_arg) = (index.to_string(), if mute { "1" } else { "0" });
            let done = run(malus_de_common::audio::pactl_command().args(["set-source-output-mute", &index_arg, mute_arg]));
            // Puede haber terminado ya.
            if done.is_none() {
                continue;
            }
            if let Some(stream) = streams.iter().find(|s| s.index == index) {
                debug!("{}: grabación {}", stream.app.name, if mute { "silenciada" } else { "permitida" });
                marks.push((stream.app.clone(), stream.sensor));
            }
        }
        if !marks.is_empty() {
            for (app, sensor) in &marks {
                let muted = streams.iter().any(|s| s.app.key == app.key && !self.allows(s));
                self.entry(app, *sensor).muted = muted;
            }
            self.save();
        }
        let using = |s: &Stream| s.sensor == Sensor::Microphone && !s.paused && self.allows(s);
        streams.iter().filter(|s| using(s)).map(|s| s.app.clone()).collect()
    }

    fn entry(&mut self, app: &App, sensor: Sensor) -> &mut malus_de_common::privacy::AppUse {
        let entry = self.usage.0.entry(app.key.clone()).or_default();
        entry.name.clone_from(&app.name);
        entry.icon.clone_from(&app.icon);
        if entry.last(sensor) == 0 {
            entry.used(sensor, unix_now());
        }
        entry
    }

    /// Apunta que lo están usando (o que lo han intentado).
    fn note<'a>(&mut self, using: impl Iterator<Item = (&'a App, Sensor)>) {
        let now = unix_now();
        let mut noted = false;
        for (app, sensor) in using.filter(|(app, _)| app.name != OWN_NAME) {
            self.entry(app, sensor).used(sensor, now);
            noted = true;
        }
        if noted {
            self.save();
        }
    }

    fn save(&self) {
        if let Err(err) = self.usage.save() {
            warn!("No se puede apuntar el uso del micrófono y la cámara: {err}");
        }
    }
}

/// Avisa cuando se guarda `privacy.toml`, que se escribe aparte y se cambia por el anterior.
fn watch_config(kick: &mpsc::Sender<Kick>) {
    let path = PrivacyConfig::config_path();
    let (Some(dir), Some(file)) = (path.parent(), path.file_name()) else { return };
    let raw = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if raw < 0 {
        return;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let Ok(watched) = CString::new(dir.as_os_str().as_bytes()) else { return };
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_DELETE;
    if unsafe { libc::inotify_add_watch(fd.as_raw_fd(), watched.as_ptr(), mask) } < 0 {
        warn!("No se puede vigilar {}: {}", dir.display(), std::io::Error::last_os_error());
        return;
    }
    let mut buf = [0u8; 4096];
    while let Some(n) = read_events(&fd, &mut buf) {
        if inotify_events(&buf[..n]).iter().any(|(_, name)| *name == file.as_bytes())
            && kick.send(Kick::Config).is_err()
        {
            return;
        }
    }
}

/// Espera avisos de inotify y dice cuántos bytes ocupan. `None` si ya no va a haber más.
fn read_events(fd: &OwnedFd, buf: &mut [u8]) -> Option<usize> {
    loop {
        let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return usize::try_from(n).ok().filter(|n| *n > 0);
    }
}

// ---------------------------------------------------------------- Micrófono

fn stream_event(line: &str) -> Option<Kick> {
    line.contains(" on source-output ")
        .then(|| if line.contains("'new'") { Kick::NewStream } else { Kick::Microphone })
}

/// Sigue los avisos del servidor de sonido y se vuelve a conectar si se reinicia.
fn watch_microphone(kick: &mpsc::Sender<Kick>) {
    let mut wait = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        let mut cmd = malus_de_common::audio::pactl_command();
        cmd.arg("subscribe").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Este hilo vive lo que la barra: si ella termina, `pactl` también.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        match cmd.spawn() {
            Ok(mut child) => {
                if kick.send(Kick::Microphone).is_err() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                if let Some(out) = child.stdout.take() {
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        if is_sound_activity_event(&line) {
                            if let Some(tx) = SOUND_ACTIVITY_TX.get() {
                                let _ = tx.try_send(());
                            }
                        }
                        if stream_event(&line).is_some_and(|event| kick.send(event).is_err()) {
                            break;
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                // Sin servidor de sonido nadie graba.
                if kick.send(Kick::Microphone).is_err() {
                    return;
                }
            }
            Err(err) => {
                warn!("Sin `pactl` no se puede saber quién usa el micrófono: {err}");
                return;
            }
        }
        if started.elapsed() > Duration::from_secs(30) {
            wait = Duration::from_secs(1);
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}

fn run(cmd: &mut Command) -> Option<Vec<u8>> {
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn audio_streams() -> Vec<Stream> {
    let pactl = malus_de_common::audio::pactl_command;
    let Some(outputs) = run(pactl().args(["-f", "json", "list", "source-outputs"])) else {
        return Vec::new();
    };
    let outputs: Vec<Value> = serde_json::from_slice(&outputs).unwrap_or_default();
    if outputs.is_empty() {
        return Vec::new();
    }
    let sources = run(pactl().args(["list", "sources", "short"])).unwrap_or_default();
    let monitors = monitor_sources(&String::from_utf8_lossy(&sources));
    outputs
        .iter()
        .filter_map(|output| {
            Some(Stream {
                index: output["index"].as_u64()?,
                sensor: recorded(output, &monitors)?,
                app: stream_app(output),
                paused: output["corked"].as_bool().unwrap_or(false),
                muted: output["mute"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// Fuentes que son lo que suena por una salida, no un micrófono.
fn monitor_sources(short_list: &str) -> HashSet<u64> {
    short_list
        .lines()
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let index = cols.next()?.parse().ok()?;
            cols.next()?.ends_with(".monitor").then_some(index)
        })
        .collect()
}

fn prop<'a>(props: &'a Value, key: &str) -> &'a str {
    props.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Qué graba un flujo; `None` si no es de una app.
fn recorded(output: &Value, monitors: &HashSet<u64>) -> Option<Sensor> {
    let props = &output["properties"];
    let node = prop(props, "node.name");
    let source = output["source"].as_u64()?;
    let of_the_system = // Filtros (cancelación de eco, EasyEffects): cuenta la app que los usa.
        prop(props, "node.virtual") == "true"
        || node.starts_with("loopback")
        || node.starts_with("easyeffects_")
        // Medidores de nivel de los mezcladores: no guardan nada.
        || prop(props, "media.name") == "Peak detect";
    if of_the_system {
        return None;
    }
    let plays = monitors.contains(&source) || prop(props, "stream.capture.sink") == "true";
    Some(if plays { Sensor::SystemAudio } else { Sensor::Microphone })
}

fn stream_app(output: &Value) -> App {
    let props = &output["properties"];
    let binary = prop(props, "application.process.binary");
    let name = [prop(props, "application.name"), binary, prop(props, "node.name")]
        .into_iter()
        .find(|n| !malus_de_common::audio::is_null_placeholder(n))
        .unwrap_or("?");
    // Chromium se presenta como «Brave input».
    let name = name.strip_suffix(" input").unwrap_or(name);

    let mut candidates = vec![
        prop(props, "pipewire.access.portal.app_id").to_string(),
        prop(props, "application.id").to_string(),
    ];
    // En un Flatpak, el número de proceso es el de su propio espacio: puede ser el de otro.
    if let Ok(pid) = prop(props, "application.process.id").parse::<u32>() {
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
        if !binary.is_empty() && exe.file_name().is_some_and(|f| f == binary) {
            candidates.extend(process_candidates(pid));
        }
    }
    candidates.extend([binary.to_string(), name.to_string()]);
    resolve_app(&candidates, name)
}

// ---------------------------------------------------------------- Cámara

fn is_video_device(name: &[u8]) -> bool {
    name.strip_prefix(b"video").is_some_and(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit))
}

/// Avisa cada vez que se abre o se cierra una cámara, también de las que se conecten después.
fn watch_cameras(dir: &Path, kick: &mpsc::Sender<Kick>) {
    let raw = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if raw < 0 {
        warn!("Sin inotify no se puede saber quién usa la cámara: {}", std::io::Error::last_os_error());
        return;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let add = |path: &Path, mask: u32| {
        CString::new(path.as_os_str().as_bytes())
            .is_ok_and(|p| unsafe { libc::inotify_add_watch(fd.as_raw_fd(), p.as_ptr(), mask) } >= 0)
    };
    // Vigilar dos veces lo mismo no lo duplica. El permiso llega después que el dispositivo, y con
    // él un IN_ATTRIB.
    let add_device = |name: &std::ffi::OsStr| {
        add(&dir.join(name), libc::IN_OPEN | libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE)
    };
    let hotplug = libc::IN_CREATE | libc::IN_DELETE | libc::IN_ATTRIB;
    if !add(dir, hotplug) {
        warn!("No se puede vigilar {}: {}", dir.display(), std::io::Error::last_os_error());
        return;
    }
    if let Some(marker_dir) = malus_de_common::phone::phone_camera_marker_dir() {
        let _ = std::fs::create_dir_all(&marker_dir);
        let _ = add(
            &marker_dir,
            libc::IN_CREATE | libc::IN_DELETE | libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM,
        );
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if is_video_device(entry.file_name().as_bytes()) {
            add_device(&entry.file_name());
        }
    }
    if kick.send(Kick::Camera).is_err() {
        return;
    }

    let marker_name = malus_de_common::phone::PHONE_CAMERA_MARKER_FILE.as_bytes();
    let mut buf = [0u8; 4096];
    while let Some(n) = read_events(&fd, &mut buf) {
        let mut relevant = false;
        for (mask, name) in inotify_events(&buf[..n]) {
            if name.is_empty() {
                relevant |= mask & libc::IN_IGNORED == 0;
            } else if name == marker_name {
                relevant = true;
            } else if is_video_device(name) {
                if mask & libc::IN_DELETE == 0 {
                    add_device(std::ffi::OsStr::from_bytes(name));
                }
                relevant = true;
            }
        }
        if relevant && kick.send(Kick::Camera).is_err() {
            return;
        }
    }
}

/// `(máscara, nombre)` de cada aviso; el nombre viene vacío si el aviso es del propio dispositivo.
fn inotify_events(mut buf: &[u8]) -> Vec<(u32, &[u8])> {
    const HEADER: usize = std::mem::size_of::<libc::inotify_event>();
    let word = |b: &[u8], at: usize| u32::from_ne_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let mut out = Vec::new();
    while buf.len() >= HEADER {
        let (mask, len) = (word(buf, 4), word(buf, 12) as usize);
        let Some(name) = buf.get(HEADER..HEADER + len) else { break };
        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        out.push((mask, &name[..end]));
        buf = &buf[HEADER + len..];
    }
    out
}

/// Procesos del usuario con una cámara abierta.
fn camera_holders(dir: &Path) -> Vec<u32> {
    let uid = unsafe { libc::getuid() };
    let own = std::process::id();
    let holds_camera = |pid: &u32| {
        std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten().any(|fd| {
            std::fs::read_link(fd.path()).is_ok_and(|target| {
                target.parent() == Some(dir)
                    && target.file_name().is_some_and(|n| is_video_device(n.as_bytes()))
            })
        })
    };
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.uid() == uid))
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|pid| *pid != own)
        .filter(holds_camera)
        .collect()
}

/// Comprueba si el marcador efímero de cámara del teléfono en modo PipeWire existe y su proceso
/// sigue vivo.
fn phone_camera_marker_active(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        return false;
    };
    pid > 0 && Path::new(&format!("/proc/{pid}")).exists()
}

fn is_camera_source_node(source: &Value) -> bool {
    prop(source, "media.class") == "Video/Source"
        && (matches!(prop(source, "device.api"), "v4l2" | "libcamera")
            || prop(source, "malus.camera") == "phone"
            || matches!(
                prop(source, "node.description"),
                "Cámara del teléfono" | "Malus Phone Camera"
            ))
}

/// Las aplicaciones que usan una cámara, si PipeWire tiene una abierta sin nadie enlazado aún,
/// y si la cámara del teléfono en modo PipeWire (sin `v4l2loopback`) está activa.
fn camera_apps(dir: &Path) -> (Vec<App>, bool, bool) {
    let phone_active = malus_de_common::phone::phone_camera_marker_path()
        .is_some_and(|p| phone_camera_marker_active(&p));
    // Sin ninguna conectada ni cámara del teléfono activa, no hace falta recorrer los procesos.
    let any = std::fs::read_dir(dir)
        .is_ok_and(|entries| entries.flatten().any(|e| is_video_device(e.file_name().as_bytes())));
    if !any && !phone_active {
        return (Vec::new(), false, false);
    }
    let (mut apps, mut unlinked, mut checked_pipewire) = (Vec::new(), false, false);
    if any {
        for pid in camera_holders(dir) {
            let name = process_name(pid);
            match name.as_str() {
                // WirePlumber solo las enumera, y scrcpy es quien da la imagen de la del teléfono.
                "wireplumber" | "scrcpy" => {}
                "pipewire" => {
                    checked_pipewire = true;
                    let dump = run(&mut Command::new("pw-dump")).unwrap_or_default();
                    let dump: Vec<Value> = serde_json::from_slice(&dump).unwrap_or_default();
                    let clients = pipewire_camera_clients(&dump);
                    unlinked = clients.is_empty();
                    apps.extend(clients);
                }
                _ => apps.push(resolve_app(&process_candidates(pid), &name)),
            }
        }
    }
    if phone_active {
        if !checked_pipewire {
            let dump = run(&mut Command::new("pw-dump")).unwrap_or_default();
            let dump: Vec<Value> = serde_json::from_slice(&dump).unwrap_or_default();
            apps.extend(pipewire_camera_clients(&dump));
        }
        // Aunque ninguna app local esté enlazada todavía, la cámara del teléfono está transmitiendo.
        if apps.is_empty() {
            apps.push(App {
                name: "Cámara del teléfono".to_string(),
                icon: "camera-web-symbolic".to_string(),
                key: app_key(None, "Cámara del teléfono"),
            });
        }
    }
    (apps, unlinked, phone_active)
}

/// Quién recibe la imagen de una cámara a través de PipeWire, según `pw-dump`.
fn pipewire_camera_clients(dump: &[Value]) -> Vec<App> {
    let of_type = |kind: &'static str| {
        dump.iter().filter(move |o| o["type"].as_str().is_some_and(|t| t.rsplit(':').next() == Some(kind)))
    };
    let props = |o: &'_ Value| o["info"]["props"].clone();
    let by_id = |kind: &'static str, id: u64| of_type(kind).find(|o| o["id"].as_u64() == Some(id)).map(props);
    of_type("Link")
        .filter_map(|link| {
            let source = by_id("Node", link["info"]["output-node-id"].as_u64()?)?;
            if !is_camera_source_node(&source) {
                return None;
            }
            let node = by_id("Node", link["info"]["input-node-id"].as_u64()?)?;
            let client = node["client.id"].as_u64().and_then(|id| by_id("Client", id)).unwrap_or_default();
            let first = |key: &str| Some([prop(&client, key), prop(&node, key)].into_iter().find(|v| !v.is_empty())?.to_string());
            let name = first("application.name").or_else(|| first("node.name"))?;
            let mut candidates: Vec<String> =
                ["pipewire.access.portal.app_id", "application.id"].iter().filter_map(|k| first(k)).collect();
            // Este número lo pone el núcleo, así que vale también para un Flatpak.
            if let Some(pid) = client["pipewire.sec.pid"].as_u64() {
                candidates.extend(process_candidates(pid as u32));
            }
            candidates.extend(first("application.process.binary"));
            candidates.push(name.clone());
            Some(resolve_app(&candidates, &name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn output(source: u64, props: Value) -> Value {
        json!({ "index": 1, "source": source, "corked": false, "properties": props })
    }

    #[test]
    fn streams_are_told_apart_by_what_they_record() {
        let monitors = monitor_sources(
            "68\tsalida.monitor\tPipeWire\tfloat32le 2ch 48000Hz\tRUNNING\n75\tmicro\tPipeWire\tfloat32le 1ch 48000Hz\tRUNNING\n",
        );
        assert_eq!(monitors, HashSet::from([68]));
        let records = |o: Value| recorded(&o, &monitors);

        assert_eq!(records(output(75, json!({ "application.name": "parec" }))), Some(Sensor::Microphone));
        // Lo que suena por los altavoces no es el micrófono.
        assert_eq!(records(output(68, json!({ "application.name": "OBS" }))), Some(Sensor::SystemAudio));
        assert_eq!(records(output(75, json!({ "stream.capture.sink": "true" }))), Some(Sensor::SystemAudio));
        assert_eq!(records(output(75, json!({ "node.name": "echo-cancel-capture", "node.virtual": "true" }))), None);
        assert_eq!(records(output(75, json!({ "node.name": "easyeffects_source" }))), None);
        assert_eq!(records(output(75, json!({ "media.name": "Peak detect" }))), None);
    }

    #[test]
    fn only_what_malus_muted_is_heard_again() {
        let app = |name: &str| App { name: name.into(), icon: String::new(), key: app_key(None, name) };
        let stream = |index, name: &str, sensor, muted| Stream { index, app: app(name), sensor, paused: false, muted };
        let mut rules = Rules { config: PrivacyConfig::default(), usage: Usage::default() };
        rules.config.microphone.set("zoom", false);
        let zoom = |muted| stream(1, "Zoom", Sensor::Microphone, muted);
        assert_eq!(rules.changes(&[zoom(false), stream(2, "OBS", Sensor::Microphone, false)]), [(1, true)]);
        // Ya lo está; y su permiso para el micrófono no dice nada del sonido del equipo.
        assert_eq!(rules.changes(&[zoom(true), stream(3, "Zoom", Sensor::SystemAudio, false)]), []);

        rules.config.microphone.set("zoom", true);
        assert_eq!(rules.changes(&[zoom(true)]), [], "la silenció otro");
        rules.usage.0.entry("zoom".into()).or_default().muted = true;
        assert_eq!(rules.changes(&[zoom(true)]), [(1, false)]);

        rules.config.lockdown_mode = true;
        let own = stream(4, OWN_NAME, Sensor::Microphone, false);
        assert_eq!(rules.changes(&[zoom(false), stream(2, "OBS", Sensor::Microphone, false), own]), [(2, true)]);
    }

    #[test]
    fn stream_events_are_told_apart() {
        assert_eq!(stream_event("Event 'new' on source-output #83"), Some(Kick::NewStream));
        assert_eq!(stream_event("Event 'change' on source-output #83"), Some(Kick::Microphone));
        assert_eq!(stream_event("Event 'change' on source #75"), None);
        assert_eq!(stream_event("Event 'new' on sink-input #12"), None);
        assert_eq!(stream_event("Event 'new' on client #80"), None);
    }

    #[test]
    fn unknown_apps_keep_the_name_they_give() {
        let app = stream_app(&output(1, json!({ "application.name": "Inventada input", "application.process.binary": "inventada" })));
        assert_eq!(app, App { name: "Inventada".into(), icon: String::new(), key: "inventada".into() });
        // Un número de proceso que no es suyo no le pone el nombre de otra.
        let app = stream_app(&output(1, json!({
            "application.name": "Inventada",
            "application.process.binary": "inventada",
            "application.process.id": std::process::id().to_string(),
        })));
        assert_eq!(app.name, "Inventada");
    }

    #[test]
    fn executables_give_launcher_names() {
        let names = |p: &str| executable_candidates(Path::new(p));
        assert_eq!(names("/usr/bin/zoom"), ["zoom"]);
        assert_eq!(names("/opt/google/chrome/chrome"), ["chrome", "chrome", "google-chrome"]);
        assert_eq!(names("/opt/brave.com/brave-origin/brave"), ["brave", "brave-origin", "brave.com-brave-origin"]);
        assert_eq!(names("/app/bin/obs"), ["obs"]);
    }

    #[test]
    fn one_row_per_app() {
        let app = |n: &str| App { name: n.into(), icon: "x".into(), key: n.to_lowercase() };
        let rows = merge(&[app("Zoom"), app("zoom"), app("Audacity")], &[app("Zoom")]);
        let brief: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.microphone, r.camera)).collect();
        assert_eq!(brief, [("Audacity", true, false), ("Zoom", true, true)]);
    }

    #[test]
    fn pipewire_cameras_name_the_app_and_not_a_shared_screen() {
        let node = |id: u64, props: Value| json!({ "id": id, "type": "PipeWire:Interface:Node", "info": { "props": props } });
        let link = |from: u64, to: u64| {
            json!({ "id": 90 + from, "type": "PipeWire:Interface:Link", "info": { "output-node-id": from, "input-node-id": to } })
        };
        let client = |id: u64, name: &str| {
            json!({ "id": id, "type": "PipeWire:Interface:Client", "info": { "props": { "application.name": name } } })
        };
        let dump = [
            node(1, json!({ "media.class": "Video/Source", "device.api": "v4l2" })),
            node(2, json!({ "media.class": "Video/Source", "node.name": "pantalla" })),
            node(3, json!({ "client.id": 10 })),
            node(4, json!({ "client.id": 11 })),
            client(10, "Videollamada inventada"),
            client(11, "Grabadora inventada"),
            link(1, 3),
            link(2, 4),
        ];
        let names: Vec<_> = pipewire_camera_clients(&dump).into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["Videollamada inventada"]);
        assert!(pipewire_camera_clients(&dump[..6]).is_empty());
    }

    /// Con un archivo que hace de cámara: aparece al conectarse, la abre un programa y la suelta.
    #[test]
    fn opening_and_closing_a_camera_is_noticed() {
        let dir = std::env::temp_dir().join(format!("malus-cam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let (tx, rx) = mpsc::channel();
        let watched = dir.clone();
        std::thread::spawn(move || watch_cameras(&watched, &tx));
        let next = || rx.recv_timeout(Duration::from_secs(5)).expect("sin aviso");
        let drain = || while rx.recv_timeout(Duration::from_millis(150)).is_ok() {};
        next();
        assert!(camera_apps(&dir).0.is_empty());

        let camera = dir.join("video0");
        std::fs::write(&camera, "").unwrap();
        std::fs::write(dir.join("videoteca"), "").unwrap();
        next();
        drain();

        let mut app = Command::new("sleep").arg("30").stdin(std::fs::File::open(&camera).unwrap()).spawn().unwrap();
        next();
        drain();
        assert_eq!(camera_holders(&dir), [app.id()]);
        assert_eq!(camera_apps(&dir).0.len(), 1);

        app.kill().unwrap();
        app.wait().unwrap();
        next();
        assert!(camera_apps(&dir).0.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pipewire_phone_camera_source_and_marker_are_recognized() {
        let dump = vec![
            json!({
                "id": 20,
                "type": "PipeWire:Interface:Node",
                "info": {
                    "props": {
                        "media.class": "Video/Source",
                        "malus.camera": "phone",
                        "node.description": "Cámara del teléfono"
                    }
                }
            }),
            json!({
                "id": 21,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "client.id": 30 } }
            }),
            json!({
                "id": 30,
                "type": "PipeWire:Interface:Client",
                "info": { "props": { "application.name": "Videollamada móvil" } }
            }),
            json!({
                "id": 40,
                "type": "PipeWire:Interface:Link",
                "info": { "output-node-id": 20, "input-node-id": 21 }
            }),
        ];
        let names: Vec<_> = pipewire_camera_clients(&dump).into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["Videollamada móvil"]);

        let marker = std::env::temp_dir().join(format!("malus-phone-cam-{}.active", std::process::id()));
        std::fs::write(&marker, format!("{}\n", std::process::id())).unwrap();
        assert!(phone_camera_marker_active(&marker));
        std::fs::write(&marker, "999999999\n").unwrap();
        assert!(!phone_camera_marker_active(&marker));
        let _ = std::fs::remove_file(&marker);

        assert!(is_sound_activity_event("Event 'new' on sink-input #42"));
        assert!(is_sound_activity_event("Event 'change' on sink #1"));
        assert!(!is_sound_activity_event("Event 'change' on source-output #7"));
        assert_eq!(parse_ppid("Name:\tffmpeg\nPPid:\t88006\n"), Some(88006));
        assert_eq!(parse_ppid("Name:\tsystemd\n"), None);
    }
}
