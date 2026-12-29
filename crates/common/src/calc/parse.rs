//! De texto a palabras y números, y de ahí a una cantidad con su unidad.

use super::units::{self, combine, Unit};
use super::{plain, Context};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Token {
    Number(f64),
    /// Segundos desde medianoche.
    Time(u32),
    Op(char),
    Percent,
    Word(String),
}

/// Trocea la línea, o `None` si tiene algo que no puede ser de una cuenta.
pub(super) fn tokens(text: &str, comma: bool) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied().unwrap_or(' ');
        // «3 x 4», «3x4»
        let after_value = matches!(out.last(), Some(Token::Number(_) | Token::Op(')') | Token::Percent));
        if c.is_whitespace() || matches!(c, '¿' | '?') {
            i += 1;
        } else if c.is_ascii_digit() || (matches!(c, '.' | ',') && next.is_ascii_digit()) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || matches!(chars[i], '.' | ',' | ':')) {
                i += 1;
            }
            let mut end = i;
            // Un signo al final es puntuación.
            while matches!(chars[end - 1], '.' | ',' | ':') {
                end -= 1;
            }
            let word: String = chars[start..end].iter().collect();
            if word.contains(':') {
                out.push(Token::Time(time(&word)?));
                continue;
            }
            let mut value = number(&word, comma)?;
            // «2e6», pero no «2 euros» ni «2e».
            if chars.get(i).is_some_and(|c| matches!(c, 'e' | 'E')) {
                let sign = usize::from(matches!(chars.get(i + 1), Some('+' | '-')));
                let digits: String =
                    chars[i + 1 + sign..].iter().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty() {
                    let power: i32 = digits.parse().ok()?;
                    value *= 10f64.powi(if chars[i + 1] == '-' { -power } else { power });
                    i += 1 + sign + digits.len();
                }
            }
            out.push(Token::Number(value));
        } else if c == '-' && next == '>' {
            out.push(Token::Word("→".into()));
            i += 2;
        } else if let Some(op) = match c {
            '+' | '/' | '^' | '(' | ')' => Some(c),
            '-' | '−' | '–' => Some('-'),
            '*' | '×' | '·' => Some('*'),
            '÷' => Some('/'),
            'x' | 'X' if after_value && !next.is_alphabetic() => Some('*'),
            _ => None,
        } {
            // «2**3»
            if op == '*' && out.last() == Some(&Token::Op('*')) {
                out.pop();
                out.push(Token::Op('^'));
            } else {
                out.push(Token::Op(op));
            }
            i += 1;
        } else if c == '%' {
            out.push(Token::Percent);
            i += 1;
        } else if matches!(c, '€' | '£' | '¥' | '₿' | '$' | '→' | '=' | '@' | '"' | '√') {
            out.push(Token::Word(c.to_string()));
            i += 1;
        } else if c.is_alphabetic() || matches!(c, '°' | 'º') {
            let mut word = String::new();
            while i < chars.len()
                && !(chars[i].is_ascii_digit() && super::money::is_code(&word))
                && (chars[i].is_alphanumeric() || matches!(chars[i], '°' | 'º' | '²' | '³' | '$')
                    // «p.m.», pero no el punto final.
                    || (chars[i] == '.' && chars.get(i + 1).is_some_and(|c| c.is_alphabetic())))
            {
                if chars[i] != '.' {
                    word.push(chars[i]);
                }
                i += 1;
            }
            // El punto de «p.m.» o «pulg.»
            if chars.get(i) == Some(&'.') {
                i += 1;
                // «3 p. m.»
                let gap = chars[i..].iter().take_while(|c| c.is_whitespace()).count();
                if matches!(word.as_str(), "a" | "p") && chars.get(i + gap) == Some(&'m') {
                    word.push('m');
                    i += gap + 1;
                    i += usize::from(chars.get(i) == Some(&'.'));
                }
            }
            push_word(&mut out, word);
        } else {
            return None;
        }
    }
    Some(out)
}

/// Las palabras que son operaciones, o que cambian lo anterior.
fn push_word(out: &mut Vec<Token>, word: String) {
    let name = plain(&word);
    let op = match name.as_str() {
        "por" if matches!(out.last(), Some(Token::Number(_) | Token::Op(')') | Token::Percent)) => '*',
        // «kilómetros por hora»
        "por" | "per" | "entre" => '/',
        "ciento" if out.last() == Some(&Token::Op('*')) => {
            out.pop();
            return out.push(Token::Percent);
        }
        "percent" => return out.push(Token::Percent),
        "times" => '*',
        "mas" | "plus" => '+',
        "menos" | "minus" => '-',
        // «el 15 % de 240»
        "de" | "of" if out.last() == Some(&Token::Percent) => '*',
        "am" | "pm" => {
            let hour = match out.last() {
                Some(Token::Number(h)) if h.fract() == 0.0 && (1.0..=12.0).contains(h) => *h as u32 * 3600,
                Some(Token::Time(t)) if (3600..13 * 3600).contains(t) => *t,
                _ => return out.push(Token::Word(word)),
            };
            out.pop();
            return out.push(Token::Time(hour % (12 * 3600) + if name == "pm" { 12 * 3600 } else { 0 }));
        }
        _ => {
            let many = match name.as_str() {
                "k" if word == "k" => 1e3,
                "mil" | "thousand" => 1e3,
                "millon" | "millones" | "million" | "millions" => 1e6,
                _ => return out.push(Token::Word(word)),
            };
            if let Some(Token::Number(value)) = out.last_mut() {
                *value *= many;
                return;
            }
            // «mil pesos», «un millón»; una «k» suelta no son miles.
            if name == "k" {
                return out.push(Token::Word(word));
            }
            if matches!(out.last(), Some(Token::Word(w)) if is_one(w)) {
                out.pop();
            }
            return out.push(Token::Number(many));
        }
    };
    out.push(Token::Op(op));
}

/// «un dólar», «una milla»
fn is_one(word: &str) -> bool {
    matches!(plain(word).as_str(), "un" | "una" | "one")
}

/// «1,280.50», «1.280,50», «0,85»… `comma`: los decimales van con coma.
fn number(text: &str, comma: bool) -> Option<f64> {
    let (own, other) = if comma { (',', '.') } else { ('.', ',') };
    let count = |c: char| text.matches(c).count();
    let grouped = |c: char| {
        let mut parts = text.split(c);
        let first = parts.next().unwrap_or("");
        (1..=3).contains(&first.len()) && first != "0" && parts.all(|p| p.len() == 3)
    };
    let decimal = match (count(own), count(other)) {
        (0, 0) => None,
        // Con los dos, el último separa los decimales, y el otro tiene que agrupar bien.
        (a, b) if a > 0 && b > 0 => {
            let last = if text.rfind(own) > text.rfind(other) { own } else { other };
            let whole = text.split(last).next()?;
            let mut parts = whole.split(if last == own { other } else { own });
            let first_ok = (1..=3).contains(&parts.next()?.len());
            if count(last) != 1 || !first_ok || !parts.all(|p| p.len() == 3) {
                return None;
            }
            Some(last)
        }
        (1, 0) => Some(own),
        // «1.280» donde el punto separa miles; pero «0.85» o «2.5» solo pueden ser decimales.
        (0, _) if grouped(other) => None,
        (0, 1) => Some(other),
        (_, 0) if grouped(own) => None,
        _ => return None,
    };
    let clean: String = text
        .chars()
        .filter_map(|c| match c {
            c if c.is_ascii_digit() => Some(c),
            c if Some(c) == decimal => Some('.'),
            _ => None,
        })
        .collect();
    clean.parse().ok()
}

fn time(text: &str) -> Option<u32> {
    let parts: Vec<&str> = text.split(':').collect();
    if !(2..=3).contains(&parts.len()) || !(1..=2).contains(&parts[0].len()) || parts[1..].iter().any(|p| p.len() != 2) {
        return None;
    }
    let field = |i: usize, max: u32| -> Option<u32> {
        parts.get(i).map_or(Some(0), |p| p.parse().ok()).filter(|v| *v <= max)
    };
    Some(field(0, 23)? * 3600 + field(1, 59)? * 60 + field(2, 59)?)
}

#[derive(Clone, Debug)]
pub(super) struct Value {
    pub number: f64,
    pub unit: Unit,
    percent: bool,
}

impl Value {
    pub fn new(number: f64, unit: Unit) -> Self {
        Self { number, unit, percent: false }
    }

    pub fn base(&self) -> f64 {
        (self.number + self.unit.offset) * self.unit.factor
    }

    fn add(self, other: Self, sign: f64) -> Option<Self> {
        if other.percent && !self.percent {
            return Some(Self { number: self.number * (1.0 + sign * other.number), ..self });
        }
        if self.unit.dim != other.unit.dim {
            return None;
        }
        // Dentro de la misma unidad no hace falta saber cuánto vale: ni un tipo de cambio, ni los grados
        // que hay hasta el cero absoluto.
        let other_number = if self.unit.label == other.unit.label && !self.unit.label.is_empty() {
            other.number
        } else {
            other.number * other.unit.factor / self.unit.factor
        };
        Some(Self { number: self.number + sign * other_number, percent: self.percent && other.percent, unit: self.unit })
    }

    pub fn times(self, other: Self, sign: i8) -> Option<Self> {
        let apply = |a: f64, b: f64| if sign > 0 { a * b } else { a / b };
        if other.unit.is_scalar() {
            if sign < 0 && other.number == 0.0 {
                return None;
            }
            return Some(Self { number: apply(self.number, other.number), percent: false, unit: self.unit });
        }
        if self.unit.is_scalar() && sign > 0 {
            return Some(Self { number: self.number * other.number, percent: false, unit: other.unit });
        }
        if self.unit.offset != 0.0 || other.unit.offset != 0.0 || (sign < 0 && other.number == 0.0) {
            return None;
        }
        // Lo mismo entre lo mismo es una proporción.
        if sign < 0 && self.unit.label == other.unit.label && !self.unit.label.is_empty() {
            return Some(Self::new(self.number / other.number, Unit::scalar()));
        }
        let dim = combine(self.unit.dim, other.unit.dim, sign);
        let currency = self.unit.currency.clone().or_else(|| other.unit.currency.clone());
        Some(Self::new(apply(self.base(), other.base()), Unit::unnamed(dim, currency)))
    }
}

pub(super) struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    depth: usize,
    ctx: &'a Context<'a>,
}

impl<'a> Parser<'a> {
    /// El valor de todos los `tokens`, o `None` si sobra o falta algo.
    pub fn whole(tokens: &'a [Token], ctx: &'a Context<'a>) -> Option<Value> {
        let mut parser = Self { tokens, at: 0, depth: 0, ctx };
        let value = parser.sum()?;
        (parser.at == tokens.len()).then_some(value)
    }

    /// Solo una unidad, sin cantidad.
    pub fn only_unit(tokens: &'a [Token], ctx: &'a Context<'a>) -> Option<Unit> {
        let mut parser = Self { tokens, at: 0, depth: 0, ctx };
        let unit = parser.unit()?;
        (parser.at == tokens.len()).then_some(unit)
    }

    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.at)
    }

    fn eat(&mut self, op: char) -> bool {
        let found = self.peek() == Some(&Token::Op(op));
        self.at += usize::from(found);
        found
    }

    fn sum(&mut self) -> Option<Value> {
        let mut value = self.product()?;
        loop {
            let sign = if self.eat('+') {
                1.0
            } else if self.eat('-') {
                -1.0
            } else {
                return Some(value);
            };
            value = value.add(self.product()?, sign)?;
        }
    }

    fn product(&mut self) -> Option<Value> {
        let mut value = self.signed()?;
        loop {
            let sign = if self.eat('*') || self.peek() == Some(&Token::Op('(')) {
                1
            } else if self.eat('/') {
                -1
            } else {
                return Some(value);
            };
            value = value.times(self.signed()?, sign)?;
        }
    }

    fn signed(&mut self) -> Option<Value> {
        // Cada signo y cada paréntesis es una llamada más: sin tope, una línea absurda agota la pila.
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let value = if self.eat('-') {
            self.signed().map(|v| Value { number: -v.number, ..v })
        } else if self.eat('+') {
            self.signed()
        } else {
            self.power()
        };
        self.depth -= 1;
        value
    }

    fn power(&mut self) -> Option<Value> {
        let base = self.amount()?;
        if !self.eat('^') {
            return Some(base);
        }
        let exponent = self.signed()?;
        if !exponent.unit.is_scalar() || !base.unit.is_scalar() {
            return None;
        }
        Some(Value::new(base.number.powf(exponent.number), Unit::scalar()))
    }

    fn amount(&mut self) -> Option<Value> {
        let mut value = match self.peek()? {
            Token::Number(number) => {
                self.at += 1;
                self.measured(*number)
            }
            Token::Op('(') => {
                self.at += 1;
                let inner = self.sum()?;
                if !self.eat(')') {
                    // Todavía se está escribiendo.
                    if self.at != self.tokens.len() {
                        return None;
                    }
                }
                if inner.unit.is_scalar() { self.measured(inner.number) } else { inner }
            }
            Token::Word(word) => {
                self.at += 1;
                match plain(word).as_str() {
                    "pi" | "π" => Value::new(std::f64::consts::PI, Unit::scalar()),
                    "sqrt" | "raiz" | "√" => {
                        if self.peek() == Some(&Token::Word("de".into())) {
                            self.at += 1;
                        }
                        let inner = self.amount()?;
                        if !inner.unit.is_scalar() || inner.number < 0.0 {
                            return None;
                        }
                        Value::new(inner.number.sqrt(), Unit::scalar())
                    }
                    _ if is_one(word) => {
                        let one = self.measured(1.0);
                        if one.unit.is_scalar() {
                            return None;
                        }
                        one
                    }
                    // «$249»
                    _ => {
                        let unit = units::find(word, self.ctx).filter(|unit| unit.currency.is_some())?;
                        let Some(Token::Number(number)) = self.peek() else { return None };
                        self.at += 1;
                        // «$249 MXN»: el código manda sobre el símbolo.
                        let before = self.at;
                        let unit = self.unit().filter(|u| u.currency.is_some()).unwrap_or_else(|| {
                            self.at = before;
                            unit
                        });
                        Value::new(*number, unit)
                    }
                }
            }
            _ => return None,
        };
        // «5 ft 10 in», «1 h 30 min»
        while let (false, Some(Token::Number(number))) = (value.unit.is_scalar(), self.peek()) {
            let before = self.at;
            self.at += 1;
            let more = self.unit().filter(|unit| unit.dim == value.unit.dim && unit.factor < value.unit.factor);
            let Some(unit) = more else {
                self.at = before;
                return None;
            };
            value = value.add(Value::new(*number, unit), 1.0)?;
        }
        if value.unit.is_scalar() && self.peek() == Some(&Token::Percent) {
            self.at += 1;
            value = Value { number: value.number / 100.0, percent: true, ..value };
        }
        Some(value)
    }

    /// Un número con la unidad que lo siga, si hay alguna.
    fn measured(&mut self, number: f64) -> Value {
        let before = self.at;
        // «3 millones de pesos»
        if matches!(self.peek(), Some(Token::Word(w)) if w == "de") {
            self.at += 1;
        }
        let unit = self.unit().unwrap_or_else(|| {
            self.at = before;
            Unit::scalar()
        });
        Value::new(number, unit)
    }

    /// «km», «km/h», «m^2», «libras esterlinas»
    fn unit(&mut self) -> Option<Unit> {
        let mut unit = self.simple_unit()?;
        if let [Token::Op('^'), Token::Number(n), ..] = &self.tokens[self.at..] {
            if n.fract() == 0.0 && (1.0..=3.0).contains(n) {
                self.at += 2;
                unit = unit.powi(*n as i32);
            }
        }
        let before = self.at;
        if self.eat('/') {
            match self.simple_unit() {
                Some(other) if unit.offset == 0.0 && other.offset == 0.0 => unit = unit.per(&other),
                _ => self.at = before,
            }
        }
        Some(unit)
    }

    fn simple_unit(&mut self) -> Option<Unit> {
        let Some(Token::Word(first)) = self.peek() else { return None };
        if let Some(Token::Word(second)) = self.tokens.get(self.at + 1) {
            if let Some(unit) = units::find(&format!("{first} {second}"), self.ctx) {
                self.at += 2;
                return Some(unit);
            }
        }
        let unit = units::find(first, self.ctx)?;
        self.at += 1;
        Some(unit)
    }
}
