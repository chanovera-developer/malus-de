//! Paquetes de Arch Linux y derivadas, por Pacman.
//!
//! Las consultas usan una copia propia de las bases de datos, en la caché del usuario, que trae
//! `checkupdates` sin ser administrador. La del sistema no se toca: sincronizarla sin actualizarlo
//! todo dejaría Arch en un estado que no se admite.

use crate::process::{self, plain, Cancel, Failure, Step};
use crate::system::{is_safe, is_support, upstream, Installed, Package, Progress};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) const PACMAN: &str = "/usr/bin/pacman";
const LOCAL: &str = "/var/lib/pacman/local";
/// Paquetes a partir de los cuales un repositorio sin catálogo no es de una app suelta.
const MAX_LOOSE: usize = 60;

fn copy() -> PathBuf {
    crate::cache_dir().join("pacman")
}

/// La copia si la hay y, si no, la del sistema.
fn database() -> String {
    let copy = copy();
    let dir = if copy.join("sync").is_dir() { copy } else { PathBuf::from("/var/lib/pacman") };
    dir.to_string_lossy().into_owned()
}

/// Pone al día la copia.
pub fn refresh() -> Result<(), String> {
    let dir = copy();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    match process::output_with("checkupdates", &[], &[("CHECKUPDATES_DB", &dir.to_string_lossy())]) {
        Ok(_) => Ok(()),
        // Sale con error también cuando no hay nada que actualizar, y entonces no dice nada.
        Err(e) if e.is_empty() => Ok(()),
        Err(e) => Err(e),
    }
}

/// Descarga el catálogo de apps en `to`, comprobando su firma, y devuelve el paquete. `fakeroot`
/// porque Pacman exige ser administrador hasta para bajar algo a una carpeta ajena al sistema.
pub fn download_catalog(to: &Path) -> Result<PathBuf, String> {
    let (database, folder) = (database(), to.to_string_lossy().into_owned());
    let args = ["--", PACMAN, "-Sw", "--noconfirm", "--logfile", "/dev/null", "--dbpath", &database, "--cachedir", &folder, "archlinux-appstream-data"];
    process::output("fakeroot", &args)?;
    std::fs::read_dir(to)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().contains(".pkg.tar") && !p.to_string_lossy().ends_with(".sig"))
        .ok_or_else(|| "Pacman no dejó el paquete".into())
}

/// El valor de un campo `%CAMPO%` de la base de datos.
fn field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = text.lines();
    lines.find(|l| l.strip_prefix('%').and_then(|l| l.strip_suffix('%')) == Some(name))?;
    lines.next().filter(|l| !l.is_empty())
}

pub fn installed() -> HashMap<String, Installed> {
    std::fs::read_dir(LOCAL)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path().join("desc")).ok()?;
            let size = field(&text, "SIZE").and_then(|s| s.parse().ok()).unwrap_or(0);
            Some((field(&text, "NAME")?.to_string(), Installed { version: upstream(field(&text, "VERSION")?), size }))
        })
        .collect()
}

/// `23.82 MiB`, en bytes.
fn parse_size(text: &str) -> u64 {
    let mut words = text.split_whitespace();
    let value: f64 = words.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let factor = match words.next() {
        Some("KiB") => 1024.0,
        Some("MiB") => 1024.0 * 1024.0,
        Some("GiB") => 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    (value * factor) as u64
}

/// Las fichas de `pacman -Si`: `Campo   : valor`, y las líneas que siguen con sangría.
fn parse_info(text: &str) -> Vec<Package> {
    let mut list: Vec<Package> = text
        .split("\n\n")
        .filter_map(|s| {
            let fields: HashMap<&str, &str> =
                s.lines().filter(|l| !l.starts_with(' ')).filter_map(|l| l.split_once(" : ")).map(|(k, v)| (k.trim(), v.trim())).collect();
            let get = |k: &str| fields.get(k).copied().filter(|v| *v != "None").unwrap_or("");
            Some(Package {
                name: fields.get("Name")?.to_string(),
                version: upstream(get("Version")),
                download: parse_size(get("Download Size")),
                installed: parse_size(get("Installed Size")),
                repo: get("Repository").into(),
                url: get("URL").into(),
                license: get("Licenses").split("  ").collect::<Vec<_>>().join(" AND "),
                summary: get("Description").into(),
            })
        })
        .collect();
    // Si está en varios repositorios, vale el primero: es el que se instala.
    let mut seen = std::collections::HashSet::new();
    list.retain(|p| seen.insert(p.name.clone()));
    list
}

fn describe(names: &[String]) -> Vec<Package> {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    if names.is_empty() {
        return Vec::new();
    }
    process::output(PACMAN, &[&["-Si", "--dbpath", &database(), "--"], &names[..]].concat()).map_or_else(
        |e| {
            tracing::warn!("Consulta de paquetes: {e}");
            Vec::new()
        },
        |t| parse_info(&t),
    )
}

pub fn info(name: &str) -> Option<Package> {
    describe(&[name.to_string()]).into_iter().next()
}

/// `paquete 1.0-1 -> 1.1-1`, sin los que el usuario ha pedido no actualizar.
fn parse_upgrades(text: &str) -> Vec<String> {
    text.lines().filter(|l| !l.contains("[ignored]")).filter_map(|l| l.split_whitespace().next()).filter(|n| is_safe(n)).map(String::from).collect()
}

pub fn updates() -> Vec<Package> {
    // Sin nada pendiente también sale con error.
    describe(&parse_upgrades(&process::output(PACMAN, &["-Qu", "--dbpath", &database()]).unwrap_or_default()))
}

/// Repositorios de Arch, también los de pruebas.
fn is_official(repo: &str) -> bool {
    let base = repo.trim_end_matches("-testing").trim_end_matches("-staging");
    ["core", "extra", "multilib", "community", "testing", "staging", "gnome-unstable", "kde-unstable"].contains(&base)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub id: String,
    pub url: String,
    pub signed: bool,
    pub own: bool,
}

pub fn repos() -> Vec<Repo> {
    let ask = |args: &[&str]| process::output("pacman-conf", args).unwrap_or_default();
    ask(&["--repo-list"])
        .lines()
        .filter(|id| is_safe(id))
        .map(|id| Repo {
            url: ask(&["-r", id, "Server"]).lines().next().unwrap_or("").to_string(),
            // Sin nivel propio vale el general, que comprueba las firmas de los paquetes.
            signed: !ask(&["-r", id, "SigLevel"]).contains("PackageNever"),
            own: is_official(id),
            id: id.to_string(),
        })
        .collect()
}

/// Los programas de los repositorios añadidos, salvo los que tienen tantos paquetes que no se
/// sabría cuáles son apps.
pub fn third_party() -> Vec<(String, Vec<Package>)> {
    let database = database();
    repos()
        .into_iter()
        .filter(|r| !r.own)
        .map(|r| {
            let text = process::output(PACMAN, &["-Sl", "--dbpath", &database, "--", &r.id]).unwrap_or_default();
            let names: Vec<String> =
                text.lines().filter_map(|l| l.split(' ').nth(1)).filter(|n| is_safe(n) && !is_support(n)).map(|n| format!("{}/{n}", r.id)).collect();
            let packages = if names.len() <= MAX_LOOSE { describe(&names) } else { Vec::new() };
            (r.id, packages)
        })
        .collect()
}

/// Lee el avance de Pacman, que dibuja barras para las personas.
#[derive(Default)]
struct Reader {
    progress: Progress,
    phase: Phase,
    /// Varios a la vez: hay una barra con el total, y las demás no cuentan.
    several: bool,
    /// Línea a medias, a la espera del resto.
    pending: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Preparing,
    Downloading,
    Changing,
}

impl Reader {
    fn feed(&mut self, text: &str) -> Step {
        let readable = plain(text);
        self.progress.heard(&readable);
        self.pending.push_str(&readable);
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            self.line(line.trim());
        }
        self.progress.step()
    }

    fn line(&mut self, line: &str) {
        if line.starts_with(":: Retrieving packages") {
            self.phase = Phase::Downloading;
            self.progress.downloading(0.0);
        } else if line.starts_with(":: Processing package changes") {
            self.phase = Phase::Changing;
            self.progress.installing(0.0);
        } else if let Some(count) = line.strip_prefix("Packages (") {
            self.several = !count.starts_with("1)");
        }
        let Some(percent) = line.strip_suffix('%').and_then(|l| l.rsplit(' ').next()).and_then(|p| p.parse::<f64>().ok()) else { return };
        match self.phase {
            Phase::Preparing => {}
            Phase::Downloading if line.starts_with('(') => {
                // Ya comprueba lo descargado; aún no ha cambiado nada, pero queda un momento.
                self.progress.installing(0.0);
            }
            Phase::Downloading if self.several && !line.starts_with("Total") => {}
            Phase::Downloading => self.progress.downloading(percent / 100.0),
            // `( 2/34) installing mesa  [####] 50%`
            Phase::Changing => {
                let counter = line.strip_prefix('(').and_then(|l| l.split_once(')')).and_then(|(c, _)| c.split_once('/'));
                let numbers = counter.and_then(|(i, n)| Some((i.trim().parse::<f64>().ok()?, n.trim().parse::<f64>().ok()?)));
                if let Some((i, n)) = numbers.filter(|(i, n)| *i >= 1.0 && *n >= 1.0) {
                    self.progress.installing((i - 1.0 + percent / 100.0) / n);
                }
            }
        }
    }
}

/// Una orden de Pacman como administrador.
fn admin(args: &[&str], names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    let mut all: Vec<String> = ["--disable-internal-agent", PACMAN].map(String::from).into();
    all.extend(args.iter().map(|a| a.to_string()));
    if !names.is_empty() {
        all.push("--".into());
        all.extend_from_slice(names);
    }
    let mut reader = Reader::default();
    process::run("pkexec", &all, cancel, |text| progress(reader.feed(text)))
}

/// Con la base de datos del sistema tal como está. Si es tan vieja que esa versión ya no está en el
/// servidor, falla con [`Failure::Outdated`]: antes hay que actualizar el sistema entero.
pub fn install(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    admin(&["-S", "--noconfirm", "--needed"], names, cancel, progress)
}

/// También lo que solo usaba esa app.
pub fn remove(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    admin(&["-Rs", "--noconfirm"], names, cancel, progress)
}

pub fn update_system(cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    admin(&["-Syu", "--noconfirm"], &[], cancel, progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_database_and_the_descriptions() {
        let desc = "%NAME%\nbash\n\n%VERSION%\n5.3.20-1\n\n%SIZE%\n10055840\n\n%VACIO%\n\n%X%\ny\n";
        assert_eq!((field(desc, "NAME"), field(desc, "SIZE"), field(desc, "VACIO"), field(desc, "NO")), (Some("bash"), Some("10055840"), None, None));

        let text = "Repository      : extra\nName            : gimp\nVersion         : 3.2.8-2\nDescription     : GNU Image : Program\nURL             : https://www.gimp.org/\nLicenses        : GPL-3.0-or-later  MIT\nGroups          : None\nOptional Deps   : a: uno\n                  b : dos\nDownload Size   : 23.82 MiB\nInstalled Size  : 151.34 MiB\n\nRepository      : otro\nName            : gimp\nVersion         : 1-1\n\n";
        let p = parse_info(text);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].version.as_str(), p[0].repo.as_str(), p[0].summary.as_str()), ("3.2.8", "extra", "GNU Image : Program"));
        assert_eq!((p[0].download, p[0].license.as_str()), (24_977_080, "GPL-3.0-or-later AND MIT"));
        assert_eq!([parse_size("512.00 B"), parse_size("1.50 KiB"), parse_size("")], [512, 1536, 0]);
    }

    #[test]
    fn ignored_packages_are_not_offered() {
        assert_eq!(parse_upgrades("base 3-3 -> 3-4\nlinux 7.1-1 -> 7.2-1 [ignored]\nglib2 2.90.2-1 -> 2.90.3-1\n"), ["base", "glib2"]);
    }

    #[test]
    fn repositories_of_arch() {
        assert!(["core", "extra", "multilib", "extra-testing", "core-staging"].iter().all(|r| is_official(r)));
        assert!(!is_official("chaotic-aur") && !is_official("endeavouros"));
    }

    #[test]
    fn progress_of_several_packages_follows_the_total() {
        let mut r = Reader::default();
        assert_eq!(r.feed("resolving dependencies...\r\n"), Step::Starting);
        r.feed("\r\nPackages (3) cmatrix-2.0-4  figlet-2.2.5-6  sl-5.05-6\r\n\r\n:: Retrieving packages...\r\n");
        assert_eq!(r.feed("\x1b[3F cmatrix-2.0-4-x86_64  5.4 KiB  0.00 B/s --:-- [####] 100%\r\n"), Step::Downloading(0.0));
        assert_eq!(r.feed("\x1b[2E Total (0/3)  5.4 KiB  0.00 B/s --:-- [##--]  50%\r"), Step::Downloading(0.35));
        assert_eq!(r.feed("(3/3) checking keys in keyring  [####] 100%\r\n"), Step::Installing(0.7));
        r.feed(":: Processing package changes...\r\n");
        assert_eq!(r.feed("( 2/ 2) installing sl  [##--]  50%\r"), Step::Installing(0.7 + 0.3 * 0.75));
        // Lo que hace al terminar no cuenta como otro paquete.
        assert_eq!(r.feed("(1/8) Arming ConditionNeedsUpdate...\r\n"), Step::Installing(0.7 + 0.3 * 0.75));
    }

    #[test]
    fn progress_of_a_single_package() {
        let mut r = Reader::default();
        r.feed("Packages (1) sl-5.05-6\r\n:: Retrieving packages...\r\n");
        assert_eq!(r.feed(" sl-5.05-6-x86_64  10.6 KiB  39.1 KiB/s 00:00 [##--]  50%\r"), Step::Downloading(0.35));
    }
}
