//! Elementos de inicio: lo que se abre solo al iniciar sesión (Ajustes > General > Elementos de
//! inicio y «Abrir al iniciar sesión» del Dock).
//!
//! Son entradas XDG autostart (`.desktop`) de tres sitios; con el mismo nombre manda la primera:
//!
//! 1. `~/.config/malus-de/autostart`: lo que añade Malus y las apps abiertas en su sesión.
//! 2. `~/.config/autostart`: la carpeta estándar, compartida con otros escritorios.
//! 3. `/etc/xdg/autostart`: las de los paquetes.
//!
//! Las que añade el usuario son **elementos de inicio**; el resto las ponen las propias apps y son
//! **actividad en segundo plano**, que se puede desactivar. Esa decisión se guarda aparte
//! (`autostart.toml`): no toca el archivo de la app ni a otros escritorios, y sigue ahí aunque la
//! app lo vuelva a escribir.

use crate::apps::{
    desktop_entry_trust, is_application_desktop_file, parse_desktop_file_any, read_desktop_launch_metadata,
    spawn_desktop_command, spawn_desktop_entry_path, spawn_terminal_desktop_command, split_desktop_exec_args,
    DesktopTrust,
};
use crate::session_restore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Empieza así el nombre de las entradas que añade el usuario, desde Ajustes o desde el Dock.
const LOGIN_ITEM_PREFIX: &str = "malus-";
/// Lo que se abre: la app, el programa o el documento elegido.
const TARGET_KEY: &str = "X-Malus-Target";
/// Tope de `X-GNOME-Autostart-Delay`.
const MAX_DELAY: u64 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    Executable,
    Document,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Nombre del `.desktop`: identifica la entrada.
    pub id: String,
    pub file: PathBuf,
    pub name: String,
    pub icon: String,
    /// Orden que se ejecuta, sin los códigos `%u`.
    pub exec: String,
    pub kind: Kind,
    /// La añadió el usuario; si no, la puso una app.
    pub login_item: bool,
    pub enabled: bool,
    target: Option<PathBuf>,
    delay: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    /// Un `.desktop` que no es de una app instalada.
    Untrusted,
    /// No es un archivo, o su nombre no cabe en una entrada.
    Unsupported,
    Io(io::ErrorKind),
}

/// Lo que el usuario ha activado o desactivado, por identificador.
#[derive(Default, Serialize, Deserialize)]
struct Choices {
    #[serde(default)]
    enabled: BTreeMap<String, bool>,
}

/// Las carpetas y archivos de los que sale todo.
pub struct Autostart {
    /// Donde se escriben los elementos nuevos.
    own: PathBuf,
    others: Vec<PathBuf>,
    choices: PathBuf,
    /// Segundos Unix de la última vez que se abrió cada entrada.
    runs: PathBuf,
}

impl Autostart {
    /// Las del usuario de la sesión.
    pub fn session() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let absolute = |key: &str| std::env::var_os(key).map(PathBuf::from).filter(|p| p.is_absolute());
        let config = absolute("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config/malus-de"));
        let data = absolute("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        let own = config.join("autostart");
        let mut others = vec![home.join(".config/autostart")];
        let system = std::env::var_os("XDG_CONFIG_DIRS").filter(|v| !v.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
        others.extend(std::env::split_paths(&system).filter(|p| p.is_absolute()).map(|p| p.join("autostart")));
        others.retain(|dir| *dir != own);
        Self { own, others, choices: config.join("autostart.toml"), runs: data.join("malus-de/autostart-runs.json") }
    }

    /// Con todo dentro de `root`, para las pruebas.
    #[doc(hidden)]
    pub fn in_folder(root: &Path) -> Self {
        Self {
            own: root.join("own"),
            others: vec![root.join("host"), root.join("system")],
            choices: root.join("autostart.toml"),
            runs: root.join("runs.json"),
        }
    }

    /// Todas las entradas que valen para Malus, por orden alfabético.
    pub fn entries(&self) -> Vec<Entry> {
        let choices = self.choices();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for dir in std::iter::once(&self.own).chain(&self.others) {
            let Ok(files) = fs::read_dir(dir) else { continue };
            for file in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")) {
                let Some(id) = file.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
                // Una entrada oculta también tapa a las de su mismo nombre.
                if !seen.insert(id.clone()) {
                    continue;
                }
                if let Some(mut entry) = read_entry(&file, id) {
                    if let Some(choice) = choices.enabled.get(&entry.id) {
                        entry.enabled = *choice;
                    }
                    entries.push(entry);
                }
            }
        }
        entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.id.clone()));
        entries
    }

    /// Añade `path` (la entrada `.desktop` de una app, un programa o un documento) a los elementos
    /// de inicio. Si ya estaba, no hace nada.
    pub fn add(&self, path: &Path) -> Result<(), AddError> {
        let io = |e: io::Error| AddError::Io(e.kind());
        // La ruta de una app se guarda tal cual: la real de un Flatpak cambia al actualizarlo.
        let path = if is_application_desktop_file(path) { path.to_path_buf() } else { fs::canonicalize(path).map_err(io)? };
        let target = path.to_str().filter(|p| !p.contains(char::is_control)).ok_or(AddError::Unsupported)?;
        let (name, icon, exec) = match kind_of(&path).ok_or(AddError::Unsupported)? {
            Kind::App => {
                if desktop_entry_trust(&path) != DesktopTrust::System {
                    return Err(AddError::Untrusted);
                }
                let app = parse_desktop_file_any(&path).ok_or(AddError::Unsupported)?;
                (app.name, app.icon, app.exec)
            }
            Kind::Executable => (file_name(&path), "application-x-executable".to_string(), quote(target)),
            Kind::Document => (file_name(&path), "text-x-generic".to_string(), format!("gio open {}", quote(target))),
        };
        let there = |e: &Entry| e.login_item && (e.target.as_deref() == Some(&path) || e.exec == exec);
        if self.entries().iter().any(there) {
            return Ok(());
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let slug: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '-' }).collect();
        let file = (1..)
            .map(|n| if n == 1 { format!("{LOGIN_ITEM_PREFIX}{slug}.desktop") } else { format!("{LOGIN_ITEM_PREFIX}{slug}-{n}.desktop") })
            .map(|id| self.own.join(id))
            .find(|file| !file.exists())
            .expect("siempre queda un nombre libre");
        let entry = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon={icon}\n{TARGET_KEY}={target}\n");
        write_atomic(&file, &entry).map_err(io)
    }

    /// Añade una orden a los elementos de inicio (las apps del Dock). `slug` la identifica.
    pub fn add_command(&self, slug: &str, name: &str, exec: &str, icon: &str) -> io::Result<()> {
        let line = |text: &str| text.replace(char::is_control, " ");
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={}\nIcon={}\n",
            line(name),
            line(exec),
            line(icon)
        );
        write_atomic(&self.own.join(format!("{LOGIN_ITEM_PREFIX}{slug}.desktop")), &entry)
    }

    /// Quita un elemento de inicio.
    pub fn remove(&self, entry: &Entry) -> io::Result<()> {
        fs::remove_file(&entry.file)?;
        let mut choices = self.choices();
        if choices.enabled.remove(&entry.id).is_some() {
            self.save_choices(&choices)?;
        }
        Ok(())
    }

    /// Permite o impide que una entrada se abra al iniciar sesión.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> io::Result<()> {
        let mut choices = self.choices();
        choices.enabled.insert(id.to_string(), enabled);
        self.save_choices(&choices)
    }

    /// Segundos Unix de la última vez que Malus abrió cada entrada al iniciar sesión.
    pub fn last_runs(&self) -> BTreeMap<String, u64> {
        fs::read_to_string(&self.runs).ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
    }

    /// Abre las entradas activas y devuelve cuántas. `already_open` son las órdenes de las ventanas
    /// que se acaban de restaurar: un elemento de inicio que ya está abierto no se abre otra vez.
    pub fn launch(&self, already_open: &HashSet<String>) -> usize {
        let mut entries = self.entries();
        entries.retain(|e| e.enabled && !(e.login_item && already_open.contains(&e.exec)));
        entries.sort_by_key(|e| e.delay);
        let start = Instant::now();
        let mut launched = 0;
        for entry in &entries {
            let wait = Duration::from_secs(entry.delay).saturating_sub(start.elapsed());
            std::thread::sleep(wait.max(Duration::from_millis(120)));
            match entry.open() {
                Ok(()) => {
                    launched += 1;
                    tracing::info!("🚀 [Autostart] Abierto «{}» ({})", entry.name, entry.id);
                    // Se anota al momento: puede haber entradas con espera detrás.
                    if let Err(e) = self.record_run(&entry.id) {
                        tracing::warn!("[Autostart] No se pudo anotar la ejecución de {}: {e}", entry.id);
                    }
                }
                Err(e) => tracing::warn!("⚠️ [Autostart] No se pudo abrir «{}» ({}): {e}", entry.name, entry.id),
            }
        }
        launched
    }

    fn record_run(&self, id: &str) -> io::Result<()> {
        let mut runs = self.last_runs();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        runs.insert(id.to_string(), now);
        write_atomic(&self.runs, &serde_json::to_string(&runs)?)
    }

    fn choices(&self) -> Choices {
        fs::read_to_string(&self.choices).ok().and_then(|raw| toml::from_str(&raw).ok()).unwrap_or_default()
    }

    fn save_choices(&self, choices: &Choices) -> io::Result<()> {
        write_atomic(&self.choices, &toml::to_string(choices).map_err(io::Error::other)?)
    }
}

impl Entry {
    fn open(&self) -> Result<(), String> {
        let Some(target) = &self.target else {
            let (terminal, dir) = read_desktop_launch_metadata(&self.file);
            return if terminal {
                spawn_terminal_desktop_command(&self.exec, dir.as_deref())
            } else {
                spawn_desktop_command(&self.exec, dir.as_deref())
            };
        };
        let mut command = match kind_of(target).ok_or("ya no existe")? {
            // Pudo cambiar desde que se eligió.
            Kind::App if desktop_entry_trust(target) != DesktopTrust::System => return Err("no es de una app instalada".into()),
            Kind::App => return spawn_desktop_entry_path(target),
            Kind::Executable => Command::new(target),
            Kind::Document => {
                let mut open = Command::new("gio");
                open.arg("open").arg(target);
                open
            }
        };
        crate::config::apply_isolated_environment(&mut command);
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    /// Su programa está en marcha ahora.
    pub fn is_running(&self, processes: &[Vec<String>]) -> bool {
        let words = split_desktop_exec_args(&self.exec);
        let mut words = words.iter().skip_while(|w| *w == "env" || (w.contains('=') && !w.contains('/')));
        let Some(program) = words.next().map(|w| base_name(w)) else { return false };
        match program {
            // Lo que identifica a la app es su nombre, no quien la lanza.
            "flatpak" => {
                let Some(app) = words.find(|w| w.contains('.') && !w.starts_with('-')) else { return false };
                processes.iter().any(|args| args.iter().any(|arg| arg == app))
            }
            "sh" | "bash" | "python3" | "gio" | "xdg-open" => false,
            _ => processes.iter().any(|args| args.first().is_some_and(|arg| base_name(arg) == program)),
        }
    }
}

/// Los argumentos de cada proceso del usuario, para [`Entry::is_running`].
pub fn user_processes() -> Vec<Vec<String>> {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::geteuid() };
    let Ok(dirs) = fs::read_dir("/proc") else { return Vec::new() };
    dirs.flatten()
        .filter(|d| d.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .filter(|d| d.metadata().is_ok_and(|m| m.uid() == uid))
        .filter_map(|d| fs::read(d.path().join("cmdline")).ok())
        .map(|raw| raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
        .collect()
}

/// Al empezar la sesión: vuelve a abrir las ventanas de la anterior y después lo que toca al inicio.
pub fn start_session(wayland_display: Option<&str>) {
    session_restore::ensure_display_env_for_restore(wayland_display);
    let mut open = HashSet::new();
    if let Some(state) = session_restore::take_session_state() {
        for window in &state.windows {
            open.extend(window.command.clone());
            open.extend(window.desktop_file.as_ref().and_then(|f| parse_desktop_file_any(Path::new(f))).map(|app| app.exec));
        }
        let restored = session_restore::restore_saved_session_windows(state, wayland_display);
        tracing::info!("✅ [SessionRestore] {restored} app(s) de la sesión anterior");
    }
    let launched = Autostart::session().launch(&open);
    tracing::info!("✅ [Autostart] {launched} elemento(s) de inicio abiertos");
}

/// Lee una entrada; `None` si no es para Malus o su programa no está.
fn read_entry(file: &Path, id: String) -> Option<Entry> {
    let raw = fs::read_to_string(file).ok()?;
    let keys = desktop_keys(&raw);
    let is = |key: &str, value: &str| keys.get(key).is_some_and(|v| v.eq_ignore_ascii_case(value));
    let login_item = id.starts_with(LOGIN_ITEM_PREFIX);
    if is("Hidden", "true") || (!login_item && !meant_for_malus(&keys)) {
        return None;
    }
    let entry = parse_desktop_file_any(file)?;
    let target = keys.get(TARGET_KEY).filter(|_| login_item).map(PathBuf::from);
    // El nombre y el icono de una app, de su entrada de ahora: sigue el idioma y las actualizaciones.
    let app = target.as_deref().filter(|t| kind_of(t) == Some(Kind::App)).and_then(parse_desktop_file_any);
    let kind = match &target {
        Some(target) => kind_of(target).unwrap_or(if target.extension().is_some_and(|e| e == "desktop") { Kind::App } else { Kind::Document }),
        None => Kind::App,
    };
    let (name, icon, exec) = match app {
        Some(app) => (app.name, app.icon, app.exec),
        None => (entry.name, entry.icon, entry.exec),
    };
    // Un paquete desinstalado puede dejar atrás la entrada que puso la app.
    if exec.is_empty() || (!login_item && !split_desktop_exec_args(&exec).first().is_some_and(|p| program_exists(p))) {
        return None;
    }
    Some(Entry {
        id,
        file: file.to_path_buf(),
        name,
        icon,
        exec,
        kind,
        login_item,
        enabled: !is("X-GNOME-Autostart-enabled", "false"),
        target,
        delay: keys.get("X-GNOME-Autostart-Delay").and_then(|d| d.parse().ok()).unwrap_or(0).min(MAX_DELAY),
    })
}

/// Claves sin traducir de `[Desktop Entry]`.
fn desktop_keys(raw: &str) -> BTreeMap<&str, &str> {
    let mut keys = BTreeMap::new();
    let lines = raw.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1);
    for line in lines.take_while(|l| !l.starts_with('[')).filter(|l| !l.starts_with('#')) {
        if let Some((key, value)) = line.split_once('=') {
            // Sin recortar el final: una ruta puede acabar en espacio.
            keys.entry(key.trim()).or_insert(value.trim_start());
        }
    }
    keys
}

/// Las condiciones de la especificación XDG autostart.
///
/// Malus se presenta como `Malus:GNOME`, pero lo que es solo para GNOME (su llavero, su indexador)
/// son piezas de su sesión, y la de Malus ya arranca las que usa. Lo que GNOME excluye tampoco se
/// abre: son miniaplicaciones que repiten lo que ya hace el escritorio.
fn meant_for_malus(keys: &BTreeMap<&str, &str>) -> bool {
    let lists = |key: &str, names: &[&str]| keys.get(key).map(|v| v.split(';').any(|d| names.contains(&d.trim())));
    lists("OnlyShowIn", &["Malus"]) != Some(false)
        && lists("NotShowIn", &["Malus", "GNOME"]) != Some(true)
        && keys.get("X-GNOME-HiddenUnderSystemd") != Some(&"true")
        && keys.get("TryExec").is_none_or(|program| program_exists(program.trim()))
        && keys.get("AutostartCondition").is_none_or(|condition| condition_met(condition))
}

/// `if-exists` y `unless-exists`; las demás dependen de otros escritorios.
fn condition_met(condition: &str) -> bool {
    let config = || std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_default();
    match condition.trim().split_once(' ') {
        Some(("if-exists", path)) => config().join(path.trim()).exists(),
        Some(("unless-exists", path)) => !config().join(path.trim()).exists(),
        _ => false,
    }
}

fn program_exists(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// `None` si no existe o es una carpeta.
fn kind_of(path: &Path) -> Option<Kind> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
    if path.extension().is_some_and(|e| e == "desktop") {
        return Some(Kind::App);
    }
    // En un disco FAT todo lleva permiso de ejecución: se mira también el contenido.
    let mut magic = [0; 4];
    let read = fs::File::open(path).and_then(|mut f| f.read(&mut magic)).unwrap_or(0);
    let program = magic[..read].starts_with(b"\x7fELF") || magic[..read].starts_with(b"#!");
    Some(if meta.permissions().mode() & 0o111 != 0 && program { Kind::Executable } else { Kind::Document })
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn base_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// Un argumento de `Exec=` entre comillas.
fn quote(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        if matches!(c, '"' | '\\' | '`' | '$') {
            out.push('\\');
        }
        out.push(c);
        if c == '%' {
            out.push('%');
        }
    }
    out.push('"');
    out
}

fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf, Autostart);

    impl Temp {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("malus-autostart-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            for dir in ["own", "host", "system"] {
                fs::create_dir_all(root.join(dir)).unwrap();
            }
            let autostart = Autostart::in_folder(&root);
            Self(root, autostart)
        }

        fn entry(&self, path: &str, name: &str, extra: &str) {
            let raw = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n{extra}\n");
            fs::write(self.0.join(path), raw).unwrap();
        }

        fn program(&self, name: &str, script: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let path = self.0.join(name);
            fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        fn names(&self) -> Vec<String> {
            self.1.entries().into_iter().map(|e| e.name).collect()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_first_folder_wins_and_a_hidden_entry_covers_the_rest() {
        let t = Temp::new("order");
        t.entry("system/a.desktop", "A del sistema", "");
        t.entry("host/a.desktop", "A del usuario", "");
        t.entry("system/b.desktop", "B", "");
        t.entry("own/b.desktop", "B", "Hidden=true");
        assert_eq!(t.names(), ["A del usuario"]);
    }

    #[test]
    fn only_what_is_meant_for_malus_is_listed() {
        let t = Temp::new("scope");
        t.entry("system/gnome.desktop", "Solo GNOME", "OnlyShowIn=GNOME;Unity;");
        t.entry("system/applet.desktop", "Todo menos GNOME", "NotShowIn=GNOME;");
        t.entry("system/gone.desktop", "Sin programa", "TryExec=/no/existe");
        t.entry("system/cond.desktop", "Condición ajena", "AutostartCondition=GSettings org.x y");
        t.entry("system/malus.desktop", "Con Malus", "OnlyShowIn=KDE;Malus;");
        t.entry("system/all.desktop", "Para todos", "");
        fs::write(t.0.join("system/left.desktop"), "[Desktop Entry]\nType=Application\nName=Resto\nExec=/no/existe\n").unwrap();
        assert_eq!(t.names(), ["Con Malus", "Para todos"]);
    }

    #[test]
    fn turning_off_an_app_leaves_its_file_alone() {
        let t = Temp::new("choices");
        t.entry("system/app.desktop", "App", "");
        t.entry("host/off.desktop", "Apagada", "X-GNOME-Autostart-enabled=false");
        let before = fs::read(t.0.join("system/app.desktop")).unwrap();
        let enabled = || t.1.entries().iter().map(|e| e.enabled).collect::<Vec<_>>();
        assert_eq!(enabled(), [false, true]);
        t.1.set_enabled("app.desktop", false).unwrap();
        t.1.set_enabled("off.desktop", true).unwrap();
        assert_eq!(enabled(), [true, false]);
        assert_eq!(fs::read(t.0.join("system/app.desktop")).unwrap(), before);
    }

    #[test]
    fn adds_programs_and_documents_once_and_removes_them() {
        let t = Temp::new("add");
        let program = t.program("mi programa $1 100%", "true");
        let document = t.0.join("notas.txt");
        fs::write(&document, "hola").unwrap();
        for path in [&program, &document, &program] {
            t.1.add(path).unwrap();
        }
        let entries = t.1.entries();
        assert_eq!(entries.iter().map(|e| (e.name.as_str(), e.kind)).collect::<Vec<_>>(), [
            ("mi programa $1 100%", Kind::Executable),
            ("notas.txt", Kind::Document),
        ]);
        assert!(entries.iter().all(|e| e.login_item && e.enabled));

        t.1.remove(&entries[0]).unwrap();
        assert_eq!(t.names(), ["notas.txt"]);
        // El programa sigue en su sitio: solo se quita la entrada.
        assert!(program.is_file());
    }

    #[test]
    fn a_loose_launcher_cannot_be_added() {
        let t = Temp::new("untrusted");
        t.entry("factura.desktop", "Factura", "");
        assert_eq!(t.1.add(&t.0.join("factura.desktop")), Err(AddError::Untrusted));
        assert_eq!(t.1.add(&t.0), Err(AddError::Unsupported));
        assert_eq!(t.1.add(&t.0.join("nada")), Err(AddError::Io(io::ErrorKind::NotFound)));
        assert!(t.names().is_empty());
    }

    #[test]
    fn an_app_cannot_mark_its_target_as_its_own() {
        let t = Temp::new("target");
        t.entry("system/app.desktop", "App", "X-Malus-Target=/etc/passwd");
        let entry = t.1.entries().remove(0);
        assert!(!entry.login_item && entry.target.is_none());
    }

    #[test]
    fn launches_what_is_on_and_not_already_open() {
        let t = Temp::new("launch");
        let program = |name: &str| t.program(name, &format!("touch '{}'", t.0.join(format!("{name}.ran")).display()));
        let raw = |path: &Path| format!("[Desktop Entry]\nType=Application\nName=x\nExec={}\n", path.display());
        t.1.add(&program("elegido")).unwrap();
        fs::write(t.0.join("system/on.desktop"), raw(&program("on"))).unwrap();
        fs::write(t.0.join("system/off.desktop"), raw(&program("off"))).unwrap();
        t.1.set_enabled("off.desktop", false).unwrap();
        let open = program("abierto");
        fs::write(t.0.join("own/malus-dock-x.desktop"), raw(&open)).unwrap();

        assert_eq!(t.1.launch(&HashSet::from([open.display().to_string()])), 2);
        let ran = |name: &str| t.0.join(format!("{name}.ran")).exists();
        for _ in 0..100 {
            if ran("elegido") && ran("on") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ran("elegido") && ran("on") && !ran("off") && !ran("abierto"));
        assert_eq!(t.1.last_runs().into_keys().collect::<Vec<_>>(), ["malus-elegido.desktop", "on.desktop"]);
    }

    #[test]
    fn finds_the_running_program_behind_its_command() {
        let entry = |exec: &str| Entry {
            id: String::new(),
            file: PathBuf::new(),
            name: String::new(),
            icon: String::new(),
            exec: exec.into(),
            kind: Kind::App,
            login_item: false,
            enabled: true,
            target: None,
            delay: 0,
        };
        let processes = [vec!["/usr/bin/nextcloud".to_string()], vec!["bwrap".into(), "org.x.App".into()], vec!["sh".into()]];
        assert!(entry("env A=1 nextcloud --background").is_running(&processes));
        assert!(entry("/usr/bin/flatpak run --branch=stable org.x.App").is_running(&processes));
        assert!(!entry("flatpak run org.x.Otra").is_running(&processes));
        assert!(!entry("sh -c algo").is_running(&processes));
    }
}
