//! Los permisos de las apps Flatpak, las únicas que el sistema aísla: lo que pide cada una y lo que se
//! le ha quitado o dado en este equipo. Se leen y se escriben los mismos archivos que `flatpak override
//! --user`, así que no hace falta tenerlo en el PATH ni ser administrador. Vale al volver a abrir la app.

use glib::{KeyFile, KeyFileFlags};
use malus_de_common::config::write_file_atomic_if_changed;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CONTEXT: &str = "Context";
const SESSION_BUS: &str = "Session Bus Policy";
const SYSTEM_BUS: &str = "System Bus Policy";

/// Una página de Privacidad y seguridad que se decide con permisos de Flatpak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    FullDisk,
    Files,
    Photos,
    Music,
    Calendars,
    Contacts,
    Passwords,
    Automation,
    Bluetooth,
    Camera,
    Control,
    DevTools,
    Input,
    Network,
}

/// Un permiso: su grupo y su clave en el archivo, y el valor (o el nombre en el bus).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Token {
    group: &'static str,
    key: String,
    value: String,
}

impl Token {
    fn context(key: &str, value: &str) -> Self {
        Self { group: CONTEXT, key: key.into(), value: value.into() }
    }

    fn bus(group: &'static str, name: &str) -> Self {
        Self { group, key: name.into(), value: String::new() }
    }

    /// Carpeta a la que da acceso, tal como la llama Flatpak: `xdg-download`, `~/Juegos`.
    pub(crate) fn folder(&self) -> Option<&str> {
        (self.group == CONTEXT && self.key == "filesystems").then_some(self.value.as_str())
    }
}

/// Un archivo de permisos: `true` lo da y `false` lo quita.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Layer(BTreeMap<Token, bool>);

impl Layer {
    fn read(path: &Path) -> Self {
        let file = KeyFile::new();
        match file.load_from_file(path, KeyFileFlags::NONE) {
            Ok(()) => Self::parse(&file),
            Err(_) => Self::default(),
        }
    }

    fn parse(file: &KeyFile) -> Self {
        let mut layer = BTreeMap::new();
        for key in ["shared", "sockets", "devices", "features", "filesystems"] {
            for value in file.string_list(CONTEXT, key).into_iter().flatten() {
                let (value, on) = value.strip_prefix('!').map_or((value.as_str(), true), |v| (v, false));
                layer.insert(Token::context(key, without_mode(key, value)), on);
            }
        }
        for group in [SESSION_BUS, SYSTEM_BUS] {
            for name in file.keys(group).into_iter().flat_map(|keys| keys.iter().map(|k| k.to_string()).collect::<Vec<_>>()) {
                let policy = file.string(group, &name).unwrap_or_default();
                // «see» solo deja saber si está en marcha.
                layer.insert(Token::bus(group, &name), matches!(policy.as_str(), "talk" | "own"));
            }
        }
        Self(layer)
    }
}

/// `xdg-download:ro` da acceso a la misma carpeta que `xdg-download`.
fn without_mode<'a>(key: &str, value: &'a str) -> &'a str {
    if key != "filesystems" {
        return value;
    }
    [":ro", ":rw", ":create", ":reset"].iter().find_map(|mode| value.strip_suffix(mode)).unwrap_or(value)
}

fn is_or_inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Carpetas de documentos de una persona; las de ajustes y las del sistema no le dicen nada a nadie.
fn is_personal_folder(value: &str) -> bool {
    const FOLDERS: [&str; 6] = ["xdg-desktop", "xdg-documents", "xdg-download", "xdg-videos", "xdg-public-share", "xdg-templates"];
    value == "home"
        || value == "~"
        || FOLDERS.iter().any(|folder| is_or_inside(value, folder))
        || value.strip_prefix("~/").is_some_and(|rest| !rest.starts_with('.'))
        || ["/mnt", "/media", "/run/media"].iter().any(|folder| is_or_inside(value, folder))
}

impl Kind {
    fn matches(self, token: &Token) -> bool {
        let context = |key: &str, value: &str| token.group == CONTEXT && token.key == key && token.value == value;
        // `org.gnome.*` da acceso a todo lo que empieza así.
        let bus = |group: &str, name: &str| {
            let covers = |pattern: &str| match pattern.strip_suffix('*') {
                Some(prefix) => name.starts_with(prefix),
                None => name == pattern || pattern.strip_prefix(name).is_some_and(|rest| rest.starts_with('.') || rest.starts_with(char::is_numeric)),
            };
            token.group == group && covers(&token.key)
        };
        match self {
            Self::FullDisk => context("filesystems", "host"),
            Self::Files => token.folder().is_some_and(is_personal_folder),
            Self::Photos => token.folder().is_some_and(|f| is_or_inside(f, "xdg-pictures")),
            Self::Music => token.folder().is_some_and(|f| is_or_inside(f, "xdg-music")),
            Self::Calendars => bus(SESSION_BUS, "org.gnome.evolution.dataserver.Calendar"),
            Self::Contacts => bus(SESSION_BUS, "org.gnome.evolution.dataserver.AddressBook"),
            Self::Passwords => bus(SESSION_BUS, "org.freedesktop.secrets"),
            Self::Automation => context("sockets", "session-bus") || context("sockets", "system-bus"),
            Self::Bluetooth => context("features", "bluetooth") || bus(SYSTEM_BUS, "org.bluez"),
            Self::Camera => context("devices", "all"),
            Self::Control => bus(SESSION_BUS, "org.freedesktop.Flatpak"),
            Self::DevTools => context("features", "devel"),
            Self::Input => context("sockets", "x11") || context("devices", "input"),
            Self::Network => context("shared", "network"),
        }
    }

    /// Lo que se da a una app que no lo pide.
    fn default_token(self) -> Token {
        match self {
            Self::FullDisk => Token::context("filesystems", "host"),
            Self::Files => Token::context("filesystems", "xdg-documents"),
            Self::Photos => Token::context("filesystems", "xdg-pictures"),
            Self::Music => Token::context("filesystems", "xdg-music"),
            Self::Calendars => Token::bus(SESSION_BUS, "org.gnome.evolution.dataserver.Calendar8"),
            Self::Contacts => Token::bus(SESSION_BUS, "org.gnome.evolution.dataserver.AddressBook10"),
            Self::Passwords => Token::bus(SESSION_BUS, "org.freedesktop.secrets"),
            Self::Automation => Token::context("sockets", "session-bus"),
            Self::Bluetooth => Token::context("features", "bluetooth"),
            Self::Camera => Token::context("devices", "all"),
            Self::Control => Token::bus(SESSION_BUS, "org.freedesktop.Flatpak"),
            Self::DevTools => Token::context("features", "devel"),
            Self::Input => Token::context("sockets", "x11"),
            Self::Network => Token::context("shared", "network"),
        }
    }

    /// La carpeta que también se ve con acceso a la de inicio o al disco entero.
    fn inside_home(self) -> Option<Token> {
        matches!(self, Self::Photos | Self::Music).then(|| self.default_token())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct App {
    pub id: String,
    pub name: String,
    pub icon: String,
    /// De lo que pide a lo que se ha cambiado en este equipo; la última es la del usuario para esta app.
    layers: Vec<Layer>,
}

/// Un permiso de una app en una página.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Access {
    pub allowed: bool,
    /// Se le dio aquí, sin pedirlo: se puede quitar de la lista.
    pub added: bool,
}

impl App {
    fn load(dir: &Path, id: &str, overrides: &[PathBuf]) -> Option<Self> {
        let active = dir.join(id).join("current/active");
        let metadata = active.join("metadata");
        if !metadata.is_file() {
            return None;
        }
        let desktop = KeyFile::new();
        let _ = desktop.load_from_file(active.join(format!("export/share/applications/{id}.desktop")), KeyFileFlags::NONE);
        let text = |key| desktop.locale_string("Desktop Entry", key, None).ok().map(|s| s.to_string());
        let mut layers = vec![Layer::read(&metadata)];
        for folder in overrides {
            layers.push(Layer::read(&folder.join("global")));
            layers.push(Layer::read(&folder.join(id)));
        }
        Some(Self {
            id: id.to_string(),
            name: text("Name").unwrap_or_else(|| id.to_string()),
            icon: text("Icon").unwrap_or_else(|| id.to_string()),
            layers,
        })
    }

    fn effective(&self, layers: &[Layer]) -> BTreeMap<Token, bool> {
        let mut all = BTreeMap::new();
        for layer in layers {
            all.extend(layer.0.clone());
        }
        // Con «fallback-x11» solo se usa X11 si no hay Wayland, y aquí siempre lo hay.
        if all.get(&Token::context("sockets", "fallback-x11")) == Some(&true) {
            all.remove(&Token::context("sockets", "x11"));
        }
        all
    }

    fn sees_home(tokens: &BTreeMap<Token, bool>) -> bool {
        ["home", "host", "~"].iter().any(|f| tokens.get(&Token::context("filesystems", f)) == Some(&true))
    }

    fn allows(tokens: &BTreeMap<Token, bool>, kind: Kind) -> bool {
        tokens.iter().any(|(token, on)| *on && kind.matches(token))
            || kind.inside_home().is_some_and(|folder| Self::sees_home(tokens) && !tokens.contains_key(&folder))
    }

    /// `None` si ni lo pide ni se le ha dado.
    pub(crate) fn access(&self, kind: Kind) -> Option<Access> {
        let (user, rest) = self.layers.split_last()?;
        let before = self.effective(rest);
        let asked = Self::allows(&before, kind);
        let changed = user.0.keys().any(|token| kind.matches(token));
        (asked || changed).then(|| Access { allowed: Self::allows(&self.effective(&self.layers), kind), added: !asked })
    }

    /// Las carpetas de «Archivos y carpetas», cada una con su interruptor.
    pub(crate) fn folders(&self) -> Vec<(Token, bool)> {
        self.effective(&self.layers).into_iter().filter(|(token, _)| Kind::Files.matches(token)).collect()
    }

    /// Lo que hay que escribir para dar o quitar un permiso: `None` borra lo que hubiera.
    fn change(&self, kind: Kind, allow: bool) -> Vec<(Token, Option<bool>)> {
        let Some((user, rest)) = self.layers.split_last() else { return Vec::new() };
        let before = self.effective(rest);
        let mut changes: BTreeMap<Token, Option<bool>> = BTreeMap::new();
        for token in user.0.keys().filter(|token| kind.matches(token)) {
            changes.insert(token.clone(), None);
        }
        let asked = Self::allows(&before, kind);
        if !allow {
            for (token, _) in before.iter().filter(|(token, on)| **on && kind.matches(token)) {
                changes.insert(token.clone(), Some(false));
            }
            if let Some(folder) = kind.inside_home().filter(|_| Self::sees_home(&self.effective(&self.layers))) {
                changes.insert(folder, Some(false));
            }
            if !asked && changes.values().all(Option::is_none) {
                // Se le había dado aquí: se queda en la lista, sin él.
                changes.insert(kind.default_token(), Some(false));
            }
            if kind == Kind::Camera && before.get(&Token::context("devices", "dri")) != Some(&true) {
                // «Todos los dispositivos» incluye la gráfica, que no tiene nada que ver.
                changes.insert(Token::context("devices", "dri"), Some(true));
            }
        } else if !asked {
            changes.insert(kind.default_token(), Some(true));
        }
        changes.into_iter().collect()
    }

    pub(crate) fn set(&self, kind: Kind, allow: bool) -> std::io::Result<()> {
        self.write(&user_overrides(), &self.change(kind, allow))
    }

    pub(crate) fn set_folder(&self, token: &Token, allow: bool) -> std::io::Result<()> {
        let asked = self.layers.split_last().is_some_and(|(_, rest)| self.effective(rest).get(token) == Some(&true));
        let value = match (allow, asked) {
            (true, true) => None,
            (allow, _) => Some(allow),
        };
        self.write(&user_overrides(), &[(token.clone(), value)])
    }

    /// Olvida lo que se cambió aquí: vuelve a lo que pide la app.
    pub(crate) fn forget(&self, kind: Kind) -> std::io::Result<()> {
        let changes: Vec<_> =
            self.layers.last().into_iter().flat_map(|user| user.0.keys()).filter(|t| kind.matches(t)).map(|t| (t.clone(), None)).collect();
        self.write(&user_overrides(), &changes)
    }

    fn write(&self, folder: &Path, changes: &[(Token, Option<bool>)]) -> std::io::Result<()> {
        let path = folder.join(&self.id);
        let file = KeyFile::new();
        // Lo que no se entiende (variables, permisos persistentes) se conserva.
        match file.load_from_file(&path, KeyFileFlags::KEEP_COMMENTS) {
            Err(err) if path.exists() => return Err(std::io::Error::other(err)),
            _ => {}
        }
        for (token, value) in changes {
            if token.group == CONTEXT {
                let mut list: Vec<String> =
                    file.string_list(CONTEXT, &token.key).into_iter().flatten().map(|s| s.to_string()).collect();
                list.retain(|item| without_mode(&token.key, item.trim_start_matches('!')) != token.value);
                if let Some(on) = value {
                    list.push(format!("{}{}", if *on { "" } else { "!" }, token.value));
                }
                if list.is_empty() {
                    let _ = file.remove_key(CONTEXT, &token.key);
                } else {
                    let list: String = list.iter().map(|item| item.replace('\\', "\\\\").replace(';', "\\;") + ";").collect();
                    file.set_value(CONTEXT, &token.key, &list);
                }
            } else {
                match value {
                    Some(on) => file.set_string(token.group, &token.key, if *on { "talk" } else { "none" }),
                    None => drop(file.remove_key(token.group, &token.key)),
                }
            }
        }
        for group in [CONTEXT, SESSION_BUS, SYSTEM_BUS] {
            if file.keys(group).is_ok_and(|keys| keys.is_empty()) {
                let _ = file.remove_group(group);
            }
        }
        if file.groups().is_empty() {
            return match std::fs::remove_file(&path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            };
        }
        std::fs::create_dir_all(folder)?;
        write_file_atomic_if_changed(&path, file.to_data().as_str()).map(drop)
    }
}

/// Carpetas de Flatpak, que se pueden cambiar con sus mismas variables.
fn installations() -> [PathBuf; 2] {
    let from = |name, default: PathBuf| std::env::var_os(name).map_or(default, PathBuf::from);
    [
        from("FLATPAK_SYSTEM_DIR", "/var/lib/flatpak".into()),
        from("FLATPAK_USER_DIR", glib::user_data_dir().join("flatpak")),
    ]
}

fn user_overrides() -> PathBuf {
    installations()[1].join("overrides")
}

/// Las apps Flatpak instaladas, por su nombre.
pub(crate) fn load() -> Vec<App> {
    let places = installations();
    let overrides = places.each_ref().map(|place| place.join("overrides"));
    let mut apps: Vec<App> = Vec::new();
    // Si está en los dos sitios, se abre la del usuario.
    for place in places.iter().rev() {
        let dir = place.join("app");
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !apps.iter().any(|app| app.id == id) {
                apps.extend(App::load(&dir, &id, &overrides));
            }
        }
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(text: &str) -> Layer {
        let file = KeyFile::new();
        file.load_from_data(text, KeyFileFlags::NONE).unwrap();
        Layer::parse(&file)
    }

    fn app(asked: &str, user: &str) -> App {
        App { id: "org.demo.App".into(), name: "Demo".into(), icon: String::new(), layers: vec![layer(asked), layer(user)] }
    }

    fn access(app: &App, kind: Kind) -> Option<(bool, bool)> {
        app.access(kind).map(|a| (a.allowed, a.added))
    }

    #[test]
    fn only_what_is_asked_for_is_listed() {
        let demo = app(
            "[Context]\nshared=network;ipc;\nsockets=x11;fallback-x11;wayland;\nfilesystems=xdg-download;xdg-pictures:ro;xdg-config/x;\n[Session Bus Policy]\norg.freedesktop.secrets=talk\norg.gnome.evolution.dataserver.*=talk\n",
            "",
        );
        assert_eq!(access(&demo, Kind::Network), Some((true, false)));
        assert_eq!(access(&demo, Kind::Photos), Some((true, false)));
        assert_eq!(access(&demo, Kind::Passwords), Some((true, false)));
        assert_eq!(access(&demo, Kind::Calendars), Some((true, false)));
        assert_eq!(access(&demo, Kind::Contacts), Some((true, false)));
        for kind in [Kind::FullDisk, Kind::Music, Kind::Input, Kind::Camera, Kind::Automation, Kind::Control] {
            assert_eq!(access(&demo, kind), None, "{kind:?}");
        }
        assert_eq!(demo.folders().iter().filter_map(|(t, on)| Some((t.folder()?, *on))).collect::<Vec<_>>(), [("xdg-download", true)]);
    }

    /// Escribe de verdad y vuelve a leer, como hará Flatpak.
    fn after(app: &App, change: impl FnOnce(&App, &Path)) -> (App, String) {
        let dir = std::env::temp_dir().join(format!("malus-flatpak-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        change(app, &dir);
        let text = std::fs::read_to_string(dir.join(&app.id)).unwrap_or_default();
        let mut app = app.clone();
        *app.layers.last_mut().unwrap() = Layer::read(&dir.join(&app.id));
        std::fs::remove_dir_all(&dir).unwrap();
        (app, text)
    }

    #[test]
    fn taking_and_giving_back_leaves_no_trace() {
        let asked = app("[Context]\nfilesystems=home;\ndevices=all;\n", "");
        for kind in [Kind::Photos, Kind::Files, Kind::Camera] {
            let (off, _) = after(&asked, |a, dir| a.write(dir, &a.change(kind, false)).unwrap());
            assert_eq!(access(&off, kind), Some((false, false)), "{kind:?}");
            let (on, text) = after(&off, |a, dir| a.write(dir, &a.change(kind, true)).unwrap());
            assert_eq!(access(&on, kind), Some((true, false)), "{kind:?}");
            assert!(!text.contains('!'), "{kind:?}: {text}");
        }
        let (off, text) = after(&asked, |a, dir| a.write(dir, &a.change(Kind::Camera, false)).unwrap());
        assert!(text.contains("devices=!all;dri;") || text.contains("devices=dri;!all;"), "{text}");
        assert_eq!(access(&off, Kind::Photos), Some((true, false)));
    }

    #[test]
    fn what_is_added_here_can_be_forgotten() {
        let bare = app("[Context]\nshared=ipc;\n", "");
        assert_eq!(access(&bare, Kind::Passwords), None);
        let (added, text) = after(&bare, |a, dir| a.write(dir, &a.change(Kind::Passwords, true)).unwrap());
        assert!(text.contains("org.freedesktop.secrets=talk"), "{text}");
        assert_eq!(access(&added, Kind::Passwords), Some((true, true)));
        let (off, _) = after(&added, |a, dir| a.write(dir, &a.change(Kind::Passwords, false)).unwrap());
        assert_eq!(access(&off, Kind::Passwords), Some((false, true)), "sigue en la lista, apagada");
    }

    #[test]
    fn the_rest_of_the_file_is_kept() {
        let (_, text) = after(&app("[Context]\nshared=network;\n", ""), |a, dir| {
            std::fs::write(dir.join(&a.id), "[Context]\nfilesystems=~/Juegos;\n[Environment]\nGDK_SCALE=2\n").unwrap();
            a.write(dir, &a.change(Kind::Network, false)).unwrap();
        });
        for line in ["filesystems=~/Juegos;", "shared=!network;", "GDK_SCALE=2"] {
            assert!(text.contains(line), "{line}: {text}");
        }
    }
}
