//! Imprimir con el diálogo de GTK: cada página, centrada y a lo que quepa en el papel.

use super::dialogs;
use super::save::Snapshot;
use super::window::Win;
use gtk4::prelude::*;
use malus_de_common::config::{PrintersConfig, LAST_USED_PRINTER};
use malus_de_common::i18n::t;
use preview_core::document::Renderer;
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static LAST: RefCell<Option<(gtk4::PrintSettings, gtk4::PageSetup)>> = const { RefCell::new(None) };
}

/// Con «Última impresora utilizada» en Ajustes, la que se acaba de usar pasa a ser la predeterminada.
fn note_used(printer: Option<glib::GString>) {
    let Some(printer) = printer.filter(|p| !p.starts_with('-')) else { return };
    if PrintersConfig::load().default_printer == LAST_USED_PRINTER {
        std::thread::spawn(move || std::process::Command::new("lpoptions").args(["-d", &printer]).stdout(std::process::Stdio::null()).status());
    }
}

pub fn run(win: &Rc<Win>) {
    win.canvas.commit_editor();
    let Some((snap, title)) = win.canvas.with_doc(|d| (Snapshot::of(d), d.title.clone())) else { return };
    let snap = win.printable(snap);
    let op = gtk4::PrintOperation::new();
    op.set_job_name(&title);
    op.set_n_pages(snap.pages.len() as i32);
    op.set_current_page(win.canvas.current() as i32);
    op.set_embed_page_setup(true);
    op.set_unit(gtk4::Unit::Points);
    op.set_allow_async(true);
    match LAST.with(|l| l.borrow().clone()) {
        Some((s, p)) => {
            op.set_print_settings(Some(&s));
            op.set_default_page_setup(Some(&p));
        }
        None => {
            // La primera vez, el papel de Ajustes, tumbado si la página lo está.
            let p = gtk4::PageSetup::new();
            p.set_paper_size_and_default_margins(&gtk4::PaperSize::new(Some(PrintersConfig::load().paper_name())));
            if snap.pages.first().is_some_and(|p| p.size().0 > p.size().1) {
                p.set_orientation(gtk4::PageOrientation::Landscape);
            }
            op.set_default_page_setup(Some(&p));
        }
    }
    let r = RefCell::new(Renderer::new());
    r.borrow_mut().set_values(snap.values.clone());
    op.connect_draw_page(move |_, ctx, i| {
        let Some(p) = snap.pages.get(i as usize) else { return };
        let cr = ctx.cairo_context();
        let (w, h) = p.size();
        let (pw, ph) = (w * p.points(), h * p.points());
        let (aw, ah) = (ctx.width(), ctx.height());
        // Se reduce si no cabe; ampliar, solo una imagen pequeña no: sale a su tamaño.
        let k = (aw / pw).min(ah / ph).min(1.0);
        cr.translate((aw - pw * k) / 2.0, (ah - ph * k) / 2.0);
        cr.scale(k * p.points(), k * p.points());
        r.borrow_mut().paint_all(&cr, p, true);
    });
    let w = win.clone();
    op.connect_done(move |op, res| match res {
        gtk4::PrintOperationResult::Apply => {
            if let (Some(s), p) = (op.print_settings(), op.default_page_setup()) {
                note_used(s.printer());
                LAST.with(|l| *l.borrow_mut() = Some((s, p)));
            }
        }
        gtk4::PrintOperationResult::Error => dialogs::alert(Some(&w), &w.app, t("preview.print_failed"), ""),
        _ => {}
    });
    if let Err(e) = op.run(gtk4::PrintOperationAction::PrintDialog, Some(&win.window)) {
        dialogs::alert(Some(win), &win.app, t("preview.print_failed"), e.message());
    }
}
