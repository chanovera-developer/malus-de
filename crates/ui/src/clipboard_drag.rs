//! Arrastrar elementos del historial del portapapeles a otras apps (menú de la barra,
//! Centro de Control y ventana del portapapeles).

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use malus_de_common::clipboard::{is_text_mime, read_item};
use std::rc::Rc;

/// Contenido del elemento `id` en los formatos que entienden las apps de destino: archivos
/// como lista de archivos, imágenes como textura además de sus bytes, y texto como texto.
pub fn content_provider(id: u64) -> Option<gdk::ContentProvider> {
    let (mime, data) = read_item(id)?;
    let raw = gdk::ContentProvider::for_bytes(&mime, &glib::Bytes::from_owned(data.clone()));
    let base = mime
        .split(';')
        .next()
        .unwrap_or(&mime)
        .trim()
        .to_ascii_lowercase();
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
    Some(match extra {
        Some(extra) => gdk::ContentProvider::new_union(&[extra, raw]),
        None => raw,
    })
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
