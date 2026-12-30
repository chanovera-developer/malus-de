//! Fotos, música, notas, archivos, apps y consejos.

use gtk4::pango::Weight;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::tokens::Rgba;

use super::{Action, Scene};
use crate::data::files::notes_dir;
use crate::draw::{Type, WHITE};

/// Cuántos consejos hay en el catálogo.
pub(crate) const TIPS: usize = 8;

impl Scene<'_> {
    pub(super) fn app_folder(&self) {
        let (cols, rows) = if self.small() { (2, 2) } else if self.large() { (4, 4) } else { (4, 2) };
        if self.data.apps.is_empty() {
            return self.message("view-app-grid", t("widgets.no_apps"), WHITE);
        }
        let size = 54.0;
        let (gx, gy) = (
            (self.w - size * f64::from(cols)) / f64::from(cols + 1),
            (self.h - size * f64::from(rows)) / f64::from(rows + 1),
        );
        for (i, app) in self.data.apps.iter().take((cols * rows) as usize).enumerate() {
            let (col, row) = (i as i32 % cols, i as i32 / cols);
            let x = gx + (size + gx) * f64::from(col);
            let y = gy + (size + gy) * f64::from(row);
            if !self.p.icon(&app.icon, x, y, size) {
                self.initial(&app.name, x, y, size);
            }
            self.hit(x - gx / 2.0, y - gy / 2.0, size + gx, size + gy, Action::Launch { icon: app.icon.clone(), command: app.command.clone() });
        }
    }

    /// En lugar del icono que falta: la inicial.
    pub(super) fn initial(&self, name: &str, x: f64, y: f64, size: f64) {
        self.p.fill_box(x, y, size, size, size * 0.24, Rgba::hex(0x8e8e93));
        let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        self.p.text_mid(&letter, x + size / 2.0, y + size / 2.0, Type::semibold(size * 0.46, WHITE).center());
    }

    pub(super) fn album(&self) {
        let photo = self.data.album.get(&self.item.folder);
        let Some(pixels) = photo.and_then(|p| p.pixels.as_ref()) else {
            return self.message("org.gnome.Photos", t("widgets.no_photos"), self.p.ink2());
        };
        self.p.pixbuf(&pixels.pixbuf(), 0.0, 0.0, self.w, self.h);
        if let Some(path) = photo.and_then(|p| p.path.clone()) {
            self.hit_all(Action::Open(path));
        }
    }

    pub(super) fn now_playing(&self) {
        let art = if self.small() { 62.0 } else { 112.0 };
        let pad = if self.small() { 16.0 } else { 26.0 };
        let Some(m) = &self.data.media else {
            return self.message("org.gnome.Music", t("widgets.no_media"), WHITE.with_alpha(0.85));
        };
        let y = if self.small() { 16.0 } else { (self.h - art) / 2.0 };
        let _ = self.p.cr.save();
        malus_de_ui::shape::squircle(self.p.cr, pad, y, art, art, art * 0.22);
        self.p.cr.clip();
        if !m.art.as_deref().is_some_and(|path| self.p.icon(path, pad, y, art)) {
            self.gradient(pad, y, art, art, Rgba::hex(0xf7566f), Rgba::hex(0xd92547));
            self.note_sign(pad + art / 2.0, y + art / 2.0, art * 0.42);
        }
        let _ = self.p.cr.restore();

        let send = |method| Action::Media { player: m.player.clone(), method };
        let button = |method, cx: f64, cy: f64, size: f64| {
            match method {
                "PlayPause" if m.playing => {
                    for k in [-1.0, 1.0] {
                        self.p.fill_box(cx + k * size * 0.26 - size * 0.13, cy - size * 0.45, size * 0.26, size * 0.9, size * 0.08, WHITE);
                    }
                }
                "PlayPause" => self.triangle(cx + size * 0.06, cy, size * 0.8, size * 0.9, false, WHITE),
                _ => {
                    let back = method == "Previous";
                    for k in [-0.25, 0.25] {
                        self.triangle(cx + k * size, cy, size * 0.46, size * 0.6, back, WHITE);
                    }
                }
            }
            self.hit(cx - 18.0, cy - 18.0, 36.0, 36.0, send(method));
        };
        if self.small() {
            button("PlayPause", self.w - 36.0, 47.0, 24.0);
            let room = self.w - 2.0 * pad;
            self.p.text(&m.title, pad, 92.0, Type::semibold(13.0, WHITE).within(room).lines(2));
            self.p.text(&m.artist, pad, 129.0, Type::regular(11.5, WHITE.with_alpha(0.65)).within(room));
            return;
        }
        let (x, room) = (pad + art + 18.0, self.w - pad - art - 18.0 - 22.0);
        self.p.text(&m.title, x, 40.0, Type::semibold(15.0, WHITE).within(room));
        self.p.text(&m.artist, x, 61.0, Type::regular(13.0, WHITE.with_alpha(0.65)).within(room));
        let cx = x + room / 2.0;
        button("Previous", cx - 54.0, 111.0, 24.0);
        button("PlayPause", cx, 111.0, 28.0);
        button("Next", cx + 54.0, 111.0, 24.0);
    }

    /// Una corchea doble.
    fn note_sign(&self, cx: f64, cy: f64, size: f64) {
        let u = size / 10.0;
        for x in [-3.6, 3.0] {
            self.p.disc(cx + x * u, cy + 3.6 * u, 1.9 * u, WHITE);
            self.p.segment((cx + (x + 1.5) * u, cy + 3.4 * u), (cx + (x + 1.5) * u, cy - 4.0 * u), 1.0 * u, WHITE);
        }
        self.p.segment((cx - 2.1 * u, cy - 3.6 * u), (cx + 4.5 * u, cy - 3.6 * u), 2.0 * u, WHITE);
    }

    fn notes_header(&self, height: f64) {
        self.backdrop(height, Rgba::hex(0xf8d409), Rgba::hex(0xf1b70d));
    }

    pub(super) fn notes_folder(&self) {
        let head = 42.0;
        self.notes_header(head);
        let native = self.data.notes.is_empty() || self.data.notes.iter().any(|n| n.note_id.is_some());
        let dir = notes_dir();
        let name = if native {
            t("notes.app_name").to_string()
        } else {
            dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        };
        self.folder_sign(27.0, head / 2.0, 16.0);
        self.p.text_mid(&name, 42.0, head / 2.0, Type::semibold(14.0, WHITE).within(self.w - 60.0));
        let rows = if self.large() { 6 } else { 2 };
        if self.data.notes.is_empty() {
            self.hit_all(Action::Note(None));
            let style = Type::regular(13.0, self.p.ink2()).center();
            self.p.text_mid(t("widgets.no_notes"), self.w / 2.0, (self.h + head) / 2.0, style);
            return;
        }
        // Fuera de las notas, un clic abre la app Notas (o la carpeta heredada).
        self.hit_all(if native { Action::Note(None) } else { Action::Open(dir) });
        let step = if self.large() { 49.0 } else { 58.0 };
        for (i, note) in self.data.notes.iter().take(rows).enumerate() {
            let y = head + step * i as f64;
            if i > 0 {
                self.p.hline(18.0, y, self.w - 18.0, self.p.line_color());
            }
            let title = if note.title.is_empty() { t("widgets.empty_note") } else { &note.title };
            let room = self.w - 34.0;
            self.p.text(title, 18.0, y + step / 2.0 - 17.0, Type::semibold(13.0, self.p.ink()).within(room));
            let detail = format!("{}  {}", self.ago(note.modified), note.text);
            self.p.text(&detail, 18.0, y + step / 2.0 + 1.0, Type::regular(11.5, self.p.ink2()).within(room));
            let action = match &note.note_id {
                Some(id) => Action::Note(Some(id.clone())),
                None => Action::Open(note.path.clone()),
            };
            self.hit(0.0, y, self.w, step.min(self.h - y), action);
        }
    }

    pub(super) fn note(&self) {
        self.notes_header(42.0);
        let Some(note) = self.data.notes.first() else {
            self.hit_all(Action::Note(None));
            let style = Type::regular(13.0, self.p.ink2()).center();
            self.p.text_mid(t("widgets.no_notes"), self.w / 2.0, 102.0, style);
            return;
        };
        let action = match &note.note_id {
            Some(id) => Action::Note(Some(id.clone())),
            None => Action::Open(note.path.clone()),
        };
        self.hit_all(action);
        let room = self.w - 34.0;
        let title = if note.title.is_empty() { t("widgets.empty_note") } else { &note.title };
        self.p.text(title, 18.0, 52.0, Type::semibold(13.0, self.p.ink()).within(room));
        self.p.text(&note.text, 18.0, 70.0, Type::regular(12.0, self.p.ink2()).within(room).lines(4));
        self.p.text(&self.ago(note.modified), 18.0, 138.0, Type::regular(11.0, self.p.ink3()).within(room));
    }

    /// «Hoy», «Ayer», «Hace 3 días» o la fecha.
    fn ago(&self, at: i64) -> String {
        let day = self.day_of(at);
        match self.day_of(self.at.now.to_unix()) - day {
            ..=0 => glib::DateTime::from_unix_local(at).map_or_else(|_| t("widgets.today").into(), |d| self.at.time(&d)),
            1 => t("widgets.yesterday").into(),
            n @ 2..=6 => tf("widgets.days_ago", &[("n", &n.to_string())]),
            _ => super::calendar::day_and_month(day),
        }
    }

    fn folder_sign(&self, cx: f64, cy: f64, size: f64) {
        let u = size / 16.0;
        self.stroke_box(cx - 7.5 * u, cy - 4.6 * u, 15.0 * u, 11.0 * u, 2.4 * u, 1.3 * u, WHITE);
        self.p.segment((cx - 6.0 * u, cy - 6.0 * u), (cx - 1.5 * u, cy - 6.0 * u), 1.6 * u, WHITE);
        self.p.hline(cx - 7.5 * u, cy - 1.8 * u, 15.0 * u, WHITE);
    }

    pub(super) fn recent_files(&self) {
        let row = self.p.back(WHITE, Rgba::hex(0x364357)).with_alpha(self.p.wash);
        self.fill(self.p.back(Rgba::hex(0xd9e5f5), Rgba::hex(0x25303f)));
        self.p.text(t("widgets.name_recent_files"), 17.0, 14.0, Type::semibold(14.0, self.p.ink()));
        self.p.icon("dev.malus.Branches", self.w - 40.0, 12.0, 24.0);
        self.hit_all(Action::App(&["dev.malus.Branches"]));
        let files = &self.data.files;
        if files.is_empty() {
            let style = Type::regular(12.0, self.p.ink2()).center().within(self.w - 36.0).lines(2);
            self.p.text_mid(t("widgets.no_files"), self.w / 2.0, (self.h + 42.0) / 2.0, style);
            return;
        }
        let name = |path: &std::path::Path| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let place = |path: &std::path::Path| path.parent().map(name).unwrap_or_default();
        let (x, w) = (12.0, self.w - 24.0);
        if self.small() {
            let file = &files[0];
            self.p.fill_box(x, 46.0, w, 106.0, 32.0, row);
            self.p.icon(&file.icon, x + 10.0, 55.0, 32.0);
            self.p.text(&name(&file.path), x + 11.0, 92.0, Type::semibold(12.0, self.p.ink()).within(w - 20.0).lines(2));
            self.p.text(&place(&file.path), x + 11.0, 126.0, Type::regular(11.0, self.p.ink2()).within(w - 20.0));
            self.hit(x, 46.0, w, 106.0, Action::Open(file.path.clone()));
            return;
        }
        let (rows, step) = if self.large() { (5, 58.0) } else { (2, 54.0) };
        for (i, file) in files.iter().take(rows).enumerate() {
            let y = 46.0 + step * i as f64;
            let h = step - 5.0;
            self.p.fill_box(x, y, w, h, 22.0, row);
            self.p.icon(&file.icon, x + 10.0, y + h / 2.0 - 15.0, 30.0);
            let room = w - 62.0;
            self.p.text(&name(&file.path), x + 50.0, y + h / 2.0 - 17.0, Type::semibold(13.0, self.p.ink()).within(room));
            self.p.text(&place(&file.path), x + 50.0, y + h / 2.0 + 1.0, Type::regular(11.5, self.p.ink2()).within(room));
            self.hit(x, y, w, h, Action::Open(file.path.clone()));
        }
    }

    pub(super) fn tips(&self) {
        self.hit_all(Action::NextTip);
        let n = self.data.tip % TIPS + 1;
        let (title, body) = (t(&format!("widgets.tip.t{n}")), t(&format!("widgets.tip.b{n}")));
        self.backdrop(self.h, Rgba::hex(0xf7cf12), Rgba::hex(0xf09f1c));
        let heading = Type::new(16.0, Weight::Bold, WHITE);
        if self.small() {
            self.p.text(title, 17.0, 17.0, heading.within(self.w - 32.0).lines(6));
            return;
        }
        let top = if self.large() { 180.0 } else { 0.0 };
        if self.large() {
            self.tip_scene(top);
        }
        let style = heading.within(140.0).lines(6);
        self.p.text(title, 18.0, top + 18.0, style);
        self.p.text(body, 176.0, top + 19.0, Type::semibold(12.0, WHITE).within(150.0).lines(8));
    }

    /// Un escritorio en pequeño, para el grande.
    fn tip_scene(&self, h: f64) {
        self.backdrop(h, Rgba::hex(0x5b7fb3), Rgba::hex(0x9ab3cf));
        let paper = Rgba::hex(0xf7f7f9);
        let window = |x: f64, y: f64, w: f64, wh: f64| {
            malus_de_ui::shape::soft_shadow(self.p.cr, x, y, w, wh, 11.0, 10.0);
            self.p.fill_box(x, y, w, wh, 11.0, paper);
            for (i, c) in [0xff5f57, 0xfebc2e, 0x28c840].iter().enumerate() {
                self.p.disc(x + 11.0 + 9.0 * i as f64, y + 11.0, 2.8, Rgba::hex(*c));
            }
        };
        self.p.fill_box(0.0, 0.0, self.w, 11.0, 0.0, WHITE.with_alpha(0.28));
        window(48.0, 34.0, 152.0, 104.0);
        for i in 0..4 {
            let y = 58.0 + 17.0 * f64::from(i);
            self.p.fill_box(58.0, y, 34.0, 8.0, 4.0, Rgba::hex(0xd4d7de));
            self.p.fill_box(102.0, y, 88.0 - 14.0 * f64::from(i % 3), 8.0, 4.0, Rgba::hex(0xe4e6ea));
        }
        window(150.0, 56.0, 146.0, 92.0);
        self.p.fill_box(162.0, 80.0, 56.0, 56.0, 10.0, Rgba::hex(0xf5b820));
        for i in 0..3 {
            self.p.fill_box(228.0, 84.0 + 17.0 * f64::from(i), 56.0 - 12.0 * f64::from(i), 8.0, 4.0, Rgba::hex(0xe0e3e8));
        }
        self.p.fill_box(112.0, h - 22.0, 120.0, 17.0, 7.0, WHITE.with_alpha(0.45));
        for (i, c) in [0x4d9bf5, 0x58c777, 0xf2766b, 0xf5b820, 0x9b7bea].iter().enumerate() {
            self.p.fill_box(118.5 + 22.5 * i as f64, h - 19.5, 12.0, 12.0, 3.6, Rgba::hex(*c));
        }
    }
}
