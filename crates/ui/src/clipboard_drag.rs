//! Arrastrar elementos del historial del portapapeles a otras apps (menú de la barra,
//! Centro de Control y ventana del portapapeles).

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use malus_de_common::clipboard::{is_text_mime, read_item};
use malus_de_common::i18n::t;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Lo que dura una imagen arrastrada: la app de destino puede leerla bastante después de soltarla.
const IMAGE_FILE_LIFETIME: Duration = Duration::from_secs(60 * 60);

/// Contenido del elemento `id` en los formatos que entienden las apps de destino: archivos
/// como lista de archivos, imágenes como textura además de sus bytes y como archivo, y texto
/// como texto.
pub fn content_provider(id: u64) -> Option<gdk::ContentProvider> {
    let (mime, data) = read_item(id)?;
    let raw = gdk::ContentProvider::for_bytes(&mime, &glib::Bytes::from_owned(data.clone()));
    let base = mime
        .split(';')
        .next()
        .unwrap_or(&mime)
        .trim()
        .to_ascii_lowercase();
    // Muchas apps (y Branches) solo aceptan archivos. Va como `text/uri-list` a secas: un
    // `FileList` GTK lo ofrecería también como texto y un editor pegaría la ruta.
    let image_file = base
        .starts_with("image/")
        .then(|| image_file(&base, &data))
        .flatten()
        .map(|path| {
            let list = format!("{}\r\n", gio::File::for_path(path).uri());
            gdk::ContentProvider::for_bytes("text/uri-list", &glib::Bytes::from_owned(list.into_bytes()))
        });
    let extra = if base == "text/uri-list" {
        let files: Vec<gio::File> = String::from_utf8_lossy(&data)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(gio::File::for_uri)
            .collect();
        (!files.is_empty()).then(|| {
            gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value())
        })
    } else if base.starts_with("image/") {
        gdk::Texture::from_bytes(&glib::Bytes::from_owned(data))
            .ok()
            .map(|tex| gdk::ContentProvider::for_value(&tex.to_value()))
    } else if is_text_mime(&base) {
        Some(gdk::ContentProvider::for_value(
            &String::from_utf8_lossy(&data).into_owned().to_value(),
        ))
    } else {
        None
    };
    let all: Vec<_> = extra.into_iter().chain([raw]).chain(image_file).collect();
    Some(gdk::ContentProvider::new_union(&all))
}

/// Deja la imagen en un archivo de la carpeta privada de la sesión, que se vacía al salir.
fn image_file(mime: &str, data: &[u8]) -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?);
    let stamp = glib::DateTime::now_local().ok()?.format("%Y-%m-%d %H.%M.%S").ok()?;
    let name = format!("{} {stamp}.{}", t("clipboard.kind_image"), image_extension(mime));
    write_image_file(&runtime.join("malus-clipboard-drag"), &name, data)
        .inspect_err(|err| tracing::warn!("No se pudo preparar la imagen para arrastrarla: {err}"))
        .ok()
}

fn image_extension(mime: &str) -> String {
    match mime.trim_start_matches("image/") {
        "jpeg" => "jpg".into(),
        "svg+xml" => "svg".into(),
        other => other.trim_start_matches("x-").chars().filter(char::is_ascii_alphanumeric).collect(),
    }
}

/// Escribe `name` en `dir` (solo del usuario) y borra las de arrastres anteriores ya caducadas.
fn write_image_file(dir: &Path, name: &str, data: &[u8]) -> io::Result<PathBuf> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
        _ => {}
    }
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "carpeta no confiable"));
    }
    for entry in std::fs::read_dir(dir)?.flatten() {
        let expired = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > IMAGE_FILE_LIFETIME));
        if expired {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let path = dir.join(name);
    std::fs::write(&path, data)?;
    Ok(path)
}

/// Hace arrastrable `widget` con el elemento `id`. `on_begin` se llama al empezar
/// (p. ej. para apartar el menú y dejar ver la ventana de destino).
pub fn attach(widget: &impl IsA<gtk4::Widget>, id: u64, on_begin: Option<Rc<dyn Fn()>>) {
    let source = gtk4::DragSource::builder()
        .actions(gdk::DragAction::COPY)
        .build();
    source.connect_prepare(move |_, _, _| content_provider(id));
    let widget_weak = widget.as_ref().downgrade();
    source.connect_drag_begin(move |source, _| {
        // Instantánea fija: el icono sigue viéndose aunque el menú se cierre.
        if let Some(w) = widget_weak.upgrade() {
            let icon = gtk4::WidgetPaintable::new(Some(&w)).current_image();
            source.set_icon(Some(&icon), w.width() / 2, w.height() / 2);
        }
        if let Some(cb) = on_begin.clone() {
            glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || cb());
        }
    });
    widget.add_controller(source);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragged_images_get_the_extension_of_their_format() {
        for (mime, ext) in [
            ("image/png", "png"),
            ("image/jpeg", "jpg"),
            ("image/svg+xml", "svg"),
            ("image/x-icon", "icon"),
            ("image/../../a", "a"),
        ] {
            assert_eq!(image_extension(mime), ext);
        }
    }

    #[test]
    fn image_files_are_private_and_the_old_ones_go_away() {
        let dir = std::env::temp_dir().join(format!("malus-drag-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = write_image_file(&dir, "vieja.png", b"1").unwrap();
        let recent = write_image_file(&dir, "reciente.png", b"2").unwrap();
        assert_eq!(std::fs::symlink_metadata(&dir).unwrap().mode() & 0o777, 0o700);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - IMAGE_FILE_LIFETIME * 2)
            .unwrap();
        let new = write_image_file(&dir, "nueva.png", b"3").unwrap();
        assert!(!old.exists() && recent.exists());
        assert_eq!(std::fs::read(new).unwrap(), b"3");
        std::fs::remove_dir_all(&dir).unwrap();

        // Un enlace en su lugar no se sigue.
        std::os::unix::fs::symlink(std::env::temp_dir(), &dir).unwrap();
        assert!(write_image_file(&dir, "x.png", b"4").is_err());
        std::fs::remove_file(&dir).unwrap();
    }
}
