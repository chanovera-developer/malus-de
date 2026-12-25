//! Orígenes de apps: los remotos de Flatpak y los repositorios de la distribución, y cómo añadir
//! otros. Los de APT y Pacman solo se enseñan: se configuran con sus archivos.
//!
//! Quien añade uno pega lo que tenga a mano —un `.flatpakrepo`, la dirección de un repositorio, un
//! `.repo`, un proyecto de COPR— y aquí se averigua qué es antes de tocar nada.

use crate::process::{self, Failure};
use crate::system::{self, Manager};
use crate::{apt, flatpak, http, pacman, rpm};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Flatpak { system: bool },
    Rpm { file: String },
    /// De APT o de Pacman.
    Listed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub title: String,
    pub url: String,
    pub kind: Kind,
    pub enabled: bool,
    pub signed: bool,
}

impl Source {
    /// Los repositorios de la propia distribución no se quitan desde aquí.
    pub fn removable(&self) -> bool {
        match &self.kind {
            Kind::Flatpak { .. } => true,
            Kind::Rpm { .. } => !is_distribution(&self.id),
            Kind::Listed => false,
        }
    }

    /// Si se puede encender y apagar desde aquí.
    pub fn switchable(&self) -> bool {
        self.kind != Kind::Listed
    }

    /// Los que solo sirven a quien desarrolla o prueba paquetes.
    pub fn is_technical(&self) -> bool {
        matches!(self.kind, Kind::Rpm { .. })
            && !self.enabled
            && ["-debuginfo", "-source", "-testing", "-debug", "-src"].iter().any(|s| self.id.contains(s))
    }
}

/// Repositorios que trae Fedora.
pub fn is_distribution(id: &str) -> bool {
    id == "fedora" || id == "updates" || id.starts_with("fedora-") || id.starts_with("updates-")
}

fn text_field(v: &serde_json::Value, key: &str) -> String {
    match &v[key] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => a.first().and_then(|x| x.as_str()).unwrap_or("").to_string(),
        _ => String::new(),
    }
}

fn parse_repos(json: &str) -> Vec<Source> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    list.iter()
        .filter_map(|v| {
            let id = text_field(v, "id");
            let url = ["base_url", "metalink", "mirrorlist"].map(|k| text_field(v, k)).into_iter().find(|u| !u.is_empty());
            (!id.is_empty()).then(|| Source {
                title: text_field(v, "name"),
                url: url.unwrap_or_default(),
                kind: Kind::Rpm { file: text_field(v, "repo_file_path") },
                enabled: v["is_enabled"].as_bool().unwrap_or(false),
                signed: v["pkg_gpgcheck"].as_bool().unwrap_or(true),
                id,
            })
        })
        .collect()
}

pub fn list() -> Vec<Source> {
    let mut all: Vec<Source> = flatpak::remotes()
        .into_iter()
        .map(|r| Source {
            id: r.name,
            title: r.title,
            url: r.url,
            kind: Kind::Flatpak { system: r.system },
            enabled: r.enabled,
            signed: r.signed,
        })
        .collect();
    all.extend(system_repos());
    all
}

/// Los de la distribución, con los de terceros por delante.
fn system_repos() -> Vec<Source> {
    let listed = |id: String, title: String, url: String, signed| Source { id, title, url, kind: Kind::Listed, enabled: true, signed };
    match system::manager() {
        Some(Manager::Dnf) => {
            let mut repos = process::output("/usr/bin/dnf5", &["-q", "repo", "info", "--all", "--json"]).map_or_else(|_| Vec::new(), |t| parse_repos(&t));
            repos.sort_by_key(|r| (is_distribution(&r.id), !r.enabled, r.title.to_lowercase()));
            repos
        }
        Some(Manager::Apt) => {
            let mut repos = apt::repos();
            repos.sort_by_key(|r| r.own);
            repos.into_iter().map(|r| listed(format!("{} {}", r.url, r.suite), format!("{} · {}", r.title, r.suite), r.url, r.signed)).collect()
        }
        Some(Manager::Pacman) => {
            let mut repos = pacman::repos();
            repos.sort_by_key(|r| r.own);
            repos.into_iter().map(|r| listed(r.id.clone(), r.id, r.url, r.signed)).collect()
        }
        None => Vec::new(),
    }
}

/// Repositorios de DNF en marcha que no son de Fedora.
pub fn third_party_repos() -> Vec<(String, String)> {
    process::output("/usr/bin/dnf5", &["-q", "repo", "list", "--enabled", "--json"])
        .map_or_else(|_| Vec::new(), |t| parse_repos(&t))
        .into_iter()
        .filter(|r| !is_distribution(&r.id))
        .map(|r| (r.id, r.title))
        .collect()
}

/// Lo que se va a añadir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// Archivo `.flatpakrepo`, ya en el equipo.
    FlatpakRepo { file: PathBuf },
    /// Repositorio OSTree sin archivo que lo describa.
    FlatpakUrl,
    /// Archivo `.repo`, ya en el equipo.
    RpmRepo { file: PathBuf },
    /// Dirección con `repodata/`. `key`: su clave, si la publica.
    RpmUrl { key: Option<String> },
    Copr { project: String },
    /// Una app suelta (`.flatpakref`), con su repositorio.
    FlatpakApp { file: PathBuf, app: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Identificador con el que se guardará.
    pub id: String,
    pub title: String,
    pub detail: String,
    pub url: String,
    pub signed: bool,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectError {
    /// No tiene forma de origen.
    NotASource,
    /// Existe, pero ahí no hay un repositorio.
    NothingThere,
    /// El proyecto de COPR no compila para esta versión.
    CoprWithoutBuilds,
    /// Es de Fedora, y este sistema es otro.
    OtherSystem,
    /// Solo se admite HTTPS.
    Insecure,
    Damaged,
    Network(String),
}

/// Archivo de claves (`[Sección]`, `clave=valor`).
fn sections(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = name.to_string();
            out.entry(current.clone()).or_default();
        } else if let Some((k, v)) = line.split_once('=').filter(|_| !line.starts_with(['#', ';'])) {
            out.entry(current.clone()).or_default().insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

/// Identificador a partir de un texto cualquiera.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches(['-', '.']).to_string()
}

fn stem(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    slug(name.rsplit_once('.').map_or(name, |(s, _)| s))
}

/// El servidor de una dirección, para nombrar los repositorios que no dicen cómo se llaman.
fn host(url: &str) -> &str {
    url.trim_start_matches("https://").split('/').next().unwrap_or("")
}

fn parse_flatpak_repo(text: &str, from: &str, file: &Path) -> Result<Found, DetectError> {
    let all = sections(text);
    let repo = all.get("Flatpak Repo").ok_or(DetectError::Damaged)?;
    let get = |k: &str| repo.get(k).cloned().unwrap_or_default();
    let url = get("Url");
    if url.is_empty() {
        return Err(DetectError::Damaged);
    }
    let mut id = stem(from);
    if id.is_empty() || id == "repo" || id == "index" {
        id = slug(&get("Title"));
    }
    if id.is_empty() {
        id = slug(host(&url));
    }
    Ok(Found {
        title: Some(get("Title")).filter(|t| !t.is_empty()).unwrap_or_else(|| id.clone()),
        detail: [get("Comment"), get("Description")].into_iter().find(|d| !d.is_empty()).unwrap_or_default(),
        signed: !get("GPGKey").is_empty(),
        what: What::FlatpakRepo { file: file.to_path_buf() },
        id,
        url,
    })
}

fn parse_flatpak_ref(text: &str, file: &Path) -> Result<Found, DetectError> {
    let all = sections(text);
    let app = all.get("Flatpak Ref").ok_or(DetectError::Damaged)?;
    let get = |k: &str| app.get(k).cloned().unwrap_or_default();
    let (name, url) = (get("Name"), get("Url"));
    if !flatpak::is_safe(&name) || url.is_empty() {
        return Err(DetectError::Damaged);
    }
    Ok(Found {
        id: Some(slug(&get("SuggestRemoteName"))).filter(|s| !s.is_empty()).unwrap_or_else(|| slug(host(&url))),
        title: Some(get("Title")).filter(|t| !t.is_empty()).unwrap_or_else(|| name.clone()),
        detail: [get("Comment"), get("Description")].into_iter().find(|d| !d.is_empty()).unwrap_or_default(),
        signed: !get("GPGKey").is_empty(),
        what: What::FlatpakApp { file: file.to_path_buf(), app: name },
        url,
    })
}

fn parse_rpm_repo(text: &str, file: &Path) -> Result<Found, DetectError> {
    let all = sections(text);
    let on = |s: &BTreeMap<String, String>, key: &str| matches!(s.get(key).map(|v| v.to_lowercase()).as_deref(), Some("1" | "yes" | "true" | "on"));
    let repos: Vec<_> = all
        .iter()
        .filter(|(id, s)| !id.is_empty() && *id != "main" && ["baseurl", "metalink", "mirrorlist"].iter().any(|k| s.contains_key(*k)))
        .collect();
    let (id, repo) = repos
        .iter()
        .find(|(_, s)| s.get("enabled").is_none() || on(s, "enabled"))
        .or(repos.first())
        .ok_or(DetectError::Damaged)?;
    let url = ["baseurl", "metalink", "mirrorlist"].iter().find_map(|k| repo.get(*k)).cloned().unwrap_or_default();
    Ok(Found {
        id: id.to_string(),
        title: repo.get("name").cloned().unwrap_or_else(|| id.to_string()),
        detail: String::new(),
        // Basta con que uno de los que se van a encender no compruebe firmas.
        signed: repos.iter().filter(|(_, s)| s.get("enabled").is_none() || on(s, "enabled")).all(|(_, s)| on(s, "gpgcheck")),
        url,
        what: What::RpmRepo { file: file.to_path_buf() },
    })
}

/// `usuario/proyecto`, `@grupo/proyecto`, `copr:usuario/proyecto` o la dirección del proyecto.
fn copr_project(input: &str) -> Option<String> {
    let rest = input
        .strip_prefix("https://copr.fedorainfracloud.org/coprs/")
        .or_else(|| input.strip_prefix("copr:"))
        .unwrap_or(input)
        .trim_end_matches('/');
    let mut parts = rest.split('/');
    let (mut owner, mut project) = (parts.next()?.to_string(), parts.next()?);
    if owner == "g" {
        // Los grupos salen como `g/grupo/proyecto`.
        owner = format!("@{project}");
        project = parts.next()?;
    } else if input == rest && parts.next().is_some() {
        return None;
    }
    let ok = |s: &str| !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c));
    (ok(owner.trim_start_matches('@')) && ok(project)).then(|| format!("{owner}/{project}"))
}

/// Versión de Fedora del equipo.
fn release() -> String {
    std::fs::read_to_string("/etc/os-release")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VERSION_ID="))
        .map(|v| v.trim_matches('"').to_string())
        .unwrap_or_default()
}

fn detect_copr(project: &str) -> Result<Found, DetectError> {
    let (owner, name) = project.split_once('/').ok_or(DetectError::NotASource)?;
    let owner = owner.replace('@', "%40");
    let json = http::get(&format!("https://copr.fedorainfracloud.org/api_3/project?ownername={owner}&projectname={name}"), 20)
        .map_err(|e| if e.contains("404") { DetectError::NothingThere } else { DetectError::Network(e) })?;
    let v: serde_json::Value = serde_json::from_slice(&json).map_err(|_| DetectError::Damaged)?;
    let chroot = format!("fedora-{}-{}", release(), flatpak::arch());
    if v["chroot_repos"].as_object().is_none_or(|c| !c.contains_key(&chroot)) {
        return Err(DetectError::CoprWithoutBuilds);
    }
    Ok(Found {
        id: format!("copr:copr.fedorainfracloud.org:{}:{name}", owner.replace("%40", "group_")),
        title: project.to_string(),
        detail: crate::text::squash(v["description"].as_str().unwrap_or("")),
        url: format!("https://copr.fedorainfracloud.org/coprs/{}/", project.replace('@', "g/")),
        signed: true,
        what: What::Copr { project: project.to_string() },
    })
}

/// Qué es lo que ha pegado el usuario. Consulta la red; no cambia nada.
pub fn detect(input: &str) -> Result<Found, DetectError> {
    let found = look(input)?;
    let rpm = matches!(found.what, What::RpmRepo { .. } | What::RpmUrl { .. } | What::Copr { .. });
    if rpm && system::manager() != Some(Manager::Dnf) { Err(DetectError::OtherSystem) } else { Ok(found) }
}

fn look(input: &str) -> Result<Found, DetectError> {
    let input = input.trim().trim_matches(['"', '\'', '<', '>']);
    let input = input.strip_prefix("flatpak+").unwrap_or(input);
    if input.starts_with("http://") {
        return Err(DetectError::Insecure);
    }
    if let Some(project) = copr_project(input) {
        // COPR solo compila para Fedora: no hace falta preguntarle.
        return if system::manager() == Some(Manager::Dnf) { detect_copr(&project) } else { Err(DetectError::OtherSystem) };
    }
    let local = input.strip_prefix("file://").unwrap_or(input);
    if local.starts_with('/') {
        return read_file(Path::new(local), local);
    }
    if !http::is_url(input) {
        return Err(DetectError::NotASource);
    }
    let name = input.split(['?', '#']).next().unwrap_or(input);
    if let Some(ext) = ["flatpakrepo", "flatpakref", "repo"].into_iter().find(|e| name.ends_with(&format!(".{e}"))) {
        let to = crate::cache_dir().join("incoming").join(format!("{}.{ext}", stem(input)));
        let _ = std::fs::remove_file(&to);
        http::download(input, &to, 30).map_err(|e| if e.contains("404") { DetectError::NothingThere } else { DetectError::Network(e) })?;
        return read_file(&to, input);
    }
    detect_repository(input.trim_end_matches('/'))
}

fn read_file(file: &Path, from: &str) -> Result<Found, DetectError> {
    if std::fs::metadata(file).map_err(|_| DetectError::NothingThere)?.len() > 1 << 20 {
        return Err(DetectError::Damaged);
    }
    let text = std::fs::read_to_string(file).map_err(|_| DetectError::Damaged)?;
    match file.extension().and_then(|e| e.to_str()) {
        Some("flatpakrepo") => parse_flatpak_repo(&text, from, file),
        Some("flatpakref") => parse_flatpak_ref(&text, file),
        Some("repo") => parse_rpm_repo(&text, file),
        _ => Err(DetectError::NotASource),
    }
}

/// Una dirección sin extensión: se mira si detrás hay un repositorio de Flatpak o de RPM.
fn detect_repository(url: &str) -> Result<Found, DetectError> {
    let id = slug(url.trim_start_matches("https://"));
    let found = |signed, what| Found { id: id.clone(), title: host(url).to_string(), detail: String::new(), url: url.to_string(), signed, what };
    if http::exists(&format!("{url}/repodata/repomd.xml")) {
        let key = format!("{url}/repodata/repomd.xml.key");
        let key = http::exists(&key).then_some(key);
        return Ok(found(key.is_some(), What::RpmUrl { key }));
    }
    match http::get(&format!("{url}/config"), 15) {
        Ok(c) if String::from_utf8_lossy(&c).contains("repo_version") => Ok(found(false, What::FlatpakUrl)),
        // El servidor no contestó: no se sabe qué hay.
        Err(e) if !e.contains("returned error") => Err(DetectError::Network(e)),
        _ => Err(DetectError::NothingThere),
    }
}

fn failed(e: String) -> Failure {
    Failure::Other(e)
}

/// Añade lo que [`detect`] encontró. Lo de Flatpak queda para el usuario y no pide contraseña.
pub fn add(found: &Found) -> Result<(), Failure> {
    let path = |file: &Path| file.to_string_lossy().into_owned();
    match &found.what {
        What::FlatpakRepo { file } => flatpak::add_remote(&found.id, &path(file), found.signed).map_err(failed),
        What::FlatpakUrl => flatpak::add_remote(&found.id, &found.url, found.signed).map_err(failed),
        What::FlatpakApp { .. } => Err(failed("es una app, no un origen".into())),
        What::Copr { project } => rpm::configure(&["-y", "copr", "enable", project]),
        What::RpmRepo { file } => {
            let file = std::fs::canonicalize(file).map_err(|e| failed(e.to_string()))?;
            rpm::configure(&["config-manager", "addrepo", &format!("--from-repofile={}", path(&file))])
        }
        What::RpmUrl { key } => {
            let mut args = vec![
                "config-manager".to_string(),
                "addrepo".into(),
                format!("--id={}", found.id),
                format!("--set=name={}", found.title),
                format!("--set=baseurl={}", found.url),
                "--set=enabled=1".into(),
            ];
            match key {
                Some(key) => args.extend(["--set=gpgcheck=1".into(), format!("--set=gpgkey={key}")]),
                None => args.push("--set=gpgcheck=0".into()),
            }
            rpm::configure(&args.iter().map(String::as_str).collect::<Vec<_>>())
        }
    }
}

fn remote_of(source: &Source) -> flatpak::Remote {
    flatpak::Remote {
        name: source.id.clone(),
        title: source.title.clone(),
        url: source.url.clone(),
        system: matches!(source.kind, Kind::Flatpak { system: true }),
        enabled: source.enabled,
        signed: source.signed,
    }
}

pub fn set_enabled(source: &Source, enabled: bool) -> Result<(), Failure> {
    match source.kind {
        Kind::Flatpak { .. } => flatpak::set_remote_enabled(&remote_of(source), enabled).map_err(failed),
        Kind::Rpm { .. } if system::is_safe(&source.id) => {
            rpm::configure(&["config-manager", "setopt", &format!("{}.enabled={}", source.id, u8::from(enabled))])
        }
        Kind::Rpm { .. } => Err(failed(format!("nombre no válido: {}", source.id))),
        Kind::Listed => Err(failed("se configura con el gestor de paquetes".into())),
    }
}

/// Quita un origen. Las apps que vinieron de él se quedan, sin más actualizaciones.
pub fn remove(source: &Source) -> Result<(), Failure> {
    match &source.kind {
        Kind::Listed => Err(failed("se configura con el gestor de paquetes".into())),
        Kind::Flatpak { .. } => flatpak::remove_remote(&remote_of(source)).map_err(failed),
        Kind::Rpm { file } => {
            if let Some((owner, project)) = source.id.strip_prefix("copr:copr.fedorainfracloud.org:").and_then(|p| p.split_once(':')) {
                let owner = owner.strip_prefix("group_").map_or(owner.to_string(), |g| format!("@{g}"));
                return rpm::configure(&["-y", "copr", "remove", &format!("{owner}/{project}")]);
            }
            let path = Path::new(file);
            let clean = path.parent() == Some(Path::new("/etc/yum.repos.d")) && path.extension().is_some_and(|e| e == "repo");
            if !clean || is_distribution(&source.id) {
                return Err(failed(format!("no se puede quitar {file}")));
            }
            process::run(
                "pkexec",
                &["--disable-internal-agent", "/usr/bin/rm", "-f", "--", file].map(String::from),
                &process::Cancel::default(),
                |_| {},
            )
        }
    }
}

/// Orígenes conocidos que se ofrecen a quien no los tiene.
pub const SUGGESTED: [(&str, &str); 4] = [
    ("Flathub", flatpak::FLATHUB),
    ("Flathub Beta", "https://flathub.org/beta-repo/flathub-beta.flatpakrepo"),
    ("elementary AppCenter", "https://flatpak.elementary.io/repo.flatpakrepo"),
    ("GNOME Nightly", "https://nightly.gnome.org/gnome-nightly.flatpakrepo"),
];

/// Dirección del repositorio de cada sugerencia, para saber si ya está.
pub fn has_suggested(sources: &[Source], url: &str) -> bool {
    let host_of = |u: &str| host(u).to_string();
    let path = match url {
        flatpak::FLATHUB => "https://dl.flathub.org/repo",
        u if u.contains("beta-repo") => "https://flathub.org/beta-repo",
        u => return sources.iter().any(|s| matches!(s.kind, Kind::Flatpak { .. }) && host_of(&s.url) == host_of(u)),
    };
    sources.iter().any(|s| s.url.trim_end_matches('/').contains(path.trim_start_matches("https://")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copr_projects_in_every_form() {
        for (input, want) in [
            ("atim/starship", Some("atim/starship")),
            ("@kdesig/kde", Some("@kdesig/kde")),
            ("copr:a/b", Some("a/b")),
            ("https://copr.fedorainfracloud.org/coprs/atim/starship/", Some("atim/starship")),
            ("https://copr.fedorainfracloud.org/coprs/g/kdesig/kde/", Some("@kdesig/kde")),
            ("https://flathub.org/x", None),
            ("/home/x", None),
            ("a/b/c", None),
            ("a b/c", None),
            ("-y/x", None),
            ("firefox", None),
        ] {
            assert_eq!(copr_project(input).as_deref(), want, "{input}");
        }
    }

    #[test]
    fn describes_the_files() {
        let f = Path::new("/x/y.repo");
        let r = parse_flatpak_repo("[Flatpak Repo]\nTitle=GNOME Nightly\nUrl=https://n.gnome.org/repo/\nGPGKey=abc=\n", "https://a/gnome-nightly.flatpakrepo", f).unwrap();
        assert_eq!((r.id.as_str(), r.title.as_str(), r.signed), ("gnome-nightly", "GNOME Nightly", true));
        // Un archivo llamado «repo» no sirve de nombre.
        let r = parse_flatpak_repo("[Flatpak Repo]\nTitle=App Center\nUrl=https://e/\n", "https://e/repo.flatpakrepo", f).unwrap();
        assert_eq!((r.id.as_str(), r.signed), ("app-center", false));
        assert_eq!(parse_flatpak_repo("<html>", "x", f), Err(DetectError::Damaged));

        let docker = "[docker-stable]\nname=Docker CE\nbaseurl=https://d/$releasever\nenabled=1\ngpgcheck=1\n[docker-test]\nname=T\nbaseurl=https://t\nenabled=0\ngpgcheck=0\n";
        let r = parse_rpm_repo(docker, f).unwrap();
        assert_eq!((r.id.as_str(), r.title.as_str(), r.signed), ("docker-stable", "Docker CE", true));
        assert!(!parse_rpm_repo("[a]\nbaseurl=https://d\n", f).unwrap().signed);
        assert_eq!(parse_rpm_repo("[main]\nx=1\n", f), Err(DetectError::Damaged));

        let r = parse_flatpak_ref("[Flatpak Ref]\nName=org.a.B\nTitle=B\nUrl=https://dl.flathub.org/repo/\nSuggestRemoteName=flathub\nGPGKey=x\n", f).unwrap();
        assert_eq!((r.id.as_str(), &r.what), ("flathub", &What::FlatpakApp { file: f.into(), app: "org.a.B".into() }));
        assert!(parse_flatpak_ref("[Flatpak Ref]\nName=--system\nUrl=https://x\n", f).is_err());
    }

    #[test]
    fn refuses_what_is_not_a_source() {
        assert_eq!(detect("http://a.org/x.repo"), Err(DetectError::Insecure));
        assert_eq!(detect("cualquier cosa"), Err(DetectError::NotASource));
        assert_eq!(detect("/no/existe.repo"), Err(DetectError::NothingThere));
        assert_eq!(slug("d.b/Fedora 45/"), "d.b-fedora-45");
    }

    #[test]
    fn repositories_of_the_distribution_stay() {
        let json = r#"[{"id":"fedora","name":"Fedora","is_enabled":true,"metalink":"https://m"},
            {"id":"brave-browser","name":"Brave","is_enabled":true,"base_url":["https://b"],"pkg_gpgcheck":true,"repo_file_path":"/etc/yum.repos.d/b.repo"},
            {"id":"updates-debuginfo","name":"D","is_enabled":false}]"#;
        let r = parse_repos(json);
        assert_eq!(r.iter().map(Source::removable).collect::<Vec<_>>(), [false, true, false]);
        assert_eq!((r[0].url.as_str(), r[1].url.as_str()), ("https://m", "https://b"));
        assert!(r[2].is_technical() && !r[1].is_technical());
    }

    /// Con red: `cargo test -p malus-de-store -- --ignored detects_real`.
    #[test]
    #[ignore]
    fn detects_real_sources() {
        for (input, id) in [
            ("https://dl.flathub.org/repo/flathub.flatpakrepo", "flathub"),
            ("https://nightly.gnome.org/gnome-nightly.flatpakrepo", "gnome-nightly"),
            ("https://dl.flathub.org/repo/", "dl.flathub.org-repo"),
            ("https://download.docker.com/linux/fedora/docker-ce.repo", "docker-ce-stable"),
            ("https://brave-browser-rpm-release.s3.brave.com/x86_64", "brave-browser-rpm-release.s3.brave.com-x86_64"),
            ("atim/starship", "copr:copr.fedorainfracloud.org:atim:starship"),
        ] {
            let found = detect(input);
            println!("{input}\n  {found:?}");
            assert_eq!(found.map(|f| f.id).as_deref(), Ok(id));
        }
    }
}
