//! Las cuentas y los grupos de este equipo: lo que hay y cómo cambiarlo.
//!
//! - Los cambios de administrador van en un solo script (`scripts/malus-de-users.sh`), con una autorización de
//!   polkit por operación. Las contraseñas viajan por la entrada estándar.
//! - La contraseña propia la cambia `passwd` como cualquier usuario: pide la anterior y, a la vez, le pone la nueva
//!   al llavero. Un administrador puede cambiar la de otra cuenta, pero no la de su llavero.
//! - Los servidores de cuentas (Active Directory, FreeIPA) son de `realmd`, que pide él mismo la autorización.
//!
//! Todo aquí es bloqueante: la interfaz lo llama desde un hilo.

use crate::sharing::{self, Failure, Outcome};
use malus_de_common::accounts::{one_line, PasswordHint, GUEST, SHARING_GROUP};
use malus_de_common::config::LockScreenConfig;
use malus_de_common::i18n::t;
use malus_de_common::pam_auth;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const SCRIPT: &str = include_str!("../../../scripts/malus-de-users.sh");
const ADMIN_GROUPS: [&str; 2] = ["wheel", "sudo"];
/// Lo mínimo que se pide a la contraseña que pone un administrador, como en macOS.
pub(crate) const SHORTEST: usize = 4;

// ---- Lo que hay --------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Admin,
    Standard,
    /// Solo entra a las carpetas compartidas: ni sesión ni carpeta de inicio.
    Sharing,
}

impl Role {
    pub(crate) const ALL: [Self; 3] = [Self::Admin, Self::Standard, Self::Sharing];

    /// Como sale en la lista.
    pub(crate) fn text(self) -> &'static str {
        t(match self {
            Self::Admin => "settings_users.role_admin",
            Self::Standard => "settings_users.role_standard",
            Self::Sharing => "settings_users.role_sharing",
        })
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Standard => "standard",
            Self::Sharing => "sharing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct User {
    pub name: String,
    pub full_name: String,
    pub home: String,
    pub role: Role,
}

impl User {
    pub(crate) fn is_me(&self) -> bool {
        self.name == me()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub users: Vec<User>,
    pub groups: Vec<Group>,
    pub guest: bool,
    /// Se puede entrar sin contraseña con el gestor de inicio de sesión de este equipo.
    pub can_autologin: bool,
    pub autologin: Option<String>,
    pub encrypted: bool,
    /// Se comparten carpetas ahora mismo y si alguien puede verlas sin cuenta.
    pub shares: bool,
    pub guest_shares: bool,
}

/// Si quien usa esta sesión puede administrar el equipo.
pub(crate) fn administers() -> bool {
    let me = me();
    let groups = read("/etc/group");
    let of = |line: &str| {
        let mut fields = line.split(':');
        let name = fields.next().is_some_and(|name| ADMIN_GROUPS.contains(&name));
        name && fields.nth(2).is_some_and(|members| members.split(',').any(|m| m == me))
    };
    groups.lines().any(of)
}

pub(crate) fn me() -> String {
    pam_auth::current_username()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

pub(crate) fn load() -> Snapshot {
    let (users, groups) = parse(&read("/etc/passwd"), &read("/etc/group"));
    let manager = std::fs::canonicalize("/etc/systemd/system/display-manager.service").ok();
    let manager = manager.as_deref().and_then(Path::file_stem).and_then(|name| name.to_str()).unwrap_or_default().to_string();
    let (can_autologin, autologin) = match manager.as_str() {
        "greetd" => (Path::new("/etc/greetd/config.toml").is_file(), greetd_autologin(&read("/etc/greetd/config.toml"))),
        "gdm" | "gdm3" => {
            let file = ["/etc/gdm/custom.conf", "/etc/gdm3/custom.conf", "/etc/gdm3/daemon.conf"].into_iter().find(|f| Path::new(f).is_file());
            (file.is_some(), file.and_then(|f| gdm_autologin(&read(f))))
        }
        _ => (false, None),
    };
    let shares = sharing::load_shares();
    Snapshot {
        guest: read("/etc/passwd").lines().any(|line| line.split(':').next() == Some(GUEST)),
        users,
        groups,
        can_autologin,
        autologin,
        encrypted: encrypted(),
        shares: sharing::files_active() && !shares.is_empty(),
        guest_shares: shares.iter().any(|share| share.guests),
    }
}

/// Las cuentas de este equipo, menos la de invitado: usuario y nombre completo.
pub(crate) fn people() -> Vec<(String, String)> {
    parse(&read("/etc/passwd"), &read("/etc/group")).0.into_iter().map(|user| (user.name, user.full_name)).collect()
}

fn parse(passwd: &str, group: &str) -> (Vec<User>, Vec<Group>) {
    let mut members: HashMap<&str, Vec<String>> = HashMap::new();
    let mut groups = Vec::new();
    for line in group.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        let [name, _, gid, list] = fields.as_slice() else { continue };
        let Ok(gid) = gid.parse::<u32>() else { continue };
        let list: Vec<String> = list.split(',').map(str::trim).filter(|m| !m.is_empty()).map(str::to_string).collect();
        members.insert(name, list.clone());
        if (1000..65534).contains(&gid) {
            groups.push((gid, Group { name: name.to_string(), members: list }));
        }
    }
    let belongs = |group: &str, user: &str| members.get(group).is_some_and(|list| list.iter().any(|m| m == user));

    let mut users = Vec::new();
    let mut primary = Vec::new();
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        let [name, _, uid, gid, about, home, shell] = fields.as_slice() else { continue };
        let (Ok(uid), Ok(gid)) = (uid.parse::<u32>(), gid.parse::<u32>()) else { continue };
        primary.push(gid);
        if !(1000..65534).contains(&uid) || *name == GUEST {
            continue;
        }
        let role = if belongs(SHARING_GROUP, name) {
            Role::Sharing
        } else if shell.ends_with("/nologin") || shell.ends_with("/false") {
            continue;
        } else if ADMIN_GROUPS.iter().any(|group| belongs(group, name)) {
            Role::Admin
        } else {
            Role::Standard
        };
        let full = about.split(',').next().unwrap_or_default().trim();
        let full_name = if full.is_empty() { capitalize(name) } else { full.to_string() };
        users.push((uid, User { name: name.to_string(), full_name, home: home.to_string(), role }));
    }
    users.sort_by_key(|(uid, _)| *uid);
    // El grupo propio de cada cuenta no es de nadie más.
    groups.retain(|(gid, _)| !primary.contains(gid));
    (users.into_iter().map(|(_, user)| user).collect(), groups.into_iter().map(|(_, group)| group).collect())
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().collect::<String>() + chars.as_str())
}

fn greetd_autologin(config: &str) -> Option<String> {
    let table: toml::Table = config.parse().ok()?;
    Some(table.get("initial_session")?.get("user")?.as_str()?.to_string())
}

fn gdm_autologin(config: &str) -> Option<String> {
    let (mut section, mut enabled, mut user) = ("", false, None);
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if let Some((key, value)) = line.split_once('=').filter(|_| section.eq_ignore_ascii_case("[daemon]")) {
            match key.trim() {
                "AutomaticLoginEnable" => enabled = matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "1"),
                "AutomaticLogin" => user = Some(value.trim().to_string()).filter(|user| !user.is_empty()),
                _ => {}
            }
        }
    }
    user.filter(|_| enabled)
}

/// El disco está cifrado y pide su clave al arrancar.
fn encrypted() -> bool {
    let out = Command::new("lsblk").args(["-o", "TYPE", "-rn"]).output();
    out.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).lines().any(|line| line.trim() == "crypt"))
}

// ---- Nombres y contraseñas ----------------------------------------------------------------

/// Un nombre de cuenta sacado del nombre completo: «Ana María Núñez» → «anamarianunez», como en macOS.
pub(crate) fn suggest_name(full: &str) -> String {
    let full = full.to_lowercase();
    let plain = full.chars().filter_map(|c| {
        Some(match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') => c,
            _ => return None,
        })
    });
    // Un nombre de cuenta no empieza por un número ni por un guion.
    plain.skip_while(|c| !c.is_ascii_lowercase()).take(32).collect()
}

/// Lo que acepta cualquier distribución para una cuenta o un grupo.
pub(crate) fn valid_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

/// El nombre completo, sin lo que separa los campos de `/etc/passwd`.
pub(crate) fn clean_full_name(text: &str) -> String {
    one_line(&text.replace([':', ','], " ")).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cuántos caracteres pide el sistema para la contraseña propia.
pub(crate) fn own_shortest() -> usize {
    let stacks = ["/etc/pam.d/passwd", "/etc/pam.d/system-auth", "/etc/pam.d/common-password"].map(read).concat();
    let quality = stacks.lines().map(str::trim).find(|line| line.starts_with("password") && line.contains("pam_pwquality.so"));
    match quality {
        Some(line) => shortest_in(&line.split_whitespace().skip(3).collect::<Vec<_>>().join("\n"))
            .or_else(|| shortest_in(&read("/etc/security/pwquality.conf")))
            .unwrap_or(8),
        None => 6,
    }
}

/// `minlen` de pwquality, que nunca baja de seis.
fn shortest_in(options: &str) -> Option<usize> {
    let values = options.lines().filter_map(|line| line.split_once('=')).filter(|(key, _)| key.trim() == "minlen");
    values.filter_map(|(_, value)| value.trim().parse::<usize>().ok()).next_back().map(|n| n.max(6))
}

// ---- Cambios ------------------------------------------------------------------------------

/// Los errores del script que tienen explicación.
fn explain(failure: Failure) -> Failure {
    let Failure::Message(text) = &failure else { return failure };
    let key = match text.as_str() {
        "@bad_name" => "settings_users.err_name",
        "@exists" => "settings_users.err_exists",
        "@missing" => "settings_users.err_missing",
        "@yourself" => "settings_users.admin_self",
        "@last_admin" => "settings_users.err_last_admin",
        "@logged_in" => "settings_users.err_logged_in",
        "@no_samba" => "settings_users.err_no_samba",
        "@no_archive" => "settings_users.err_no_archive",
        "@no_admin_group" => "settings_users.err_no_admin_group",
        "@autologin_unsupported" => "settings_users.autologin_unsupported",
        "@bad_picture" => "settings_users.err_picture",
        _ => return failure,
    };
    Failure::Message(t(key).to_string())
}

fn run(args: &[&str], stdin: &str) -> Outcome {
    let mut all = vec!["sh", "-c", SCRIPT, "malus-de-users"];
    all.extend(args);
    sharing::pkexec(&all, stdin).map_err(explain)
}

pub(crate) fn create(role: Role, name: &str, full: &str, password: &str, hint: &str) -> Outcome {
    run(&["create", role.verb(), name], &format!("{}\n{password}\n{}\n", clean_full_name(full), one_line(hint)))
}

pub(crate) fn reset_password(name: &str, password: &str, hint: &str) -> Outcome {
    run(&["password", name], &format!("{password}\n{}\n", one_line(hint)))
}

/// Cambia el nombre completo, el permiso de administrar o ambos.
pub(crate) fn edit(name: &str, full: Option<&str>, admin: Option<bool>) -> Outcome {
    let role = match admin {
        Some(true) => "admin",
        Some(false) => "standard",
        None => "same",
    };
    run(&["edit", name, role], &format!("{}\n", full.map(clean_full_name).unwrap_or_default()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Home {
    Archive,
    Keep,
    Erase,
}

pub(crate) fn delete(name: &str, home: Home) -> Outcome {
    let home = match home {
        Home::Archive => "archive",
        Home::Keep => "keep",
        Home::Erase => "erase",
    };
    run(&["delete", name, home], "")
}

pub(crate) fn add_group(name: &str) -> Outcome {
    run(&["group", "add", name], "")
}

pub(crate) fn set_members(group: &str, members: &[String]) -> Outcome {
    run(&["group", "members", group], &members.iter().map(|m| format!("{m}\n")).collect::<String>())
}

pub(crate) fn delete_group(name: &str) -> Outcome {
    run(&["group", "delete", name], "")
}

pub(crate) fn set_autologin(user: Option<&str>) -> Outcome {
    match user {
        Some(user) => run(&["autologin", "on", user], ""),
        None => run(&["autologin", "off"], ""),
    }
}

pub(crate) fn set_guest(on: bool) -> Outcome {
    if on {
        run(&["guest", "on"], &format!("{}\n", t("settings_users.guest_user")))
    } else {
        run(&["guest", "off"], "")
    }
}

/// Guarda el PNG de la imagen de una cuenta donde lo ven la pantalla de inicio de sesión y las demás apps.
pub(crate) fn set_picture(name: &str, png: &[u8]) -> Outcome {
    if name == me() {
        // Para los programas que solo miran en la carpeta de inicio.
        let _ = std::fs::write(glib::home_dir().join(".face"), png);
        // Desde la primera vez el archivo es de su dueño: ya no hace falta permiso.
        let file = Path::new(malus_de_common::accounts::PICTURES_DIR).join(name);
        if file.is_file() && std::fs::write(&file, png).is_ok() {
            return Ok(());
        }
    }
    run(&["picture", name], &glib::base64_encode(png))
}

/// Cambia la contraseña propia. El error viene listo para enseñarse.
pub(crate) fn change_own_password(old: &str, new: &str, hint: &str) -> Result<(), String> {
    if !malus_de_biometrics::verify_password(&me(), old)? {
        return Err(t("settings_users.err_old_password").to_string());
    }
    // Sin terminal: si no, `passwd` preguntaría en la que lanzó Ajustes.
    let (ok, said) = converse("passwd", &[], &format!("{old}\n{new}\n{new}\n")).map_err(|e| format!("passwd: {e}"))?;
    if !ok {
        return Err(password_complaint(&said).unwrap_or_else(|| t("settings_users.err_password").to_string()));
    }
    let mut lock = LockScreenConfig::load();
    lock.password_hint = one_line(hint);
    let _ = lock.save();
    Ok(())
}

/// Ejecuta un programa que pregunta por la terminal, dándole las respuestas por la entrada estándar.
fn converse(program: &str, args: &[&str], answers: &str) -> std::io::Result<(bool, String)> {
    let mut child =
        Command::new("setsid").args(["-w", program]).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(answers.as_bytes());
    }
    let out = child.wait_with_output()?;
    Ok((out.status.success(), [out.stderr, out.stdout].map(|text| String::from_utf8_lossy(&text).into_owned()).join("\n")))
}

/// Lo que dice PAM de una contraseña que no acepta: «CONTRASEÑA INCORRECTA: tiene menos de 8 caracteres».
fn password_complaint(said: &str) -> Option<String> {
    said.lines().find_map(|line| {
        // La pregunta va en la misma línea; el aviso es lo que sigue a las mayúsculas.
        let (before, reason) = line.rsplit_once(": ")?;
        let label = before.rsplit(": ").next().unwrap_or(before);
        let shouts = label.chars().filter(|c| c.is_alphabetic()).count() > 3 && !label.chars().any(char::is_lowercase);
        shouts.then(|| capitalize(reason.trim().trim_end_matches('.')) + ".").filter(|reason| reason.len() > 1)
    })
}

// ---- Servidores de cuentas -----------------------------------------------------------------

pub(crate) fn servers() -> Vec<String> {
    if !sharing::installed("realm") {
        return Vec::new();
    }
    let out = Command::new("realm").args(["list", "--name-only"]).output();
    out.map(|out| String::from_utf8_lossy(&out.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

fn valid_domain(domain: &str) -> bool {
    !domain.is_empty() && !domain.starts_with(['-', '.']) && domain.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

/// Instala una fuente con emojis en color, para la imagen de la cuenta.
pub(crate) fn install_emoji() -> Outcome {
    run(&["emoji", "install"], "")
}

pub(crate) fn join_server(domain: &str, user: &str, password: &str) -> Outcome {
    if !valid_domain(domain) || user.is_empty() || user.starts_with('-') {
        return Err(Failure::Message(t("settings_users.err_server").to_string()));
    }
    if !sharing::installed("realm") {
        run(&["servers", "install"], "")?;
    }
    realm(&["join", "--user", user, domain], &format!("{password}\n"))
}

pub(crate) fn leave_server(domain: &str) -> Outcome {
    realm(&["leave", domain], "")
}

fn realm(args: &[&str], answers: &str) -> Outcome {
    let (ok, said) = converse("realm", args, answers).map_err(|e| Failure::Message(format!("realm: {e}")))?;
    if ok {
        return Ok(());
    }
    if said.contains("Not authorized") {
        return Err(Failure::Cancelled);
    }
    let last = said.lines().map(str::trim).rfind(|line| line.starts_with("realm: ")).unwrap_or("realm");
    Err(Failure::Message(last.trim_start_matches("realm: ").to_string()))
}

/// La pista de la contraseña propia.
pub(crate) fn own_hint() -> String {
    PasswordHint::load(&me()).map_or_else(|| LockScreenConfig::load().password_hint, |hint| hint.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "\
root:x:0:0:root:/root:/bin/bash
greeter:x:1005:1005::/home/greeter:/sbin/nologin
beto:x:1001:1001::/home/beto:/bin/zsh
ana:x:1000:1000:Ana López,,555:/home/ana:/bin/bash
carla:x:1002:1002:Carla:/nonexistent:/usr/bin/nologin
malus-guest:x:1003:1003:Usuario invitado:/home/malus-guest:/bin/bash
nobody:x:65534:65534:Nobody:/:/sbin/nologin
";
    const GROUP: &str = "\
wheel:x:10:ana
malus-sharing:x:990:carla
ana:x:1000:
beto:x:1001:
greeter:x:1005:
familia:x:1006:ana,beto
";

    #[test]
    fn reads_people_and_their_groups() {
        let (users, groups) = parse(PASSWD, GROUP);
        let seen: Vec<_> = users.iter().map(|u| (u.name.as_str(), u.full_name.as_str(), u.role)).collect();
        assert_eq!(seen, [("ana", "Ana López", Role::Admin), ("beto", "Beto", Role::Standard), ("carla", "Carla", Role::Sharing)]);
        assert_eq!(groups, [Group { name: "familia".into(), members: vec!["ana".into(), "beto".into()] }]);
    }

    #[test]
    fn debian_admins_are_in_sudo() {
        let (users, _) = parse(PASSWD, "sudo:x:27:beto\n");
        assert_eq!(users.iter().map(|u| u.role).collect::<Vec<_>>(), [Role::Standard, Role::Admin]);
    }

    #[test]
    fn suggests_and_checks_account_names() {
        assert_eq!(suggest_name("Ana María Núñez"), "anamarianunez");
        assert_eq!(suggest_name("  7 Ángel-2 "), "angel-2");
        assert_eq!(suggest_name("日本"), "");
        for good in ["ana", "_ana", "ana-2"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["", "Ana", "2ana", "-ana", "ana lópez", "ana;x", &"a".repeat(33)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(clean_full_name(" Ana:  López, hija\n"), "Ana López hija");
    }

    #[test]
    fn knows_who_enters_without_a_password() {
        assert_eq!(greetd_autologin("[default_session]\nuser = \"greeter\"\n"), None);
        assert_eq!(greetd_autologin("[initial_session]\ncommand = \"x\"\nuser = \"ana\"\n").as_deref(), Some("ana"));
        assert_eq!(gdm_autologin("[daemon]\nAutomaticLoginEnable=True\nAutomaticLogin=ana\n[security]\n").as_deref(), Some("ana"));
        assert_eq!(gdm_autologin("[daemon]\nAutomaticLoginEnable=False\nAutomaticLogin=ana\n"), None);
        assert_eq!(gdm_autologin("[security]\nAutomaticLoginEnable=True\nAutomaticLogin=ana\n"), None);
    }

    #[test]
    fn reads_the_shortest_password() {
        assert_eq!(shortest_in("# minlen = 9\nminlen = 12\n"), Some(12));
        assert_eq!(shortest_in("retry=3\nminlen=2"), Some(6));
        assert_eq!(shortest_in("# minlen = 8\n"), None);
    }

    #[test]
    fn finds_why_a_password_was_rejected() {
        let said = "Contraseña actual: Nueva contraseña: CONTRASEÑA INCORRECTA: La contraseña tiene menos de 8 caracteres\npasswd: Error de manipulación\n";
        assert_eq!(password_complaint(said).as_deref(), Some("La contraseña tiene menos de 8 caracteres."));
        let said = "BAD PASSWORD: The password fails the dictionary check - it is too simplistic/systematic\n";
        assert_eq!(password_complaint(said).as_deref(), Some("The password fails the dictionary check - it is too simplistic/systematic."));
        assert_eq!(password_complaint("passwd: Authentication token manipulation error\n"), None);
    }

    #[test]
    fn every_script_error_has_an_explanation() {
        let keys = SCRIPT.split("'@").skip(1).filter_map(|rest| rest.split('\'').next());
        for key in keys.filter(|key| *key != "no_password") {
            let explained = explain(Failure::Message(format!("@{key}")));
            assert!(!matches!(&explained, Failure::Message(text) if text.starts_with('@') || text.contains("settings_users.")), "{key}");
        }
    }

    #[test]
    fn only_domains_reach_realmd() {
        assert!(valid_domain("ad.example.com"));
        for bad in ["", "-x", "a b", "a;b"] {
            assert!(!valid_domain(bad), "{bad}");
        }
    }
}
