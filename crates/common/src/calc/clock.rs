//! Horas: pasar de una zona a otra, sumarles un rato y contar lo que hay entre dos.

use super::parse::{Parser, Token};
use super::units::TIME;
use super::{human_time, is_connector, plain, Answer, Context};
use std::sync::OnceLock;

const DAY: i64 = 86_400;

struct Zone {
    /// Identificador de `zoneinfo`, o segundos al este de Greenwich.
    kind: Kind,
    label: String,
}

enum Kind {
    Local,
    Place(String),
    Fixed(i32),
}

/// Siglas con su diferencia horaria, en minutos. Cada una dice ya si es de verano, así que no cambian.
const FIXED: &[(&str, i32)] = &[
    ("utc", 0), ("gmt", 0), ("z", 0), ("wet", 0), ("west", 60), ("bst", 60), ("cet", 60), ("cest", 120),
    ("eet", 120), ("eest", 180), ("msk", 180), ("ist", 330), ("hkt", 480), ("sgt", 480), ("jst", 540),
    ("kst", 540), ("aest", 600), ("aedt", 660), ("nzst", 720), ("nzdt", 780), ("est", -300), ("edt", -240),
    ("cst", -360), ("cdt", -300), ("mst", -420), ("mdt", -360), ("pst", -480), ("pdt", -420),
    ("akst", -540), ("hst", -600), ("ast", -240), ("brt", -180), ("art", -180), ("clt", -240),
    ("cot", -300), ("pet", -300),
];

/// Nombres que no son los de `zoneinfo`.
const PLACES: &[(&str, &str)] = &[
    ("et", "America/New_York"), ("ct", "America/Chicago"), ("mt", "America/Denver"), ("pt", "America/Los_Angeles"),
    ("nueva york", "America/New_York"), ("nyc", "America/New_York"), ("washington", "America/New_York"),
    ("miami", "America/New_York"), ("boston", "America/New_York"), ("houston", "America/Chicago"),
    ("dallas", "America/Chicago"), ("san francisco", "America/Los_Angeles"), ("seattle", "America/Los_Angeles"),
    ("las vegas", "America/Los_Angeles"), ("cdmx", "America/Mexico_City"),
    ("ciudad de mexico", "America/Mexico_City"), ("mexico", "America/Mexico_City"),
    ("guadalajara", "America/Mexico_City"), ("la habana", "America/Havana"), ("quito", "America/Guayaquil"),
    ("brasilia", "America/Sao_Paulo"), ("rio de janeiro", "America/Sao_Paulo"),
    ("londres", "Europe/London"), ("barcelona", "Europe/Madrid"), ("espana", "Europe/Madrid"),
    ("spain", "Europe/Madrid"), ("francia", "Europe/Paris"), ("france", "Europe/Paris"),
    ("alemania", "Europe/Berlin"), ("germany", "Europe/Berlin"), ("munich", "Europe/Berlin"),
    ("italia", "Europe/Rome"), ("italy", "Europe/Rome"), ("roma", "Europe/Rome"), ("milan", "Europe/Rome"),
    ("lisboa", "Europe/Lisbon"), ("ginebra", "Europe/Zurich"), ("atenas", "Europe/Athens"),
    ("moscu", "Europe/Moscow"), ("estambul", "Europe/Istanbul"), ("el cairo", "Africa/Cairo"),
    ("tokio", "Asia/Tokyo"), ("japon", "Asia/Tokyo"), ("japan", "Asia/Tokyo"), ("pekin", "Asia/Shanghai"),
    ("beijing", "Asia/Shanghai"), ("china", "Asia/Shanghai"), ("seul", "Asia/Seoul"), ("corea", "Asia/Seoul"),
    ("singapur", "Asia/Singapore"), ("nueva delhi", "Asia/Kolkata"), ("delhi", "Asia/Kolkata"),
    ("mumbai", "Asia/Kolkata"), ("india", "Asia/Kolkata"), ("dubai", "Asia/Dubai"),
    ("sidney", "Australia/Sydney"),
];

/// «ahora en», «hora en», «qué hora es en»…
const NOW: [&str; 14] = [
    "que", "hora", "horas", "es", "son", "actual", "ahora", "what", "time", "is", "it", "now", "current", "the",
];

pub(super) fn answer(tokens: &[Token], ctx: &Context) -> Option<Answer> {
    if let Some(answer) = now_somewhere(tokens, ctx) {
        return Some(answer);
    }
    let (Token::Time(start), rest) = tokens.split_first()? else { return None };
    let start = i64::from(*start);

    if let Some(Token::Op(sign @ ('+' | '-'))) = rest.first() {
        // «15:00 +2» no dice de qué: hace falta una duración.
        let span = Parser::whole(&rest[1..], ctx)?;
        if span.unit.dim != TIME {
            return None;
        }
        let span = span.base().round() as i64 * if *sign == '-' { -1 } else { 1 };
        return Some(Answer::text(wall(start + span, 0, ctx), String::new()));
    }

    let split = rest.iter().position(is_connector);
    let (from, to) = match split {
        Some(at) => (&rest[..at], &rest[at + 1..]),
        None => (rest, &[][..]),
    };
    if let (true, [Token::Time(end)]) = (from.is_empty(), to) {
        return Some(Answer::text(human_time((i64::from(*end) - start).rem_euclid(DAY) as f64, ctx), String::new()));
    }
    if from.is_empty() && to.is_empty() {
        return None;
    }
    let from = if from.is_empty() { local() } else { zone(from)? };
    let to = if to.is_empty() { local() } else { zone(to)? };

    // Es hoy en la zona de la que se parte. Primero se supone que la diferencia es la de ahora y luego se
    // corrige, por si ese día cambia la hora.
    let today = (ctx.now + i64::from(from.offset(ctx.now, ctx)?)).div_euclid(DAY);
    let local_start = today * DAY + start;
    let guess = local_start - i64::from(from.offset(ctx.now, ctx)?);
    let instant = local_start - i64::from(from.offset(guess, ctx)?);
    let there = instant + i64::from(to.offset(instant, ctx)?);
    Some(Answer::text(
        wall(there, today, ctx),
        format!("{} → {}", from.describe(instant, ctx)?, to.describe(instant, ctx)?),
    ))
}

fn now_somewhere(tokens: &[Token], ctx: &Context) -> Option<Answer> {
    let at = tokens.iter().position(is_connector).filter(|at| *at > 0)?;
    let is_now = |token: &Token| matches!(token, Token::Word(w) if NOW.contains(&plain(w).as_str()));
    // «hora a min» es una conversión: tiene que decir dónde.
    if !tokens[..at].iter().all(is_now) {
        return None;
    }
    let place = zone(&tokens[at + 1..])?;
    // Sin segundos: la respuesta no se renueva hasta el minuto siguiente.
    let now = ctx.now - ctx.now.rem_euclid(60);
    let there = now + i64::from(place.offset(ctx.now, ctx)?);
    let today = (ctx.now + i64::from(local().offset(ctx.now, ctx)?)).div_euclid(DAY);
    Some(Answer::text(wall(there, today, ctx), place.describe(ctx.now, ctx)?))
}

/// La hora de `seconds`, contados desde el principio de un día cualquiera; `today` es el de referencia.
fn wall(seconds: i64, today: i64, ctx: &Context) -> String {
    let days = seconds.div_euclid(DAY) - today;
    let time = seconds.rem_euclid(DAY);
    let (h, m, s) = (time / 3600, time / 60 % 60, time % 60);
    let mut text = if ctx.clock_24h { format!("{h:02}:{m:02}") } else { format!("{}:{m:02}", (h + 11) % 12 + 1) };
    if s != 0 {
        text.push_str(&format!(":{s:02}"));
    }
    if !ctx.clock_24h {
        text.push_str(if h < 12 { " AM" } else { " PM" });
    }
    match days {
        0 => text,
        1 => format!("{text} {}", crate::i18n::t("compositor.canopy.calc_next_day")),
        -1 => format!("{text} {}", crate::i18n::t("compositor.canopy.calc_previous_day")),
        _ => format!("{text} ({days:+} d)"),
    }
}

fn local() -> Zone {
    Zone { kind: Kind::Local, label: crate::i18n::t("compositor.canopy.calc_local").to_string() }
}

impl Zone {
    fn offset(&self, at: i64, ctx: &Context) -> Option<i32> {
        match &self.kind {
            Kind::Place(id) => (ctx.offset)(id, at),
            // Un equipo sin zona configurada va en UTC.
            Kind::Local => Some((ctx.offset)(ctx.local_zone, at).unwrap_or(0)),
            Kind::Fixed(seconds) => Some(*seconds),
        }
    }

    /// «CET (UTC+1)»
    fn describe(&self, at: i64, ctx: &Context) -> Option<String> {
        let offset = utc(self.offset(at, ctx)?);
        Some(if self.label == offset { offset } else { format!("{} ({offset})", self.label) })
    }
}

fn utc(seconds: i32) -> String {
    let sign = if seconds < 0 { '−' } else { '+' };
    match (seconds.abs() / 3600, seconds.abs() / 60 % 60) {
        (0, 0) => "UTC".to_string(),
        (h, 0) => format!("UTC{sign}{h}"),
        (h, m) => format!("UTC{sign}{h}:{m:02}"),
    }
}

fn zone(tokens: &[Token]) -> Option<Zone> {
    // «UTC+2», «GMT-5:30»
    if let [Token::Word(base), Token::Op(sign @ ('+' | '-')), amount] = tokens {
        if !matches!(plain(base).as_str(), "utc" | "gmt") {
            return None;
        }
        let seconds = match amount {
            Token::Number(hours) if *hours <= 14.0 => (hours * 3600.0) as i32,
            Token::Time(seconds) if *seconds <= 14 * 3600 => *seconds as i32,
            _ => return None,
        };
        let seconds = if *sign == '-' { -seconds } else { seconds };
        return Some(Zone { kind: Kind::Fixed(seconds), label: utc(seconds) });
    }
    let mut words = Vec::new();
    for token in tokens {
        let Token::Word(word) = token else { return None };
        words.push(word.as_str());
    }
    let name = plain(&words.join(" "));
    if name.is_empty() {
        return None;
    }
    if matches!(name.as_str(), "local" | "hora local" | "local time" | "mi hora" | "aqui" | "here") {
        return Some(local());
    }
    if let Some((_, minutes)) = FIXED.iter().find(|(n, _)| *n == name) {
        return Some(Zone { kind: Kind::Fixed(minutes * 60), label: name.to_uppercase() });
    }
    let label = if name.len() <= 4 && PLACES.iter().any(|(n, _)| *n == name) && !name.contains(' ') {
        name.to_uppercase()
    } else {
        words.iter().map(|w| capitalized(w)).collect::<Vec<_>>().join(" ")
    };
    let id = PLACES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, id)| (*id).to_string())
        .or_else(|| system_place(&name))?;
    Some(Zone { kind: Kind::Place(id), label })
}

fn capitalized(word: &str) -> String {
    if matches!(word, "de" | "of") {
        return word.to_string();
    }
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// La zona del sistema que lleva el nombre de esa ciudad.
fn system_place(name: &str) -> Option<String> {
    static ZONES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    ZONES
        .get_or_init(|| {
            let table = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").unwrap_or_default();
            table
                .lines()
                .filter(|line| !line.starts_with('#'))
                .filter_map(|line| line.split('\t').nth(2))
                .filter_map(|id| Some((plain(&id.rsplit('/').next()?.replace('_', " ")), id.to_string())))
                .collect()
        })
        .iter()
        .find(|(city, _)| city == name)
        .map(|(_, id)| id.clone())
}
