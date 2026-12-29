//! Unidades: qué miden, cuánto valen y cómo se llaman.

use super::{plain, Context};

/// Exponentes de longitud, masa, tiempo, temperatura, datos y dinero.
pub(super) type Dim = [i8; 6];

pub(super) const NONE: Dim = [0; 6];
pub(super) const LENGTH: Dim = [1, 0, 0, 0, 0, 0];
const MASS: Dim = [0, 1, 0, 0, 0, 0];
pub(super) const TIME: Dim = [0, 0, 1, 0, 0, 0];
const TEMPERATURE: Dim = [0, 0, 0, 1, 0, 0];
pub(super) const DATA: Dim = [0, 0, 0, 0, 1, 0];
pub(super) const MONEY: Dim = [0, 0, 0, 0, 0, 1];
const AREA: Dim = [2, 0, 0, 0, 0, 0];
const VOLUME: Dim = [3, 0, 0, 0, 0, 0];
pub(super) const SPEED: Dim = [1, 0, -1, 0, 0, 0];
pub(super) const DATA_RATE: Dim = [0, 0, -1, 0, 1, 0];
const ENERGY: Dim = [2, 1, -2, 0, 0, 0];
const POWER: Dim = [2, 1, -3, 0, 0, 0];
const PRESSURE: Dim = [-1, 1, -2, 0, 0, 0];

pub(super) fn combine(a: Dim, b: Dim, sign: i8) -> Dim {
    std::array::from_fn(|i| a[i].saturating_add(b[i].saturating_mul(sign)))
}

/// En su base, un valor es `(número + offset) · factor`: metros, kilos, segundos, kelvin, bits y dólares.
#[derive(Clone, Debug)]
pub(super) struct Unit {
    pub factor: f64,
    pub offset: f64,
    pub dim: Dim,
    /// Vacía si sale de una cuenta y todavía no se ha elegido con cuál enseñarla.
    pub label: String,
    /// Moneda en la que está o de la que sale.
    pub currency: Option<String>,
}

impl Unit {
    pub fn scalar() -> Self {
        Self::unnamed(NONE, None)
    }

    pub fn unnamed(dim: Dim, currency: Option<String>) -> Self {
        Self { factor: 1.0, offset: 0.0, dim, label: String::new(), currency }
    }

    pub fn is_scalar(&self) -> bool {
        self.dim == NONE
    }

    /// «km» entre «h».
    pub fn per(&self, other: &Self) -> Self {
        Self {
            factor: self.factor / other.factor,
            offset: 0.0,
            dim: combine(self.dim, other.dim, -1),
            label: format!("{}/{}", self.label, other.label),
            currency: self.currency.clone().or_else(|| other.currency.clone()),
        }
    }

    pub fn powi(&self, n: i32) -> Self {
        let mark = match n {
            2 => "²".to_string(),
            3 => "³".to_string(),
            _ => format!("^{n}"),
        };
        Self {
            factor: self.factor.powi(n),
            offset: 0.0,
            dim: self.dim.map(|e| (i32::from(e) * n).clamp(-100, 100) as i8),
            label: format!("{}{mark}", self.label),
            currency: self.currency.clone(),
        }
    }
}

struct Row {
    label: &'static str,
    /// En minúsculas y sin tildes.
    names: &'static [&'static str],
    factor: f64,
    offset: f64,
    dim: Dim,
    /// A qué se pasa si no se dice: de las medidas inglesas a las métricas.
    natural: &'static str,
}

const fn row(label: &'static str, names: &'static [&'static str], factor: f64, dim: Dim) -> Row {
    Row { label, names, factor, offset: 0.0, dim, natural: "" }
}

const fn to(natural: &'static str, row: Row) -> Row {
    Row { natural, ..row }
}

const TABLE: &[Row] = &[
    row("m", &["m", "metro", "metros", "meter", "meters", "metre", "metres"], 1.0, LENGTH),
    row("km", &["km", "kms", "kilometro", "kilometros", "kilometer", "kilometers", "kilometre", "kilometres"], 1e3, LENGTH),
    row("cm", &["cm", "centimetro", "centimetros", "centimeter", "centimeters"], 1e-2, LENGTH),
    row("mm", &["mm", "milimetro", "milimetros", "millimeter", "millimeters"], 1e-3, LENGTH),
    row("µm", &["um", "µm", "μm", "micra", "micras", "micron", "microns"], 1e-6, LENGTH),
    row("nm", &["nm", "nanometro", "nanometros", "nanometer", "nanometers"], 1e-9, LENGTH),
    to("cm", row("in", &["in", "inch", "inches", "pulgada", "pulgadas", "pulg", "\""], 0.0254, LENGTH)),
    to("m", row("ft", &["ft", "foot", "feet", "pie", "pies"], 0.3048, LENGTH)),
    to("m", row("yd", &["yd", "yard", "yards", "yarda", "yardas"], 0.9144, LENGTH)),
    to("km", row("mi", &["mi", "mile", "miles", "milla", "millas"], 1609.344, LENGTH)),
    to("km", row("nmi", &["nmi", "nautical mile", "nautical miles", "milla nautica", "millas nauticas"], 1852.0, LENGTH)),
    row("m²", &["m2", "m²", "metro cuadrado", "metros cuadrados", "square meter", "square meters"], 1.0, AREA),
    row("km²", &["km2", "km²"], 1e6, AREA),
    row("cm²", &["cm2", "cm²"], 1e-4, AREA),
    row("ha", &["ha", "hectarea", "hectareas", "hectare", "hectares"], 1e4, AREA),
    to("ha", row("acre", &["acre", "acres"], 4046.856_422_4, AREA)),
    to("m²", row("ft²", &["ft2", "ft²", "sqft", "pie cuadrado", "pies cuadrados", "square foot", "square feet"], 0.092_903_04, AREA)),
    row("L", &["l", "litro", "litros", "liter", "liters", "litre", "litres"], 1e-3, VOLUME),
    row("mL", &["ml", "mililitro", "mililitros", "milliliter", "milliliters", "cc", "cm3", "cm³"], 1e-6, VOLUME),
    row("m³", &["m3", "m³", "metro cubico", "metros cubicos", "cubic meter", "cubic meters"], 1.0, VOLUME),
    to("L", row("gal", &["gal", "gallon", "gallons", "galon", "galones"], 3.785_411_784e-3, VOLUME)),
    to("mL", row("fl oz", &["fl oz", "floz", "fluid ounce", "fluid ounces", "onza liquida", "onzas liquidas"], 2.957_352_956_25e-5, VOLUME)),
    to("mL", row("cup", &["cup", "cups", "taza", "tazas"], 2.365_882_365e-4, VOLUME)),
    to("mL", row("tbsp", &["tbsp", "tablespoon", "tablespoons", "cucharada", "cucharadas"], 1.478_676_478_125e-5, VOLUME)),
    to("mL", row("tsp", &["tsp", "teaspoon", "teaspoons", "cucharadita", "cucharaditas"], 4.928_921_593_75e-6, VOLUME)),
    row("kg", &["kg", "kgs", "kilo", "kilos", "kilogramo", "kilogramos", "kilogram", "kilograms"], 1.0, MASS),
    row("g", &["g", "gr", "grs", "gramo", "gramos", "gram", "grams"], 1e-3, MASS),
    row("mg", &["mg", "miligramo", "miligramos", "milligram", "milligrams"], 1e-6, MASS),
    row("t", &["t", "ton", "tonelada", "toneladas", "tonne", "tonnes"], 1e3, MASS),
    to("kg", row("lb", &["lb", "lbs", "pound", "pounds", "libra", "libras"], 0.453_592_37, MASS)),
    to("g", row("oz", &["oz", "ounce", "ounces", "onza", "onzas"], 0.028_349_523_125, MASS)),
    row("s", &["s", "seg", "segs", "sec", "secs", "segundo", "segundos", "second", "seconds"], 1.0, TIME),
    row("ms", &["ms", "milisegundo", "milisegundos", "millisecond", "milliseconds"], 1e-3, TIME),
    row("min", &["min", "mins", "minuto", "minutos", "minute", "minutes"], 60.0, TIME),
    row("h", &["h", "hr", "hrs", "hora", "horas", "hour", "hours"], 3600.0, TIME),
    row("d", &["d", "dia", "dias", "day", "days"], 86_400.0, TIME),
    row("sem", &["semana", "semanas", "week", "weeks"], 604_800.0, TIME),
    row("mes", &["mes", "meses", "month", "months"], 2_629_746.0, TIME),
    row("año", &["ano", "anos", "year", "years"], 31_556_952.0, TIME),
    Row { label: "°C", names: &["c", "°c", "ºc", "celsius", "centigrados", "grados centigrados", "grados celsius"], factor: 1.0, offset: 273.15, dim: TEMPERATURE, natural: "" },
    Row { label: "°F", names: &["f", "°f", "ºf", "fahrenheit", "grados fahrenheit"], factor: 5.0 / 9.0, offset: 459.67, dim: TEMPERATURE, natural: "°c" },
    row("K", &["k", "kelvin"], 1.0, TEMPERATURE),
    row("km/h", &["kmh", "kph"], 1.0 / 3.6, SPEED),
    to("kmh", row("mph", &["mph"], 0.447_04, SPEED)),
    to("kmh", row("kn", &["kn", "knot", "knots", "nudo", "nudos"], 1852.0 / 3600.0, SPEED)),
    row("J", &["j", "julio", "julios", "joule", "joules"], 1.0, ENERGY),
    row("kJ", &["kj"], 1e3, ENERGY),
    row("cal", &["cal", "caloria", "calorias", "calorie", "calories"], 4.184, ENERGY),
    row("kcal", &["kcal", "kilocaloria", "kilocalorias"], 4184.0, ENERGY),
    row("Wh", &["wh"], 3600.0, ENERGY),
    row("kWh", &["kwh"], 3.6e6, ENERGY),
    to("kj", row("BTU", &["btu"], 1055.055_852_62, ENERGY)),
    row("W", &["w", "watt", "watts", "vatio", "vatios"], 1.0, POWER),
    row("kW", &["kw", "kilovatio", "kilovatios", "kilowatt", "kilowatts"], 1e3, POWER),
    to("kw", row("hp", &["hp", "caballo", "caballos", "horsepower"], 745.699_871_582, POWER)),
    row("Pa", &["pa", "pascal", "pascales"], 1.0, PRESSURE),
    row("kPa", &["kpa"], 1e3, PRESSURE),
    row("bar", &["bar", "bares"], 1e5, PRESSURE),
    to("bar", row("psi", &["psi"], 6_894.757_293_168, PRESSURE)),
    row("atm", &["atm", "atmosfera", "atmosferas"], 101_325.0, PRESSURE),
];

/// La unidad que se escribe `word`, que puede tener varias palabras. Las monedas en mayúsculas van antes
/// («CUP» no es una taza); las demás, después («libras» pesan).
pub(super) fn find(word: &str, ctx: &Context) -> Option<Unit> {
    if let Some(unit) = data(word).or_else(|| ctx.currency_by_code(word)) {
        return Some(unit);
    }
    let name = plain(word);
    // «k» son miles, y ya se han contado; kelvin es «K».
    if name == "k" && word != "K" {
        return None;
    }
    TABLE
        .iter()
        .find(|row| row.names.contains(&name.as_str()))
        .map(|row| Unit {
            factor: row.factor,
            offset: row.offset,
            dim: row.dim,
            label: label(row.label).to_string(),
            currency: None,
        })
        .or_else(|| ctx.currency_by_name(&name))
}

/// Las tres unidades cuyo símbolo depende del idioma.
fn label(label: &'static str) -> &'static str {
    let spanish = crate::i18n::current_language() == crate::i18n::Language::Es;
    match label {
        "sem" if !spanish => "wk",
        "mes" if !spanish => "mo",
        "año" if !spanish => "yr",
        _ => label,
    }
}

/// A qué se pasa `unit` cuando solo se escribe la cantidad.
pub(super) fn natural(unit: &Unit, ctx: &Context) -> Option<Unit> {
    if unit.dim == MONEY {
        // La de aquí, a dólares; y si aquí son dólares, a euros.
        let other = match unit.currency.as_deref() {
            Some(code) if code != ctx.home_currency => ctx.home_currency,
            Some("USD") => "EUR",
            _ => "USD",
        };
        return ctx.currency_by_code(other);
    }
    let row = TABLE.iter().find(|row| row.label == unit.label && !row.natural.is_empty())?;
    find(row.natural, ctx)
}

/// «MB», «Mb», «MiB», «Mbps», «MBps», «mbit»… En mayúscula la B son bytes y en minúscula, bits, salvo
/// todo en minúsculas: «320 mb» son megabytes y «50 mbps», megabits, que es lo que se quiere decir.
fn data(word: &str) -> Option<Unit> {
    let named = match plain(word).as_str() {
        "byte" | "bytes" => Some("B"),
        "bit" | "bits" => Some("b"),
        "mega" | "megas" | "megabyte" | "megabytes" => Some("MB"),
        "giga" | "gigas" | "gigabyte" | "gigabytes" => Some("GB"),
        "tera" | "teras" | "terabyte" | "terabytes" => Some("TB"),
        "kilobyte" | "kilobytes" => Some("kB"),
        "megabit" | "megabits" | "mbit" => Some("Mb"),
        "gigabit" | "gigabits" | "gbit" => Some("Gb"),
        _ => None,
    };
    let word = named.unwrap_or(word);
    let (amount, rate) = match word.strip_suffix("ps") {
        Some(amount) => (amount, true),
        None => (word, false),
    };
    let lowercase = !word.chars().any(char::is_uppercase);
    let (prefix, bits) = match amount.strip_suffix('B') {
        Some(prefix) => (prefix, false),
        None => (amount.strip_suffix('b')?, !lowercase || rate || amount == "b"),
    };
    let (prefix, step) = match prefix.strip_suffix('i') {
        Some(prefix) if !prefix.is_empty() => (prefix, 1024f64),
        _ => (prefix, 1000f64),
    };
    let (sign, power) = match prefix.to_ascii_lowercase().as_str() {
        "" => ("", 0),
        "k" => ("k", 1),
        "m" => ("M", 2),
        "g" => ("G", 3),
        "t" => ("T", 4),
        "p" => ("P", 5),
        _ => return None,
    };
    Some(Unit {
        factor: step.powi(power) * if bits { 1.0 } else { 8.0 },
        offset: 0.0,
        dim: if rate { DATA_RATE } else { DATA },
        label: format!(
            "{}{}{}{}",
            if step == 1024.0 { sign.to_uppercase() } else { sign.to_string() },
            if step == 1024.0 { "i" } else { "" },
            if bits { "b" } else { "B" },
            if rate { "ps" } else { "" },
        ),
        currency: None,
    })
}

/// Con qué enseñar `amount`, en unidades base, si la cuenta no lo dice.
pub(super) fn best(dim: Dim, amount: f64) -> Option<Unit> {
    let scale = |steps: &[(f64, &'static str)]| {
        let step = steps.iter().find(|(factor, _)| amount.abs() >= *factor).or(steps.last())?;
        Some(Unit { factor: step.0, label: step.1.to_string(), ..Unit::unnamed(dim, None) })
    };
    match dim {
        LENGTH => scale(&[(1e3, "km"), (1.0, "m"), (1e-2, "cm"), (1e-3, "mm")]),
        MASS => scale(&[(1.0, "kg"), (1e-3, "g")]),
        AREA => scale(&[(1e6, "km²"), (1.0, "m²"), (1e-4, "cm²")]),
        VOLUME => scale(&[(1.0, "m³"), (1e-3, "L"), (1e-6, "mL")]),
        SPEED => scale(&[(1.0 / 3.6, "km/h")]),
        DATA => scale(&[(8e12, "TB"), (8e9, "GB"), (8e6, "MB"), (8e3, "kB"), (8.0, "B")]),
        DATA_RATE => scale(&[(1e9, "Gbps"), (1e6, "Mbps"), (1e3, "kbps"), (1.0, "bps")]),
        ENERGY => scale(&[(3.6e6, "kWh"), (3600.0, "Wh"), (1.0, "J")]),
        POWER => scale(&[(1e3, "kW"), (1.0, "W")]),
        PRESSURE => scale(&[(1e5, "bar"), (1.0, "Pa")]),
        _ => None,
    }
}
