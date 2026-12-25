//! Paquetes de Debian, Ubuntu y derivadas, por APT.
//!
//! Las consultas usan listas propias, en la caché del usuario, que APT descarga y cuya firma
//! comprueba sin ser administrador: así están al día aunque nadie haya hecho `apt update`, y traen
//! el catálogo DEP-11, que el sistema solo baja si está instalado el paquete `appstream`.

use crate::process::{self, plain, Cancel, Failure, Step};
use crate::system::{is_safe, is_support, upstream, Installed, Package, Progress};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub(crate) const APT: &str = "/usr/bin/apt-get";
const CACHE: &str = "/usr/bin/apt-cache";
const HELPER: &str = "/usr/lib/apt/apt-helper";

/// Paquetes a partir de los cuales un repositorio sin catálogo no es de una app suelta.
const MAX_LOOSE: usize = 60;

fn dir() -> PathBuf {
    crate::cache_dir().join("apt")
}

/// Configuración que se añade a la del sistema: las listas, aquí; el catálogo, también; y nada de
/// lo que otros programas enganchan a `apt update`, que cuenta con ser administrador.
fn config(dir: &Path) -> String {
    let dir = dir.display();
    let target = |name: &str, file: &str| {
        format!(
            r#"Acquire::IndexTargets::deb::MALUS-DEP-11{name} {{
  MetaKey "$(COMPONENT)/dep11/{file}";
  ShortDescription "{file}";
  Description "$(RELEASE)/$(COMPONENT) $(NATIVE_ARCHITECTURE) DEP-11 {file}";
  KeepCompressed "true";
  KeepCompressedAs "gz";
}};
"#
        )
    };
    let targets = [
        target("", "Components-$(NATIVE_ARCHITECTURE).yml"),
        target("-ICONS-128", "icons-128x128.tar"),
        target("-ICONS-64", "icons-64x64.tar"),
    ]
    .concat();
    format!(
        r#"Dir::State::Lists "{dir}/lists";
Dir::Cache "{dir}/cache";
Debug::NoLocking "1";
Acquire::Languages "none";
#clear APT::Update::Pre-Invoke;
#clear APT::Update::Post-Invoke;
#clear APT::Update::Post-Invoke-Success;
{targets}"#
    )
}

/// Una consulta con las listas propias.
fn query(program: &str, args: &[&str]) -> Result<String, String> {
    let dir = dir();
    // Las comillas romperían la configuración.
    if dir.to_string_lossy().contains(['"', '\\', '\n']) {
        return Err("la carpeta de la caché tiene un nombre que APT no entiende".into());
    }
    let file = dir.join("apt.conf");
    for d in ["lists/partial", "cache/archives/partial"] {
        std::fs::create_dir_all(dir.join(d)).map_err(|e| e.to_string())?;
    }
    let text = config(&dir);
    if std::fs::read_to_string(&file).ok().as_deref() != Some(&text) {
        std::fs::write(&file, text).map_err(|e| e.to_string())?;
    }
    let file = file.to_string_lossy().into_owned();
    process::output(program, &[&["-c", &file], args].concat())
}

/// Trae las listas de paquetes, los catálogos y sus iconos. Lo que no haya cambiado no se vuelve a
/// bajar.
pub fn refresh() -> Result<(), String> {
    query(APT, &["-q", "update"])?;
    // Sin iconos se puede seguir: se enseña uno genérico.
    unpack_icons().unwrap_or_else(|e| tracing::warn!("Iconos del catálogo: {e}"));
    Ok(())
}

const SIZES: [&str; 2] = ["128x128", "64x64"];

/// Las carpetas de iconos, de mayor a menor.
pub fn icon_dirs() -> Vec<PathBuf> {
    SIZES.map(|s| dir().join("icons").join(s)).into()
}

/// Los archivos de las listas cuyo nombre contiene `mark`. Primero los de actualizaciones, que
/// describen lo que de verdad se va a instalar.
fn lists(mark: &str) -> Vec<PathBuf> {
    let all = std::fs::read_dir(dir().join("lists")).into_iter().flatten().flatten().map(|e| e.path());
    let mut files: Vec<PathBuf> = all.filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(mark))).collect();
    let newer = |p: &PathBuf| ["-security_", "-updates_"].iter().any(|s| p.to_string_lossy().contains(s));
    files.sort_by_key(|p| (!newer(p), p.clone()));
    files
}

/// Extrae los iconos, que vienen en un archivo por tamaño y repositorio, si han cambiado.
fn unpack_icons() -> Result<(), String> {
    let archives = lists("_dep11_icons-");
    let stamp: String = archives
        .iter()
        .filter_map(|p| {
            let m = p.metadata().ok()?;
            Some(format!("{} {} {:?}\n", p.display(), m.len(), m.modified().ok()?))
        })
        .collect();
    let (to, work) = (dir().join("icons"), dir().join("icons.new"));
    if std::fs::read_to_string(to.join("stamp")).ok().as_deref() == Some(&stamp) {
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(&work);
    for size in SIZES {
        let folder = work.join(size);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        // Los de actualizaciones, los últimos, para que queden encima.
        for archive in archives.iter().rev().filter(|p| p.to_string_lossy().contains(size)) {
            let (archive, folder) = (archive.to_string_lossy(), folder.to_string_lossy());
            // Uno vacío o roto no estropea los demás.
            if let Err(e) = process::output("tar", &["-xzf", &archive, "-C", &folder, "--no-same-owner", "--no-same-permissions"]) {
                tracing::warn!("{archive}: {e}");
            }
        }
    }
    std::fs::write(work.join("stamp"), stamp).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&to);
    std::fs::rename(&work, &to).map_err(|e| e.to_string())
}

/// Ya se han traído alguna vez.
pub fn ready() -> bool {
    !catalogs().is_empty()
}

/// Los catálogos DEP-11 de todos los repositorios.
pub fn catalogs() -> Vec<PathBuf> {
    lists("_dep11_Components-")
}

/// Párrafos `Campo: valor` separados por una línea en blanco. De los campos de varias líneas, la
/// primera.
fn stanzas(text: &str) -> impl Iterator<Item = HashMap<&str, &str>> + '_ {
    text.split("\n\n").map(|s| s.lines().filter(|l| !l.starts_with([' ', '\t'])).filter_map(|l| l.split_once(':')).map(|(k, v)| (k, v.trim())).collect())
}

fn parse_show(text: &str) -> Vec<Package> {
    let mut list: Vec<Package> = stanzas(text)
        .filter_map(|s| {
            let get = |k: &str| s.get(k).copied().unwrap_or("");
            Some(Package {
                name: s.get("Package")?.to_string(),
                version: upstream(get("Version")),
                download: get("Size").parse().unwrap_or(0),
                // En KiB.
                installed: get("Installed-Size").parse::<u64>().unwrap_or(0) * 1024,
                repo: String::new(),
                url: get("Homepage").into(),
                license: String::new(),
                summary: [get("Description"), get("Description-en")].into_iter().find(|d| !d.is_empty()).unwrap_or("").into(),
            })
        })
        .collect();
    // El mismo paquete puede salir por cada arquitectura.
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list.dedup_by(|a, b| a.name == b.name);
    list
}

fn show(names: &[String]) -> Vec<Package> {
    let names: Vec<&str> = names.iter().map(String::as_str).filter(|n| is_safe(n)).collect();
    if names.is_empty() {
        return Vec::new();
    }
    query(CACHE, &[&["show", "--no-all-versions", "--"], &names[..]].concat()).map_or_else(
        |e| {
            tracing::warn!("Consulta de paquetes: {e}");
            Vec::new()
        },
        |t| parse_show(&t),
    )
}

pub fn info(name: &str) -> Option<Package> {
    show(&[name.to_string()]).into_iter().next()
}

fn parse_installed(text: &str) -> HashMap<String, Installed> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            let ["installed", name, version, size] = f[..] else { return None };
            Some((name.to_string(), Installed { version: upstream(version), size: size.parse::<u64>().unwrap_or(0) * 1024 }))
        })
        .collect()
}

pub fn installed() -> HashMap<String, Installed> {
    let format = "${db:Status-Status}\t${Package}\t${Version}\t${Installed-Size}\n";
    parse_installed(&process::output("dpkg-query", &["-W", "-f", format]).unwrap_or_default())
}

/// Lo que actualizaría una simulación: `Inst paquete [instalada] (nueva origen)`. Lo que no lleva
/// versión instalada es una dependencia nueva.
fn parse_upgrades(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.strip_prefix("Inst ")?.split_whitespace();
            let name = words.next()?;
            words.next()?.starts_with('[').then(|| name.split(':').next().unwrap_or(name).to_string())
        })
        .collect()
}

pub fn updates() -> Vec<Package> {
    match query(APT, &["-s", "-q", "upgrade", "--with-new-pkgs"]) {
        Ok(text) => show(&parse_upgrades(&text)),
        Err(e) => {
            tracing::warn!("Actualizaciones de paquetes: {e}");
            Vec::new()
        }
    }
}

/// Un repositorio en uso, sin separar sus componentes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub title: String,
    pub url: String,
    pub suite: String,
    pub signed: bool,
    pub own: bool,
    lists: Vec<String>,
}

const TARGETS: &str = "$(CREATED_BY)|$(ORIGIN)|$(LABEL)|$(RELEASE)|$(REPO_URI)|$(TRUSTED)|$(FILENAME)";

fn parse_targets(text: &str, own: impl Fn(&str) -> bool) -> Vec<Repo> {
    let mut out: Vec<Repo> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.splitn(7, '|').collect();
        let ["Packages", origin, label, suite, url, trusted, file] = f[..] else { continue };
        if let Some(r) = out.iter_mut().find(|r| r.url == url && r.suite == suite) {
            r.lists.push(file.into());
            continue;
        }
        let host = url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or(url);
        let title = [label, origin].into_iter().find(|t| !t.is_empty() && *t != "." && !t.starts_with(". ")).unwrap_or(host);
        out.push(Repo {
            title: title.into(),
            url: url.into(),
            suite: suite.into(),
            signed: trusted == "yes",
            own: own(origin),
            lists: vec![file.into()],
        });
    }
    out
}

pub fn repos() -> Vec<Repo> {
    query(APT, &["indextargets", "--format", TARGETS]).map_or_else(|_| Vec::new(), |t| parse_targets(&t, crate::system::is_own_origin))
}

/// Los programas de los repositorios de terceros, salvo los que tienen tantos paquetes que no se
/// sabría cuáles son apps.
pub fn third_party() -> Vec<(String, Vec<Package>)> {
    repos()
        .into_iter()
        .filter(|r| !r.own)
        .map(|r| {
            let mut names = BTreeSet::new();
            for file in &r.lists {
                // Las guarda comprimidas de varias maneras: APT sabe cuál es.
                let text = process::output(HELPER, &["cat-file", file]).unwrap_or_default();
                names.extend(text.lines().filter_map(|l| l.strip_prefix("Package: ")).filter(|n| !is_support(n)).map(String::from));
            }
            let packages = if names.len() <= MAX_LOOSE { show(&names.into_iter().collect::<Vec<_>>()) } else { Vec::new() };
            (r.title, packages)
        })
        .collect()
}

/// Lee lo que APT cuenta con `APT::Status-Fd`: `dlstatus:1:45.6:…` y `pmstatus:gimp:33.3:…`.
#[derive(Default)]
struct Reader {
    progress: Progress,
    /// Ya sabe qué paquetes necesita: lo que baje desde ahora son ellos y no las listas.
    planned: bool,
    /// Línea a medias, a la espera del resto.
    pending: String,
}

impl Reader {
    fn feed(&mut self, text: &str) -> Step {
        let readable = plain(text);
        self.progress.heard(&readable);
        self.pending.push_str(&readable);
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            self.line(&line);
        }
        self.progress.step()
    }

    fn line(&mut self, line: &str) {
        self.planned |= line.contains("Building dependency tree");
        // Puede ir detrás de lo que APT escribe para las personas.
        let percent = |mark: &str| line.split(mark).nth(1)?.split(':').nth(1)?.parse::<f64>().ok();
        if let Some(p) = percent("pmstatus:") {
            self.progress.installing(p / 100.0);
        } else if let Some(p) = percent("dlstatus:").filter(|_| self.planned) {
            self.progress.downloading(p / 100.0);
        }
    }
}

/// Opciones de toda orden que instala: que no pregunte nada, que conserve los archivos de
/// configuración que el usuario haya cambiado y que espere si otro programa está usando APT.
const OPTIONS: [&str; 5] = [
    "-y",
    "-oAPT::Status-Fd=1",
    "-oDPkg::Lock::Timeout=120",
    "-oDpkg::Options::=--force-confdef",
    "-oDpkg::Options::=--force-confold",
];

/// Una orden de APT como administrador. `pkexec` limpia el entorno, y sin esa variable algunos
/// paquetes harían sus preguntas en una terminal que nadie ve.
fn admin(args: &[&str], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    let mut all: Vec<String> = ["--disable-internal-agent", "/usr/bin/env", "DEBIAN_FRONTEND=noninteractive", APT].map(String::from).into();
    all.extend(OPTIONS.iter().chain(args).map(|a| a.to_string()));
    let mut reader = Reader::default();
    process::run("pkexec", &all, cancel, |text| progress(reader.feed(text)))
}

fn named(args: &[&str], names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    // `paquete-` sería quitarlo, aunque la orden sea instalar.
    if let Some(bad) = names.iter().find(|n| n.ends_with('-')) {
        return Err(Failure::Other(format!("nombre no válido: {bad}")));
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    admin(&[args, &["--"], &names].concat(), cancel, progress)
}

/// Con `--update` porque las listas del sistema pueden ser más viejas que las nuestras.
pub fn install(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    named(&["--update", "install"], names, cancel, progress)
}

pub fn upgrade(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    named(&["--update", "install", "--only-upgrade"], names, cancel, progress)
}

pub fn remove(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    named(&["remove"], names, cancel, progress)
}

pub fn update_system(cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    admin(&["--update", "upgrade", "--with-new-pkgs"], cancel, progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_package_descriptions() {
        let text = "Package: gimp\nVersion: 3.0.4-3+deb13u11\nInstalled-Size: 31341\nDepends: a (>= 1:2),\n b\nDescription: GNU Image Manipulation Program\nHomepage: https://www.gimp.org/\nTag: x::y,\n Package: falso\nSize: 6550040\n\nPackage: code\nVersion: 1.99.0-1700000000\nSize: 5\nDescription-en: Editor\n  más texto\n\n";
        let p = parse_show(text);
        assert_eq!(p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["code", "gimp"]);
        assert_eq!((p[0].version.as_str(), p[0].summary.as_str()), ("1.99.0", "Editor"));
        assert_eq!((p[1].download, p[1].installed, p[1].url.as_str()), (6_550_040, 31341 * 1024, "https://www.gimp.org/"));
    }

    #[test]
    fn only_what_is_installed_counts() {
        let i = parse_installed("installed\tapt\t3.0.4\t4481\nconfig-files\tviejo\t1.0-1\t10\nrota\n");
        assert_eq!(i.len(), 1);
        assert_eq!(i["apt"], Installed { version: "3.0.4".into(), size: 4481 * 1024 });
    }

    #[test]
    fn upgrades_leave_out_new_dependencies() {
        let text = "NOTE: This is only a simulation!\nInst libc6 [2.41-12] (2.41-13 Debian:13.8/stable [amd64])\nInst nuevo (1.0 Debian:13.8/stable [amd64])\nInst libx:i386 [1] (2 Debian [i386])\nConf libc6 (2.41-13 Debian:13.8/stable [amd64])\n";
        assert_eq!(parse_upgrades(text), ["libc6", "libx"]);
    }

    #[test]
    fn repositories_are_grouped_and_named() {
        let text = "Packages|Debian|Debian|trixie|http://deb.debian.org/debian/|yes|/l/main\n\
            MALUS-DEP-11|Debian|Debian|trixie|http://deb.debian.org/debian/|yes|/l/dep11\n\
            Packages|Debian|Debian|trixie|http://deb.debian.org/debian/|yes|/l/contrib\n\
            Packages|Google LLC|Google|stable|https://dl.google.com/linux/chrome/deb/|yes|/l/chrome\n\
            Packages||||https://x.org/deb/|no|/l/x\n";
        let r = parse_targets(text, |o| o == "Debian");
        assert_eq!(r.iter().map(|r| (r.title.as_str(), r.own, r.signed, r.lists.len())).collect::<Vec<_>>(), [
            ("Debian", true, true, 2),
            ("Google", false, true, 1),
            ("x.org", false, false, 1),
        ]);
    }

    #[test]
    fn progress_ignores_the_lists() {
        let mut r = Reader::default();
        assert_eq!(r.feed("Error executing command as another user: Request dismissed\r\n"), Step::Asking);
        let mut r = Reader::default();
        assert_eq!(r.feed("\r0% [Working]dlstatus:4:80.0000:Retrieving file 4 of 5\r\n"), Step::Starting);
        assert_eq!(r.feed("Reading package lists... Done\r\nBuilding dependency tree... Done\r\n"), Step::Starting);
        assert_eq!(r.feed("dlstatus:1:50.0:Retrieving file 1 of 2\r\n"), Step::Downloading(0.35));
        // Un número partido entre dos lecturas no se lee a medias.
        assert_eq!(r.feed("pmstatus:gimp:5"), Step::Downloading(0.35));
        assert_eq!(r.feed("0.0000:Installing gimp (amd64)\r\n"), Step::Installing(0.85));
        assert_eq!(r.feed("pmstatus:dpkg-exec:100.0:Running dpkg\r\n"), Step::Installing(1.0));
    }

    #[test]
    fn installing_never_removes() {
        let r = install(&["gimp".into(), "sudo-".into()], &Cancel::default(), &mut |_| panic!("no debe empezar"));
        assert_eq!(r, Err(Failure::Other("nombre no válido: sudo-".into())));
    }

    #[test]
    fn the_configuration_stays_in_the_cache() {
        let c = config(Path::new("/home/ana/.cache/malus-de/store/apt"));
        assert!(c.contains("Dir::State::Lists \"/home/ana/.cache/malus-de/store/apt/lists\";"));
        assert!(c.contains("deb::MALUS-DEP-11 {\n  MetaKey \"$(COMPONENT)/dep11/Components-$(NATIVE_ARCHITECTURE).yml\";\n"));
        assert!(c.contains("deb::MALUS-DEP-11-ICONS-64 {\n  MetaKey \"$(COMPONENT)/dep11/icons-64x64.tar\";\n"));
    }
}
