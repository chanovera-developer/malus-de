//! Modelo de datos de Contactos: tarjetas, listas, listas inteligentes, ajustes, duplicados y deshacer.

use crate::countries::{self, AddressLayout};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

/// Campos opcionales que se pueden añadir a una tarjeta o a la plantilla.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    PhoneticName,
    Prefix,
    MiddleName,
    Suffix,
    Nickname,
    PhoneticCompany,
    JobTitle,
    Department,
    MaidenName,
    Phone,
    Email,
    Pronouns,
    Url,
    Birthday,
    LunarBirthday,
    Date,
    VerificationCode,
    Relation,
    InstantMessage,
    Twitter,
    SocialProfile,
    Address,
    Ringtone,
    TextTone,
}

impl FieldKind {
    /// Orden exacto del submenú «Agregar campo» de macOS Contactos.
    pub const ALL_MENU: &'static [FieldKind] = &[
        FieldKind::PhoneticName,
        FieldKind::Prefix,
        FieldKind::MiddleName,
        FieldKind::Suffix,
        FieldKind::Nickname,
        FieldKind::PhoneticCompany,
        FieldKind::JobTitle,
        FieldKind::Department,
        FieldKind::MaidenName,
        FieldKind::Phone,
        FieldKind::Email,
        FieldKind::Pronouns,
        FieldKind::Url,
        FieldKind::Birthday,
        FieldKind::LunarBirthday,
        FieldKind::Date,
        FieldKind::VerificationCode,
        FieldKind::Relation,
        FieldKind::InstantMessage,
        FieldKind::Twitter,
        FieldKind::SocialProfile,
        FieldKind::Address,
    ];

    pub const fn i18n_key(self) -> &'static str {
        match self {
            FieldKind::PhoneticName => "contacts.field_phonetic_name",
            FieldKind::Prefix => "contacts.field_prefix",
            FieldKind::MiddleName => "contacts.field_middle_name",
            FieldKind::Suffix => "contacts.field_suffix",
            FieldKind::Nickname => "contacts.field_nickname",
            FieldKind::PhoneticCompany => "contacts.field_phonetic_company",
            FieldKind::JobTitle => "contacts.field_job_title",
            FieldKind::Department => "contacts.field_department",
            FieldKind::MaidenName => "contacts.field_maiden_name",
            FieldKind::Phone => "contacts.field_phone",
            FieldKind::Email => "contacts.field_email",
            FieldKind::Pronouns => "contacts.field_pronouns",
            FieldKind::Url => "contacts.field_url",
            FieldKind::Birthday => "contacts.field_birthday",
            FieldKind::LunarBirthday => "contacts.field_lunar_birthday",
            FieldKind::Date => "contacts.field_date",
            FieldKind::VerificationCode => "contacts.field_verification_code",
            FieldKind::Relation => "contacts.field_relation",
            FieldKind::InstantMessage => "contacts.field_im",
            FieldKind::Twitter => "contacts.field_twitter",
            FieldKind::SocialProfile => "contacts.field_social_profile",
            FieldKind::Address => "contacts.field_address",
            FieldKind::Ringtone => "contacts.field_ringtone",
            FieldKind::TextTone => "contacts.field_text_tone",
        }
    }

    /// `true` para campos de cabecera (nombre/empresa) que aparecen junto al avatar.
    pub const fn is_header_field(self) -> bool {
        matches!(
            self,
            FieldKind::PhoneticName
                | FieldKind::Prefix
                | FieldKind::MiddleName
                | FieldKind::Suffix
                | FieldKind::Nickname
                | FieldKind::PhoneticCompany
                | FieldKind::JobTitle
                | FieldKind::Department
                | FieldKind::MaidenName
        )
    }

    /// `true` para campos multivalor que permiten duplicar fila con el botón verde `+`.
    pub const fn is_repeatable(self) -> bool {
        matches!(
            self,
            FieldKind::Phone
                | FieldKind::Email
                | FieldKind::Url
                | FieldKind::Date
                | FieldKind::Relation
                | FieldKind::InstantMessage
                | FieldKind::Twitter
                | FieldKind::SocialProfile
                | FieldKind::Address
        )
    }

    /// Etiqueta predeterminada de cada campo en la plantilla.
    pub const fn default_label(self) -> &'static str {
        match self {
            FieldKind::Phone => "celular",
            FieldKind::Email => "casa",
            FieldKind::Url => "página web",
            FieldKind::Date => "aniversario",
            FieldKind::Relation => "madre",
            FieldKind::InstantMessage => "casa",
            FieldKind::Twitter => "Twitter",
            FieldKind::SocialProfile => "trabajo",
            FieldKind::Address => "casa",
            _ => "",
        }
    }
}

/// Entrada etiquetada simple (teléfono, correo, URL, fecha, relación).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LabeledValue {
    pub label: String,
    pub value: String,
}

impl LabeledValue {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// Entrada de mensajería instantánea o perfil social.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ServiceHandle {
    pub label: String,
    pub service: String,
    pub username: String,
}

impl ServiceHandle {
    pub fn new(
        label: impl Into<String>,
        service: impl Into<String>,
        username: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            service: service.into(),
            username: username.into(),
        }
    }
}

/// Dirección postal estructurada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PostalAddress {
    pub label: String,
    pub street: String,
    pub postal_code: String,
    pub city: String,
    pub state: String,
    pub country: String,
}

impl PostalAddress {
    pub fn is_empty(&self) -> bool {
        self.street.trim().is_empty()
            && self.postal_code.trim().is_empty()
            && self.city.trim().is_empty()
            && self.state.trim().is_empty()
            && self.country.trim().is_empty()
    }

    pub fn formatted(&self) -> String {
        let mut lines = Vec::new();
        if !self.street.trim().is_empty() {
            lines.push(self.street.trim().to_string());
        }
        let mid: Vec<&str> = [self.postal_code.trim(), self.city.trim(), self.state.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if !mid.is_empty() {
            lines.push(mid.join(" "));
        }
        if !self.country.trim().is_empty() {
            lines.push(self.country.trim().to_string());
        }
        lines.join("\n")
    }
}

/// Paleta de degradados del póster del contacto (estilo macOS Tahoe Contactos).
pub const POSTER_PALETTES: &[(&str, [f64; 3], [f64; 3], [f64; 3])] = &[
    // 0: Pizarra → Índigo (predeterminado idéntico al video de referencia)
    ("slate_indigo", [0.514, 0.569, 0.659], [0.396, 0.427, 0.627], [0.278, 0.247, 0.608]),
    // 1: Océano → Azul profundo
    ("ocean", [0.349, 0.545, 0.722], [0.212, 0.408, 0.651], [0.133, 0.251, 0.518]),
    // 2: Salvia → Bosque
    ("sage", [0.439, 0.592, 0.545], [0.267, 0.471, 0.439], [0.153, 0.325, 0.314]),
    // 3: Terracota → Cobre
    ("terracotta", [0.710, 0.506, 0.439], [0.600, 0.341, 0.298], [0.443, 0.200, 0.204]),
    // 4: Ciruela → Violeta
    ("plum", [0.596, 0.478, 0.659], [0.463, 0.310, 0.576], [0.318, 0.176, 0.451]),
    // 5: Grafito → Obsidiana
    ("graphite", [0.459, 0.478, 0.518], [0.310, 0.325, 0.369], [0.188, 0.196, 0.231]),
];

/// Tarjeta completa de un contacto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// Identificador remoto estable (Google `resourceName`, UID de vCard o ID de Graph)
    /// para sincronizar sin duplicar tarjetas ni perder preferencias locales.
    #[serde(default)]
    pub remote_uid: Option<String>,
    #[serde(default)]
    pub is_company: bool,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub middle_name: String,
    #[serde(default)]
    pub last_name: String,
    #[serde(default)]
    pub suffix: String,
    #[serde(default)]
    pub phonetic_first: String,
    #[serde(default)]
    pub phonetic_last: String,
    #[serde(default)]
    pub phonetic_company: String,
    #[serde(default)]
    pub maiden_name: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub job_title: String,
    #[serde(default)]
    pub department: String,
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub phones: Vec<LabeledValue>,
    #[serde(default)]
    pub emails: Vec<LabeledValue>,
    #[serde(default)]
    pub pronouns: String,
    #[serde(default)]
    pub ringtone: String,
    #[serde(default)]
    pub text_tone: String,
    #[serde(default)]
    pub urls: Vec<LabeledValue>,
    #[serde(default)]
    pub birthday: String,
    #[serde(default)]
    pub lunar_birthday: String,
    #[serde(default)]
    pub dates: Vec<LabeledValue>,
    #[serde(default)]
    pub verification_code: String,
    #[serde(default)]
    pub relations: Vec<LabeledValue>,
    #[serde(default)]
    pub ims: Vec<ServiceHandle>,
    #[serde(default)]
    pub socials: Vec<ServiceHandle>,
    #[serde(default)]
    pub addresses: Vec<PostalAddress>,
    #[serde(default)]
    pub notes: String,
    /// Imagen personalizada codificada en PNG/JPEG Base64.
    #[serde(default)]
    pub photo_b64: Option<String>,
    /// Índice dentro de `POSTER_PALETTES` (0 = pizarra/índigo clásico de Tahoe).
    #[serde(default)]
    pub poster_palette: usize,
    #[serde(default)]
    pub is_me: bool,
    #[serde(default)]
    pub allowed_contact: bool,
    #[serde(default)]
    pub blocked: bool,
    #[serde(default)]
    pub other_known: bool,
    #[serde(default)]
    pub show_last_before_first_override: Option<bool>,
    #[serde(default)]
    pub last_import_batch: Option<u64>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
    /// Lo último que mandó el servidor de esta tarjeta ([`synced_fields`]). Un campo que ya no
    /// coincide lo ha cambiado el usuario, y al sincronizar se respeta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_base: Option<serde_json::Value>,
}

/// Campos que son solo de este equipo: la sincronización nunca los toca.
const LOCAL_FIELDS: &[&str] = &[
    "id",
    "account_id",
    "remote_uid",
    "poster_palette",
    "is_me",
    "allowed_contact",
    "blocked",
    "show_last_before_first_override",
    "last_import_batch",
    "created_at",
    "updated_at",
    "remote_base",
];

/// Los campos de una tarjeta que vienen del servidor. De la foto, solo su huella.
fn synced_fields(c: &Contact) -> serde_json::Map<String, serde_json::Value> {
    let Ok(serde_json::Value::Object(mut fields)) = serde_json::to_value(c) else {
        return serde_json::Map::new();
    };
    fields.retain(|k, _| !LOCAL_FIELDS.contains(&k.as_str()));
    if let Some(photo) = &c.photo_b64 {
        // FNV-1a: se guarda en disco, así que no puede cambiar de una versión a otra.
        let hash = photo.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        fields.insert("photo_b64".into(), format!("{hash:016x}").into());
    }
    fields
}

/// Lleva a `existing` lo que manda el servidor, campo por campo, sin pisar los que ha cambiado el
/// usuario.
fn merge_remote(existing: &mut Contact, mut incoming: Contact) {
    let mut server = synced_fields(&incoming);
    let local = synced_fields(existing);
    let base = existing.remote_base.take();
    let edited = |k: &str| {
        base.as_ref().and_then(|b| b.get(k)).is_some_and(|before| local.get(k) != Some(before))
    };
    if incoming.photo_b64.is_none() {
        // Sin foto en la respuesta (o no se pudo bajar): vale la que había.
        incoming.photo_b64.clone_from(&existing.photo_b64);
        if let Some(before) = base.as_ref().and_then(|b| b.get("photo_b64")) {
            server.insert("photo_b64".into(), before.clone());
        }
    }
    if let (Ok(serde_json::Value::Object(mut merged)), Ok(serde_json::Value::Object(mut new))) =
        (serde_json::to_value(&*existing), serde_json::to_value(&incoming))
    {
        for k in server.keys().filter(|k| !edited(k)) {
            if let Some(v) = new.remove(k) {
                merged.insert(k.clone(), v);
            }
        }
        if let Ok(c) = serde_json::from_value::<Contact>(merged.into()) {
            let changed = synced_fields(&c) != local;
            *existing = c;
            if changed {
                existing.updated_at = now_unix();
            }
        }
    }
    existing.remote_base = Some(server.into());
}

impl Default for Contact {
    fn default() -> Self {
        let now = now_unix();
        Self {
            id: new_id("ct"),
            account_id: "local".to_string(),
            remote_uid: None,
            is_company: false,
            prefix: String::new(),
            first_name: String::new(),
            middle_name: String::new(),
            last_name: String::new(),
            suffix: String::new(),
            phonetic_first: String::new(),
            phonetic_last: String::new(),
            phonetic_company: String::new(),
            maiden_name: String::new(),
            nickname: String::new(),
            job_title: String::new(),
            department: String::new(),
            company: String::new(),
            phones: Vec::new(),
            emails: Vec::new(),
            pronouns: String::new(),
            ringtone: "Reflejo".to_string(),
            text_tone: "Nota".to_string(),
            urls: Vec::new(),
            birthday: String::new(),
            lunar_birthday: String::new(),
            dates: Vec::new(),
            verification_code: String::new(),
            relations: Vec::new(),
            ims: Vec::new(),
            socials: Vec::new(),
            addresses: Vec::new(),
            notes: String::new(),
            photo_b64: None,
            poster_palette: 0,
            is_me: false,
            allowed_contact: false,
            blocked: false,
            other_known: false,
            show_last_before_first_override: None,
            last_import_batch: None,
            created_at: now,
            updated_at: now,
            remote_base: None,
        }
    }
}

impl Contact {
    /// Nombre visible principal respetando preferencias globales o por tarjeta.
    pub fn display_name(&self, settings: &ContactsSettings, unnamed_label: &str) -> String {
        if self.is_company && !self.company.trim().is_empty() {
            return self.company.trim().to_string();
        }
        if settings.prefer_nicknames && !self.nickname.trim().is_empty() {
            return self.nickname.trim().to_string();
        }
        let first_before_last = self
            .show_last_before_first_override
            .map(|v| !v)
            .unwrap_or(settings.show_first_before_last);

        let first_parts: Vec<&str> = [
            self.prefix.trim(),
            self.first_name.trim(),
            self.middle_name.trim(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        let last_parts: Vec<&str> = [self.last_name.trim(), self.suffix.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();

        let assembled = if first_before_last {
            [first_parts.join(" "), last_parts.join(" ")]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            [last_parts.join(" "), first_parts.join(" ")]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        };

        if !assembled.is_empty() {
            assembled
        } else if !self.company.trim().is_empty() {
            self.company.trim().to_string()
        } else if let Some(email) = self.emails.iter().find(|e| !e.value.trim().is_empty()) {
            email.value.trim().to_string()
        } else if let Some(phone) = self.phones.iter().find(|p| !p.value.trim().is_empty()) {
            phone.value.trim().to_string()
        } else {
            unnamed_label.to_string()
        }
    }

    /// Nombre corto según `ShortNameFormat`.
    pub fn short_name(&self, settings: &ContactsSettings, unnamed_label: &str) -> String {
        if self.is_company && !self.company.trim().is_empty() {
            return self.company.trim().to_string();
        }
        if settings.prefer_nicknames && !self.nickname.trim().is_empty() {
            return self.nickname.trim().to_string();
        }
        let f = self.first_name.trim();
        let l = self.last_name.trim();
        match settings.short_name_format {
            ShortNameFormat::FullName => self.display_name(settings, unnamed_label),
            ShortNameFormat::FirstAndLastInitial => match (f.is_empty(), l.chars().next()) {
                (false, Some(ch)) => format!("{f} {ch}."),
                (false, None) => f.to_string(),
                (true, Some(_)) => l.to_string(),
                (true, None) => self.display_name(settings, unnamed_label),
            },
            ShortNameFormat::FirstInitialAndLast => match (f.chars().next(), l.is_empty()) {
                (Some(ch), false) => format!("{ch}. {l}"),
                (Some(_), true) => f.to_string(),
                (None, false) => l.to_string(),
                (None, true) => self.display_name(settings, unnamed_label),
            },
            ShortNameFormat::FirstOnly => {
                if !f.is_empty() {
                    f.to_string()
                } else {
                    self.display_name(settings, unnamed_label)
                }
            }
            ShortNameFormat::LastOnly => {
                if !l.is_empty() {
                    l.to_string()
                } else {
                    self.display_name(settings, unnamed_label)
                }
            }
        }
    }

    /// Subtítulo bajo el nombre en el póster (`Cargo • Empresa` o `Empresa`).
    pub fn subtitle(&self) -> String {
        if self.is_company {
            let person = [self.first_name.trim(), self.last_name.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            return person;
        }
        let parts: Vec<&str> = [
            self.job_title.trim(),
            self.department.trim(),
            self.company.trim(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        parts.join(" • ")
    }

    /// Subtítulo compacto para la fila de la lista (empresa o cargo).
    pub fn list_subtitle(&self) -> String {
        if self.is_company {
            return String::new();
        }
        if !self.company.trim().is_empty() {
            self.company.trim().to_string()
        } else if !self.job_title.trim().is_empty() {
            self.job_title.trim().to_string()
        } else {
            String::new()
        }
    }

    /// Iniciales del monograma (1-2 letras en mayúscula), o `None` si no hay nombre (muestra silueta).
    pub fn initials(&self) -> Option<String> {
        let first_char = |s: &str| {
            s.trim()
                .chars()
                .find(|c| c.is_alphabetic())
                .map(|c| c.to_uppercase().to_string())
        };
        if self.is_company {
            let words: Vec<&str> = self.company.split_whitespace().collect();
            if words.len() >= 2 {
                if let (Some(a), Some(b)) = (first_char(words[0]), first_char(words[1])) {
                    return Some(format!("{a}{b}"));
                }
            }
            return first_char(&self.company);
        }
        let f = first_char(&self.first_name);
        let l = first_char(&self.last_name);
        match (f, l) {
            (Some(a), Some(b)) => Some(format!("{a}{b}")),
            (Some(a), None) => {
                // Si el nombre tiene varias palabras, toma las dos primeras iniciales
                let words: Vec<&str> = self.first_name.split_whitespace().collect();
                if words.len() >= 2 {
                    if let Some(b) = first_char(words[1]) {
                        return Some(format!("{a}{b}"));
                    }
                }
                Some(a)
            }
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Clave normalizada de ordenación alfabética.
    pub fn sort_key(&self, settings: &ContactsSettings) -> String {
        let primary = if self.is_company {
            self.company.trim()
        } else if settings.sort_by_last {
            if !self.last_name.trim().is_empty() {
                self.last_name.trim()
            } else if !self.first_name.trim().is_empty() {
                self.first_name.trim()
            } else {
                self.company.trim()
            }
        } else if !self.first_name.trim().is_empty() {
            self.first_name.trim()
        } else if !self.last_name.trim().is_empty() {
            self.last_name.trim()
        } else {
            self.company.trim()
        };

        let secondary = if settings.sort_by_last {
            self.first_name.trim()
        } else {
            self.last_name.trim()
        };
        format!(
            "{} {}",
            fold_diacritics(primary),
            fold_diacritics(secondary)
        )
        .trim()
        .to_string()
    }

    /// Encabezado de sección alfabética (`A`–`Z` o `#`).
    pub fn section_letter(&self, settings: &ContactsSettings) -> char {
        let key = self.sort_key(settings);
        key.chars()
            .next()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or('#')
    }

    /// Devuelve `true` si la tarjeta coincide con la consulta de búsqueda libre.
    pub fn matches_query(&self, query: &str) -> bool {
        let q = fold_diacritics(query);
        if q.is_empty() {
            return true;
        }
        let haystacks = [
            &self.first_name,
            &self.middle_name,
            &self.last_name,
            &self.nickname,
            &self.company,
            &self.job_title,
            &self.department,
            &self.notes,
            &self.pronouns,
            &self.birthday,
        ];
        if haystacks.iter().any(|h| fold_diacritics(h).contains(&q)) {
            return true;
        }
        let full = format!("{} {}", self.first_name, self.last_name);
        if fold_diacritics(&full).contains(&q) {
            return true;
        }
        if self
            .phones
            .iter()
            .any(|p| fold_diacritics(&p.value).contains(&q) || normalize_phone(&p.value).contains(&normalize_phone(query)))
        {
            return true;
        }
        if self
            .emails
            .iter()
            .any(|e| fold_diacritics(&e.value).contains(&q))
        {
            return true;
        }
        if self
            .urls
            .iter()
            .any(|u| fold_diacritics(&u.value).contains(&q))
        {
            return true;
        }
        if self
            .addresses
            .iter()
            .any(|a| fold_diacritics(&a.formatted()).contains(&q))
        {
            return true;
        }
        if self
            .ims
            .iter()
            .chain(self.socials.iter())
            .any(|s| fold_diacritics(&s.username).contains(&q) || fold_diacritics(&s.service).contains(&q))
        {
            return true;
        }
        false
    }

    /// ¿Está completamente vacía (nueva tarjeta sin rellenar)?
    pub fn is_blank(&self) -> bool {
        self.first_name.trim().is_empty()
            && self.last_name.trim().is_empty()
            && self.company.trim().is_empty()
            && self.nickname.trim().is_empty()
            && self.job_title.trim().is_empty()
            && self.phones.iter().all(|p| p.value.trim().is_empty())
            && self.emails.iter().all(|e| e.value.trim().is_empty())
            && self.urls.iter().all(|u| u.value.trim().is_empty())
            && self.addresses.iter().all(PostalAddress::is_empty)
            && self.notes.trim().is_empty()
            && self.photo_b64.is_none()
    }

    /// Elimina filas vacías de colecciones antes de guardar.
    pub fn prune_empty_entries(&mut self) {
        self.phones.retain(|p| !p.value.trim().is_empty());
        self.emails.retain(|e| !e.value.trim().is_empty());
        self.urls.retain(|u| !u.value.trim().is_empty());
        self.dates.retain(|d| !d.value.trim().is_empty());
        self.relations.retain(|r| !r.value.trim().is_empty());
        self.ims.retain(|m| !m.username.trim().is_empty());
        self.socials.retain(|s| !s.username.trim().is_empty());
        self.addresses.retain(|a| !a.is_empty());
    }

    /// Fusiona los campos no vacíos de `other` dentro de `self` (para «Buscar duplicados...» / «Asociar»).
    pub fn merge_from(&mut self, other: &Contact) {
        macro_rules! fill_if_empty {
            ($field:ident) => {
                if self.$field.trim().is_empty() && !other.$field.trim().is_empty() {
                    self.$field = other.$field.clone();
                }
            };
        }
        fill_if_empty!(prefix);
        fill_if_empty!(first_name);
        fill_if_empty!(middle_name);
        fill_if_empty!(last_name);
        fill_if_empty!(suffix);
        fill_if_empty!(phonetic_first);
        fill_if_empty!(phonetic_last);
        fill_if_empty!(phonetic_company);
        fill_if_empty!(maiden_name);
        fill_if_empty!(nickname);
        fill_if_empty!(job_title);
        fill_if_empty!(department);
        fill_if_empty!(company);
        fill_if_empty!(pronouns);
        fill_if_empty!(birthday);
        fill_if_empty!(lunar_birthday);
        fill_if_empty!(verification_code);

        if self.photo_b64.is_none() && other.photo_b64.is_some() {
            self.photo_b64 = other.photo_b64.clone();
        }
        for p in &other.phones {
            let norm = normalize_phone(&p.value);
            if !norm.is_empty() && !self.phones.iter().any(|x| normalize_phone(&x.value) == norm) {
                self.phones.push(p.clone());
            }
        }
        for e in &other.emails {
            let low = e.value.trim().to_lowercase();
            if !low.is_empty() && !self.emails.iter().any(|x| x.value.trim().to_lowercase() == low) {
                self.emails.push(e.clone());
            }
        }
        for u in &other.urls {
            let low = u.value.trim().to_lowercase();
            if !low.is_empty() && !self.urls.iter().any(|x| x.value.trim().to_lowercase() == low) {
                self.urls.push(u.clone());
            }
        }
        for a in &other.addresses {
            if !a.is_empty() && !self.addresses.iter().any(|x| x.formatted() == a.formatted()) {
                self.addresses.push(a.clone());
            }
        }
        for m in &other.ims {
            if !m.username.trim().is_empty()
                && !self
                    .ims
                    .iter()
                    .any(|x| x.username.eq_ignore_ascii_case(&m.username) && x.service.eq_ignore_ascii_case(&m.service))
            {
                self.ims.push(m.clone());
            }
        }
        for s in &other.socials {
            if !s.username.trim().is_empty()
                && !self
                    .socials
                    .iter()
                    .any(|x| x.username.eq_ignore_ascii_case(&s.username) && x.service.eq_ignore_ascii_case(&s.service))
            {
                self.socials.push(s.clone());
            }
        }
        if !other.notes.trim().is_empty() {
            if self.notes.trim().is_empty() {
                self.notes = other.notes.clone();
            } else if !self.notes.contains(other.notes.trim()) {
                self.notes.push_str("\n\n");
                self.notes.push_str(other.notes.trim());
            }
        }
        self.is_me |= other.is_me;
        self.allowed_contact |= other.allowed_contact;
        self.updated_at = now_unix();
    }
}

/// Lista manual de contactos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactList {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub member_ids: Vec<String>,
}

impl ContactList {
    pub fn new(name: impl Into<String>, member_ids: Vec<String>) -> Self {
        Self {
            id: new_id("lst"),
            name: name.into(),
            member_ids,
        }
    }
}

/// Campo evaluable en una lista inteligente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartField {
    AnyField,
    FirstName,
    LastName,
    Company,
    Email,
    Phone,
    City,
    Country,
    Notes,
    Birthday,
}

impl SmartField {
    pub const ALL: &'static [SmartField] = &[
        SmartField::AnyField,
        SmartField::FirstName,
        SmartField::LastName,
        SmartField::Company,
        SmartField::Email,
        SmartField::Phone,
        SmartField::City,
        SmartField::Country,
        SmartField::Notes,
        SmartField::Birthday,
    ];

    pub const fn i18n_key(self) -> &'static str {
        match self {
            SmartField::AnyField => "contacts.smart_any",
            SmartField::FirstName => "contacts.smart_first_name",
            SmartField::LastName => "contacts.smart_last_name",
            SmartField::Company => "contacts.smart_company",
            SmartField::Email => "contacts.smart_email",
            SmartField::Phone => "contacts.smart_phone",
            SmartField::City => "contacts.smart_city",
            SmartField::Country => "contacts.smart_country",
            SmartField::Notes => "contacts.smart_notes",
            SmartField::Birthday => "contacts.smart_birthday",
        }
    }
}

/// Operador de una regla de lista inteligente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartOp {
    Contains,
    NotContains,
    Equals,
    StartsWith,
    IsSet,
    IsNotSet,
}

impl SmartOp {
    pub const ALL: &'static [SmartOp] = &[
        SmartOp::Contains,
        SmartOp::NotContains,
        SmartOp::Equals,
        SmartOp::StartsWith,
        SmartOp::IsSet,
        SmartOp::IsNotSet,
    ];

    pub const fn i18n_key(self) -> &'static str {
        match self {
            SmartOp::Contains => "contacts.op_contains",
            SmartOp::NotContains => "contacts.op_not_contains",
            SmartOp::Equals => "contacts.op_equals",
            SmartOp::StartsWith => "contacts.op_starts_with",
            SmartOp::IsSet => "contacts.op_is_set",
            SmartOp::IsNotSet => "contacts.op_is_not_set",
        }
    }

    pub const fn needs_value(self) -> bool {
        !matches!(self, SmartOp::IsSet | SmartOp::IsNotSet)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartRule {
    pub field: SmartField,
    pub op: SmartOp,
    #[serde(default)]
    pub value: String,
}

impl SmartRule {
    pub fn matches(&self, c: &Contact) -> bool {
        let candidates: Vec<String> = match self.field {
            SmartField::AnyField => {
                let mut v = vec![
                    c.first_name.clone(),
                    c.last_name.clone(),
                    c.company.clone(),
                    c.job_title.clone(),
                    c.nickname.clone(),
                    c.notes.clone(),
                    c.birthday.clone(),
                ];
                v.extend(c.phones.iter().map(|p| p.value.clone()));
                v.extend(c.emails.iter().map(|e| e.value.clone()));
                v.extend(c.addresses.iter().map(PostalAddress::formatted));
                v
            }
            SmartField::FirstName => vec![c.first_name.clone()],
            SmartField::LastName => vec![c.last_name.clone()],
            SmartField::Company => vec![c.company.clone()],
            SmartField::Email => c.emails.iter().map(|e| e.value.clone()).collect(),
            SmartField::Phone => c.phones.iter().map(|p| p.value.clone()).collect(),
            SmartField::City => c.addresses.iter().map(|a| a.city.clone()).collect(),
            SmartField::Country => c.addresses.iter().map(|a| a.country.clone()).collect(),
            SmartField::Notes => vec![c.notes.clone()],
            SmartField::Birthday => vec![c.birthday.clone()],
        };
        let non_empty: Vec<String> = candidates
            .into_iter()
            .map(|s| fold_diacritics(&s))
            .filter(|s| !s.is_empty())
            .collect();
        let needle = fold_diacritics(&self.value);
        match self.op {
            SmartOp::IsSet => !non_empty.is_empty(),
            SmartOp::IsNotSet => non_empty.is_empty(),
            SmartOp::Contains => !needle.is_empty() && non_empty.iter().any(|s| s.contains(&needle)),
            SmartOp::NotContains => needle.is_empty() || non_empty.iter().all(|s| !s.contains(&needle)),
            SmartOp::Equals => !needle.is_empty() && non_empty.iter().any(|s| s == &needle),
            SmartOp::StartsWith => !needle.is_empty() && non_empty.iter().any(|s| s.starts_with(&needle)),
        }
    }
}

/// Lista inteligente con reglas dinámicas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartList {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub match_all: bool,
    #[serde(default)]
    pub rules: Vec<SmartRule>,
}

impl SmartList {
    pub fn matches(&self, c: &Contact) -> bool {
        if self.rules.is_empty() {
            return true;
        }
        if self.match_all {
            self.rules.iter().all(|r| r.matches(c))
        } else {
            self.rules.iter().any(|r| r.matches(c))
        }
    }
}

/// Formato de nombre corto (Ajustes › General).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ShortNameFormat {
    FullName,
    FirstAndLastInitial,
    FirstInitialAndLast,
    #[default]
    FirstOnly,
    LastOnly,
}

impl ShortNameFormat {
    pub const ALL: &'static [ShortNameFormat] = &[
        ShortNameFormat::FullName,
        ShortNameFormat::FirstAndLastInitial,
        ShortNameFormat::FirstInitialAndLast,
        ShortNameFormat::FirstOnly,
        ShortNameFormat::LastOnly,
    ];
}

/// Cuenta configurada (local o CardDAV/GOA descubierta).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactsAccount {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub username: String,
    pub enabled: bool,
    pub fetch_interval: String,
}

impl ContactsAccount {
    /// Segundos entre dos sincronizaciones. «Automáticamente» es cada cuarto de hora.
    pub fn fetch_seconds(&self) -> u64 {
        60 * match self.fetch_interval.as_str() {
            "Cada minuto" => 1,
            "Cada 5 minutos" => 5,
            "Cada 30 minutos" => 30,
            "Cada hora" => 60,
            _ => 15,
        }
    }

    /// Si toca sincronizarla: está activa, es de un servidor y su última vez (`last`, en segundos
    /// Unix) queda lejos. Un reloj que ha retrocedido no la deja esperando.
    pub fn is_due(&self, last: Option<u64>, now: u64) -> bool {
        self.enabled && self.id != "local" && last.is_none_or(|t| now < t || now - t >= self.fetch_seconds())
    }

    pub fn local_default() -> Self {
        Self {
            id: "local".to_string(),
            name: "En mi equipo".to_string(),
            kind: "Local".to_string(),
            username: std::env::var("USER").unwrap_or_else(|_| "usuario".to_string()),
            enabled: true,
            fetch_interval: "Automáticamente".to_string(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_address_country() -> String {
    "México".to_string()
}

fn default_account_id() -> String {
    "local".to_string()
}

fn default_vcard_encoding() -> String {
    "UTF-8".to_string()
}

fn default_template_fields() -> Vec<FieldKind> {
    vec![
        FieldKind::Phone,
        FieldKind::Email,
        FieldKind::Pronouns,
        FieldKind::Url,
        FieldKind::Birthday,
        FieldKind::InstantMessage,
        FieldKind::Address,
    ]
}

/// Preferencias globales de Contactos (pestañas General, Cuentas, Plantilla y vCard).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactsSettings {
    #[serde(default = "default_true")]
    pub show_first_before_last: bool,
    #[serde(default = "default_true")]
    pub sort_by_last: bool,
    #[serde(default)]
    pub short_name_format: ShortNameFormat,
    #[serde(default = "default_true")]
    pub prefer_nicknames: bool,
    #[serde(default = "default_true")]
    pub show_suggestions: bool,
    #[serde(default = "default_address_country")]
    pub address_country: String,
    #[serde(default = "default_account_id")]
    pub default_account: String,
    #[serde(default = "default_true")]
    pub vcard_version_3: bool,
    #[serde(default = "default_vcard_encoding")]
    pub vcard_21_encoding: String,
    #[serde(default)]
    pub private_me_card: bool,
    #[serde(default = "default_true")]
    pub export_notes_vcard: bool,
    #[serde(default = "default_true")]
    pub export_photos_vcard: bool,
    #[serde(default = "default_template_fields")]
    pub template_fields: Vec<FieldKind>,
    #[serde(default)]
    pub template_labels: Vec<String>,
    #[serde(default)]
    pub template_services: Vec<String>,
    /// Formato de dirección (país) de cada fila Dirección; vacío, el de `address_country`.
    #[serde(default)]
    pub template_countries: Vec<String>,
    #[serde(default = "default_true")]
    pub show_sidebar: bool,
    #[serde(default)]
    pub show_last_import: bool,
}

impl Default for ContactsSettings {
    fn default() -> Self {
        Self {
            show_first_before_last: true,
            sort_by_last: true,
            short_name_format: ShortNameFormat::FirstOnly,
            prefer_nicknames: true,
            show_suggestions: true,
            address_country: default_address_country(),
            default_account: default_account_id(),
            vcard_version_3: true,
            vcard_21_encoding: default_vcard_encoding(),
            private_me_card: false,
            export_notes_vcard: true,
            export_photos_vcard: true,
            template_fields: default_template_fields(),
            template_labels: Vec::new(),
            template_services: Vec::new(),
            template_countries: Vec::new(),
            show_sidebar: true,
            show_last_import: false,
        }
    }
}

impl ContactsSettings {
    fn sync_template_meta_len(&mut self) {
        let len = self.template_fields.len();
        self.template_labels.resize(len, String::new());
        self.template_services.resize(len, String::new());
        self.template_countries.resize(len, String::new());
    }

    pub fn template_label_at(&self, idx: usize) -> String {
        if let Some(lbl) = self.template_labels.get(idx).filter(|s| !s.is_empty()) {
            return lbl.clone();
        }
        self.template_fields
            .get(idx)
            .map(|k| k.default_label().to_string())
            .unwrap_or_default()
    }

    pub fn set_template_label_at(&mut self, idx: usize, label: String) {
        if idx < self.template_fields.len() {
            self.sync_template_meta_len();
            self.template_labels[idx] = label;
        }
    }

    pub fn template_service_at(&self, idx: usize) -> String {
        if let Some(svc) = self.template_services.get(idx).filter(|s| !s.is_empty()) {
            return svc.clone();
        }
        match self.template_fields.get(idx) {
            Some(FieldKind::Twitter) => "Twitter".to_string(),
            Some(FieldKind::SocialProfile) => "LinkedIn".to_string(),
            _ => "Jabber".to_string(),
        }
    }

    pub fn set_template_service_at(&mut self, idx: usize, service: String) {
        if idx < self.template_fields.len() {
            self.sync_template_meta_len();
            self.template_services[idx] = service;
        }
    }

    /// País que da el orden de los campos a la dirección de la fila `idx`.
    pub fn template_country_at(&self, idx: usize) -> &str {
        self.template_countries.get(idx).filter(|s| !s.is_empty()).unwrap_or(&self.address_country)
    }

    pub fn set_template_country_at(&mut self, idx: usize, country: String) {
        if idx < self.template_fields.len() {
            self.sync_template_meta_len();
            self.template_countries[idx] = country;
        }
    }

    /// Orden de los campos de la dirección número `nth` de una tarjeta: el de su país si se
    /// reconoce; si no, el de la fila Dirección `nth` de la plantilla o el general.
    pub fn address_layout(&self, nth: usize, country: &str) -> AddressLayout {
        if let Some(known) = countries::find(country) {
            return known.layout;
        }
        let row = self
            .template_fields
            .iter()
            .enumerate()
            .filter(|(_, k)| **k == FieldKind::Address)
            .map(|(i, _)| i)
            .nth(nth);
        countries::layout_of(row.map_or(self.address_country.as_str(), |i| self.template_country_at(i)))
    }

    pub fn add_template_field(&mut self, kind: FieldKind) {
        if self.template_fields.contains(&kind) {
            return;
        }
        self.sync_template_meta_len();
        self.template_fields.push(kind);
        self.template_labels.push(String::new());
        self.template_services.push(String::new());
        self.template_countries.push(String::new());
    }

    pub fn insert_template_field_after(&mut self, idx: usize, kind: FieldKind) {
        self.sync_template_meta_len();
        let next_label = match kind {
            FieldKind::Phone => {
                let used: HashSet<String> = self
                    .template_fields
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| **k == FieldKind::Phone)
                    .map(|(i, _)| self.template_label_at(i))
                    .collect();
                ["celular", "casa", "trabajo", "iPhone", "principal", "otro"]
                    .into_iter()
                    .find(|cand| !used.contains(*cand))
                    .unwrap_or("otro")
                    .to_string()
            }
            FieldKind::Email | FieldKind::Address | FieldKind::InstantMessage => {
                let used: HashSet<String> = self
                    .template_fields
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| **k == kind)
                    .map(|(i, _)| self.template_label_at(i))
                    .collect();
                ["casa", "trabajo", "otro"]
                    .into_iter()
                    .find(|cand| !used.contains(*cand))
                    .unwrap_or("otro")
                    .to_string()
            }
            FieldKind::Url => {
                let used: HashSet<String> = self
                    .template_fields
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| **k == FieldKind::Url)
                    .map(|(i, _)| self.template_label_at(i))
                    .collect();
                ["página web", "casa", "trabajo", "otro"]
                    .into_iter()
                    .find(|cand| !used.contains(*cand))
                    .unwrap_or("otro")
                    .to_string()
            }
            _ => kind.default_label().to_string(),
        };
        let pos = (idx + 1).min(self.template_fields.len());
        self.template_fields.insert(pos, kind);
        self.template_labels.insert(pos, next_label);
        self.template_services.insert(pos, String::new());
        self.template_countries.insert(pos, String::new());
    }

    pub fn remove_template_field_at(&mut self, idx: usize) {
        if idx < self.template_fields.len() {
            self.sync_template_meta_len();
            self.template_fields.remove(idx);
            self.template_labels.remove(idx);
            self.template_services.remove(idx);
            self.template_countries.remove(idx);
        }
    }
}

/// Estado persistible completo de la libreta de Contactos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ContactsBook {
    #[serde(default)]
    pub contacts: Vec<Contact>,
    #[serde(default)]
    pub lists: Vec<ContactList>,
    #[serde(default)]
    pub smart_lists: Vec<SmartList>,
    #[serde(default)]
    pub accounts: Vec<ContactsAccount>,
    #[serde(default)]
    pub settings: ContactsSettings,
    #[serde(default)]
    pub last_import_batch: Option<u64>,
    /// Tarjetas de cuentas en línea que el usuario ha borrado aquí (cuenta e identificador
    /// remoto): siguen en el servidor, y sin esto volverían en la siguiente sincronización.
    #[serde(default)]
    pub deleted_remote: HashSet<(String, String)>,
}

/// Filtro activo seleccionado en la barra lateral de listas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarFilter {
    All,
    Account(String),
    OtherKnown,
    List(String),
    SmartList(String),
    LastImport,
}

/// Grupo de duplicados detectados por nombre completo, correo o teléfono.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub reason: String,
    pub contact_ids: Vec<String>,
}

impl ContactsBook {
    pub fn ensure_accounts(&mut self) {
        if self.accounts.is_empty() {
            self.accounts.push(ContactsAccount::local_default());
        }
    }

    pub fn contact(&self, id: &str) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.id == id)
    }

    pub fn contact_mut(&mut self, id: &str) -> Option<&mut Contact> {
        self.contacts.iter_mut().find(|c| c.id == id)
    }

    pub fn me_card(&self) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.is_me)
    }

    pub fn set_me_card(&mut self, id: &str) {
        for c in &mut self.contacts {
            c.is_me = c.id == id;
        }
    }

    /// Filtra y ordena los contactos visibles según lista seleccionada y búsqueda libre.
    pub fn visible_contacts(&self, filter: &SidebarFilter, query: &str) -> Vec<&Contact> {
        let mut out: Vec<&Contact> = self
            .contacts
            .iter()
            .filter(|c| match filter {
                SidebarFilter::All => true,
                SidebarFilter::Account(acc) => {
                    !c.other_known
                        && (c.account_id == *acc || (acc == "local" && c.account_id.is_empty()))
                }
                SidebarFilter::OtherKnown => c.other_known,
                SidebarFilter::List(list_id) => self
                    .lists
                    .iter()
                    .find(|l| l.id == *list_id)
                    .is_some_and(|l| l.member_ids.iter().any(|m| m == &c.id)),
                SidebarFilter::SmartList(smart_id) => self
                    .smart_lists
                    .iter()
                    .find(|s| s.id == *smart_id)
                    .is_some_and(|s| s.matches(c)),
                SidebarFilter::LastImport => {
                    self.last_import_batch.is_some()
                        && c.last_import_batch == self.last_import_batch
                }
            })
            .filter(|c| c.matches_query(query))
            .collect();

        out.sort_by(|a, b| {
            let ka = a.sort_key(&self.settings);
            let kb = b.sort_key(&self.settings);
            ka.cmp(&kb).then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    /// Detecta grupos de tarjetas duplicadas (mismo nombre completo, mismo correo o mismo teléfono).
    pub fn find_duplicates(&self) -> Vec<DuplicateGroup> {
        let mut by_key: HashMap<String, Vec<String>> = HashMap::new();
        for c in &self.contacts {
            let name_key = fold_diacritics(&format!("{} {}", c.first_name, c.last_name));
            if name_key.len() >= 3 {
                by_key
                    .entry(format!("name:{name_key}"))
                    .or_default()
                    .push(c.id.clone());
            }
            for e in &c.emails {
                let low = e.value.trim().to_lowercase();
                if !low.is_empty() {
                    by_key
                        .entry(format!("email:{low}"))
                        .or_default()
                        .push(c.id.clone());
                }
            }
            for p in &c.phones {
                let norm = normalize_phone(&p.value);
                if norm.len() >= 7 {
                    by_key
                        .entry(format!("phone:{norm}"))
                        .or_default()
                        .push(c.id.clone());
                }
            }
        }

        let mut seen_sets: HashSet<Vec<String>> = HashSet::new();
        let mut groups = Vec::new();
        for (key, mut ids) in by_key {
            ids.sort();
            ids.dedup();
            if ids.len() >= 2 && seen_sets.insert(ids.clone()) {
                let reason = key
                    .split_once(':')
                    .map(|(_, v)| v.to_string())
                    .unwrap_or(key);
                groups.push(DuplicateGroup {
                    reason,
                    contact_ids: ids,
                });
            }
        }
        groups.sort_by(|a, b| a.reason.cmp(&b.reason));
        groups
    }

    /// Fusiona los contactos indicados en el primero y borra los duplicados restantes.
    pub fn merge_contacts(&mut self, ids: &[String]) -> Option<String> {
        if ids.len() < 2 {
            return ids.first().cloned();
        }
        let primary_id = ids[0].clone();
        let others: Vec<Contact> = ids[1..]
            .iter()
            .filter_map(|id| self.contact(id).cloned())
            .collect();
        if let Some(primary) = self.contact_mut(&primary_id) {
            for o in &others {
                primary.merge_from(o);
            }
        } else {
            return None;
        }
        let remove_set: HashSet<&str> = ids[1..].iter().map(String::as_str).collect();
        self.remember_deleted(|c| remove_set.contains(c.id.as_str()));
        self.contacts.retain(|c| !remove_set.contains(c.id.as_str()));
        for list in &mut self.lists {
            let had_other = list
                .member_ids
                .iter()
                .any(|m| remove_set.contains(m.as_str()));
            list.member_ids.retain(|m| !remove_set.contains(m.as_str()));
            if had_other && !list.member_ids.contains(&primary_id) {
                list.member_ids.push(primary_id.clone());
            }
        }
        Some(primary_id)
    }

    /// Elimina una tarjeta y la retira de todas las listas manuales.
    pub fn remove_contact(&mut self, id: &str) -> bool {
        self.remember_deleted(|c| c.id == id);
        self.drop_contact(id)
    }

    /// Apunta como borradas por el usuario las tarjetas en línea que cumplen `which`.
    fn remember_deleted(&mut self, which: impl Fn(&Contact) -> bool) {
        let gone = self.contacts.iter().filter(|c| which(c));
        let keys: Vec<_> = gone.filter_map(|c| Some((c.account_id.clone(), c.remote_uid.clone()?))).collect();
        self.deleted_remote.extend(keys);
    }

    fn drop_contact(&mut self, id: &str) -> bool {
        let before = self.contacts.len();
        self.contacts.retain(|c| c.id != id);
        for list in &mut self.lists {
            list.member_ids.retain(|m| m != id);
        }
        self.contacts.len() != before
    }

    /// Reconcilia las tarjetas descargadas de una cuenta remota (`account_id`) preservando
    /// tarjetas locales, metadatos propios (`id`, `poster_palette`, `blocked`…) y lo editado aquí.
    /// Con `complete`, `fetched` es la libreta entera y lo que falte en ella se retira.
    pub fn merge_remote_account_contacts(
        &mut self,
        account_id: &str,
        fetched: Vec<Contact>,
        complete: bool,
    ) -> usize {
        let mut seen_uids: HashSet<String> = HashSet::new();
        let mut updated_or_added = 0usize;

        for mut incoming in fetched {
            incoming.account_id = account_id.to_string();
            let Some(uid) = incoming.remote_uid.clone() else {
                continue;
            };
            seen_uids.insert(uid.clone());
            if self.deleted_remote.contains(&(account_id.to_string(), uid.clone())) {
                continue;
            }

            if let Some(existing) = self
                .contacts
                .iter_mut()
                .find(|c| c.account_id == account_id && c.remote_uid.as_deref() == Some(uid.as_str()))
            {
                merge_remote(existing, incoming);
                updated_or_added += 1;
            } else {
                incoming.remote_base = Some(synced_fields(&incoming).into());
                self.contacts.push(incoming);
                updated_or_added += 1;
            }
        }

        if !complete {
            return updated_or_added;
        }
        // Retirar tarjetas remotas de esta cuenta que ya no existen en el servidor
        let removed_ids: Vec<String> = self
            .contacts
            .iter()
            .filter(|c| {
                c.account_id == account_id
                    && c.remote_uid
                        .as_deref()
                        .is_some_and(|u| !seen_uids.contains(u))
            })
            .map(|c| c.id.clone())
            .collect();
        for rid in removed_ids {
            self.drop_contact(&rid);
        }

        updated_or_added
    }
}

/// Pila de deshacer / rehacer sobre snapshots de `ContactsBook`.
#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<(String, ContactsBook)>,
    redo: Vec<(String, ContactsBook)>,
}

impl UndoStack {
    const LIMIT: usize = 40;

    pub fn push(&mut self, label: impl Into<String>, snapshot: ContactsBook) {
        self.undo.push((label.into(), snapshot));
        if self.undo.len() > Self::LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(l, _)| l.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(l, _)| l.as_str())
    }

    pub fn undo(&mut self, current: ContactsBook) -> Option<ContactsBook> {
        let (label, prev) = self.undo.pop()?;
        self.redo.push((label, current));
        Some(prev)
    }

    pub fn redo(&mut self, current: ContactsBook) -> Option<ContactsBook> {
        let (label, next) = self.redo.pop()?;
        self.undo.push((label, current));
        Some(next)
    }
}

/// Normaliza acentos comunes para ordenación y búsqueda insensible a tildes.
pub fn fold_diacritics(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

pub fn normalize_phone(raw: &str) -> String {
    raw.chars().filter(|c| c.is_ascii_digit()).collect()
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{ns:x}-{seq}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_by_last_or_first_and_folds_accents() {
        let mut book = ContactsBook::default();
        let mut c1 = Contact::default();
        c1.first_name = "Élderes".into();
        c1.last_name = "Zapata".into();

        let mut c2 = Contact::default();
        c2.first_name = "Angélica".into();
        c2.last_name = "Alvarado".into();

        book.contacts.push(c1);
        book.contacts.push(c2);

        book.settings.sort_by_last = true;
        let vis = book.visible_contacts(&SidebarFilter::All, "");
        assert_eq!(vis[0].last_name, "Alvarado");
        assert_eq!(vis[0].section_letter(&book.settings), 'A');

        book.settings.sort_by_last = false;
        let vis = book.visible_contacts(&SidebarFilter::All, "");
        assert_eq!(vis[0].first_name, "Angélica");
        assert_eq!(vis[1].section_letter(&book.settings), 'E');
    }

    #[test]
    fn detects_and_merges_duplicates() {
        let mut book = ContactsBook::default();
        let mut a = Contact::default();
        a.first_name = "Ana".into();
        a.last_name = "López".into();
        a.phones.push(LabeledValue::new("celular", "+52 55 1234 5678"));

        let mut b = Contact::default();
        b.first_name = "Ana".into();
        b.last_name = "Lopez".into();
        b.emails.push(LabeledValue::new("casa", "ana@ejemplo.com"));

        book.contacts.push(a);
        book.contacts.push(b);

        let dups = book.find_duplicates();
        assert_eq!(dups.len(), 1);
        let merged_id = book.merge_contacts(&dups[0].contact_ids).unwrap();
        assert_eq!(book.contacts.len(), 1);
        let merged = book.contact(&merged_id).unwrap();
        assert_eq!(merged.phones.len(), 1);
        assert_eq!(merged.emails.len(), 1);
    }

    fn remote(uid: &str, name: &str, company: &str) -> Contact {
        Contact { remote_uid: Some(uid.into()), first_name: name.into(), company: company.into(), ..Default::default() }
    }

    #[test]
    fn a_sync_keeps_what_the_user_edited() {
        let mut book = ContactsBook::default();
        let mut first = remote("u1", "Ana", "Vieja");
        first.photo_b64 = Some("foto".into());
        book.merge_remote_account_contacts("goa:1", vec![first], true);
        let id = book.contacts[0].id.clone();
        book.contacts[0].first_name = "Anita".into();
        book.contacts[0].notes = "amiga".into();
        book.contacts[0].blocked = true;

        // El servidor cambia la empresa: llega. El nombre y las notas son del usuario: se quedan,
        // también la segunda vez.
        for _ in 0..2 {
            book.merge_remote_account_contacts("goa:1", vec![remote("u1", "Ana", "Nueva")], true);
            let c = &book.contacts[0];
            assert_eq!((c.first_name.as_str(), c.company.as_str(), c.notes.as_str()), ("Anita", "Nueva", "amiga"));
            assert!(c.blocked && c.id == id && c.photo_b64.as_deref() == Some("foto"));
        }
        // Y tras guardar y volver a cargar.
        let mut book: ContactsBook = serde_json::from_str(&serde_json::to_string(&book).unwrap()).unwrap();
        let before = book.clone();
        book.merge_remote_account_contacts("goa:1", vec![remote("u1", "Ana", "Nueva")], true);
        assert_eq!(book, before, "sin cambios en el servidor no cambia nada");
    }

    #[test]
    fn a_deleted_online_contact_does_not_come_back() {
        let mut book = ContactsBook::default();
        book.merge_remote_account_contacts("goa:1", vec![remote("u1", "Ana", ""), remote("u2", "Beto", "")], true);
        let id = book.contacts[0].id.clone();
        book.remove_contact(&id);
        // Cada uno desaparece por su lado: u1 lo borró el usuario; u2, el servidor.
        book.merge_remote_account_contacts("goa:1", vec![remote("u1", "Ana", "")], true);
        assert!(book.contacts.is_empty());
        book.merge_remote_account_contacts("goa:1", vec![remote("u1", "Ana", ""), remote("u2", "Beto", "")], true);
        assert_eq!(book.contacts.len(), 1);
        assert_eq!(book.contacts[0].first_name, "Beto");
        // Una respuesta a medias no borra nada.
        book.merge_remote_account_contacts("goa:1", vec![], false);
        assert_eq!(book.contacts.len(), 1);
    }

    #[test]
    fn accounts_are_due_at_their_interval() {
        let mut a = ContactsAccount { id: "goa:1".into(), fetch_interval: "Cada 5 minutos".into(), ..ContactsAccount::local_default() };
        assert!(a.is_due(None, 1000));
        assert!(!a.is_due(Some(1000), 1299));
        assert!(a.is_due(Some(1000), 1300));
        assert!(a.is_due(Some(1000), 900));
        a.enabled = false;
        assert!(!a.is_due(None, 1000));
        assert!(!ContactsAccount::local_default().is_due(None, 1000));
    }

    #[test]
    fn smart_list_evaluates_rules() {
        let mut c = Contact::default();
        c.first_name = "Mateo".into();
        c.company = "Malus".into();
        c.emails.push(LabeledValue::new("trabajo", "mateo@malus.dev"));

        let sl = SmartList {
            id: "s1".into(),
            name: "Equipo Malus".into(),
            match_all: true,
            rules: vec![
                SmartRule {
                    field: SmartField::Company,
                    op: SmartOp::Contains,
                    value: "malus".into(),
                },
                SmartRule {
                    field: SmartField::Email,
                    op: SmartOp::IsSet,
                    value: String::new(),
                },
            ],
        };
        assert!(sl.matches(&c));
    }
}
