//! Contraseñas seguras al estilo de Apple: tres grupos de seis caracteres separados por
//! guiones (`hocpug-9tazzy-Wefzib`), con una mayúscula y una cifra. ~71 bits de entropía,
//! fáciles de escribir en un teclado de teléfono.

use crate::random_index;

const CONSONANTS: &[u8] = b"bcdfghjkmnpqrstvwxz";
const VOWELS: &[u8] = b"aeiouy";
const DIGITS: &[u8] = b"0123456789";
const SYMBOLS: &[u8] = b"!#$%&*+-=?@^_";

/// Estilo de la contraseña propuesta (menú «Opciones de contraseña» del editor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    /// `xxxxxx-xxxxxx-xxxxxx`.
    #[default]
    Strong,
    /// Igual, sin caracteres especiales (para sitios que no admiten guiones).
    NoSpecialCharacters,
    /// 20 caracteres aleatorios con símbolos.
    Random,
}

/// Genera una contraseña nueva del estilo pedido.
pub fn generate(style: Style) -> String {
    match style {
        Style::Strong => apple_style("-"),
        Style::NoSpecialCharacters => apple_style(""),
        Style::Random => random_chars(20),
    }
}

fn apple_style(separator: &str) -> String {
    // Sílabas consonante-vocal-consonante: se leen y se escriben mejor.
    let mut chars: Vec<u8> = Vec::with_capacity(18);
    for i in 0..18 {
        let set = if i % 3 == 1 { VOWELS } else { CONSONANTS };
        chars.push(set[random_index(set.len())]);
    }
    // Una cifra al principio o al final de un grupo y una mayúscula en otra posición.
    let edges = [0usize, 5, 6, 11, 12, 17];
    let digit_at = edges[random_index(edges.len())];
    chars[digit_at] = DIGITS[random_index(DIGITS.len())];
    let upper_at = loop {
        let p = random_index(18);
        if p != digit_at {
            break p;
        }
    };
    chars[upper_at] = chars[upper_at].to_ascii_uppercase();
    let text = String::from_utf8(chars).expect("ASCII");
    [&text[0..6], &text[6..12], &text[12..18]].join(separator)
}

fn random_chars(len: usize) -> String {
    let lower = b"abcdefghijkmnopqrstuvwxyz";
    let upper = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    let sets: [&[u8]; 4] = [lower, upper, DIGITS, SYMBOLS];
    let all: Vec<u8> = sets.concat();
    loop {
        let s: Vec<u8> = (0..len).map(|_| all[random_index(all.len())]).collect();
        if sets.iter().all(|set| s.iter().any(|c| set.contains(c))) {
            return String::from_utf8(s).expect("ASCII");
        }
        // Rara vez falta una clase: se prueba otra vez.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strong_has_apple_shape() {
        for _ in 0..200 {
            let p = generate(Style::Strong);
            assert_eq!(p.len(), 20, "{p}");
            let groups: Vec<&str> = p.split('-').collect();
            assert_eq!(groups.len(), 3, "{p}");
            assert!(groups.iter().all(|g| g.len() == 6));
            assert_eq!(p.chars().filter(|c| c.is_ascii_uppercase()).count(), 1, "{p}");
            assert_eq!(p.chars().filter(|c| c.is_ascii_digit()).count(), 1, "{p}");
            assert!(!crate::strength::is_weak(&p), "{p}");
        }
    }

    #[test]
    fn other_styles() {
        let p = generate(Style::NoSpecialCharacters);
        assert_eq!(p.len(), 18);
        assert!(p.chars().all(|c| c.is_ascii_alphanumeric()));
        let r = generate(Style::Random);
        assert_eq!(r.len(), 20);
        assert!(r.chars().any(|c| SYMBOLS.contains(&(c as u8))));
        assert_ne!(generate(Style::Strong), generate(Style::Strong));
    }
}
