//! Lector de DEP-11: los catálogos AppStream de Debian y Ubuntu, que dicen lo mismo que los XML pero
//! en YAML, con un documento por app.
//!
//! El archivo se corta por documentos y se reparte entre los procesadores: son más de 20 MB de texto
//! y leer YAML es lento.

use crate::appstream::{
    open, oars_age, parse_blocks, parse_color, strip_desktop, Best, Component, Icon, Image, Languages, Release, Screenshot, UrlKind, MAX_RELEASES,
};
use crate::text::squash;
use saphyr_parser::{Event, Parser};
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Text(String),
    List(Vec<Node>),
    /// En el orden del archivo.
    Map(Vec<(String, Node)>),
}

impl Node {
    fn get(&self, key: &str) -> Option<&Node> {
        match self {
            Node::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Node::Text(t) => Some(t),
            _ => None,
        }
    }

    fn str(&self, key: &str) -> &str {
        self.get(key).and_then(Node::text).unwrap_or("")
    }

    fn number(&self, key: &str) -> Option<u32> {
        self.str(key).parse().ok()
    }

    /// Los elementos de una lista; ninguno si no lo es.
    fn items(&self, key: &str) -> &[Node] {
        match self.get(key) {
            Some(Node::List(l)) => l,
            _ => &[],
        }
    }

    fn texts(&self, key: &str) -> impl Iterator<Item = &str> {
        self.items(key).iter().filter_map(Node::text)
    }

    fn entries(&self) -> &[(String, Node)] {
        match self {
            Node::Map(m) => m,
            _ => &[],
        }
    }
}

/// Anidamiento máximo: el de los catálogos no pasa de seis.
const MAX_DEPTH: usize = 16;

/// Un documento. `None` si está mal escrito.
fn parse_document(text: &str) -> Option<Node> {
    let mut parser = Parser::new_from_str(text);
    // Cada contenedor abierto, con la clave que espera su valor.
    let mut open: Vec<(Node, Option<String>)> = Vec::new();
    while let Some(event) = parser.next_event() {
        let done = match event.ok()?.0 {
            Event::Scalar(value, ..) => Node::Text(value.into_owned()),
            Event::SequenceStart(..) if open.len() < MAX_DEPTH => {
                open.push((Node::List(Vec::new()), None));
                continue;
            }
            Event::MappingStart(..) if open.len() < MAX_DEPTH => {
                open.push((Node::Map(Vec::new()), None));
                continue;
            }
            Event::SequenceStart(..) | Event::MappingStart(..) => return None,
            Event::SequenceEnd | Event::MappingEnd => open.pop()?.0,
            // Los catálogos no usan referencias, y sin ellas nadie puede inflar un texto pequeño.
            Event::Alias(_) => return None,
            Event::StreamEnd => return None,
            _ => continue,
        };
        match open.last_mut() {
            None => return Some(done),
            Some((Node::List(list), _)) => list.push(done),
            Some((Node::Map(map), key)) => match key.take() {
                Some(k) => map.push((k, done)),
                None => *key = Some(done.text()?.to_string()),
            },
            Some((Node::Text(_), _)) => return None,
        }
    }
    None
}

/// El idioma como lo escriben los demás catálogos: `ca-valencia` es `ca@valencia`, y `zh-Hans-CN`,
/// `zh_CN`.
fn locale(tag: &str) -> String {
    tag.split(['-', '_']).filter(|p| !(p.len() == 4 && p.starts_with(|c: char| c.is_ascii_uppercase()))).collect::<Vec<_>>().join("_")
}

fn best<T: Default>(node: Option<&Node>, langs: &Languages, read: impl Fn(&Node) -> T) -> T {
    let mut best: Best<Option<&Node>> = Best::default();
    for (lang, value) in node.map_or(&[][..], Node::entries) {
        if let Some(rank) = langs.rank(Some(&locale(lang))) {
            best.offer(rank, Some(value));
        }
    }
    best.value.map(read).unwrap_or_default()
}

fn localized(node: Option<&Node>, langs: &Languages) -> String {
    best(node, langs, |n| squash(n.text().unwrap_or("")))
}

fn component(doc: &Node, media: &str, langs: &Languages) -> Component {
    // Las direcciones son relativas al servidor de imágenes del catálogo.
    let address = |url: &str| if url.contains("://") || media.is_empty() { url.to_string() } else { format!("{media}/{url}") };
    let image = |n: &Node| Image { url: address(n.str("url")), width: n.number("width").unwrap_or(0), height: n.number("height").unwrap_or(0) };
    let mut c = Component {
        kind: doc.str("Type").to_string(),
        id: strip_desktop(doc.str("ID")),
        name: localized(doc.get("Name"), langs),
        summary: localized(doc.get("Summary"), langs),
        description: best(doc.get("Description"), langs, |n| parse_blocks(n.text().unwrap_or(""))),
        developer: localized(doc.get("Developer").and_then(|d| d.get("name")).or(doc.get("DeveloperName")), langs),
        categories: doc.texts("Categories").map(String::from).collect(),
        license: doc.str("ProjectLicense").to_string(),
        package: Some(doc.str("Package").to_string()).filter(|p| !p.is_empty()),
        extends: doc.texts("Extends").map(strip_desktop).collect(),
        languages: doc.items("Languages").iter().map(|l| l.str("locale").to_string()).filter(|l| !l.is_empty()).collect(),
        launchable: doc.get("Launchable").and_then(|l| l.texts("desktop-id").next()).map(String::from),
        ..Default::default()
    };
    for (lang, words) in doc.get("Keywords").map_or(&[][..], Node::entries) {
        if let (Some(_), Node::List(words)) = (langs.rank(Some(&locale(lang))), words) {
            c.keywords.extend(words.iter().filter_map(Node::text).map(String::from));
        }
    }
    if let Some(icon) = doc.get("Icon") {
        let size = |n: &Node| (n.number("width").unwrap_or(64), n.number("scale").unwrap_or(1));
        c.icons.extend(icon.items("cached").iter().map(|n| Icon::Cached { name: n.str("name").to_string(), size: size(n).0, scale: size(n).1 }));
        c.icons.extend(icon.items("remote").iter().map(|n| Icon::Remote { url: address(n.str("url")), size: size(n).0, scale: size(n).1 }));
        c.icons.extend(Some(icon.str("stock")).filter(|s| !s.is_empty()).map(|s| Icon::Stock(s.to_string())));
    }
    for (key, url) in doc.get("Url").map_or(&[][..], Node::entries) {
        let kind = match key.as_str() {
            "homepage" => UrlKind::Homepage,
            "help" | "faq" => UrlKind::Help,
            "bugtracker" => UrlKind::Bugs,
            "donation" => UrlKind::Donation,
            "vcs-browser" => UrlKind::Source,
            "translate" => UrlKind::Translate,
            _ => continue,
        };
        if let Some(url) = url.text().filter(|_| c.urls.iter().all(|(k, _)| *k != kind)) {
            c.urls.push((kind, url.to_string()));
        }
    }
    for s in doc.items("Screenshots") {
        let mut images: Vec<Image> = s.items("thumbnails").iter().map(image).filter(|i| i.width > 0).collect();
        // La original, solo si no hay otra: puede ser enorme.
        if let (true, Some(source)) = (images.is_empty(), s.get("source-image")) {
            images.push(image(source));
        }
        if images.is_empty() {
            continue;
        }
        let shot = Screenshot { caption: localized(s.get("caption"), langs), images };
        if s.str("default") == "true" { c.screenshots.insert(0, shot) } else { c.screenshots.push(shot) }
    }
    c.releases = doc
        .items("Releases")
        .iter()
        .take(MAX_RELEASES)
        .map(|r| Release {
            version: r.str("version").to_string(),
            timestamp: r.str("unix-timestamp").parse().unwrap_or(0),
            notes: best(r.get("description"), langs, |n| parse_blocks(n.text().unwrap_or(""))),
        })
        .collect();
    if let Some(rating) = doc.get("ContentRating") {
        let answers = rating.entries().iter().filter(|(k, _)| k.starts_with("oars")).flat_map(|(_, v)| v.entries());
        c.age = Some(answers.map(|(id, value)| oars_age(id, value.text().unwrap_or(""))).max().unwrap_or(0));
    }
    for color in doc.get("Branding").map_or(&[][..], |b| b.items("colors")) {
        let value = parse_color(color.str("value"));
        if color.str("scheme-preference") == "dark" { c.branding.dark = value } else { c.branding.light = value }
    }
    let ids = doc.get("Provides").into_iter().flat_map(|p| p.texts("ids"));
    let replaced = doc.items("Replaces").iter().map(|r| r.str("id")).filter(|id| !id.is_empty());
    c.aliases = ids.chain(replaced).map(strip_desktop).collect();
    c
}

/// Los documentos de un texto, sin la línea `---` que los separa.
fn documents(text: &str) -> Vec<&str> {
    // Dentro de un documento todo lo que cuelga de una clave va con sangría: no hay otro `---`.
    text.split("\n---").map(|d| d.trim_start_matches("---").trim_start_matches('\n')).filter(|d| !d.trim().is_empty()).collect()
}

/// El origen y las apps de un catálogo.
pub fn parse(text: &str, langs: &Languages) -> Result<(String, Vec<Component>), String> {
    let all = documents(text);
    let head = all.first().and_then(|d| parse_document(d)).filter(|h| h.str("File") == "DEP-11").ok_or("no es un catálogo DEP-11")?;
    let media = head.str("MediaBaseUrl").trim_end_matches('/');
    let body = &all[1..];
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8);
    // Al menos unas cuantas por hilo, o cuesta más repartir que leer.
    let share = body.len().div_ceil(threads).max(32);
    let apps = std::thread::scope(|s| {
        let read = |part: &[&str]| -> Vec<Component> {
            let docs = part.iter().filter_map(|d| parse_document(d));
            docs.map(|d| component(&d, media, langs)).filter(|c| !c.id.is_empty() && !c.name.is_empty()).collect()
        };
        let parts: Vec<_> = body.chunks(share).map(|part| s.spawn(move || read(part))).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect()
    });
    Ok((head.str("Origin").to_string(), apps))
}

/// Tope de lo que ocupa un catálogo descomprimido.
const MAX_SIZE: u64 = 512 << 20;

/// [`parse`] de un archivo, comprimido o no.
pub fn parse_file(path: &Path, langs: &Languages) -> Result<(String, Vec<Component>), String> {
    let mut text = String::new();
    open(path)?.take(MAX_SIZE).read_to_string(&mut text).map_err(|e| e.to_string())?;
    parse(&text, langs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appstream::{Block, Branding};

    const YAML: &str = r##"---
File: DEP-11
Version: '1.0'
Origin: debian-trixie-main
MediaBaseUrl: https://a.org/media/trixie
---
Type: desktop-application
ID: org.ejemplo.Dibujo.desktop
Package: dibujo
ProjectLicense: GPL-3.0+
Name:
  fr: Dessin
  C: Draw
  es: Dibujo
Summary:
  C: 'Paint: fast'
  zh-Hans-CN: 画
Description:
  C: >-
    <p>First <em>bold</em> &amp; line.</p>

    <ul>
      <li>One</li>
    </ul>
  es: >-
    <p>Dibuja  mucho.</p>
Developer:
  id: x
  name:
    C: ACME
Categories:
- Graphics
Keywords:
  C:
  - paint
  es:
  - pintar
  ru:
  - x
Icon:
  cached:
  - name: dibujo_dibujo.png
    width: 128
    height: 128
  remote:
  - url: org/i/128x128/dibujo.png
    width: 128
    height: 128
  stock: dibujo
Screenshots:
- thumbnails: []
  source-image:
    url: org/2.png
    width: 4000
    height: 2000
- default: true
  caption:
    es: Principal
  thumbnails:
  - url: org/1-624.png
    width: 624
    height: 351
  source-image:
    url: org/1.png
Releases:
- version: '2.10'
  type: stable
  unix-timestamp: 1743811200
  description:
    C: <p>Fix</p>
ContentRating:
  oars-1.1:
    social-chat: intense
    violence-cartoon: mild
Url:
  homepage: https://e.org
  contact: https://e.org/c
Launchable:
  desktop-id:
  - dibujo.desktop
Branding:
  colors:
  - type: primary
    scheme-preference: light
    value: '#ff8800'
Languages:
- locale: es
  percentage: 100
Provides:
  ids:
  - antiguo.desktop
Replaces:
- id: otro.desktop
---
Type: addon
ID: org.ejemplo.Extra
Package: dibujo-extra
Name:
  C: Extra
Extends:
- org.ejemplo.Dibujo.desktop
---
Type: desktop-application
ID: roto
Name: {C: [
"##;

    fn read(locale: &str) -> Vec<Component> {
        let (origin, all) = parse(YAML, &Languages::new(locale)).unwrap();
        assert_eq!(origin, "debian-trixie-main");
        all
    }

    #[test]
    fn reads_the_same_as_the_xml() {
        let all = read("es_MX.UTF-8");
        assert_eq!(all.len(), 2, "lo que esté roto se salta");
        let c = &all[0];
        assert_eq!((c.id.as_str(), c.name.as_str(), c.summary.as_str()), ("org.ejemplo.Dibujo", "Dibujo", "Paint: fast"));
        assert_eq!(c.description, [Block::Text("Dibuja mucho.".into())]);
        assert_eq!((c.developer.as_str(), c.package.as_deref()), ("ACME", Some("dibujo")));
        assert_eq!(c.keywords, ["paint", "pintar"]);
        assert!(c.icons.contains(&Icon::Remote { url: "https://a.org/media/trixie/org/i/128x128/dibujo.png".into(), size: 128, scale: 1 }));
        assert!(c.icons.contains(&Icon::Stock("dibujo".into())));
        assert_eq!(c.screenshots[0].caption, "Principal");
        assert_eq!(c.screenshots[0].images.len(), 1, "con miniaturas no hace falta la original");
        assert_eq!(c.screenshots[1].images[0].url, "https://a.org/media/trixie/org/2.png");
        assert_eq!((c.releases[0].version.as_str(), c.releases[0].timestamp), ("2.10", 1_743_811_200));
        assert_eq!(c.releases[0].notes, [Block::Text("Fix".into())]);
        assert_eq!(c.age, Some(13));
        assert_eq!(c.branding, Branding { light: Some(0xff8800), dark: None });
        assert_eq!(c.launchable.as_deref(), Some("dibujo.desktop"));
        assert_eq!(c.aliases, ["antiguo", "otro"]);
        assert_eq!(c.urls, [(UrlKind::Homepage, "https://e.org".to_string())]);
        assert!(c.is_app() && all[1].is_addon());
        assert_eq!(all[1].extends, ["org.ejemplo.Dibujo"]);
    }

    #[test]
    fn languages_with_a_script() {
        assert_eq!(read("zh_CN.UTF-8")[0].summary, "画");
        let c = &read("C")[0];
        assert_eq!(c.name, "Draw");
        assert_eq!(c.description, [Block::Text("First bold & line.".into()), Block::Item("•  One".into())]);
    }

    #[test]
    fn refuses_what_is_not_a_catalog() {
        let langs = Languages::new("es");
        assert!(parse("", &langs).is_err());
        assert!(parse("---\nFile: otra\n", &langs).is_err());
        assert_eq!(parse_document("a: &x [1]\nb: *x\n"), None, "sin referencias");
        assert_eq!(parse_document(&"[".repeat(5000)), None);
    }

    /// Con catálogos de verdad: `MALUS_STORE_DEP11=<carpeta> cargo test --release -- --ignored real_dep11`.
    #[test]
    #[ignore]
    fn reads_real_dep11() {
        let dir = std::env::var("MALUS_STORE_DEP11").expect("MALUS_STORE_DEP11");
        for file in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().contains("dep11")) {
            let start = std::time::Instant::now();
            let (origin, all) = parse_file(&file, &Languages::new("es_ES.UTF-8")).unwrap();
            let mut text = String::new();
            open(&file).unwrap().read_to_string(&mut text).unwrap();
            println!("{origin}: {} de {} en {:?}", all.len(), documents(&text).len() - 1, start.elapsed());
            assert_eq!(all.len(), documents(&text).len() - 1);
        }
    }
}
