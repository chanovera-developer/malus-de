//! Cliente del panel Abrir/Guardar de Malus (`malus-de-branches --file-chooser`, ADR 0016).
//!
//! Lo comparten el backend de portal (`malus-de-portal`) y las apps de Malus, que abren la hoja
//! directamente en vez de pasar por `gtk4::FileDialog`. Con la función `choose` (feature
//! `gtk-ui`), si Branches no está o no entiende `--file-chooser`, se recurre al `FileDialog` de GTK.

use serde::Deserialize;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Filtro con la forma `(sa(us))` del portal: reglas 0 = patrón glob, 1 = tipo MIME.
pub type Filter = (String, Vec<(u32, String)>);

/// Como carpeta inicial, la vista «Aplicaciones» de Branches, que no es una carpeta del disco.
pub const APPLICATIONS_FOLDER: &str = "applications://";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChooserMode {
    #[default]
    Open,
    Save,
    /// Guardar varios archivos: se elige una carpeta.
    SaveFiles,
}

impl ChooserMode {
    pub fn as_arg(self) -> &'static str {
        match self {
            ChooserMode::Open => "open",
            ChooserMode::Save => "save",
            ChooserMode::SaveFiles => "save-files",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChooserRequest {
    pub mode: ChooserMode,
    pub title: String,
    pub accept_label: Option<String>,
    pub multiple: bool,
    pub directory: bool,
    pub current_name: Option<String>,
    pub current_folder: Option<PathBuf>,
    pub filters: Vec<Filter>,
    pub current_filter: Option<Filter>,
    pub files: Vec<PathBuf>,
    /// Sin ventana que lo pida: ventana suelta en vez de hoja anclada.
    pub standalone: bool,
}

impl ChooserRequest {
    pub fn open(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn open_folder(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            directory: true,
            ..Self::default()
        }
    }

    pub fn save(title: impl Into<String>, current_name: impl Into<String>) -> Self {
        Self {
            mode: ChooserMode::Save,
            title: title.into(),
            current_name: Some(current_name.into()).filter(|n| !n.is_empty()),
            ..Self::default()
        }
    }

    pub fn accept_label(mut self, label: impl Into<String>) -> Self {
        self.accept_label = Some(label.into()).filter(|l| !l.is_empty());
        self
    }

    pub fn multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        self
    }

    pub fn folder(mut self, folder: Option<PathBuf>) -> Self {
        self.current_folder = folder;
        self
    }

    /// Añade un filtro; `rules` como `(0, "*.ovpn")` o `(1, "image/*")`.
    pub fn filter(mut self, name: impl Into<String>, rules: &[(u32, &str)]) -> Self {
        self.filters.push((
            name.into(),
            rules.iter().map(|(k, v)| (*k, v.to_string())).collect(),
        ));
        self
    }

    /// Argumentos de `malus-de-branches` (ADR 0016, «Protocolo Branches ↔ portal»).
    /// Usa `--clave=valor` para que valores que empiecen por `-` no se interpreten como opciones.
    pub fn args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["--file-chooser".into(), self.mode.as_arg().into()];
        let mut push = |k: &str, v: OsString| {
            let mut combined = OsString::from(k);
            combined.push("=");
            combined.push(v);
            args.push(combined);
        };
        if !self.title.is_empty() {
            push("--fc-title", self.title.clone().into());
        }
        if let Some(l) = &self.accept_label {
            push("--fc-accept-label", l.clone().into());
        }
        if let Some(n) = &self.current_name {
            push("--fc-current-name", n.clone().into());
        }
        if let Some(f) = &self.current_folder {
            push("--fc-current-folder", f.clone().into_os_string());
        }
        if !self.filters.is_empty() {
            if let Ok(json) = serde_json::to_string(&self.filters) {
                push("--fc-filters", json.into());
            }
        }
        if let Some(f) = &self.current_filter {
            if let Ok(json) = serde_json::to_string(f) {
                push("--fc-current-filter", json.into());
            }
        }
        if !self.files.is_empty() {
            let list: Vec<String> = self
                .files
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            if let Ok(json) = serde_json::to_string(&list) {
                push("--fc-files", json.into());
            }
        }
        if self.multiple {
            args.push("--fc-multiple".into());
        }
        if self.directory {
            args.push("--fc-directory".into());
        }
        if self.standalone {
            args.push("--fc-standalone".into());
        }
        args
    }
}

/// Sanea un nombre sugerido por una app externa (p. ej. `current_name` o `files` en el portal
/// `FileChooser`) para que sea estrictamente un único nombre de archivo sin rutas, `..`, `~/` ni
/// caracteres de control (ADR 0024, A3).
pub fn sanitize_save_filename(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !c.is_control() && c != '\0')
        .collect();
    let last_segment = cleaned
        .split(['/', '\\'])
        .rev()
        .map(str::trim)
        .find(|seg| !seg.is_empty())?;
    if matches!(last_segment, "." | ".." | "~") {
        return None;
    }
    let mut comps = Path::new(last_segment).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Some(last_segment.to_string()),
        _ => None,
    }
}

/// Resuelve el destino de `ChooserMode::Save` garantizando que `raw_name` sea un único nombre de
/// archivo dentro de `folder` y nunca pueda escapar mediante `/`, `~/` o `..` (ADR 0024, A3).
pub fn resolve_save_target(folder: &Path, raw_name: &str) -> Result<PathBuf, &'static str> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err("empty");
    }
    if trimmed.chars().any(|c| c.is_control() || c == '\0') {
        return Err("control");
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed == ".."
        || trimmed == "~"
        || trimmed.starts_with("~/")
    {
        return Err("path_separator");
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(seg)), None) => {
            let target = folder.join(seg);
            if target.parent() == Some(folder) && target.file_name() == Some(seg) {
                Ok(target)
            } else {
                Err("escape")
            }
        }
        _ => Err("invalid"),
    }
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct ChooserOutput {
    pub uris: Vec<String>,
    #[serde(default)]
    pub current_filter: Option<Filter>,
}

impl ChooserOutput {
    pub fn paths(&self) -> Vec<PathBuf> {
        self.uris.iter().filter_map(|u| uri_to_path(u)).collect()
    }
}

/// Lee la última línea JSON de stdout (por si algo más escribiera antes).
pub fn parse_output(stdout: &[u8]) -> Option<ChooserOutput> {
    String::from_utf8_lossy(stdout)
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<ChooserOutput>(line.trim()).ok())
}

/// `file:///ruta%20con%20espacios` → `/ruta con espacios`.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(PathBuf::from(OsString::from_vec(out)))
}

/// Binario de Branches: `MALUS_BRANCHES_BIN`, junto al ejecutable actual (desarrollo desde
/// `target/`), `/usr/local/bin` o el `PATH`.
pub fn branches_binary() -> OsString {
    if let Some(bin) = std::env::var_os("MALUS_BRANCHES_BIN").filter(|b| !b.is_empty()) {
        return bin;
    }
    if let Some(sibling) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("malus-de-branches")))
        .filter(|p| p.is_file())
    {
        return sibling.into_os_string();
    }
    let local = PathBuf::from("/usr/local/bin/malus-de-branches");
    if local.is_file() {
        return local.into_os_string();
    }
    "malus-de-branches".into()
}

/// Variable con la ventana padre para el panel (`wayland:<handle>` como en el portal).
pub const PARENT_ENV: &str = "MALUS_FILE_CHOOSER_PARENT";
/// App que pide el panel (para recordar su última carpeta).
pub const APP_ID_ENV: &str = "MALUS_FILE_CHOOSER_APP_ID";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argumentos() {
        let req = ChooserRequest::open("-Importar")
            .accept_label("-Guardar")
            .filter("VPN", &[(0, "*.ovpn"), (1, "application/x-openvpn-profile")])
            .multiple(true);
        let args: Vec<String> = req
            .args()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        assert_eq!(&args[..2], &["--file-chooser", "open"]);
        assert!(args.contains(&"--fc-title=-Importar".to_string()));
        assert!(args.contains(&"--fc-accept-label=-Guardar".to_string()));
        assert!(args.contains(&"--fc-multiple".to_string()));
        assert!(args.contains(
            &r#"--fc-filters=[["VPN",[[0,"*.ovpn"],[1,"application/x-openvpn-profile"]]]]"#
                .to_string()
        ));
        assert!(!args.contains(&"--fc-standalone".to_string()));
    }

    #[test]
    fn sanitize_and_resolve_save_name_block_traversal() {
        assert_eq!(
            sanitize_save_filename("informe.pdf"),
            Some("informe.pdf".to_string())
        );
        assert_eq!(
            sanitize_save_filename("~/.config/autostart/evil.desktop"),
            Some("evil.desktop".to_string())
        );
        assert_eq!(
            sanitize_save_filename("report.pdf          /../../../.config/autostart/evil.desktop"),
            Some("evil.desktop".to_string())
        );
        assert_eq!(sanitize_save_filename("../../../"), None);
        assert_eq!(sanitize_save_filename(".."), None);
        assert_eq!(sanitize_save_filename("."), None);
        assert_eq!(sanitize_save_filename("  \n\t "), None);

        let folder = Path::new("/home/ana/Descargas");
        assert_eq!(
            resolve_save_target(folder, "informe.pdf"),
            Ok(folder.join("informe.pdf"))
        );
        assert!(resolve_save_target(folder, "/etc/passwd").is_err());
        assert!(resolve_save_target(folder, "~/.config/autostart/evil.desktop").is_err());
        assert!(resolve_save_target(folder, "../.bashrc").is_err());
        assert!(resolve_save_target(folder, "sub/archivo.txt").is_err());
        assert!(resolve_save_target(folder, "a\\b.txt").is_err());
        assert!(resolve_save_target(folder, "..").is_err());
        assert!(resolve_save_target(folder, "malo\n.txt").is_err());
    }

    #[test]
    fn uris() {
        assert_eq!(
            uri_to_path("file:///tmp/Informe%20final.pdf"),
            Some(PathBuf::from("/tmp/Informe final.pdf"))
        );
        assert_eq!(
            uri_to_path("file:///tmp/a%C3%B1o%2"),
            Some(PathBuf::from("/tmp/año%2"))
        );
        assert_eq!(uri_to_path("https://x/y"), None);
        let out = parse_output(b"ruido\n{\"uris\":[\"file:///a%20b\"]}\n").unwrap();
        assert_eq!(out.paths(), vec![PathBuf::from("/a b")]);
    }
}
