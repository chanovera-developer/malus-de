//! Aviso de «Vaciar basurero», como el del Finder: el icono del basurero, la pregunta y dos cápsulas
//! del mismo ancho. Lo usan el Dock, el menú de Branches de la barra superior y la propia app.
//!
//! Medidas y animación salen de una grabación de macOS. La animación la pone el compositor, que
//! reconoce la ventana por su título (`dialogs.empty_trash_title`).

use gtk4::prelude::*;
use gtk4::{gio, glib, Align, Application, ApplicationWindow, Box as GtkBox, Image, Label, Orientation, Window};
use malus_de_common::i18n::t;
use malus_de_ui::surface::Pill;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Ancho del aviso.
const WIDTH: i32 = 304;
/// De los bordes a los botones; los textos y el icono van `TEXT_INDENT` más adentro.
const PADDING: i32 = 16;
const TEXT_INDENT: i32 = 4;
const ICON_SIZE: i32 = 64;

thread_local! {
    /// El aviso abierto: pedirlo otra vez lo trae al frente.
    static OPEN: RefCell<Option<glib::WeakRef<ApplicationWindow>>> = const { RefCell::new(None) };
}

/// Pregunta antes de vaciar el basurero y llama a `on_confirm` si se acepta. Sin preguntar si en
/// Branches se ha quitado «Mostrar avisos antes de vaciar el basurero».
pub fn confirm(parent: Option<&Window>, on_confirm: impl FnOnce() + 'static) {
    if !malus_de_common::config::BranchesConfig::load().warn_before_emptying_trash {
        on_confirm();
        return;
    }
    if let Some(open) = OPEN.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) {
        open.present();
        return;
    }
    let Some(app) = gio::Application::default().and_downcast::<Application>() else {
        tracing::warn!("Vaciar el basurero: no hay ventana para preguntar; no se borra nada");
        return;
    };
    let dialog = build(&app, on_confirm);
    dialog.set_transient_for(parent);
    OPEN.with(|c| *c.borrow_mut() = Some(dialog.downgrade()));
    dialog.connect_close_request(|_| {
        OPEN.with(|c| *c.borrow_mut() = None);
        glib::Propagation::Proceed
    });
    dialog.present();
}

fn build(app: &Application, on_confirm: impl FnOnce() + 'static) -> ApplicationWindow {
    crate::ensure_dialog_css_loaded();
    let dialog = ApplicationWindow::builder()
        .application(app)
        .title(t("dialogs.empty_trash_title"))
        .css_classes(["malus-confirmation-window"])
        .modal(true)
        .decorated(false)
        .resizable(false)
        .build();

    let icon = Image::from_icon_name("user-trash-full");
    icon.set_pixel_size(ICON_SIZE);
    icon.set_halign(Align::Start);
    icon.set_margin_start(TEXT_INDENT);
    icon.set_margin_bottom(16);

    let label = |text: &str, class: &str, below: i32| {
        Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            // El ancho lo pone la tarjeta; sin esto, el texto la ensancharía.
            .max_width_chars(1)
            .hexpand(true)
            .margin_start(TEXT_INDENT)
            .margin_end(TEXT_INDENT)
            .margin_bottom(below)
            .css_classes([class])
            .build()
    };

    let buttons = GtkBox::builder().orientation(Orientation::Horizontal).spacing(8).homogeneous(true).build();
    let (cancel_pill, cancel) = crate::dialog_button(t("common.cancel"), Pill::Soft);
    let (empty_pill, empty) = crate::dialog_button(t("dialogs.empty_trash_confirm"), Pill::Accent);
    for (pill, button) in [(&cancel_pill, &cancel), (&empty_pill, &empty)] {
        pill.set_halign(Align::Fill);
        button.set_halign(Align::Fill);
        buttons.append(pill);
    }

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(WIDTH)
        .css_classes(["malus-empty-trash-card"])
        .build();
    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(PADDING + TEXT_INDENT)
        .margin_bottom(PADDING)
        .margin_start(PADDING)
        .margin_end(PADDING)
        .build();
    content.append(&icon);
    content.append(&label(t("dialogs.empty_trash_heading"), "malus-empty-trash-heading", 10));
    content.append(&label(t("dialogs.empty_trash_body"), "malus-empty-trash-body", 16));
    content.append(&buttons);
    card.append(&content);
    dialog.set_child(Some(&card));

    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let d = dialog.downgrade();
    let on_confirm = RefCell::new(Some(on_confirm));
    empty.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
        if let Some(f) = on_confirm.borrow_mut().take() {
            f();
        }
    });
    // Esc cancela; Intro vacía, salvo con el foco en «Cancelar».
    malus_de_ui::modal::keys(&dialog, Some(&empty));
    gtk4::prelude::GtkWindowExt::set_focus(&dialog, Some(&empty));
    dialog
}

/// Lo que hacen el Dock y la barra superior: si hay algo en el basurero, pregunta, lo vacía en otro
/// hilo y llama a `done`.
pub fn ask_and_empty(done: impl FnOnce() + 'static) {
    if !has_items() {
        return;
    }
    confirm(None, move || {
        glib::spawn_future_local(async move {
            if gio::spawn_blocking(empty).await.is_err() {
                tracing::warn!("No se pudo vaciar el basurero");
            }
            done();
        });
    });
}

/// Hay algo en el basurero (en el de cualquier disco, si GVfs está en marcha).
pub fn has_items() -> bool {
    let listed = gio::File::for_uri("trash:///").enumerate_children(
        "standard::name",
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    );
    match listed {
        Ok(mut items) => items.next().is_some(),
        Err(_) => std::fs::read_dir(home_trash().join("files")).is_ok_and(|mut d| d.next().is_some()),
    }
}

fn empty() {
    tracing::info!("🗑️ Vaciando el basurero");
    let done = Command::new("gio").args(["trash", "--empty"]).status().is_ok_and(|s| s.success());
    if !done {
        empty_dir(&home_trash());
    }
}

fn empty_dir(trash: &Path) {
    for sub in ["files", "info"] {
        for entry in std::fs::read_dir(trash.join(sub)).into_iter().flatten().flatten() {
            let path = entry.path();
            // `file_type` no sigue los enlaces: de un enlace a una carpeta solo se borra el enlace.
            let removed = if entry.file_type().is_ok_and(|t| t.is_dir()) {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if let Err(err) = removed {
                tracing::warn!("No se pudo borrar {path:?} del basurero: {err}");
            }
        }
    }
}

fn home_trash() -> PathBuf {
    glib::user_data_dir().join("Trash")
}

/// Opacidad del tinte de la tarjeta, a partir de la que piden los demás avisos (`0,5` = la normal). El
/// compositor ya aclara u oscurece el cristal: con poco más queda como el de macOS.
pub(crate) fn card_alpha(alpha: f64, dark: bool) -> f64 {
    let base = if dark { 0.35 } else { 0.15 };
    if alpha <= 0.5 {
        base * alpha / 0.5
    } else {
        base + (1.0 - base) * (alpha - 0.5) / 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_follows_the_glass_setting_up_to_solid() {
        for dark in [false, true] {
            let steps: Vec<f64> = (2..=20).map(|i| card_alpha(i as f64 * 0.05, dark)).collect();
            assert!(steps.windows(2).all(|w| w[0] < w[1]), "{steps:?}");
            assert!((steps.last().unwrap() - 1.0).abs() < 1e-9, "«Reducir transparencia» la hace opaca");
        }
        assert_eq!((card_alpha(0.5, false), card_alpha(0.5, true)), (0.15, 0.35));
    }

    #[test]
    fn emptying_removes_everything_but_what_links_point_to() {
        let base = std::env::temp_dir().join(format!("malus-empty-trash-{}", std::process::id()));
        let (trash, outside) = (base.join("Trash"), base.join("outside"));
        for dir in [trash.join("files/folder/inner"), trash.join("info"), outside.clone()] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(outside.join("keep.txt"), "x").unwrap();
        std::fs::write(trash.join("files/a.txt"), "x").unwrap();
        std::fs::write(trash.join("info/a.txt.trashinfo"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, trash.join("files/link")).unwrap();

        empty_dir(&trash);
        for sub in ["files", "info"] {
            assert_eq!(std::fs::read_dir(trash.join(sub)).unwrap().count(), 0, "{sub}");
        }
        assert!(outside.join("keep.txt").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
