//! Texto para buscar y ordenar, y tamaños legibles.

/// En minúsculas y sin tildes, para que «grafico» encuentre «Gráfico».
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Junta los espacios y saltos de línea de un texto de XML.
pub fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `1.234.567` bytes como «1,2 MB». `comma`: separador decimal del idioma.
pub fn bytes(n: u64, comma: bool) -> String {
    let (value, unit) = match n {
        0..=999 => return format!("{n} B"),
        1_000..=999_999 => (n as f64 / 1e3, "kB"),
        1_000_000..=999_999_999 => (n as f64 / 1e6, "MB"),
        _ => (n as f64 / 1e9, "GB"),
    };
    let text = if value >= 100.0 { format!("{value:.0}") } else { format!("{value:.1}") };
    format!("{} {unit}", if comma { text.replace('.', ",") } else { text })
}

/// Cuánto hace de un instante, en la unidad mayor que quepa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ago {
    Now,
    Hours(i64),
    Days(i64),
    Months(i64),
    Years(i64),
}

/// `then` sin hora (medianoche UTC, como fechan casi todas las versiones) se cuenta por días.
pub fn ago(now: i64, then: i64) -> Ago {
    const DAY: i64 = 86_400;
    let days = if then % DAY == 0 { now / DAY - then / DAY } else { (now - then) / DAY };
    match days {
        i64::MIN..=0 if then % DAY == 0 => Ago::Days(0),
        i64::MIN..=0 => match (now - then) / 3600 {
            i64::MIN..=0 => Ago::Now,
            h => Ago::Hours(h),
        },
        1..=29 => Ago::Days(days),
        30..=364 => Ago::Months((days / 30).min(11)),
        _ => Ago::Years(days / 365),
    }
}

/// Lee los tamaños que escribe Flatpak: `127.1 kB`, con espacio normal o de no separación.
pub fn parse_bytes(text: &str) -> Option<u64> {
    let text = text.trim().trim_start_matches('<').trim();
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')?;
    let value: f64 = text[..split].replace(',', ".").parse().ok()?;
    let factor = match text[split..].trim() {
        "bytes" | "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        _ => return None,
    };
    Some((value * factor) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_ago_uses_the_largest_unit() {
        let now = 1_798_100_000; // 2026-12-24, por la mañana
        let midnight = now - now % 86_400;
        assert_eq!(ago(now, now - 60), Ago::Now);
        assert_eq!(ago(now, now - 20 * 3600 - 5), Ago::Hours(20));
        assert_eq!(ago(now, now + 500), Ago::Now);
        // Solo con el día no se inventan horas.
        assert_eq!(ago(now, midnight), Ago::Days(0));
        assert_eq!(ago(now, midnight - 86_400), Ago::Days(1));
        assert_eq!(ago(now, now - 45 * 86_400 - 1), Ago::Months(1));
        assert_eq!(ago(now, now - 364 * 86_400 - 1), Ago::Months(11));
        assert_eq!(ago(now, now - 800 * 86_400 - 1), Ago::Years(2));
    }

    #[test]
    fn folding_ignores_case_and_accents() {
        assert_eq!(fold("Diseño GRÁFICO"), "diseno grafico");
        assert_eq!(fold("Cafe\u{301}"), "cafe");
    }

    #[test]
    fn sizes_go_both_ways() {
        assert_eq!(bytes(1_234_567, true), "1,2 MB");
        assert_eq!(bytes(363_624_962, false), "364 MB");
        assert_eq!(parse_bytes("< 127.1\u{a0}kB"), Some(127_100));
        assert_eq!(parse_bytes("2.0 MB"), Some(2_000_000));
        assert_eq!(parse_bytes("0 bytes"), Some(0));
        assert_eq!(parse_bytes("nada"), None);
    }
}
