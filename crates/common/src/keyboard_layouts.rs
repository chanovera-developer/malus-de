//! Catálogo de distribuciones de teclado del sistema (`xkeyboard-config`), con sus nombres en el
//! idioma del entorno y los idiomas a los que sirven.

use crate::i18n::{self, Language};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

const REGISTRY: &str = "/usr/share/X11/xkb/rules/evdev.xml";
const LANGUAGES: &str = "/usr/share/iso-codes/json/iso_639-3.json";

/// Una fuente de entrada: la distribución de teclado y su variante, con los nombres de XKB.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct InputSource {
    pub layout: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub variant: String,
}

impl InputSource {
    pub fn new(layout: &str, variant: &str) -> Self {
        Self { layout: layout.trim().to_string(), variant: variant.trim().to_string() }
    }

    pub fn display_name(&self) -> String {
        if self.variant.is_empty() {
            if let Some(name) = familiar_name(&self.layout) {
                return name.to_string();
            }
        }
        match catalog().iter().find(|entry| entry.source == *self) {
            Some(entry) => entry.name.clone(),
            None => i18n::t("config_ui.layout_custom").to_string(),
        }
    }

    /// Las letras que lo identifican en la barra de menús.
    pub fn badge(&self) -> String {
        match self.layout.as_str() {
            "latam" => "LA".into(),
            layout => layout.chars().take(2).collect::<String>().to_uppercase(),
        }
    }
}

/// Nombre corto de las más usadas; el catálogo las llama «Español (latinoamericano)».
fn familiar_name(layout: &str) -> Option<&'static str> {
    Some(i18n::t(match layout {
        "latam" => "config_ui.layout_latam",
        "es" => "config_ui.layout_es",
        "us" => "config_ui.layout_us",
        "fr" => "config_ui.layout_fr",
        "de" => "config_ui.layout_de",
        "br" => "config_ui.layout_br",
        "it" => "config_ui.layout_it",
        _ => return None,
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutEntry {
    pub source: InputSource,
    pub name: String,
    /// Códigos ISO 639-3.
    pub languages: Vec<String>,
}

/// Todas las distribuciones, en el orden del sistema.
pub fn catalog() -> &'static [LayoutEntry] {
    static ES: OnceLock<Vec<LayoutEntry>> = OnceLock::new();
    static EN: OnceLock<Vec<LayoutEntry>> = OnceLock::new();
    let language = i18n::current_language();
    let slot = match language {
        Language::Es => &ES,
        Language::En => &EN,
    };
    slot.get_or_init(|| {
        let names = Translations::system("xkeyboard-config", language);
        std::fs::read_to_string(REGISTRY)
            .map(|xml| parse_registry(&xml, &names))
            .unwrap_or_default()
    })
}

fn parse_registry(xml: &str, names: &Translations) -> Vec<LayoutEntry> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let Ok(document) = roxmltree::Document::parse_with_options(xml, options) else {
        return Vec::new();
    };
    let child = |node: roxmltree::Node<'_, '_>, name: &str| node.children().find(|n| n.has_tag_name(name)).map(|n| n.id());
    let entry = |item: roxmltree::Node<'_, '_>| {
        let text = |name| {
            child(item, name)
                .and_then(|id| document.get_node(id))
                .and_then(|n| n.text())
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let languages: Vec<String> = item
            .descendants()
            .filter(|n| n.has_tag_name("iso639Id"))
            .filter_map(|n| n.text().map(|code| code.trim().to_string()))
            .collect();
        (text("name"), names.get(&text("description")), languages)
    };
    let mut out = Vec::new();
    for layout in document.descendants().filter(|n| n.has_tag_name("layout")) {
        let Some(item) = child(layout, "configItem").and_then(|id| document.get_node(id)) else { continue };
        let (layout_id, name, languages) = entry(item);
        out.push(LayoutEntry { source: InputSource::new(&layout_id, ""), name, languages: languages.clone() });
        for variant in layout.descendants().filter(|n| n.has_tag_name("variant")) {
            let Some(item) = child(variant, "configItem").and_then(|id| document.get_node(id)) else { continue };
            let (variant_id, name, own) = entry(item);
            out.push(LayoutEntry {
                source: InputSource::new(&layout_id, &variant_id),
                name,
                languages: if own.is_empty() { languages.clone() } else { own },
            });
        }
    }
    out
}

/// Idiomas que tienen alguna distribución: su código y su nombre, por orden alfabético.
pub fn languages() -> Vec<(String, String)> {
    #[derive(Deserialize)]
    struct Entry {
        alpha_3: String,
        name: String,
    }
    #[derive(Deserialize)]
    struct Registry {
        #[serde(rename = "639-3")]
        entries: Vec<Entry>,
    }
    let english: HashMap<String, String> = std::fs::read_to_string(LANGUAGES)
        .ok()
        .and_then(|text| serde_json::from_str::<Registry>(&text).ok())
        .map(|registry| registry.entries.into_iter().map(|e| (e.alpha_3, e.name)).collect())
        .unwrap_or_default();
    let names = Translations::system("iso_639-3", i18n::current_language());
    let mut codes: Vec<String> = catalog().iter().flat_map(|e| e.languages.iter().cloned()).collect();
    codes.sort();
    codes.dedup();
    let mut out: Vec<(String, String)> = codes
        .into_iter()
        .map(|code| {
            let name = english.get(&code).map(|name| names.get(name)).unwrap_or_else(|| code.clone());
            (code, capitalized(&name))
        })
        .collect();
    out.sort_by_key(|(_, name)| sort_key(name));
    out
}

fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// Para ordenar y buscar sin que cuenten las mayúsculas ni los acentos.
pub fn sort_key(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            other => other,
        })
        .collect()
}

/// Un catálogo de gettext ya instalado, leído sin depender del locale del proceso.
#[derive(Debug, Default)]
struct Translations(HashMap<String, String>);

impl Translations {
    fn system(domain: &str, language: Language) -> Self {
        if language == Language::En {
            return Self::default();
        }
        let path = Path::new("/usr/share/locale")
            .join(language.code())
            .join("LC_MESSAGES")
            .join(format!("{domain}.mo"));
        std::fs::read(path).ok().and_then(|data| Self::parse(&data)).unwrap_or_default()
    }

    fn parse(data: &[u8]) -> Option<Self> {
        let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
        if word(0)? != 0x9504_12de {
            return None;
        }
        let (count, originals, translated) = (word(8)?, word(12)?, word(16)?);
        let text = |table: usize, i: usize| {
            let (len, at) = (word(table + i * 8)?, word(table + i * 8 + 4)?);
            std::str::from_utf8(data.get(at..at.checked_add(len)?)?).ok()
        };
        Some(Self(
            (0..count)
                .filter_map(|i| Some((text(originals, i)?.to_string(), text(translated, i)?.to_string())))
                .filter(|(original, translation)| !original.is_empty() && !translation.is_empty())
                .collect(),
        ))
    }

    fn get(&self, text: &str) -> String {
        self.0.get(text).cloned().unwrap_or_else(|| text.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?>
<!DOCTYPE xkbConfigRegistry SYSTEM "xkb.dtd">
<xkbConfigRegistry version="1.1"><layoutList>
 <layout>
  <configItem><name>es</name><description>Spanish</description>
   <languageList><iso639Id>spa</iso639Id></languageList></configItem>
  <variantList>
   <variant><configItem><name>dvorak</name><description>Spanish (Dvorak)</description></configItem></variant>
   <variant><configItem><name>cat</name><description>Catalan</description>
    <languageList><iso639Id>cat</iso639Id></languageList></configItem></variant>
  </variantList>
 </layout>
</layoutList></xkbConfigRegistry>"#;

    #[test]
    fn variants_inherit_the_languages_of_their_layout() {
        let names = Translations(HashMap::from([("Catalan".to_string(), "Catalán".to_string())]));
        let entries = parse_registry(XML, &names);
        let of = |variant: &str| {
            let entry = entries.iter().find(|e| e.source == InputSource::new("es", variant)).unwrap();
            (entry.name.as_str(), entry.languages.join(","))
        };
        assert_eq!(entries.len(), 3);
        assert_eq!(of(""), ("Spanish", "spa".to_string()));
        assert_eq!(of("dvorak"), ("Spanish (Dvorak)", "spa".to_string()));
        assert_eq!(of("cat"), ("Catalán", "cat".to_string()));
    }

    #[test]
    fn compiled_translations_are_read() {
        // Una sola entrada, con las tablas justo detrás de la cabecera.
        let mut mo = Vec::new();
        for word in [0x9504_12deu32, 0, 1, 28, 36, 0, 0, 5, 44, 4, 50] {
            mo.extend(word.to_le_bytes());
        }
        mo.extend(b"Hello\0Hola\0");
        let names = Translations::parse(&mo).unwrap();
        assert_eq!(names.get("Hello"), "Hola");
        assert_eq!(names.get("Bye"), "Bye");
        assert!(Translations::parse(b"nada").is_none());
        assert!(Translations::parse(&mo[..40]).is_none_or(|t| t.0.is_empty()));
    }

    #[test]
    fn badges_and_order() {
        assert_eq!(InputSource::new("latam", "").badge(), "LA");
        assert_eq!(InputSource::new("us", "intl").badge(), "US");
        assert!(sort_key("Árabe") < sort_key("Bosnio"));
        assert_eq!(capitalized("español"), "Español");
    }
}
