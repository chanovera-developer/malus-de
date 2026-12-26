//! Lector mínimo de ZIP en memoria (docx, odt, epub, usdz, iWork): directorio central, entradas
//! guardadas o con Deflate, y un tope de tamaño al descomprimir.

use crate::{Error, Result};
use std::collections::BTreeMap;
use std::io::Read;

/// Tope por entrada: más que de sobra para un documento, y evita bombas de compresión.
const MAX_ENTRY: u64 = 512 * 1024 * 1024;

struct Entry {
    method: u16,
    packed: usize,
    offset: usize,
}

pub struct Zip<'a> {
    data: &'a [u8],
    entries: BTreeMap<String, Entry>,
}

fn u16_at(d: &[u8], o: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as usize)
}

fn u32_at(d: &[u8], o: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?) as usize)
}

impl<'a> Zip<'a> {
    pub fn open(data: &'a [u8]) -> Result<Self> {
        Self::parse(data).ok_or_else(|| Error::new("Archivo ZIP dañado"))
    }

    fn parse(data: &'a [u8]) -> Option<Self> {
        let from = data.len().saturating_sub(66_000);
        let end = (from..data.len().saturating_sub(21)).rev().find(|&i| data[i..].starts_with(b"PK\x05\x06"))?;
        let count = u16_at(data, end + 10)?;
        let mut o = u32_at(data, end + 16)?;
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            if !data.get(o..)?.starts_with(b"PK\x01\x02") {
                break;
            }
            let (name_len, extra, comment) = (u16_at(data, o + 28)?, u16_at(data, o + 30)?, u16_at(data, o + 32)?);
            let name = String::from_utf8_lossy(data.get(o + 46..o + 46 + name_len)?).into_owned();
            entries.insert(name, Entry { method: u16_at(data, o + 10)? as u16, packed: u32_at(data, o + 20)?, offset: u32_at(data, o + 42)? });
            o += 46 + name_len + extra + comment;
        }
        Some(Self { data, entries })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let e = self.entries.get(name)?;
        let start = e.offset + 30 + u16_at(self.data, e.offset + 26)? + u16_at(self.data, e.offset + 28)?;
        let raw = self.data.get(start..start.checked_add(e.packed)?)?;
        match e.method {
            0 => Some(raw.to_vec()),
            8 => {
                let mut out = Vec::new();
                flate2::read::DeflateDecoder::new(raw).take(MAX_ENTRY).read_to_end(&mut out).ok()?;
                Some(out)
            }
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.read(name).map(|b| String::from_utf8_lossy(&b).into_owned())
    }
}

/// Resuelve `target` respecto a la carpeta de `base` («word/document.xml» + «media/a.png»).
pub fn resolve(base: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        base.rsplit_once('/').map_or(Vec::new(), |(d, _)| d.split('/').collect())
    };
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    #[test]
    fn resolves_relative_targets() {
        assert_eq!(super::resolve("ppt/slides/slide1.xml", "../media/a.png"), "ppt/media/a.png");
        assert_eq!(super::resolve("word/document.xml", "/word/x.xml"), "word/x.xml");
    }
}
