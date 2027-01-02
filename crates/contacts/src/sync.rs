//! Sincronización en segundo plano con Cuentas en línea (`org.gnome.OnlineAccounts`):
//! - **Google:** People API (`connections` + `otherContacts` → *Otros conocidos*), con respaldo
//!   automático a Google CardDAV si el token solo concede el alcance `carddav`.
//! - **CardDAV (iCloud, Nextcloud, Fastmail, WebDAV):** descubrimiento `PROPFIND` + `REPORT`
//!   reutilizando el parser de vCards ([`crate::vcard`]).
//! - **Microsoft 365 (`ms_graph`):** Microsoft Graph `/v1.0/me/contacts`.
//!
//! Las credenciales (tokens OAuth2 o contraseñas) se obtienen de GOA por D-Bus de sesión y se
//! pasan a `curl` únicamente por `stdin` (`-K -`), nunca en argumentos de línea de comandos.

use crate::model::{
    now_unix, Contact, ContactsAccount, LabeledValue, PostalAddress, ServiceHandle,
};
use crate::vcard;
use gio::prelude::*;
use glib::{Variant, VariantDict};
use std::io::Write;
use std::process::{Command, Stdio};

const GOA_BUS: &str = "org.gnome.OnlineAccounts";
const GOA_ROOT: &str = "/org/gnome/OnlineAccounts";
const GOA_ACCOUNT: &str = "org.gnome.OnlineAccounts.Account";
const GOA_CONTACTS: &str = "org.gnome.OnlineAccounts.Contacts";
const GOA_OAUTH2: &str = "org.gnome.OnlineAccounts.OAuth2Based";
const GOA_PASSWORD: &str = "org.gnome.OnlineAccounts.PasswordBased";

/// Cuenta remota descubierta en `org.gnome.OnlineAccounts`.
#[derive(Debug, Clone)]
pub struct GoaContactsAccount {
    pub path: String,
    pub account: ContactsAccount,
    pub provider: String,
    pub identity: String,
    pub carddav_uri: String,
    pub has_oauth2: bool,
    pub has_password: bool,
}

/// Resultado de sincronizar una cuenta remota.
#[derive(Debug, Clone)]
pub struct AccountSyncOutcome {
    pub account: ContactsAccount,
    pub contacts: Option<Vec<Contact>>,
    /// Si `contacts` es la libreta entera: solo entonces lo que falta está borrado del servidor.
    pub complete: bool,
    pub error: Option<String>,
}

/// Resultado global de una pasada de sincronización de cuentas GOA.
#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub outcomes: Vec<AccountSyncOutcome>,
    pub goa_available: bool,
}

/// Descubre y sincroniza todas las cuentas de `org.gnome.OnlineAccounts` con Contactos habilitados.
/// Las de `skip` se listan, pero no se descargan: aún no les toca o están desactivadas aquí.
/// Pensado para ejecutarse en un hilo secundario (bloqueante por D-Bus/HTTPS).
pub fn sync_goa_accounts(skip: &std::collections::HashSet<String>) -> SyncReport {
    let Ok(goa_accounts) = list_goa_contacts_accounts() else {
        return SyncReport::default();
    };
    let mut outcomes = Vec::with_capacity(goa_accounts.len());
    for acc in goa_accounts {
        if !acc.account.enabled || skip.contains(&acc.account.id) {
            outcomes.push(AccountSyncOutcome {
                account: acc.account,
                contacts: None,
                complete: false,
                error: None,
            });
            continue;
        }
        match sync_single_account(&acc) {
            Ok(Fetched { contacts, complete }) => {
                tracing::info!(
                    "☁️ [Contactos] Sincronizados {} contactos de {} ({})",
                    contacts.len(),
                    acc.account.name,
                    acc.account.username
                );
                outcomes.push(AccountSyncOutcome {
                    account: acc.account,
                    contacts: Some(contacts),
                    complete,
                    error: None,
                });
            }
            Err(err) => {
                tracing::warn!(
                    "☁️ [Contactos] Error sincronizando {} ({}): {}",
                    acc.account.name,
                    acc.account.username,
                    err
                );
                outcomes.push(AccountSyncOutcome {
                    account: acc.account,
                    contacts: None,
                    complete: false,
                    error: Some(err),
                });
            }
        }
    }
    SyncReport {
        outcomes,
        goa_available: true,
    }
}

/// Consulta `org.gnome.OnlineAccounts` por D-Bus de sesión y devuelve las cuentas que ofrecen Contactos.
pub fn list_goa_contacts_accounts() -> Result<Vec<GoaContactsAccount>, String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    let reply = bus
        .call_sync(
            Some(GOA_BUS),
            GOA_ROOT,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            None,
            gio::DBusCallFlags::NONE,
            15_000,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())?;

    let objects = reply.child_value(0);
    let mut out = Vec::new();
    for obj in objects.iter() {
        let Some(path) = obj.child_value(0).str().map(str::to_string) else {
            continue;
        };
        let ifaces = VariantDict::new(None);
        for iface in obj.child_value(1).iter() {
            if let Some(name) = iface.child_value(0).str() {
                ifaces.insert_value(name, &iface.child_value(1));
            }
        }
        let get_iface = |name: &str| {
            ifaces
                .lookup_value(name, None)
                .map(|v| VariantDict::new(Some(&v)))
        };
        let Some(acc_props) = get_iface(GOA_ACCOUNT) else {
            continue;
        };
        let text = |d: &VariantDict, k: &str| {
            d.lookup::<String>(k).ok().flatten().unwrap_or_default()
        };
        let flag = |d: &VariantDict, k: &str| d.lookup::<bool>(k).ok().flatten().unwrap_or(false);

        let id = text(&acc_props, "Id");
        let provider = text(&acc_props, "ProviderType").to_lowercase();
        let identity = text(&acc_props, "Identity");
        let shown = text(&acc_props, "PresentationIdentity");
        let contacts_disabled = flag(&acc_props, "ContactsDisabled");

        let contacts_iface = get_iface(GOA_CONTACTS);
        let carddav_uri = contacts_iface
            .as_ref()
            .map(|c| text(c, "Uri"))
            .unwrap_or_default();

        let offers_contacts = contacts_iface.is_some()
            || matches!(
                provider.as_str(),
                "google" | "ms_graph" | "exchange" | "owncloud"
            );
        if !offers_contacts || id.is_empty() {
            continue;
        }

        let username = if !shown.is_empty() {
            shown.clone()
        } else {
            identity.clone()
        };
        let (name, kind) = classify_account(&provider, &carddav_uri, &username);

        out.push(GoaContactsAccount {
            path,
            account: ContactsAccount {
                id,
                name,
                kind,
                username,
                enabled: !contacts_disabled,
                fetch_interval: "Automáticamente".to_string(),
            },
            provider,
            identity,
            carddav_uri,
            has_oauth2: get_iface(GOA_OAUTH2).is_some(),
            has_password: get_iface(GOA_PASSWORD).is_some(),
        });
    }
    Ok(out)
}

fn classify_account(provider: &str, uri: &str, username: &str) -> (String, String) {
    match provider {
        "google" => ("Google".into(), "Google".into()),
        "ms_graph" => ("Microsoft 365".into(), "Microsoft 365".into()),
        "exchange" => ("Exchange".into(), "Microsoft Exchange".into()),
        "owncloud" => ("Nextcloud".into(), "Nextcloud CardDAV".into()),
        _ if uri.contains("icloud.com") || username.contains("icloud.com") => {
            ("iCloud".into(), "iCloud CardDAV".into())
        }
        _ if uri.contains("fastmail.com") => ("Fastmail".into(), "Fastmail CardDAV".into()),
        _ => {
            let label = if !username.is_empty() {
                username.to_string()
            } else {
                "CardDAV".to_string()
            };
            (label, "CardDAV".into())
        }
    }
}

fn ensure_credentials(path: &str) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    let _ = bus.call_sync(
        Some(GOA_BUS),
        path,
        GOA_ACCOUNT,
        "EnsureCredentials",
        None,
        None,
        gio::DBusCallFlags::NONE,
        20_000,
        gio::Cancellable::NONE,
    );
}

fn get_oauth2_token(path: &str) -> Result<String, String> {
    ensure_credentials(path);
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    let reply = bus
        .call_sync(
            Some(GOA_BUS),
            path,
            GOA_OAUTH2,
            "GetAccessToken",
            None,
            None,
            gio::DBusCallFlags::NONE,
            20_000,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())?;
    reply
        .child_value(0)
        .str()
        .map(str::to_string)
        .ok_or_else(|| "Token OAuth2 vacío".to_string())
}

fn get_goa_password(path: &str) -> Result<String, String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    let args = Variant::tuple_from_iter(["password".to_variant()]);
    let reply = bus
        .call_sync(
            Some(GOA_BUS),
            path,
            GOA_PASSWORD,
            "GetPassword",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            15_000,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())?;
    reply
        .child_value(0)
        .str()
        .map(str::to_string)
        .ok_or_else(|| "Contraseña vacía".to_string())
}

/// Lo descargado de un servidor.
struct Fetched {
    contacts: Vec<Contact>,
    /// `false` si falló o quedó por bajar una parte.
    complete: bool,
}

impl Fetched {
    fn is_empty(&self) -> bool {
        self.contacts.is_empty()
    }
}

fn sync_single_account(acc: &GoaContactsAccount) -> Result<Fetched, String> {
    match acc.provider.as_str() {
        "google" => {
            let token = get_oauth2_token(&acc.path)?;
            sync_google(&acc.account.id, &acc.account.username, &token)
        }
        "ms_graph" => {
            let token = get_oauth2_token(&acc.path)?;
            sync_ms_graph(&acc.account.id, &token)
        }
        _ => {
            let uri = acc.carddav_uri.trim();
            if uri.is_empty() {
                return Err("Cuenta sin dirección CardDAV".to_string());
            }
            if acc.has_password {
                let pass = get_goa_password(&acc.path)?;
                let user = if !acc.identity.is_empty() {
                    &acc.identity
                } else {
                    &acc.account.username
                };
                sync_carddav(
                    &acc.account.id,
                    uri,
                    AuthMethod::Basic { user, pass: &pass },
                )
            } else if acc.has_oauth2 {
                let token = get_oauth2_token(&acc.path)?;
                sync_carddav(&acc.account.id, uri, AuthMethod::Bearer(&token))
            } else {
                Err("La cuenta no expone credenciales compatibles".to_string())
            }
        }
    }
}

#[derive(Clone, Copy)]
enum AuthMethod<'a> {
    Bearer(&'a str),
    Basic { user: &'a str, pass: &'a str },
}

fn curl_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' => {}
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn curl_request(
    method: &str,
    url: &str,
    auth: AuthMethod<'_>,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<(u16, String), String> {
    let mut cfg = String::new();
    match auth {
        AuthMethod::Bearer(tok) => {
            cfg.push_str(&format!(
                "header = {}\n",
                curl_escape(&format!("Authorization: Bearer {tok}"))
            ));
        }
        AuthMethod::Basic { user, pass } => {
            cfg.push_str(&format!(
                "user = {}\n",
                curl_escape(&format!("{user}:{pass}"))
            ));
        }
    }
    for (k, v) in extra_headers {
        cfg.push_str(&format!("header = {}\n", curl_escape(&format!("{k}: {v}"))));
    }

    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "-L",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-time",
        "25",
        "-X",
        method,
        "-K",
        "-",
        "-w",
        "\n%{http_code}",
    ]);
    if let Some(payload) = body {
        cmd.args(["--data-raw", payload]);
    }
    cmd.arg(url);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(cfg.as_bytes())
            .map_err(|e| format!("curl stdin: {e}"))?;
    }
    let output = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("curl error: {}", stderr.trim()));
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let (body_txt, code_str) = raw.rsplit_once('\n').unwrap_or(("", raw.trim()));
    let code = code_str.trim().parse::<u16>().unwrap_or(0);
    Ok((code, body_txt.to_string()))
}

// ============================================================================
// Google: People API (connections + otherContacts) + respaldo Google CardDAV
// ============================================================================

fn sync_google(account_id: &str, email: &str, token: &str) -> Result<Fetched, String> {
    let mut all = Vec::new();
    let mut people_ok = false;
    let mut complete = true;

    // 1. Intentar Google People API: connections
    let mut page_token: Option<String> = None;
    let fields = "names,nicknames,organizations,phoneNumbers,emailAddresses,urls,birthdays,addresses,biographies,imClients,relations";
    loop {
        let mut url = format!(
            "https://people.googleapis.com/v1/people/me/connections?personFields={fields}&pageSize=1000"
        );
        if let Some(ref pt) = page_token {
            url.push_str("&pageToken=");
            url.push_str(&percent_encode(pt));
        }
        let (code, body) = curl_request("GET", &url, AuthMethod::Bearer(token), &[], None)?;
        if code == 200 {
            people_ok = true;
            let (mut batch, next) = parse_google_people_json(&body, account_id, false)?;
            all.append(&mut batch);
            page_token = next;
            if page_token.is_none() {
                break;
            }
        } else if people_ok || code == 429 || code >= 500 {
            // Fallo pasajero. Ni media lista ni el respaldo: CardDAV usa otros identificadores, y
            // cambiar de uno a otro repondría todas las tarjetas.
            return Err(format!("Google People API HTTP {code}"));
        } else {
            tracing::info!(
                "☁️ [Contactos] Google People API devolvió HTTP {code}; usando respaldo Google CardDAV"
            );
            break;
        }
    }

    // 2. Intentar también Google Other Contacts → «Otros conocidos» (best-effort)
    if people_ok {
        let mut other_pt: Option<String> = None;
        for _ in 0..5 {
            let mut url = "https://people.googleapis.com/v1/otherContacts?readMask=names,emailAddresses,phoneNumbers&pageSize=1000".to_string();
            if let Some(ref pt) = other_pt {
                url.push_str("&pageToken=");
                url.push_str(&percent_encode(pt));
            }
            let reply = curl_request("GET", &url, AuthMethod::Bearer(token), &[], None);
            // Sin permiso para verlos no hay ninguno que conservar; cualquier otro fallo los deja.
            complete = matches!(reply, Ok((401 | 403, _)));
            if let Ok((200, body)) = reply {
                if let Ok((mut batch, next)) = parse_google_people_json(&body, account_id, true) {
                    all.append(&mut batch);
                    other_pt = next;
                    if other_pt.is_none() {
                        complete = true;
                        break;
                    }
                    continue;
                }
            }
            break;
        }
        return Ok(Fetched { contacts: all, complete });
    }

    // 3. Respaldo: Google CardDAV API (el alcance estándar de GOA `auth/carddav`)
    let clean_email = email.trim();
    if clean_email.is_empty() {
        return Err("La cuenta de Google no tiene dirección de correo".to_string());
    }
    let carddav_url = format!(
        "https://www.googleapis.com/carddav/v1/principals/{}/lists/default/",
        percent_encode_path_allow_at(clean_email)
    );
    match sync_carddav(account_id, &carddav_url, AuthMethod::Bearer(token)) {
        Ok(list) if !list.is_empty() => Ok(list),
        first_res => {
            // Intentar descubrimiento RFC 6764 (`/.well-known/carddav`) por si la ruta canónica difiere
            match sync_carddav(
                account_id,
                "https://www.googleapis.com/.well-known/carddav",
                AuthMethod::Bearer(token),
            ) {
                Ok(list) if !list.is_empty() => Ok(list),
                second_res => match first_res {
                    Ok(empty) => second_res.or(Ok(empty)),
                    Err(e1) => second_res.map_err(|e2| format!("{e1}; well-known: {e2}")),
                },
            }
        }
    }
}

/// Parsea una respuesta JSON de Google People API (`connections` u `otherContacts`).
pub fn parse_google_people_json(
    raw: &str,
    account_id: &str,
    other_known: bool,
) -> Result<(Vec<Contact>, Option<String>), String> {
    let root: serde_json::Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let next_page = root
        .get("nextPageToken")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let key = if other_known {
        "otherContacts"
    } else {
        "connections"
    };
    let Some(arr) = root.get(key).and_then(|v| v.as_array()) else {
        return Ok((Vec::new(), next_page));
    };

    let now = now_unix();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let mut c = Contact::default();
        c.account_id = account_id.to_string();
        c.other_known = other_known;
        c.updated_at = now;
        c.remote_uid = item
            .get("resourceName")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        if let Some(name) = item
            .get("names")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        {
            c.first_name = jstr(name, "givenName");
            c.middle_name = jstr(name, "middleName");
            c.last_name = jstr(name, "familyName");
            c.prefix = jstr(name, "honorificPrefix");
            c.suffix = jstr(name, "honorificSuffix");
            c.phonetic_first = jstr(name, "phoneticGivenName");
            c.phonetic_last = jstr(name, "phoneticFamilyName");
            if c.first_name.is_empty() && c.last_name.is_empty() {
                c.first_name = jstr(name, "displayName");
            }
        }
        if let Some(nick) = item
            .get("nicknames")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        {
            c.nickname = jstr(nick, "value");
        }
        if let Some(org) = item
            .get("organizations")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        {
            c.company = jstr(org, "name");
            c.job_title = jstr(org, "title");
            c.department = jstr(org, "department");
            if c.first_name.is_empty() && c.last_name.is_empty() && !c.company.is_empty() {
                c.is_company = true;
            }
        }
        if let Some(phones) = item.get("phoneNumbers").and_then(|v| v.as_array()) {
            for p in phones {
                let val = jstr(p, "value");
                if !val.is_empty() {
                    let lbl = normalize_remote_label(&jstr(p, "type"), "celular");
                    c.phones.push(LabeledValue::new(lbl, val));
                }
            }
        }
        if let Some(emails) = item.get("emailAddresses").and_then(|v| v.as_array()) {
            for e in emails {
                let val = jstr(e, "value");
                if !val.is_empty() {
                    let lbl = normalize_remote_label(&jstr(e, "type"), "casa");
                    c.emails.push(LabeledValue::new(lbl, val));
                }
            }
        }
        if let Some(urls) = item.get("urls").and_then(|v| v.as_array()) {
            for u in urls {
                let val = jstr(u, "value");
                if !val.is_empty() {
                    let lbl = normalize_remote_label(&jstr(u, "type"), "página web");
                    c.urls.push(LabeledValue::new(lbl, val));
                }
            }
        }
        if let Some(bd) = item
            .get("birthdays")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|b| b.get("date"))
        {
            let d = bd.get("day").and_then(|v| v.as_u64()).unwrap_or(0);
            let m = bd.get("month").and_then(|v| v.as_u64()).unwrap_or(0);
            let y = bd.get("year").and_then(|v| v.as_u64()).unwrap_or(0);
            if d > 0 && m > 0 {
                c.birthday = if y > 0 {
                    format!("{d:02}/{m:02}/{y:04}")
                } else {
                    format!("{d:02}/{m:02}")
                };
            }
        }
        if let Some(addrs) = item.get("addresses").and_then(|v| v.as_array()) {
            for a in addrs {
                let pa = PostalAddress {
                    label: normalize_remote_label(&jstr(a, "type"), "casa"),
                    street: jstr(a, "streetAddress"),
                    postal_code: jstr(a, "postalCode"),
                    city: jstr(a, "city"),
                    state: jstr(a, "region"),
                    country: jstr(a, "country"),
                };
                if !pa.is_empty() {
                    c.addresses.push(pa);
                }
            }
        }
        if let Some(ims) = item.get("imClients").and_then(|v| v.as_array()) {
            for m in ims {
                let user = jstr(m, "username");
                if !user.is_empty() {
                    let srv = jstr(m, "protocol");
                    c.ims.push(ServiceHandle::new(
                        normalize_remote_label(&jstr(m, "type"), "casa"),
                        if srv.is_empty() { "Jabber".into() } else { srv },
                        user,
                    ));
                }
            }
        }
        if let Some(rels) = item.get("relations").and_then(|v| v.as_array()) {
            for r in rels {
                let person = jstr(r, "person");
                if !person.is_empty() {
                    let lbl = jstr(r, "type");
                    c.relations.push(LabeledValue::new(
                        if lbl.is_empty() { "relación".into() } else { lbl },
                        person,
                    ));
                }
            }
        }
        if let Some(bio) = item
            .get("biographies")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        {
            c.notes = jstr(bio, "value");
        }

        if !c.is_blank() {
            out.push(c);
        }
    }
    Ok((out, next_page))
}

// ============================================================================
// CardDAV genérico (Google CardDAV, iCloud, Nextcloud, Fastmail, WebDAV)
// ============================================================================

const CARDDAV_QUERY_FILTERED_BODY: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<C:addressbook-query xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
  <D:prop>
    <D:getetag/>
    <C:address-data/>
  </D:prop>
  <C:filter>
    <C:prop-filter name="FN"/>
  </C:filter>
</C:addressbook-query>"#;

const CARDDAV_QUERY_UNFILTERED_BODY: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<C:addressbook-query xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
  <D:prop>
    <D:getetag/>
    <C:address-data/>
  </D:prop>
</C:addressbook-query>"#;

const PROPFIND_ITEMS_BODY: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
  <D:prop>
    <D:getetag/>
    <D:resourcetype/>
  </D:prop>
</D:propfind>"#;

const PROPFIND_PRINCIPAL_BODY: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
  <D:prop>
    <D:current-user-principal/>
    <C:addressbook-home-set/>
    <D:resourcetype/>
  </D:prop>
</D:propfind>"#;

const PROPFIND_COLLECTIONS_BODY: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
  <D:prop>
    <D:resourcetype/>
    <D:displayname/>
  </D:prop>
</D:propfind>"#;

fn sync_carddav(account_id: &str, uri: &str, auth: AuthMethod<'_>) -> Result<Fetched, String> {
    // 1. Intentar leer la URI directamente como libreta (PROPFIND Depth:1 + addressbook-multiget)
    let direct_res = fetch_carddav_collection(account_id, uri, auth);
    if let Ok(ref fetched) = direct_res {
        if !fetched.is_empty() {
            return direct_res;
        }
    }

    // 2. Descubrimiento estándar RFC 6352: principal -> addressbook-home-set -> colecciones addressbook
    let mut candidate_books = Vec::new();
    if let Ok((200..=299, xml)) = curl_request(
        "PROPFIND",
        uri,
        auth,
        &[
            ("Depth", "0"),
            ("Content-Type", "application/xml; charset=utf-8"),
        ],
        Some(PROPFIND_PRINCIPAL_BODY),
    ) {
        let home_href = extract_nested_href(&xml, "addressbook-home-set").or_else(|| {
            let principal = extract_nested_href(&xml, "current-user-principal")?;
            let p_url = resolve_url(uri, &principal);
            let (code, p_xml) = curl_request(
                "PROPFIND",
                &p_url,
                auth,
                &[
                    ("Depth", "0"),
                    ("Content-Type", "application/xml; charset=utf-8"),
                ],
                Some(PROPFIND_PRINCIPAL_BODY),
            )
            .ok()?;
            if !(200..=299).contains(&code) {
                return None;
            }
            extract_nested_href(&p_xml, "addressbook-home-set")
        });

        if let Some(home) = home_href {
            let home_url = resolve_url(uri, &home);
            if let Ok((200..=299, list_xml)) = curl_request(
                "PROPFIND",
                &home_url,
                auth,
                &[
                    ("Depth", "1"),
                    ("Content-Type", "application/xml; charset=utf-8"),
                ],
                Some(PROPFIND_COLLECTIONS_BODY),
            ) {
                for href in extract_addressbook_hrefs(&list_xml) {
                    let book_url = resolve_url(&home_url, &href);
                    if !candidate_books.contains(&book_url) {
                        candidate_books.push(book_url);
                    }
                }
            }
        }
    }

    if candidate_books.is_empty() {
        return direct_res;
    }

    let mut all = Vec::new();
    let mut any_ok = false;
    let mut complete = true;
    let mut last_err: Option<String> = None;
    for book_url in candidate_books {
        match fetch_carddav_collection(account_id, &book_url, auth) {
            Ok(mut batch) => {
                any_ok = true;
                complete &= batch.complete;
                all.append(&mut batch.contacts);
            }
            Err(e) => {
                tracing::warn!("☁️ [Contactos] CardDAV falló en colección {book_url}: {e}");
                last_err = Some(e);
            }
        }
    }
    if any_ok {
        Ok(Fetched { contacts: all, complete: complete && last_err.is_none() })
    } else if let Some(e) = last_err {
        Err(e)
    } else {
        direct_res
    }
}

/// Descarga todos los contactos de una colección CardDAV usando el flujo estándar RFC 6352:
/// 1) `PROPFIND Depth: 1` para listar hrefs de tarjetas + `REPORT addressbook-multiget` en lotes de 50
///    (compatible con Google CardDAV, iCloud, Nextcloud, Fastmail, SabreDAV, Radicale).
/// 2) Respaldo a `REPORT addressbook-query` (con filtro `FN` y sin filtro) si no hubo hrefs.
fn fetch_carddav_collection(
    account_id: &str,
    url: &str,
    auth: AuthMethod<'_>,
) -> Result<Fetched, String> {
    // Paso A: PROPFIND Depth: 1 para obtener los hrefs de cada vCard
    let mut propfind_err: Option<String> = None;
    let mut listed = 0;
    match curl_request(
        "PROPFIND",
        url,
        auth,
        &[
            ("Depth", "1"),
            ("Content-Type", "application/xml; charset=utf-8"),
        ],
        Some(PROPFIND_ITEMS_BODY),
    ) {
        Ok((code, xml)) if (200..=299).contains(&code) => {
            let hrefs = extract_carddav_item_hrefs(&xml, url);
            tracing::info!(
                "☁️ [Contactos] CardDAV PROPFIND HTTP {code} en {url}: {} tarjeta(s) detectada(s)",
                hrefs.len()
            );
            listed = hrefs.len();
            if !hrefs.is_empty() {
                match fetch_carddav_multiget(account_id, url, &hrefs, auth) {
                    Ok(contacts) if !contacts.is_empty() => return Ok(contacts),
                    Ok(_) => {
                        tracing::info!(
                            "☁️ [Contactos] CardDAV multiget devolvió 0 vCards; probando addressbook-query"
                        );
                    }
                    Err(e) => {
                        tracing::warn!(
                            "☁️ [Contactos] CardDAV multiget error ({e}); probando addressbook-query"
                        );
                    }
                }
            }
        }
        Ok((code, _)) => {
            propfind_err = Some(format!("CardDAV PROPFIND HTTP {code}"));
        }
        Err(e) => {
            propfind_err = Some(e);
        }
    }

    // Paso B: respaldo REPORT addressbook-query (primero con filtro FN para Google, luego sin filtro)
    let mut last_err = propfind_err;
    for body in [CARDDAV_QUERY_FILTERED_BODY, CARDDAV_QUERY_UNFILTERED_BODY] {
        match curl_request(
            "REPORT",
            url,
            auth,
            &[
                ("Depth", "1"),
                ("Content-Type", "application/xml; charset=utf-8"),
            ],
            Some(body),
        ) {
            Ok((code, xml)) if (200..=299).contains(&code) => {
                let parsed = parse_carddav_multistatus(&xml, account_id);
                if !parsed.is_empty() {
                    return Ok(Fetched { complete: parsed.len() >= listed, contacts: parsed });
                }
            }
            Ok((code, _)) => {
                last_err = Some(format!("CardDAV REPORT HTTP {code}"));
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    match last_err {
        Some(e) => Err(e),
        // Con tarjetas en la lista y ninguna legible, no es que la libreta esté vacía.
        None => Ok(Fetched { contacts: Vec::new(), complete: listed == 0 }),
    }
}

fn fetch_carddav_multiget(
    account_id: &str,
    collection_url: &str,
    hrefs: &[String],
    auth: AuthMethod<'_>,
) -> Result<Fetched, String> {
    const BATCH_SIZE: usize = 50;
    let mut all = Vec::new();
    let mut last_err: Option<String> = None;

    for chunk in hrefs.chunks(BATCH_SIZE) {
        let body = build_carddav_multiget_body(chunk);
        match curl_request(
            "REPORT",
            collection_url,
            auth,
            &[
                ("Depth", "1"),
                ("Content-Type", "application/xml; charset=utf-8"),
            ],
            Some(&body),
        ) {
            Ok((code, xml)) if (200..=299).contains(&code) => {
                let mut batch = parse_carddav_multistatus(&xml, account_id);
                all.append(&mut batch);
            }
            Ok((code, _)) => {
                last_err = Some(format!("CardDAV multiget HTTP {code}"));
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    if !all.is_empty() || last_err.is_none() {
        Ok(Fetched { contacts: all, complete: last_err.is_none() })
    } else {
        Err(last_err.unwrap_or_else(|| "CardDAV multiget sin resultados".into()))
    }
}

fn build_carddav_multiget_body(hrefs: &[String]) -> String {
    let mut body = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n\
         <C:addressbook-multiget xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:carddav\">\n\
         \x20\x20<D:prop>\n\
         \x20\x20\x20\x20<D:getetag/>\n\
         \x20\x20\x20\x20<C:address-data/>\n\
         \x20\x20</D:prop>\n",
    );
    for h in hrefs {
        body.push_str("  <D:href>");
        body.push_str(&escape_xml_text(h));
        body.push_str("</D:href>\n");
    }
    body.push_str("</C:addressbook-multiget>");
    body
}

/// Extrae los `<href>` de tarjetas individuales a partir de un `PROPFIND Depth: 1`,
/// omitiendo las respuestas de la propia colección (`<collection/>` / `<addressbook/>`).
pub fn extract_carddav_item_hrefs(xml: &str, collection_url: &str) -> Vec<String> {
    let col_path = url_path_normalized(collection_url);
    let mut out = Vec::new();
    for resp in extract_tag_contents(xml, "response") {
        let rt_blocks = extract_tag_contents(&resp, "resourcetype");
        let is_collection = rt_blocks.iter().any(|rt| {
            let low = rt.to_ascii_lowercase();
            low.contains("collection") || low.contains("addressbook")
        });
        if is_collection {
            continue;
        }
        let Some(href) = extract_tag_contents(&resp, "href").into_iter().next() else {
            continue;
        };
        let cleaned = decode_xml_text(&href).trim().to_string();
        if cleaned.is_empty() {
            continue;
        }
        // Omitir la propia carpeta colección si el servidor no devolvió `<resourcetype><collection/></resourcetype>`
        if url_path_normalized(&cleaned) == col_path {
            continue;
        }
        if !out.contains(&cleaned) {
            out.push(cleaned);
        }
    }
    out
}

fn url_path_normalized(u: &str) -> String {
    let path = if let Some(rest) = u
        .strip_prefix("https://")
        .or_else(|| u.strip_prefix("http://"))
    {
        match rest.find('/') {
            Some(idx) => &rest[idx..],
            None => "/",
        }
    } else {
        u
    };
    let trimmed = path.trim_end_matches('/');
    trimmed.to_ascii_lowercase().replace("%40", "@")
}

fn escape_xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Extrae bloques `<address-data>` de una respuesta XML CardDAV multistatus y parsea sus vCards.
pub fn parse_carddav_multistatus(xml: &str, account_id: &str) -> Vec<Contact> {
    let mut out = Vec::new();
    for (idx, block) in extract_tag_contents(xml, "address-data").into_iter().enumerate() {
        let cleaned = decode_xml_text(&block);
        for mut c in vcard::parse_vcards(&cleaned, None) {
            c.account_id = account_id.to_string();
            if c.remote_uid.is_none() {
                let fallback_key = format!(
                    "carddav:{}:{}:{idx}",
                    c.first_name, c.last_name
                );
                c.remote_uid = Some(fallback_key);
            }
            out.push(c);
        }
    }
    out
}

// ============================================================================
// Microsoft 365 (Microsoft Graph API)
// ============================================================================

fn sync_ms_graph(account_id: &str, token: &str) -> Result<Fetched, String> {
    let mut url = "https://graph.microsoft.com/v1.0/me/contacts?$top=500".to_string();
    let mut all = Vec::new();
    for _ in 0..10 {
        let (code, body) = curl_request("GET", &url, AuthMethod::Bearer(token), &[], None)?;
        if code != 200 {
            return Err(format!("Microsoft Graph HTTP {code}"));
        }
        let (mut batch, next) = parse_ms_graph_json(&body, account_id)?;
        all.append(&mut batch);
        match next {
            Some(n) => url = n,
            None => return Ok(Fetched { contacts: all, complete: true }),
        }
    }
    Ok(Fetched { contacts: all, complete: false })
}

/// Parsea una respuesta JSON de Microsoft Graph `/v1.0/me/contacts`.
pub fn parse_ms_graph_json(
    raw: &str,
    account_id: &str,
) -> Result<(Vec<Contact>, Option<String>), String> {
    let root: serde_json::Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let next = root
        .get("@odata.nextLink")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let Some(arr) = root.get("value").and_then(|v| v.as_array()) else {
        return Ok((Vec::new(), next));
    };

    let now = now_unix();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let mut c = Contact::default();
        c.account_id = account_id.to_string();
        c.updated_at = now;
        c.remote_uid = item.get("id").and_then(|v| v.as_str()).map(str::to_string);
        c.first_name = jstr(item, "givenName");
        c.middle_name = jstr(item, "middleName");
        c.last_name = jstr(item, "surname");
        c.nickname = jstr(item, "nickName");
        c.company = jstr(item, "companyName");
        c.job_title = jstr(item, "jobTitle");
        c.department = jstr(item, "department");
        c.notes = jstr(item, "personalNotes");
        if let Some(bd) = item.get("birthday").and_then(|v| v.as_str()) {
            c.birthday = bd.split('T').next().unwrap_or(bd).to_string();
        }
        let mob = jstr(item, "mobilePhone");
        if !mob.is_empty() {
            c.phones.push(LabeledValue::new("celular", mob));
        }
        if let Some(arr) = item.get("homePhones").and_then(|v| v.as_array()) {
            for p in arr.iter().filter_map(|v| v.as_str()) {
                if !p.trim().is_empty() {
                    c.phones.push(LabeledValue::new("casa", p.trim()));
                }
            }
        }
        if let Some(arr) = item.get("businessPhones").and_then(|v| v.as_array()) {
            for p in arr.iter().filter_map(|v| v.as_str()) {
                if !p.trim().is_empty() {
                    c.phones.push(LabeledValue::new("trabajo", p.trim()));
                }
            }
        }
        if let Some(arr) = item.get("emailAddresses").and_then(|v| v.as_array()) {
            for e in arr {
                let addr = jstr(e, "address");
                if !addr.is_empty() {
                    c.emails.push(LabeledValue::new("trabajo", addr));
                }
            }
        }
        for (key, lbl) in [("homeAddress", "casa"), ("businessAddress", "trabajo")] {
            if let Some(a) = item.get(key) {
                let pa = PostalAddress {
                    label: lbl.into(),
                    street: jstr(a, "street"),
                    postal_code: jstr(a, "postalCode"),
                    city: jstr(a, "city"),
                    state: jstr(a, "state"),
                    country: jstr(a, "countryOrRegion"),
                };
                if !pa.is_empty() {
                    c.addresses.push(pa);
                }
            }
        }
        if !c.is_blank() {
            out.push(c);
        }
    }
    Ok((out, next))
}

// ============================================================================
// Utilidades ligeras JSON / XML / URL
// ============================================================================

fn jstr(obj: &serde_json::Value, key: &str) -> String {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn normalize_remote_label(raw: &str, fallback: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "mobile" | "cell" => "celular".into(),
        "home" => "casa".into(),
        "work" | "office" => "trabajo".into(),
        "main" => "principal".into(),
        "homefax" | "home_fax" => "fax casa".into(),
        "workfax" | "work_fax" => "fax trabajo".into(),
        "other" => "otro".into(),
        "homepage" => "página web".into(),
        "" => fallback.into(),
        custom => custom.to_string(),
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_encode_path_allow_at(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'@') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn resolve_url(base: &str, href: &str) -> String {
    let href = href.trim();
    if href.starts_with("https://") || href.starts_with("http://") {
        return href.to_string();
    }
    if let Some(rest) = base.strip_prefix("https://") {
        let host = rest.split('/').next().unwrap_or(rest);
        if href.starts_with('/') {
            return format!("https://{host}{href}");
        }
        let trimmed = base.trim_end_matches('/');
        return format!("{trimmed}/{href}");
    }
    href.to_string()
}

fn extract_tag_contents(xml: &str, local_name: &str) -> Vec<String> {
    let lower = xml.to_ascii_lowercase();
    let needle = local_name.to_ascii_lowercase();
    let mut res = Vec::new();
    let mut pos = 0;
    while let Some(lt) = lower[pos..].find('<') {
        let tag_start = pos + lt;
        let Some(gt_rel) = lower[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + gt_rel;
        let header = &lower[tag_start + 1..tag_end];
        let trimmed = header.trim();
        let is_open = !trimmed.starts_with('/') && !trimmed.ends_with('/');
        let tag_token = trimmed.split_whitespace().next().unwrap_or("");
        let local = tag_token.rsplit(':').next().unwrap_or(tag_token);
        if is_open && local == needle {
            let content_start = tag_end + 1;
            // Buscar cierre `</...:local_name>` o `</local_name>`
            let mut search = content_start;
            while let Some(cl_rel) = lower[search..].find("</") {
                let cl_start = search + cl_rel;
                let Some(cl_gt_rel) = lower[cl_start..].find('>') else {
                    break;
                };
                let cl_end = cl_start + cl_gt_rel;
                let close_tok = lower[cl_start + 2..cl_end].trim();
                let close_local = close_tok.rsplit(':').next().unwrap_or(close_tok);
                if close_local == needle {
                    res.push(xml[content_start..cl_start].to_string());
                    pos = cl_end + 1;
                    break;
                }
                search = cl_end + 1;
            }
            if pos <= tag_end {
                pos = tag_end + 1;
            }
        } else {
            pos = tag_end + 1;
        }
    }
    res
}

fn extract_nested_href(xml: &str, outer_tag: &str) -> Option<String> {
    for inner in extract_tag_contents(xml, outer_tag) {
        if let Some(href) = extract_tag_contents(&inner, "href").into_iter().next() {
            let cleaned = decode_xml_text(&href).trim().to_string();
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

fn extract_addressbook_hrefs(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for resp in extract_tag_contents(xml, "response") {
        if resp.to_lowercase().contains("addressbook") {
            if let Some(href) = extract_tag_contents(&resp, "href").into_iter().next() {
                let cleaned = decode_xml_text(&href).trim().to_string();
                if !cleaned.is_empty() && !out.contains(&cleaned) {
                    out.push(cleaned);
                }
            }
        }
    }
    out
}

fn decode_xml_text(raw: &str) -> String {
    let s = raw.trim();
    let s = s
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .unwrap_or(s);
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#13;", "\r")
        .replace("&#xD;", "\r")
        .replace("&#10;", "\n")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_google_people_connections_and_other_contacts() {
        let json = r#"{
          "connections": [{
            "resourceName": "people/c123",
            "names": [{"givenName": "Angélica", "familyName": "Alvarado"}],
            "organizations": [{"name": "Atracción de Talentos", "title": "Directora"}],
            "phoneNumbers": [{"value": "+52 55 8032 0886", "type": "mobile"}],
            "emailAddresses": [{"value": "angelica@example.com", "type": "work"}],
            "birthdays": [{"date": {"day": 14, "month": 5, "year": 1991}}]
          }]
        }"#;
        let (list, next) = parse_google_people_json(json, "acc_g", false).unwrap();
        assert!(next.is_none());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].remote_uid.as_deref(), Some("people/c123"));
        assert_eq!(list[0].first_name, "Angélica");
        assert_eq!(list[0].last_name, "Alvarado");
        assert_eq!(list[0].phones[0].label, "celular");
        assert_eq!(list[0].emails[0].label, "trabajo");
        assert_eq!(list[0].birthday, "14/05/1991");
        assert!(!list[0].other_known);
    }

    #[test]
    fn parses_carddav_multistatus_vcards() {
        let xml = r#"<D:multistatus xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
          <D:response>
            <D:href>/book/1.vcf</D:href>
            <D:propstat><D:prop>
              <C:address-data>BEGIN:VCARD&#13;
VERSION:3.0&#13;
UID:uid-42&#13;
N:Chan;Jisel;;;&#13;
FN:Jisel Chan&#13;
TEL;TYPE=CELL:+52 55 0000 1111&#13;
END:VCARD</C:address-data>
            </D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;
        let list = parse_carddav_multistatus(xml, "acc_dav");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].remote_uid.as_deref(), Some("uid-42"));
        assert_eq!(list[0].first_name, "Jisel");
        assert_eq!(list[0].last_name, "Chan");
        assert_eq!(list[0].phones[0].value, "+52 55 0000 1111");
    }

    #[test]
    fn extracts_carddav_item_hrefs_skipping_collection() {
        let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
          <d:response>
            <d:href>/carddav/v1/principals/user@gmail.com/lists/default/</d:href>
            <d:propstat><d:prop>
              <d:resourcetype><d:collection/><card:addressbook/></d:resourcetype>
            </d:prop></d:propstat>
          </d:response>
          <d:response>
            <d:href>/carddav/v1/principals/user@gmail.com/lists/default/111</d:href>
            <d:propstat><d:prop>
              <d:getetag>"abc"</d:getetag>
              <d:resourcetype/>
            </d:prop></d:propstat>
          </d:response>
          <d:response>
            <d:href>/carddav/v1/principals/user@gmail.com/lists/default/222</d:href>
            <d:propstat><d:prop>
              <d:getetag>"def"</d:getetag>
              <d:resourcetype></d:resourcetype>
            </d:prop></d:propstat>
          </d:response>
        </d:multistatus>"#;
        let hrefs = extract_carddav_item_hrefs(
            xml,
            "https://www.googleapis.com/carddav/v1/principals/user@gmail.com/lists/default/",
        );
        assert_eq!(
            hrefs,
            vec![
                "/carddav/v1/principals/user@gmail.com/lists/default/111",
                "/carddav/v1/principals/user@gmail.com/lists/default/222",
            ]
        );
        let body = build_carddav_multiget_body(&hrefs);
        assert!(body.contains("<C:addressbook-multiget"));
        assert!(body.contains("<D:href>/carddav/v1/principals/user@gmail.com/lists/default/111</D:href>"));
    }

    #[test]
    fn parses_ms_graph_contacts_json() {
        let json = r#"{
          "value": [{
            "id": "ms-1",
            "givenName": "Mateo",
            "surname": "Aulis Vega",
            "mobilePhone": "+52 55 2222 3333",
            "emailAddresses": [{"address": "mateo@example.com"}]
          }]
        }"#;
        let (list, _) = parse_ms_graph_json(json, "acc_ms").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].remote_uid.as_deref(), Some("ms-1"));
        assert_eq!(list[0].first_name, "Mateo");
        assert_eq!(list[0].emails[0].value, "mateo@example.com");
    }
}
