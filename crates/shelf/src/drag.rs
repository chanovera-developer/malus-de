//! Cómo entran y salen las cosas arrastrando.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, DragSource, DrawingArea, DropTargetAsync};
use malus_de_common::config::is_dark_mode_active;
use malus_de_common::i18n::t;
use malus_de_common::shelf::{ShelfConfig, ShelfContent, ShelfItem, ShelfStore, DRAG_MIME};
use malus_de_ui::file_thumb::paint_pile;
use malus_de_ui::tokens::Rgba;
use malus_de_ui::shape;

use crate::hub::hub;

const URI_LIST: &str = "text/uri-list";

thread_local! {
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// Lo que se arrastra ahora desde este proceso no es para la bandeja (un widget de la galería).
pub fn set_quiet(quiet: bool) {
    QUIET.set(quiet);
}

pub(crate) fn is_quiet() -> bool {
    QUIET.get()
}

/// Lo que trae `drop` se puede quedar.
pub fn accepts(drop: &gdk::Drop) -> bool {
    let formats = drop.formats().union_serialize_mime_types();
    let types = formats.mime_types();
    let has = |f: &dyn Fn(&str) -> bool| types.iter().any(|m| f(m));
    !QUIET.get()
        && !has(&|m| m == DRAG_MIME)
        && has(&|m| m == URI_LIST || m.starts_with("text/plain") || m.starts_with("image/") || m == "UTF8_STRING")
}

/// Lee lo que trae `drop`: los archivos por su sitio; una imagen sin archivo, a la carpeta de la bandeja; y
/// si no, el enlace o el texto.
pub async fn read(drop: &gdk::Drop) -> Vec<ShelfContent> {
    let formats = drop.formats().union_serialize_mime_types();
    let has = |start: &str| formats.mime_types().iter().any(|m| m.starts_with(start));
    let mut links = Vec::new();
    if has(URI_LIST) {
        let list = drop.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await;
        let files = list.ok().and_then(|v| v.get::<gdk::FileList>().ok()).map(|l| l.files()).unwrap_or_default();
        let local: Vec<_> = files.iter().filter_map(|f| f.path()).map(ShelfContent::File).collect();
        if !local.is_empty() {
            return local;
        }
        links = files.iter().filter_map(|f| ShelfContent::from_text(&f.uri())).filter(|c| matches!(c, ShelfContent::Link(_))).collect();
    }
    if has("image/") {
        // Una imagen de una página: se guarda ella, no su dirección.
        let image = drop.read_value_future(gdk::Texture::static_type(), glib::Priority::DEFAULT).await;
        if let Some(texture) = image.ok().and_then(|v| v.get::<gdk::Texture>().ok()) {
            if let Ok(Some(path)) = gio::spawn_blocking(move || keep_image(&texture)).await {
                return vec![ShelfContent::File(path)];
            }
        }
    }
    if !links.is_empty() {
        return links;
    }
    let text = drop.read_value_future(String::static_type(), glib::Priority::DEFAULT).await;
    text.ok().and_then(|v| v.get::<String>().ok()).and_then(|s| ShelfContent::from_text(&s)).into_iter().collect()
}

fn keep_image(texture: &gdk::Texture) -> Option<PathBuf> {
    let stamp = glib::DateTime::now_local().ok()?.format("%Y-%m-%d %H.%M.%S").ok()?;
    let path = ShelfStore::new().free_path(&format!("{} {stamp}.png", t("clipboard.kind_image"))).ok()?;
    texture.save_to_png(&path).inspect_err(|e| tracing::warn!("No se pudo guardar la imagen soltada: {e}")).ok()?;
    Some(path)
}

/// Recibe `drop` y lo pone en la bandeja. `done` dice si ha entrado algo.
pub fn receive(drop: &gdk::Drop, done: impl FnOnce(bool) + 'static) {
    let drop = drop.clone();
    glib::spawn_future_local(async move {
        let contents = read(&drop).await;
        let any = !contents.is_empty();
        // Siempre copia: el archivo se queda donde está.
        drop.finish(if any { gdk::DragAction::COPY } else { gdk::DragAction::empty() });
        if any {
            hub().add(contents);
        } else {
            hub().set_notice(t("shelf.cannot_keep").to_string());
        }
        done(any);
    });
}

/// Para soltar cosas en un widget. `on_hover` dice cuándo están encima; `on_drop`, si ha entrado algo.
pub fn drop_target(on_hover: impl Fn(bool) + 'static, on_drop: impl Fn(bool) + 'static) -> DropTargetAsync {
    let target = DropTargetAsync::new(None, gdk::DragAction::COPY);
    let (on_hover, on_drop) = (Rc::new(on_hover), Rc::new(on_drop));
    target.connect_accept(|_, drop| accepts(drop));
    let hover = on_hover.clone();
    target.connect_drag_enter(move |_, _, _, _| {
        hover(true);
        gdk::DragAction::COPY
    });
    target.connect_drag_motion(|_, _, _, _| gdk::DragAction::COPY);
    let hover = on_hover.clone();
    target.connect_drag_leave(move |_, _| hover(false));
    target.connect_drop(move |_, drop, _, _| {
        on_hover(false);
        let done = on_drop.clone();
        receive(drop, move |any| done(any));
        true
    });
    target
}

/// Convierte un texto o un enlace en un archivo de la bandeja, para quien solo entiende de archivos.
pub(crate) fn as_file(store: &ShelfStore, item: &ShelfItem) -> Option<PathBuf> {
    let text = match &item.content {
        ShelfContent::File(path) => return Some(path.clone()),
        ShelfContent::Link(text) | ShelfContent::Text(text) => text,
    };
    let path = store.free_path(&text_name(item)).ok()?;
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Nombre de archivo para un texto: cómo empieza.
pub(crate) fn text_name(item: &ShelfItem) -> String {
    let start: String = item.title().chars().take(40).collect();
    let start = start.trim_matches(|c: char| c == '.' || c.is_whitespace()).replace('/', "-");
    format!("{}.txt", if start.is_empty() { t("clipboard.kind_text") } else { &start })
}

/// Lo que se ofrece al sacar `items`: archivos si los hay (los textos pasan a serlo), y el texto si solo
/// hay textos.
pub fn provider(items: &[ShelfItem]) -> Option<gdk::ContentProvider> {
    if items.is_empty() {
        return None;
    }
    let bytes = |mime: &str, data: String| gdk::ContentProvider::for_bytes(mime, &glib::Bytes::from_owned(data.into_bytes()));
    let mark = bytes(DRAG_MIME, "1".into());
    let texts: Vec<&str> = items
        .iter()
        .filter_map(|i| match &i.content {
            ShelfContent::Link(s) | ShelfContent::Text(s) => Some(s.as_str()),
            ShelfContent::File(_) => None,
        })
        .collect();
    if texts.len() == items.len() {
        let text = gdk::ContentProvider::for_value(&texts.join("\n").to_value());
        let links = items.iter().all(|i| matches!(i.content, ShelfContent::Link(_)));
        let list = links.then(|| bytes(URI_LIST, texts.iter().map(|u| format!("{u}\r\n")).collect()));
        let all: Vec<_> = list.into_iter().chain([text, mark]).collect();
        return Some(gdk::ContentProvider::new_union(&all));
    }
    let store = ShelfStore::new();
    let files: Vec<gio::File> = items.iter().filter_map(|i| as_file(&store, i)).map(gio::File::for_path).collect();
    let list = gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value());
    Some(gdk::ContentProvider::new_union(&[list, mark]))
}

/// Lado del montón que acompaña al puntero.
const CARRIED: i32 = 112;

/// Para sacar cosas arrastrando. `pick` dice qué se coge en ese punto. Al soltarlas en otro sitio salen de
/// la bandeja, si así se quiere.
pub fn drag_source(pick: impl Fn(f64, f64) -> Vec<ShelfItem> + 'static) -> DragSource {
    let source = DragSource::new();
    let held: Rc<RefCell<Vec<ShelfItem>>> = Rc::default();
    let failed = Rc::new(Cell::new(false));
    let (taken, fresh) = (held.clone(), failed.clone());
    source.connect_prepare(move |source, x, y| {
        let items = pick(x, y);
        let provider = provider(&items)?;
        // Solo de archivos se puede hacer otra cosa que copiarlos: quien los recibe decide.
        let files = items.iter().all(|i| i.path().is_some());
        source.set_actions(if files { gdk::DragAction::COPY | gdk::DragAction::MOVE } else { gdk::DragAction::COPY });
        fresh.set(false);
        *taken.borrow_mut() = items;
        Some(provider)
    });
    let taken = held.clone();
    source.connect_drag_begin(move |_, drag| {
        let items = taken.borrow().clone();
        let picture = DrawingArea::builder().content_width(CARRIED).content_height(CARRIED).build();
        picture.set_draw_func(move |area, cr, w, _| {
            let hub = hub();
            let thumbs = hub.thumbs();
            let side = f64::from(w);
            paint_pile(cr, area, items.iter().map(|i| (&i.content, thumbs.get(&i.content))), (0.0, 0.0, side), is_dark_mode_active());
            if items.len() > 1 {
                count_badge(cr, area, items.len(), side);
            }
        });
        gtk4::DragIcon::for_drag(drag).downcast::<gtk4::DragIcon>().unwrap().set_child(Some(&picture));
        drag.set_hotspot(CARRIED / 2, CARRIED / 2);
    });
    let lost = failed.clone();
    source.connect_drag_cancel(move |_, _, _| {
        lost.set(true);
        false
    });
    source.connect_drag_end(move |_, _, _| {
        let items = held.take();
        if !failed.get() && !ShelfConfig::load().keep_dragged {
            hub().remove(items.iter().map(|i| i.id).collect());
        }
    });
    source
}

/// Cuántas van en el montón, en su esquina.
fn count_badge(cr: &gtk4::cairo::Context, host: &DrawingArea, count: usize, side: f64) {
    let layout = host.create_pango_layout(Some(&count.to_string()));
    let mut font = host.pango_context().font_description().unwrap_or_default();
    font.set_weight(gtk4::pango::Weight::Semibold);
    font.set_absolute_size(11.5 * f64::from(gtk4::pango::SCALE));
    layout.set_font_description(Some(&font));
    let (tw, th) = layout.pixel_size();
    let (h, w) = (20.0, (f64::from(tw) + 12.0).max(20.0));
    let (x, y) = (side - w - 4.0, 4.0);
    shape::squircle(cr, x, y, w, h, h / 2.0);
    shape::fill(cr, malus_de_ui::tokens::accent());
    let white = Rgba::hex(0xffffff);
    cr.set_source_rgba(white.r, white.g, white.b, white.a);
    cr.move_to(x + (w - f64::from(tw)) / 2.0, y + (h - f64::from(th)) / 2.0);
    pangocairo::functions::show_layout(cr, &layout);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(content: ShelfContent) -> ShelfItem {
        ShelfItem { id: 1, added: 0, content }
    }

    #[test]
    fn a_text_that_becomes_a_file_is_named_after_its_start() {
        assert_eq!(text_name(&item(ShelfContent::Text("Lista de la compra\nleche".into()))), "Lista de la compra leche.txt");
        assert_eq!(text_name(&item(ShelfContent::Link("https://www.malus.test/a/b".into()))), "malus.test.txt");
        assert_eq!(text_name(&item(ShelfContent::Text("../a/b".into()))), "-a-b.txt");
        assert!(!text_name(&item(ShelfContent::Text("...".into()))).starts_with('.'));
    }
}
