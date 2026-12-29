//! Los resúmenes: lo esencial de un mensaje largo, o de los avisos de un grupo.
//!
//! No escribe nada: elige frases de los propios avisos, aquí mismo y sin mandar el texto a ningún sitio. De un
//! mensaje se queda con la frase que más dice (una pregunta, una hora, una cifra, las palabras que se repiten).

use crate::history::{split_subtitle, NotificationRecord};
use malus_de_common::i18n::tf;
use std::collections::HashMap;

/// Un mensaje más corto que esto ya se lee de un vistazo.
const LONG: usize = 130;
const ONE: usize = 110;
/// Lo que ocupa cada aviso en el resumen de un grupo, y cuántos se cuentan.
const EACH: usize = 60;
const SHOWN: usize = 3;
/// Va delante de lo resumido, para que se sepa que no es el texto tal cual.
const MARK: &str = "↳ ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gist {
    pub title: String,
    pub text: String,
}

/// El resumen de lo que enseña una tarjeta: el mensaje, o el grupo que representa (primero el último en llegar).
/// `None` si no hay nada que acortar.
pub fn of(records: &[&NotificationRecord]) -> Option<Gist> {
    match records {
        [] => None,
        [one] => {
            let (_, body) = split_subtitle(&one.body);
            (one.is_message && body.chars().count() > LONG)
                .then(|| Gist { title: one.summary.clone(), text: format!("{MARK}{}", key_sentence(&body, ONE)) })
        }
        many => {
            let same_title = many.iter().all(|r| r.summary.trim() == many[0].summary.trim());
            let mut told: Vec<String> = Vec::new();
            let mut left = 0;
            for rec in many {
                let (_, body) = split_subtitle(&rec.body);
                let said = key_sentence(&body, EACH);
                let title = one_line(&rec.summary);
                let line = match (same_title || title.is_empty(), said.is_empty()) {
                    (true, _) => said,
                    (false, true) => shorten(&title, EACH),
                    (false, false) => format!("{}: {said}", shorten(&title, EACH / 2)),
                };
                if line.is_empty() || told.contains(&line) {
                    continue;
                }
                if told.len() < SHOWN {
                    told.push(line);
                } else {
                    left += 1;
                }
            }
            if told.is_empty() {
                return None;
            }
            // Una frase que ya acaba en «?» o «.» no lleva también «;».
            let mut text = told.iter().map(|line| line.trim_end_matches(['.', ';', ','])).collect::<Vec<_>>().join("; ");
            if left > 0 {
                text = tf("notifications.gist_more", &[("text", &text), ("count", &left.to_string())]);
            }
            let title = if same_title { one_line(&many[0].summary) } else { many[0].shown_name().to_string() };
            Some(Gist { title, text: format!("{MARK}{text}") })
        }
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Hasta `max` letras, sin partir una palabra.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    let end = cut.rfind(' ').filter(|at| *at > cut.len() / 2).unwrap_or(cut.len());
    format!("{}…", cut[..end].trim_end_matches([' ', ',', ';', ':', '.']))
}

/// Las frases de un texto. Un punto dentro de «3.5» o «sitio.com» no termina ninguna.
fn sentences(text: &str) -> Vec<String> {
    let mut found = vec![String::new()];
    for line in text.lines() {
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            found.last_mut().expect("nunca vacía").push(c);
            let next = chars.peek();
            if matches!(c, '.' | '!' | '?' | '…') && next.is_none_or(|n| n.is_whitespace()) {
                found.push(String::new());
            }
        }
        found.push(String::new());
    }
    found.iter().map(|s| one_line(s)).filter(|s| s.chars().any(char::is_alphanumeric)).collect()
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3).map(str::to_lowercase)
}

/// La frase que más dice de `text`, en `max` letras como mucho.
fn key_sentence(text: &str, max: usize) -> String {
    let all = sentences(text);
    if all.len() < 2 {
        return shorten(&one_line(text), max);
    }
    let mut seen: HashMap<String, f64> = HashMap::new();
    for word in words(text) {
        *seen.entry(word).or_default() += 1.0;
    }
    let score = |i: usize, s: &str| {
        let list: Vec<String> = words(s).collect();
        // Lo que se repite en el mensaje es de lo que trata; las frases largas no ganan solo por serlo.
        let topic = list.iter().map(|w| seen[w] - 1.0).sum::<f64>() / (list.len().max(1) as f64);
        let has = |yes: bool, points: f64| if yes { points } else { 0.0 };
        topic
            + has(s.ends_with('?'), 1.5)
            + has(s.chars().any(|c| c.is_ascii_digit()), 1.2)
            + has(list.iter().any(|w| matches!(w.as_str(), "urgente" | "urgent" | "importante" | "important" | "necesito" | "need" | "puedes" | "could" | "recuerda" | "remember")), 1.0)
            + has(i == 0, 0.4)
            // «Hola, Ana.», «Un abrazo.»: saludos y despedidas.
            - has(list.len() < 3, 2.0)
    };
    let mut best = (f64::MIN, 0);
    for (i, sentence) in all.iter().enumerate() {
        let points = score(i, sentence);
        if points > best.0 {
            best = (points, i);
        }
    }
    shorten(&all[best.1], max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: u32, from: &str, body: &str) -> NotificationRecord {
        NotificationRecord { body: body.into(), is_message: true, ..NotificationRecord::sample(id, "Chat", from) }
    }

    #[test]
    fn a_long_message_keeps_the_sentence_that_matters() {
        let long = "Hola, Ana. Espero que hayas tenido una buena semana y que todo vaya bien por allí con la mudanza. \
                    ¿Podemos mover la reunión del jueves a las 16:30? Un abrazo grande.";
        let rec = message(1, "Luis", long);
        let gist = of(&[&rec]).unwrap();
        assert_eq!(gist, Gist { title: "Luis".into(), text: "↳ ¿Podemos mover la reunión del jueves a las 16:30?".into() });
        // Lo corto se lee entero, y lo que no es un mensaje se deja como está.
        assert_eq!(of(&[&message(2, "Luis", "¿Vienes a cenar?")]), None);
        assert_eq!(of(&[&NotificationRecord { is_message: false, ..rec }]), None);
    }

    #[test]
    fn a_group_says_who_said_what() {
        let _ = malus_de_common::i18n::init();
        let list = [
            message(4, "Ana", "¿Vienes a cenar?"),
            message(3, "Luis", "Ya salí."),
            message(2, "Eva", "Trae pan"),
            message(1, "Mar", "Yo llego tarde"),
        ];
        let refs: Vec<_> = list.iter().collect();
        let gist = of(&refs[..3]).unwrap();
        assert_eq!(gist, Gist { title: "Chat".into(), text: "↳ Ana: ¿Vienes a cenar?; Luis: Ya salí; Eva: Trae pan".into() });
        assert!(of(&refs).unwrap().text.contains('1'), "dice cuántos quedan");
        // En una conversación no hace falta repetir el nombre, ni lo que se manda dos veces.
        let same = [message(3, "Ana", "Trae pan"), message(2, "Ana", "Trae pan"), message(1, "Ana", "¿Vienes?")];
        let gist = of(&same.iter().collect::<Vec<_>>()).unwrap();
        assert_eq!(gist, Gist { title: "Ana".into(), text: "↳ Trae pan; ¿Vienes?".into() });
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn sentences_do_not_break_inside_numbers_and_words_stay_whole() {
        assert_eq!(sentences("Cuesta 3.50 en sitio.com. ¿Lo quieres?\nBien"), ["Cuesta 3.50 en sitio.com.", "¿Lo quieres?", "Bien"]);
        assert_eq!(shorten("una frase bastante larga", 14), "una frase…");
        assert_eq!(shorten("ñandú", 5), "ñandú");
        assert_eq!(shorten("ñandúñandú", 5), "ñand…");
    }
}
