//! El catálogo de la Tienda: junta lo que publican todos los orígenes, con una sola ficha por app
//! aunque la ofrezcan varios.

use crate::appstream::{self, Component, Icon, Languages, UrlKind};
use crate::text::{fold, squash};
use crate::system::{self, Manager};
use crate::{apt, dep11, flatpak, http, pacman, process};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const DAY: u64 = 86_400;

/// Con qué se instala.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Package {
    /// `reference`: `id/arquitectura/rama`.
    Flatpak { remote: String, system: bool, reference: String },
    /// Un paquete de la distribución.
    System { name: String },
}

/// Una forma de conseguir la app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub package: Package,
    /// Nombre del origen, tal como se le enseña al usuario.
    pub origin: String,
    pub version: String,
}

/// De dónde sale el icono, por orden de preferencia.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IconSource {
    pub files: Vec<PathBuf>,
    pub url: Option<String>,
    /// Nombre en el tema de iconos.
    pub named: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct App {
    pub info: Component,
    pub icon: IconSource,
    pub offers: Vec<Offer>,
    /// Instante de la última versión.
    pub updated: i64,
    search: SearchText,
}

#[derive(Debug, Clone, Default)]
struct SearchText {
    name: String,
    words: String,
    summary: String,
}

impl App {
    fn new(info: Component, icon: IconSource, offers: Vec<Offer>) -> Self {
        let search = SearchText {
            name: fold(&info.name),
            words: fold(&format!("{} {} {}", info.keywords.join(" "), info.developer, info.id.replace('.', " "))),
            summary: fold(&info.summary),
        };
        let updated = info.releases.first().map_or(0, |r| r.timestamp);
        Self { info, icon, offers, updated, search }
    }

    /// Un complemento, visto como una app: se instala y se quita igual.
    pub fn from_addon(addon: &Addon) -> Self {
        let info = Component {
            kind: "addon".into(),
            id: addon.id.clone(),
            name: addon.name.clone(),
            summary: addon.summary.clone(),
            ..Default::default()
        };
        Self::new(info, IconSource::default(), vec![addon.offer.clone()])
    }

    pub fn id(&self) -> &str {
        &self.info.id
    }

    /// Lo bien que responde a una búsqueda ya normalizada; `None` si le falta alguna palabra.
    fn score(&self, words: &[&str], whole: &str) -> Option<u32> {
        let s = &self.search;
        let mut total = 0;
        for w in words {
            total += if s.name.split(|c: char| !c.is_alphanumeric()).any(|n| n.trim_end_matches('s') == w.trim_end_matches('s')) {
                60
            } else if s.name.split(|c: char| !c.is_alphanumeric()).any(|n| n.starts_with(w)) {
                40
            } else if s.name.contains(w) {
                25
            } else if s.words.split(|c: char| !c.is_alphanumeric()).any(|n| n.starts_with(w)) {
                12
            } else if s.summary.split(|c: char| !c.is_alphanumeric()).any(|n| n.starts_with(w)) {
                6
            } else {
                return None;
            };
        }
        total /= words.len().max(1) as u32;
        if s.name == whole {
            total += 200;
        } else if s.name.starts_with(whole) {
            total += 60;
        }
        Some(total)
    }
}

/// Las palabras de una búsqueda ya normalizada, sin las que no dicen nada y en singular, para que
/// «editor de fotos» encuentre «foto» y «fotografía».
fn search_words(query: &str) -> Vec<&str> {
    const EMPTY: [&str; 16] = ["de", "del", "la", "el", "los", "las", "para", "con", "un", "una", "y", "of", "the", "for", "and", "to"];
    let all: Vec<&str> = query.split_whitespace().collect();
    let mut words: Vec<&str> = all.iter().copied().filter(|w| !EMPTY.contains(w)).collect();
    if words.is_empty() {
        words = all;
    }
    words.into_iter().map(|w| if w.len() > 4 { w.strip_suffix('s').unwrap_or(w) } else { w }).collect()
}

/// Las categorías de la Tienda, con las de escritorio que reúne cada una. El orden es el de la
/// comprobación: las concretas van antes que las generales.
pub const CATEGORIES: [(&str, &str, &[&str]); 14] = [
    ("game", "store-game-symbolic", &["Game"]),
    ("finance", "store-finance-symbolic", &["Finance"]),
    ("health", "store-health-symbolic", &["MedicalSoftware", "Sports"]),
    ("chat", "store-chat-symbolic", &["Chat", "InstantMessaging", "IRCClient", "VideoConference", "Telephony", "Email", "ContactManagement"]),
    ("development", "store-code-symbolic", &["Development"]),
    ("graphics", "store-image-symbolic", &["Graphics"]),
    ("video", "store-video-symbolic", &["Video", "TV", "AudioVideoEditing"]),
    ("audio", "store-audio-symbolic", &["Audio", "Music", "AudioVideo"]),
    ("education", "store-education-symbolic", &["Education"]),
    ("science", "store-science-symbolic", &["Science"]),
    ("office", "store-office-symbolic", &["Office"]),
    ("internet", "store-internet-symbolic", &["Network"]),
    ("system", "store-system-symbolic", &["System", "Settings"]),
    ("utility", "store-utility-symbolic", &["Utility", "Core"]),
];

/// Las secciones de la barra lateral y los estantes de cada una: identificador, categorías de
/// escritorio que valen y categorías que descartan.
pub type Shelf = (&'static str, &'static [&'static str], &'static [&'static str]);

pub const CREATE: [Shelf; 6] = [
    ("draw", &["2DGraphics", "RasterGraphics", "VectorGraphics"], &["Photography", "Viewer", "Game"]),
    ("photo", &["Photography"], &[]),
    ("video", &["AudioVideoEditing", "Recorder"], &["Game"]),
    ("music", &["Midi", "Sequencer", "Mixer", "Music"], &["Player", "Game"]),
    ("3d", &["3DGraphics"], &["Game"]),
    ("write", &["Publishing", "WordProcessor"], &[]),
];

pub const WORK: [Shelf; 6] = [
    ("office", &["WordProcessor", "Spreadsheet", "Presentation", "Office"], &["Finance", "Calendar", "ProjectManagement", "Email", "Game", "ContactManagement", "Dictionary"]),
    ("mail", &["Email", "Calendar", "ContactManagement"], &[]),
    ("meet", &["Chat", "InstantMessaging", "VideoConference", "Telephony"], &["Game"]),
    ("projects", &["ProjectManagement"], &[]),
    ("finance", &["Finance"], &[]),
    ("files", &["FileTransfer", "FileTools", "Archiving"], &["Development"]),
];

pub const PLAY: [Shelf; 8] = [
    ("action", &["ActionGame", "Shooter"], &["Emulator"]),
    ("adventure", &["AdventureGame", "RolePlaying"], &["Emulator"]),
    ("arcade", &["ArcadeGame"], &["Emulator"]),
    ("strategy", &["StrategyGame", "Simulation"], &["Emulator"]),
    ("board", &["BoardGame", "CardGame", "BlocksGame"], &["Emulator"]),
    ("logic", &["LogicGame"], &["Emulator"]),
    ("kids", &["KidsGame"], &["Emulator"]),
    ("emulator", &["Emulator"], &[]),
];

pub const DEVELOP: [Shelf; 6] = [
    ("ide", &["IDE", "GUIDesigner"], &[]),
    ("web", &["WebDevelopment"], &["IDE"]),
    ("git", &["RevisionControl"], &["IDE"]),
    ("data", &["Database"], &["IDE"]),
    ("debug", &["Debugger", "Profiling", "Building"], &["IDE"]),
    ("terminal", &["TerminalEmulator", "ConsoleOnly"], &[]),
];

impl App {
    pub fn is_any(&self, wanted: &[&str]) -> bool {
        self.info.categories.iter().any(|c| wanted.contains(&c.as_str()))
    }

    /// Su categoría principal, si es de alguna.
    pub fn category(&self) -> Option<&'static str> {
        CATEGORIES.iter().find(|(_, _, m)| self.is_any(m)).map(|(id, _, _)| *id)
    }

    /// La página del proyecto.
    pub fn url(&self, kind: UrlKind) -> Option<&str> {
        self.info.urls.iter().find(|(k, _)| *k == kind).map(|(_, u)| u.as_str())
    }

    /// El archivo `.desktop` con el que se abre, según con qué se haya instalado.
    pub fn desktop_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.info.launchable.iter().cloned().collect();
        ids.push(format!("{}.desktop", self.info.id));
        ids.extend(self.info.aliases.iter().map(|a| format!("{a}.desktop")));
        ids
    }
}

/// Un complemento de una app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addon {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub offer: Offer,
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub apps: Vec<Arc<App>>,
    index: HashMap<String, usize>,
    addons: HashMap<String, Vec<Addon>>,
}

/// Un archivo de catálogo y cómo se instala lo que trae.
struct Feed {
    file: PathBuf,
    icons: Vec<PathBuf>,
    origin: String,
    /// Remoto de Flatpak y si es del sistema; `None` para los paquetes de la distribución.
    remote: Option<(String, bool)>,
}

/// Todos los catálogos que hay en el equipo.
fn feeds() -> Vec<Feed> {
    let mut out = Vec::new();
    let remotes: Vec<_> = flatpak::remotes().into_iter().filter(|r| r.enabled).collect();
    for r in &remotes {
        let dir = r.appstream_dir();
        // El catálogo de Flathub que se bajó sin Flatpak vale hasta que Flatpak traiga el suyo.
        let own = ["appstream.xml.gz", "appstream.xml"].iter().map(|n| dir.join(n)).find(|p| p.exists());
        let file = own.or_else(|| r.is_flathub().then(preview_file).filter(|p| p.exists()));
        if let Some(file) = file {
            let icons = vec![dir.join("icons/128x128"), dir.join("icons/64x64")];
            out.push(Feed { file, icons, origin: r.title.clone(), remote: Some((r.name.clone(), r.system)) });
        }
    }
    if !remotes.iter().any(|r| r.is_flathub()) && !flathub_disabled() && preview_file().exists() {
        out.push(Feed { file: preview_file(), icons: Vec::new(), origin: "Flathub".into(), remote: Some(("flathub".into(), false)) });
    }
    out.extend(system_feeds());
    out
}

/// Los catálogos de la distribución. Sin un gestor que se conozca no hay con qué instalar lo que
/// ofrecen, así que no se enseñan.
fn system_feeds() -> Vec<Feed> {
    let Some(manager) = system::manager() else { return Vec::new() };
    let mut out = Vec::new();
    if manager == Manager::Apt {
        let mut files = apt::catalogs();
        if files.is_empty() {
            files = ["/var/lib/swcatalog/yaml", "/var/cache/swcatalog/yaml", "/var/lib/app-info/yaml"].iter().flat_map(|d| files_in(Path::new(d))).collect();
        }
        // El origen lo dice el propio catálogo.
        out.extend(files.into_iter().map(|file| Feed { file, icons: apt::icon_dirs(), origin: String::new(), remote: None }));
    }
    let mut seen = HashSet::new();
    for root in swcatalog_roots() {
        for file in files_in(&root.join("xml")) {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".xml.gz").or(name.strip_suffix(".xml")) else { continue };
            if !seen.insert(stem.to_string()) {
                continue;
            }
            // En Fedora la carpeta de iconos se llama como el archivo; en Arch, como el origen.
            let folders = [Some(stem.to_string()), appstream::origin(&file)];
            let icons = folders.into_iter().flatten().flat_map(|f| ["128x128", "64x64"].map(|size| root.join("icons").join(&f).join(size))).collect();
            out.push(Feed { icons, origin: origin_name(manager, stem), remote: None, file });
        }
    }
    out
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    files
}

/// Cómo se llama ante el usuario el origen de un catálogo.
fn origin_name(manager: Manager, id: &str) -> String {
    let own = match manager {
        Manager::Dnf => id.starts_with("fedora"),
        Manager::Apt => system::is_own_origin(id),
        Manager::Pacman => ["core", "extra", "multilib", "community"].contains(&id),
    };
    if own { system::distribution().to_string() } else { id.to_string() }
}

/// Con Flatpak y el remoto de Flathub apagado, el usuario no quiere verlo.
fn flathub_disabled() -> bool {
    flatpak::remotes().iter().any(|r| r.is_flathub() && !r.enabled)
}

fn preview_file() -> PathBuf {
    crate::cache_dir().join("flathub.xml.gz")
}

/// El catálogo de la distribución que se descargó aquí.
fn system_dir() -> PathBuf {
    crate::cache_dir().join(if system::manager() == Some(Manager::Pacman) { "arch" } else { "fedora" })
}

/// Carpetas con catálogos de paquetes: los del sistema y, si no hay, el que se bajó aquí.
fn swcatalog_roots() -> Vec<PathBuf> {
    let system = ["/usr/share/swcatalog", "/var/cache/swcatalog", "/var/lib/swcatalog"].map(PathBuf::from);
    system.into_iter().filter(|p| p.join("xml").is_dir()).chain([system_dir().join("usr/share/swcatalog")]).collect()
}

#[derive(Default)]
struct Read {
    apps: Vec<App>,
    /// Cada complemento, con las apps a las que acompaña.
    addons: Vec<(Vec<String>, Addon)>,
}

impl Read {
    fn component(&mut self, mut c: Component, feed: &Feed, origin: &str) {
        let package = match (&feed.remote, c.bundle.take(), c.package.take()) {
            (Some((remote, system)), Some(bundle), _) => {
                let reference = bundle.trim_start_matches("app/").trim_start_matches("runtime/").to_string();
                Package::Flatpak { remote: remote.clone(), system: *system, reference }
            }
            (None, _, Some(name)) => Package::System { name },
            _ => return,
        };
        let version = c.releases.first().map_or_else(String::new, |r| r.version.clone());
        let offer = Offer { package, origin: origin.to_string(), version };
        if c.is_addon() {
            self.addons.push((c.extends.clone(), Addon { id: c.id, name: c.name, summary: c.summary, offer }));
        } else if c.is_app() {
            let icon = icon_source(&c.icons, &feed.icons, &c.id);
            c.icons = Vec::new();
            self.apps.push(App::new(c, icon, vec![offer]));
        }
    }
}

fn read_feed(feed: &Feed, langs: &Languages) -> Read {
    let mut out = Read::default();
    let name = feed.file.file_name().unwrap_or_default().to_string_lossy();
    let result = if name.contains(".yml") {
        dep11::parse_file(&feed.file, langs).map(|(origin, all)| {
            let origin = origin_name(Manager::Apt, &origin);
            all.into_iter().for_each(|c| out.component(c, feed, &origin));
        })
    } else {
        appstream::parse_file(&feed.file, langs, |c| out.component(c, feed, &feed.origin))
    };
    if let Err(e) = result {
        tracing::warn!("{}: {e}", feed.file.display());
    }
    out
}

fn icon_source(icons: &[Icon], dirs: &[PathBuf], id: &str) -> IconSource {
    let mut out = IconSource { named: Some(id.to_string()), ..Default::default() };
    let mut best = 0;
    for icon in icons {
        match icon {
            Icon::Cached { name, .. } if !name.contains('/') => {
                for file in dirs.iter().map(|d| d.join(name)) {
                    if !out.files.contains(&file) {
                        out.files.push(file);
                    }
                }
            }
            Icon::Remote { url, size, scale } if size * scale > best && http::is_url(url) => {
                best = size * scale;
                out.url = Some(url.clone());
            }
            Icon::Stock(name) => out.named = Some(name.clone()),
            _ => {}
        }
    }
    out
}

/// Servidor de una página, sin `www.`.
fn site(url: &str) -> &str {
    let host = url.trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or("");
    host.trim_start_matches("www.")
}

/// «brave-browser» como «Brave Browser».
fn title_case(package: &str) -> String {
    package
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Catalog {
    /// Lee lo que hay en el equipo, sin red.
    pub fn load(langs: &Languages) -> Self {
        let feeds = feeds();
        let read: Vec<_> = std::thread::scope(|s| {
            let parts: Vec<_> = feeds.iter().map(|f| s.spawn(move || read_feed(f, langs))).collect();
            parts.into_iter().map(|p| p.join().unwrap_or_default()).collect()
        });
        let mut catalog = Self::default();
        for Read { apps, addons } in read {
            for app in apps {
                catalog.add(app);
            }
            for (extends, addon) in addons {
                for app in extends {
                    catalog.addons.entry(app).or_default().push(addon.clone());
                }
            }
        }
        for addons in catalog.addons.values_mut() {
            addons.sort_by_key(|a| a.name.to_lowercase());
        }
        catalog
    }

    /// Añade una app o, si ya está, otra forma de conseguirla.
    fn add(&mut self, app: App) {
        let known = std::iter::once(app.id()).chain(app.info.aliases.iter().map(String::as_str)).find_map(|id| self.index.get(id).copied());
        if let Some(i) = known {
            let old = Arc::make_mut(&mut self.apps[i]);
            // Debian y Ubuntu la repiten en sus catálogos de actualizaciones: es la misma oferta.
            for offer in app.offers {
                if old.offers.iter().all(|o| o.package != offer.package) {
                    old.offers.push(offer);
                }
            }
            old.icon.files.extend(app.icon.files);
            if old.icon.url.is_none() {
                old.icon.url = app.icon.url;
            }
            // Sus otros nombres también valen: el lanzador de cada origen puede llamarse distinto.
            let launchable = app.info.launchable.as_deref().map(appstream::strip_desktop);
            for name in std::iter::once(app.info.id.clone()).chain(app.info.aliases.iter().cloned()).chain(launchable) {
                if name != old.info.id && !old.info.aliases.contains(&name) {
                    old.info.aliases.push(name);
                }
            }
            self.index.entry(app.info.id).or_insert(i);
            return;
        }
        let i = self.apps.len();
        self.index.insert(app.id().to_string(), i);
        for alias in &app.info.aliases {
            self.index.entry(alias.clone()).or_insert(i);
        }
        self.apps.push(Arc::new(app));
    }

    /// Añade los programas de los repositorios que no publican catálogo.
    pub fn add_packages(&mut self, repos: &[(String, Vec<LoosePackage>)]) {
        let known: HashSet<String> = self
            .apps
            .iter()
            .flat_map(|a| &a.offers)
            .filter_map(|o| match &o.package {
                Package::System { name } => Some(name.clone()),
                _ => None,
            })
            .collect();
        for (origin, packages) in repos {
            for p in packages.iter().filter(|p| !known.contains(&p.package.name)) {
                let offer = Offer {
                    package: Package::System { name: p.package.name.clone() },
                    origin: origin.clone(),
                    version: p.package.version.clone(),
                };
                let name = p.desktop.as_ref().map_or_else(|| title_case(&p.package.name), |d| d.name.clone());
                // La misma app en otro origen: mismo nombre y misma página.
                let folded = fold(&name);
                let twin = self.apps.iter().position(|a| {
                    a.search.name == folded && a.url(UrlKind::Homepage).is_some_and(|u| !p.package.url.is_empty() && site(u) == site(&p.package.url))
                });
                if let Some(i) = twin {
                    let app = Arc::make_mut(&mut self.apps[i]);
                    if let Some(d) = &p.desktop {
                        app.info.aliases.push(appstream::strip_desktop(&d.id));
                    }
                    app.offers.push(offer);
                    continue;
                }
                let homepage = (!p.package.url.is_empty()).then(|| (UrlKind::Homepage, p.package.url.clone()));
                let info = Component {
                    kind: "desktop-application".into(),
                    id: format!("rpm.{}", p.package.name),
                    name,
                    summary: p.package.summary.clone(),
                    license: p.package.license.clone(),
                    urls: homepage.into_iter().collect(),
                    launchable: p.desktop.as_ref().map(|d| d.id.clone()),
                    categories: p.desktop.as_ref().map(|d| d.categories.clone()).unwrap_or_default(),
                    ..Default::default()
                };
                let icon = IconSource { named: p.desktop.as_ref().map(|d| d.icon.clone()), ..Default::default() };
                self.add(App::new(info, icon, vec![offer]));
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&Arc<App>> {
        self.index.get(id).map(|i| &self.apps[*i])
    }

    /// La app de cada paquete del sistema.
    pub fn by_package(&self) -> HashMap<&str, &Arc<App>> {
        let mut out = HashMap::new();
        for app in &self.apps {
            for o in &app.offers {
                if let Package::System { name } = &o.package {
                    out.entry(name.as_str()).or_insert(app);
                }
            }
        }
        out
    }

    pub fn addons(&self, app: &App) -> Vec<&Addon> {
        let ids = std::iter::once(&app.info.id).chain(&app.info.aliases);
        let mut list: Vec<&Addon> = ids.filter_map(|id| self.addons.get(id)).flatten().collect();
        let mut seen = HashSet::new();
        list.retain(|a| seen.insert(&a.offer.package));
        list
    }

    /// Lo que responde a una búsqueda, lo mejor primero.
    pub fn search(&self, query: &str, installs: &HashMap<String, u64>) -> Vec<Arc<App>> {
        let query = fold(query.trim());
        let words = search_words(&query);
        if words.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(f64, &Arc<App>)> = self
            .apps
            .iter()
            .filter_map(|a| {
                let popular = installs.get(a.id()).map_or(0.0, |n| (*n as f64 + 1.0).log10() * 8.0);
                Some((f64::from(a.score(&words, &query)?) + popular, a))
            })
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.info.name.cmp(&b.1.info.name)));
        found.into_iter().map(|(_, a)| a.clone()).collect()
    }

    /// Lo que se puede estar escribiendo en el buscador: apps, de la más instalada a la menos, y al
    /// final quienes las desarrollan. Hasta `max`.
    pub fn suggest(&self, query: &str, installs: &HashMap<String, u64>, max: usize) -> Vec<Suggestion> {
        let query = squash(&fold(query));
        if query.is_empty() {
            return Vec::new();
        }
        // Al principio del nombre o de una de sus palabras; lo primero vale más.
        let place = |name: &str| {
            if name.starts_with(&query) {
                return Some(1);
            }
            name.match_indices(&query).any(|(i, _)| !name[..i].ends_with(char::is_alphanumeric)).then_some(0)
        };
        let count = |a: &App| installs.get(a.id()).copied().unwrap_or(0);
        let mut apps: Vec<(i32, u64, &Arc<App>)> = self.apps.iter().filter_map(|a| Some((place(&a.search.name)?, count(a), a))).collect();
        apps.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)).then_with(|| a.2.search.name.len().cmp(&b.2.search.name.len())));
        let mut developers: HashMap<&str, u64> = HashMap::new();
        for a in self.apps.iter().filter(|a| !a.info.developer.is_empty()) {
            *developers.entry(a.info.developer.as_str()).or_default() += count(a);
        }
        let mut developers: Vec<(u64, &str)> = developers.into_iter().filter(|(d, _)| place(&fold(d)).is_some()).map(|(d, n)| (n, d)).collect();
        developers.sort_by(|a, b| b.cmp(a));
        developers.truncate(2);

        let mut seen: HashSet<&str> = HashSet::from([query.as_str()]);
        let mut out: Vec<Suggestion> = apps
            .iter()
            .filter(|(_, _, a)| seen.insert(&a.search.name))
            .take(max.saturating_sub(developers.len()))
            .map(|(_, _, a)| Suggestion::App(a.info.name.clone()))
            .collect();
        out.extend(developers.into_iter().map(|(_, d)| Suggestion::Developer(d.to_string())));
        out
    }

    /// El puesto de una app en su categoría, por instalaciones. `None` si no se sabe cuántas tiene.
    pub fn rank(&self, app: &App, installs: &HashMap<String, u64>) -> Option<usize> {
        let (mine, category) = (*installs.get(app.id()).filter(|n| **n > 0)?, app.category()?);
        Some(1 + self.apps.iter().filter(|a| installs.get(a.id()).is_some_and(|n| *n > mine) && a.category() == Some(category)).count())
    }

    /// Las apps que cumplen `keep`, de la más instalada a la menos.
    pub fn select(&self, installs: &HashMap<String, u64>, keep: impl Fn(&App) -> bool) -> Vec<Arc<App>> {
        let mut list: Vec<&Arc<App>> = self.apps.iter().filter(|a| keep(a)).collect();
        list.sort_by(|a, b| {
            let n = |a: &App| installs.get(a.id()).copied().unwrap_or(0);
            n(b).cmp(&n(a)).then_with(|| a.info.name.to_lowercase().cmp(&b.info.name.to_lowercase()))
        });
        list.into_iter().cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }
}

/// Una propuesta del buscador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suggestion {
    App(String),
    Developer(String),
}

/// Paquete de un repositorio sin catálogo; si está instalado, con lo que diga su `.desktop`.
#[derive(Debug, Clone)]
pub struct LoosePackage {
    pub package: system::Package,
    pub desktop: Option<Desktop>,
}

#[derive(Debug, Clone)]
pub struct Desktop {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub categories: Vec<String>,
}

fn desktop_of(package: &str) -> Option<Desktop> {
    let files = system::files_of(package);
    files.iter().filter(|f| f.starts_with("/usr/share/applications/") && f.ends_with(".desktop")).find_map(|f| {
        let entry = malus_de_common::apps::parse_desktop_file(Path::new(f))?;
        Some(Desktop {
            id: Path::new(f).file_name()?.to_string_lossy().into_owned(),
            name: entry.name,
            icon: entry.icon,
            categories: entry.categories.split(';').filter(|c| !c.is_empty()).map(String::from).collect(),
        })
    })
}

/// Los programas de los repositorios de terceros. Tarda: se consultan uno por uno.
pub fn loose_packages() -> Vec<(String, Vec<LoosePackage>)> {
    let installed = system::installed();
    let describe = |package: system::Package| {
        let desktop = installed.contains_key(&package.name).then(|| desktop_of(&package.name)).flatten();
        LoosePackage { package, desktop }
    };
    system::third_party().into_iter().map(|(title, packages)| (title, packages.into_iter().map(describe).collect())).collect()
}

fn older_than(path: &Path, seconds: u64) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|age| age > Duration::from_secs(seconds))
}

/// Apunta cuándo se comprobó algo, y dice si toca otra vez.
fn due(name: &str, seconds: u64, force: bool) -> bool {
    let stamp = crate::cache_dir().join(format!("{name}.stamp"));
    let due = force || older_than(&stamp, seconds);
    if due {
        let _ = std::fs::create_dir_all(crate::cache_dir());
        let _ = std::fs::write(&stamp, b"");
    }
    due
}

/// Trae los catálogos de Flatpak que falten o tengan más de un día (con `force`, todos), y el de
/// Flathub aunque todavía no esté puesto. `true` si hay algo nuevo que leer.
pub fn refresh_flatpak(force: bool) -> bool {
    let remotes = flatpak::remotes();
    let mut changed = false;
    if remotes.iter().any(|r| r.enabled) {
        let missing = remotes.iter().any(|r| r.enabled && !r.appstream_dir().exists());
        if due("flatpak", DAY, force || missing) {
            flatpak::refresh_catalogs();
            changed = true;
        }
    }
    if !remotes.iter().any(|r| r.is_flathub()) && due("flathub", DAY, force || !preview_file().exists()) {
        let url = format!("https://dl.flathub.org/repo/appstream/{}/appstream.xml.gz", flatpak::arch());
        match http::download(&url, &preview_file(), 300) {
            Ok(new) => changed |= new,
            Err(e) => tracing::warn!("Catálogo de Flathub: {e}"),
        }
    }
    changed
}

/// Lo mismo con lo que ofrece la distribución. La primera vez puede tardar medio minuto: antes hay
/// que bajar la lista de paquetes de cada repositorio.
pub fn refresh_system(force: bool) -> bool {
    let trouble = |what: &str, e: String| tracing::warn!("{what}: {e}");
    match system::manager() {
        Some(Manager::Dnf) => refresh_catalog(force, "fedora", download_fedora),
        Some(Manager::Pacman) => {
            // De aquí salen también las actualizaciones pendientes, y cambian a diario.
            if due("pacman", DAY, force) {
                pacman::refresh().unwrap_or_else(|e| trouble("Bases de datos de Pacman", e));
            }
            refresh_catalog(force, "extra", download_arch)
        }
        // Las listas y el catálogo vienen juntos.
        Some(Manager::Apt) => due("apt", DAY, force || !apt::ready()) && apt::refresh().map_err(|e| trouble("Listas de APT", e)).is_ok(),
        None => false,
    }
}

/// Trae el catálogo que la distribución reparte en un paquete, si el sistema no lo tiene puesto.
/// `stem`: cómo empieza el nombre de su archivo.
fn refresh_catalog(force: bool, stem: &str, download: fn(&Path) -> Result<(), String>) -> bool {
    let installed = ["/usr/share/swcatalog/xml", "/var/cache/swcatalog/xml"].iter().flat_map(|d| files_in(Path::new(d)));
    if installed.into_iter().any(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(stem))) {
        return false;
    }
    let to = system_dir();
    let have = to.join("usr/share/swcatalog/xml").exists();
    // El sello lleva el nombre de la carpeta.
    if !due(&to.file_name().unwrap_or_default().to_string_lossy(), 7 * DAY, force || !have) {
        return false;
    }
    let work = to.with_extension("new");
    let _ = std::fs::remove_dir_all(&work);
    let result = std::fs::create_dir_all(&work).map_err(|e| e.to_string()).and_then(|()| download(&work));
    if let Err(e) = result {
        tracing::warn!("Catálogo de {}: {e}", system::distribution());
        let _ = std::fs::remove_dir_all(&work);
        return false;
    }
    let _ = std::fs::remove_dir_all(&to);
    std::fs::rename(&work, &to).is_ok()
}

/// El catálogo de Fedora viaja en el paquete `appstream-data`; se baja y se extrae sin instalarlo.
fn download_fedora(work: &Path) -> Result<(), String> {
    process::output("/usr/bin/dnf5", &["-q", "download", "--destdir", &work.to_string_lossy(), "appstream-data"])?;
    let package = files_in(work).into_iter().find(|p| p.extension().is_some_and(|e| e == "rpm")).ok_or("DNF no dejó el paquete")?;
    extract_rpm(&package, work)?;
    let _ = std::fs::remove_file(&package);
    Ok(())
}

/// El de Arch, en `archlinux-appstream-data`.
fn download_arch(work: &Path) -> Result<(), String> {
    let package = pacman::download_catalog(work)?;
    process::output("bsdtar", &["-xf", &package.to_string_lossy(), "-C", &work.to_string_lossy(), "usr/share/swcatalog"])?;
    files_in(work).iter().filter(|p| p.is_file()).for_each(|p| drop(std::fs::remove_file(p)));
    Ok(())
}

fn extract_rpm(package: &Path, to: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut open = Command::new("rpm2cpio").arg(package).stdout(Stdio::piped()).spawn().map_err(|e| format!("rpm2cpio: {e}"))?;
    let out = open.stdout.take().ok_or("rpm2cpio no tiene salida")?;
    let status = Command::new("cpio")
        .args(["-idm", "--quiet", "--no-absolute-filenames"])
        .current_dir(to)
        .stdin(out)
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("cpio: {e}"))?;
    let opened = open.wait().map_err(|e| e.to_string())?;
    if status.success() && opened.success() { Ok(()) } else { Err("no se pudo extraer el paquete".into()) }
}

/// Lo instalado, visto desde el catálogo.
#[derive(Debug, Clone, Default)]
pub struct InstalledState {
    pub flatpak: Vec<flatpak::Installed>,
    pub system: HashMap<String, system::Installed>,
}

impl InstalledState {
    pub fn read() -> Self {
        let system = std::thread::spawn(system::installed);
        Self { flatpak: flatpak::installed(), system: system.join().unwrap_or_default() }
    }

    /// Versión y tamaño de lo instalado con `package`.
    pub fn find(&self, package: &Package) -> Option<(String, u64)> {
        match package {
            Package::System { name } => self.system.get(name).map(|i| (i.version.clone(), i.size)),
            // El remoto puede tener otro nombre: cuenta la referencia.
            Package::Flatpak { reference, .. } => {
                self.flatpak.iter().find(|i| i.reference == *reference).map(|i| (i.version.clone(), i.size))
            }
        }
    }

    /// La forma en que `app` está instalada, si lo está.
    pub fn offer<'a>(&self, app: &'a App) -> Option<&'a Offer> {
        app.offers.iter().find(|o| self.find(&o.package).is_some())
    }

    /// Un Flatpak instalado puede estar en la instalación del sistema y no en la del remoto.
    pub fn located(&self, package: &Package) -> Package {
        match package {
            Package::Flatpak { reference, remote, .. } => {
                let found = self.flatpak.iter().find(|i| i.reference == *reference);
                Package::Flatpak {
                    remote: found.map_or(remote.clone(), |i| i.remote.clone()),
                    system: found.is_some_and(|i| i.system),
                    reference: reference.clone(),
                }
            }
            p => p.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, categories: &[&str], package: Package) -> App {
        let info = Component {
            kind: "desktop".into(),
            id: id.into(),
            name: name.into(),
            summary: "Editor de imágenes".into(),
            categories: categories.iter().map(|c| c.to_string()).collect(),
            ..Default::default()
        };
        App::new(info, IconSource::default(), vec![Offer { package, origin: "X".into(), version: "1".into() }])
    }

    fn rpm(name: &str) -> Package {
        Package::System { name: name.into() }
    }

    fn flatpak(id: &str) -> Package {
        Package::Flatpak { remote: "flathub".into(), system: false, reference: format!("{id}/x86_64/stable") }
    }

    #[test]
    fn one_page_for_an_app_from_two_origins() {
        let mut c = Catalog::default();
        let mut firefox = app("org.mozilla.firefox", "Firefox", &["Network"], flatpak("org.mozilla.firefox"));
        firefox.info.aliases = vec!["firefox".into()];
        c.add(firefox);
        c.add(app("firefox", "Firefox", &["Network"], rpm("firefox")));
        assert_eq!(c.apps.len(), 1);
        assert_eq!(c.get("firefox").unwrap().offers.len(), 2);
        c.add(app("firefox", "Firefox", &["Network"], rpm("firefox")));
        assert_eq!(c.apps[0].offers.len(), 2, "el mismo paquete en otro catálogo no es otra oferta");
        assert_eq!(c.by_package()["firefox"].id(), "org.mozilla.firefox");

        let mut state = InstalledState::default();
        assert!(state.offer(&c.apps[0]).is_none());
        state.system.insert("firefox".into(), system::Installed { version: "9".into(), size: 1 });
        assert_eq!(state.offer(&c.apps[0]).unwrap().package, rpm("firefox"));
    }

    #[test]
    fn search_prefers_names_and_ignores_accents() {
        let mut c = Catalog::default();
        c.add(app("a", "Krita", &[], rpm("krita")));
        c.add(app("b", "Imagen", &[], rpm("imagen")));
        c.add(app("c", "Imagenes Pro", &[], rpm("pro")));
        let none = HashMap::new();
        let names = |q: &str| c.search(q, &none).iter().map(|a| a.info.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("imagen"), ["Imagen", "Imagenes Pro", "Krita"]);
        assert_eq!(names("KRI edi"), ["Krita"]);
        assert_eq!(names("editor de imagenes").len(), 3);
        assert_eq!(search_words("el editor de fotos"), ["editor", "foto"]);
        assert_eq!(search_words("de la"), ["de", "la"]);
        assert!(names("krita nada").is_empty() && names("  ").is_empty());
    }

    #[test]
    fn suggestions_complete_names_and_developers() {
        let mut c = Catalog::default();
        for (id, name, dev) in [("a", "Wordle", ""), ("b", "WordBook", "Word Co"), ("c", "Password Safe", "Safe"), ("d", "Mis Words", "Safe"), ("e", "WordBook", "")] {
            let mut a = app(id, name, &[], rpm(id));
            a.info.developer = dev.into();
            c.add(a);
        }
        let installs = HashMap::from([("b".to_string(), 9), ("d".to_string(), 50)]);
        let app = |s: &str| Suggestion::App(s.into());
        let found = c.suggest(" WORD", &installs, 9);
        // Primero lo que empieza así; «Password» no cuenta, y un nombre repetido sale una vez.
        assert_eq!(found, [app("WordBook"), app("Wordle"), app("Mis Words"), Suggestion::Developer("Word Co".into())]);
        assert_eq!(c.suggest("word", &installs, 2).len(), 2);
        assert!(c.suggest("  ", &installs, 9).is_empty());
        // Lo que ya está escrito entero no se propone.
        assert!(c.suggest("wordle", &installs, 9).is_empty());
    }

    #[test]
    fn rank_counts_only_the_category() {
        let mut c = Catalog::default();
        for (id, category) in [("a", "Office"), ("b", "Office"), ("c", "Game"), ("d", "Office")] {
            c.add(app(id, id, &[category], rpm(id)));
        }
        let installs = HashMap::from([("a".to_string(), 5), ("b".to_string(), 9), ("c".to_string(), 90)]);
        let rank = |id: &str| c.rank(c.get(id).unwrap(), &installs);
        assert_eq!([rank("b"), rank("a"), rank("c"), rank("d")], [Some(1), Some(2), Some(1), None]);
    }

    #[test]
    fn categories_go_from_specific_to_general() {
        assert_eq!(app("a", "A", &["Office", "Finance"], rpm("a")).category(), Some("finance"));
        assert_eq!(app("a", "A", &["Network", "Chat"], rpm("a")).category(), Some("chat"));
        assert_eq!(app("a", "A", &["Raro"], rpm("a")).category(), None);
    }

    #[test]
    fn repositories_without_catalog_give_apps() {
        let mut c = Catalog::default();
        let mut code = app("com.visualstudio.code", "Visual Studio Code", &[], flatpak("com.visualstudio.code"));
        code.info.urls = vec![(UrlKind::Homepage, "https://code.visualstudio.com/".into())];
        c.add(code);
        let p = |name: &str, url: &str, desktop: Option<&str>| LoosePackage {
            package: system::Package {
                name: name.into(), version: "1".into(), download: 1, installed: 1, repo: "r".into(),
                url: url.into(), license: "MIT".into(), summary: "S".into(),
            },
            desktop: desktop.map(|n| Desktop { id: format!("{name}.desktop"), name: n.into(), icon: name.into(), categories: vec![] }),
        };
        c.add_packages(&[("Code".into(), vec![p("code", "https://code.visualstudio.com/", Some("Visual Studio Code"))]),
            ("Brave".into(), vec![p("brave-browser", "https://brave.com", None)])]);
        assert_eq!(c.apps.len(), 2);
        assert_eq!(c.apps[0].offers.len(), 2, "la misma app en dos orígenes");
        assert_eq!(c.get("rpm.brave-browser").unwrap().info.name, "Brave Browser");
    }

    /// Con los catálogos de verdad: `MALUS_STORE_FLATPAK=… cargo test --release -- --ignored loads_real`.
    #[test]
    #[ignore]
    fn loads_real_catalogs() {
        let langs = Languages::new("es_MX.UTF-8");
        refresh_flatpak(false);
        refresh_system(false);
        let start = std::time::Instant::now();
        let c = Catalog::load(&langs);
        println!("{} apps en {:?}", c.apps.len(), start.elapsed());
        let both = c.apps.iter().filter(|a| a.offers.len() > 1).count();
        println!("{both} en más de un origen; {} con complementos", c.addons.len());
        for (id, _, m) in CATEGORIES {
            println!("  {id}: {}", c.apps.iter().filter(|a| a.is_any(m)).count());
        }
        for (name, shelves) in [("crear", &CREATE[..]), ("trabajar", &WORK), ("jugar", &PLAY), ("desarrollar", &DEVELOP)] {
            for (id, yes, no) in shelves {
                println!("  {name}/{id}: {}", c.apps.iter().filter(|a| a.is_any(yes) && !a.is_any(no)).count());
            }
        }
        let start = std::time::Instant::now();
        let charts = crate::charts::load();
        println!("listas {:?}; populares {}", start.elapsed(), charts.popular.len());
        let start = std::time::Instant::now();
        for q in ["firefox", "editor de fotos", "gimp", "calculadora"] {
            println!("{q}: {:?}", c.search(q, &charts.installs).iter().take(6).map(|a| a.info.name.clone()).collect::<Vec<_>>());
        }
        println!("cuatro búsquedas {:?}", start.elapsed());
        assert!(c.apps.len() > 3000 && both > 100);
    }
}
