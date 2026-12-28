//! Las tarjetas de Wallet: las guardadas en Malus, cifradas en el llavero del usuario, y las que tienen
//! los navegadores.
//!
//! De un navegador solo se lee lo que deja sin cifrar (titular, vencimiento y, a veces, los 4 últimos
//! dígitos). Los números los cifra cada navegador con su propia clave y aquí no se tocan.

use malus_de_common::config::WalletConfig;
use malus_de_common::i18n::t;
use malus_de_common::pam_auth::zeroize_string;
use passwords_core::keyring::{self, Keyring};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const SCHEMA: &str = "org.malus_de.Wallet";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Brand {
    Visa,
    Mastercard,
    Amex,
    Other,
}

impl Brand {
    /// Por los primeros dígitos, que bastan aunque el número esté a medio escribir.
    pub(crate) fn of_number(digits: &str) -> Self {
        let first = |n: usize| digits.get(..n).and_then(|d| d.parse::<u32>().ok()).unwrap_or(0);
        if digits.starts_with('4') {
            Self::Visa
        } else if matches!(first(2), 34 | 37) {
            Self::Amex
        } else if matches!(first(2), 51..=55) || matches!(first(4), 2221..=2720) {
            Self::Mastercard
        } else {
            Self::Other
        }
    }

    /// Por el nombre que le da un navegador («VISA», «masterCard», «amex»…).
    fn named(name: &str) -> Self {
        match name.to_lowercase().replace([' ', '_'], "").as_str() {
            "visa" => Self::Visa,
            "mastercard" => Self::Mastercard,
            "amex" | "americanexpress" => Self::Amex,
            _ => Self::Other,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Visa => "Visa",
            Self::Mastercard => "Mastercard",
            Self::Amex => "American Express",
            Self::Other => t("settings_wallet.card"),
        }
    }
}

/// Número de una tarjeta: se borra de la memoria al soltarlo.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Number(String);

impl Drop for Number {
    fn drop(&mut self) {
        zeroize_string(&mut self.0);
    }
}

impl std::ops::Deref for Number {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<String> for Number {
    fn from(digits: String) -> Self {
        Self(digits)
    }
}

/// Tarjeta guardada en Malus. Sin `Debug`: lleva el número.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Card {
    pub id: String,
    pub label: String,
    pub holder: String,
    /// Solo dígitos. Vacío en las que venían de una versión que no lo guardaba.
    pub number: Number,
    pub last4: String,
    pub brand: String,
    /// «MM/AA».
    pub expiry: String,
}

impl Card {
    pub(crate) fn brand(&self) -> Brand {
        if self.number.is_empty() { Brand::named(&self.brand) } else { Brand::of_number(&self.number) }
    }

    pub(crate) fn last4(&self) -> &str {
        self.number.get(self.number.len().saturating_sub(4)..).filter(|d| !d.is_empty()).unwrap_or(&self.last4)
    }

    pub(crate) fn title(&self) -> &str {
        if self.label.is_empty() { self.brand().name() } else { &self.label }
    }
}

/// Tarjeta que guarda un navegador.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BrowserCard {
    pub browser: &'static str,
    pub label: String,
    pub holder: String,
    pub expiry: String,
    /// Vacío si el navegador no lo deja a la vista.
    pub last4: String,
    pub brand: Brand,
    /// Orden que abre el navegador en su página de tarjetas.
    pub open: Vec<String>,
}

pub(crate) fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Largo de una tarjeta y dígito de control (Luhn).
pub(crate) fn is_card_number(digits: &str) -> bool {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, d)| match (i % 2, u32::from(d - b'0')) {
            (0, d) => d,
            (_, d) if d > 4 => d * 2 - 9,
            (_, d) => d * 2,
        })
        .sum();
    (12..=19).contains(&digits.len()) && sum % 10 == 0
}

/// «4242 4242 4242 4242», o «3782 822463 10005» si es American Express.
pub(crate) fn grouped(digits: &str) -> String {
    let amex = Brand::of_number(digits) == Brand::Amex;
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if if amex { i == 4 || i == 10 } else { i > 0 && i % 4 == 0 } {
            out.push(' ');
        }
        out.push(digit);
    }
    out
}

/// «8/28», «08/2028» o «0828» → «08/28».
pub(crate) fn expiry(text: &str) -> Option<String> {
    let parts: Vec<String> = text.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(str::to_string).collect();
    let (month, year) = match parts.as_slice() {
        [month, year] => (month.clone(), year.clone()),
        [all] if matches!(all.len(), 4 | 6) => (all[..2].to_string(), all[2..].to_string()),
        _ => return None,
    };
    let month: u32 = month.parse().ok().filter(|m| (1..=12).contains(m))?;
    let year = match year.len() {
        2 => &year[..],
        4 => &year[2..],
        _ => return None,
    };
    Some(format!("{month:02}/{year}"))
}

// ---- Llavero -----------------------------------------------------------------------------

/// Cuántas hay en total. No desbloquea nada ni lee ningún secreto.
pub(crate) fn count() -> usize {
    keyring::count(SCHEMA).unwrap_or(0) + WalletConfig::load().autofill_cards.len() + browser_cards().len()
}

pub(crate) fn load() -> Result<Vec<Card>, String> {
    let keyring = Keyring::connect(SCHEMA).map_err(|e| e.to_string())?;
    adopt_old(&keyring);
    let mut cards: Vec<Card> = keyring
        .load_all()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|mut json| {
            let card = serde_json::from_slice(&json).ok();
            malus_de_common::pam_auth::zeroize_bytes(&mut json);
            card
        })
        .collect();
    cards.sort_by_key(|card| card.title().to_lowercase());
    Ok(cards)
}

/// Pasa al llavero las de `wallet.toml`, de cuando solo se guardaban los 4 últimos dígitos.
fn adopt_old(keyring: &Keyring) {
    let mut config = WalletConfig::load();
    if config.autofill_cards.is_empty() {
        return;
    }
    config.autofill_cards.retain(|old| {
        let card = Card {
            id: passwords_core::vault::new_id(),
            label: old.label.clone(),
            holder: old.holder.clone(),
            last4: old.last4.clone(),
            brand: old.brand.clone(),
            expiry: old.expiry.clone(),
            number: Number::default(),
        };
        store(keyring, &card).is_err()
    });
    if let Err(err) = config.save() {
        tracing::warn!("no se pudo guardar wallet.toml: {err}");
    }
}

fn store(keyring: &Keyring, card: &Card) -> Result<(), String> {
    let mut json = serde_json::to_vec(card).map_err(|e| e.to_string())?;
    // Los atributos no van cifrados: ni titular ni dígitos.
    let saved = keyring.save(&card.id, "Wallet", HashMap::new(), &json).map_err(|e| e.to_string());
    malus_de_common::pam_auth::zeroize_bytes(&mut json);
    saved
}

/// Crea la tarjeta (si `id` está vacío) o la cambia.
pub(crate) fn save(mut card: Card) -> Result<(), String> {
    if card.id.is_empty() {
        card.id = passwords_core::vault::new_id();
    }
    store(&Keyring::connect(SCHEMA).map_err(|e| e.to_string())?, &card)
}

pub(crate) fn delete(id: &str) -> Result<(), String> {
    Keyring::connect(SCHEMA).and_then(|keyring| keyring.delete(id)).map_err(|e| e.to_string())
}

// ---- Navegadores -------------------------------------------------------------------------

struct Chromium {
    name: &'static str,
    /// Dentro de la carpeta de configuración.
    dir: &'static str,
    commands: &'static [&'static str],
    flatpak: &'static str,
}

const CHROMIUMS: [Chromium; 7] = [
    Chromium { name: "Brave", dir: "BraveSoftware/Brave-Browser", commands: &["brave-browser", "brave"], flatpak: "com.brave.Browser" },
    Chromium { name: "Brave", dir: "BraveSoftware/Brave-Origin", commands: &["brave-origin"], flatpak: "" },
    Chromium { name: "Chrome", dir: "google-chrome", commands: &["google-chrome-stable", "google-chrome"], flatpak: "com.google.Chrome" },
    Chromium { name: "Chromium", dir: "chromium", commands: &["chromium", "chromium-browser"], flatpak: "org.chromium.Chromium" },
    Chromium { name: "Edge", dir: "microsoft-edge", commands: &["microsoft-edge-stable", "microsoft-edge"], flatpak: "com.microsoft.Edge" },
    Chromium { name: "Vivaldi", dir: "vivaldi", commands: &["vivaldi-stable", "vivaldi"], flatpak: "com.vivaldi.Vivaldi" },
    Chromium { name: "Opera", dir: "opera", commands: &["opera"], flatpak: "com.opera.Opera" },
];

const FIREFOX_FLATPAK: &str = "org.mozilla.firefox";

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

pub(crate) fn browser_cards() -> Vec<BrowserCard> {
    let home = home();
    // La sesión de Malus tiene su propia carpeta de configuración.
    let mut configs = vec![home.join(".config")];
    if let Some(own) = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|own| *own != configs[0]) {
        configs.insert(0, own);
    }
    browser_cards_in(&home, &configs)
}

fn browser_cards_in(home: &Path, configs: &[PathBuf]) -> Vec<BrowserCard> {
    let apps = home.join(".var/app");
    let flatpak_run = |id: &str| ["flatpak", "run", id].map(str::to_string).to_vec();
    let mut cards = Vec::new();
    for browser in &CHROMIUMS {
        for config in configs {
            let command = browser.commands.iter().find(|c| glib::find_program_in_path(c).is_some()).unwrap_or(&browser.commands[0]);
            cards.extend(chromium_cards(browser.name, &config.join(browser.dir), &[command.to_string()]));
        }
        if !browser.flatpak.is_empty() {
            cards.extend(chromium_cards(browser.name, &apps.join(browser.flatpak).join("config").join(browser.dir), &flatpak_run(browser.flatpak)));
        }
    }
    let own = configs.iter().map(|config| config.join("mozilla/firefox")).chain([home.join(".mozilla/firefox")]);
    for dir in own {
        cards.extend(firefox_cards(&dir, &["firefox".to_string()]));
    }
    cards.extend(firefox_cards(&apps.join(FIREFOX_FLATPAK).join(".mozilla/firefox"), &flatpak_run(FIREFOX_FLATPAK)));
    cards
}

/// Carpetas de `dir` que contienen `file`: los perfiles del navegador, en orden.
fn profiles(dir: &Path, file: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.join(file).is_file()).collect();
    found.sort();
    found
}

/// Sin tocar el archivo: el navegador lo tiene bloqueado mientras está abierto.
fn open_untouched(path: &Path) -> rusqlite::Result<Connection> {
    let escaped: String = path.to_string_lossy().chars().map(|c| match c {
        '%' => "%25".to_string(),
        '?' => "%3f".to_string(),
        '#' => "%23".to_string(),
        c => c.to_string(),
    }).collect();
    Connection::open_with_flags(format!("file:{escaped}?mode=ro&immutable=1"), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)
}

fn chromium_cards(browser: &'static str, dir: &Path, command: &[String]) -> Vec<BrowserCard> {
    // Las del equipo no dicen sus dígitos: `card_number_encrypted` no se pide. Las de la cuenta, sí.
    const LOCAL: &str = "SELECT name_on_card, nickname, expiration_month, expiration_year, '', '' FROM credit_cards";
    const ACCOUNT: &str = "SELECT name_on_card, nickname, exp_month, exp_year, last_four, network FROM masked_credit_cards";
    let mut cards = Vec::new();
    for profile in profiles(dir, "Web Data") {
        let Ok(db) = open_untouched(&profile.join("Web Data")) else { continue };
        let mut open = command.to_vec();
        open.push(format!("--profile-directory={}", profile.file_name().unwrap_or_default().to_string_lossy()));
        open.push("chrome://settings/payments".to_string());
        for query in [LOCAL, ACCOUNT] {
            let read = || -> rusqlite::Result<Vec<BrowserCard>> {
                let mut statement = db.prepare(query)?;
                let rows = statement.query_map([], |row| {
                    let text = |i: usize| -> rusqlite::Result<String> {
                        use rusqlite::types::Value;
                        Ok(match row.get::<_, Value>(i)? {
                            Value::Text(text) => text,
                            Value::Integer(n) => n.to_string(),
                            _ => String::new(),
                        })
                    };
                    Ok(BrowserCard {
                        browser,
                        holder: text(0)?,
                        label: text(1)?,
                        expiry: expiry(&format!("{}/{}", text(2)?, text(3)?)).unwrap_or_default(),
                        last4: text(4)?,
                        brand: Brand::named(&text(5)?),
                        open: open.clone(),
                    })
                })?;
                rows.collect()
            };
            match read() {
                Ok(found) => cards.extend(found),
                Err(err) => tracing::debug!("tarjetas de {browser}: {err}"),
            }
        }
    }
    cards
}

fn firefox_cards(dir: &Path, command: &[String]) -> Vec<BrowserCard> {
    let mut cards = Vec::new();
    for profile in profiles(dir, "autofill-profiles.json") {
        let Some(json) = std::fs::read_to_string(profile.join("autofill-profiles.json")).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else { continue };
        for card in json["creditCards"].as_array().into_iter().flatten().filter(|card| card["deleted"] != true) {
            let text = |key: &str| match &card[key] {
                serde_json::Value::String(text) => text.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            // Aquí el número ya viene tapado: «************4242».
            let shown = digits(&text("cc-number"));
            cards.push(BrowserCard {
                browser: "Firefox",
                label: String::new(),
                holder: text("cc-name"),
                expiry: expiry(&format!("{}/{}", text("cc-exp-month"), text("cc-exp-year"))).unwrap_or_default(),
                last4: if shown.len() == 4 { shown } else { String::new() },
                brand: Brand::named(&text("cc-type")),
                open: command.iter().cloned().chain(["about:preferences#privacy".to_string()]).collect(),
            });
        }
    }
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_dates_are_checked_and_tidied() {
        for good in ["4242424242424242", "5555555555554444", "2223003122003222", "378282246310005"] {
            assert!(is_card_number(good), "{good}");
        }
        assert!(!is_card_number("4242424242424243"));
        assert!(!is_card_number("0000"));
        assert_eq!(Brand::of_number("2223003122003222"), Brand::Mastercard);
        assert_eq!(Brand::of_number("37"), Brand::Amex);
        assert_eq!(Brand::of_number(""), Brand::Other);
        assert_eq!(grouped("4242424242424242"), "4242 4242 4242 4242");
        assert_eq!(grouped("378282246310005"), "3782 822463 10005");
        for text in ["8/28", "08/2028", "0828", "08 - 28"] {
            assert_eq!(expiry(text).as_deref(), Some("08/28"), "{text}");
        }
        assert_eq!(expiry("13/28"), None);
        assert_eq!(expiry("/"), None);
    }

    #[test]
    fn a_card_without_its_number_still_shows_the_last_digits() {
        let old = Card { last4: "1881".into(), brand: "Visa".into(), ..Card::default() };
        assert_eq!((old.last4(), old.title()), ("1881", "Visa"));
        let card = Card { number: "5555555555554444".to_string().into(), label: "Débito".into(), ..Card::default() };
        assert_eq!((card.last4(), card.title(), card.brand()), ("4444", "Débito", Brand::Mastercard));
    }

    #[test]
    fn browser_cards_come_without_their_number() {
        let home = std::env::temp_dir().join(format!("malus-wallet-browsers-{}", std::process::id()));
        // «#» y «%» en la ruta no deben romper la dirección de SQLite.
        let own = home.join("con#fig%20");
        let brave = own.join("BraveSoftware/Brave-Origin/Profile 1");
        std::fs::create_dir_all(&brave).unwrap();
        let db = Connection::open(brave.join("Web Data")).unwrap();
        db.execute_batch(
            "CREATE TABLE credit_cards (guid TEXT, name_on_card TEXT, expiration_month INTEGER, expiration_year INTEGER, card_number_encrypted BLOB, nickname TEXT);
             INSERT INTO credit_cards VALUES ('a', 'Alicia', 8, 2028, x'763131', 'Nómina');
             CREATE TABLE masked_credit_cards (name_on_card TEXT, nickname TEXT, exp_month INTEGER, exp_year INTEGER, last_four TEXT, network TEXT);
             INSERT INTO masked_credit_cards VALUES ('Alicia', NULL, 1, 2030, '1881', 'VISA');",
        )
        .unwrap();
        let firefox = home.join(".mozilla/firefox/abc.default");
        std::fs::create_dir_all(&firefox).unwrap();
        let json = r#"{"creditCards":[{"cc-name":"Alicia","cc-number":"************4242","cc-number-encrypted":"xxxx","cc-exp-month":8,"cc-exp-year":2028,"cc-type":"mastercard"},{"deleted":true}]}"#;
        std::fs::write(firefox.join("autofill-profiles.json"), json).unwrap();

        let cards = browser_cards_in(&home, &[own]);
        let seen: Vec<_> = cards.iter().map(|c| (c.browser, c.label.as_str(), c.last4.as_str(), c.expiry.as_str(), c.brand)).collect();
        assert_eq!(seen, [("Brave", "Nómina", "", "08/28", Brand::Other), ("Brave", "", "1881", "01/30", Brand::Visa), ("Firefox", "", "4242", "08/28", Brand::Mastercard)]);
        assert_eq!(cards[0].open[1..], ["--profile-directory=Profile 1", "chrome://settings/payments"]);
        let _ = std::fs::remove_dir_all(&home);
    }
}
