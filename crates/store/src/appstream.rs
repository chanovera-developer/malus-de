//! Lector de catálogos AppStream: el XML comprimido que publican los repositorios de Flatpak y las
//! distribuciones, el mismo del que se alimenta Software de GNOME.
//!
//! Se lee en flujo, y de cada texto traducido solo se guarda el del idioma del usuario.

use flate2::bufread::MultiGzDecoder;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use quick_xml::XmlVersion;
use std::io::{BufRead, BufReader};
use std::path::Path;

use crate::text::squash;

/// Notas de versión que se guardan de cada app.
pub(crate) const MAX_RELEASES: usize = 12;

/// Párrafo o punto de lista de una descripción.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Text(String),
    Item(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Icon {
    /// Archivo en la carpeta de iconos del catálogo.
    Cached { name: String, size: u32, scale: u32 },
    Remote { url: String, size: u32, scale: u32 },
    /// Nombre en el tema de iconos.
    Stock(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

/// Una captura de pantalla en sus distintos tamaños.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Screenshot {
    pub caption: String,
    pub images: Vec<Image>,
}

impl Screenshot {
    /// La menor que llega a `width` píxeles o, si ninguna llega, la mayor.
    pub fn at_least(&self, width: u32) -> Option<&Image> {
        self.images
            .iter()
            .filter(|i| i.width >= width)
            .min_by_key(|i| i.width)
            .or_else(|| self.images.iter().max_by_key(|i| i.width))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub timestamp: i64,
    pub notes: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlKind {
    Homepage,
    Help,
    Bugs,
    Donation,
    Source,
    Translate,
}

/// Colores de la marca, en `0xRRGGBB`, para tema claro y oscuro.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Branding {
    pub light: Option<u32>,
    pub dark: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Component {
    pub kind: String,
    /// Sin el `.desktop` final que llevan algunos.
    pub id: String,
    /// Otros identificadores con los que se conoció.
    pub aliases: Vec<String>,
    pub name: String,
    pub summary: String,
    pub description: Vec<Block>,
    pub developer: String,
    pub icons: Vec<Icon>,
    pub categories: Vec<String>,
    /// En el idioma del usuario y en inglés.
    pub keywords: Vec<String>,
    pub screenshots: Vec<Screenshot>,
    pub releases: Vec<Release>,
    pub license: String,
    pub urls: Vec<(UrlKind, String)>,
    /// Edad mínima según su clasificación OARS; `None` si no la declara.
    pub age: Option<u8>,
    pub verified: bool,
    pub branding: Branding,
    pub languages: Vec<String>,
    /// Aplicaciones a las que complementa.
    pub extends: Vec<String>,
    /// Archivo `.desktop` con el que se abre.
    pub launchable: Option<String>,
    /// Referencia de Flatpak: `app/org.gimp.GIMP/x86_64/stable`.
    pub bundle: Option<String>,
    pub package: Option<String>,
}

impl Component {
    pub fn is_app(&self) -> bool {
        matches!(self.kind.as_str(), "desktop" | "desktop-application" | "webapp" | "web-application")
    }

    pub fn is_addon(&self) -> bool {
        self.kind == "addon"
    }
}

/// Idiomas del usuario, del preferido al último.
#[derive(Debug, Clone)]
pub struct Languages(Vec<String>);

impl Languages {
    /// De un nombre de configuración regional: `es_MX.UTF-8` da `es_MX` y `es`.
    pub fn new(locale: &str) -> Self {
        let locale = locale.split(['.', '@']).next().unwrap_or("").replace('-', "_");
        let mut list = Vec::new();
        if !locale.is_empty() && locale != "C" && locale != "POSIX" {
            list.push(locale.clone());
            if let Some((lang, _)) = locale.split_once('_') {
                list.push(lang.to_string());
            }
        }
        Self(list)
    }

    /// Preferencia de un texto con `lang`, menor es mejor. `None`: no interesa.
    pub(crate) fn rank(&self, lang: Option<&str>) -> Option<usize> {
        let Some(lang) = lang else { return Some(self.0.len()) };
        let lang = lang.replace('-', "_");
        self.0.iter().position(|l| *l == lang).or_else(|| (lang == "C").then_some(self.0.len()))
    }
}

/// Se queda con la mejor traducción de las que va viendo.
pub(crate) struct Best<T> {
    rank: usize,
    pub value: T,
}

impl<T: Default> Default for Best<T> {
    fn default() -> Self {
        Self { rank: usize::MAX, value: T::default() }
    }
}

impl<T> Best<T> {
    pub fn offer(&mut self, rank: usize, value: T) {
        if rank < self.rank {
            *self = Self { rank, value };
        }
    }
}

struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
}

impl Tag {
    fn new(e: &BytesStart) -> Self {
        let attrs = e
            .attributes()
            .flatten()
            .map(|a| {
                let value = a.normalized_value(XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_default();
                (String::from_utf8_lossy(a.key.as_ref()).into_owned(), value)
            })
            .collect();
        Self { name: String::from_utf8_lossy(e.name().as_ref()).into_owned(), attrs }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn number(&self, key: &str) -> Option<u32> {
        self.get(key)?.parse().ok()
    }
}

enum Node {
    Open(Tag),
    Text(String),
    Close,
}

struct Parser<'a, R> {
    reader: Reader<R>,
    buf: Vec<u8>,
    langs: &'a Languages,
}

type Parsed<T> = Result<T, String>;

impl<R: BufRead> Parser<'_, R> {
    /// Lo siguiente del documento. `None` al acabar.
    fn next(&mut self) -> Parsed<Option<Node>> {
        loop {
            self.buf.clear();
            let node = match self.reader.read_event_into(&mut self.buf).map_err(|e| e.to_string())? {
                Event::Start(e) => Node::Open(Tag::new(&e)),
                Event::End(_) => Node::Close,
                Event::Text(t) => Node::Text(t.decode().map_err(|e| e.to_string())?.into_owned()),
                Event::CData(t) => Node::Text(t.decode().map_err(|e| e.to_string())?.into_owned()),
                Event::GeneralRef(r) => {
                    let text = match r.resolve_char_ref() {
                        Ok(Some(c)) => c.to_string(),
                        _ => {
                            let name = r.decode().map_err(|e| e.to_string())?;
                            quick_xml::escape::resolve_predefined_entity(&name).unwrap_or(" ").to_string()
                        }
                    };
                    Node::Text(text)
                }
                Event::Eof => return Ok(None),
                _ => continue,
            };
            return Ok(Some(node));
        }
    }

    /// Lo siguiente dentro de un elemento abierto. `None` cuando se cierra.
    fn child(&mut self) -> Parsed<Option<Tag>> {
        loop {
            match self.next()? {
                Some(Node::Open(tag)) => return Ok(Some(tag)),
                Some(Node::Text(_)) => {}
                Some(Node::Close) => return Ok(None),
                None => return Err("el catálogo está cortado".into()),
            }
        }
    }

    /// Todo el texto del elemento abierto, también el de sus hijos (`<em>`, `<code>`).
    fn text(&mut self) -> Parsed<String> {
        let mut out = String::new();
        let mut depth = 0;
        loop {
            match self.next()? {
                Some(Node::Text(t)) => out.push_str(&t),
                Some(Node::Open(_)) => depth += 1,
                Some(Node::Close) if depth == 0 => return Ok(squash(&out)),
                Some(Node::Close) => depth -= 1,
                None => return Err("el catálogo está cortado".into()),
            }
        }
    }

    fn skip(&mut self, tag: &Tag) -> Parsed<()> {
        self.buf.clear();
        self.reader
            .read_to_end_into(quick_xml::name::QName(tag.name.as_bytes()), &mut self.buf)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Preferencia del idioma de `tag`; si no interesa, lo salta y devuelve `None`.
    fn wanted(&mut self, tag: &Tag) -> Parsed<Option<usize>> {
        let rank = self.langs.rank(tag.get("xml:lang"));
        if rank.is_none() {
            self.skip(tag)?;
        }
        Ok(rank)
    }

    fn localized(&mut self, tag: &Tag, best: &mut Best<String>) -> Parsed<()> {
        if let Some(rank) = self.wanted(tag)? {
            let text = self.text()?;
            if !text.is_empty() {
                best.offer(rank, text);
            }
        }
        Ok(())
    }

    fn blocks(&mut self) -> Parsed<Vec<Block>> {
        let mut out = Vec::new();
        while let Some(tag) = self.child()? {
            match tag.name.as_str() {
                "p" => {
                    if self.langs.rank(tag.get("xml:lang")) != Some(self.langs.0.len()) {
                        self.skip(&tag)?;
                        continue;
                    }
                    let text = self.text()?;
                    if !text.is_empty() {
                        out.push(Block::Text(text));
                    }
                }
                "ul" | "ol" => {
                    let numbered = tag.name == "ol";
                    let mut n = 0;
                    while let Some(item) = self.child()? {
                        if item.name != "li" || item.get("xml:lang").is_some() {
                            self.skip(&item)?;
                            continue;
                        }
                        let text = self.text()?;
                        if !text.is_empty() {
                            n += 1;
                            out.push(Block::Item(if numbered { format!("{n}. {text}") } else { format!("•  {text}") }));
                        }
                    }
                }
                _ => self.skip(&tag)?,
            }
        }
        Ok(out)
    }

    fn list(&mut self, item: &str) -> Parsed<Vec<String>> {
        let mut out = Vec::new();
        while let Some(tag) = self.child()? {
            if tag.name == item {
                let text = self.text()?;
                if !text.is_empty() {
                    out.push(text);
                }
            } else {
                self.skip(&tag)?;
            }
        }
        Ok(out)
    }

    fn icon(&mut self, tag: &Tag) -> Parsed<Option<Icon>> {
        let (size, scale) = (tag.number("width").unwrap_or(64), tag.number("scale").unwrap_or(1));
        let kind = tag.get("type").unwrap_or("").to_string();
        let value = self.text()?;
        Ok(match kind.as_str() {
            "cached" => Some(Icon::Cached { name: value, size, scale }),
            "remote" => Some(Icon::Remote { url: value, size, scale }),
            "stock" => Some(Icon::Stock(value)),
            _ => None,
        })
    }

    fn screenshots(&mut self) -> Parsed<Vec<Screenshot>> {
        let mut out: Vec<Screenshot> = Vec::new();
        while let Some(tag) = self.child()? {
            if tag.name != "screenshot" {
                self.skip(&tag)?;
                continue;
            }
            let main = tag.get("type") == Some("default");
            let mut shot = Screenshot::default();
            let mut caption = Best::default();
            while let Some(part) = self.child()? {
                match part.name.as_str() {
                    "caption" => self.localized(&part, &mut caption)?,
                    "image" => {
                        let Some(_) = self.wanted(&part)? else { continue };
                        let (width, height) = (part.number("width").unwrap_or(0), part.number("height").unwrap_or(0));
                        let url = self.text()?;
                        if width > 0 || shot.images.is_empty() {
                            shot.images.push(Image { url, width, height });
                        }
                    }
                    _ => self.skip(&part)?,
                }
            }
            shot.caption = caption.value;
            // Sin medidas no se sabe cuánto ocupa: solo sirve si no hay otra.
            if shot.images.iter().any(|i| i.width > 0) {
                shot.images.retain(|i| i.width > 0);
            }
            if !shot.images.is_empty() {
                if main { out.insert(0, shot) } else { out.push(shot) }
            }
        }
        Ok(out)
    }

    fn releases(&mut self) -> Parsed<Vec<Release>> {
        let mut out: Vec<Release> = Vec::new();
        while let Some(tag) = self.child()? {
            if tag.name != "release" || out.len() >= MAX_RELEASES {
                self.skip(&tag)?;
                continue;
            }
            let timestamp = tag
                .get("timestamp")
                .and_then(|t| t.parse().ok())
                .or_else(|| tag.get("date").and_then(date_to_unix))
                .unwrap_or(0);
            let mut notes = Best::default();
            while let Some(part) = self.child()? {
                if part.name == "description" {
                    if let Some(rank) = self.wanted(&part)? {
                        notes.offer(rank, self.blocks()?);
                    }
                } else {
                    self.skip(&part)?;
                }
            }
            out.push(Release { version: tag.get("version").unwrap_or("").to_string(), timestamp, notes: notes.value });
        }
        Ok(out)
    }

    fn component(&mut self, tag: &Tag) -> Parsed<Component> {
        let mut c = Component { kind: tag.get("type").unwrap_or("generic").to_string(), ..Default::default() };
        let (mut name, mut summary, mut developer) = (Best::default(), Best::default(), Best::default());
        let mut description = Best::default();
        while let Some(tag) = self.child()? {
            match tag.name.as_str() {
                "id" => c.id = strip_desktop(&self.text()?),
                "name" => self.localized(&tag, &mut name)?,
                "summary" => self.localized(&tag, &mut summary)?,
                "developer_name" => self.localized(&tag, &mut developer)?,
                "developer" => {
                    while let Some(part) = self.child()? {
                        if part.name == "name" {
                            self.localized(&part, &mut developer)?;
                        } else {
                            self.skip(&part)?;
                        }
                    }
                }
                "description" => {
                    if let Some(rank) = self.wanted(&tag)? {
                        description.offer(rank, self.blocks()?);
                    }
                }
                "icon" => c.icons.extend(self.icon(&tag)?),
                "categories" => c.categories = self.list("category")?,
                "keywords" => {
                    if self.wanted(&tag)?.is_some() {
                        while let Some(word) = self.child()? {
                            if self.wanted(&word)?.is_some() {
                                c.keywords.push(self.text()?);
                            }
                        }
                    }
                }
                "screenshots" => c.screenshots = self.screenshots()?,
                "releases" => c.releases = self.releases()?,
                "project_license" => c.license = self.text()?,
                "url" => {
                    let kind = match tag.get("type").unwrap_or("") {
                        "homepage" => Some(UrlKind::Homepage),
                        "help" | "faq" => Some(UrlKind::Help),
                        "bugtracker" => Some(UrlKind::Bugs),
                        "donation" => Some(UrlKind::Donation),
                        "vcs-browser" => Some(UrlKind::Source),
                        "translate" => Some(UrlKind::Translate),
                        _ => None,
                    };
                    let url = self.text()?;
                    if let Some(kind) = kind.filter(|k| c.urls.iter().all(|(other, _)| other != k)) {
                        c.urls.push((kind, url));
                    }
                }
                "content_rating" => {
                    let mut age = 0;
                    while let Some(part) = self.child()? {
                        if part.name == "content_attribute" {
                            let id = part.get("id").unwrap_or("").to_string();
                            age = age.max(oars_age(&id, &self.text()?));
                        } else {
                            self.skip(&part)?;
                        }
                    }
                    c.age = Some(age);
                }
                // Unos catálogos lo llaman `custom` y otros `metadata`.
                "custom" | "metadata" => {
                    while let Some(part) = self.child()? {
                        let verified = part.get("key") == Some("flathub::verification::verified");
                        let value = self.text()?;
                        c.verified |= verified && value == "true";
                    }
                }
                "branding" => {
                    while let Some(part) = self.child()? {
                        let scheme = part.get("scheme_preference").unwrap_or("").to_string();
                        let color = parse_color(&self.text()?);
                        match scheme.as_str() {
                            "dark" => c.branding.dark = color,
                            _ => c.branding.light = color,
                        }
                    }
                }
                "languages" => c.languages = self.list("lang")?,
                "extends" => c.extends.push(strip_desktop(&self.text()?)),
                "launchable" => {
                    let desktop = tag.get("type") == Some("desktop-id");
                    let id = self.text()?;
                    if desktop && c.launchable.is_none() {
                        c.launchable = Some(id);
                    }
                }
                "bundle" => {
                    let flatpak = tag.get("type") == Some("flatpak");
                    let reference = self.text()?;
                    if flatpak {
                        c.bundle = Some(reference);
                    }
                }
                "pkgname" => {
                    let package = self.text()?;
                    c.package.get_or_insert(package);
                }
                "provides" | "replaces" => {
                    c.aliases.extend(self.list("id")?.iter().map(|id| strip_desktop(id)));
                }
                _ => self.skip(&tag)?,
            }
        }
        c.name = name.value;
        c.summary = summary.value;
        c.developer = developer.value;
        c.description = description.value;
        Ok(c)
    }
}

/// Recorre los componentes de un catálogo. Si está dañado, los que se leyeron antes ya se han
/// entregado.
pub fn parse(input: impl BufRead, langs: &Languages, mut each: impl FnMut(Component)) -> Result<(), String> {
    let mut reader = Reader::from_reader(input);
    let config = reader.config_mut();
    config.expand_empty_elements = true;
    config.check_end_names = true;
    let mut parser = Parser { reader, buf: Vec::with_capacity(4096), langs };
    while let Some(node) = parser.next()? {
        if let Node::Open(tag) = node {
            if tag.name == "component" {
                let c = parser.component(&tag)?;
                if !c.id.is_empty() && !c.name.is_empty() {
                    each(c);
                }
            }
        }
    }
    Ok(())
}

/// Un catálogo, comprimido o no.
pub(crate) fn open(path: &Path) -> Result<Box<dyn BufRead>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut raw = BufReader::with_capacity(128 << 10, file);
    let gzip = raw.fill_buf().map_err(|e| e.to_string())?.starts_with(&[0x1f, 0x8b]);
    Ok(if gzip { Box::new(BufReader::with_capacity(256 << 10, MultiGzDecoder::new(raw))) } else { Box::new(raw) })
}

/// [`parse`] de un archivo.
pub fn parse_file(path: &Path, langs: &Languages, each: impl FnMut(Component)) -> Result<(), String> {
    parse(open(path)?, langs, each)
}

/// El origen que declara un catálogo, que es también el nombre de su carpeta de iconos.
pub fn origin(path: &Path) -> Option<String> {
    let langs = Languages(Vec::new());
    let mut parser = Parser { reader: Reader::from_reader(open(path).ok()?), buf: Vec::new(), langs: &langs };
    loop {
        if let Node::Open(tag) = parser.next().ok()?? {
            return tag.get("origin").filter(|o| !o.is_empty() && !o.contains('/') && *o != "..").map(String::from);
        }
    }
}

/// Los párrafos y listas de un texto suelto en XML, como los que lleva DEP-11.
pub(crate) fn parse_blocks(markup: &str) -> Vec<Block> {
    let langs = Languages(Vec::new());
    let xml = format!("<x>{markup}</x>");
    let mut parser = Parser { reader: Reader::from_reader(xml.as_bytes()), buf: Vec::new(), langs: &langs };
    parser.child().ok().flatten().and_then(|_| parser.blocks().ok()).unwrap_or_default()
}

pub fn strip_desktop(id: &str) -> String {
    id.strip_suffix(".desktop").unwrap_or(id).to_string()
}

pub(crate) fn parse_color(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => u32::from_str_radix(&hex.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        _ => None,
    }
}

/// `AAAA-MM-DD…` en segundos desde 1970.
fn date_to_unix(date: &str) -> Option<i64> {
    let mut parts = date.get(..10)?.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Días desde 1970, con el año empezando en marzo.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400)
}

/// Edad mínima de una respuesta del cuestionario OARS, según la tabla de AppStream.
pub(crate) fn oars_age(id: &str, value: &str) -> u8 {
    let level = match value {
        "mild" => 0,
        "moderate" => 1,
        "intense" => 2,
        _ => return 0,
    };
    let ages: [u8; 3] = match id {
        "violence-cartoon" => [3, 4, 6],
        "violence-fantasy" => [3, 7, 8],
        "violence-realistic" => [4, 9, 14],
        "violence-bloodshed" => [9, 11, 18],
        "violence-sexual" => [18, 18, 18],
        "violence-desecration" | "violence-slavery" | "violence-worship" => [13, 15, 18],
        "drugs-alcohol" => [11, 13, 16],
        "drugs-narcotics" => [12, 14, 17],
        "drugs-tobacco" => [10, 13, 13],
        "sex-nudity" => [12, 14, 14],
        "sex-themes" => [13, 14, 15],
        "sex-prostitution" => [12, 14, 18],
        "sex-appearance" => [10, 10, 15],
        "language-profanity" => [8, 11, 14],
        "language-humor" => [3, 8, 14],
        "language-discrimination" => [9, 10, 11],
        "social-chat" => [4, 10, 13],
        "social-info" => [0, 13, 13],
        "social-audio" => [15, 15, 15],
        "social-location" => [13, 13, 13],
        "social-contacts" => [12, 12, 12],
        "money-purchasing" => [12, 14, 15],
        "money-gambling" => [7, 10, 18],
        "money-advertising" => [7, 8, 10],
        _ => [0, 0, 0],
    };
    ages[level]
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8" origin="flatpak">
  <component type="desktop-application">
    <id>org.ejemplo.Dibujo.desktop</id>
    <name>Draw</name>
    <name xml:lang="es">Dibujo</name>
    <name xml:lang="fr">Dessin</name>
    <summary>Paint &amp; sketch &#8212; fast</summary>
    <description><p>First <em>bold</em> line.</p><ul><li>One</li><li>Two</li></ul></description>
    <description xml:lang="de"><p>Nein</p></description>
    <description xml:lang="es_MX"><p>Dibuja  mucho.</p></description>
    <description xml:lang="es"><p>Otra.</p></description>
    <developer id="x"><name>ACME</name></developer>
    <icon type="cached" width="128" height="128">org.ejemplo.Dibujo.png</icon>
    <icon type="remote" width="128" height="128" scale="2">https://a.org/i.png</icon>
    <keywords><keyword>paint</keyword></keywords>
    <keywords xml:lang="es"><keyword>pintar</keyword></keywords>
    <keywords xml:lang="ru"><keyword>x</keyword></keywords>
    <categories><category>Graphics</category></categories>
    <screenshots>
      <screenshot><image type="source">https://a.org/2.png</image></screenshot>
      <screenshot type="default"><caption>Main</caption>
        <image type="source">https://a.org/1.png</image>
        <image type="thumbnail" width="624" height="351">https://a.org/1-624.png</image>
        <image type="thumbnail" width="1248" height="702">https://a.org/1-1248.png</image>
      </screenshot>
    </screenshots>
    <releases><release version="2.1" date="2026-12-24"><description><p>Fix</p></description></release><release version="2.0" timestamp="100"/></releases>
    <content_rating type="oars-1.1"><content_attribute id="social-chat">intense</content_attribute><content_attribute id="violence-cartoon">mild</content_attribute></content_rating>
    <custom><value key="flathub::verification::verified">true</value></custom>
    <branding><color type="primary" scheme_preference="light">#ff8800</color><color type="primary" scheme_preference="dark">#210</color></branding>
    <provides><id>dibujo.desktop</id><binary>dibujo</binary></provides>
    <launchable type="desktop-id">org.ejemplo.Dibujo.desktop</launchable>
    <bundle type="flatpak" runtime="org.gnome.Platform/x86_64/51">app/org.ejemplo.Dibujo/x86_64/stable</bundle>
  </component>
  <component type="addon"><id>org.ejemplo.Extra</id><name>Extra</name><extends>org.ejemplo.Dibujo.desktop</extends></component>
  <component type="desktop"><id></id><name>Sin id</name></component>
</components>"##;

    fn read(locale: &str) -> Vec<Component> {
        let mut all = Vec::new();
        parse(XML.as_bytes(), &Languages::new(locale), |c| all.push(c)).unwrap();
        all
    }

    #[test]
    fn reads_a_component_in_the_language_of_the_user() {
        let all = read("es_MX.UTF-8");
        assert_eq!(all.len(), 2);
        let c = &all[0];
        assert_eq!((c.id.as_str(), c.name.as_str()), ("org.ejemplo.Dibujo", "Dibujo"));
        assert_eq!(c.summary, "Paint & sketch — fast");
        assert_eq!(c.description, [Block::Text("Dibuja mucho.".into())]);
        assert_eq!(c.keywords, ["paint", "pintar"]);
        assert_eq!(c.developer, "ACME");
        assert_eq!(c.age, Some(13));
        assert!(c.verified && c.is_app());
        assert_eq!(c.branding, Branding { light: Some(0xff8800), dark: Some(0x221100) });
        assert_eq!(c.aliases, ["dibujo"]);
        assert_eq!(c.bundle.as_deref(), Some("app/org.ejemplo.Dibujo/x86_64/stable"));
        assert!(all[1].is_addon());
        assert_eq!(all[1].extends, ["org.ejemplo.Dibujo"]);
    }

    #[test]
    fn falls_back_to_the_original_text() {
        let c = &read("C")[0];
        assert_eq!(c.name, "Draw");
        assert_eq!(
            c.description,
            [Block::Text("First bold line.".into()), Block::Item("•  One".into()), Block::Item("•  Two".into())]
        );
        assert_eq!(c.keywords, ["paint"]);
    }

    #[test]
    fn screenshots_start_with_the_main_one_and_pick_a_size() {
        let c = &read("es")[0];
        assert_eq!(c.screenshots.len(), 2);
        assert_eq!(c.screenshots[0].at_least(700).unwrap().width, 1248);
        assert_eq!(c.screenshots[0].at_least(300).unwrap().width, 624);
        assert_eq!(c.screenshots[0].at_least(9000).unwrap().width, 1248);
        assert_eq!(c.screenshots[1].at_least(600).unwrap().url, "https://a.org/2.png");
    }

    #[test]
    fn release_dates_and_damaged_files() {
        let c = &read("es")[0];
        assert_eq!(c.releases[0].timestamp, 1_798_070_400);
        assert_eq!(c.releases[1].timestamp, 100);
        let mut n = 0;
        let cut = &XML[..XML.find("<component type=\"addon\">").unwrap() + 40];
        assert!(parse(cut.as_bytes(), &Languages::new("es"), |_| n += 1).is_err());
        assert_eq!(n, 1, "lo leído antes del corte sirve");
    }
}
