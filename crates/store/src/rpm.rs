//! Paquetes del sistema, por DNF. Consultar no pide permisos; instalar, quitar y actualizar pasan
//! por el diálogo de contraseña del escritorio (`pkexec`).

use crate::process::{self, announced, plain, Cancel, Failure, Step};
use std::collections::HashMap;

const DNF: &str = "/usr/bin/dnf5";

pub fn available() -> bool {
    std::path::Path::new(DNF).exists()
}

/// Nombre de paquete o de repositorio que puede ir en una orden.
pub fn is_safe(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-+:".contains(c))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    pub size: u64,
}

/// Todo lo instalado, por nombre de paquete.
pub fn installed() -> HashMap<String, Installed> {
    process::output("rpm", &["-qa", "--qf", "%{name}\t%{version}\t%{size}\n"])
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut f = line.split('\t');
            let (name, version, size) = (f.next()?, f.next()?, f.next()?);
            Some((name.to_string(), Installed { version: version.into(), size: size.parse().unwrap_or(0) }))
        })
        .collect()
}

/// Un paquete de un repositorio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub download: u64,
    pub installed: u64,
    pub repo: String,
    pub url: String,
    pub license: String,
    pub summary: String,
}

const FORMAT: &str = "%{name}\t%{version}\t%{downloadsize}\t%{installsize}\t%{repoid}\t%{url}\t%{license}\t%{summary}\n";

fn parse_packages(text: &str) -> Vec<Package> {
    let mut list: Vec<Package> = text
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            let [name, version, download, installed, repo, url, license, summary, ..] = f[..] else { return None };
            Some(Package {
                name: name.into(),
                version: version.into(),
                download: download.parse().unwrap_or(0),
                installed: installed.parse().unwrap_or(0),
                repo: repo.into(),
                url: url.into(),
                license: license.into(),
                summary: summary.into(),
            })
        })
        .collect();
    // El mismo paquete puede salir por cada arquitectura.
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list.dedup_by(|a, b| a.name == b.name);
    list
}

fn repoquery(args: &[&str]) -> Vec<Package> {
    let all = [&["-q", "repoquery", "--latest-limit=1", "--qf", FORMAT], args].concat();
    process::output(DNF, &all).map_or_else(
        |e| {
            tracing::warn!("Consulta de paquetes: {e}");
            Vec::new()
        },
        |t| parse_packages(&t),
    )
}

/// Actualizaciones pendientes de paquetes instalados.
pub fn updates() -> Vec<Package> {
    repoquery(&["--upgrades"])
}

/// Datos de unos paquetes concretos.
pub fn info(name: &str) -> Option<Package> {
    if !is_safe(name) {
        return None;
    }
    repoquery(&["--available", name]).into_iter().next()
}

/// Lo que ofrece un repositorio. Los que traen apps marcadas como tales dan solo esas; los que no
/// (muchos de un solo programa), todo lo que no sea material de desarrollo.
pub fn repo_packages(repo: &str) -> Vec<Package> {
    if !is_safe(repo) {
        return Vec::new();
    }
    let only = format!("--repo={repo}");
    let apps = repoquery(&[&only, "--whatprovides", "application()"]);
    if !apps.is_empty() {
        return apps;
    }
    let all: Vec<Package> = repoquery(&[&only]).into_iter().filter(|p| !is_support(&p.name)).collect();
    if all.len() <= 60 { all } else { Vec::new() }
}

/// Paquetes que acompañan a otros y no se instalan por sí mismos.
fn is_support(name: &str) -> bool {
    ["-debuginfo", "-debugsource", "-devel", "-libs", "-doc", "-docs", "-common", "-keyring", "-release", "-selinux"]
        .iter()
        .any(|s| name.ends_with(s))
}

/// Avance de DNF: la descarga hasta el 70 % y la instalación, el resto.
#[derive(Default)]
struct Progress {
    /// DNF ya ha escrito algo: la contraseña está dada.
    started: bool,
    installing: bool,
    downloading: bool,
    best: f64,
}

impl Progress {
    fn feed(&mut self, text: &str) -> Step {
        let readable = plain(text);
        // Si se cancela la contraseña, quien escribe es `pkexec`.
        self.started |= !readable.trim().is_empty() && !readable.contains("Error executing command");
        self.downloading |= readable.contains("Need to download") || readable.contains("Total size of inbound");
        self.installing |= readable.contains("Running transaction") || readable.contains("Verify package files");
        if let Some(p) = announced(text).last() {
            let done = match (self.installing, self.downloading) {
                (true, _) => 0.7 + 0.3 * p / 100.0,
                (_, true) => 0.7 * p / 100.0,
                _ => return Step::Starting,
            };
            self.best = self.best.max(done.min(1.0));
        }
        match (self.installing, self.downloading) {
            (true, _) => Step::Installing(self.best),
            (_, true) => Step::Downloading(self.best),
            _ if self.started => Step::Starting,
            _ => Step::Asking,
        }
    }
}

/// Una orden de DNF como administrador.
fn dnf(args: &[&str], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    let mut all = vec!["--disable-internal-agent".to_string(), DNF.into()];
    all.extend(args.iter().map(|a| a.to_string()));
    let mut state = Progress::default();
    process::run("pkexec", &all, cancel, |text| progress(state.feed(text)))
}

fn packages(verb: &str, names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    if let Some(bad) = names.iter().find(|n| !is_safe(n)) {
        return Err(Failure::Other(format!("nombre no válido: {bad}")));
    }
    let mut args = vec!["-y", verb];
    args.extend(names.iter().map(String::as_str));
    dnf(&args, cancel, progress)
}

pub fn install(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    packages("install", names, cancel, progress)
}

pub fn remove(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    packages("remove", names, cancel, progress)
}

pub fn upgrade(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    packages("upgrade", names, cancel, progress)
}

/// Descarga las actualizaciones del sistema para instalarlas al reiniciar, con nada en marcha.
pub fn prepare_system_update(cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    dnf(&["-y", "upgrade", "--offline"], cancel, progress)
}

/// Reinicia y las instala.
pub fn reboot_and_update() -> Result<(), Failure> {
    dnf(&["-y", "offline", "reboot"], &Cancel::default(), &mut |_| {})
}

/// Una orden de configuración de repositorios.
pub fn configure(args: &[&str]) -> Result<(), Failure> {
    dnf(args, &Cancel::default(), &mut |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_packages_once_each() {
        let p = parse_packages("b\t2\t10\t20\tr\thttps://b\tMIT\tUna b\nb\t2\t10\t20\tr\thttps://b\tMIT\tUna b\na\t1\t1\t2\tr\t\tGPL\t\nrota\n");
        assert_eq!(p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(p[1].summary, "Una b");
    }

    #[test]
    fn progress_goes_from_download_to_transaction() {
        let mut p = Progress::default();
        assert_eq!(p.feed("Error executing command as another user: Request dismissed\r\n"), Step::Asking);
        assert_eq!(p.feed("Updating and loading repositories:\x1b]9;4;1;80\x1b\\"), Step::Starting);
        assert_eq!(p.feed("Need to download 8 MiB.\r\n"), Step::Downloading(0.0));
        assert_eq!(p.feed("[1/2] a 50%\x1b]9;4;1;50\x1b\\"), Step::Downloading(0.35));
        assert_eq!(p.feed("Running transaction\r\n[1/4] x\x1b]9;4;1;50\x1b\\"), Step::Installing(0.85));
        assert_eq!(p.feed("\x1b]9;4;1;100\x1b\\"), Step::Installing(1.0));
    }

    #[test]
    fn options_are_not_names() {
        assert!(is_safe("copr:copr.fedorainfracloud.org:zeno:x") && is_safe("gtk+"));
        for bad in ["", "-y", "a b", "a;b", "../x"] {
            assert!(!is_safe(bad), "{bad}");
        }
    }
}
