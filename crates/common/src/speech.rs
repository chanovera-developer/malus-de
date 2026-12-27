//! Voz del sistema, con `speech-dispatcher` (`spd-say`).

use std::process::{Command, Stdio};

use crate::i18n::{current_language, t, tf};

/// Una voz del sintetizador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    pub name: String,
    /// Código de idioma (`es`, `en-US`…).
    pub language: String,
}

/// Voces instaladas de los idiomas `languages` (`es`, `en`…), sin las variantes de cada una. Vacía si no
/// hay sintetizador. Tarda: no debe llamarse desde el hilo de la interfaz.
pub fn voices(languages: &[&str]) -> Vec<Voice> {
    let Ok(out) = Command::new("spd-say").arg("-L").stdin(Stdio::null()).stderr(Stdio::null()).output() else {
        return Vec::new();
    };
    parse_voices(&String::from_utf8_lossy(&out.stdout), languages)
}

fn parse_voices(list: &str, languages: &[&str]) -> Vec<Voice> {
    let mut voices: Vec<Voice> = Vec::new();
    // Tres columnas alineadas a la derecha: nombre (puede llevar espacios), idioma y variante.
    for line in list.lines().skip(1) {
        let mut words = line.split_whitespace().rev();
        let (Some(variant), Some(language)) = (words.next(), words.next()) else { continue };
        if !matches!(variant, "none" | "(null)") {
            continue;
        }
        let mut name: Vec<_> = words.collect();
        name.reverse();
        let name = name.join(" ");
        let primary = language.split(['-', '_']).next().unwrap_or(language);
        if !name.is_empty() && languages.contains(&primary) && !voices.iter().any(|v| v.name == name) {
            voices.push(Voice { name, language: language.to_string() });
        }
    }
    voices
}

/// Dice `text` en el idioma de Malus DE. Sin `voice` usa la voz del sistema; `rate` y `volume` van de −100
/// a 100.
pub fn say(text: &str, voice: &str, rate: i32, volume: i32) -> std::io::Result<()> {
    let mut cmd = Command::new("spd-say");
    cmd.args(["-l", current_language().code()]);
    cmd.args(["-r", &rate.clamp(-100, 100).to_string(), "-i", &volume.clamp(-100, 100).to_string()]);
    if !voice.is_empty() {
        cmd.args(["-y", voice]);
    }
    let mut child = cmd.arg("--").arg(text).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// La hora dicha: «Son las 3 y media», «It's 3:30».
pub fn spoken_time(hour: u32, minute: u32) -> String {
    let hour12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    if minute == 0 {
        return match hour12 {
            1 => t("clock.say_one_oclock").to_string(),
            h => tf("clock.say_oclock", &[("hour", &h.to_string())]),
        };
    }
    let past = match minute {
        15 => t("clock.say_quarter").to_string(),
        30 => t("clock.say_half").to_string(),
        m => tf("clock.say_minutes", &[("minute", &format!("{m:02}"))]),
    };
    match hour12 {
        1 => tf("clock.say_one_past", &[("past", &past)]),
        h => tf("clock.say_past", &[("hour", &h.to_string()), ("past", &past)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Language};

    #[test]
    fn only_the_plain_voices_of_the_wanted_languages_are_listed() {
        let list = "                     NAME                 LANGUAGE                  VARIANT\n\
                    \x20                Afrikaans                       af                     none\n\
                    \x20          Spanish (Spain)                       es                     none\n\
                    \x20     Spanish (Spain)+Adam                       es                     Adam\n\
                    \x20Spanish (Latin America)                   es-419                     none\n\
                    \x20        English_(America)                    en-US                     none\n";
        let names: Vec<_> = parse_voices(list, &["es", "en"]).into_iter().map(|v| v.name).collect();
        assert_eq!(names, ["Spanish (Spain)", "Spanish (Latin America)", "English_(America)"]);
        assert!(parse_voices("", &["es"]).is_empty());
    }

    #[test]
    fn the_time_is_said_as_people_say_it() {
        set_language(Language::Es);
        assert_eq!(spoken_time(13, 0), "Es la una en punto");
        assert_eq!(spoken_time(0, 0), "Son las 12 en punto");
        assert_eq!(spoken_time(15, 15), "Son las 3 y cuarto");
        assert_eq!(spoken_time(1, 30), "Es la una y media");
        assert_eq!(spoken_time(16, 45), "Son las 4 y 45");
    }
}
