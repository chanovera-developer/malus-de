//! Menú de compartir: el documento, a quién y «Copiar».

use super::inspector::format_name;
use super::save::{in_place, Snapshot};
use super::widgets::{self, Menu};
use super::window::Win;
use super::{dialogs, work};
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Orientation};
use malus_de_common::i18n::t;
use std::path::PathBuf;
use std::rc::Rc;

/// Archivo que se comparte: el del documento si está guardado; si no, una copia de lo que se ve.
fn with_file(win: &Rc<Win>, f: impl FnOnce(&Rc<Win>, PathBuf) + 'static) {
    win.canvas.commit_editor();
    let Some((path, dirty, snap, how, title)) = win.canvas.with_doc(|d| (d.path.clone(), d.is_modified(), Snapshot::of(d), in_place(d), super::save::stem(d))) else { return };
    if let Some(p) = path.filter(|p| !dirty && p.exists()) {
        return f(win, p);
    }
    let image = snap.pages.len() == 1 && snap.pages[0].image().is_some();
    let how = how.unwrap_or(if image { super::save::As::Image(preview_core::raster::ImageFormat::Png, 90) } else { super::save::As::Pdf(Default::default()) });
    let snap = win.printable(snap);
    let dir = glib::user_cache_dir().join("malus-de/preview-share");
    let to = dir.join(format!("{title}.{}", how.extension()));
    let w = win.clone();
    let out = to.clone();
    work::background(
        move || {
            // Las copias de la vez anterior ya no hacen falta.
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).map_err(preview_core::Error::new)?;
            snap.write(&out, &how)
        },
        move |r| match r {
            Ok(()) => f(&w, to),
            Err(e) => dialogs::alert(Some(&w), &w.app, t("preview.share_failed"), &e.to_string()),
        },
    );
}

fn spawn(win: &Rc<Win>, cmd: &mut std::process::Command) {
    match cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
        // Se recoge al acabar para no dejar un zombi.
        Ok(mut c) => drop(std::thread::spawn(move || drop(c.wait()))),
        Err(e) => dialogs::alert(Some(win), &win.app, t("preview.share_failed"), &e.to_string()),
    }
}

pub fn show(win: &Rc<Win>) {
    let m = Menu::new();
    m.pop.set_width(240);
    let Some((title, kind)) = win.canvas.with_doc(|d| {
        let ext = d.path.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "png".into());
        (d.title.clone(), format!("{} · {}", format_name(d.format, &ext), widgets::bytes(d.file_size)))
    }) else {
        return;
    };
    let head = GtkBox::builder().spacing(9).css_classes(["pv-share-head"]).build();
    let icon = match win.canvas.current_page() {
        Some(p) if p.image().is_some() => {
            let img = p.image().map(|i| {
                let k = (72.0 / i.width.max(i.height) as f64).min(1.0);
                i.resized(((i.width as f64 * k) as usize).max(1), ((i.height as f64 * k) as usize).max(1))
            });
            let pic = gtk4::Picture::builder().width_request(36).height_request(36).can_shrink(true).build();
            pic.set_paintable(img.map(|i| super::canvas::texture(&i)).as_ref());
            pic.upcast::<gtk4::Widget>()
        }
        _ => widgets::image("document", 28).upcast(),
    };
    head.append(&icon);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).valign(gtk4::Align::Center).build();
    let l = widgets::one_line(&title, "pv-row-title");
    l.set_max_width_chars(24);
    texts.append(&l);
    texts.append(&widgets::label(&kind, "pv-dim"));
    head.append(&texts);
    m.add(&head);
    m.sep();
    let w = win.clone();
    m.item(t("preview.share_link"), "network-wireless-symbolic", false, move || with_file(&w, |w, p| spawn(w, std::process::Command::new(malus_de_common::paths::binary("malus-de-branches")).arg("--share").arg(p))));
    if glib::find_program_in_path("xdg-email").is_some() {
        let w = win.clone();
        m.item(t("preview.share_mail"), "mail-unread-symbolic", false, move || with_file(&w, |w, p| spawn(w, std::process::Command::new("xdg-email").arg("--attach").arg(p))));
    }
    m.sep();
    let w = win.clone();
    m.item(t("preview.share_copy"), "edit-copy-symbolic", false, move || {
        with_file(&w, |w, p| {
            let list = gtk4::gdk::FileList::from_array(&[gtk4::gio::File::for_path(&p)]);
            w.window.clipboard().set(&list);
            w.toast.show(t("preview.copied"));
        })
    });
    let w = win.clone();
    m.item(t("preview.share_open_with"), "document-open-symbolic", false, move || {
        with_file(&w, |w, p| {
            let l = gtk4::FileLauncher::new(Some(&gtk4::gio::File::for_path(p)));
            l.set_always_ask(true);
            l.launch(Some(&w.window), gtk4::gio::Cancellable::NONE, |_| {});
        })
    });
    let shown = win.tools.root.is_visible() && win.tools.share.is_mapped() && win.tools.share.is_child_visible();
    if shown {
        m.popup(&win.tools.share, None);
    } else {
        m.popup(&win.canvas, Some((f64::from(win.canvas.width()) / 2.0, 0.0)));
    }
}
