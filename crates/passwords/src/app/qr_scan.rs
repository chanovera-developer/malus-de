//! Botón «Escanear código QR» del editor (fase 2 de ADR 0020): lee el QR de configuración de
//! un código de verificación desde una imagen o desde lo que hay en pantalla.
//!
//! - **Imagen:** el panel Abrir de Malus (`file_chooser::choose`), filtrado a imágenes.
//! - **Pantalla:** se oculta la hoja del editor (para no tapar el QR), se pide un fotograma al
//!   compositor por IPC (`CaptureScreenshot`, el mismo camino que Capturas) a un archivo en
//!   `XDG_RUNTIME_DIR`, y se borra en cuanto se ha leído.
//!
//! La carga y la búsqueda (`passwords_core::qr`) van en un hilo aparte: una captura 4K son
//! 8 millones de píxeles.

use gtk4::prelude::*;
use gtk4::{gio, glib, Button, Orientation, Popover, Window};
use malus_de_common::i18n::t;
use passwords_core::qr::{luma_of, scan, QrResult};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Lo que tarda la hoja en irse de la pantalla (animación de cierre de modales, ADR 0021).
const HIDE_DELAY: Duration = Duration::from_millis(260);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(4);

/// Resultado para el editor: el enlace `otpauth://` o el mensaje de error ya traducido.
pub type ScanDone = Rc<dyn Fn(Result<String, String>)>;

pub fn button(dialog: &Window, done: ScanDone) -> gtk4::MenuButton {
    let btn = gtk4::MenuButton::builder()
        .icon_name("qrscanner-symbolic")
        .tooltip_text(t("passwords.qr_scan"))
        .css_classes(["flat"])
        .build();
    let pop = Popover::builder().has_arrow(false).build();
    let col = gtk4::Box::builder().orientation(Orientation::Vertical).spacing(2).build();
    let row = |label: &str| {
        let b = Button::builder().label(label).has_frame(false).css_classes(["pw-menu-row"]).build();
        malus_de_ui::button::style(&b, malus_de_ui::button::Look::MenuRow, 10, 4);
        if let Some(c) = b.child().and_downcast::<gtk4::Overlay>().and_then(|o| o.last_child()) {
            c.set_halign(gtk4::Align::Start);
        }
        b
    };

    let screen = row(t("passwords.qr_from_screen"));
    {
        let dialog = dialog.downgrade();
        let pop = pop.clone();
        let done = done.clone();
        screen.connect_clicked(move |_| {
            pop.popdown();
            if let Some(dialog) = dialog.upgrade() {
                from_screen(&dialog, done.clone());
            }
        });
    }
    let image = row(t("passwords.qr_from_image"));
    {
        let dialog = dialog.downgrade();
        let pop = pop.clone();
        image.connect_clicked(move |_| {
            pop.popdown();
            if let Some(dialog) = dialog.upgrade() {
                from_image(&dialog, done.clone());
            }
        });
    }
    col.append(&screen);
    col.append(&image);
    pop.set_child(Some(&col));
    malus_de_ui::popover::style(&pop);
    btn.set_popover(Some(&pop));
    malus_de_ui::button::style_menu_button(&btn, malus_de_ui::button::Look::Icon, 6, 5);
    btn
}

fn from_image(dialog: &Window, done: ScanDone) {
    let request = malus_de_common::file_chooser::ChooserRequest::open(t("passwords.qr_choose_image"))
        .filter(t("passwords.qr_images"), &[(1, "image/*")]);
    malus_de_ui::file_chooser::choose(Some(dialog), request, move |paths| {
        let Some(path) = paths.into_iter().next() else { return };
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || scan_file(&path)).await.unwrap_or(Err(ScanError::Unreadable));
            done(result.map_err(ScanError::message));
        });
    });
}

fn from_screen(dialog: &Window, done: ScanDone) {
    dialog.set_visible(false);
    let dialog = dialog.downgrade();
    glib::timeout_add_local_once(HIDE_DELAY, move || {
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(capture_and_scan).await.unwrap_or(Err(ScanError::Capture));
            if let Some(dialog) = dialog.upgrade() {
                dialog.set_visible(true);
                dialog.present();
            }
            done(result.map_err(ScanError::message));
        });
    });
}

#[derive(Debug)]
enum ScanError {
    Unreadable,
    Capture,
    NoCode,
    NotTotp,
}

impl ScanError {
    fn message(self) -> String {
        t(match self {
            ScanError::Unreadable => "passwords.qr_unreadable",
            ScanError::Capture => "passwords.qr_capture_failed",
            ScanError::NoCode => "passwords.qr_none",
            ScanError::NotTotp => "passwords.qr_not_totp",
        })
        .to_string()
    }
}

fn scan_file(path: &Path) -> Result<String, ScanError> {
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file(path).map_err(|_| ScanError::Unreadable)?;
    // Con transparencia, sobre blanco (los QR en PNG suelen tener el fondo transparente).
    let channels = pixbuf.n_channels() as usize;
    let stride = pixbuf.rowstride() as usize;
    let (w, h) = (pixbuf.width() as usize, pixbuf.height() as usize);
    let bytes = pixbuf.read_pixel_bytes();
    let px: &[u8] = &bytes;
    let luma = |x: usize, y: usize| {
        let i = y * stride + x * channels;
        luma_of(&px[i..i + channels.min(4)])
    };
    match scan(w, h, luma) {
        QrResult::Totp(uri) => Ok(uri),
        QrResult::NotTotp => Err(ScanError::NotTotp),
        QrResult::NoCode => Err(ScanError::NoCode),
    }
}

fn capture_and_scan() -> Result<String, ScanError> {
    let path = capture().ok_or(ScanError::Capture)?;
    // El compositor puede estar terminando de escribir el PNG: se reintenta un momento.
    let deadline = Instant::now() + Duration::from_secs(1);
    let result = loop {
        match scan_file(&path) {
            Err(ScanError::Unreadable) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            other => break other,
        }
    };
    let _ = std::fs::remove_file(&path);
    result
}

/// Pide un fotograma de todas las pantallas al compositor y espera el PNG.
fn capture() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let destination = dir.join(format!("malus-screenshot-qr-{}-{nanos}.png", std::process::id()));
    let message = malus_de_common::ipc::IpcMessage::CaptureScreenshot {
        destination: destination.to_string_lossy().into_owned(),
        show_pointer: false,
    };
    if let Err(e) = malus_de_common::ipc::send_ipc_message(&message) {
        tracing::warn!("No se pudo pedir la captura al compositor: {e}");
        return None;
    }
    let error_path = destination.with_extension("error");
    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    while Instant::now() < deadline {
        if destination.is_file() {
            return Some(destination);
        }
        if let Ok(error) = std::fs::read_to_string(&error_path) {
            let _ = std::fs::remove_file(&error_path);
            tracing::warn!("El compositor no pudo capturar la pantalla: {error}");
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    tracing::warn!("El compositor no respondió a la captura");
    None
}
