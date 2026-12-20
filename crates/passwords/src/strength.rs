//! Fortaleza de contraseñas: una estimación sencilla de entropía con penalizaciones por
//! contraseñas comunes, secuencias y repeticiones. Sin red ni diccionarios grandes.

/// Contraseñas más filtradas (las que bastan para marcar «Débil» sin dudar).
const COMMON: &[&str] = &[
    "123456", "123456789", "12345678", "12345", "1234567", "1234567890", "111111", "000000",
    "123123", "654321", "666666", "121212", "112233", "password", "password1", "qwerty",
    "qwerty123", "qwertyuiop", "abc123", "iloveyou", "admin", "welcome", "monkey", "dragon",
    "letmein", "football", "baseball", "sunshine", "princess", "master", "shadow", "superman",
    "michael", "charlie", "trustno1", "passw0rd", "contraseña", "contrasena", "hola123",
    "tequiero", "teamo", "1q2w3e4r", "zaq12wsx", "asdfgh", "asdfghjkl", "azerty", "secret",
];

/// Nivel que muestra la app junto a la contraseña.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Weak,
    Fair,
    Strong,
}

/// Bits aproximados de entropía.
pub fn entropy_bits(password: &str) -> f64 {
    let chars: Vec<char> = password.chars().collect();
    if chars.is_empty() {
        return 0.0;
    }
    let lower = password.to_lowercase();
    if COMMON.contains(&lower.as_str()) {
        return 0.0;
    }
    let mut pool = 0u32;
    if chars.iter().any(|c| c.is_ascii_lowercase()) {
        pool += 26;
    }
    if chars.iter().any(|c| c.is_ascii_uppercase()) {
        pool += 26;
    }
    if chars.iter().any(|c| c.is_ascii_digit()) {
        pool += 10;
    }
    if chars.iter().any(|c| c.is_ascii_punctuation() || *c == ' ') {
        pool += 33;
    }
    if chars.iter().any(|c| !c.is_ascii()) {
        pool += 40;
    }
    // Cuenta los caracteres «efectivos»: los repetidos o en secuencia apenas suman.
    let mut effective = 1.0;
    for w in chars.windows(2) {
        let (a, b) = (w[0] as i64, w[1] as i64);
        effective += if a == b || (b - a).abs() == 1 { 0.25 } else { 1.0 };
    }
    let mut bits = effective * (pool.max(1) as f64).log2();
    // Una palabra común dentro (p. ej. «Password2024!») resta mucho.
    if COMMON.iter().any(|w| w.len() >= 5 && lower.contains(w)) {
        bits *= 0.5;
    }
    bits
}

pub fn strength(password: &str) -> Strength {
    let bits = entropy_bits(password);
    if bits < 45.0 {
        Strength::Weak
    } else if bits < 65.0 {
        Strength::Fair
    } else {
        Strength::Strong
    }
}

/// ¿Se avisa en Seguridad como «Débil»?
pub fn is_weak(password: &str) -> bool {
    strength(password) == Strength::Weak
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_obvious_cases() {
        for weak in ["123456", "password", "Password", "aaaaaaaaaaaa", "abcdefgh", "qwerty123", "Password2024"] {
            assert!(is_weak(weak), "{weak}");
        }
        for ok in ["hocpug-9tazzy-Wefzib", "Tr0ub4dor&3xk!Lq", "correct horse battery staple"] {
            assert!(!is_weak(ok), "{ok}");
        }
        assert_eq!(strength("hocpug-9tazzy-Wefzib"), Strength::Strong);
        assert_eq!(entropy_bits(""), 0.0);
    }
}
