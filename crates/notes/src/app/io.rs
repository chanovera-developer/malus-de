//! Exportar (PDF, Markdown, texto), importar (Markdown, texto, HTML), imprimir (`⌘P`) y compartir (Fase 6, ADR 0029).

use super::{draw, media, rows, widgets, Ui};
use gtk4::prelude::*;
use gtk4::{gio, Button, PrintOperation, PrintOperationAction};
use malus_de_common::i18n::{t, tf};
use notes_core::doc::{self, Block, Style};
use notes_core::when;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Exporta la nota actual a PDF, Markdown o texto plano.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Pdf,
    Markdown,
    Text,
}

impl Ui {
    pub fn export_note(&self, kind: ExportKind) {
        self.save();
        let Some(id) = self.note.borrow().clone() else { return };
        let (title, blocks, files_dir) = {
            let store = self.store.borrow();
            let Some(note) = store.note(&id) else { return };
            let title = rows::title_of(note);
            let blocks = self.shell.view.blocks();
            (title, blocks, store.files_dir(&id))
        };
        let ext = match kind {
            ExportKind::Pdf => "pdf",
            ExportKind::Markdown => "md",
            ExportKind::Text => "txt",
        };
        let safe: String = title.chars().map(|c| if c == '/' || c == '\0' { '-' } else { c }).collect();
        let dialog = gtk4::FileDialog::builder().initial_name(format!("{safe}.{ext}")).modal(true).build();
        let me = self.me.clone();
        dialog.save(Some(&self.shell.window), gio::Cancellable::NONE, move |r| {
            let Some(to) = r.ok().and_then(|f| f.path()) else { return };
            let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let res = match kind {
                ExportKind::Pdf => write_pdf(&to, &blocks, &files_dir),
                ExportKind::Markdown => {
                    let md = notes_core::markdown::write(&blocks, |b| match b {
                        Block::Attachment(a) => Some(a.file.clone()),
                        _ => None,
                    });
                    std::fs::write(&to, md)
                }
                ExportKind::Text => std::fs::write(&to, doc::plain_text(&blocks)),
            };
            if let Some(ui) = me.upgrade() {
                match res {
                    Ok(()) => ui.shell.toast.show(&tf("notes.export_done", &[("name", &name)])),
                    Err(e) => ui.shell.toast.show(&tf("notes.export_failed", &[("error", &e.to_string())])),
                }
            }
        });
    }

    pub fn import_notes(&self, markdown_only: bool) {
        let dialog = gtk4::FileDialog::builder()
            .title(t(if markdown_only { "notes.menu_import_markdown" } else { "notes.menu_import" }))
            .modal(true)
            .build();
        let filter = gtk4::FileFilter::new();
        if markdown_only {
            filter.add_suffix("md");
            filter.add_suffix("markdown");
        } else {
            filter.add_suffix("md");
            filter.add_suffix("markdown");
            filter.add_suffix("txt");
            filter.add_suffix("html");
            filter.add_suffix("htm");
        }
        let filters = gio::ListStore::new::<gtk4::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        let me = self.me.clone();
        dialog.open_multiple(Some(&self.shell.window), gio::Cancellable::NONE, move |r| {
            let (Ok(list), Some(ui)) = (r, me.upgrade()) else { return };
            let mut last_id = None;
            let folder = ui.target_folder();
            for i in 0..list.n_items() {
                let Some(path) = list.item(i).and_downcast::<gio::File>().and_then(|f| f.path()) else { continue };
                match std::fs::read_to_string(&path) {
                    Ok(raw) => {
                        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
                        let blocks = if ext == "html" || ext == "htm" {
                            html_to_blocks(&raw)
                        } else if ext == "txt" {
                            raw.lines().enumerate().map(|(idx, line)| Block::paragraph(if idx == 0 { Style::Title } else { Style::Body }, line)).collect()
                        } else {
                            notes_core::markdown::read(&raw)
                        };
                        let id = ui.store.borrow_mut().create(&folder, when::now());
                        ui.store.borrow_mut().set_blocks(&id, blocks, when::now());
                        last_id = Some(id);
                    }
                    Err(e) => ui.shell.toast.show(&tf("notes.import_failed", &[("error", &e.to_string())])),
                }
            }
            if let Some(id) = last_id {
                ui.refresh_folders();
                ui.refresh_list();
                ui.open_note(Some(&id));
                ui.flush();
                ui.shell.toast.show(t("notes.import_done"));
            }
        });
    }

    pub fn print_note(&self) {
        self.save();
        let Some(id) = self.note.borrow().clone() else { return };
        let blocks = self.shell.view.blocks();
        let files_dir = self.store.borrow().files_dir(&id);
        let op = PrintOperation::new();
        op.set_n_pages(1);
        let b = Rc::new(blocks);
        op.connect_draw_page(move |_, ctx, _| {
            let cr = ctx.cairo_context();
            render_blocks_to_cairo(&cr, &b, &files_dir, ctx.width(), ctx.height());
        });
        if let Err(e) = op.run(PrintOperationAction::PrintDialog, Some(&self.shell.window)) {
            self.shell.toast.show(&tf("notes.print_failed", &[("error", &e.to_string())]));
        }
    }

    pub fn share_menu(&self, anchor: &Button) {
        let Some(id) = self.note.borrow().clone() else { return };
        let title = self.store.borrow().note(&id).map(rows::title_of).unwrap_or_default();
        let m = widgets::Menu::with_arrow();
        m.set_width(276);

        // Cabecera estilo globo de Compartir de macOS: icono de Notas + título + subtítulo.
        let head = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(6)
            .margin_end(6)
            .build();
        let icon_img = gtk4::Image::builder()
            .pixel_size(38)
            .valign(gtk4::Align::Center)
            .build();
        if let Some(tex) = share_notes_icon_texture(38) {
            icon_img.set_paintable(Some(&tex));
        } else {
            icon_img.set_icon_name(Some("dev.malus.Notes"));
        }
        let titles = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(1)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .build();
        let title_lbl = gtk4::Label::builder()
            .label(&title)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["nt-share-title"])
            .build();
        let sub_lbl = gtk4::Label::builder()
            .label(t("notes.app_name"))
            .xalign(0.0)
            .css_classes(["nt-share-sub"])
            .build();
        titles.append(&title_lbl);
        titles.append(&sub_lbl);
        head.append(&icon_img);
        head.append(&titles);
        m.add(&head);
        m.sep();

        let (me, nid) = (self.me.clone(), id.clone());
        m.themed_item(t("notes.share_mail"), "mail-send-symbolic", move || {
            if let Some(ui) = me.upgrade() {
                let title = ui.store.borrow().note(&nid).map(rows::title_of).unwrap_or_default();
                let body = doc::plain_text(&ui.shell.view.blocks());
                let uri = format!(
                    "mailto:?subject={}&body={}",
                    malus_de_common::canopy::url_encode(&title),
                    malus_de_common::canopy::url_encode(&body)
                );
                gtk4::UriLauncher::new(&uri).launch(Some(&ui.shell.window), gio::Cancellable::NONE, |_| {});
            }
        });
        let (me, nid) = (self.me.clone(), id);
        m.themed_item(t("notes.share_open_copy"), "document-send-symbolic", move || {
            if let Some(ui) = me.upgrade() {
                let title = ui.store.borrow().note(&nid).map(rows::title_of).unwrap_or_else(|| "nota".into());
                let safe: String = title.chars().map(|c| if c == '/' || c == '\0' { '-' } else { c }).collect();
                let tmp = std::env::temp_dir().join(format!("{safe}.pdf"));
                let blocks = ui.shell.view.blocks();
                let files_dir = ui.store.borrow().files_dir(&nid);
                if write_pdf(&tmp, &blocks, &files_dir).is_ok() {
                    let l = gtk4::FileLauncher::new(Some(&gio::File::for_path(&tmp)));
                    l.set_always_ask(true);
                    l.launch(Some(&ui.shell.window), gio::Cancellable::NONE, |_| {});
                }
            }
        });
        m.sep();
        let me = self.me.clone();
        m.themed_item(t("notes.share_copy_text"), "edit-copy-symbolic", move || {
            if let Some(ui) = me.upgrade() {
                let text = doc::plain_text(&ui.shell.view.blocks());
                ui.shell.view.clipboard().set_text(&text);
                ui.shell.toast.show(t("notes.copied"));
            }
        });
        m.themed_action(&self.app, t("notes.share_copy_md"), "edit-copy-symbolic", "copy-markdown");
        m.themed_action(&self.app, t("notes.menu_export_pdf"), "document-save-symbolic", "export-pdf");
        m.themed_action(&self.app, t("notes.menu_export_markdown"), "document-save-symbolic", "export-markdown");
        m.themed_action(&self.app, t("notes.menu_print"), "printer-symbolic", "print");
        m.popup(anchor, None);
    }
}

fn share_notes_icon_texture(pixel_size: i32) -> Option<gtk4::gdk::Texture> {
    use gtk4::gdk_pixbuf::prelude::PixbufLoaderExt;
    let loader = gtk4::gdk_pixbuf::PixbufLoader::new();
    loader.set_size(128, 128);
    loader.write(include_str!("../../../../data/icons/notes-logo.svg").as_bytes()).ok()?;
    loader.close().ok()?;
    let pb = loader.pixbuf()?;
    let dark = libadwaita::StyleManager::default().is_dark();
    let pad = 2;
    malus_de_ui::app_icon::tile_for_app(&pb, "dev.malus.Notes", pixel_size - pad * 2, pad, dark)
}

/// Convierte HTML sencillo a bloques de nota quitando etiquetas y respetando saltos de párrafo.
fn html_to_blocks(html: &str) -> Vec<Block> {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in html.chars() {
        if ch == '<' {
            in_tag = true;
            tag.clear();
        } else if ch == '>' {
            in_tag = false;
            let t = tag.trim().to_ascii_lowercase();
            if t.starts_with("br") || t.starts_with("/p") || t.starts_with("/div") || t.starts_with("/h") || t.starts_with("/li") {
                text.push('\n');
            }
        } else if in_tag {
            tag.push(ch);
        } else {
            text.push(ch);
        }
    }
    let decoded = text
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    let lines: Vec<&str> = decoded.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return vec![Block::paragraph(Style::Title, "")];
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| Block::paragraph(if i == 0 { Style::Title } else { Style::Body }, l))
        .collect()
}

/// Genera un PDF multipágina A4 con PangoCairo (texto, listas, tablas, imágenes y dibujos).
pub fn write_pdf(path: &Path, blocks: &[Block], files_dir: &Path) -> std::io::Result<()> {
    const A4_W: f64 = 595.28;
    const A4_H: f64 = 841.89;
    let surface = cairo::PdfSurface::new(A4_W, A4_H, path).map_err(|e| std::io::Error::other(e.to_string()))?;
    let cr = cairo::Context::new(&surface).map_err(|e| std::io::Error::other(e.to_string()))?;
    render_blocks_to_cairo(&cr, blocks, files_dir, A4_W, A4_H);
    surface.finish();
    Ok(())
}

fn render_blocks_to_cairo(cr: &gtk4::cairo::Context, blocks: &[Block], files_dir: &Path, page_w: f64, page_h: f64) {
    let margin = 48.0;
    let usable_w = (page_w - 2.0 * margin).max(120.0);
    let mut y = margin;
    let check_page = |cr: &gtk4::cairo::Context, y: &mut f64, need: f64| {
        if *y + need > page_h - margin {
            let _ = cr.show_page();
            *y = margin;
        }
    };

    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                let text = p.text();
                let prefix = match p.style {
                    Style::Bullet => "• ",
                    Style::Dash => "– ",
                    Style::Check => if p.checked { "☑ " } else { "☐ " },
                    _ => "",
                };
                let full = format!("{prefix}{text}");
                let layout = pangocairo::functions::create_layout(cr);
                let size = match p.style {
                    Style::Title => 20,
                    Style::Heading => 15,
                    Style::Subheading => 13,
                    Style::Mono => 10,
                    _ => 11,
                };
                let family = if p.style == Style::Mono { "monospace" } else { "Inter" };
                let weight = if matches!(p.style, Style::Title | Style::Heading | Style::Subheading) { "Bold" } else { "" };
                let desc = gtk4::pango::FontDescription::from_string(&format!("{family} {weight} {size}"));
                layout.set_font_description(Some(&desc));
                let indent = f64::from(p.indent) * 18.0;
                layout.set_width(((usable_w - indent) * f64::from(gtk4::pango::SCALE)) as i32);
                layout.set_text(if full.is_empty() { " " } else { &full });
                let (_, ext) = layout.pixel_extents();
                let h = f64::from(ext.height()).max(f64::from(size) * 1.4);
                check_page(cr, &mut y, h + 6.0);
                cr.set_source_rgb(0.11, 0.11, 0.12);
                cr.move_to(margin + indent, y);
                pangocairo::functions::show_layout(cr, &layout);
                y += h + if p.style == Style::Title { 10.0 } else { 5.0 };
            }
            Block::Divider => {
                check_page(cr, &mut y, 18.0);
                cr.set_source_rgb(0.82, 0.82, 0.85);
                cr.set_line_width(1.0);
                cr.move_to(margin, y + 8.0);
                cr.line_to(margin + usable_w, y + 8.0);
                let _ = cr.stroke();
                y += 18.0;
            }
            Block::Table(t) => {
                let cols = t.columns().max(1);
                let cw = usable_w / cols as f64;
                for row in &t.rows {
                    let rh = 24.0;
                    check_page(cr, &mut y, rh + 2.0);
                    for (ci, cell) in row.iter().enumerate() {
                        let cx = margin + ci as f64 * cw;
                        cr.set_source_rgb(0.80, 0.80, 0.84);
                        cr.set_line_width(0.8);
                        cr.rectangle(cx, y, cw, rh);
                        let _ = cr.stroke();
                        let layout = pangocairo::functions::create_layout(cr);
                        layout.set_font_description(Some(&gtk4::pango::FontDescription::from_string("Inter 9.5")));
                        layout.set_width(((cw - 8.0) * f64::from(gtk4::pango::SCALE)) as i32);
                        layout.set_text(&doc::runs_text(cell));
                        cr.set_source_rgb(0.11, 0.11, 0.12);
                        cr.move_to(cx + 4.0, y + 4.0);
                        pangocairo::functions::show_layout(cr, &layout);
                    }
                    y += rh;
                }
                y += 10.0;
            }
            Block::Attachment(a) => {
                let path = files_dir.join(&a.file);
                if a.kind() == doc::Kind::Image {
                    if let Some(surf) = media::Pixels::load(&path, 1200).and_then(media::Pixels::surface) {
                        let (iw, ih) = (f64::from(surf.width()), f64::from(surf.height()));
                        let scale = (usable_w / iw).min(260.0 / ih).min(1.0);
                        let (dw, dh) = (iw * scale, ih * scale);
                        check_page(cr, &mut y, dh + 12.0);
                        if cr.save().is_ok() {
                            cr.translate(margin, y);
                            media::cover(cr, &surf, dw, dh, 6.0);
                            let _ = cr.restore();
                        }
                        y += dh + 10.0;
                        continue;
                    }
                }
                check_page(cr, &mut y, 22.0);
                let layout = pangocairo::functions::create_layout(cr);
                layout.set_font_description(Some(&gtk4::pango::FontDescription::from_string("Inter 10")));
                layout.set_text(&format!("📎 {}", a.name));
                cr.set_source_rgb(0.35, 0.35, 0.40);
                cr.move_to(margin, y);
                pangocairo::functions::show_layout(cr, &layout);
                y += 22.0;
            }
            Block::Drawing(d) => {
                let path = files_dir.join(d.file());
                if let Ok(canvas) = notes_core::ink::load(&path) {
                    let dh = f64::from(d.height).min(280.0);
                    check_page(cr, &mut y, dh + 12.0);
                    if cr.save().is_ok() {
                        cr.translate(margin, y);
                        draw::paint_canvas(cr, &canvas, None, None);
                        let _ = cr.restore();
                    }
                    y += dh + 10.0;
                }
            }
            Block::Unknown(_) => {}
        }
    }
    let _ = PathBuf::new();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_import_extracts_paragraphs() {
        let blocks = html_to_blocks("<h1>Título</h1><p>Hola &amp; adiós</p>");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].as_paragraph().unwrap().text(), "Título");
        assert_eq!(blocks[1].as_paragraph().unwrap().text(), "Hola & adiós");
    }
}
