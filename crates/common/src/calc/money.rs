//! Monedas y tipos de cambio.
//!
//! Los tipos son los de referencia de los bancos centrales que reúne Frankfurter
//! (<https://frankfurter.dev>), sin clave ni registro. Se baja la tabla entera, así que ni las monedas ni
//! las cantidades que se escriben salen del equipo.

use super::units::{Unit, MONEY};
use super::Context;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

const URL: &str = "https://api.frankfurter.dev/v2/rates?base=USD";
/// Se publican una o pocas veces al día.
const FRESH: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    /// Cuánto vale un dólar en cada moneda, y de qué día es el dato (`AAAA-MM-DD`).
    per_dollar: BTreeMap<String, (f64, String)>,
}

#[derive(Deserialize)]
struct Quote {
    date: String,
    quote: String,
    rate: f64,
}

impl Rates {
    fn parse(json: &[u8]) -> Option<Self> {
        let quotes: Vec<Quote> = serde_json::from_slice(json).ok()?;
        let mut per_dollar: BTreeMap<_, _> = quotes
            .into_iter()
            .filter(|q| q.rate.is_finite() && q.rate > 0.0)
            .map(|q| (q.quote, (q.rate, q.date)))
            .collect();
        let newest = per_dollar.values().map(|(_, date)| date.clone()).max()?;
        per_dollar.insert("USD".into(), (1.0, newest));
        Some(Self { per_dollar })
    }

    pub(super) fn per_dollar(&self, code: &str) -> Option<f64> {
        self.per_dollar.get(code).map(|(rate, _)| *rate)
    }

    /// Día del dato más antiguo de los dos que hacen falta.
    pub(super) fn date(&self, a: &str, b: &str) -> Option<&str> {
        let date = |code: &str| self.per_dollar.get(code).map(|(_, date)| date.as_str());
        date(a).min(date(b))
    }

    /// Los guardados, y si ya toca pedir otros.
    pub fn load() -> (Option<Self>, bool) {
        let path = cache_path();
        let rates = std::fs::read(&path).ok().and_then(|raw| serde_json::from_slice(&raw).ok());
        let age = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok());
        let old = rates.is_none() || age.is_none_or(|age| age > FRESH);
        (rates, old)
    }

    /// Los descarga y los guarda. Bloquea.
    pub fn download() -> Option<Self> {
        let out = Command::new("curl")
            .args(["-sSL", "--fail", "--proto", "=https", "--proto-redir", "=https", "-A", "malus-de"])
            .args(["--connect-timeout", "8", "--max-time", "20", "--max-filesize", "1048576", "--", URL])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let rates = out.status.success().then(|| Self::parse(&out.stdout)).flatten()?;
        let path = cache_path();
        let saved = path.parent().map(std::fs::create_dir_all).transpose().and_then(|_| {
            // Entero o nada: otro lector no puede encontrarlo a medias.
            let part = path.with_extension("part");
            std::fs::write(&part, serde_json::to_vec(&rates).unwrap_or_default())?;
            std::fs::rename(&part, &path)
        });
        if let Err(err) = saved {
            tracing::warn!("No se pudieron guardar los tipos de cambio: {err}");
        }
        Some(rates)
    }

    #[cfg(test)]
    pub(super) fn sample() -> Self {
        let rates = [("MXN", 20.0), ("EUR", 0.8), ("GBP", 0.5), ("JPY", 160.0), ("CUP", 24.0), ("BTC", 0.00001)];
        let mut per_dollar: BTreeMap<String, (f64, String)> =
            rates.iter().map(|(code, rate)| (code.to_string(), (*rate, "2026-12-28".to_string()))).collect();
        per_dollar.insert("USD".into(), (1.0, "2026-12-29".into()));
        Self { per_dollar }
    }
}

fn cache_path() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("malus-de/exchange-rates.json")
}

/// Las que da el servicio, para reconocerlas aunque aún no se haya descargado nada.
const CODES: &str = "AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BHD BIF BMD BND BOB BRL BSD BTN BWP \
    BYN BZD CAD CDF CHF CLP CNH CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB EUR FJD FKP GBP GEL GGP \
    GHS GIP GMD GNF GTQ GYD HKD HNL HTG HUF IDR ILS IMP INR IQD IRR ISK JEP JMD JOD JPY KES KGS KHR KMF KPW \
    KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MYR MZN NAD NGN \
    NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON RSD RUB RWF SAR SBD SCR SDG SEK SGD SHP SLE SOS \
    SRD SSP STN SVC SYP SZL THB TJS TMT TND TOP TRY TTD TWD TZS UAH UGX USD UYU UZS VES VND VUV WST XAF XAG \
    XAU XCD XCG XOF XPF YER ZAR ZMW ZWG BTC ETH LTC XRP ADA DOGE SOL USDT USDC";

/// Las que escritas en minúsculas son antes otra palabra.
const ALSO_WORDS: [&str; 5] = ["ALL", "TOP", "TRY", "SOL", "ADA"];

/// Como se escriben, en minúsculas y sin tildes. Sin código, la de aquí. También van las siglas que se siguen
/// usando sin ser ya las oficiales, como «MXP».
const NAMES: &[(&str, &str)] = &[
    ("$", ""), ("us$", "USD"), ("mx$", "MXN"), ("€", "EUR"), ("£", "GBP"), ("¥", "JPY"), ("₿", "BTC"),
    ("dolar", "USD"), ("dolares", "USD"), ("dollar", "USD"), ("dollars", "USD"), ("us", "USD"), ("dls", "USD"),
    ("dlls", "USD"), ("dll", "USD"), ("dlrs", "USD"), ("buck", "USD"), ("bucks", "USD"),
    ("dolar americano", "USD"), ("dolares americanos", "USD"), ("dolar estadounidense", "USD"),
    ("dolares estadounidenses", "USD"), ("us dollar", "USD"), ("us dollars", "USD"), ("american dollars", "USD"),
    ("dolar canadiense", "CAD"), ("dolares canadienses", "CAD"), ("canadian dollar", "CAD"), ("canadian dollars", "CAD"),
    ("dolar australiano", "AUD"), ("dolares australianos", "AUD"), ("australian dollar", "AUD"), ("australian dollars", "AUD"),
    ("euro", "EUR"), ("euros", "EUR"),
    ("peso", ""), ("pesos", ""), ("mxp", "MXN"), ("mx", "MXN"), ("mex", "MXN"), ("mn", "MXN"), ("moneda nacional", "MXN"),
    ("varo", "MXN"), ("varos", "MXN"), ("peso mexicano", "MXN"), ("pesos mexicanos", "MXN"), ("mexican peso", "MXN"),
    ("mexican pesos", "MXN"), ("peso argentino", "ARS"), ("pesos argentinos", "ARS"), ("peso colombiano", "COP"),
    ("pesos colombianos", "COP"), ("peso chileno", "CLP"), ("pesos chilenos", "CLP"), ("peso uruguayo", "UYU"),
    ("pesos uruguayos", "UYU"), ("peso dominicano", "DOP"), ("pesos dominicanos", "DOP"), ("peso cubano", "CUP"),
    ("pesos cubanos", "CUP"), ("peso filipino", "PHP"), ("pesos filipinos", "PHP"),
    ("libra esterlina", "GBP"), ("libras esterlinas", "GBP"), ("pound sterling", "GBP"), ("pounds sterling", "GBP"),
    ("british pound", "GBP"), ("british pounds", "GBP"), ("quid", "GBP"), ("yen", "JPY"), ("yenes", "JPY"),
    ("yuan", "CNY"), ("yuanes", "CNY"), ("rmb", "CNY"), ("renminbi", "CNY"),
    ("real", "BRL"), ("reales", "BRL"), ("reais", "BRL"), ("franco", "CHF"), ("francos", "CHF"),
    ("franco suizo", "CHF"), ("francos suizos", "CHF"), ("swiss franc", "CHF"), ("swiss francs", "CHF"),
    ("sol", "PEN"), ("soles", "PEN"), ("nuevo sol", "PEN"), ("nuevos soles", "PEN"),
    ("quetzal", "GTQ"), ("quetzales", "GTQ"), ("lempira", "HNL"), ("lempiras", "HNL"), ("cordobas", "NIO"),
    ("colon", "CRC"), ("colones", "CRC"), ("guarani", "PYG"), ("guaranies", "PYG"), ("boliviano", "BOB"),
    ("bolivianos", "BOB"), ("bolivar", "VES"), ("bolivares", "VES"), ("rupia", "INR"), ("rupias", "INR"),
    ("rupee", "INR"), ("rupees", "INR"), ("won", "KRW"), ("wones", "KRW"), ("rublo", "RUB"), ("rublos", "RUB"),
    ("ruble", "RUB"), ("rubles", "RUB"), ("rur", "RUB"), ("lira", "TRY"), ("liras", "TRY"),
    ("lira turca", "TRY"), ("liras turcas", "TRY"), ("corona sueca", "SEK"), ("coronas suecas", "SEK"),
    ("corona noruega", "NOK"), ("coronas noruegas", "NOK"), ("corona danesa", "DKK"), ("coronas danesas", "DKK"),
    ("bitcoin", "BTC"), ("bitcoins", "BTC"), ("ethereum", "ETH"), ("ether", "ETH"),
];

/// Países que escriben «$» o «pesos» para su propia moneda.
const DOLLAR_SIGN: [&str; 10] = ["MXN", "ARS", "CLP", "COP", "UYU", "DOP", "CAD", "AUD", "NZD", "USD"];

/// «usd100»: si `word` es una sigla a la que le puede seguir la cantidad.
pub(super) fn is_code(word: &str) -> bool {
    let code = word.to_ascii_uppercase();
    word.len() == 3 && (code == "MXP" || CODES.split_whitespace().any(|c| c == code))
}

impl Context<'_> {
    pub(super) fn currency_by_code(&self, word: &str) -> Option<Unit> {
        let known = |code: &str| CODES.split_whitespace().any(|c| c == code);
        known(word).then(|| self.currency(word))
    }

    pub(super) fn currency_by_name(&self, name: &str) -> Option<Unit> {
        let code = match NAMES.iter().find(|(n, _)| *n == name) {
            Some(("$", _)) if DOLLAR_SIGN.contains(&self.home_currency) => self.home_currency,
            Some(("$", _)) => "USD",
            Some((_, "")) if DOLLAR_SIGN[..6].contains(&self.home_currency) => self.home_currency,
            Some((_, "")) => "MXN",
            Some((_, code)) => code,
            None => {
                let code = name.to_ascii_uppercase();
                return if ALSO_WORDS.contains(&code.as_str()) { None } else { self.currency_by_code(&code) };
            }
        };
        Some(self.currency(code))
    }

    /// Sin tipo de cambio vale NaN: sirve para sumar dentro de la misma moneda, pero no para cambiarla.
    fn currency(&self, code: &str) -> Unit {
        let per_dollar = self.rates.and_then(|rates| rates.per_dollar(code));
        Unit {
            factor: per_dollar.map_or(f64::NAN, |rate| 1.0 / rate),
            offset: 0.0,
            dim: MONEY,
            label: code.to_string(),
            currency: Some(code.to_string()),
        }
    }
}

/// La moneda del país de `locale` («es_MX.UTF-8»).
pub fn currency_of_locale(locale: &str) -> &'static str {
    let country = locale.split(['.', '@']).next().unwrap_or("").split('_').nth(1).unwrap_or("");
    match country {
        "MX" => "MXN",
        "AR" => "ARS",
        "CO" => "COP",
        "CL" => "CLP",
        "PE" => "PEN",
        "UY" => "UYU",
        "PY" => "PYG",
        "BO" => "BOB",
        "VE" => "VES",
        "CR" => "CRC",
        "GT" => "GTQ",
        "HN" => "HNL",
        "NI" => "NIO",
        "DO" => "DOP",
        "CU" => "CUP",
        "BR" => "BRL",
        "CA" => "CAD",
        "GB" => "GBP",
        "AU" => "AUD",
        "NZ" => "NZD",
        "IN" => "INR",
        "JP" => "JPY",
        "CN" => "CNY",
        "KR" => "KRW",
        "CH" => "CHF",
        "ES" | "FR" | "DE" | "IT" | "PT" | "NL" | "BE" | "AT" | "IE" | "FI" | "GR" => "EUR",
        _ => "USD",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_downloaded_table_is_read_with_the_day_of_each_rate() {
        let json = br#"[{"date":"2026-12-28","base":"USD","quote":"EUR","rate":0.9},
            {"date":"2026-12-29","base":"USD","quote":"MXN","rate":20.0},
            {"date":"2026-12-29","base":"USD","quote":"BAD","rate":0.0}]"#;
        let rates = Rates::parse(json).unwrap();
        assert_eq!(rates.per_dollar("MXN"), Some(20.0));
        assert_eq!(rates.per_dollar("USD"), Some(1.0));
        assert_eq!(rates.per_dollar("BAD"), None);
        assert_eq!(rates.date("EUR", "MXN"), Some("2026-12-28"));
        assert_eq!(Rates::parse(b"[]"), None);
        assert_eq!(Rates::parse(b"<html>"), None);
    }

    #[test]
    fn the_home_currency_comes_from_the_country() {
        assert_eq!(currency_of_locale("es_MX.UTF-8"), "MXN");
        assert_eq!(currency_of_locale("es_ES@euro"), "EUR");
        assert_eq!(currency_of_locale("C.UTF-8"), "USD");
    }
}
