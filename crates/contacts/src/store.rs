//! Persistencia local de la libreta de Contactos y descubrimiento de cuentas CardDAV/GOA.

use crate::model::{Contact, ContactsAccount, ContactsBook, LabeledValue};
use std::path::{Path, PathBuf};

/// Ruta principal de datos de Contactos: `~/.local/share/malus-de/contacts/contacts.json`.
pub fn data_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            home.join(".local/share")
        });
    base.join("malus-de/contacts/contacts.json")
}

/// Carga la libreta de Contactos desde disco o inicializa una libreta limpia con «Mi tarjeta».
pub fn load() -> ContactsBook {
    let path = data_path();
    let mut book = if let Ok(raw) = std::fs::read_to_string(&path) {
        serde_json::from_str::<ContactsBook>(&raw).unwrap_or_default()
    } else {
        seed_initial_book()
    };
    book.ensure_accounts();
    sync_discovered_accounts(&mut book);
    book
}

/// Guarda la libreta de forma atómica (`archivo.tmp` → `rename`).
pub fn save(book: &ContactsBook) -> Result<(), String> {
    let path = data_path();
    save_to(&path, book)
}

pub fn save_to(path: &Path, book: &ContactsBook) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(book).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

/// Crea la libreta inicial con la tarjeta personal del usuario actual.
fn seed_initial_book() -> ContactsBook {
    let mut book = ContactsBook::default();
    book.ensure_accounts();

    let (first, last) = current_user_full_name();
    let mut me = Contact::default();
    me.first_name = first;
    me.last_name = last;
    me.is_me = true;
    me.notes = String::new();
    me.phones = Vec::new();
    me.emails = Vec::new();
    if let Ok(host) = std::fs::read_to_string("/etc/hostname") {
        let h = host.trim();
        if !h.is_empty() {
            me.company = format!("Malus DE · {h}");
        }
    }
    book.contacts.push(me);

    // Ejemplo ligero de soporte para que la lista y búsqueda muestren la agrupación alfabética.
    let mut malus = Contact::default();
    malus.is_company = true;
    malus.company = "Malus DE".to_string();
    malus.urls.push(LabeledValue::new("página web", "https://malus.dev"));
    malus.poster_palette = 1;
    book.contacts.push(malus);

    let _ = save(&book);
    book
}

fn current_user_full_name() -> (String, String) {
    let user = std::env::var("USER").unwrap_or_else(|_| "Usuario".to_string());
    if let Ok(passwd) = std::fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let cols: Vec<&str> = line.split(':').collect();
            if cols.len() >= 5 && cols[0] == user {
                let gecos = cols[4].split(',').next().unwrap_or("").trim();
                if !gecos.is_empty() {
                    let mut parts = gecos.split_whitespace();
                    let first = parts.next().unwrap_or("").to_string();
                    let rest = parts.collect::<Vec<_>>().join(" ");
                    return (first, rest);
                }
            }
        }
    }
    let mut chars = user.chars();
    let cap = match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Usuario".to_string(),
    };
    (cap, String::new())
}

/// Descubre cuentas Online Accounts configuradas en `~/.config/goa-1.0/accounts.conf`
/// (GOA usa `ContactsDisabled=true` cuando están apagados; por omisión están activos).
fn sync_discovered_accounts(book: &mut ContactsBook) {
    let cfg_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            home.join(".config")
        });
    let goa_path = cfg_dir.join("goa-1.0/accounts.conf");
    let Ok(raw) = std::fs::read_to_string(&goa_path) else {
        return;
    };

    let mut current_id: Option<String> = None;
    let mut provider = String::new();
    let mut identity = String::new();
    let mut carddav_uri = String::new();
    let mut contacts_disabled = false;

    let flush = |book: &mut ContactsBook,
                 id: &Option<String>,
                 provider: &str,
                 identity: &str,
                 carddav_uri: &str,
                 disabled: bool| {
        let Some(acc_id) = id else { return };
        let prov = provider.to_lowercase();
        let supports_contacts = matches!(prov.as_str(), "google" | "ms_graph" | "exchange" | "owncloud")
            || (prov == "webdav" && !carddav_uri.trim().is_empty());
        if !supports_contacts {
            return;
        }
        let kind = match prov.as_str() {
            "google" => "Google",
            "ms_graph" => "Microsoft 365",
            "exchange" => "Microsoft Exchange",
            "owncloud" => "Nextcloud CardDAV",
            _ if carddav_uri.contains("icloud.com") => "iCloud CardDAV",
            _ if carddav_uri.contains("fastmail.com") => "Fastmail CardDAV",
            _ => "CardDAV",
        };
        let name = match prov.as_str() {
            "google" => "Google".to_string(),
            "ms_graph" => "Microsoft 365".to_string(),
            "exchange" => "Exchange".to_string(),
            "owncloud" => "Nextcloud".to_string(),
            _ if carddav_uri.contains("icloud.com") || identity.contains("icloud") => {
                "iCloud".to_string()
            }
            _ if carddav_uri.contains("fastmail.com") => "Fastmail".to_string(),
            _ if !identity.is_empty() => identity.to_string(),
            _ => kind.to_string(),
        };
        if let Some(existing) = book.accounts.iter_mut().find(|a| a.id == *acc_id) {
            existing.enabled = !disabled;
            if !identity.is_empty() {
                existing.username = identity.to_string();
            }
            return;
        }
        book.accounts.push(ContactsAccount {
            id: acc_id.clone(),
            name,
            kind: kind.to_string(),
            username: identity.to_string(),
            enabled: !disabled,
            fetch_interval: "Automáticamente".to_string(),
        });
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            flush(
                book,
                &current_id,
                &provider,
                &identity,
                &carddav_uri,
                contacts_disabled,
            );
            let sect = &trimmed[1..trimmed.len() - 1];
            current_id = sect.strip_prefix("Account ").map(str::to_string);
            provider.clear();
            identity.clear();
            carddav_uri.clear();
            contacts_disabled = false;
        } else if let Some((k, v)) = trimmed.split_once('=') {
            match k.trim() {
                "Provider" => provider = v.trim().to_string(),
                "PresentationIdentity" | "Identity" if identity.is_empty() => {
                    identity = v.trim().to_string()
                }
                "CardDavUri" => carddav_uri = v.trim().to_string(),
                "ContactsDisabled" => contacts_disabled = v.trim().eq_ignore_ascii_case("true"),
                _ => {}
            }
        }
    }
    flush(
        book,
        &current_id,
        &provider,
        &identity,
        &carddav_uri,
        contacts_disabled,
    );
}
