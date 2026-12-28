//! Las cuentas de Internet, que guarda GNOME Online Accounts (GOA): es quien tiene las contraseñas (en el
//! llavero), renueva los permisos de Google y Microsoft y da las cuentas a las demás aplicaciones.
//!
//! Aquí solo se habla con su servicio por D-Bus. Las contraseñas se comprueban antes, en
//! [`crate::accounts_check`]; el inicio de sesión con navegador está en [`crate::goa_sign_in`].

use glib::variant::{ObjectPath, ToVariant, Variant};
use glib::{VariantDict, VariantTy};
use malus_de_common::i18n::t;
use std::collections::HashMap;

pub(crate) const BUS: &str = "org.gnome.OnlineAccounts";
const ROOT: &str = "/org/gnome/OnlineAccounts";
const MANAGER: &str = "/org/gnome/OnlineAccounts/Manager";
const ACCOUNT: &str = "org.gnome.OnlineAccounts.Account";

/// Por qué no se pudo agregar o cambiar una cuenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Problem {
    Password,
    Unreachable,
    Certificate,
    /// El servidor responde, pero no es lo que se esperaba.
    NotSupported,
    Duplicate,
    Cancelled,
    Other(String),
}

impl Problem {
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Password => t("settings_accounts.err_password").to_string(),
            Self::Unreachable => t("settings_accounts.err_unreachable").to_string(),
            Self::Certificate => t("settings_accounts.err_certificate").to_string(),
            Self::NotSupported => t("settings_accounts.err_not_supported").to_string(),
            Self::Duplicate => t("settings_accounts.err_duplicate").to_string(),
            Self::Cancelled => String::new(),
            Self::Other(text) => text.clone(),
        }
    }
}

impl From<glib::Error> for Problem {
    fn from(mut error: glib::Error) -> Self {
        let name = gio::DBusError::remote_error(&error);
        match name.as_deref().and_then(|name| name.rsplit('.').next()) {
            Some("NotAuthorized") => Self::Password,
            Some("SSL") => Self::Certificate,
            Some("NotSupported") => Self::NotSupported,
            Some("AccountExists") => Self::Duplicate,
            Some("DialogDismissed") => Self::Cancelled,
            _ => {
                gio::DBusError::strip_remote_error(&mut error);
                Self::Other(error.message().to_string())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Service {
    Mail,
    Contacts,
    Calendars,
    Files,
}

impl Service {
    const ALL: [Self; 4] = [Self::Mail, Self::Contacts, Self::Calendars, Self::Files];

    pub(crate) fn name(self) -> &'static str {
        t(match self {
            Self::Mail => "settings_accounts.mail",
            Self::Contacts => "settings_accounts.contacts",
            Self::Calendars => "settings_accounts.calendars",
            Self::Files => "settings_accounts.files",
        })
    }

    fn property(self) -> &'static str {
        match self {
            Self::Mail => "MailDisabled",
            Self::Contacts => "ContactsDisabled",
            Self::Calendars => "CalendarDisabled",
            Self::Files => "FilesDisabled",
        }
    }

    fn interface(self) -> &'static str {
        match self {
            Self::Mail => "org.gnome.OnlineAccounts.Mail",
            Self::Contacts => "org.gnome.OnlineAccounts.Contacts",
            Self::Calendars => "org.gnome.OnlineAccounts.Calendar",
            Self::Files => "org.gnome.OnlineAccounts.Files",
        }
    }
}

/// De quién es una cuenta. GOA solo distingue por protocolo; iCloud y otras se reconocen por sus servidores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Brand {
    ICloud,
    Microsoft,
    Google,
    Exchange,
    Nextcloud,
    Yahoo,
    Aol,
    Fastmail,
    Mail,
    Dav,
    Other,
}

impl Brand {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ICloud => "iCloud",
            Self::Microsoft => "Microsoft 365",
            Self::Google => "Google",
            Self::Exchange => "Microsoft Exchange",
            Self::Nextcloud => "Nextcloud",
            Self::Yahoo => "Yahoo!",
            Self::Aol => "AOL",
            Self::Fastmail => "Fastmail",
            Self::Mail => t("settings_accounts.other_mail"),
            Self::Dav => "CalDAV / CardDAV",
            Self::Other => t("settings_accounts.other"),
        }
    }

    fn of(provider: &str, servers: &str) -> Self {
        let known = [
            ("icloud.com", Self::ICloud),
            ("mail.me.com", Self::ICloud),
            ("yahoo.com", Self::Yahoo),
            ("aol.com", Self::Aol),
            ("fastmail.com", Self::Fastmail),
        ];
        match provider {
            "google" => Self::Google,
            "ms_graph" => Self::Microsoft,
            "exchange" => Self::Exchange,
            "owncloud" => Self::Nextcloud,
            "imap_smtp" | "webdav" => {
                let known = known.iter().find(|(host, _)| servers.contains(host)).map(|(_, brand)| *brand);
                known.unwrap_or(if provider == "webdav" { Self::Dav } else { Self::Mail })
            }
            _ => Self::Other,
        }
    }
}

/// Una cuenta de GOA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    path: String,
    pub id: String,
    pub provider: String,
    identity: String,
    pub locked: bool,
    pub needs_attention: bool,
    services: Vec<(Service, bool)>,
}

/// Lo que en Ajustes es una cuenta: iCloud son dos en GOA, la del correo y la de calendarios y contactos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    pub brand: Brand,
    pub shown: String,
    provider_name: String,
    pub entries: Vec<Entry>,
}

impl Account {
    pub(crate) fn name(&self) -> &str {
        match self.brand {
            Brand::Other if !self.provider_name.is_empty() => &self.provider_name,
            Brand::Mail => t("settings_accounts.mail_account"),
            brand => brand.name(),
        }
    }

    pub(crate) fn services(&self) -> Vec<(Service, bool)> {
        let find = |service| self.entries.iter().flat_map(|e| &e.services).find(|(s, _)| *s == service).copied();
        Service::ALL.into_iter().filter_map(find).collect()
    }

    /// «Correo, Calendarios», solo con lo que está activado.
    pub(crate) fn summary(&self) -> String {
        let on: Vec<&str> = self.services().into_iter().filter(|(_, on)| *on).map(|(service, _)| service.name()).collect();
        if on.is_empty() { t("settings_accounts.inactive").to_string() } else { on.join(", ") }
    }

    pub(crate) fn needs_attention(&self) -> bool {
        self.entries.iter().any(|e| e.needs_attention)
    }

    pub(crate) fn locked(&self) -> bool {
        self.entries.iter().any(|e| e.locked)
    }

    /// Se entra con el navegador, no con una contraseña guardada.
    pub(crate) fn signs_in_with_browser(&self) -> bool {
        matches!(self.brand, Brand::Google | Brand::Microsoft)
    }

    pub(crate) fn set_service(&self, service: Service, on: bool) -> Result<(), Problem> {
        for entry in self.entries.iter().filter(|e| e.services.iter().any(|(s, _)| *s == service)) {
            let args = (ACCOUNT, service.property(), (!on).to_variant()).to_variant();
            call(&entry.path, "org.freedesktop.DBus.Properties", "Set", Some(&args), None)?;
        }
        Ok(())
    }

    /// La quita de este equipo. En el servicio no cambia nada.
    pub(crate) fn remove(&self) -> Result<(), Problem> {
        self.entries.iter().try_for_each(|entry| call(&entry.path, ACCOUNT, "Remove", None, None).map(drop))
    }

    /// Cambia la contraseña guardada, ya comprobada, y vuelve a entrar.
    pub(crate) fn set_password(&self, password: &str) -> Result<(), Problem> {
        for entry in &self.entries {
            // Con el identificador de una cuenta que ya existe, GOA la conserva y solo cambia lo que se le da.
            let details = HashMap::from([("Id", entry.id.clone())]);
            add(&New { provider: &entry.provider, identity: &entry.identity, shown: &self.shown, password, details })?;
            call(&entry.path, ACCOUNT, "EnsureCredentials", None, None)?;
        }
        Ok(())
    }
}

fn call(path: &str, interface: &str, method: &str, args: Option<&Variant>, reply: Option<&VariantTy>) -> Result<Variant, Problem> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    Ok(bus.call_sync(Some(BUS), path, interface, method, args, reply, gio::DBusCallFlags::NONE, 60_000, gio::Cancellable::NONE)?)
}

/// Si GOA está instalado, aunque no esté en marcha.
pub(crate) fn installed() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return false };
    let names = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListActivatableNames",
        None,
        None,
        gio::DBusCallFlags::NONE,
        5_000,
        gio::Cancellable::NONE,
    );
    names.is_ok_and(|names| names.child_value(0).iter().any(|name| name.str() == Some(BUS)))
}

pub(crate) fn accounts() -> Result<Vec<Account>, Problem> {
    let reply = call(ROOT, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None, None)?;
    Ok(parse(&reply.child_value(0), &saved_addresses()))
}

/// Direcciones que tiene cada cuenta en el archivo de GOA. Con un servicio apagado, por D-Bus no se sabe si la
/// cuenta lo tiene.
fn saved_addresses() -> HashMap<String, Vec<Service>> {
    let file = glib::KeyFile::new();
    let path = glib::user_config_dir().join("goa-1.0/accounts.conf");
    if file.load_from_file(path, glib::KeyFileFlags::NONE).is_err() {
        return HashMap::new();
    }
    let has = |group: &str, key| file.string(group, key).is_ok_and(|address| !address.is_empty());
    file.groups()
        .iter()
        .filter_map(|group| {
            let id = group.strip_prefix("Account ")?;
            let keys = [("CardDavUri", Service::Contacts), ("CalDavUri", Service::Calendars), ("Uri", Service::Files)];
            Some((id.to_string(), keys.into_iter().filter(|(key, _)| has(group, key)).map(|(_, service)| service).collect()))
        })
        .collect()
}

fn parse(objects: &Variant, addresses: &HashMap<String, Vec<Service>>) -> Vec<Account> {
    let mut accounts: Vec<Account> = Vec::new();
    for object in objects.iter() {
        let Some(path) = object.child_value(0).str().map(str::to_string) else { continue };
        let interfaces = VariantDict::new(None);
        for interface in object.child_value(1).iter() {
            if let Some(name) = interface.child_value(0).str() {
                interfaces.insert_value(name, &interface.child_value(1));
            }
        }
        let interface = |name: &str| interfaces.lookup_value(name, None).map(|properties| VariantDict::new(Some(&properties)));
        let Some(properties) = interface(ACCOUNT) else { continue };
        let text = |key: &str| properties.lookup::<String>(key).ok().flatten().unwrap_or_default();
        let flag = |key: &str| properties.lookup::<bool>(key).ok().flatten().unwrap_or_default();

        let (provider, id) = (text("ProviderType"), text("Id"));
        let offered: &[Service] = match provider.as_str() {
            "google" => &[Service::Mail, Service::Contacts, Service::Calendars],
            "ms_graph" => &Service::ALL,
            "exchange" => &[Service::Mail, Service::Contacts, Service::Calendars],
            "owncloud" => &[Service::Contacts, Service::Calendars, Service::Files],
            "imap_smtp" => &[Service::Mail],
            "webdav" => addresses.get(&id).map_or(&[][..], Vec::as_slice),
            _ => &[],
        };
        let services = Service::ALL
            .into_iter()
            .filter(|service| offered.contains(service) || interface(service.interface()).is_some())
            .map(|service| (service, !flag(service.property())))
            .collect();
        let mut servers = String::new();
        for (name, key) in [("Mail", "ImapHost"), ("Calendar", "Uri"), ("Contacts", "Uri"), ("Files", "Uri")] {
            let found = interface(&format!("org.gnome.OnlineAccounts.{name}")).and_then(|p| p.lookup::<String>(key).ok().flatten());
            servers.push_str(&found.unwrap_or_default());
            servers.push(' ');
        }
        // Con el correo apagado ya no dice su servidor, pero la dirección suele bastar.
        servers.push_str(text("PresentationIdentity").rsplit('@').next().unwrap_or_default());
        let entry = Entry {
            path,
            id,
            identity: text("Identity"),
            locked: flag("IsLocked"),
            needs_attention: flag("AttentionNeeded"),
            services,
            provider,
        };
        let (brand, shown) = (Brand::of(&entry.provider, &servers), text("PresentationIdentity"));
        let twin = accounts.iter_mut().find(|a| {
            matches!(brand, Brand::ICloud | Brand::Fastmail) && a.brand == brand && a.shown == shown && a.entries.iter().all(|e| e.provider != entry.provider)
        });
        match twin {
            Some(account) => account.entries.push(entry),
            None => accounts.push(Account { brand, shown, provider_name: text("ProviderName"), entries: vec![entry] }),
        }
    }
    accounts.sort_by(|a, b| (a.name(), &a.shown).cmp(&(b.name(), &b.shown)));
    accounts
}

struct New<'a> {
    provider: &'a str,
    identity: &'a str,
    /// Con lo que se enseña: suele ser el correo.
    shown: &'a str,
    password: &'a str,
    details: HashMap<&'a str, String>,
}

fn add(new: &New) -> Result<String, Problem> {
    let credentials = VariantDict::new(None);
    if new.provider == "imap_smtp" {
        credentials.insert("imap-password", new.password);
        credentials.insert("smtp-password", new.password);
    } else {
        credentials.insert("password", new.password);
    }
    let args = Variant::tuple_from_iter([
        new.provider.to_variant(),
        new.identity.to_variant(),
        new.shown.to_variant(),
        credentials.end(),
        new.details.to_variant(),
    ]);
    let reply = call(MANAGER, "org.gnome.OnlineAccounts.Manager", "AddAccount", Some(&args), None)?;
    reply.child_value(0).get::<ObjectPath>().map(|path| path.as_str().to_string()).ok_or(Problem::NotSupported)
}

/// Como [`add`], si no estaba ya.
fn add_new(new: &New) -> Result<(), Problem> {
    let known = accounts()?;
    let same = |entry: &Entry| entry.provider == new.provider && entry.identity == new.identity;
    if known.iter().any(|account| account.shown == new.shown && account.entries.iter().any(same)) {
        return Err(Problem::Duplicate);
    }
    add(new).map(drop)
}

fn truth(value: bool) -> String {
    if value { "true" } else { "false" }.to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Security {
    /// Cifrada desde el principio.
    Tls,
    StartTls,
}

/// Un servidor de correo: `imap.ejemplo.com` o `imap.ejemplo.com:993`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Server {
    pub address: String,
    pub security: Security,
    pub user: String,
}

pub(crate) fn add_mail(email: &str, name: &str, password: &str, imap: &Server, smtp: &Server) -> Result<(), Problem> {
    let details = HashMap::from([
        ("Enabled", truth(true)),
        ("EmailAddress", email.to_string()),
        ("Name", name.to_string()),
        ("ImapHost", imap.address.clone()),
        ("ImapUserName", imap.user.clone()),
        ("ImapUseSsl", truth(imap.security == Security::Tls)),
        ("ImapUseTls", truth(imap.security == Security::StartTls)),
        ("ImapAcceptSslErrors", truth(false)),
        ("SmtpHost", smtp.address.clone()),
        ("SmtpUseAuth", truth(true)),
        ("SmtpUserName", smtp.user.clone()),
        ("SmtpAuthLogin", truth(true)),
        ("SmtpAuthPlain", truth(true)),
        ("SmtpUseSsl", truth(smtp.security == Security::Tls)),
        ("SmtpUseTls", truth(smtp.security == Security::StartTls)),
        ("SmtpAcceptSslErrors", truth(false)),
    ]);
    add_new(&New { provider: "imap_smtp", identity: email, shown: email, password, details })
}

/// Calendarios y contactos, cada uno si tiene dirección.
pub(crate) fn add_dav(user: &str, shown: &str, password: &str, calendars: Option<&str>, contacts: Option<&str>) -> Result<(), Problem> {
    let details = HashMap::from([
        ("Uri", String::new()),
        ("FilesEnabled", truth(false)),
        ("CalendarEnabled", truth(calendars.is_some())),
        ("CalDavUri", calendars.unwrap_or_default().to_string()),
        ("ContactsEnabled", truth(contacts.is_some())),
        ("CardDavUri", contacts.unwrap_or_default().to_string()),
        ("AcceptSslErrors", truth(false)),
    ]);
    add_new(&New { provider: "webdav", identity: user, shown, password, details })
}

/// `server` es la dirección de Nextcloud, con su carpeta si la tiene.
pub(crate) fn add_nextcloud(server: &str, user: &str, shown: &str, password: &str) -> Result<(), Problem> {
    let base = server.trim_end_matches('/');
    let dav = format!("{base}/remote.php/dav");
    let details = HashMap::from([
        ("Uri", format!("{base}/remote.php/webdav")),
        ("FilesEnabled", truth(true)),
        ("CalendarEnabled", truth(true)),
        ("CalDavUri", dav.clone()),
        ("ContactsEnabled", truth(true)),
        ("CardDavUri", dav),
        ("AcceptSslErrors", truth(false)),
    ]);
    add_new(&New { provider: "owncloud", identity: user, shown, password, details })
}

pub(crate) fn add_exchange(email: &str, user: &str, password: &str, host: &str) -> Result<(), Problem> {
    let details = HashMap::from([
        ("MailEnabled", truth(true)),
        ("CalendarEnabled", truth(true)),
        ("ContactsEnabled", truth(true)),
        ("Host", host.to_string()),
        ("AcceptSslErrors", truth(false)),
    ]);
    add_new(&New { provider: "exchange", identity: user, shown: email, password, details })
}

/// Llama a `changed` cuando GOA cambia una cuenta, sin ponerlo en marcha.
pub(crate) fn watch(changed: impl Fn() + 'static) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let id = bus.signal_subscribe(Some(BUS), None, None, None, None, gio::DBusSignalFlags::NONE, move |_, _, _, _, _, _| changed());
    // Dura lo que Ajustes.
    std::mem::forget(id);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un objeto como los da GOA: su ruta y, por interfaz, sus propiedades.
    fn object(id: &str, interfaces: &str) -> String {
        format!("objectpath '/org/gnome/OnlineAccounts/Accounts/{id}': {{{interfaces}}}")
    }

    fn account(provider: &str, id: &str, shown: &str, more: &str) -> String {
        format!("'{ACCOUNT}': {{'ProviderType': <'{provider}'>, 'Id': <'{id}'>, 'Identity': <'{shown}'>, 'PresentationIdentity': <'{shown}'>{more}}}")
    }

    fn parsed(objects: &[String], addresses: &[(&str, &[Service])]) -> Vec<Account> {
        let text = format!("@a{{oa{{sa{{sv}}}}}} {{{}}}", objects.join(", "));
        let addresses = addresses.iter().map(|(id, services)| (id.to_string(), services.to_vec())).collect();
        parse(&Variant::parse(None, &text).unwrap(), &addresses)
    }

    #[test]
    fn accounts_say_what_they_offer_and_what_is_on() {
        let google = account("google", "a1", "ana@example.com", ", 'CalendarDisabled': <true>, 'AttentionNeeded': <true>");
        let manager = object("x", "'org.gnome.OnlineAccounts.Manager': {}");
        let accounts = parsed(&[manager, object("a1", &google)], &[]);
        assert_eq!(accounts.len(), 1);
        let account = &accounts[0];
        assert_eq!((account.name(), account.shown.as_str()), ("Google", "ana@example.com"));
        // GOA ya no da los archivos de Google, salvo que su versión los tenga.
        assert_eq!(account.services(), [(Service::Mail, true), (Service::Contacts, true), (Service::Calendars, false)]);
        assert!(account.needs_attention() && account.signs_in_with_browser() && !account.locked());
        let with_files = format!("{google}, 'org.gnome.OnlineAccounts.Files': {{}}");
        assert!(parsed(&[object("a1", &with_files)], &[])[0].services().contains(&(Service::Files, true)));
    }

    #[test]
    fn icloud_is_one_account_even_if_goa_keeps_two() {
        let mail = format!("{}, 'org.gnome.OnlineAccounts.Mail': {{'ImapHost': <'imap.mail.me.com'>}}", account("imap_smtp", "m", "ana@icloud.com", ""));
        let dav = format!("{}, 'org.gnome.OnlineAccounts.Calendar': {{'Uri': <'https://caldav.icloud.com/'>}}", account("webdav", "d", "ana@icloud.com", ", 'ContactsDisabled': <true>"));
        let other = object("o", &account("imap_smtp", "o", "ana@example.org", ""));
        let accounts = parsed(&[object("m", &mail), object("d", &dav), other], &[("d", &[Service::Contacts, Service::Calendars])]);
        assert_eq!(accounts.len(), 2);
        let icloud = accounts.iter().find(|a| a.brand == Brand::ICloud).unwrap();
        assert_eq!(icloud.entries.len(), 2);
        // Los contactos están apagados, pero se pueden encender: la cuenta tiene su dirección.
        assert_eq!(icloud.services(), [(Service::Mail, true), (Service::Contacts, false), (Service::Calendars, true)]);
    }

    #[test]
    fn unknown_providers_keep_their_name() {
        let kerberos = account("kerberos", "k", "ana@EJEMPLO.ORG", ", 'ProviderName': <'Enterprise Login'>");
        let accounts = parsed(&[object("k", &kerberos)], &[]);
        assert_eq!(accounts[0].name(), "Enterprise Login");
        assert!(accounts[0].services().is_empty());
    }
}
