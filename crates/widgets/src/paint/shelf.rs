//! La bandeja de paso: el montón con lo que hay y, en el grande, cada cosa por separado.

use std::path::PathBuf;

use malus_de_common::i18n::{t, tf};
use malus_de_common::shelf::{ShelfContent, ShelfItem};
use malus_de_shelf::hub::hub;
use malus_de_ui::file_thumb::{paint_content, paint_pile, Cache};
use malus_de_ui::shape;

use super::{Action, Scene};
use crate::draw::Type;

/// Casillas del grande: columnas y filas.
const COLS: usize = 3;
const ROWS: usize = 2;

impl Scene<'_> {
    pub(super) fn shelf(&self) {
        // Solo con un widget de verdad se mira lo que hay; las pruebas dibujan sin él.
        let hub = self.p.host.as_ref().map(|_| hub());
        let held = hub.as_ref().map(|h| (h.items().clone(), h.thumbs()));
        let example = if self.sample { samples() } else { Default::default() };
        let (items, thumbs) = match &held {
            Some((items, thumbs)) if !items.is_empty() => (items, &**thumbs),
            _ => (&example.0, &example.1),
        };
        self.hit_all(Action::Shelf { take: Vec::new() });
        if self.p.lit {
            let accent = self.p.accent;
            super::outline(self.p.cr, 1.5, 1.5, self.w - 3.0, self.h - 3.0);
            shape::fill_preserve(self.p.cr, accent.with_alpha(0.12));
            self.p.cr.set_line_width(3.0);
            shape::stroke_preserve(self.p.cr, accent);
            self.p.cr.new_path();
        }
        if items.is_empty() {
            return self.empty_shelf();
        }
        if self.large() {
            return self.shelf_grid(items, thumbs);
        }
        let side = if self.small() { 104.0 } else { 124.0 };
        let (x, y) = if self.small() { ((self.w - side) / 2.0, 15.0) } else { (20.0, (self.h - side) / 2.0) };
        if let Some(host) = &self.p.host {
            let all = items.iter().map(|i| (&i.content, thumbs.get(&i.content)));
            paint_pile(self.p.cr, host, all, (x, y, side), self.p.dark);
        }
        self.hit(x, y, side, side, Action::Shelf { take: items.iter().map(|i| i.id).collect() });
        if self.small() {
            let style = Type::semibold(12.0, self.p.ink()).center().within(self.w - 28.0);
            self.p.text_mid(&count(items.len()), self.w / 2.0, 136.0, style);
            return;
        }
        let (x, room) = (x + side + 16.0, self.w - side - 36.0 - 18.0);
        self.p.text(t("shelf.title"), x, 30.0, Type::semibold(14.0, self.p.ink()).within(room));
        self.p.text(&count(items.len()), x, 50.0, Type::regular(12.0, self.p.ink2()).within(room));
        for (i, item) in items.iter().rev().take(3).enumerate() {
            let style = Type::regular(12.0, self.p.ink2()).within(room);
            self.p.text(&item.title(), x, 78.0 + 18.0 * i as f64, style);
        }
    }

    fn empty_shelf(&self) {
        let (inset, ink) = (13.0, self.p.ink().with_alpha(0.22));
        shape::squircle(self.p.cr, inset, inset, self.w - 2.0 * inset, self.h - 2.0 * inset, super::RADIUS - inset);
        self.p.cr.set_line_width(1.5);
        self.p.cr.set_dash(&[6.0, 5.0], 0.0);
        self.p.set(ink);
        let _ = self.p.cr.stroke();
        self.p.cr.set_dash(&[], 0.0);
        let (cx, cy) = (self.w / 2.0, self.h / 2.0);
        self.p.glyph(malus_de_shelf::ICON, cx - 16.0, cy - 30.0, 32.0, self.p.ink2());
        let style = Type::regular(12.5, self.p.ink2()).center().within(self.w - 50.0).lines(2);
        self.p.text(t("shelf.drop_here"), cx, cy + 10.0, style);
    }

    fn shelf_grid(&self, items: &[ShelfItem], thumbs: &Cache) {
        self.p.text(t("shelf.title"), 22.0, 20.0, Type::semibold(15.0, self.p.ink()).within(self.w - 130.0));
        self.p.text(&count(items.len()), self.w - 22.0, 22.0, Type::regular(12.0, self.p.ink2()).right());
        let (top, step_x, step_y) = (52.0, (self.w - 28.0) / COLS as f64, 138.0);
        // Si no caben todos, la última casilla dice cuántos faltan.
        let room = COLS * ROWS;
        let shown = if items.len() > room { room - 1 } else { items.len() };
        for i in 0..shown.max(items.len().min(room)) {
            let (x, y) = (14.0 + step_x * (i % COLS) as f64, top + step_y * (i / COLS) as f64);
            let cx = x + step_x / 2.0;
            if i >= shown {
                let style = Type::semibold(20.0, self.p.ink2()).center();
                self.p.text_mid(&format!("+{}", items.len() - shown), cx, y + 45.0, style);
                continue;
            }
            // Los últimos en llegar, primero.
            let item = &items[items.len() - 1 - i];
            if let Some(host) = &self.p.host {
                let thumb = thumbs.get(&item.content);
                paint_content(self.p.cr, host, &item.content, thumb, (cx - 42.0, y + 4.0, 84.0, 84.0), 6.0, self.p.dark);
            }
            let style = Type::regular(11.5, self.p.ink()).center().within(step_x - 12.0).lines(2);
            self.p.text(&item.title(), cx, y + 95.0, style);
            self.hit(x, y, step_x, step_y, Action::Shelf { take: vec![item.id] });
        }
    }
}

fn count(n: usize) -> String {
    if n == 1 { t("shelf.count_one").to_string() } else { tf("shelf.count", &[("count", &n.to_string())]) }
}

/// Lo que se enseña en la galería si no hay nada.
fn samples() -> (Vec<ShelfItem>, Cache) {
    let mut thumbs = Cache::default();
    let files = [("shelf.sample_folder", "inode/directory"), ("shelf.sample_document", "application/pdf"), ("shelf.sample_picture", "image/jpeg")];
    let mut contents: Vec<_> = files
        .into_iter()
        .map(|(name, kind)| {
            let path = PathBuf::from(t(name));
            thumbs.put_sample(path.clone(), kind);
            ShelfContent::File(path)
        })
        .collect();
    contents.insert(2, ShelfContent::Link("https://malus.example".to_string()));
    let items = (1..).zip(contents).map(|(id, content)| ShelfItem { id, added: 0, content }).collect();
    (items, thumbs)
}
