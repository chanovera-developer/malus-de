//! Qué se va a autorizar, dicho en el idioma activo.
//!
//! polkit solo da un texto en inglés con la orden recortada. Aquí se redacta a partir de la orden
//! exacta (que el agente lee del propio `pkexec`) o del identificador de la acción; nunca de lo que
//! diga quien la pide. Lo que no se reconoce por completo se enseña tal cual, sin adornarlo.

use malus_de_common::i18n::{current_language, t, tf_for, Language};

/// Lo que se sabe de la petición.
pub struct Facts<'a> {
    pub action_id: &'a str,
    /// Texto de polkit, por si no hay nada mejor.
    pub message: &'a str,
    /// Orden que `pkexec` ejecutará como root, con sus argumentos.
    pub command: &'a [String],
    /// Programa de Malus que la pide, ya comprobado por el agente.
    pub requester: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub title: String,
    pub confirm: String,
    /// La orden entera, para quien quiera verla.
    pub detail: Option<String>,
}

/// Una acción reconocida: su frase en el catálogo, los datos que lleva y el botón que le toca.
#[derive(Debug, PartialEq, Eq)]
struct Deed {
    key: &'static str,
    args: Vec<(&'static str, String)>,
    confirm: &'static str,
}

const MODIFY: &str = "confirm";
const ALLOW: &str = "confirm_allow";

fn deed(key: &'static str) -> Option<Deed> {
    Some(Deed { key, args: Vec::new(), confirm: MODIFY })
}

impl Deed {
    fn with(mut self, name: &'static str, value: &str) -> Self {
        self.args.push((name, short(value, 48)));
        self
    }

    fn button(mut self, confirm: &'static str) -> Self {
        self.confirm = confirm;
        self
    }
}

pub fn describe(facts: &Facts) -> Prompt {
    describe_in(current_language(), facts)
}

fn describe_in(lang: Language, facts: &Facts) -> Prompt {
    let say = |key: &str, args: &[(&str, &str)]| tf_for(lang, &format!("polkit_agent.{key}"), args);
    let detail = (!facts.command.is_empty()).then(|| short(&facts.command.join(" "), 400));
    let deed = if facts.command.is_empty() {
        from_action(facts.action_id)
    } else {
        from_command(facts.command, facts.requester.is_some())
    };
    let app = facts.requester.and_then(app_key).map(|key| say(key, &[]));
    let sentence = |what: &str| match &app {
        Some(app) => say("app_wants", &[("app", app), ("action", what)]),
        None => say("someone_wants", &[("action", what)]),
    };
    let (title, confirm) = match deed {
        Some(deed) => {
            let args: Vec<(&str, &str)> = deed.args.iter().map(|(k, v)| (*k, v.as_str())).collect();
            (sentence(&say(&format!("do.{}", deed.key), &args)), deed.confirm)
        }
        None if !facts.command.is_empty() => {
            let command = short(&facts.command.join(" "), 90);
            (sentence(&say("do.run", &[("command", &command)])), ALLOW)
        }
        None if facts.action_id == PKEXEC => (sentence(&say("do.run_unknown", &[])), ALLOW),
        None if facts.message.trim().is_empty() => (sentence(&say("do.unknown", &[])), ALLOW),
        None => (facts.message.to_string(), ALLOW),
    };
    Prompt { title, confirm: say(confirm, &[]), detail }
}

const PKEXEC: &str = "org.freedesktop.policykit.exec";

fn app_key(program: &str) -> Option<&'static str> {
    Some(match program {
        "malus-de-settings" => "app_settings",
        "malus-de-store" => "app_store",
        "malus-de-link" => "app_link",
        _ => return None,
    })
}

/// Una línea, sin caracteres invisibles (ni los que invierten el sentido del texto) y con el centro
/// recortado si es larga: así se siguen viendo el principio y el final.
fn short(text: &str, max: usize) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() <= max {
        return clean;
    }
    let tail = max / 3;
    let head: String = chars[..max - tail - 1].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{head}…{end}")
}

/// Nombre de paquete corriente: ni opciones, ni rutas, ni direcciones, ni grupos.
fn is_package(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._+-:~^".contains(c))
}

/// `from_malus`: la pide un programa de Malus. Solo entonces se da por bueno lo que dicen de sí
/// mismos sus guiones, que viajan dentro de `sh -c`.
fn from_command(argv: &[String], from_malus: bool) -> Option<Deed> {
    let program = std::path::Path::new(&argv[0]);
    let name = program.file_name()?.to_str()?;
    let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    if from_malus && name == "malus-de-phone-camera-setup.sh" && args.is_empty() {
        return deed("phone_camera");
    }
    // Sin ruta, `pkexec` busca en el PATH de quien lo llama: solo se confía en Malus.
    let system = program.parent().is_some_and(|dir| {
        ["/usr/bin", "/usr/sbin", "/bin", "/sbin"].iter().any(|d| dir == std::path::Path::new(d))
    });
    if !system && !(from_malus && !argv[0].contains('/')) {
        return None;
    }
    match (name, args.as_slice()) {
        ("dnf" | "dnf5", args) => dnf(args),
        // La Tienda le pone a APT que no haga preguntas; con cualquier otra variable se enseña tal cual.
        ("env", ["DEBIAN_FRONTEND=noninteractive", "/usr/bin/apt-get", args @ ..]) => apt(args),
        ("apt" | "apt-get", args) => apt(args),
        ("pacman", ["-S", "--noconfirm", "--needed", "--", names @ ..]) => packages("install", names),
        ("pacman", ["-R" | "-Rs", "--noconfirm", "--", names @ ..]) => packages("remove", names),
        ("pacman", ["-Syu", "--noconfirm"]) => Some(deed("system_upgrade")?.button("confirm_update")),
        ("rm", ["-f", "--", file]) => {
            let repo = file.strip_prefix("/etc/yum.repos.d/")?.strip_suffix(".repo")?;
            (!repo.contains('/')).then(|| deed("source_remove"))?.map(|d| d.with("name", repo).button("confirm_remove"))
        }
        ("tee", ["--", path]) if path.starts_with("/sys/class/power_supply/") && !path.contains("..") => deed("charge_limit"),
        ("cupsenable", ["--", printer]) => Some(deed("printer_resume")?.with("name", printer)),
        ("cupsdisable", ["--", printer]) => Some(deed("printer_pause")?.with("name", printer)),
        ("lpadmin", ["-x", printer]) => Some(deed("printer_remove")?.with("name", printer).button("confirm_remove")),
        ("lpadmin", ["-p", printer, "-E", "-v", ..]) => Some(deed("printer_add")?.with("name", printer)),
        ("systemctl", args) => systemctl(args),
        ("timedatectl", ["set-ntp", "true"]) => deed("clock_auto_on"),
        ("timedatectl", ["set-ntp", "false"]) => deed("clock_auto_off"),
        ("authselect", ["enable-feature", "with-fingerprint"]) => deed("fingerprint_login_on"),
        ("authselect", ["disable-feature", "with-fingerprint"]) => deed("fingerprint_login_off"),
        ("sh", ["-c", script, rest @ ..]) if from_malus => malus_script(script, rest),
        _ => None,
    }
}

fn packages(verb: &str, names: &[&str]) -> Option<Deed> {
    if names.is_empty() || !names.iter().all(|n| is_package(n)) {
        return None;
    }
    let (one, many, confirm) = match verb {
        "install" => ("install", "install_many", "confirm_install"),
        "remove" => ("remove", "remove_many", "confirm_remove"),
        "upgrade" => ("upgrade", "upgrade_many", "confirm_update"),
        _ => return None,
    };
    Some(match names {
        [name] => deed(one)?.with("name", name),
        [first, rest @ ..] => deed(many)?.with("name", first).with("count", &rest.len().to_string()),
        [] => return None,
    }
    .button(confirm))
}

fn apt(args: &[&str]) -> Option<Deed> {
    // Ni avisar del avance, ni esperar a que APT esté libre, ni conservar la configuración del
    // usuario cambian lo que se cuenta. Cualquier otra opción sí podría.
    const HARMLESS: [&str; 6] = [
        "-y",
        "--update",
        "-oAPT::Status-Fd=1",
        "-oDPkg::Lock::Timeout=120",
        "-oDpkg::Options::=--force-confdef",
        "-oDpkg::Options::=--force-confold",
    ];
    let args: Vec<&str> = args.iter().copied().filter(|a| !HARMLESS.contains(a)).collect();
    match args.as_slice() {
        ["upgrade", "--with-new-pkgs"] => Some(deed("system_upgrade")?.button("confirm_update")),
        // Para APT, `paquete-` es quitarlo y `paquete+`, ponerlo, diga lo que diga la orden.
        [verb, rest @ ..] if rest.iter().any(|n| n.ends_with('-') && *n != "--" || n.ends_with('+') && *verb == "remove") => None,
        ["install", "--only-upgrade", "--", names @ ..] => packages("upgrade", names),
        [verb @ ("install" | "remove"), "--", names @ ..] => packages(verb, names),
        _ => None,
    }
}

fn dnf(args: &[&str]) -> Option<Deed> {
    // Las que solo quitan preguntas o conservan dependencias no cambian lo que se cuenta.
    let args: Vec<&str> = args
        .iter()
        .copied()
        .filter(|a| !matches!(*a, "-y" | "--" | "--setopt=clean_requirements_on_remove=False"))
        .collect();
    match args.as_slice() {
        ["upgrade"] => Some(deed("system_upgrade")?.button("confirm_update")),
        ["upgrade", "--offline"] => Some(deed("system_upgrade_prepare")?.button("confirm_update")),
        ["offline", "reboot"] => Some(deed("system_upgrade_reboot")?.button("confirm_restart")),
        ["copr", "enable", project] => Some(deed("source_add")?.with("name", project)),
        ["copr", "remove", project] => Some(deed("source_remove")?.with("name", project).button("confirm_remove")),
        ["config-manager", "addrepo", rest @ ..] => {
            let value = |key: &str| rest.iter().find_map(|a| a.strip_prefix(key));
            let from = value("--set=baseurl=").or_else(|| {
                std::path::Path::new(value("--from-repofile=")?).file_name()?.to_str()
            })?;
            Some(deed("source_add")?.with("name", from))
        }
        ["config-manager", "setopt", option] => {
            let (id, on) = option.split_once(".enabled=")?;
            match on {
                "1" => Some(deed("source_on")?.with("name", id)),
                "0" => Some(deed("source_off")?.with("name", id)),
                _ => None,
            }
        }
        [verb @ ("install" | "remove" | "upgrade"), names @ ..] => packages(verb, names),
        _ => None,
    }
}

fn systemctl(args: &[&str]) -> Option<Deed> {
    let args: Vec<&str> = args.iter().copied().filter(|a| !matches!(*a, "--now" | "--")).collect();
    let [verb, unit] = args.as_slice() else { return None };
    if unit.starts_with('-') {
        return None;
    }
    let unit = unit.strip_suffix(".service").unwrap_or(unit);
    match (*verb, unit) {
        ("enable" | "start", "firewalld") => deed("firewall_on"),
        ("disable" | "stop", "firewalld") => deed("firewall_off"),
        ("enable" | "start", _) => Some(deed("service_on")?.with("name", unit)),
        ("disable" | "stop", _) => Some(deed("service_off")?.with("name", unit)),
        ("restart" | "reload", _) => Some(deed("service_restart")?.with("name", unit)),
        _ => None,
    }
}

/// Guiones de Malus: se conocen por el nombre que reciben detrás del texto.
fn malus_script(script: &str, rest: &[&str]) -> Option<Deed> {
    match rest {
        [] if script.contains("systemctl restart systemd-journald") => deed("journal_limit"),
        ["malus-de-link-firewall", ..] => Some(deed("link_firewall")?.button(ALLOW)),
        ["malus-de-auto-updates", "enable"] => deed("auto_updates_on"),
        ["malus-de-auto-updates", "disable"] => deed("auto_updates_off"),
        ["malus-firewall-details"] => Some(deed("firewall_read")?.button(ALLOW)),
        ["malus-firewall-batch", ..] => deed("firewall_change"),
        ["malus-install", path] => Some(deed("file_write")?.with("path", path)),
        ["setup-wifi-admin", ..] => deed("wifi_admin"),
        ["malus-de-sharing", "ssh", "on"] => deed("share_ssh_on"),
        ["malus-de-sharing", "ssh", "off"] => deed("share_ssh_off"),
        ["malus-de-sharing", "printing", "on"] => deed("printing_on"),
        ["malus-de-sharing", "printing", "windows"] => deed("printing_windows"),
        ["malus-de-sharing", "printers", "on"] => deed("share_printers_on"),
        ["malus-de-sharing", "printers", "off"] => deed("share_printers_off"),
        ["malus-de-sharing", "files", "on", _] => deed("share_files_on"),
        ["malus-de-sharing", "files", "off"] => deed("share_files_off"),
        ["malus-de-users", rest @ ..] => users(rest),
        ["malus-de-privacy", rest @ ..] => privacy(rest),
        ["malus-de-login-window", rest @ ..] => login_window(rest),
        ["malus-de-web-filter", "set"] => deed("web_filter"),
        ["malus-de-screen-time", "forget"] => deed("screen_time_forget"),
        ["malus-de-sharing", "hostname", "set", name] => Some(deed("hostname_set")?.with("name", name)),
        _ => None,
    }
}

/// Ajustes > Usuarios y grupos.
fn users(args: &[&str]) -> Option<Deed> {
    let about = |key, name: &str| Some(deed(key)?.with("name", name));
    match args {
        ["create", "admin", name] => about("user_add_admin", name),
        ["create", "standard", name] => about("user_add", name),
        ["create", "sharing", name] => about("user_add_sharing", name),
        ["password", name] => about("password_reset", name),
        ["edit", name, "admin"] => about("admin_grant", name),
        ["edit", name, "standard"] => about("admin_revoke", name),
        ["edit", name, "same"] => about("user_edit", name),
        ["picture", name] => about("user_picture", name),
        ["delete", name, "erase"] => Some(about("user_remove", name)?.button("confirm_remove")),
        ["delete", name, "keep" | "archive"] => Some(about("user_remove_keep", name)?.button("confirm_remove")),
        ["group", "add", name] => about("group_add", name),
        ["group", "members", name] => about("group_members", name),
        ["group", "delete", name] => Some(about("group_remove", name)?.button("confirm_remove")),
        ["autologin", "on", name] => about("autologin_on", name),
        ["autologin", "off"] => deed("autologin_off"),
        ["guest", "on"] => deed("guest_on"),
        ["guest", "off"] => deed("guest_off"),
        ["servers", "install"] => Some(deed("servers_install")?.button("confirm_install")),
        ["emoji", "install"] => Some(deed("emoji_install")?.button("confirm_install")),
        _ => None,
    }
}

/// Ajustes > Privacidad y seguridad.
fn privacy(args: &[&str]) -> Option<Deed> {
    match args {
        ["camera", "on"] => deed("camera_on"),
        ["camera", "off"] => deed("camera_off"),
        ["admin", "on"] => deed("admin_required_on"),
        ["admin", "off"] => deed("admin_required_off"),
        ["usb", "on"] => deed("accessories_on"),
        ["usb", "off"] => deed("accessories_off"),
        ["updates", "on"] => deed("security_updates_on"),
        ["updates", "off"] => deed("security_updates_off"),
        ["recovery-key", device] => Some(deed("recovery_key")?.with("name", device)),
        _ => None,
    }
}

fn login_window(args: &[&str]) -> Option<Deed> {
    match args {
        ["mode", "list"] => deed("login_window_list"),
        ["mode", "name"] => deed("login_window_name"),
        ["power", "on"] => deed("login_window_power_on"),
        ["power", "off"] => deed("login_window_power_off"),
        ["message", "on"] => deed("login_window_message_on"),
        ["message", "off"] => deed("login_window_message_off"),
        ["aids", _] => deed("login_window_aids"),
        _ => None,
    }
}

/// Acciones del sistema que no pasan por `pkexec`. Cada una con el principio de su identificador:
/// vale la primera que coincida, así que las concretas van antes que las generales.
const ACTIONS: &[(&str, &str, &str)] = &[
    ("org.freedesktop.systemd1.", "services", MODIFY),
    ("org.freedesktop.hostname1.get-", "device_info", ALLOW),
    ("org.freedesktop.hostname1.", "hostname", MODIFY),
    ("org.freedesktop.NetworkManager.settings.modify.hostname", "hostname", MODIFY),
    ("org.freedesktop.timedate1.set-timezone", "timezone", MODIFY),
    ("org.freedesktop.timedate1.", "clock", MODIFY),
    ("org.freedesktop.timesync1.", "clock", MODIFY),
    ("org.freedesktop.locale1.set-keyboard", "keyboard", MODIFY),
    ("org.freedesktop.locale1.", "language", MODIFY),
    ("org.freedesktop.login1.power-off", "power_off", "confirm_power_off"),
    ("org.freedesktop.login1.halt", "power_off", "confirm_power_off"),
    ("org.freedesktop.login1.reboot", "restart", "confirm_restart"),
    ("org.freedesktop.login1.suspend", "suspend", ALLOW),
    ("org.freedesktop.login1.hibernate", "suspend", ALLOW),
    ("org.freedesktop.login1.", "sessions", ALLOW),
    ("org.freedesktop.NetworkManager.", "network", MODIFY),
    ("org.freedesktop.ModemManager1.", "modem", ALLOW),
    ("org.freedesktop.network1.", "network", MODIFY),
    ("org.freedesktop.resolve1.", "network", MODIFY),
    ("org.freedesktop.udisks2.filesystem-mount", "disk_mount", ALLOW),
    ("org.freedesktop.udisks2.filesystem-unmount", "disk_unmount", ALLOW),
    ("org.freedesktop.udisks2.encrypted-unlock", "disk_unlock", ALLOW),
    ("org.freedesktop.udisks2.eject", "disk_eject", ALLOW),
    ("org.freedesktop.udisks2.power-off", "disk_eject", ALLOW),
    ("org.freedesktop.udisks2.", "disk", ALLOW),
    ("io.systemd.mount-file-system.", "disk_mount", ALLOW),
    ("org.fedoraproject.FirewallD1.", "firewall_change", MODIFY),
    ("net.reactivated.fprint.device.enroll", "fingerprints", MODIFY),
    ("org.freedesktop.packagekit.package-install", "software_install", "confirm_install"),
    ("org.freedesktop.packagekit.package-remove", "software_remove", "confirm_remove"),
    ("org.freedesktop.packagekit.system-update", "system_upgrade", "confirm_update"),
    ("org.freedesktop.packagekit.", "software", ALLOW),
    ("org.freedesktop.Flatpak.app-install", "software_install", "confirm_install"),
    ("org.freedesktop.Flatpak.runtime-install", "software_install", "confirm_install"),
    ("org.freedesktop.Flatpak.app-uninstall", "software_remove", "confirm_remove"),
    ("org.freedesktop.Flatpak.runtime-uninstall", "software_remove", "confirm_remove"),
    ("org.freedesktop.Flatpak.app-update", "software_update", "confirm_update"),
    ("org.freedesktop.Flatpak.runtime-update", "software_update", "confirm_update"),
    ("org.freedesktop.Flatpak.", "software", ALLOW),
    ("org.freedesktop.fwupd.", "firmware", ALLOW),
    ("org.freedesktop.accounts.", "users", MODIFY),
    ("org.freedesktop.home1.", "users", MODIFY),
    ("org.gtk.vfs.file-operations", "files", ALLOW),
    ("org.opensuse.cupspkhelper.mechanism.", "printers", MODIFY),
];

fn from_action(id: &str) -> Option<Deed> {
    let id = id.to_ascii_lowercase();
    ACTIONS
        .iter()
        .find(|(prefix, ..)| id.starts_with(&prefix.to_ascii_lowercase()))
        .and_then(|(_, key, confirm)| Some(deed(key)?.button(confirm)))
}

/// Tooltip con la orden completa.
pub fn detail_label(detail: &str) -> String {
    format!("{} {detail}", t("polkit_agent.command_label"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(lang: Language, app: Option<&str>, command: &[&str]) -> (String, String) {
        let command: Vec<String> = command.iter().map(|s| s.to_string()).collect();
        let facts = Facts { action_id: PKEXEC, message: "Authentication is needed", command: &command, requester: app };
        let p = describe_in(lang, &facts);
        (p.title, p.confirm)
    }

    const STORE: Option<&str> = Some("malus-de-store");
    const SETTINGS: Option<&str> = Some("malus-de-settings");

    #[test]
    fn the_store_installs() {
        let cmd = ["/usr/bin/dnf5", "-y", "install", "gimp"];
        assert_eq!(ask(Language::Es, STORE, &cmd), ("La Tienda quiere instalar «gimp».".into(), "Instalar".into()));
        assert_eq!(ask(Language::En, STORE, &cmd), ("The Store wants to install “gimp”.".into(), "Install".into()));
        assert_eq!(ask(Language::Es, None, &cmd).0, "Se necesita tu autorización para instalar «gimp».");
        let many = ["/usr/bin/dnf5", "-y", "remove", "a", "b", "c"];
        assert_eq!(ask(Language::Es, STORE, &many).0, "La Tienda quiere eliminar «a» y otros paquetes (2).");
    }

    /// Todas las órdenes que lanza Malus, en los dos idiomas: ninguna enseña la orden técnica.
    #[test]
    fn every_malus_command_is_explained() {
        let journal = "set -e\nrm -f /etc/x\nsystemctl restart systemd-journald\n";
        let settings: &[&[&str]] = &[
            &["/usr/bin/dnf", "remove", "-y", "--setopt=clean_requirements_on_remove=False", "--", "gimp"],
            &["/usr/bin/apt-get", "remove", "-y", "--", "gimp"],
            &["/usr/bin/pacman", "-R", "--noconfirm", "--", "gimp"],
            &["tee", "--", "/sys/class/power_supply/BAT0/charge_control_end_threshold"],
            &["cupsenable", "--", "HP"],
            &["cupsdisable", "--", "HP"],
            &["lpadmin", "-x", "HP"],
            &["lpadmin", "-p", "HP", "-E", "-v", "ipp://hp/ipp", "-m", "everywhere"],
            &["sh", "-c", "x", "malus-firewall-details"],
            &["sh", "-c", "x", "malus-firewall-batch", "a", "b"],
            &["systemctl", "enable", "--now", "--", "firewalld"],
            &["systemctl", "disable", "--now", "--", "firewalld"],
            &["authselect", "enable-feature", "with-fingerprint"],
            &["authselect", "disable-feature", "with-fingerprint"],
            &["sh", "-c", "x", "malus-install", "/etc/samba/smb.conf"],
            &["sh", "-c", "x", "setup-wifi-admin", "-", "1", "0"],
            &["sh", "-c", "x", "malus-de-auto-updates", "enable"],
            &["sh", "-c", "x", "malus-de-auto-updates", "disable"],
            &["sh", "-c", journal],
            &["timedatectl", "set-ntp", "true"],
            &["timedatectl", "set-ntp", "false"],
            &["sh", "-c", "x", "malus-de-users", "create", "admin", "ana"],
            &["sh", "-c", "x", "malus-de-users", "create", "standard", "ana"],
            &["sh", "-c", "x", "malus-de-users", "create", "sharing", "ana"],
            &["sh", "-c", "x", "malus-de-users", "password", "ana"],
            &["sh", "-c", "x", "malus-de-users", "edit", "ana", "admin"],
            &["sh", "-c", "x", "malus-de-users", "edit", "ana", "standard"],
            &["sh", "-c", "x", "malus-de-users", "edit", "ana", "same"],
            &["sh", "-c", "x", "malus-de-users", "picture", "ana"],
            &["sh", "-c", "x", "malus-de-users", "delete", "ana", "erase"],
            &["sh", "-c", "x", "malus-de-users", "delete", "ana", "keep"],
            &["sh", "-c", "x", "malus-de-users", "delete", "ana", "archive"],
            &["sh", "-c", "x", "malus-de-users", "group", "add", "familia"],
            &["sh", "-c", "x", "malus-de-users", "group", "members", "familia"],
            &["sh", "-c", "x", "malus-de-users", "group", "delete", "familia"],
            &["sh", "-c", "x", "malus-de-users", "autologin", "on", "ana"],
            &["sh", "-c", "x", "malus-de-users", "autologin", "off"],
            &["sh", "-c", "x", "malus-de-users", "guest", "on"],
            &["sh", "-c", "x", "malus-de-users", "guest", "off"],
            &["sh", "-c", "x", "malus-de-users", "servers", "install"],
            &["sh", "-c", "x", "malus-de-users", "emoji", "install"],
            &["sh", "-c", "x", "malus-de-privacy", "camera", "on"],
            &["sh", "-c", "x", "malus-de-privacy", "camera", "off"],
            &["sh", "-c", "x", "malus-de-privacy", "admin", "on"],
            &["sh", "-c", "x", "malus-de-privacy", "admin", "off"],
            &["sh", "-c", "x", "malus-de-privacy", "usb", "on"],
            &["sh", "-c", "x", "malus-de-privacy", "usb", "off"],
            &["sh", "-c", "x", "malus-de-privacy", "updates", "on"],
            &["sh", "-c", "x", "malus-de-privacy", "updates", "off"],
            &["sh", "-c", "x", "malus-de-privacy", "recovery-key", "/dev/nvme0n1p3"],
            &["sh", "-c", "x", "malus-de-login-window", "mode", "list"],
            &["sh", "-c", "x", "malus-de-login-window", "mode", "name"],
            &["sh", "-c", "x", "malus-de-login-window", "power", "on"],
            &["sh", "-c", "x", "malus-de-login-window", "power", "off"],
            &["sh", "-c", "x", "malus-de-login-window", "message", "on"],
            &["sh", "-c", "x", "malus-de-login-window", "message", "off"],
            &["sh", "-c", "x", "malus-de-login-window", "aids", "zoom,mouse"],
            &["sh", "-c", "x", "malus-de-web-filter", "set"],
            &["sh", "-c", "x", "malus-de-screen-time", "forget"],
            &["sh", "-c", "x", "malus-de-sharing", "ssh", "on"],
            &["sh", "-c", "x", "malus-de-sharing", "ssh", "off"],
            &["sh", "-c", "x", "malus-de-sharing", "printing", "on"],
            &["sh", "-c", "x", "malus-de-sharing", "printing", "windows"],
            &["sh", "-c", "x", "malus-de-sharing", "printers", "on"],
            &["sh", "-c", "x", "malus-de-sharing", "printers", "off"],
            &["sh", "-c", "x", "malus-de-sharing", "files", "on", "ana"],
            &["sh", "-c", "x", "malus-de-sharing", "files", "off"],
            &["sh", "-c", "x", "malus-de-sharing", "hostname", "set", "casa"],
        ];
        let store: &[&[&str]] = &[
            &["/usr/bin/dnf5", "-y", "upgrade", "gimp", "krita"],
            &["/usr/bin/dnf5", "-y", "upgrade", "--offline"],
            &["/usr/bin/dnf5", "-y", "offline", "reboot"],
            &["/usr/bin/dnf5", "-y", "copr", "enable", "ana/cosas"],
            &["/usr/bin/dnf5", "-y", "copr", "remove", "@grupo/cosas"],
            &["/usr/bin/dnf5", "config-manager", "addrepo", "--from-repofile=/tmp/code.repo"],
            &["/usr/bin/dnf5", "config-manager", "addrepo", "--id=x", "--set=name=X", "--set=baseurl=https://x.org/r"],
            &["/usr/bin/dnf5", "config-manager", "setopt", "x.enabled=0"],
            &["/usr/bin/rm", "-f", "--", "/etc/yum.repos.d/code.repo"],
            &["/usr/bin/env", "DEBIAN_FRONTEND=noninteractive", "/usr/bin/apt-get", "-y", "-oAPT::Status-Fd=1", "-oDPkg::Lock::Timeout=120", "-oDpkg::Options::=--force-confdef", "-oDpkg::Options::=--force-confold", "--update", "install", "--", "gimp"],
            &["/usr/bin/env", "DEBIAN_FRONTEND=noninteractive", "/usr/bin/apt-get", "-y", "--update", "install", "--only-upgrade", "--", "gimp", "krita"],
            &["/usr/bin/env", "DEBIAN_FRONTEND=noninteractive", "/usr/bin/apt-get", "-y", "remove", "--", "gimp"],
            &["/usr/bin/env", "DEBIAN_FRONTEND=noninteractive", "/usr/bin/apt-get", "-y", "--update", "upgrade", "--with-new-pkgs"],
            &["/usr/bin/pacman", "-S", "--noconfirm", "--needed", "--", "gimp"],
            &["/usr/bin/pacman", "-Rs", "--noconfirm", "--", "gimp"],
            &["/usr/bin/pacman", "-Syu", "--noconfirm"],
        ];
        let link: &[&[&str]] = &[
            &["sh", "-c", "x", "malus-de-link-firewall", "public"],
            &["/usr/local/libexec/malus-de-phone-camera-setup.sh"],
        ];
        for (app, commands) in [("malus-de-settings", settings), ("malus-de-store", store), ("malus-de-link", link)] {
            for cmd in commands {
                let argv: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
                let deed = from_command(&argv, true).unwrap_or_else(|| panic!("sin frase: {cmd:?}"));
                for lang in Language::ALL {
                    let (title, confirm) = ask(*lang, Some(app), cmd);
                    println!("{title}  [{confirm}]");
                    assert!(!title.contains("polkit_agent.") && !title.contains('{'), "{:?}: {title}", deed.key);
                    assert!(!confirm.contains("polkit_agent."), "{confirm}");
                }
            }
        }
    }

    #[test]
    fn every_system_action_is_translated() {
        for (id, ..) in ACTIONS {
            let facts = Facts { action_id: id, message: "In English", command: &[], requester: None };
            for lang in Language::ALL {
                let p = describe_in(*lang, &facts);
                assert!(!p.title.contains("In English") && !p.title.contains("polkit_agent."), "{id}: {}", p.title);
                assert!(!p.confirm.contains("polkit_agent."), "{id}: {}", p.confirm);
            }
        }
        assert_eq!(from_action("org.freedesktop.udisks2.encrypted-unlock-system").unwrap().key, "disk_unlock");
        let other = Facts { action_id: "com.ejemplo.algo", message: "Algo de otra app", command: &[], requester: None };
        assert_eq!(describe_in(Language::Es, &other).title, "Algo de otra app");
    }

    /// Lo que no se reconoce por entero, o viene de un sitio que cualquiera puede escribir, se
    /// enseña como es.
    #[test]
    fn nothing_dresses_up_as_something_else() {
        let raw: &[&[&str]] = &[
            &["/home/ana/dnf5", "-y", "install", "gimp"],
            &["dnf5", "-y", "install", "gimp"],
            &["/usr/bin/dnf5", "-y", "install", "/tmp/gimp.rpm"],
            &["/usr/bin/dnf5", "-y", "install", "--repofrompath=x,http://x", "gimp"],
            &["/usr/bin/env", "LD_PRELOAD=/tmp/x.so", "/usr/bin/apt-get", "-y", "install", "--", "gimp"],
            &["/usr/bin/env", "DEBIAN_FRONTEND=noninteractive", "/tmp/apt-get", "-y", "install", "--", "gimp"],
            &["/usr/bin/apt-get", "-y", "-oDPkg::Pre-Invoke::=/tmp/x", "install", "--", "gimp"],
            &["/usr/bin/apt-get", "-y", "install", "--", "sudo-"],
            &["/usr/bin/pacman", "-S", "--noconfirm", "--needed", "--config=/tmp/x", "--", "gimp"],
            &["/usr/bin/sh", "-c", "rm -rf /", "malus-firewall-batch"],
            &["/usr/bin/tee", "/etc/passwd"],
            &["/usr/bin/rm", "-f", "--", "/etc/yum.repos.d/../passwd.repo"],
        ];
        for cmd in raw {
            let (title, confirm) = ask(Language::Es, None, cmd);
            assert!(title.contains(cmd[0]) && title.contains("ejecutar"), "{title}");
            assert_eq!(confirm, "Permitir");
        }
        // Ni siquiera Malus disfraza un guion que no conocemos.
        assert!(ask(Language::Es, SETTINGS, &["sh", "-c", "rm -rf /"]).0.contains("rm -rf /"));
    }

    #[test]
    fn long_or_tricky_text_is_tamed() {
        assert_eq!(short("a\n b\u{202e}c\t", 20), "a bc");
        let long = short(&"x".repeat(300), 90);
        assert_eq!(long.chars().count(), 90);
        assert!(long.contains('…'));
    }
}
