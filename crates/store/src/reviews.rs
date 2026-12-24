//! Valoraciones y reseñas de ODRS, el servicio que usa Software de GNOME.

use crate::appstream::strip_desktop;
use crate::http;
use serde::Deserialize;
use std::collections::HashMap;

const SERVER: &str = "https://odrs.gnome.org/1.0/reviews/api";

/// Lo que admite el servicio.
pub const TITLE_MAX: usize = 70;
pub const TEXT_MAX: usize = 3000;
const TITLE_MIN: usize = 2;
const TEXT_MIN: usize = 15;

/// El servidor. Las pruebas de la interfaz publican en uno propio, nunca en el de verdad.
fn server() -> String {
    #[cfg(feature = "shots")]
    if let Ok(url) = std::env::var("MALUS_STORE_ODRS") {
        return url;
    }
    SERVER.into()
}

/// Votos de cada número de estrellas, de una a cinco.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rating(pub [u32; 5]);

impl Rating {
    pub fn total(&self) -> u32 {
        self.0.iter().sum()
    }

    /// Media de una a cinco estrellas; cero sin votos.
    pub fn average(&self) -> f64 {
        let sum: u32 = self.0.iter().zip(1..).map(|(n, stars)| n * stars).sum();
        if self.total() == 0 { 0.0 } else { f64::from(sum) / f64::from(self.total()) }
    }

    pub fn add(&mut self, other: Rating) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a += b;
        }
    }
}

pub type Ratings = HashMap<String, Rating>;

#[derive(Deserialize)]
struct RawRating {
    star1: u32,
    star2: u32,
    star3: u32,
    star4: u32,
    star5: u32,
}

fn parse_ratings(json: &[u8]) -> Result<Ratings, String> {
    let raw: HashMap<String, RawRating> = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let mut out = Ratings::new();
    for (id, r) in raw {
        // La misma app puntúa con y sin `.desktop`.
        out.entry(strip_desktop(&id)).or_default().add(Rating([r.star1, r.star2, r.star3, r.star4, r.star5]));
    }
    Ok(out)
}

/// Las valoraciones de todas las apps, de como mucho hace un día.
pub fn ratings() -> Ratings {
    crate::charts::cached("ratings.json", &format!("{}/ratings", server()), 86_400)
        .and_then(|json| parse_ratings(&json).ok())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub stars: u8,
    pub title: String,
    pub text: String,
    pub author: String,
    pub date: i64,
    pub locale: String,
    pub version: String,
}

#[derive(Deserialize)]
struct RawReview {
    rating: Option<f64>,
    summary: Option<String>,
    description: Option<String>,
    user_display: Option<String>,
    date_created: Option<f64>,
    locale: Option<String>,
    version: Option<String>,
    reported: Option<i64>,
}

fn parse_reviews(json: &[u8], lang: &str) -> Vec<Review> {
    let raw: Vec<serde_json::Value> = serde_json::from_slice(json).unwrap_or_default();
    let mut list: Vec<Review> = raw
        .into_iter()
        .filter_map(|v| serde_json::from_value::<RawReview>(v).ok())
        .filter(|r| r.reported.unwrap_or(0) < 3)
        .filter_map(|r| {
            let text = r.description.unwrap_or_default().trim().to_string();
            let title = r.summary.unwrap_or_default().trim().to_string();
            (!text.is_empty() || !title.is_empty()).then(|| Review {
                stars: (r.rating.unwrap_or(0.0) / 20.0).round().clamp(1.0, 5.0) as u8,
                title,
                text,
                author: r.user_display.unwrap_or_default().trim().to_string(),
                date: r.date_created.unwrap_or(0.0) as i64,
                locale: r.locale.unwrap_or_default(),
                version: r.version.unwrap_or_default(),
            })
        })
        .collect();
    // Primero las que el usuario puede leer, y dentro de ellas las recientes.
    list.sort_by_key(|r| (!r.locale.starts_with(lang), std::cmp::Reverse(r.date)));
    list
}

/// Las reseñas de una app; las del idioma del usuario, primero.
pub fn reviews(ids: &[String], lang: &str) -> Result<Vec<Review>, String> {
    let mut all = Vec::new();
    let mut error = None;
    for id in ids.iter().filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))) {
        match http::get(&format!("{}/app/{id}", server()), 20) {
            Ok(json) => all.extend(parse_reviews(&json, lang)),
            Err(e) => error = Some(e),
        }
    }
    if let (true, Some(e)) = (all.is_empty(), error) {
        return Err(e);
    }
    all.sort_by_key(|r| (!r.locale.starts_with(lang), std::cmp::Reverse(r.date)));
    all.dedup();
    Ok(all)
}

/// Una reseña por publicar.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub app: String,
    pub version: String,
    pub stars: u8,
    pub title: String,
    pub text: String,
    /// Nombre con el que se firma.
    pub author: String,
    pub locale: String,
}

impl Draft {
    /// Si el servicio la aceptaría.
    pub fn is_ready(&self) -> bool {
        let len = |s: &str| s.trim().chars().count();
        (1..=5).contains(&self.stars)
            && (TITLE_MIN..=TITLE_MAX).contains(&len(&self.title))
            && (TEXT_MIN..=TEXT_MAX).contains(&len(&self.text))
            && len(&self.author) > 0
    }
}

/// Nombre de la distribución («Fedora Linux»), que acompaña a cada reseña.
fn distro() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    release.lines().find_map(|l| l.strip_prefix("NAME=")).map_or_else(|| "Linux".into(), |v| v.trim_matches('"').to_string())
}

/// Identifica al usuario en este equipo sin decir quién es: el servicio lo pide para que nadie opine
/// dos veces de la misma app.
fn user_hash() -> String {
    let machine = std::fs::read_to_string("/etc/machine-id").unwrap_or_default();
    let text = format!("malus-de-store[{}:{}]", glib::user_name().to_string_lossy(), machine.trim());
    glib::compute_checksum_for_string(glib::ChecksumType::Sha1, &text).map_or_else(String::new, |s| s.to_string())
}

/// Publica una reseña.
pub fn submit(draft: &Draft) -> Result<(), String> {
    submit_with(draft, &user_hash(), &distro(), |path, json| http::post(&format!("{}/{path}", server()), json))
}

fn submit_with(draft: &Draft, user: &str, distro: &str, post: impl Fn(&str, &str) -> Result<Vec<u8>, String>) -> Result<(), String> {
    if !draft.is_ready() {
        return Err("reseña incompleta".into());
    }
    let version = if draft.version.is_empty() { "unknown" } else { &draft.version };
    // Para publicar hace falta la llave que el servidor da al leer las reseñas de esa app.
    let ask = serde_json::json!({
        "user_hash": user, "app_id": draft.app, "locale": draft.locale, "distro": distro,
        "version": version, "limit": 1, "karma": -50,
    });
    let reply = post("fetch", &ask.to_string())?;
    let list: serde_json::Value = serde_json::from_slice(&reply).map_err(|_| "respuesta no válida".to_string())?;
    let Some(key) = list.as_array().into_iter().flatten().find_map(|r| r["user_skey"].as_str()) else {
        return Err(message(&list).unwrap_or_else(|| "el servicio no admite la reseña".into()));
    };
    let review = serde_json::json!({
        "user_hash": user, "user_skey": key, "app_id": draft.app, "locale": draft.locale, "distro": distro,
        "version": version, "user_display": draft.author.trim(), "summary": draft.title.trim(),
        "description": draft.text.trim(), "rating": u32::from(draft.stars) * 20,
    });
    let reply = post("submit", &review.to_string())?;
    let reply: serde_json::Value = serde_json::from_slice(&reply).map_err(|_| "respuesta no válida".to_string())?;
    if reply["success"].as_bool() == Some(true) { Ok(()) } else { Err(message(&reply).unwrap_or_else(|| "respuesta no válida".into())) }
}

fn message(reply: &serde_json::Value) -> Option<String> {
    reply["msg"].as_str().filter(|m| !m.is_empty()).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratings_with_and_without_desktop_are_one() {
        let r = parse_ratings(br#"{"a.desktop":{"star0":9,"star1":0,"star2":0,"star3":0,"star4":1,"star5":1,"total":2},"a":{"star0":0,"star1":2,"star2":0,"star3":0,"star4":0,"star5":0,"total":2}}"#).unwrap();
        assert_eq!(r["a"], Rating([2, 0, 0, 1, 1]));
        assert_eq!(r["a"].average(), 2.75);
        assert_eq!(Rating::default().average(), 0.0);
    }

    #[test]
    fn reviews_in_the_language_of_the_user_go_first() {
        let r = parse_reviews(
            br#"[{"rating":80,"summary":"Good","description":"x","date_created":300.0,"locale":"en_US"},
                 {"rating":100,"summary":"Bien","description":null,"date_created":100,"locale":"es_MX","user_display":" Ana "},
                 {"rating":20,"summary":"spam","description":"x","reported":9},{"rating":60}]"#,
            "es",
        );
        assert_eq!(r.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Bien", "Good"]);
        assert_eq!((r[0].stars, r[1].stars, r[0].author.as_str()), (5, 4, "Ana"));
    }

    #[test]
    fn a_review_is_sent_with_the_key_of_the_server() {
        let draft = Draft { app: "a.b".into(), stars: 4, title: " Bien ".into(), text: "Va de maravilla en mi equipo".into(), author: "Ana".into(), locale: "es_MX".into(), ..Default::default() };
        assert!(draft.is_ready());
        let sent = std::cell::RefCell::new(Vec::new());
        let reply = |last: &'static str| {
            let sent = &sent;
            move |path: &str, json: &str| {
                sent.borrow_mut().push((path.to_string(), serde_json::from_str::<serde_json::Value>(json).unwrap()));
                Ok(if path == "fetch" { br#"[{"score":0,"app_id":"a.b","user_skey":"llave"}]"#.to_vec() } else { last.as_bytes().to_vec() })
            }
        };
        assert_eq!(submit_with(&draft, "yo", "Fedora", reply(r#"{"success":true}"#)), Ok(()));
        let (path, json) = sent.borrow()[1].clone();
        assert_eq!((path.as_str(), json["user_skey"].as_str(), json["rating"].as_u64()), ("submit", Some("llave"), Some(80)));
        assert_eq!((json["summary"].as_str(), json["version"].as_str()), (Some("Bien"), Some("unknown")));
        assert_eq!(submit_with(&draft, "yo", "Fedora", reply(r#"{"success":false,"msg":"ya opinaste"}"#)), Err("ya opinaste".into()));
        assert!(submit_with(&draft, "yo", "Fedora", |_, _| Ok(br#"{"success":false,"msg":"no"}"#.to_vec())).is_err_and(|e| e == "no"));
        // Incompleta no llega a salir.
        let short = Draft { text: "corto".into(), ..draft };
        assert!(!short.is_ready() && submit_with(&short, "yo", "x", |_, _| panic!()).is_err());
    }
}
