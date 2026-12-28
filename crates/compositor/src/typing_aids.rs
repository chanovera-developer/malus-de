//! Ayudas al escribir de Ajustes > Teclado: sustituciones de texto, mayúsculas iniciales, punto con
//! doble espacio y comillas y guiones tipográficos. Solo decide; escribir es cosa de `text_input`.

use crate::text_input::Field;
use malus_de_common::config::{KeyboardPrefsConfig, QuoteStyle};
use smithay::reexports::wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::{
    ContentHint, ContentPurpose,
};

/// Cambio en el texto justo antes de que llegue una tecla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// Bytes que se borran antes del cursor.
    pub delete_before: usize,
    pub insert: String,
    /// `insert` incluye ya la tecla, que no debe llegar a la app.
    pub replaces_key: bool,
}

impl Edit {
    fn instead_of_key(delete_before: usize, insert: impl Into<String>) -> Option<Self> {
        Some(Self { delete_before, insert: insert.into(), replaces_key: true })
    }
}

/// Qué cambiar cuando se teclea `key` en `field`.
pub fn edit_for_key(prefs: &KeyboardPrefsConfig, field: &Field, key: char) -> Option<Edit> {
    let private = ContentHint::HiddenText | ContentHint::SensitiveData;
    let prose = matches!(field.purpose, ContentPurpose::Normal | ContentPurpose::Alpha | ContentPurpose::Name);
    if !prose || field.hint.intersects(private) {
        return None;
    }
    let before = field.before_cursor()?;
    replacement(prefs, before, key)
        .or_else(|| (prefs.period_with_double_space && key == ' ').then(|| period(before)).flatten())
        .or_else(|| prefs.smart_quotes_and_dashes.then(|| punctuation(prefs, before, key)).flatten())
        .or_else(|| (prefs.auto_capitalize && key.is_lowercase()).then(|| capital(field, before, key)).flatten())
}

/// La abreviatura se cambia al terminar la palabra: con un espacio, un signo o Intro.
fn replacement(prefs: &KeyboardPrefsConfig, before: &str, key: char) -> Option<Edit> {
    if key.is_alphanumeric() || (key.is_control() && !matches!(key, '\r' | '\n' | '\t')) {
        return None;
    }
    prefs
        .text_replacements
        .iter()
        .filter(|entry| !entry.trigger.is_empty() && before.ends_with(&entry.trigger))
        // «homw» no es «omw».
        .filter(|entry| {
            let starts_word = entry.trigger.starts_with(char::is_alphanumeric);
            let previous = before[..before.len() - entry.trigger.len()].chars().next_back();
            !(starts_word && previous.is_some_and(char::is_alphanumeric))
        })
        .max_by_key(|entry| entry.trigger.len())
        .map(|entry| Edit {
            delete_before: entry.trigger.len(),
            insert: entry.replacement.clone(),
            replaces_key: false,
        })
}

fn period(before: &str) -> Option<Edit> {
    let word = before.strip_suffix(' ')?;
    let last = word.chars().next_back()?;
    (last.is_alphanumeric() || matches!(last, ')' | ']' | '"' | '”' | '’' | '»'))
        .then(|| Edit::instead_of_key(1, ". "))
        .flatten()
}

fn punctuation(prefs: &KeyboardPrefsConfig, before: &str, key: char) -> Option<Edit> {
    let last = before.chars().next_back();
    match key {
        '-' if last == Some('-') && !before.ends_with("--") => Edit::instead_of_key(1, "—"),
        '"' | '\'' => {
            let double = key == '"';
            let style = if double { prefs.double_quotes } else { prefs.single_quotes };
            if style == QuoteStyle::Straight {
                return None;
            }
            let (open, close) = style.marks(double);
            let opens = last.is_none_or(|c| c.is_whitespace() || "([{¿¡—-/“‘«‹„‚".contains(c));
            let line = before.rsplit('\n').next().unwrap_or(before);
            let mark = if opens {
                open
            } else if !double && !line.contains(open) {
                // Sin comilla que cerrar es un apóstrofo.
                '’'
            } else {
                close
            };
            Edit::instead_of_key(0, mark)
        }
        _ => None,
    }
}

fn capital(field: &Field, before: &str, key: char) -> Option<Edit> {
    let sentence = before.trim_end_matches(|c: char| "¿¡([{\"'“‘«".contains(c));
    let written = sentence.trim_end();
    let starts = if written.is_empty() {
        // Un buscador también empieza vacío: solo si el campo pide mayúsculas o es de varias líneas.
        sentence.contains('\n') || field.hint.intersects(ContentHint::AutoCapitalization | ContentHint::Multiline)
    } else {
        let gap = &sentence[written.len()..];
        gap.contains('\n') || (!gap.is_empty() && written.ends_with(['.', '!', '?', '…']))
    };
    starts.then(|| Edit::instead_of_key(0, key.to_uppercase().collect::<String>())).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::config::TextReplacementEntry;

    fn field(before: &str) -> Field {
        Field { text: Some(before.into()), cursor: before.len(), anchor: before.len(), ..Field::default() }
    }

    fn all_on() -> KeyboardPrefsConfig {
        KeyboardPrefsConfig {
            auto_capitalize: true,
            period_with_double_space: true,
            smart_quotes_and_dashes: true,
            ..Default::default()
        }
    }

    /// El texto que queda al teclear `key` detrás de `before`.
    fn typed(prefs: &KeyboardPrefsConfig, before: &str, key: char) -> String {
        match edit_for_key(prefs, &field(before), key) {
            Some(edit) => {
                let mut text = before[..before.len() - edit.delete_before].to_string();
                text.push_str(&edit.insert);
                if !edit.replaces_key {
                    text.push(key);
                }
                text
            }
            None => format!("{before}{key}"),
        }
    }

    #[test]
    fn abbreviations_expand_at_the_end_of_the_word() {
        let mut prefs = KeyboardPrefsConfig::default();
        prefs.text_replacements.push(TextReplacementEntry { trigger: "(c)".into(), replacement: "©".into() });
        assert_eq!(typed(&prefs, "omw", ' '), "¡Ya voy en camino! ");
        assert_eq!(typed(&prefs, "ok, omw", '.'), "ok, ¡Ya voy en camino!.");
        assert_eq!(typed(&prefs, "omw", 's'), "omws");
        assert_eq!(typed(&prefs, "homw", ' '), "homw ");
        assert_eq!(typed(&prefs, "Malus(c)", ' '), "Malus© ");
        assert_eq!(typed(&prefs, "omw", '\u{8}'), "omw\u{8}", "borrar no la termina");
    }

    #[test]
    fn nothing_happens_by_default() {
        let prefs = KeyboardPrefsConfig::default();
        for (before, key) in [("Hola. ", 'q'), ("Hola ", ' '), ("", '"'), ("-", '-')] {
            assert_eq!(edit_for_key(&prefs, &field(before), key), None);
        }
    }

    #[test]
    fn private_fields_and_terminals_are_left_alone() {
        let prefs = all_on();
        for purpose in [ContentPurpose::Password, ContentPurpose::Terminal, ContentPurpose::Url, ContentPurpose::Pin] {
            let field = Field { purpose, ..field("omw") };
            assert_eq!(edit_for_key(&prefs, &field, ' '), None);
        }
        let secret = Field { hint: ContentHint::SensitiveData, ..field("omw") };
        assert_eq!(edit_for_key(&prefs, &secret, ' '), None);
        let selected = Field { anchor: 0, ..field("omw") };
        assert_eq!(edit_for_key(&prefs, &selected, ' '), None);
    }

    #[test]
    fn two_spaces_make_a_period() {
        let prefs = all_on();
        assert_eq!(typed(&prefs, "Hola ", ' '), "Hola. ");
        assert_eq!(typed(&prefs, "Hola. ", ' '), "Hola.  ");
        assert_eq!(typed(&prefs, "Hola  ", ' '), "Hola   ");
        assert_eq!(typed(&prefs, " ", ' '), "  ");
    }

    #[test]
    fn quotes_open_and_close() {
        let mut prefs = all_on();
        assert_eq!(typed(&prefs, "Dijo ", '"'), "Dijo “");
        assert_eq!(typed(&prefs, "Dijo “ya", '"'), "Dijo “ya”");
        assert_eq!(typed(&prefs, "don", '\''), "don’");
        assert_eq!(typed(&prefs, "a -", '-'), "a —");
        assert_eq!(typed(&prefs, "--", '-'), "---");
        prefs.double_quotes = QuoteStyle::Angle;
        prefs.single_quotes = QuoteStyle::Angle;
        assert_eq!(typed(&prefs, "(", '"'), "(«");
        assert_eq!(typed(&prefs, "‹ya", '\''), "‹ya›");
        assert_eq!(typed(&prefs, "l", '\''), "l’");
        prefs.double_quotes = QuoteStyle::Straight;
        assert_eq!(typed(&prefs, "", '"'), "\"");
    }

    #[test]
    fn sentences_start_with_a_capital() {
        let prefs = all_on();
        assert_eq!(typed(&prefs, "Hola. ", 'q'), "Hola. Q");
        assert_eq!(typed(&prefs, "Hola. ¿", 'q'), "Hola. ¿Q");
        assert_eq!(typed(&prefs, "Hola\n", 'ñ'), "Hola\nÑ");
        assert_eq!(typed(&prefs, "malus.", 'd'), "malus.d");
        assert_eq!(typed(&prefs, "Hola ", 'q'), "Hola q");
        assert_eq!(typed(&prefs, "", 'q'), "q", "puede ser un buscador");
        let page = Field { hint: ContentHint::Multiline, ..field("") };
        assert_eq!(edit_for_key(&prefs, &page, 'q').unwrap().insert, "Q");
    }
}
