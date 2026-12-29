use crate::gist::Gist;
use malus_de_common::config::{NotificationAlertStyle, NotificationGrouping, NotificationPreviewMode};
use std::collections::HashMap;
use std::path::PathBuf;
use zbus::zvariant::{Structure, Value};

pub const MAX_HISTORY_RECORDS: usize = 60;
pub const DEFAULT_BANNER_TIMEOUT_MS: u64 = 6_000;
pub const MIN_BANNER_TIMEOUT_MS: u64 = 1_500;
pub const MAX_BANNER_TIMEOUT_MS: u64 = 30_000;
pub const MAX_VISIBLE_ACTIONS: usize = 3;
/// Acción con la que una app (KDE, Chromium, Telegram…) pide un campo de respuesta rápida.
pub const INLINE_REPLY_ACTION: &str = "inline-reply";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationAction {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationImage {
    Path(PathBuf),
    RawRgba {
        width: i32,
        height: i32,
        rowstride: i32,
        has_alpha: bool,
        data: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
pub struct NotificationRecord {
    pub id: u32,
    pub group_key: String,
    pub desktop_entry: String,
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
    pub has_default_action: bool,
    pub image: Option<NotificationImage>,
    /// Cuándo llegó (segundos Unix).
    pub received_at: i64,
    /// Texto de ejemplo del campo de respuesta rápida.
    pub reply_placeholder: Option<String>,
    pub silenced_by_focus: bool,
    pub urgency: u8,
    /// La lista pregunta en ella si seguir recibiendo avisos de su app.
    pub asks_to_keep: bool,
    /// Nombre con el que Ajustes guarda las reglas de la app ([`NotificationsConfig::rule_name`]).
    ///
    /// [`NotificationsConfig::rule_name`]: malus_de_common::config::NotificationsConfig::rule_name
    pub rule_name: String,
    /// Lo escribe una persona.
    pub is_message: bool,
    /// La conversación o el sitio web del que viene.
    pub thread: Option<String>,
    /// Se puede enseñar en la pantalla bloqueada.
    pub on_lock_screen: bool,
    /// Lo que se lee en su lugar, con los resúmenes activados.
    pub gist: Option<Gist>,
}

/// La conversación o el sitio del que viene un aviso: los navegadores ponen el sitio delante del texto.
pub fn thread_of(summary: &str, body: &str, is_message: bool) -> Option<String> {
    let site = split_subtitle(body).0.filter(|s| s.contains('.') && !s.contains(char::is_whitespace));
    site.or_else(|| is_message.then(|| summary.trim().to_string()).filter(|s| !s.is_empty()))
}

impl NotificationRecord {
    pub fn rule_name(&self) -> &str {
        &self.rule_name
    }

    /// La app, como se le dice a quien la usa.
    pub fn shown_name(&self) -> &str {
        [self.app_name.trim(), self.desktop_entry.trim()]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or(malus_de_common::i18n::t("notifications.default_app_system"))
    }

    /// El grupo en el que va con esa manera de juntarlos.
    pub fn group_for(&self, grouping: NotificationGrouping) -> String {
        let app = notification_group_key(&self.desktop_entry, &self.app_name, &self.app_icon);
        match (grouping, &self.thread) {
            (NotificationGrouping::Off, _) => format!("{app}\n#{}", self.id),
            (NotificationGrouping::Automatic, Some(thread)) => format!("{app}\n{thread}"),
            _ => app,
        }
    }

    /// Deja solo de qué app es.
    pub fn hide_content(&mut self) {
        self.summary.clear();
        self.body = malus_de_common::i18n::t("notifications.hidden_preview_body").to_string();
        self.actions.clear();
        self.image = None;
        self.reply_placeholder = None;
    }

    /// La pregunta ocupa el sitio del cajón: no cabe si ya hay respuesta o varias acciones, y no
    /// tiene sentido en un aviso urgente.
    pub fn can_ask_to_keep(&self) -> bool {
        self.urgency < 2
            && self.actions.len() < 2
            && self.actions.iter().all(|a| a.key != INLINE_REPLY_ACTION)
    }
}

#[cfg(test)]
impl NotificationRecord {
    pub fn sample(id: u32, app: &str, summary: &str) -> Self {
        Self {
            id,
            group_key: notification_group_key("", app, ""),
            desktop_entry: String::new(),
            app_name: app.to_string(),
            app_icon: String::new(),
            summary: summary.to_string(),
            body: "Cuerpo".to_string(),
            actions: Vec::new(),
            has_default_action: false,
            image: None,
            received_at: 0,
            reply_placeholder: None,
            silenced_by_focus: false,
            urgency: 1,
            asks_to_keep: false,
            rule_name: app.to_string(),
            is_message: false,
            thread: None,
            on_lock_screen: true,
            gist: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NotificationGroup {
    pub group_key: String,
    pub app_name: String,
    pub app_icon: String,
    pub items: Vec<NotificationRecord>,
}

#[derive(Debug, Default)]
pub struct NotificationHistory {
    records: Vec<NotificationRecord>,
}

impl NotificationHistory {
    pub fn push(&mut self, record: NotificationRecord) {
        self.records.retain(|r| r.id != record.id);
        self.records.insert(0, record);
        if self.records.len() > MAX_HISTORY_RECORDS {
            self.records.truncate(MAX_HISTORY_RECORDS);
        }
    }

    pub fn get(&self, id: u32) -> Option<&NotificationRecord> {
        self.records.iter().find(|r| r.id == id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.records.len();
        self.records.retain(|r| r.id != id);
        self.records.len() != before
    }

    /// Quita todos los de una app y dice cuáles eran.
    pub fn remove_app(&mut self, rule_name: &str) -> Vec<u32> {
        let ids = self.records.iter().filter(|r| r.rule_name == rule_name).map(|r| r.id).collect();
        self.records.retain(|r| r.rule_name != rule_name);
        ids
    }

    pub fn records(&self) -> &[NotificationRecord] {
        &self.records
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

}

/// Agrupa los avisos por `group_key` preservando el orden por actividad más reciente en cada grupo.
pub fn grouped(records: impl IntoIterator<Item = NotificationRecord>) -> Vec<NotificationGroup> {
    let mut groups: Vec<NotificationGroup> = Vec::new();
    for rec in records {
        match groups.iter_mut().find(|g| g.group_key == rec.group_key) {
            Some(known) => known.items.push(rec),
            None => groups.push(NotificationGroup {
                group_key: rec.group_key.clone(),
                app_name: rec.shown_name().to_string(),
                app_icon: rec.app_icon.clone(),
                items: vec![rec],
            }),
        }
    }
    groups
}

pub fn notification_group_key(desktop_entry: &str, app_name: &str, app_icon: &str) -> String {
    for raw in [desktop_entry, app_name, app_icon] {
        let cleaned = raw
            .trim()
            .strip_prefix("application://")
            .unwrap_or(raw.trim())
            .trim_end_matches(".desktop")
            .trim()
            .to_ascii_lowercase();
        if !cleaned.is_empty() && !cleaned.starts_with('/') {
            return cleaned;
        }
    }
    "system".to_string()
}

/// Extrae pares `(key, label)` de `actions` (org.freedesktop.Notifications),
/// omitiendo la clave `"default"` que se ejecuta al hacer clic sobre la tarjeta.
pub fn parse_notification_actions(raw_actions: &[String]) -> Vec<NotificationAction> {
    let mut out = Vec::new();
    for pair in raw_actions.chunks(2) {
        if pair.len() < 2 {
            break;
        }
        let key = pair[0].trim();
        let label = pair[1].trim();
        if key.is_empty() || key == "default" || label.is_empty() {
            continue;
        }
        let full = out.len() >= MAX_VISIBLE_ACTIONS && key != INLINE_REPLY_ACTION;
        if !full && !out.iter().any(|a: &NotificationAction| a.key == key) {
            out.push(NotificationAction {
                key: key.to_string(),
                label: label.to_string(),
            });
        }
    }
    out
}

/// Calcula el tiempo de auto-cierre efectivo de una notificación según la especificación
/// `org.freedesktop.Notifications` y el estilo configurado por el usuario.
///
/// - `Alerts` o `expire_timeout == 0` -> `None` (persistente hasta interacción).
/// - `expire_timeout > 0` -> acotado entre `1500 ms` y `30000 ms`.
/// - `expire_timeout < 0` (`-1`, default del servidor) -> `6000 ms`, salvo en uno urgente, que se queda.
pub fn resolve_expire_timeout_ms(
    expire_timeout: i32,
    style: NotificationAlertStyle,
    urgent: bool,
) -> Option<u64> {
    if style != NotificationAlertStyle::Banners || expire_timeout == 0 || (urgent && expire_timeout < 0) {
        return None;
    }
    if expire_timeout > 0 {
        Some((expire_timeout as u64).clamp(MIN_BANNER_TIMEOUT_MS, MAX_BANNER_TIMEOUT_MS))
    } else {
        Some(DEFAULT_BANNER_TIMEOUT_MS)
    }
}

pub fn should_hide_preview(mode: NotificationPreviewMode, session_locked: bool) -> bool {
    match mode {
        NotificationPreviewMode::Always => false,
        NotificationPreviewMode::WhenUnlocked => session_locked,
        NotificationPreviewMode::Never => true,
    }
}

pub fn format_current_hhmm() -> String {
    glib::DateTime::now_local()
        .and_then(|dt| dt.format("%H:%M"))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| malus_de_common::i18n::t("notifications.time_now").to_string())
}

/// Antigüedad de una notificación como la escribe macOS: nada durante el primer minuto, «Hace 5 min»,
/// «Hace 2 h», «Ayer, 11:10», «Hace 3 días» y, pasada una semana, la fecha.
pub fn relative_time(received_at: i64, now: Option<&glib::DateTime>) -> Option<String> {
    use malus_de_common::i18n::{t, tf};
    let now = now?;
    let then = glib::DateTime::from_unix_local(received_at).ok()?;
    let secs = (now.to_unix() - received_at).max(0);
    let midnight = |d: &glib::DateTime| {
        glib::DateTime::from_local(d.year(), d.month(), d.day_of_month(), 0, 0, 0.0).ok()
    };
    // Redondeado: entre dos medianoches puede haber 23 o 25 horas.
    let days = (midnight(now)?.to_unix() - midnight(&then)?.to_unix() + 43_200) / 86_400;
    let count = |key: &str, n: i64| tf(key, &[("n", &n.to_string())]);
    let clock = || {
        let h24 = malus_de_common::config::MenuBarConfig::load().clock_24h;
        then.format(if h24 { "%H:%M" } else { "%-I:%M %P" }).ok().map(|s| s.to_string())
    };
    match days {
        _ if secs < 60 => None,
        _ if secs < 3600 => Some(count("notifications.minutes_ago", secs / 60)),
        i64::MIN..=0 => clock(),
        1 => Some(tf("notifications.yesterday_at", &[("time", &clock()?)])),
        2..=6 => Some(count("notifications.days_ago", days)),
        _ => then.format(t("notifications.date_format")).ok().map(|s| s.to_string()),
    }
}

/// Separa el subtítulo del cuerpo. Los navegadores mandan «sitio.com», una línea en blanco y el
/// texto: macOS pone esa primera línea en negrita bajo el título.
pub fn split_subtitle(body: &str) -> (Option<String>, String) {
    let body = body.trim();
    if let Some((first, rest)) = body.split_once('\n') {
        let blank = rest.trim_start_matches([' ', '\t', '\r']).starts_with('\n');
        let (first, rest) = (first.trim(), rest.trim());
        if blank && !rest.is_empty() && first.chars().count() <= 60 {
            return (Some(first.to_string()), rest.to_string());
        }
    }
    (None, body.to_string())
}

fn value_as_i32(v: &Value<'_>) -> Option<i32> {
    i32::try_from(v)
        .ok()
        .or_else(|| u32::try_from(v).ok().and_then(|n| i32::try_from(n).ok()))
}

fn value_as_bool(v: &Value<'_>) -> Option<bool> {
    bool::try_from(v).ok()
}

fn parse_image_data_struct(val: &Value<'_>) -> Option<NotificationImage> {
    let s = <&Structure<'_>>::try_from(val).ok()?;
    let fields = s.fields();
    if fields.len() < 7 {
        return None;
    }
    let width = value_as_i32(&fields[0])?;
    let height = value_as_i32(&fields[1])?;
    let rowstride = value_as_i32(&fields[2])?;
    let has_alpha = value_as_bool(&fields[3])?;
    let bits_per_sample = value_as_i32(&fields[4])?;
    let channels = value_as_i32(&fields[5])?;
    let bytes: Vec<u8> = match &fields[6] {
        Value::Array(arr) => arr
            .iter()
            .map(|item| u8::try_from(item).ok())
            .collect::<Option<Vec<u8>>>()?,
        _ => return None,
    };

    if width <= 0
        || height <= 0
        || width > 2048
        || height > 2048
        || bits_per_sample != 8
        || rowstride <= 0
    {
        return None;
    }
    let expected_channels = if has_alpha { 4 } else { 3 };
    if channels != expected_channels {
        return None;
    }
    let min_row_bytes = (width as usize).checked_mul(channels as usize)?;
    if (rowstride as usize) < min_row_bytes {
        return None;
    }
    let min_total = (rowstride as usize)
        .checked_mul((height - 1) as usize)?
        .checked_add(min_row_bytes)?;
    if bytes.len() < min_total {
        return None;
    }

    Some(NotificationImage::RawRgba {
        width,
        height,
        rowstride,
        has_alpha,
        data: bytes,
    })
}

/// Extrae una imagen/miniatura desde los *hints* estándar de `org.freedesktop.Notifications`
/// (`image-data`, `image_data`, `image-path`, `image_path` o `icon_data`).
pub fn extract_hint_image(hints: &HashMap<String, Value<'_>>) -> Option<NotificationImage> {
    for key in ["image-data", "image_data"] {
        if let Some(val) = hints.get(key) {
            if let Some(img) = parse_image_data_struct(val) {
                return Some(img);
            }
        }
    }
    for key in ["image-path", "image_path"] {
        if let Some(val) = hints.get(key) {
            if let Ok(raw) = <&str>::try_from(val) {
                let cleaned = raw.trim().strip_prefix("file://").unwrap_or(raw.trim());
                if !cleaned.is_empty() {
                    let path = PathBuf::from(cleaned);
                    if path.is_file() {
                        return Some(NotificationImage::Path(path));
                    }
                }
            }
        }
    }
    if let Some(val) = hints.get("icon_data") {
        if let Some(img) = parse_image_data_struct(val) {
            return Some(img);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(id: u32, app: &str, summary: &str, silenced: bool) -> NotificationRecord {
        NotificationRecord { silenced_by_focus: silenced, ..NotificationRecord::sample(id, app, summary) }
    }

    #[test]
    fn groups_notifications_by_app_and_deduplicates_replaced_ids() {
        let mut hist = NotificationHistory::default();
        hist.push(sample_record(1, "Telegram", "Hola 1", false));
        hist.push(sample_record(2, "Firefox", "Descarga lista", false));
        hist.push(sample_record(3, "Telegram", "Hola 2", true));
        // Reemplazo del id 1
        hist.push(sample_record(1, "Telegram", "Hola 1 editado", false));

        assert_eq!(hist.len(), 3);
        let groups = grouped(hist.records().iter().cloned());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].group_key, "telegram");
        assert_eq!(groups[0].items.len(), 2);
        assert_eq!(groups[0].items[0].summary, "Hola 1 editado");
        assert_eq!(groups[0].items[1].summary, "Hola 2");
        assert!(groups[0].items[1].silenced_by_focus);
        assert_eq!(groups[1].group_key, "firefox");
        assert_eq!(groups[1].items.len(), 1);

        assert_eq!(hist.remove_app("Telegram"), [1, 3]);
        assert_eq!(hist.len(), 1);
        hist.clear();
        assert!(hist.is_empty());
    }

    #[test]
    fn parses_actions_excluding_default_and_caps_count() {
        let raw = vec![
            "default".to_string(),
            "Abrir".to_string(),
            "reply".to_string(),
            "Responder".to_string(),
            "mark_read".to_string(),
            "Marcar leído".to_string(),
            "archive".to_string(),
            "Archivar".to_string(),
            "extra".to_string(),
            "Extra".to_string(),
        ];
        let actions = parse_notification_actions(&raw);
        assert_eq!(actions.len(), MAX_VISIBLE_ACTIONS);
        assert_eq!(actions[0].key, "reply");
        assert_eq!(actions[0].label, "Responder");
        assert_eq!(actions[1].key, "mark_read");
        assert_eq!(actions[2].key, "archive");
    }

    #[test]
    fn inline_reply_survives_even_after_three_actions() {
        let raw: Vec<String> =
            ["a", "A", "b", "B", "c", "C", "d", "D", INLINE_REPLY_ACTION, "Responder"]
                .map(str::to_string)
                .to_vec();
        let keys: Vec<String> =
            parse_notification_actions(&raw).into_iter().map(|a| a.key).collect();
        assert_eq!(keys, ["a", "b", "c", INLINE_REPLY_ACTION]);
    }

    #[test]
    fn relative_time_follows_calendar_days() {
        let now = glib::DateTime::from_local(2026, 12, 21, 9, 0, 0.0).unwrap();
        let ago = |secs: i64| relative_time(now.to_unix() - secs, Some(&now));
        assert_eq!(ago(20), None);
        assert!(ago(150).unwrap().contains('2'));
        assert_eq!(ago(59 * 60), Some(ago(59 * 60 + 30).unwrap()));
        // Pasada una hora, la hora a la que llegó.
        assert!(ago(3 * 3600).unwrap().contains("6:00"));
        // Hace 11 horas pero ya era ayer.
        assert!(ago(11 * 3600).unwrap().contains("10:00") || ago(11 * 3600).unwrap().contains("22:00"));
        assert!(ago(3 * 86_400).unwrap().contains('3'));
        assert!(ago(30 * 86_400).unwrap().contains("21"));
        // Un reloj que se atrasa no da tiempos negativos.
        assert_eq!(ago(-500), None);
    }

    #[test]
    fn browser_origin_becomes_the_subtitle() {
        assert_eq!(
            split_subtitle("camera-test.com\n\nIf you can see this"),
            (Some("camera-test.com".into()), "If you can see this".into())
        );
        assert_eq!(split_subtitle("Hola\nqué tal"), (None, "Hola\nqué tal".into()));
        assert_eq!(split_subtitle("Solo una línea\n\n"), (None, "Solo una línea".into()));
    }

    #[test]
    fn resolves_expire_timeout_and_when_unlocked_privacy() {
        assert_eq!(
            resolve_expire_timeout_ms(-1, NotificationAlertStyle::Banners, false),
            Some(DEFAULT_BANNER_TIMEOUT_MS)
        );
        assert_eq!(
            resolve_expire_timeout_ms(0, NotificationAlertStyle::Banners, false),
            None
        );
        assert_eq!(
            resolve_expire_timeout_ms(500, NotificationAlertStyle::Banners, false),
            Some(MIN_BANNER_TIMEOUT_MS)
        );
        assert_eq!(
            resolve_expire_timeout_ms(12_000, NotificationAlertStyle::Banners, false),
            Some(12_000)
        );
        assert_eq!(
            resolve_expire_timeout_ms(90_000, NotificationAlertStyle::Banners, false),
            Some(MAX_BANNER_TIMEOUT_MS)
        );
        assert_eq!(
            resolve_expire_timeout_ms(5_000, NotificationAlertStyle::Alerts, false),
            None
        );

        assert!(!should_hide_preview(NotificationPreviewMode::Always, true));
        assert!(!should_hide_preview(
            NotificationPreviewMode::WhenUnlocked,
            false
        ));
        assert!(should_hide_preview(
            NotificationPreviewMode::WhenUnlocked,
            true
        ));
        assert!(should_hide_preview(NotificationPreviewMode::Never, false));
    }

    #[test]
    fn extracts_raw_rgba_image_data_hint() {
        let pixels: Vec<u8> = vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        let raw_struct = Value::from((2i32, 2i32, 8i32, true, 8i32, 4i32, pixels.clone()));
        let mut hints = HashMap::new();
        hints.insert("image-data".to_string(), raw_struct);

        let img = extract_hint_image(&hints).expect("debe parsear image-data válido");
        assert_eq!(
            img,
            NotificationImage::RawRgba {
                width: 2,
                height: 2,
                rowstride: 8,
                has_alpha: true,
                data: pixels,
            }
        );
    }
}
