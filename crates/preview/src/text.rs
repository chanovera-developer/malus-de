//! Texto de una página con el sitio de cada carácter: selección, búsqueda y copia. Sirve igual
//! para el texto de un PDF y para el que se reconoce en una imagen.

use crate::geom::{Point, Rect};
use std::ops::Range;

#[derive(Debug, Clone, Default)]
pub struct PageText {
    pub chars: Vec<char>,
    /// Uno por carácter; los saltos de línea lo tienen vacío.
    pub rects: Vec<Rect>,
}

impl PageText {
    pub fn is_empty(&self) -> bool {
        self.chars.iter().all(|c| c.is_whitespace())
    }

    /// Carácter más cercano al punto, para arrastrar una selección. Primero la línea y luego el
    /// carácter: así, pasar el ratón por un margen no salta a otra línea.
    pub fn nearest(&self, p: Point) -> Option<usize> {
        let mut best: Option<(f64, usize)> = None;
        for (i, r) in self.rects.iter().enumerate() {
            if r.is_empty() {
                continue;
            }
            let dy = (r.y - p.1).max(p.1 - r.bottom()).max(0.0);
            let dx = (r.x - p.0).max(p.0 - r.right()).max(0.0);
            let d = dy * 8.0 + dx;
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// Hueco entre caracteres más cercano (el que marca el cursor de una selección).
    pub fn caret(&self, p: Point) -> Option<usize> {
        let i = self.nearest(p)?;
        Some(if p.0 > self.rects[i].center().0 { i + 1 } else { i })
    }

    /// ¿Hay texto debajo del punto?
    pub fn hit(&self, p: Point) -> bool {
        self.rects.iter().any(|r| !r.is_empty() && r.inflate(1.5).contains(p))
    }

    pub fn word_at(&self, i: usize) -> Range<usize> {
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
        let n = self.chars.len();
        if i >= n || !word(self.chars[i]) {
            return i.min(n)..(i + 1).min(n);
        }
        let start = (0..i).rev().find(|&k| !word(self.chars[k])).map_or(0, |k| k + 1);
        let end = (i..n).find(|&k| !word(self.chars[k])).unwrap_or(n);
        start..end
    }

    pub fn line_at(&self, i: usize) -> Range<usize> {
        let n = self.chars.len();
        let i = i.min(n);
        let start = (0..i).rev().find(|&k| self.chars[k] == '\n').map_or(0, |k| k + 1);
        let end = (i..n).find(|&k| self.chars[k] == '\n').unwrap_or(n);
        start..end
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let n = self.chars.len();
        self.chars[range.start.min(n)..range.end.min(n)].iter().collect()
    }

    /// Un rectángulo por línea para el tramo, listo para pintar o para una anotación de texto.
    pub fn range_rects(&self, range: Range<usize>) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for i in range.start..range.end.min(self.rects.len()) {
            let r = self.rects[i];
            if r.is_empty() {
                continue;
            }
            match out.last_mut() {
                Some(l) if same_line(l, &r) && r.x >= l.x - 1.0 && r.x - l.right() < l.h * 4.0 => *l = l.union(&r),
                _ => out.push(r),
            }
        }
        out
    }

    /// Apariciones de `query`, sin distinguir mayúsculas ni acentos; los espacios casan también
    /// con saltos de línea.
    pub fn find(&self, query: &str, whole_words: bool) -> Vec<Range<usize>> {
        let q: Vec<char> = query.trim().chars().map(fold).collect();
        if q.is_empty() {
            return Vec::new();
        }
        let text: Vec<char> = self.chars.iter().map(|&c| fold(c)).collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i + q.len() <= text.len() {
            if text[i..i + q.len()] == q[..] {
                let edge = |k: Option<&char>| k.is_none_or(|c| !c.is_alphanumeric());
                let before = i.checked_sub(1).and_then(|k| text.get(k));
                if !whole_words || (edge(before) && edge(text.get(i + q.len()))) {
                    out.push(i..i + q.len());
                    i += q.len();
                    continue;
                }
            }
            i += 1;
        }
        out
    }

    /// Texto alrededor de un resultado, en una línea: (antes, coincidencia, después).
    pub fn context(&self, range: &Range<usize>, around: usize) -> (String, String, String) {
        let clean = |r: Range<usize>| -> String {
            self.slice(r).chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect()
        };
        let start = range.start.saturating_sub(around);
        let end = (range.end + around).min(self.chars.len());
        (clean(start..range.start), clean(range.clone()), clean(range.end..end))
    }
}

fn same_line(a: &Rect, b: &Rect) -> bool {
    let overlap = a.bottom().min(b.bottom()) - a.y.max(b.y);
    overlap > 0.5 * a.h.min(b.h)
}

/// Minúscula sin acento.
fn fold(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ç' => 'c',
        '’' => '\'',
        '“' | '”' => '"',
        c if c.is_whitespace() => ' ',
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(s: &str) -> PageText {
        let mut t = PageText::default();
        let (mut x, mut y) = (0.0, 0.0);
        for c in s.chars() {
            t.chars.push(c);
            if c == '\n' {
                t.rects.push(Rect::default());
                x = 0.0;
                y += 12.0;
            } else {
                t.rects.push(Rect::new(x, y, 6.0, 10.0));
                x += 6.0;
            }
        }
        t
    }

    #[test]
    fn finds_ignoring_case_accents_and_line_breaks() {
        let t = page("Página una\nde la pagina");
        assert_eq!(t.find("PAGINA", false), vec![0..6, 17..23]);
        assert_eq!(t.find("una de", false), vec![7..13]);
        assert!(t.find("pag", true).is_empty());
    }

    #[test]
    fn selection_gives_one_rect_per_line() {
        let t = page("abc def\nghi");
        assert_eq!(t.range_rects(0..11), vec![Rect::new(0.0, 0.0, 42.0, 10.0), Rect::new(0.0, 12.0, 18.0, 10.0)]);
        assert_eq!(t.word_at(5), 4..7);
        assert_eq!(t.line_at(9), 8..11);
        assert_eq!(t.caret((1000.0, 5.0)), Some(7));
    }
}
