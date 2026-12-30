//! `notes_core`: lo que es una nota, dónde se guarda y cómo se busca (ADR 0029). Sin GTK.

pub mod crypto;
pub mod doc;
pub mod ink;
pub mod library;
pub mod markdown;
pub mod store;
pub mod when;

/// Identificador nuevo: 128 bits al azar, en hexadecimal.
pub fn new_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).expect("el sistema da bytes al azar");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Texto para comparar: en minúsculas y sin tildes ni otras marcas.
pub fn fold(text: &str) -> String {
    glib::normalize(text, glib::NormalizeMode::All)
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Dónde está algo en un texto, sin contar mayúsculas ni acentos: principio y final, en letras.
pub fn find_all(text: &str, query: &str) -> Vec<(usize, usize)> {
    let wanted: Vec<char> = fold(query).chars().collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    // Una letra puede dar varias al plegarla, o ninguna: cada una recuerda de cuál viene.
    let mut folded: Vec<(char, usize)> = Vec::new();
    for (i, c) in text.chars().enumerate() {
        if c.is_ascii() {
            folded.push((c.to_ascii_lowercase(), i));
        } else {
            folded.extend(fold(c.encode_utf8(&mut [0; 4])).chars().map(|f| (f, i)));
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at + wanted.len() <= folded.len() {
        if folded[at..at + wanted.len()].iter().map(|(c, _)| c).eq(&wanted) {
            out.push((folded[at].1, folded[at + wanted.len() - 1].1 + 1));
            at += wanted.len();
        } else {
            at += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_without_case_or_accents() {
        assert_eq!(find_all("Camión, CAMION y camino", "camion"), [(0, 6), (8, 14)]);
        assert_eq!(find_all("ﬁn ñandú", "NANDU"), [(3, 8)]);
        assert_eq!(find_all("aaaa", "aa"), [(0, 2), (2, 4)]);
        assert!(find_all("nada", "").is_empty() && find_all("", "x").is_empty());
    }

    use super::*;

    #[test]
    fn fold_ignores_case_and_accents() {
        assert_eq!(fold("Camión ÑANDÚ"), "camion nandu");
        assert_eq!(fold("ﬁn"), "fin");
    }

    #[test]
    fn ids_are_file_names_and_do_not_repeat() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert!(a.len() == 32 && a.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}
