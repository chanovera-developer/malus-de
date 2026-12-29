//! Lo que comparten Canopy, que dibuja el compositor, y su sección de Ajustes: qué archivos salen, dónde se busca
//! en internet, lo que ya se ha buscado y las teclas rápidas.
//!
//! Nada de esto sale del equipo. El historial está en `~/.local/state/malus-de/canopy-history.json` y las teclas
//! rápidas en `~/.config/malus-de/canopy-keys.toml`.

use crate::config::CanopyConfig;
use crate::i18n::t;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

/// En minúsculas y sin tildes, para que «grafico» encuentre «Gráfico».
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Si alguna palabra de `text` empieza por `query`. Es lo que se pide a las descripciones: en mitad de una
/// palabra, dos letras están en cualquier sitio.
pub fn word_starts_with(text: &str, query: &str) -> bool {
    text.match_indices(query).any(|(at, _)| text[..at].chars().next_back().is_none_or(|before| !before.is_alphanumeric()))
}

/// Cuánto se parece un nombre a lo buscado, los dos ya pasados por [`fold`]: `0` es el propio nombre y cuanto
/// más alto, peor. Sin todas las palabras, `None`.
pub fn likeness(name: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return None;
    }
    if name == query || name.rsplit_once('.').is_some_and(|(stem, _)| stem == query) {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(1);
    }
    let starts_word = |word: &str| word_starts_with(name, word);
    if starts_word(query) {
        return Some(2);
    }
    if name.contains(query) {
        return Some(4);
    }
    let mut words = query.split_whitespace().peekable();
    words.peek()?;
    let mut worst = 3;
    for word in words {
        if !name.contains(word) {
            return None;
        }
        if !starts_word(word) {
            worst = 5;
        }
    }
    Some(worst)
}

// ---- Archivos ------------------------------------------------------------------------------

/// Los grupos de archivos que se pueden quitar de los resultados.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Pdf,
    Developer,
    Documents,
    Spreadsheets,
    Images,
    Music,
    Other,
    Presentations,
    Videos,
}

impl FileKind {
    pub const ALL: [Self; 9] = [
        Self::Pdf,
        Self::Developer,
        Self::Documents,
        Self::Spreadsheets,
        Self::Images,
        Self::Music,
        Self::Other,
        Self::Presentations,
        Self::Videos,
    ];

    /// `extension` en minúsculas y sin punto.
    pub fn of(extension: &str) -> Self {
        match extension {
            "pdf" => Self::Pdf,
            "rs" | "toml" | "json" | "yaml" | "yml" | "xml" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "vue"
            | "svelte" | "py" | "ipynb" | "rb" | "php" | "go" | "java" | "kt" | "kts" | "swift" | "c" | "h" | "cc"
            | "cpp" | "hpp" | "cs" | "m" | "zig" | "lua" | "pl" | "r" | "sql" | "sh" | "bash" | "zsh" | "fish"
            | "css" | "scss" | "sass" | "less" | "html" | "htm" | "glsl" | "vert" | "frag" | "wgsl" | "nix" | "patch"
            | "diff" | "lock" | "ini" | "conf" | "cfg" | "env" | "desktop" | "service" | "gradle" | "cmake" | "mk" => {
                Self::Developer
            }
            "txt" | "md" | "markdown" | "rtf" | "doc" | "docx" | "odt" | "ott" | "tex" | "epub" | "mobi" | "pages"
            | "djvu" | "log" => Self::Documents,
            "xls" | "xlsx" | "xlsm" | "ods" | "ots" | "csv" | "tsv" | "numbers" => Self::Spreadsheets,
            "png" | "jpg" | "jpeg" | "jxl" | "gif" | "webp" | "avif" | "heic" | "heif" | "bmp" | "tif" | "tiff"
            | "svg" | "ico" | "raw" | "dng" | "cr2" | "nef" | "arw" | "psd" | "xcf" | "kra" | "ai" | "eps" => {
                Self::Images
            }
            "mp3" | "flac" | "ogg" | "oga" | "opus" | "wav" | "aac" | "m4a" | "aiff" | "aif" | "wma" | "mid" | "midi"
            | "m3u" | "m3u8" => Self::Music,
            "ppt" | "pptx" | "pps" | "ppsx" | "odp" | "otp" | "key" => Self::Presentations,
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "mpg" | "mpeg" | "wmv" | "flv" | "ogv" | "3gp" => {
                Self::Videos
            }
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pdf => t("settings_canopy.kind_pdf"),
            Self::Developer => t("settings_canopy.kind_developer"),
            Self::Documents => t("settings_canopy.kind_documents"),
            Self::Spreadsheets => t("settings_canopy.kind_spreadsheets"),
            Self::Images => t("settings_canopy.kind_images"),
            Self::Music => t("settings_canopy.kind_music"),
            Self::Other => t("settings_canopy.kind_other"),
            Self::Presentations => t("settings_canopy.kind_presentations"),
            Self::Videos => t("settings_canopy.kind_videos"),
        }
    }
}

/// La extensión que se ha escrito o la del archivo que se ha soltado: «.PNG», «*.png» y «foto.png» son «png».
pub fn clean_extension(text: &str) -> Option<String> {
    let name = text.trim().rsplit('/').next()?;
    let extension = name.rsplit('.').next()?.trim().to_lowercase();
    let valid = (1..=16).contains(&extension.chars().count()) && extension.chars().all(|c| c.is_alphanumeric() || "+-_".contains(c));
    valid.then_some(extension)
}

impl CanopyConfig {
    /// Si un archivo o una carpeta puede salir en los resultados. No mira dónde está: ver [`Self::is_excluded`].
    pub fn shows(&self, is_dir: bool, extension: &str) -> bool {
        if is_dir {
            return self.show_folders;
        }
        self.show_files
            && !self.hidden_extensions.iter().any(|hidden| hidden == extension)
            && !self.hidden_kinds.contains(&FileKind::of(extension))
    }

    /// Está en una de las ubicaciones en las que no se busca.
    pub fn is_excluded(&self, path: &Path) -> bool {
        self.excluded_folders.iter().any(|folder| path.starts_with(folder))
    }
}

// ---- Internet ------------------------------------------------------------------------------

/// `text` para poner detrás de `?q=` en una dirección.
pub fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Dónde se busca en internet. No se envía nada hasta elegir ese resultado, que lo abre en el navegador.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebEngine {
    #[default]
    DuckDuckGo,
    Google,
    Bing,
    Brave,
    Startpage,
    Ecosia,
}

impl WebEngine {
    pub const ALL: [Self; 6] = [Self::DuckDuckGo, Self::Google, Self::Bing, Self::Brave, Self::Startpage, Self::Ecosia];

    pub fn name(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Google => "Google",
            Self::Bing => "Bing",
            Self::Brave => "Brave Search",
            Self::Startpage => "Startpage",
            Self::Ecosia => "Ecosia",
        }
    }

    pub fn url(self, query: &str) -> String {
        let base = match self {
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
            Self::Google => "https://www.google.com/search?q=",
            Self::Bing => "https://www.bing.com/search?q=",
            Self::Brave => "https://search.brave.com/search?q=",
            Self::Startpage => "https://www.startpage.com/sp/search?query=",
            Self::Ecosia => "https://www.ecosia.org/search?q=",
        };
        format!("{base}{}", url_encode(query.trim()).replace("%20", "+"))
    }
}

// ---- Historial -----------------------------------------------------------------------------

const MAX_SEARCHES: usize = 40;
const MAX_PICKS: usize = 300;
/// Más larga que esto no es una búsqueda, sino un texto pegado.
const MAX_QUERY: usize = 200;

/// Lo que se ha buscado y lo que se eligió cada vez.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// De la más reciente a la más antigua.
    pub searches: Vec<String>,
    picks: Vec<Pick>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Pick {
    query: String,
    target: String,
    times: u32,
}

impl History {
    fn path() -> Option<PathBuf> {
        crate::housekeeping::state_dir().map(|dir| dir.join("canopy-history.json"))
    }

    pub fn load() -> Self {
        Self::path().map(|path| Self::read(&path)).unwrap_or_default()
    }

    fn read(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
    }

    /// Apunta que buscando `query` se eligió `target`, si se puede reconocer otra vez.
    pub fn remember(&mut self, query: &str, target: Option<&str>) {
        let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
        if query.is_empty() || query.chars().count() > MAX_QUERY {
            return;
        }
        let folded = fold(&query);
        self.searches.retain(|search| fold(search) != folded);
        self.searches.insert(0, query);
        self.searches.truncate(MAX_SEARCHES);

        let Some(target) = target else { return };
        let known = self.picks.iter().position(|pick| pick.query == folded && pick.target == target);
        let mut pick = known.map_or_else(
            || Pick { query: folded, target: target.to_string(), times: 0 },
            |at| self.picks.remove(at),
        );
        pick.times += 1;
        self.picks.insert(0, pick);
        self.picks.truncate(MAX_PICKS);
    }

    /// Lo que más se elige al escribir `query`, o algo que empieza así.
    pub fn favourite(&self, query: &str) -> Option<&str> {
        let query = fold(query.trim());
        if query.is_empty() {
            return None;
        }
        let best = |exact: bool| {
            // A igualdad de veces, lo último: `max_by_key` se queda con el último de los iguales.
            let matching = self.picks.iter().rev().filter(|pick| {
                if exact { pick.query == query } else { pick.query.starts_with(&query) }
            });
            matching.max_by_key(|pick| pick.times).map(|pick| pick.target.as_str())
        };
        best(true).or_else(|| best(false))
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Self::path().ok_or(io::ErrorKind::NotFound)?;
        self.write(&path)
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        file.write_all(&serde_json::to_vec(self).map_err(io::Error::other)?)?;
        drop(file);
        std::fs::rename(tmp, path)
    }

    /// Borra lo que haya guardado.
    pub fn forget() -> io::Result<()> {
        Self::path().map_or(Ok(()), |path| remove(&path))
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

// ---- Teclas rápidas ------------------------------------------------------------------------

/// Unas pocas letras que llevan directamente a un resultado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickKey {
    pub keys: String,
    pub target: String,
    /// Cómo se llamaba al darle las teclas.
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickKeys {
    pub quick_keys: Vec<QuickKey>,
}

impl QuickKeys {
    pub const MAX_LEN: usize = 8;

    fn path() -> PathBuf {
        CanopyConfig::config_path().with_file_name("canopy-keys.toml")
    }

    /// Si una letra puede ir en unas teclas rápidas, y cómo.
    pub fn accept(c: char) -> Option<char> {
        c.is_alphanumeric().then(|| fold(c.encode_utf8(&mut [0; 4])).chars().next()).flatten()
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|raw| toml::from_str(&raw).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let raw = toml::to_string_pretty(self).map_err(io::Error::other)?;
        crate::config::write_file_atomic_if_changed(&Self::path(), &raw).map(|_| ())
    }

    /// Da `keys` a un resultado, y se las quita al que las tuviera. Vacías, lo deja sin ellas.
    pub fn set(&mut self, target: &str, title: &str, keys: &str) {
        let keys: String = keys.chars().filter_map(Self::accept).take(Self::MAX_LEN).collect();
        self.quick_keys.retain(|known| known.target != target && known.keys != keys);
        if !keys.is_empty() {
            self.quick_keys.push(QuickKey { keys, target: target.into(), title: title.into() });
        }
    }

    pub fn of(&self, target: &str) -> Option<&str> {
        self.quick_keys.iter().find(|known| known.target == target).map(|known| known.keys.as_str())
    }

    pub fn find(&self, query: &str) -> Option<&QuickKey> {
        let query = fold(query.trim());
        self.quick_keys.iter().find(|known| known.keys == query)
    }

    /// Las quita todas: de fábrica no hay ninguna.
    pub fn reset() -> io::Result<()> {
        remove(&Self::path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_compared_without_accents_and_the_closest_wins() {
        let like = |name: &str, query: &str| likeness(&fold(name), &fold(query));
        assert_eq!(like("Informe.pdf", "informe"), Some(0));
        assert_eq!(like("Gráfico de ventas.ods", "GRAFICO"), Some(1));
        assert_eq!(like("Mi gráfico.png", "grafico"), Some(2));
        assert_eq!(like("ventas de junio 2026.ods", "junio ventas"), Some(3));
        assert_eq!(like("infografico.png", "grafico"), Some(4));
        assert_eq!(like("Informe.pdf", "informe junio"), None);
        assert_eq!(like("Informe.pdf", ""), None);
    }

    #[test]
    fn each_file_goes_to_one_group() {
        for (extension, kind) in [
            ("pdf", FileKind::Pdf),
            ("rs", FileKind::Developer),
            ("docx", FileKind::Documents),
            ("csv", FileKind::Spreadsheets),
            ("heic", FileKind::Images),
            ("flac", FileKind::Music),
            ("odp", FileKind::Presentations),
            ("mkv", FileKind::Videos),
            ("zip", FileKind::Other),
            ("", FileKind::Other),
        ] {
            assert_eq!(FileKind::of(extension), kind, "{extension}");
        }
    }

    #[test]
    fn hidden_kinds_extensions_and_folders_stay_out() {
        let config = CanopyConfig {
            hidden_kinds: vec![FileKind::Videos],
            hidden_extensions: vec!["log".into()],
            excluded_folders: vec!["/home/a/Privado".into()],
            ..CanopyConfig::default()
        };
        assert!(config.shows(false, "pdf") && config.shows(true, ""));
        assert!(!config.shows(false, "mkv") && !config.shows(false, "log"));
        assert!(config.is_excluded(Path::new("/home/a/Privado/x.pdf")));
        assert!(!config.is_excluded(Path::new("/home/a/Privado2/x.pdf")));
        let none = CanopyConfig { show_files: false, ..config };
        assert!(!none.shows(false, "pdf") && none.shows(true, ""));
    }

    #[test]
    fn extensions_are_read_as_people_write_them() {
        for text in [".png", "PNG", "*.png", " foto.Png ", "/home/a/foto.png"] {
            assert_eq!(clean_extension(text).as_deref(), Some("png"), "{text}");
        }
        for text in ["", ".", "a b", "?"] {
            assert_eq!(clean_extension(text), None, "{text}");
        }
    }

    #[test]
    fn web_searches_are_escaped() {
        assert_eq!(WebEngine::DuckDuckGo.url(" café & té "), "https://duckduckgo.com/?q=caf%C3%A9+%26+t%C3%A9");
    }

    #[test]
    fn what_was_chosen_comes_first_next_time() {
        let mut history = History::default();
        history.remember("Fire", Some("app:firefox"));
        history.remember("fire", Some("app:firewall"));
        assert_eq!(history.favourite("FIRE"), Some("app:firewall"), "a igualdad, lo último");
        history.remember("fire", Some("app:firefox"));
        assert_eq!(history.favourite("fire"), Some("app:firefox"));
        assert_eq!(history.favourite("fi"), Some("app:firefox"), "también a medio escribir");
        assert_eq!(history.favourite("firefox"), None);
        assert_eq!(history.favourite(" "), None);
        assert_eq!(history.searches, ["fire"], "no se repite");
        for n in 0..100 {
            history.remember(&format!("búsqueda {n}"), None);
        }
        assert_eq!(history.searches.len(), MAX_SEARCHES);
        assert_eq!(history.searches[0], "búsqueda 99");
    }

    #[test]
    fn history_survives_on_disk_and_only_its_owner_reads_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("malus-canopy-history-{}", std::process::id()));
        let path = dir.join("canopy-history.json");
        let mut history = History::default();
        history.remember("informe", Some("file:/a/informe.pdf"));
        history.write(&path).unwrap();
        assert_eq!(History::read(&path), history);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        remove(&path).unwrap();
        remove(&path).unwrap();
        assert_eq!(History::read(&path), History::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn quick_keys_belong_to_one_result() {
        let mut keys = QuickKeys::default();
        keys.set("action:lock", "Bloquear", "b L");
        keys.set("app:branches", "Branches", "Br");
        assert_eq!(keys.of("action:lock"), Some("bl"));
        assert_eq!(keys.find(" BR ").map(|key| key.target.as_str()), Some("app:branches"));
        keys.set("app:firefox", "Firefox", "br");
        assert_eq!(keys.of("app:branches"), None);
        keys.set("app:firefox", "Firefox", "");
        assert_eq!(keys.find("br"), None);
        assert_eq!(keys.find(""), None);
        let raw = toml::to_string_pretty(&keys).unwrap();
        assert_eq!(toml::from_str::<QuickKeys>(&raw).unwrap(), keys);
    }
}
