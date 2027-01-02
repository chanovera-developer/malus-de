//! Guardar, exportar, cerrar y todo lo que toca el archivo en disco.
//!
//! Se escribe en un temporal de la misma carpeta y se cambia por el bueno al final: si algo
//! falla a medias, el archivo de antes sigue entero.

use super::window::Win;
use super::{dialogs, widgets, work};
use gtk4::prelude::*;
use malus_de_common::alert_sound::{play_effect, Effect};
use malus_de_common::file_chooser::ChooserRequest;
use malus_de_common::i18n::{t, tf};
use preview_core::document::{DocKind, Document, Page, PdfSource, Renderer, Source, Values};
use preview_core::formats::Format;
use preview_core::model::export::ModelFormat;
use preview_core::pdf::{self, Options};
use preview_core::raster::ImageFormat;
use preview_core::{Error, Result};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Lo que se escribe.
#[derive(Clone)]
pub enum As {
    Image(ImageFormat, u8),
    Pdf(Options),
    Model(ModelFormat),
}

impl As {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Image(f, _) => f.extension(),
            Self::Pdf(_) => "pdf",
            Self::Model(f) => f.extension(),
        }
    }
}

/// Copia de lo que hay que escribir, para hacerlo en otro hilo.
#[derive(Clone)]
pub struct Snapshot {
    pub pages: Vec<Arc<Page>>,
    pub values: Values,
    pub primary: Option<Arc<PdfSource>>,
    /// Archivo del que salen los metadatos de una imagen.
    pub from: Option<PathBuf>,
}

impl Snapshot {
    pub fn of(d: &Document) -> Self {
        Self { pages: d.pages.clone(), values: d.values.clone(), primary: d.primary.clone(), from: d.path.clone().filter(|_| matches!(d.format, Format::Image | Format::Raw)) }
    }

    pub fn encode(&self, how: &As) -> Result<Vec<u8>> {
        let first = self.pages.first().ok_or_else(|| Error::new(t("preview.nothing_to_save")))?;
        match how {
            As::Pdf(o) => pdf::write(&pdf::Job { pages: self.pages.clone(), values: self.values.clone(), primary: self.primary.clone(), options: o.clone() }),
            As::Image(f, q) => {
                let mut r = Renderer::new();
                r.set_values(self.values.clone());
                r.flatten(first)?.encode(*f, *q)
            }
            As::Model(f) => match &first.source {
                Source::Model(s, _) => preview_core::model::export::write(s, *f),
                _ => Err(Error::Unsupported),
            },
        }
    }

    /// Escribe en `to`, con los metadatos del original si es una imagen.
    pub fn write(&self, to: &Path, how: &As) -> Result<()> {
        let data = self.encode(how)?;
        put(to, &data, self.from.as_deref().filter(|_| matches!(how, As::Image(..))))
    }
}

/// Pone `data` en `to` de una vez. Un enlace simbólico sigue siéndolo y los permisos se quedan.
fn put(to: &Path, data: &[u8], meta: Option<&Path>) -> Result<()> {
    use std::io::Write;
    let to = std::fs::canonicalize(to).unwrap_or_else(|_| to.to_path_buf());
    let dir = to.parent().ok_or_else(|| Error::new("sin carpeta"))?;
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    // Con su extensión al final: exiv2 la mira para algunos formatos.
    let tmp = dir.join(format!(".malus-{}-{name}", std::process::id()));
    let done = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        if let Ok(m) = std::fs::metadata(&to) {
            std::fs::set_permissions(&tmp, m.permissions())?;
        }
        Ok(())
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::new(e));
    }
    if let Some(from) = meta.filter(|m| m.exists()) {
        preview_core::meta::copy(from, &tmp);
    }
    std::fs::rename(&tmp, &to).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        Error::new(e)
    })
}

/// Cómo se guarda un documento sobre su propio archivo; `None` si hay que preguntar dónde.
pub fn in_place(d: &Document) -> Option<As> {
    let path = d.path.as_ref()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match d.kind {
        DocKind::Pdf if ext == "pdf" => Some(As::Pdf(Options { protection: d.protection.clone(), ..Options::default() })),
        // Un GIF o un TIFF con varias imágenes perdería las demás.
        DocKind::Image if d.format == Format::Image && d.pages.len() == 1 => ImageFormat::from_extension(&ext).map(|f| As::Image(f, 92)),
        // Un modelo se pregunta siempre: puede traer animaciones o esqueletos que no se escriben.
        _ => None,
    }
}

/// El formato con el que nace al guardarlo por primera vez.
fn natural(d: &Document) -> As {
    match d.kind {
        DocKind::Image if d.pages.len() == 1 => As::Image(d.path.as_ref().and_then(|p| ImageFormat::from_extension(p.extension()?.to_str()?)).unwrap_or(ImageFormat::Png), 92),
        DocKind::Model => As::Model(ModelFormat::Usda),
        _ => As::Pdf(Options { protection: d.protection.clone(), ..Options::default() }),
    }
}

pub fn stem(d: &Document) -> String {
    Path::new(&d.title).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| t("preview.untitled").into())
}

fn modified_secs(p: &Path) -> Option<i64> {
    std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

impl Win {
    /// Guarda; `then` recibe si quedó guardado.
    pub fn save(self: &Rc<Self>, id: u64, then: impl FnOnce(bool) + 'static) {
        self.canvas.commit_editor();
        let plan = self.with(id, |d| (d.path.clone(), in_place(d), d.is_modified()));
        match plan {
            Some((Some(p), Some(_), false)) if p.exists() => then(true),
            Some((Some(p), Some(how), _)) => self.write(id, p, how, then),
            Some(_) => self.save_as(id, then),
            None => then(false),
        }
    }

    fn save_as(self: &Rc<Self>, id: u64, then: impl FnOnce(bool) + 'static) {
        let Some((how, name, dir)) = self.with(id, |d| (natural(d), stem(d), d.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)))) else { return then(false) };
        let ext = how.extension();
        let mut req = ChooserRequest::save(t("preview.save_title"), format!("{name}.{ext}")).accept_label(t("common.save"));
        if dir.is_some() {
            req = req.folder(dir);
        }
        let w = self.clone();
        malus_de_ui::file_chooser::choose(Some(self.window.upcast_ref()), req, move |paths| {
            let Some(mut p) = paths.into_iter().next() else { return then(false) };
            // Otra extensión que se sabe escribir manda sobre la propuesta; si no, se pone la buena.
            let typed = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let how = match (&how, ImageFormat::from_extension(&typed)) {
                (As::Image(_, q), Some(f)) => As::Image(f, *q),
                _ => how,
            };
            if typed != how.extension() && !matches!(&how, As::Image(f, _) if ImageFormat::from_extension(&typed) == Some(*f)) {
                let mut s = p.into_os_string();
                s.push(format!(".{}", how.extension()));
                p = s.into();
            }
            w.write(id, p, how, then);
        });
    }

    fn write(self: &Rc<Self>, id: u64, to: PathBuf, how: As, then: impl FnOnce(bool) + 'static) {
        let Some((snap, revision)) = self.with(id, |d| (Snapshot::of(d), d.revision)) else { return then(false) };
        let (w, path) = (self.clone(), to.clone());
        work::background(
            move || snap.write(&to, &how),
            move |r| {
                if let Err(e) = r {
                    dialogs::alert(Some(&w), &w.app, t("preview.save_failed"), &e.to_string());
                    return then(false);
                }
                w.with(id, |d| {
                    // Lo que se editó mientras se escribía sigue sin guardar.
                    if d.revision == revision {
                        d.mark_saved();
                    }
                    if d.kind == DocKind::Converted {
                        d.kind = DocKind::Pdf;
                        d.format = Format::Pdf;
                    }
                    if d.kind == DocKind::Image {
                        d.format = Format::Image;
                    }
                    d.title = super::file_name(&path);
                    d.file_size = std::fs::metadata(&path).map_or(d.file_size, |m| m.len());
                    d.changed = modified_secs(&path);
                    d.path = Some(path.clone());
                });
                w.app.set(|s| s.add_recent(&path));
                w.thumbs.sync();
                w.document_changed();
                then(true);
            },
        );
    }

    /// Exporta sin cambiar el documento abierto.
    pub fn export_to(self: &Rc<Self>, snap: Snapshot, to: PathBuf, how: As) {
        let w = self.clone();
        self.toast.show(t("preview.exporting"));
        work::background(
            move || -> Result<usize> {
                // Una imagen por página, numeradas, si van varias.
                if matches!(how, As::Image(..)) && snap.pages.len() > 1 {
                    let n = snap.pages.len();
                    let stem = to.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    for (i, p) in snap.pages.iter().enumerate() {
                        let one = Snapshot { pages: vec![p.clone()], ..snap.clone() };
                        let width = n.to_string().len();
                        one.write(&to.with_file_name(format!("{stem} {:0width$}.{}", i + 1, how.extension())), &how)?;
                    }
                    return Ok(n);
                }
                snap.write(&to, &how).map(|()| 1)
            },
            move |r| match r {
                Ok(1) => w.toast.show(t("preview.exported")),
                Ok(n) => w.toast.show(&tf("preview.exported_n", &[("n", &n.to_string())])),
                Err(e) => {
                    w.toast.hide();
                    dialogs::alert(Some(&w), &w.app, t("preview.export_failed"), &e.to_string());
                }
            },
        );
    }

    pub fn export_pdf(self: &Rc<Self>) {
        self.canvas.commit_editor();
        let Some((snap, name, protection)) = self.canvas.with_doc(|d| (Snapshot::of(d), stem(d), d.protection.clone())) else { return };
        let snap = self.printable(snap);
        let w = self.clone();
        let req = ChooserRequest::save(t("preview.menu_export_pdf"), format!("{name}.pdf")).accept_label(t("common.save"));
        malus_de_ui::file_chooser::choose(Some(self.window.upcast_ref()), req, move |p| {
            if let Some(p) = p.into_iter().next() {
                w.export_to(snap, p, As::Pdf(Options { protection, ..Options::default() }));
            }
        });
    }

    /// Una vista de un modelo, para papel o PDF, es una imagen suya.
    pub fn printable(&self, mut s: Snapshot) -> Snapshot {
        for p in &mut s.pages {
            if let Source::Model(scene, view) = &p.source {
                let img = preview_core::model::render::render(scene, view, 1600, 1200);
                *p = Arc::new(Page::new(Source::Image(img)));
            }
        }
        s
    }

    pub fn duplicate(self: &Rc<Self>) {
        self.canvas.commit_editor();
        let Some((pages, values, kind, title)) = self.canvas.with_doc(|d| (d.pages.clone(), d.values.clone(), d.kind, d.title.clone())) else { return };
        // Nace del mismo contenido, sin archivo: al guardar pregunta dónde.
        let mut d = Document::from_image(preview_core::raster::Raster::filled(1, 1, [255; 4]), "");
        d.pages.clear();
        d.insert_pages(0, pages, &values);
        d.kind = if kind == DocKind::Converted { DocKind::Pdf } else { kind };
        if let Some(old) = self.canvas.with_doc(|o| (o.format, o.primary.clone(), o.outline.clone(), o.info.clone(), o.protection.clone())) {
            (d.format, d.primary, d.outline, d.info, d.protection) = old;
        }
        let p = Path::new(&title);
        let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        d.title = tf("preview.copy_name", &[("name", &p.file_stem().unwrap_or_default().to_string_lossy())]) + &ext;
        Win::new(&self.app).add_documents(vec![d]);
    }

    pub fn rename(self: &Rc<Self>) {
        let Some(old) = self.canvas.with_doc(|d| d.path.clone()).flatten() else { return };
        let id = self.doc_id();
        let w = self.clone();
        dialogs::ask_text(self, t("preview.rename_title"), &super::file_name(&old), t("preview.menu_rename_ok"), move |name| {
            let Some(name) = malus_de_common::file_chooser::sanitize_save_filename(name) else { return Some(t("preview.bad_name").into()) };
            let to = old.with_file_name(name);
            if to == old {
                return None;
            }
            if to.exists() {
                return Some(t("preview.name_taken").into());
            }
            match std::fs::rename(&old, &to) {
                Ok(()) => {
                    w.moved(id, &old, &to);
                    None
                }
                Err(e) => Some(e.to_string()),
            }
        });
    }

    pub fn move_to(self: &Rc<Self>) {
        let Some(old) = self.canvas.with_doc(|d| d.path.clone()).flatten() else { return };
        let (id, w) = (self.doc_id(), self.clone());
        malus_de_ui::file_chooser::choose(Some(self.window.upcast_ref()), ChooserRequest::open_folder(t("preview.move_title")).accept_label(t("preview.move_ok")), move |p| {
            let Some(dir) = p.into_iter().next() else { return };
            let to = dir.join(old.file_name().unwrap_or_default());
            if to == old {
                return;
            }
            if to.exists() {
                dialogs::alert(Some(&w), &w.app, t("preview.move_failed"), t("preview.name_taken"));
                return;
            }
            let (from, dest) = (gtk4::gio::File::for_path(&old), gtk4::gio::File::for_path(&to));
            let (w, old) = (w.clone(), old.clone());
            // `gio` copia y borra si es otro disco.
            work::background(
                move || from.move_(&dest, gtk4::gio::FileCopyFlags::NONE, gtk4::gio::Cancellable::NONE, None).map_err(|e| e.to_string()),
                move |r| match r {
                    Ok(()) => {
                        w.moved(id, &old, &to);
                        w.toast.show(t("preview.moved"));
                    }
                    Err(e) => dialogs::alert(Some(&w), &w.app, t("preview.move_failed"), &e),
                },
            );
        });
    }

    fn moved(self: &Rc<Self>, id: u64, old: &Path, to: &Path) {
        self.with(id, |d| {
            d.path = Some(to.to_path_buf());
            d.title = super::file_name(to);
        });
        self.app.set(|s| {
            if let Some(r) = s.documents.remove(old) {
                s.remember(to, r);
            }
            s.recents.retain(|r| r != old);
            s.add_recent(to);
        });
        self.thumbs.sync();
        self.document_changed();
    }

    pub fn revert(self: &Rc<Self>) {
        let w = self.clone();
        let id = self.doc_id();
        dialogs::confirm(self, t("preview.revert_title"), t("preview.revert_body"), t("preview.menu_revert"), true, move || w.reload(id));
    }

    /// Vuelve a leer el archivo.
    fn reload(self: &Rc<Self>, id: u64) {
        let Some((path, pass)) = self.with(id, |d| (d.path.clone(), d.primary.as_ref().and_then(|p| p.password.clone()))) else { return };
        let Some(path) = path else { return };
        let w = self.clone();
        work::background(
            move || Document::open(&path, pass.as_deref()),
            move |r| match r {
                Ok(mut new) => {
                    let at = w.canvas.current();
                    new.id = id;
                    w.with(id, |d| *d = new);
                    w.canvas.clear_selection();
                    if w.doc_id() == id {
                        w.canvas.show(id, at);
                    }
                    w.pages_changed();
                }
                Err(e) => dialogs::alert(Some(&w), &w.app, t("preview.reload_failed"), &e.to_string()),
            },
        );
    }

    /// Al volver a la ventana: lo que otro programa cambió se vuelve a leer si aquí no se tocó.
    pub fn check_changed_on_disk(self: &Rc<Self>) {
        let list: Vec<(u64, bool)> = self
            .docs
            .borrow()
            .iter()
            .filter_map(|d| {
                let now = modified_secs(d.path.as_ref()?)?;
                (Some(now) != d.changed).then_some((d.id, d.is_modified()))
            })
            .collect();
        for (id, edited) in list {
            if edited {
                // Solo se avisa una vez; al guardar manda lo de aquí.
                let now = self.with(id, |d| d.path.as_ref().and_then(|p| modified_secs(p))).flatten();
                self.with(id, |d| d.changed = now);
                self.toast.show(t("preview.changed_on_disk"));
            } else {
                self.reload(id);
            }
        }
    }

    pub fn trash(self: &Rc<Self>) {
        let Some(path) = self.canvas.with_doc(|d| d.path.clone()).flatten() else { return };
        let (id, w) = (self.doc_id(), self.clone());
        dialogs::confirm(self, &tf("preview.trash_title", &[("name", &super::file_name(&path))]), t("preview.trash_body"), t("preview.menu_trash"), true, move || {
            match gtk4::gio::File::for_path(&path).trash(gtk4::gio::Cancellable::NONE) {
                Ok(()) => {
                    play_effect(Effect::MoveToTrash);
                    w.drop_document(id);
                }
                Err(e) => dialogs::alert(Some(&w), &w.app, t("preview.trash_failed"), e.message()),
            }
        });
    }

    // ---- Cerrar ----

    pub fn close_document(self: &Rc<Self>, id: u64) {
        let w = self.clone();
        self.settle(id, move |ok| {
            if ok {
                w.drop_document(id);
            }
        });
    }

    /// Si tiene cambios, pregunta o guarda automáticamente según `ask_to_keep_changes`.
    /// `then(true)`: se puede cerrar.
    fn settle(self: &Rc<Self>, id: u64, then: impl FnOnce(bool) + 'static) {
        self.canvas.commit_editor();
        let Some((dirty, title, redacted, can_save_in_place)) = self.with(id, |d| {
            (
                d.is_modified(),
                d.title.clone(),
                d.pages.iter().any(|p| p.has_redactions()),
                in_place(d).is_some(),
            )
        }) else {
            return then(true);
        };
        if !dirty {
            return then(true);
        }
        let ask = malus_de_common::config::DesktopDockConfig::load().ask_to_keep_changes;
        if !should_prompt_before_close(ask, can_save_in_place, redacted) {
            return self.save(id, then);
        }
        if self.doc_id() != id {
            self.show_document(id, None);
        }
        let w = self.clone();
        let body = t(if redacted { "preview.close_body_redacted" } else { "preview.close_body" });
        dialogs::save_changes(self, &tf("preview.close_title", &[("name", &title)]), body, move |choice| match choice {
            Some(true) => w.save(id, then),
            Some(false) => then(true),
            None => then(false),
        });
    }

    /// Cierra la ventana tras preguntar por cada documento con cambios.
    pub fn close(self: &Rc<Self>, then: impl Fn(bool) + 'static) {
        self.close_next(Rc::new(then), Vec::new());
    }

    fn close_next(self: &Rc<Self>, then: Rc<dyn Fn(bool)>, done: Vec<u64>) {
        let next = self.docs.borrow().iter().find(|d| d.is_modified() && !done.contains(&d.id)).map(|d| d.id);
        let Some(id) = next else {
            self.closing.set(true);
            self.window.close();
            return then(true);
        };
        let w = self.clone();
        self.settle(id, move |ok| {
            if !ok {
                return then(false);
            }
            let mut done = done;
            done.push(id);
            w.close_next(then, done);
        });
    }
}

/// Determina si al cerrar un documento modificado hay que preguntar al usuario o guardar
/// automáticamente (según «Preguntar si se guardan los cambios al cerrar los documentos»).
/// Las censuras permanentes (`has_redactions`) y los documentos sin archivo de destino siempre
/// preguntan para evitar pérdida de datos o sobreescrituras irreversibles.
fn should_prompt_before_close(
    ask_to_keep_changes: bool,
    has_in_place_target: bool,
    has_redactions: bool,
) -> bool {
    ask_to_keep_changes || !has_in_place_target || has_redactions
}

/// Tamaño legible para el inspector: redondo y exacto.
pub fn size_text(n: u64) -> String {
    format!("{} ({} {})", widgets::bytes(n), widgets::grouped(n), t("preview.bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use preview_core::raster::Raster;

    #[test]
    fn a_saved_image_replaces_the_file_and_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("malus-preview-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.png");
        std::fs::write(&p, b"viejo").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        let d = Document::from_image(Raster::filled(8, 4, [0, 0, 255, 255]), "a");
        Snapshot::of(&d).write(&p, &As::Image(ImageFormat::Png, 90)).unwrap();
        let back = Document::open(&p, None).unwrap();
        assert_eq!(back.pages[0].size(), (8.0, 4.0));
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no quedan temporales");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_what_can_be_written_back_is_saved_in_place() {
        let mut d = Document::from_image(Raster::filled(2, 2, [0; 4]), "x");
        assert!(in_place(&d).is_none(), "sin archivo");
        d.path = Some("/tmp/x.jpg".into());
        assert!(matches!(in_place(&d), Some(As::Image(ImageFormat::Jpeg, _))));
        d.path = Some("/tmp/x.psd".into());
        assert!(in_place(&d).is_none());
        d.kind = DocKind::Converted;
        d.path = Some("/tmp/x.docx".into());
        assert!(in_place(&d).is_none(), "el original no se toca");
    }

    #[test]
    fn ask_to_keep_changes_controls_auto_save_on_close() {
        assert!(!should_prompt_before_close(false, true, false));
        assert!(should_prompt_before_close(true, true, false));
        assert!(should_prompt_before_close(false, false, false));
        assert!(should_prompt_before_close(false, true, true));
    }
}
