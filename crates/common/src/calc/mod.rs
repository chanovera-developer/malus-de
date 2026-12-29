//! Cuentas y conversiones escritas como se dirían: «249 USD a MXN», «15:00 CET a local», «1280 * 0.85»,
//! «320 MB a 50 Mbps». Las usa Canopy mientras se escribe.
//!
//! No toca la red ni el reloj: quien pregunta trae la hora, la zona y los tipos de cambio en [`Context`].

mod clock;
mod money;
mod parse;
mod units;

pub use money::{currency_of_locale, Rates};

use crate::i18n::{t, tf};
use parse::{Parser, Token, Value};
use units::{Unit, MONEY, NONE, TIME};

/// Lo más largo que se intenta entender.
const MAX_LEN: usize = 200;

pub struct Context<'a> {
    /// Segundos desde 1970.
    pub now: i64,
    pub local_zone: &'a str,
    /// Segundos al este de Greenwich de una zona de `zoneinfo` en un instante.
    pub offset: &'a dyn Fn(&str, i64) -> Option<i32>,
    pub rates: Option<&'a Rates>,
    pub home_currency: &'a str,
    /// Los decimales van con coma.
    pub decimal_comma: bool,
    pub clock_24h: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// Lo que se lee. Vacío si faltan los tipos de cambio.
    pub text: String,
    /// Lo que se copia: las cuentas, sin separador de miles, para pegarlas en otra.
    pub copy: String,
    /// De dónde sale: el tipo de cambio y su día, la diferencia horaria…
    pub detail: String,
    /// Necesita los tipos de cambio, los tenga ya o no.
    pub uses_rates: bool,
}

impl Answer {
    fn text(text: String, detail: String) -> Self {
        Self { copy: text.clone(), text, detail, uses_rates: false }
    }
}

/// Si en el país de `locale` («es_ES.UTF-8») los decimales van con coma.
pub fn decimal_comma_of_locale(locale: &str) -> bool {
    let mut parts = locale.split(['.', '@']).next().unwrap_or("").split('_');
    let (language, country) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    match language {
        "es" => !matches!(country, "MX" | "US" | "PR" | "GT" | "HN" | "NI" | "SV" | "PA" | "DO" | "PE"),
        "de" | "it" | "fr" => country != "CH",
        "pt" | "ca" | "gl" | "eu" | "nl" | "pl" | "ru" | "uk" | "tr" | "sv" | "da" | "nb" | "fi" | "cs" => true,
        _ => false,
    }
}

/// La respuesta a lo escrito, o `None` si no es una cuenta ni una conversión.
pub fn answer(text: &str, ctx: &Context) -> Option<Answer> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_LEN || looks_like_date(text) {
        return None;
    }
    let mut tokens = parse::tokens(text, ctx.decimal_comma)?;
    while matches!(tokens.last(), Some(Token::Word(w)) if w == "=") {
        tokens.pop();
    }
    if let Some(answer) = clock::answer(&tokens, ctx) {
        return Some(answer);
    }
    let all = &tokens[..];
    let polite = tokens.iter().take_while(|token| is_word(token, &ASKING));
    let tokens = &tokens[polite.count()..];

    if let Some(value) = Parser::whole(tokens, ctx) {
        // Una cantidad suelta no pregunta nada, salvo que haya a qué pasarla.
        let is_sum = tokens.iter().any(|token| matches!(token, Token::Op(op) if *op != '(' && *op != ')') || *token == Token::Percent)
            && !(tokens.len() == 2 && matches!(tokens[0], Token::Op('-')))
            && !(tokens.len() == 2 && tokens[1] == Token::Percent)
            && !is_one_amount(tokens, ctx);
        let asks = |token: &Token| matches!(token, Token::Word(w) if matches!(plain(w).as_str(), "sqrt" | "raiz" | "√"));
        return if is_sum || tokens.iter().any(asks) { present(value, ctx) } else { alone(value, ctx) };
    }
    // Del último al primero: en «10 cm in in» la primera es la que convierte.
    for at in (1..tokens.len()).rev().filter(|at| is_connector(&tokens[*at])) {
        let Some(value) = Parser::whole(&tokens[..at], ctx) else { continue };
        let target = &tokens[at + 1..];
        // Todavía no se ha escrito a qué.
        if target.is_empty() {
            return alone(value, ctx);
        }
        let answer = match Parser::only_unit(target, ctx) {
            Some(unit) => convert(&value, unit, ctx),
            None if is_local(target) && value.unit.dim == MONEY => {
                ctx.currency_by_code(ctx.home_currency).and_then(|home| convert(&value, home, ctx))
            }
            None => Parser::whole(target, ctx).and_then(|rate| at_rate(value, rate, ctx)),
        };
        if answer.is_some() {
            return answer;
        }
    }
    side_by_side(tokens, ctx).or_else(|| backwards(tokens, ctx)).or_else(|| exchange_rate(all, ctx))
}

/// «100 MXN USD»: sin decir «a».
fn side_by_side(tokens: &[Token], ctx: &Context) -> Option<Answer> {
    (2..tokens.len()).rev().find_map(|at| {
        let unit = Parser::only_unit(&tokens[at..], ctx)?;
        convert(&Parser::whole(&tokens[..at], ctx)?, unit, ctx)
    })
}

/// «¿Cuántos dólares son 500 pesos?», «¿cuántos km hay en 5 millas?»: primero a qué, y luego cuánto.
fn backwards(tokens: &[Token], ctx: &Context) -> Option<Answer> {
    let links = |token: &Token| is_word(token, &LINKS);
    let at = tokens.iter().position(links).filter(|at| *at > 0)?;
    let unit = Parser::only_unit(&tokens[..at], ctx)?;
    let rest = &tokens[at..];
    let amount = &rest[rest.iter().take_while(|token| links(token)).count()..];
    convert(&Parser::whole(amount, ctx)?, unit, ctx)
}

/// «USD a MXN», «usd/mxn», «dólar hoy», «¿a cuánto está el euro?»: lo que vale una.
fn exchange_rate(tokens: &[Token], ctx: &Context) -> Option<Answer> {
    let priced = tokens.iter().any(|token| is_word(token, &PRICE));
    let mut words: Vec<Token> =
        tokens.iter().filter(|token| ![&PRICE[..], &ASKING, &FILLER].iter().any(|list| is_word(token, list))).cloned().collect();
    if words.first().is_some_and(is_connector) {
        words.remove(0);
    }
    // «usd a mxn 100»
    let number = match words.last() {
        Some(Token::Number(number)) if words.len() > 2 => {
            let number = *number;
            words.pop();
            number
        }
        _ => 1.0,
    };
    let coin = |tokens: &[Token]| Parser::only_unit(tokens, ctx).and_then(|unit| as_money(unit, ctx));
    if let Some(unit) = coin(&words) {
        return if priced { alone(Value::new(number, unit), ctx) } else { None };
    }
    (1..words.len()).find_map(|at| {
        let from = coin(&words[..at])?;
        let rest = &words[at..];
        let split = usize::from(is_connector(&rest[0]) || rest[0] == Token::Op('/'));
        convert(&Value::new(number, from), coin(&rest[split..])?, ctx)
    })
}

/// La moneda que es `unit`; hablando de dinero, las libras son esterlinas.
fn as_money(unit: Unit, ctx: &Context) -> Option<Unit> {
    match unit.dim {
        MONEY => Some(unit),
        _ if unit.label == "lb" => ctx.currency_by_code("GBP"),
        _ => None,
    }
}

/// Si parece que se está escribiendo una cuenta, aunque todavía no tenga respuesta.
pub fn looks_like_one(text: &str) -> bool {
    let mut chars = text.trim_start().chars();
    let first = chars.next().unwrap_or(' ');
    let number = first.is_ascii_digit()
        || (matches!(first, '-' | '−' | '(' | '$' | '€' | '£' | '¥' | '.') && chars.next().is_some_and(|c| c.is_ascii_digit() || c == '('));
    number && text.trim().chars().count() > 1
}

const ASKING: [&str; 29] = [
    "cuanto", "cuantos", "cuanta", "cuantas", "es", "son", "vale", "valen", "what", "is", "are", "how", "much", "many",
    "convierte", "convierteme", "convertir", "convert", "calcula", "cambia", "cambiar", "pasa", "pasar", "pasame",
    "dame", "de", "from", "seria", "serian",
];

/// Entre lo que se pide y la cantidad. «A» no: «usd a mxn 100» son cien dólares.
const LINKS: [&str; 10] = ["es", "son", "hay", "is", "are", "equivale", "equivalen", "en", "in", "="];

/// Preguntan lo que vale una moneda.
const PRICE: [&str; 16] = [
    "precio", "cambio", "cotizacion", "valor", "vale", "cuesta", "esta", "hoy", "price", "rate", "exchange", "value",
    "worth", "cost", "today", "tasa",
];

const FILLER: [&str; 11] = ["el", "la", "del", "al", "un", "una", "tipo", "the", "of", "one", "actual"];

fn is_word(token: &Token, list: &[&str]) -> bool {
    matches!(token, Token::Word(w) if list.contains(&plain(w).as_str()))
}

fn is_connector(token: &Token) -> bool {
    matches!(token, Token::Word(w)
        if matches!(plain(w).as_str(), "a" | "en" | "para" | "hacia" | "to" | "in" | "as" | "into" | "at" | "@" | "→" | "="))
}

fn is_local(tokens: &[Token]) -> bool {
    matches!(tokens, [Token::Word(w)] if matches!(plain(w).as_str(), "local" | "aqui" | "here"))
}

/// «80 km/h» es una cantidad, no una división.
fn is_one_amount(tokens: &[Token], ctx: &Context) -> bool {
    let tokens = if tokens.first() == Some(&Token::Op('-')) { &tokens[1..] } else { tokens };
    matches!(tokens.first(), Some(Token::Number(_))) && Parser::only_unit(&tokens[1..], ctx).is_some()
}

/// «29/12/2026», «2026-12-29»: no son divisiones ni restas.
fn looks_like_date(text: &str) -> bool {
    ['/', '-'].into_iter().any(|sep| {
        let parts: Vec<&str> = text.split(sep).collect();
        parts.len() == 3
            && parts.iter().all(|p| (1..=4).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()))
            && (parts[0].len() == 4 || parts[2].len() == 4)
    })
}

/// Una cantidad sin decir a qué pasarla: a la moneda o la medida de aquí.
fn alone(value: Value, ctx: &Context) -> Option<Answer> {
    if let Some(unit) = units::natural(&value.unit, ctx) {
        return convert(&value, unit, ctx);
    }
    let seconds = value.base();
    let long = value.unit.dim == TIME && !value.unit.label.contains('/') && value.number.abs() >= 60.0;
    (long && matches!(value.unit.label.as_str(), "s" | "min")).then(|| Answer::text(human_time(seconds, ctx), String::new()))
}

fn convert(value: &Value, unit: Unit, ctx: &Context) -> Option<Answer> {
    if (value.unit.dim == MONEY) != (unit.dim == MONEY) {
        let (from, to) = (as_money(value.unit.clone(), ctx)?, as_money(unit, ctx)?);
        return convert(&Value::new(value.number, from), to, ctx);
    }
    if value.unit.dim != unit.dim || value.unit.dim == NONE {
        return None;
    }
    let same = value.unit.label == unit.label;
    let number = if same { value.number } else { value.base() / unit.factor - unit.offset };
    let money = unit.dim[5] != 0 && !same;
    if number.is_nan() {
        return money.then(|| no_rates(ctx));
    }
    let mut detail = String::new();
    if !same && value.unit.offset == 0.0 && unit.offset == 0.0 && !value.unit.label.is_empty() {
        let one = value.unit.factor / unit.factor;
        // Del lado que se lee mejor: «1 USD = 20 MXN», no «1 MXN = 0.05 USD».
        let (from, to, one) = if one >= 0.1 {
            (&value.unit.label, &unit.label, one)
        } else {
            (&unit.label, &value.unit.label, 1.0 / one)
        };
        detail = format!("1 {from} = {} {to}", decimal(one, ctx, true));
    }
    if let (true, Some(rates), Some(a), Some(b)) = (money, ctx.rates, &value.unit.currency, &unit.currency) {
        if let Some(date) = rates.date(a, b) {
            detail = format!("{detail} · {} · Frankfurter", short_date(date));
        }
    }
    Some(Answer { uses_rates: money, ..labelled(number, &unit, detail, ctx) })
}

/// «320 MB a 50 Mbps» es lo que tarda; «8 h a 20 USD/h», lo que suma.
fn at_rate(amount: Value, rate: Value, ctx: &Context) -> Option<Answer> {
    if amount.unit.is_scalar() || rate.unit.dim[2] != -1 {
        return None;
    }
    let sign = if amount.unit.dim == TIME { 1 } else { -1 };
    let result = amount.times(rate, sign)?;
    if sign < 0 && result.unit.dim != TIME {
        return None;
    }
    present(result, ctx)
}

/// El resultado de una cuenta, con la unidad que traiga o la que mejor le vaya.
fn present(value: Value, ctx: &Context) -> Option<Answer> {
    if value.number.is_infinite() {
        return None;
    }
    if value.unit.dim == NONE {
        if value.number.is_nan() {
            return None;
        }
        let text = decimal(value.number, ctx, true);
        return Some(Answer { copy: decimal(value.number, ctx, false), ..Answer::text(text, String::new()) });
    }
    if value.number.is_nan() {
        return value.unit.currency.is_some().then(|| no_rates(ctx));
    }
    if !value.unit.label.is_empty() {
        return Some(labelled(value.number, &value.unit, String::new(), ctx));
    }
    if value.unit.dim == TIME {
        return Some(Answer::text(human_time(value.number, ctx), String::new()));
    }
    let unit = match &value.unit.currency {
        Some(code) if value.unit.dim == MONEY => ctx.currency_by_code(code)?,
        _ => units::best(value.unit.dim, value.number)?,
    };
    Some(labelled(value.number / unit.factor, &unit, String::new(), ctx))
}

fn labelled(number: f64, unit: &Unit, detail: String, ctx: &Context) -> Answer {
    let number = if unit.dim == MONEY && number.abs() >= 1.0 {
        fixed(number, 2, ctx, true)
    } else {
        decimal(number, ctx, true)
    };
    Answer::text(format!("{number} {}", unit.label), detail)
}

fn no_rates(ctx: &Context) -> Answer {
    let detail = if ctx.rates.is_some() { "compositor.canopy.calc_no_rate" } else { "compositor.canopy.calc_loading_rates" };
    Answer { detail: t(detail).to_string(), uses_rates: true, ..Answer::default() }
}

/// Con cuatro decimales, o cuatro cifras si es menor que uno.
fn decimal(number: f64, ctx: &Context, grouped: bool) -> String {
    let size = number.abs();
    if size != 0.0 && !(1e-9..1e15).contains(&size) {
        let text = format!("{number:.4e}");
        let (mantissa, power) = text.split_once('e').unwrap_or((&text, "0"));
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{}e{power}", if ctx.decimal_comma { mantissa.replace('.', ",") } else { mantissa.into() });
    }
    let places = if size >= 1.0 || size == 0.0 { 4 } else { (3.0 - size.log10().floor()) as usize };
    let text = fixed(number, places, ctx, grouped);
    let point = if ctx.decimal_comma { ',' } else { '.' };
    if text.contains(point) { text.trim_end_matches('0').trim_end_matches(point).to_string() } else { text }
}

fn fixed(number: f64, places: usize, ctx: &Context, grouped: bool) -> String {
    let text = format!("{:.places$}", number.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let (group, point) = if ctx.decimal_comma { ('.', ',') } else { (',', '.') };
    let mut out = String::new();
    // «-0» no es nada.
    if number < 0.0 && text.chars().any(|c| ('1'..='9').contains(&c)) {
        out.push('-');
    }
    for (i, digit) in whole.chars().enumerate() {
        if grouped && i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(group);
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push(point);
        out.push_str(fraction);
    }
    out
}

/// «51.2 s», «1 h 15 min»: las dos partes mayores.
fn human_time(seconds: f64, ctx: &Context) -> String {
    let sign = if seconds < 0.0 { "-" } else { "" };
    let seconds = seconds.abs();
    if seconds < 59.95 {
        let short = if seconds >= 1.0 { (seconds * 10.0).round() / 10.0 } else { seconds };
        return format!("{sign}{} s", decimal(short, ctx, true));
    }
    let parts = |big: f64, small: f64, names: [&str; 2]| {
        let total = (seconds / small).round();
        let (a, b) = ((total / (big / small)).floor(), total % (big / small));
        let a = fixed(a, 0, ctx, true);
        if b == 0.0 { format!("{sign}{a} {}", names[0]) } else { format!("{sign}{a} {} {b} {}", names[0], names[1]) }
    };
    if seconds < 3599.5 {
        parts(60.0, 1.0, ["min", "s"])
    } else if seconds < 86_370.0 {
        parts(3600.0, 60.0, ["h", "min"])
    } else {
        parts(86_400.0, 3600.0, ["d", "h"])
    }
}

/// «2026-12-29» → «29 dic».
fn short_date(iso: &str) -> String {
    let mut parts = iso.split('-').skip(1).map(|p| p.parse::<usize>().unwrap_or(0));
    let (month, day) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    let names = t("compositor.canopy.calc_months");
    match names.split(' ').nth(month.wrapping_sub(1)) {
        Some(month) => tf("compositor.canopy.calc_date", &[("day", &day.to_string()), ("month", month)]),
        None => iso.to_string(),
    }
}

/// En minúsculas y sin tildes.
fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ã' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ï' | 'î' => 'i',
            'ó' | 'õ' | 'ô' | 'ö' => 'o',
            'ú' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            _ => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 29 de diciembre de 2026, 18:00 UTC.
    const NOW: i64 = 1_798_567_200;

    fn offset(zone: &str, at: i64) -> Option<i32> {
        // Verano europeo de 2026: del 29 de marzo al 25 de octubre.
        let summer = (1_774_746_000..1_792_890_000).contains(&at);
        Some(3600 * match zone {
            "America/Mexico_City" => -6,
            "America/New_York" => -5,
            "Asia/Tokyo" => 9,
            "Europe/Madrid" => 1 + i32::from(summer),
            _ => return None,
        })
    }

    fn ask(text: &str, change: impl FnOnce(&mut Context)) -> Option<Answer> {
        let rates = Rates::sample();
        let mut ctx = Context {
            now: NOW,
            local_zone: "America/Mexico_City",
            offset: &offset,
            rates: Some(&rates),
            home_currency: "MXN",
            decimal_comma: false,
            clock_24h: true,
        };
        change(&mut ctx);
        answer(text, &ctx)
    }

    #[track_caller]
    fn check(cases: &[(&str, &str)]) {
        for (text, expected) in cases {
            let got = ask(text, |_| ()).map(|a| a.text);
            assert_eq!(got.as_deref(), Some(*expected), "{text}");
        }
    }

    #[test]
    fn the_four_examples() {
        check(&[
            ("249 USD a MXN", "4,980.00 MXN"),
            ("15:00 CET a local", "08:00"),
            ("1280 * 0.85", "1,088"),
            ("320 MB a 50 Mbps", "51.2 s"),
        ]);
    }

    #[test]
    fn sums() {
        check(&[
            ("2 + 3 * 4", "14"),
            ("(2 + 3) * 4", "20"),
            ("2(3 + 4)", "14"),
            ("10 - 4 - 3", "3"),
            ("2 ^ 3 ^ 2", "512"),
            ("2**10", "1,024"),
            ("-3 + 5", "2"),
            ("0.1 + 0.2", "0.3"),
            ("10 / 3", "3.3333"),
            ("1 / 3000", "0.0003333"),
            ("3 x 4", "12"),
            ("3 por 4", "12"),
            ("12 entre 4", "3"),
            ("12 ÷ 4 =", "3"),
            ("1,280.50 + 1", "1,281.5"),
            ("¿cuánto es 2 más 2?", "4"),
            ("raíz de 16", "4"),
            ("sqrt(2) * 2", "2.8284"),
            ("2 * pi", "6.2832"),
            ("2e3 + 1", "2,001"),
            ("5 - 5", "0"),
            ("10^20", "1e20"),
            ("(3 + 4", "7"),
        ]);
    }

    #[test]
    fn percentages() {
        check(&[
            ("15% de 240", "36"),
            ("15 % of 240", "36"),
            ("15 por ciento de 240", "36"),
            ("240 + 16%", "278.4"),
            ("240 - 10%", "216"),
            ("20 USD + 10%", "22.00 USD"),
            ("50% * 50%", "0.25"),
        ]);
    }

    #[test]
    fn units() {
        check(&[
            ("5 km a mi", "3.1069 mi"),
            ("5 millas", "8.0467 km"),
            ("5 ft 10 in a cm", "177.8 cm"),
            ("10 cm in in", "3.937 in"),
            ("5 in to cm", "12.7 cm"),
            ("72 F", "22.2222 °C"),
            ("20 °C a F", "68 °F"),
            ("-40 C to F", "-40 °F"),
            ("20 C + 5 C", "25 °C"),
            ("100 km/h a mph", "62.1371 mph"),
            ("100 kilómetros por hora a m/s", "27.7778 m/s"),
            ("2 tazas", "473.1765 mL"),
            ("150 libras a kg", "68.0389 kg"),
            ("3 m^2 a ft²", "32.2917 ft²"),
            ("1.5 GB a MiB", "1,430.5115 MiB"),
            ("90 min", "1 h 30 min"),
            ("90 min a h", "1.5 h"),
            ("1 h 30 min + 45 min", "2.25 h"),
            ("3 kg + 500 g", "3.5 kg"),
            ("60 km/h * 2 h", "120 km"),
            ("100 km / 2 h", "50 km/h"),
            ("10 km / 2 km", "5"),
        ]);
    }

    #[test]
    fn at_a_rate() {
        check(&[
            ("320 MB / 50 Mbps", "51.2 s"),
            ("320 mb a 50 mbps", "51.2 s"),
            ("320 MB at 50 MB/s", "6.4 s"),
            ("4.7 GB en 100 Mbps", "6 min 16 s"),
            ("2 TB a 100 Mbps", "1 d 20 h"),
            ("100 km a 80 km/h", "1 h 15 min"),
            ("2 h a 80 km/h", "160 km"),
            ("8 h a 20 USD/h", "160.00 USD"),
            ("50 Mbps a MB/s", "6.25 MB/s"),
        ]);
    }

    #[test]
    fn money() {
        check(&[
            ("249 USD", "4,980.00 MXN"),
            ("249 usd to mxn", "4,980.00 MXN"),
            ("249 USD a", "4,980.00 MXN"),
            ("249 dólares en pesos", "4,980.00 MXN"),
            ("$249 a USD", "12.45 USD"),
            ("$249 USD a MXN", "4,980.00 MXN"),
            ("€20 a USD", "25.00 USD"),
            ("20 € + 5 USD", "24.00 EUR"),
            ("20 USD * 3 a MXN", "1,200.00 MXN"),
            ("5 mil pesos a euros", "200.00 EUR"),
            ("2 millones de pesos a USD", "100,000.00 USD"),
            ("20 libras esterlinas a USD", "40.00 USD"),
            ("48 CUP a USD", "2.00 USD"),
            ("100 MXN a BTC", "0.00005 BTC"),
            ("20 USD a local", "400.00 MXN"),
        ]);
    }

    #[test]
    fn money_goes_both_ways() {
        check(&[
            ("100 mxp a usd", "5.00 USD"),
            ("100 usd a mxp", "2,000.00 MXN"),
            ("100 MXP a USD", "5.00 USD"),
            ("100 mxn a dólares", "5.00 USD"),
            ("100 pesos a dlls", "5.00 USD"),
            ("100 pesos mexicanos a dólares americanos", "5.00 USD"),
            ("$100 m.n. a usd", "5.00 USD"),
            ("mxn 100 a usd", "5.00 USD"),
            ("usd100 a mxn", "2,000.00 MXN"),
            ("100mxp a usd", "5.00 USD"),
            // La de aquí, sin decir a qué.
            ("100 MXN", "5.00 USD"),
            ("100 pesos", "5.00 USD"),
            ("$100", "5.00 USD"),
            ("100 mxp a", "5.00 USD"),
            ("100 dólares", "2,000.00 MXN"),
        ]);
        let from_the_states = ask("100 USD", |ctx| ctx.home_currency = "USD").unwrap();
        assert_eq!(from_the_states.text, "80.00 EUR");
        assert_eq!(ask("20 USD a local", |_| ()).unwrap().text, "400.00 MXN");
    }

    #[test]
    fn money_is_asked_in_many_ways() {
        check(&[
            ("100 mxn usd", "5.00 USD"),
            ("100 pesos en euros", "4.00 EUR"),
            ("convertir 100 pesos para dólares", "5.00 USD"),
            ("de 100 mxn a usd", "5.00 USD"),
            ("¿cuánto son 100 pesos en dólares?", "5.00 USD"),
            ("¿cuántos dólares son 500 pesos?", "25.00 USD"),
            ("how many usd is 500 mxn", "25.00 USD"),
            ("dólares en 500 pesos", "25.00 USD"),
            ("un dólar en pesos", "20.00 MXN"),
            ("mil pesos a usd", "50.00 USD"),
            ("un millón de pesos a usd", "50,000.00 USD"),
            ("usd a mxn", "20.00 MXN"),
            ("usd mxn", "20.00 MXN"),
            ("usd/mxn", "20.00 MXN"),
            ("mxn a usd", "0.05 USD"),
            ("usd a mxn 100", "2,000.00 MXN"),
            ("dólar hoy", "20.00 MXN"),
            ("precio del dólar", "20.00 MXN"),
            ("¿a cuánto está el euro?", "25.00 MXN"),
            ("¿cuánto vale un dólar?", "20.00 MXN"),
            ("tipo de cambio del dólar", "20.00 MXN"),
            // Hablando de dinero, las libras no pesan.
            ("20 libras a dólares", "40.00 USD"),
            ("100 usd a libras", "50.00 GBP"),
        ]);
    }

    #[test]
    fn units_too_are_asked_in_many_ways() {
        check(&[
            ("10 km mi", "6.2137 mi"),
            ("5 in cm", "12.7 cm"),
            ("¿cuántos km hay en 5 millas?", "8.0467 km"),
            ("¿cuántas horas hay en 3 días?", "72 h"),
            ("una milla en km", "1.6093 km"),
        ]);
    }

    #[test]
    fn a_change_of_currency_says_the_rate_and_its_day() {
        let answer = ask("249 USD a MXN", |_| ()).unwrap();
        assert!(answer.detail.starts_with("1 USD = 20 MXN · "), "{}", answer.detail);
        assert!(answer.detail.contains("28") && answer.uses_rates);
        assert!(ask("100 MXN a USD", |_| ()).unwrap().detail.starts_with("1 USD = 20 MXN"));
    }

    #[test]
    fn without_rates_only_the_change_waits() {
        let offline = |text: &str| ask(text, |ctx| ctx.rates = None).unwrap();
        let waiting = offline("249 USD a MXN");
        assert!(waiting.text.is_empty() && waiting.uses_rates && !waiting.detail.is_empty());
        assert!(offline("8 h a 20 USD/h").uses_rates);
        let sum = offline("20 USD * 3 + 5 USD");
        assert_eq!((sum.text.as_str(), sum.uses_rates), ("65.00 USD", false));
    }

    #[test]
    fn hours() {
        check(&[
            ("15:00 CET", "08:00"),
            ("3pm CET a local", "08:00"),
            ("3:30 p. m. CET a local", "08:30"),
            ("9:00 a Madrid", "16:00"),
            ("9:00 en nueva york", "10:00"),
            ("15:00 UTC-5 a UTC+2", "22:00"),
            ("15:00 UTC+5:30 a UTC", "09:30"),
            ("9:30 a 17:15", "7 h 45 min"),
            ("22:00 a 6:00", "8 h"),
            ("9:30 + 90 min", "11:00"),
            ("9:30 - 1 h 15 min", "08:15"),
            ("hora en Madrid", "19:00"),
            ("¿qué hora es en Madrid?", "19:00"),
            ("time in Madrid", "19:00"),
        ]);
        let twelve = ask("15:00 CET a local", |ctx| ctx.clock_24h = false).unwrap();
        assert_eq!(twelve.text, "8:00 AM");
        assert!(twelve.detail.contains("CET (UTC+1) → ") && twelve.detail.ends_with("(UTC−6)"), "{}", twelve.detail);
    }

    #[test]
    fn another_day_is_said() {
        let text = |q: &str| ask(q, |_| ()).unwrap().text;
        assert!(text("20:00 a Tokio").starts_with("11:00 "));
        assert!(text("3:00 CET a local").starts_with("20:00 "));
        assert!(text("23:00 + 2 h").starts_with("01:00 "));
    }

    #[test]
    fn a_place_follows_its_summer_time() {
        // 1 de julio de 2026
        let summer = |q: &str| ask(q, |ctx| ctx.now = 1_782_928_800).unwrap().text;
        assert_eq!(summer("15:00 a Madrid"), "23:00");
        assert_eq!(summer("15:00 Madrid a local"), "07:00");
        // Las siglas ya dicen la suya.
        assert_eq!(summer("15:00 CET a local"), "08:00");
        assert_eq!(summer("15:00 CEST a local"), "07:00");
    }

    #[test]
    fn decimals_follow_the_country() {
        assert!(decimal_comma_of_locale("es_ES.UTF-8") && !decimal_comma_of_locale("es_MX.UTF-8"));
        assert!(!decimal_comma_of_locale("en_US.UTF-8") && !decimal_comma_of_locale("C.UTF-8"));
        let comma = |q: &str| ask(q, |ctx| ctx.decimal_comma = true).unwrap();
        assert_eq!(comma("1.280 * 0,85").text, "1.088");
        assert_eq!(comma("1280 * 0.85").text, "1.088");
        assert_eq!(comma("1.280,50 + 1").text, "1.281,5");
        assert_eq!(comma("1.280,50 + 1").copy, "1281,5");
        assert_eq!(ask("1280 * 1000", |_| ()).unwrap().copy, "1280000");
    }

    #[test]
    fn what_is_not_a_sum_has_no_answer() {
        for text in [
            "", "firefox", "249", "-5", "15%", "MB", "2026-12-29", "29/12/2026", "192.168.1.1", "1 / 0", "5 km a kg",
            "3 peras", "a 5", "hora", "15:00", "25:00 CET", "12 + ", "2 + + ", "c", "5 a 3", "((((", "informe 2 a 3",
            "80 km/h", "1.2.3 + 4", "v2 * 3", "dolar", "usd", "real", "sol", "won", "mil", "un", "all", "top", "precio", "cambio",
            "hoy", "100 mxn a xyz", "real player", "one drive", "precio de la luz", "us", "mx",
        ] {
            assert_eq!(ask(text, |_| ()), None, "{text}");
        }
        assert_eq!(ask(&"(".repeat(200), |_| ()), None);
        assert_eq!(ask(&"-".repeat(200), |_| ()), None);
    }

    #[test]
    fn it_knows_when_one_is_being_written() {
        for text in ["24", "249 US", "$24", "(3", "-5", "15:0"] {
            assert!(looks_like_one(text), "{text}");
        }
        for text in ["", "2", "firefox", "-", "a 5"] {
            assert!(!looks_like_one(text), "{text}");
        }
    }
}
