//! Sistema de internacionalización (i18n) extensible para Malus DE.
//!
//! Usa catálogos TOML modulares embebidos en tiempo de compilación (`locales/{es,en}/*.toml`)
//! con soporte opcional de sobrescritura por usuario en `~/.config/malus-de/locales/<lang>.toml`,
//! detección automática del locale del sistema (`LC_ALL`, `LC_MESSAGES`, `LANG`) y override
//! persistente en `~/.config/malus-de/locale.toml`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// Idiomas soportados actualmente por los catálogos embebidos de Malus DE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Es,
    En,
}

impl Language {
    pub const ALL: &'static [Language] = &[Language::Es, Language::En];

    pub const fn code(self) -> &'static str {
        match self {
            Language::Es => "es",
            Language::En => "en",
        }
    }

    pub const fn native_name(self) -> &'static str {
        match self {
            Language::Es => "Español",
            Language::En => "English",
        }
    }

    pub const fn locale_pair(self) -> (&'static str, &'static str) {
        match self {
            Language::Es => ("es_ES", "es"),
            Language::En => ("en_US", "en"),
        }
    }

    pub fn from_code(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        let primary = lower
            .split(['_', '-', '.', '@'])
            .next()
            .unwrap_or("")
            .trim();
        match primary {
            "es" | "spanish" | "español" | "espanol" => Some(Language::Es),
            "en" | "english" | "inglés" | "ingles" => Some(Language::En),
            _ => None,
        }
    }

    /// Detecta el idioma del entorno del sistema (`LC_ALL` -> `LC_MESSAGES` -> `LANG` -> `LANGUAGE`).
    pub fn detect_system() -> Self {
        let raw = std::env::var("LC_ALL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| std::env::var("LC_MESSAGES").ok().filter(|v| !v.trim().is_empty()))
            .or_else(|| std::env::var("LANG").ok().filter(|v| !v.trim().is_empty()))
            .or_else(|| {
                std::env::var("LANGUAGE")
                    .ok()
                    .and_then(|v| v.split(':').next().map(str::to_string))
                    .filter(|v| !v.trim().is_empty())
            })
            .unwrap_or_default();
        Self::detect_from_locale_str(&raw)
    }

    pub fn detect_from_locale_str(raw: &str) -> Self {
        if raw.trim().to_ascii_lowercase().starts_with("es") {
            Language::Es
        } else {
            Language::En
        }
    }

    const fn to_u8(self) -> u8 {
        match self {
            Language::Es => 1,
            Language::En => 2,
        }
    }

    const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            1 => Some(Language::Es),
            2 => Some(Language::En),
            _ => None,
        }
    }
}

/// Preferencia de idioma guardada por el usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePreference {
    #[default]
    System,
    Es,
    En,
}

impl LanguagePreference {
    pub const fn as_code(self) -> &'static str {
        match self {
            LanguagePreference::System => "system",
            LanguagePreference::Es => "es",
            LanguagePreference::En => "en",
        }
    }

    pub fn from_code(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "es" | "spanish" | "español" | "espanol" => LanguagePreference::Es,
            "en" | "english" | "inglés" | "ingles" => LanguagePreference::En,
            _ => LanguagePreference::System,
        }
    }

    pub fn resolve(self) -> Language {
        match self {
            LanguagePreference::System => Language::detect_system(),
            LanguagePreference::Es => Language::Es,
            LanguagePreference::En => Language::En,
        }
    }
}

/// Configuración persistente de idioma (`~/.config/malus-de/locale.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct LocaleConfig {
    #[serde(default)]
    pub language: LanguagePreference,
}

/// Ruta canónica de `locale.toml` (`~/.config/malus-de/locale.toml`).
pub fn locale_config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let p = PathBuf::from(&xdg);
        if p.file_name().is_some_and(|n| n == "malus-de") {
            return p.join("locale.toml");
        }
        return p.join("malus-de").join("locale.toml");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/malus-de/locale.toml")
}

/// Directorio opcional de sobrescrituras de catálogos por usuario (`~/.config/malus-de/locales/`).
pub fn user_locales_dir() -> PathBuf {
    locale_config_path()
        .parent()
        .map(|p| p.join("locales"))
        .unwrap_or_else(|| PathBuf::from(".config/malus-de/locales"))
}

impl LocaleConfig {
    pub fn load() -> Self {
        Self::load_from(&locale_config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => toml::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&locale_config_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, serialized)
    }
}

const ES_SOURCES: &[(&str, &str)] = &[
    ("common", include_str!("../locales/es/common.toml")),
    ("dialogs", include_str!("../locales/es/dialogs.toml")),
    ("ctl", include_str!("../locales/es/ctl.toml")),
    ("shell", include_str!("../locales/es/shell.toml")),
    ("dock", include_str!("../locales/es/dock.toml")),
    ("top_bar", include_str!("../locales/es/top_bar.toml")),
    ("compositor", include_str!("../locales/es/compositor.toml")),
    ("branches", include_str!("../locales/es/branches.toml")),
    ("assistant", include_str!("../locales/es/assistant.toml")),
    ("settings_core", include_str!("../locales/es/settings_core.toml")),
    ("settings_system", include_str!("../locales/es/settings_system.toml")),
    ("settings_devices", include_str!("../locales/es/settings_devices.toml")),
    ("settings_network", include_str!("../locales/es/settings_network.toml")),
    ("settings_privacy", include_str!("../locales/es/settings_privacy.toml")),
    ("screen_time", include_str!("../locales/es/screen_time.toml")),
    ("focus", include_str!("../locales/es/focus.toml")),
    ("passwords", include_str!("../locales/es/passwords.toml")),
    ("store", include_str!("../locales/es/store.toml")),
    ("preview", include_str!("../locales/es/preview.toml")),
    ("notes", include_str!("../locales/es/notes.toml")),
    ("clock", include_str!("../locales/es/clock.toml")),
    ("camera", include_str!("../locales/es/camera.toml")),
    ("contacts", include_str!("../locales/es/contacts.toml")),
    ("widgets", include_str!("../locales/es/widgets.toml")),
];

const EN_SOURCES: &[(&str, &str)] = &[
    ("common", include_str!("../locales/en/common.toml")),
    ("dialogs", include_str!("../locales/en/dialogs.toml")),
    ("ctl", include_str!("../locales/en/ctl.toml")),
    ("shell", include_str!("../locales/en/shell.toml")),
    ("dock", include_str!("../locales/en/dock.toml")),
    ("top_bar", include_str!("../locales/en/top_bar.toml")),
    ("compositor", include_str!("../locales/en/compositor.toml")),
    ("branches", include_str!("../locales/en/branches.toml")),
    ("assistant", include_str!("../locales/en/assistant.toml")),
    ("settings_core", include_str!("../locales/en/settings_core.toml")),
    ("settings_system", include_str!("../locales/en/settings_system.toml")),
    ("settings_devices", include_str!("../locales/en/settings_devices.toml")),
    ("settings_network", include_str!("../locales/en/settings_network.toml")),
    ("settings_privacy", include_str!("../locales/en/settings_privacy.toml")),
    ("screen_time", include_str!("../locales/en/screen_time.toml")),
    ("focus", include_str!("../locales/en/focus.toml")),
    ("passwords", include_str!("../locales/en/passwords.toml")),
    ("store", include_str!("../locales/en/store.toml")),
    ("preview", include_str!("../locales/en/preview.toml")),
    ("notes", include_str!("../locales/en/notes.toml")),
    ("clock", include_str!("../locales/en/clock.toml")),
    ("camera", include_str!("../locales/en/camera.toml")),
    ("contacts", include_str!("../locales/en/contacts.toml")),
    ("widgets", include_str!("../locales/en/widgets.toml")),
];

fn flatten_toml_value(prefix: &str, value: &toml::Value, out: &mut HashMap<String, String>) {
    match value {
        toml::Value::Table(map) => {
            for (k, v) in map {
                let full_key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_toml_value(&full_key, v, out);
            }
        }
        toml::Value::String(s) => {
            if !prefix.is_empty() {
                out.insert(prefix.to_string(), s.clone());
            }
        }
        _ => {}
    }
}

fn parse_sources_map(sources: &[(&str, &str)], user_override: Option<&Path>) -> HashMap<String, &'static str> {
    let mut flat = HashMap::new();
    for (name, src) in sources {
        match src.parse::<toml::Value>() {
            Ok(val) => flatten_toml_value("", &val, &mut flat),
            Err(err) => {
                tracing::error!("Error al parsear catálogo embebido '{name}': {err}");
            }
        }
    }
    if let Some(path) = user_override {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(val) = raw.parse::<toml::Value>() {
                flatten_toml_value("", &val, &mut flat);
            }
        }
    }
    flat.into_iter()
        .map(|(k, v)| {
            let leaked: &'static str = Box::leak(v.into_boxed_str());
            (k, leaked)
        })
        .collect()
}

struct CatalogSet {
    es: HashMap<String, &'static str>,
    en: HashMap<String, &'static str>,
}

impl CatalogSet {
    fn load() -> Self {
        let override_dir = user_locales_dir();
        let es_override = override_dir.join("es.toml");
        let en_override = override_dir.join("en.toml");
        Self {
            es: parse_sources_map(ES_SOURCES, es_override.is_file().then_some(es_override.as_path())),
            en: parse_sources_map(EN_SOURCES, en_override.is_file().then_some(en_override.as_path())),
        }
    }

    fn get(&self, lang: Language, key: &str) -> Option<&'static str> {
        let primary = match lang {
            Language::Es => &self.es,
            Language::En => &self.en,
        };
        if let Some(&val) = primary.get(key) {
            return Some(val);
        }
        if let Some(&val) = self.en.get(key) {
            return Some(val);
        }
        self.es.get(key).copied()
    }
}

static CATALOGS: OnceLock<CatalogSet> = OnceLock::new();
static ACTIVE_LANGUAGE: AtomicU8 = AtomicU8::new(0);
static MISSING_KEY_CACHE: OnceLock<std::sync::Mutex<HashMap<String, &'static str>>> =
    OnceLock::new();

fn catalogs() -> &'static CatalogSet {
    CATALOGS.get_or_init(CatalogSet::load)
}

/// Inicializa el idioma activo a partir de `~/.config/malus-de/locale.toml` y el locale del sistema.
pub fn init() -> Language {
    let cfg = LocaleConfig::load();
    let resolved = cfg.language.resolve();
    ACTIVE_LANGUAGE.store(resolved.to_u8(), Ordering::Release);
    apply_process_language_env(cfg.language);
    resolved
}

/// Recarga `~/.config/malus-de/locale.toml` y actualiza el idioma activo en memoria.
pub fn reload_from_disk() -> Language {
    let cfg = LocaleConfig::load();
    let resolved = cfg.language.resolve();
    ACTIVE_LANGUAGE.store(resolved.to_u8(), Ordering::Release);
    apply_process_language_env(cfg.language);
    resolved
}

/// Devuelve el idioma activo actual (auto-inicializa en la primera llamada).
pub fn current_language() -> Language {
    if let Some(lang) = Language::from_u8(ACTIVE_LANGUAGE.load(Ordering::Acquire)) {
        return lang;
    }
    init()
}

/// Devuelve la preferencia persistida (`System`, `Es`, `En`).
pub fn current_preference() -> LanguagePreference {
    LocaleConfig::load().language
}

/// Establece el idioma activo en memoria para el proceso actual.
pub fn set_language(lang: Language) {
    ACTIVE_LANGUAGE.store(lang.to_u8(), Ordering::Release);
}

/// Persiste la preferencia de idioma en `~/.config/malus-de/locale.toml`, actualiza el idioma
/// activo en memoria y sincroniza la variable `LANGUAGE` para procesos hijos.
pub fn set_language_preference(pref: LanguagePreference) -> std::io::Result<Language> {
    let cfg = LocaleConfig { language: pref };
    cfg.save()?;
    let resolved = pref.resolve();
    ACTIVE_LANGUAGE.store(resolved.to_u8(), Ordering::Release);
    apply_process_language_env(pref);
    Ok(resolved)
}

/// Sincroniza la variable de entorno `LANGUAGE` para que procesos hijos (GTK/gettext/Qt)
/// hereden el idioma configurado en Malus DE sin exigir locales generados específicos.
pub fn apply_process_language_env(pref: LanguagePreference) {
    match pref {
        LanguagePreference::Es => std::env::set_var("LANGUAGE", "es"),
        LanguagePreference::En => std::env::set_var("LANGUAGE", "en"),
        LanguagePreference::System => std::env::remove_var("LANGUAGE"),
    }
}

/// Obtiene la traducción para `key` en el idioma activo.
/// Si no existe, hace fallback a inglés, luego español, y en último caso devuelve `key`.
pub fn t(key: &str) -> &'static str {
    t_for(current_language(), key)
}

/// Obtiene la traducción para `key` en un idioma específico.
pub fn t_for(lang: Language, key: &str) -> &'static str {
    if let Some(val) = catalogs().get(lang, key) {
        return val;
    }
    let cache = MISSING_KEY_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap();
    if let Some(&existing) = guard.get(key) {
        return existing;
    }
    let leaked: &'static str = Box::leak(key.to_string().into_boxed_str());
    guard.insert(key.to_string(), leaked);
    leaked
}

/// Obtiene la traducción para `key` en el idioma activo y sustituye marcadores `{nombre}`.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    tf_for(current_language(), key, args)
}

/// Obtiene la traducción para `key` en un idioma específico y sustituye marcadores `{nombre}`.
pub fn tf_for(lang: Language, key: &str, args: &[(&str, &str)]) -> String {
    let mut out = t_for(lang, key).to_string();
    for (name, value) in args {
        let needle = format!("{{{name}}}");
        out = out.replace(&needle, value);
    }
    out
}

/// Variable de entorno efímera que indica a un componente recién re-ejecutado que
/// debe reproducir su animación de entrada suave tras un cambio de idioma.
pub const LANGUAGE_TRANSITION_ENV: &str = "MALUS_DE_LANG_TRANSITION";

/// Comprueba y consume la bandera de transición de idioma del entorno del proceso.
/// Al eliminarla de inmediato evita que aplicaciones hijas lanzadas desde el Dock,
/// Top Bar o Ajustes la hereden accidentalmente.
pub fn consume_language_transition_flag() -> bool {
    let active = std::env::var(LANGUAGE_TRANSITION_ENV)
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if active {
        std::env::remove_var(LANGUAGE_TRANSITION_ENV);
    }
    active
}

/// Re-ejecuta el binario actual preservando PID y argumentos (útil para recargar daemons GTK4
/// al recibir `IpcMessage::LanguageChanged`), marcando la bandera de animación de entrada.
pub fn exec_restart_self() -> ! {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    exec_restart_self_with_args(args);
}

/// Re-ejecuta el binario actual con argumentos explícitos y activa la bandera de
/// animación de transición de idioma para la nueva instancia.
pub fn exec_restart_self_with_args<I, S>(args: I) -> !
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().unwrap_or_else(|_| {
        PathBuf::from(std::env::args_os().next().unwrap_or_default())
    });
    let err = std::process::Command::new(&exe)
        .args(args)
        .env(LANGUAGE_TRANSITION_ENV, "1")
        .exec();
    tracing::error!("No se pudo re-ejecutar {:?} tras cambio de idioma: {err}", exe);
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn extract_placeholders(text: &str) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'{' {
                if let Some(end) = text[i + 1..].find('}') {
                    let candidate = &text[i + 1..i + 1 + end];
                    if !candidate.is_empty()
                        && candidate
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        set.insert(candidate.to_string());
                        i += end + 2;
                        continue;
                    }
                }
            }
            i += 1;
        }
        set
    }

    fn collect_strict_map(sources: &[(&str, &str)], lang_label: &str) -> HashMap<String, String> {
        let mut all = HashMap::new();
        for (name, src) in sources {
            let val: toml::Value = src
                .parse()
                .unwrap_or_else(|e| panic!("Error TOML en {lang_label}/{name}.toml: {e}"));
            let mut local = HashMap::new();
            flatten_toml_value("", &val, &mut local);
            for (k, v) in local {
                assert!(
                    !v.trim().is_empty(),
                    "Valor vacío para clave '{k}' en {lang_label}/{name}.toml"
                );
                if all.insert(k.clone(), v).is_some() {
                    panic!("Clave duplicada '{k}' en catálogo {lang_label} (detectada en {name}.toml)");
                }
            }
        }
        all
    }

    #[test]
    fn catalogs_have_complete_key_and_placeholder_parity() {
        let es = collect_strict_map(ES_SOURCES, "es");
        let en = collect_strict_map(EN_SOURCES, "en");

        let es_keys: BTreeSet<&String> = es.keys().collect();
        let en_keys: BTreeSet<&String> = en.keys().collect();

        let missing_in_en: Vec<&&String> = es_keys.difference(&en_keys).collect();
        let missing_in_es: Vec<&&String> = en_keys.difference(&es_keys).collect();

        assert!(
            missing_in_en.is_empty(),
            "Claves faltantes en catálogo EN: {missing_in_en:?}"
        );
        assert!(
            missing_in_es.is_empty(),
            "Claves faltantes en catálogo ES: {missing_in_es:?}"
        );

        for (key, es_val) in &es {
            let en_val = &en[key];
            let es_ph = extract_placeholders(es_val);
            let en_ph = extract_placeholders(en_val);
            assert_eq!(
                es_ph, en_ph,
                "Placeholders distintos en clave '{key}': ES={es_ph:?} vs EN={en_ph:?}"
            );
        }
    }

    #[test]
    fn language_detection_and_formatting_work() {
        assert_eq!(Language::detect_from_locale_str("es_MX.UTF-8"), Language::Es);
        assert_eq!(Language::detect_from_locale_str("es_ES.UTF-8"), Language::Es);
        assert_eq!(Language::detect_from_locale_str("en_US.UTF-8"), Language::En);
        assert_eq!(Language::detect_from_locale_str("C"), Language::En);

        assert_eq!(Language::from_code("es_MX"), Some(Language::Es));
        assert_eq!(Language::from_code("en-US"), Some(Language::En));
        assert_eq!(LanguagePreference::from_code("system"), LanguagePreference::System);
        assert_eq!(LanguagePreference::from_code("es"), LanguagePreference::Es);
        assert_eq!(LanguagePreference::from_code("en"), LanguagePreference::En);

        assert_eq!(t_for(Language::Es, "common.cancel"), "Cancelar");
        assert_eq!(t_for(Language::En, "common.cancel"), "Cancel");
        assert_eq!(
            tf_for(Language::En, "common.language_active_notice", &[("lang", "English")]),
            "Active language: English"
        );
    }

    #[test]
    fn locale_config_roundtrip_on_temp_file() {
        let dir = std::env::temp_dir().join(format!("malus-i18n-test-{}", std::process::id()));
        let path = dir.join("locale.toml");
        let cfg = LocaleConfig {
            language: LanguagePreference::En,
        };
        cfg.save_to(&path).expect("save locale.toml");
        let loaded = LocaleConfig::load_from(&path);
        assert_eq!(loaded, cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn language_transition_flag_is_consumed_once() {
        std::env::set_var(LANGUAGE_TRANSITION_ENV, "1");
        assert!(consume_language_transition_flag());
        assert!(!consume_language_transition_flag());
    }
}
