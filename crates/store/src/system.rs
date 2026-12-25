//! El gestor de paquetes de la distribución: DNF en Fedora, APT en Debian y Ubuntu, y Pacman en
//! Arch. Aquí se elige cuál es; cada uno tiene su módulo.
//!
//! Consultar no pide permisos. Instalar, quitar y actualizar pasan por el diálogo de contraseña del
//! escritorio (`pkexec`).

use crate::process::{self, Cancel, Failure, Step};
use crate::{apt, pacman, rpm};
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Dnf,
    Apt,
    Pacman,
}

/// Lo que dice `/etc/os-release`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Release {
    id: String,
    like: String,
    name: String,
}

fn parse_release(text: &str) -> Release {
    let get = |key: &str| {
        let value = text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
        value.unwrap_or("").trim_matches(['"', '\'']).to_string()
    };
    Release { id: get("ID").to_lowercase(), like: get("ID_LIKE").to_lowercase(), name: get("NAME") }
}

fn release() -> &'static Release {
    static RELEASE: OnceLock<Release> = OnceLock::new();
    RELEASE.get_or_init(|| parse_release(&std::fs::read_to_string("/etc/os-release").unwrap_or_default()))
}

/// El gestor de una distribución. Manda la familia y no lo que esté instalado: en Fedora puede
/// haber un `apt` y en Debian un `pacman`, que no gobiernan el sistema.
fn choose(release: &Release, has: impl Fn(Manager) -> bool) -> Option<Manager> {
    let family = |names: &[&str]| std::iter::once(release.id.as_str()).chain(release.like.split_whitespace()).any(|id| names.contains(&id));
    let own = if family(&["fedora", "rhel", "centos"]) {
        Some(Manager::Dnf)
    } else if family(&["debian", "ubuntu"]) {
        Some(Manager::Apt)
    } else if family(&["arch", "archlinux"]) {
        Some(Manager::Pacman)
    } else {
        None
    };
    match own {
        Some(m) => has(m).then_some(m),
        None => [Manager::Dnf, Manager::Apt, Manager::Pacman].into_iter().find(|m| has(*m)),
    }
}

/// El de este equipo; `None` si no es ninguno de los que se conocen.
pub fn manager() -> Option<Manager> {
    static MANAGER: OnceLock<Option<Manager>> = OnceLock::new();
    *MANAGER.get_or_init(|| {
        choose(release(), |m| {
            Path::new(match m {
                Manager::Dnf => rpm::DNF,
                Manager::Apt => apt::APT,
                Manager::Pacman => pacman::PACMAN,
            })
            .exists()
        })
    })
}

/// La distribución, como la llama todo el mundo.
fn short_name(release: &Release) -> &str {
    match release.id.as_str() {
        "fedora" => "Fedora",
        "debian" => "Debian",
        "ubuntu" => "Ubuntu",
        "arch" => "Arch Linux",
        _ if release.name.is_empty() => "Linux",
        _ => &release.name,
    }
}

pub fn distribution() -> &'static str {
    short_name(release())
}

/// Si un origen que dice llamarse `origin` es de la propia distribución o de aquella de la que
/// deriva: «debian-trixie-main», «Ubuntu».
pub fn is_own_origin(origin: &str) -> bool {
    belongs(origin, release())
}

fn belongs(origin: &str, release: &Release) -> bool {
    let origin = origin.to_lowercase();
    std::iter::once(release.id.as_str()).chain(release.like.split_whitespace()).any(|id| !id.is_empty() && origin.starts_with(id))
}

/// El tipo de paquete, para distinguirlo de Flatpak.
pub fn format() -> &'static str {
    match manager() {
        Some(Manager::Apt) => "DEB",
        Some(Manager::Pacman) => "Pacman",
        _ => "RPM",
    }
}

/// Nombre de paquete o de repositorio que puede ir en una orden.
pub fn is_safe(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['-', '@']) && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-+:@".contains(c))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    pub size: u64,
}

/// Un paquete de un repositorio.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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

/// La versión del programa, sin lo que añade quien lo empaqueta: `1:3.0.4+dfsg-3+deb13u1` es 3.0.4.
pub(crate) fn upstream(version: &str) -> String {
    let v = version.split_once(':').map_or(version, |(_, v)| v);
    let v = v.rsplit_once('-').map_or(v, |(v, _)| v);
    let cut = ["+dfsg", "+ds", "+repack", "~dfsg", "~ds"].iter().filter_map(|s| v.find(s)).min().unwrap_or(v.len());
    v[..cut].to_string()
}

/// Paquetes que acompañan a otros y no se instalan por sí mismos.
pub(crate) fn is_support(name: &str) -> bool {
    const ENDS: [&str; 15] = [
        "-debuginfo", "-debugsource", "-devel", "-libs", "-doc", "-docs", "-common", "-keyring", "-release", "-selinux", "-dev", "-dbg", "-dbgsym",
        "-debug", "-mirrorlist",
    ];
    ENDS.iter().any(|s| name.ends_with(s))
}

/// Todo lo instalado, por nombre de paquete.
pub fn installed() -> HashMap<String, Installed> {
    match manager() {
        Some(Manager::Dnf) => rpm::installed(),
        Some(Manager::Apt) => apt::installed(),
        Some(Manager::Pacman) => pacman::installed(),
        None => HashMap::new(),
    }
}

/// Actualizaciones pendientes de paquetes instalados.
pub fn updates() -> Vec<Package> {
    match manager() {
        Some(Manager::Dnf) => rpm::updates(),
        Some(Manager::Apt) => apt::updates(),
        Some(Manager::Pacman) => pacman::updates(),
        None => Vec::new(),
    }
}

/// Datos de un paquete concreto.
pub fn info(name: &str) -> Option<Package> {
    if !is_safe(name) {
        return None;
    }
    match manager()? {
        Manager::Dnf => rpm::info(name),
        Manager::Apt => apt::info(name),
        Manager::Pacman => pacman::info(name),
    }
}

/// Los archivos que puso un paquete instalado.
pub fn files_of(package: &str) -> Vec<String> {
    let text = match manager() {
        Some(Manager::Dnf) => process::output("rpm", &["-ql", "--", package]),
        Some(Manager::Apt) => process::output("dpkg-query", &["-L", "--", package]),
        Some(Manager::Pacman) => process::output(pacman::PACMAN, &["-Qlq", "--", package]),
        None => return Vec::new(),
    };
    text.unwrap_or_default().lines().map(String::from).collect()
}

/// Los repositorios de terceros y lo que ofrece cada uno, con el nombre que se le enseña al usuario.
pub fn third_party() -> Vec<(String, Vec<Package>)> {
    match manager() {
        Some(Manager::Dnf) => {
            crate::sources::third_party_repos().into_iter().map(|(id, title)| (title, rpm::repo_packages(&id))).collect()
        }
        Some(Manager::Apt) => apt::third_party(),
        Some(Manager::Pacman) => pacman::third_party(),
        None => Vec::new(),
    }
}

/// Las actualizaciones del sistema se instalan al reiniciar. Solo DNF sabe hacerlo por sí mismo; con
/// los demás se instalan en el momento, como hacen quienes los usan.
pub fn updates_on_reboot() -> bool {
    manager() == Some(Manager::Dnf)
}

/// Arch no admite actualizar unos paquetes sí y otros no: va todo junto.
pub fn updates_all_at_once() -> bool {
    manager() == Some(Manager::Pacman)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verb {
    Install,
    Remove,
    Upgrade,
}

fn packages(verb: Verb, names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    if let Some(bad) = names.iter().find(|n| !is_safe(n)) {
        return Err(Failure::Other(format!("nombre no válido: {bad}")));
    }
    match (manager().ok_or_else(unsupported)?, verb) {
        (Manager::Dnf, Verb::Install) => rpm::install(names, cancel, progress),
        (Manager::Dnf, Verb::Remove) => rpm::remove(names, cancel, progress),
        (Manager::Dnf, Verb::Upgrade) => rpm::upgrade(names, cancel, progress),
        (Manager::Apt, Verb::Install) => apt::install(names, cancel, progress),
        (Manager::Apt, Verb::Remove) => apt::remove(names, cancel, progress),
        (Manager::Apt, Verb::Upgrade) => apt::upgrade(names, cancel, progress),
        (Manager::Pacman, Verb::Install) => pacman::install(names, cancel, progress),
        (Manager::Pacman, Verb::Remove) => pacman::remove(names, cancel, progress),
        (Manager::Pacman, Verb::Upgrade) => pacman::update_system(cancel, progress),
    }
}

fn unsupported() -> Failure {
    Failure::Other("no se conoce el gestor de paquetes de este sistema".into())
}

pub fn install(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    packages(Verb::Install, names, cancel, progress)
}

pub fn remove(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    packages(Verb::Remove, names, cancel, progress)
}

pub fn upgrade(names: &[String], cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    packages(Verb::Upgrade, names, cancel, progress)
}

/// Pone al día el sistema o, si [`updates_on_reboot`], lo deja descargado para hacerlo al reiniciar.
pub fn update_system(cancel: &Cancel, progress: &mut dyn FnMut(Step)) -> Result<(), Failure> {
    match manager().ok_or_else(unsupported)? {
        Manager::Dnf => rpm::prepare_system_update(cancel, progress),
        Manager::Apt => apt::update_system(cancel, progress),
        Manager::Pacman => pacman::update_system(cancel, progress),
    }
}

/// Reinicia e instala lo que [`update_system`] dejó descargado.
pub fn reboot_and_update() -> Result<(), Failure> {
    rpm::reboot_and_update()
}

/// Avance de una orden: la descarga hasta el 70 % y la instalación, el resto. Nunca retrocede.
#[derive(Default)]
pub(crate) struct Progress {
    /// La orden ya ha escrito algo: la contraseña está dada.
    started: bool,
    stage: Stage,
    best: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    #[default]
    Preparing,
    Downloading,
    Installing,
}

impl Progress {
    /// Lo que acaba de escribir. Si se cancela la contraseña, quien escribe es `pkexec`.
    pub fn heard(&mut self, readable: &str) {
        self.started |= !readable.trim().is_empty() && !readable.contains("Error executing command");
    }

    pub fn downloading(&mut self, fraction: f64) {
        self.stage = self.stage.max(Stage::Downloading);
        if self.stage == Stage::Downloading {
            self.best = self.best.max(0.7 * fraction.clamp(0.0, 1.0));
        }
    }

    pub fn installing(&mut self, fraction: f64) {
        self.stage = Stage::Installing;
        self.best = self.best.max(0.7 + 0.3 * fraction.clamp(0.0, 1.0));
    }

    pub fn step(&self) -> Step {
        match self.stage {
            Stage::Installing => Step::Installing(self.best),
            Stage::Downloading => Step::Downloading(self.best),
            Stage::Preparing if self.started => Step::Starting,
            Stage::Preparing => Step::Asking,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Release {
        parse_release(text)
    }

    #[test]
    fn the_family_decides_the_manager() {
        let all = |_| true;
        for (text, want, name) in [
            ("NAME=\"Fedora Linux\"\nID=fedora\n", Manager::Dnf, "Fedora"),
            ("NAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nID=debian\n", Manager::Apt, "Debian"),
            ("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n", Manager::Apt, "Ubuntu"),
            ("NAME=\"Linux Mint\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n", Manager::Apt, "Linux Mint"),
            ("NAME=\"Arch Linux\"\nID=arch\n", Manager::Pacman, "Arch Linux"),
            ("NAME=\"EndeavourOS\"\nID=endeavouros\nID_LIKE=arch\n", Manager::Pacman, "EndeavourOS"),
        ] {
            assert_eq!(choose(&of(text), all), Some(want), "{text}");
            assert_eq!(short_name(&of(text)), name);
        }
        // Un `apt` en Fedora no sirve si falta DNF; en una desconocida, vale lo que haya.
        assert_eq!(choose(&of("ID=fedora\n"), |m| m == Manager::Apt), None);
        assert_eq!(choose(&of("ID=rara\n"), |m| m == Manager::Pacman), Some(Manager::Pacman));
        assert_eq!(choose(&of(""), |_| false), None);
    }

    #[test]
    fn origins_of_the_distribution() {
        let mint = of("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n");
        assert!(belongs("Ubuntu", &mint) && belongs("debian-trixie-main", &mint) && belongs("linuxmint", &mint));
        assert!(!belongs("Google LLC", &mint) && !belongs("LP-PPA-x", &mint));
        assert!(!belongs("x", &of("")));
    }

    #[test]
    fn versions_without_packaging() {
        for (full, want) in [
            ("3.0.4-3+deb13u11", "3.0.4"),
            ("1:2.38.1-5", "2.38.1"),
            ("5.2.1+dfsg-1", "5.2.1"),
            ("26.12.0-2", "26.12.0"),
            ("1:1.4.370.0-1", "1.4.370.0"),
            ("20250101", "20250101"),
            ("0-r1-2", "0-r1"),
        ] {
            assert_eq!(upstream(full), want, "{full}");
        }
    }

    #[test]
    fn options_are_not_names() {
        assert!(is_safe("copr:copr.fedorainfracloud.org:zeno:x") && is_safe("gtk+") && is_safe("libstdc++6"));
        for bad in ["", "-y", "@grupo", "a b", "a;b", "../x"] {
            assert!(!is_safe(bad), "{bad}");
        }
    }

    #[test]
    fn progress_never_goes_back() {
        let mut p = Progress::default();
        p.heard("Error executing command as another user: Request dismissed");
        assert_eq!(p.step(), Step::Asking);
        p.heard("Reading");
        assert_eq!(p.step(), Step::Starting);
        p.downloading(1.0);
        p.downloading(0.2);
        assert_eq!(p.step(), Step::Downloading(0.7));
        p.installing(0.5);
        p.downloading(0.1);
        assert_eq!(p.step(), Step::Installing(0.85));
    }
}
