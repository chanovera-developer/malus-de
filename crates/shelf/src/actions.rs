//! Lo que se puede hacer con lo que hay en la bandeja, sin sacarlo de ella. Los originales no se tocan:
//! comprimir y convertir dejan en la bandeja el resultado en lugar de lo que había.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use malus_de_common::sandbox::create_staging_dir;
use malus_de_common::shelf::{now, ShelfContent, ShelfItem, ShelfStore};
use malus_de_ui::file_thumb::type_by_name;
use malus_de_ui::image_convert;

use crate::drag::{as_file, text_name};
use crate::hub::hub;

/// A qué se pasan las imágenes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    /// Todas en un documento, una por página.
    Pdf,
}

impl Format {
    pub const ALL: [Self; 3] = [Self::Jpeg, Self::Png, Self::Pdf];

    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg => t("shelf.to_jpeg"),
            Self::Png => t("shelf.to_png"),
            Self::Pdf => t("shelf.to_pdf"),
        }
    }

    fn accepts(self, item: &ShelfItem) -> bool {
        let Some(path) = item.path().filter(|p| is_image(p)) else { return false };
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        match self {
            Self::Jpeg => !matches!(ext.as_str(), "jpg" | "jpeg"),
            Self::Png => ext != "png",
            Self::Pdf => true,
        }
    }

    /// Hay algo en `items` que pasar a este formato.
    pub fn has_work(self, items: &[ShelfItem]) -> bool {
        items.iter().any(|i| self.accepts(i))
    }
}

fn is_image(path: &Path) -> bool {
    type_by_name(path).starts_with("image/")
}

/// Los mete en un ZIP.
pub fn compress(items: Vec<ShelfItem>) {
    if items.is_empty() {
        return;
    }
    hub().run(
        move |store| {
            let zip = write_zip(store, &items)?;
            swap(store, &items, vec![zip])
        },
        |_| {},
    );
}

/// Pasa sus imágenes a `format`. Lo demás se queda como estaba.
pub fn convert(items: Vec<ShelfItem>, format: Format) {
    let images: Vec<ShelfItem> = items.into_iter().filter(|i| format.accepts(i)).collect();
    if images.is_empty() {
        return;
    }
    hub().run(
        move |store| {
            let made = write_converted(store, &images, format)?;
            swap(store, &images, made)
        },
        |_| {},
    );
}

/// Pone `made` donde estaba el primero de `items`, y quita estos.
fn swap(store: &ShelfStore, items: &[ShelfItem], made: Vec<PathBuf>) -> Result<(), String> {
    let ids: Vec<u64> = items.iter().map(|i| i.id).collect();
    let change = |shelf: &mut malus_de_common::shelf::Shelf| {
        let at = shelf.items.iter().position(|i| ids.contains(&i.id)).unwrap_or(shelf.items.len());
        shelf.remove(&ids);
        let old = shelf.items.len();
        for path in made {
            shelf.add(ShelfContent::File(path), now());
        }
        let new = shelf.items.split_off(old);
        let at = at.min(shelf.items.len());
        shelf.items.splice(at..at, new);
    };
    store.edit(change).map_err(|e| e.to_string())
}

fn write_zip(store: &ShelfStore, items: &[ShelfItem]) -> Result<PathBuf, String> {
    // Un solo directorio con enlaces a todos: vienen de carpetas distintas y pueden llamarse igual.
    let stage = create_staging_dir(&std::env::temp_dir(), "malus-shelf").map_err(|e| e.to_string())?;
    let made = zip_from(store, items, &stage);
    if let Err(err) = std::fs::remove_dir_all(&stage) {
        tracing::warn!("Queda una carpeta temporal de la bandeja de paso: {err}");
    }
    made
}

fn zip_from(store: &ShelfStore, items: &[ShelfItem], stage: &Path) -> Result<PathBuf, String> {
    let mut args = Vec::new();
    for item in items {
        let name = match item.path() {
            Some(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => text_name(item),
        };
        let inside = free_name(stage, &name);
        let put = match &item.content {
            ShelfContent::File(path) => std::os::unix::fs::symlink(path, stage.join(&inside)),
            ShelfContent::Link(text) | ShelfContent::Text(text) => std::fs::write(stage.join(&inside), text),
        };
        put.map_err(|e| e.to_string())?;
        // Con «./» delante, ningún nombre se confunde con una opción.
        let mut arg = OsString::from("./");
        arg.push(&inside);
        args.push(arg);
    }
    let name = match items {
        [one] => one.path().and_then(|p| if p.is_dir() { p.file_name() } else { p.file_stem() }).map_or_else(
            || text_name(one).trim_end_matches(".txt").to_string(),
            |n| n.to_string_lossy().into_owned(),
        ),
        _ => t("shelf.archive_name").to_string(),
    };
    let zip = store.free_path(&format!("{name}.zip")).map_err(|e| e.to_string())?;
    let out = Command::new("zip")
        .args(["-r", "-q"])
        .arg(&zip)
        .arg("--")
        .args(args)
        .current_dir(stage)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| tf("shelf.zip_failed", &[("error", &e.to_string())]))?;
    if out.status.success() {
        return Ok(zip);
    }
    let _ = std::fs::remove_file(&zip);
    let why = String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).trim().to_string();
    Err(tf("shelf.zip_failed", &[("error", &why)]))
}

fn free_name(dir: &Path, name: &str) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name.to_string(), String::new()),
    };
    let taken = |n: &str| dir.join(n).symlink_metadata().is_ok();
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|n| format!("{stem} {n}{ext}")).find(|n| !taken(n)).unwrap_or_else(|| name.to_string())
}

fn write_converted(store: &ShelfStore, images: &[ShelfItem], format: Format) -> Result<Vec<PathBuf>, String> {
    let paths: Vec<PathBuf> = images.iter().filter_map(|i| i.path().map(ToOwned::to_owned)).collect();
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let free = |name: String| store.free_path(&name).map_err(|e| e.to_string());
    match format {
        Format::Pdf => {
            let name = if let [one] = &paths[..] { stem(one) } else { t("shelf.document_name").to_string() };
            let out = free(format!("{name}.pdf"))?;
            image_convert::images_to_pdf(&paths, &out)?;
            Ok(vec![out])
        }
        Format::Jpeg | Format::Png => {
            let kind = if format == Format::Jpeg { "jpeg" } else { "png" };
            paths
                .iter()
                .map(|p| {
                    let out = free(format!("{}.{}", stem(p), image_convert::extension(kind)))?;
                    image_convert::convert(p, kind, None, &out)?;
                    Ok(out)
                })
                .collect()
        }
    }
}

/// Los archivos de `items`, con los textos hechos archivos, para dárselos a otro programa.
fn hand_over(items: Vec<ShelfItem>, then: impl FnOnce(Vec<PathBuf>) -> std::io::Result<()> + Send + 'static) {
    hub().run(
        move |store| {
            let files: Vec<PathBuf> = items.iter().filter_map(|i| as_file(store, i)).collect();
            then(files).map_err(|e| tf("shelf.share_failed", &[("error", &e.to_string())]))
        },
        |()| {},
    );
}

fn spawn(cmd: &mut Command) -> std::io::Result<()> {
    malus_de_common::config::apply_isolated_environment(cmd);
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // Se recoge al acabar para no dejar un zombi.
    std::thread::spawn(move || drop(child.wait()));
    Ok(())
}

/// Elige a quién enviarlos con PollenDrop.
pub fn send(items: Vec<ShelfItem>) {
    hand_over(items, |files| {
        let mut cmd = Command::new(malus_de_common::paths::binary("malus-de-branches"));
        for file in files {
            cmd.arg("--share").arg(file);
        }
        spawn(&mut cmd)
    });
}

/// Se puede escribir un correo con adjuntos.
pub fn can_mail() -> bool {
    glib::find_program_in_path("xdg-email").is_some()
}

/// Un correo nuevo con los archivos adjuntos y los textos en el cuerpo.
pub fn mail(items: Vec<ShelfItem>) {
    let (files, texts): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.path().is_some());
    let body: Vec<String> = texts.into_iter().map(|i| text_of(&i)).collect();
    hand_over(files, move |files| {
        let mut cmd = Command::new("xdg-email");
        cmd.arg("--utf8");
        if !body.is_empty() {
            cmd.arg("--body").arg(body.join("\n\n"));
        }
        for file in files.into_iter().filter(|f| f.is_file()) {
            cmd.arg("--attach").arg(file);
        }
        spawn(&mut cmd)
    });
}

fn text_of(item: &ShelfItem) -> String {
    match &item.content {
        ShelfContent::File(path) => path.to_string_lossy().into_owned(),
        ShelfContent::Link(s) | ShelfContent::Text(s) => s.clone(),
    }
}

/// Los copia: los archivos como archivos, y si solo hay texto, como texto.
pub fn copy(items: Vec<ShelfItem>) {
    let only_text = items.iter().all(|i| i.path().is_none());
    let copy = move |mime: &str, data: String| -> std::io::Result<()> {
        // El estante no tiene el foco del teclado, y sin él GTK no puede poner la selección.
        let mut child = Command::new("wl-copy").args(["--type", mime]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(data.as_bytes())?;
        }
        child.wait().map(|_| ())
    };
    if only_text {
        let text = items.iter().map(text_of).collect::<Vec<_>>().join("\n");
        return hub().run(move |_| copy("text/plain;charset=utf-8", text).map_err(|e| e.to_string()), |()| {});
    }
    hand_over(items, move |files| copy("text/uri-list", files.iter().map(|f| format!("{}\r\n", gio::File::for_path(f).uri())).collect()));
}

/// Abre uno con su app.
pub fn open(item: &ShelfItem) {
    let uri = match &item.content {
        ShelfContent::File(path) => gio::File::for_path(path).uri().to_string(),
        ShelfContent::Link(url) => url.clone(),
        ShelfContent::Text(_) => {
            let item = item.clone();
            return hub().run(move |s| as_file(s, &item).ok_or_else(|| t("shelf.cannot_keep").to_string()), |path| launch(&gio::File::for_path(path).uri()));
        }
    };
    launch(&uri);
}

fn launch(uri: &str) {
    if let Err(err) = gio::AppInfo::launch_default_for_uri(uri, gio::AppLaunchContext::NONE) {
        hub().set_notice(err.to_string());
    }
}

/// Enseña su archivo en Branches.
pub fn show_in_folder(path: &Path) {
    let uri = gio::File::for_path(path).uri().to_string();
    let folder = path.parent().map(|p| gio::File::for_path(p).uri().to_string());
    glib::spawn_future_local(async move {
        let ask = async {
            let bus = gio::bus_get_future(gio::BusType::Session).await?;
            let args = glib::Variant::tuple_from_iter([vec![uri].to_variant(), "".to_variant()]);
            bus.call_future(
                Some("org.freedesktop.FileManager1"),
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1",
                "ShowItems",
                Some(&args),
                None,
                gio::DBusCallFlags::NONE,
                5000,
            )
            .await
        };
        // Sin nadie que lo atienda, al menos su carpeta.
        if let (Err(_), Some(folder)) = (ask.await, folder) {
            launch(&folder);
        }
    });
}

/// La vacía. Los archivos siguen donde estaban.
pub fn empty() {
    let ids = hub().items().iter().map(|i| i.id).collect();
    hub().remove(ids);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> (ShelfStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!("malus-shelf-actions-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("uno")).unwrap();
        std::fs::create_dir_all(dir.join("dos")).unwrap();
        (ShelfStore::at(dir.join("shelf")), dir)
    }

    fn park(store: &ShelfStore, contents: Vec<ShelfContent>) -> Vec<ShelfItem> {
        store.add_all(contents).unwrap();
        store.load().items
    }

    fn picture(path: &Path) {
        use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
        let p = Pixbuf::new(Colorspace::Rgb, false, 8, 40, 20).unwrap();
        p.fill(0x3366_99ff);
        p.savev(path, "png", &[]).unwrap();
    }

    #[test]
    fn everything_fits_in_one_zip_even_with_the_same_name() {
        if glib::find_program_in_path("zip").is_none() {
            return;
        }
        let (store, dir) = store("zip");
        std::fs::write(dir.join("uno/-a.txt"), "1").unwrap();
        std::fs::write(dir.join("dos/-a.txt"), "22").unwrap();
        std::fs::write(dir.join("dos/b.txt"), "333").unwrap();
        let file = |p: &str| ShelfContent::File(dir.join(p));
        let items = park(&store, vec![file("uno/-a.txt"), file("dos/-a.txt"), file("dos"), ShelfContent::Text("hola".into())]);
        let zip = write_zip(&store, &items).unwrap();
        assert!(zip.starts_with(dir.join("shelf/files")) && std::fs::metadata(&zip).unwrap().len() > 100);
        if let Ok(out) = Command::new("unzip").arg("-Z1").arg(&zip).output() {
            let names = String::from_utf8_lossy(&out.stdout).into_owned();
            for name in ["-a.txt", "-a 2.txt", "dos/b.txt", "hola.txt"] {
                assert!(names.lines().any(|l| l == name), "{name}: {names}");
            }
        }
        // El resultado ocupa el sitio de lo que había, y los originales siguen.
        swap(&store, &items[1..], vec![zip.clone()]).unwrap();
        let left = store.load().items;
        assert_eq!(left.iter().filter_map(ShelfItem::path).collect::<Vec<_>>(), [dir.join("uno/-a.txt"), zip]);
        assert!(dir.join("dos/-a.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pictures_change_format_and_the_rest_is_left_alone() {
        let (store, dir) = store("convert");
        picture(&dir.join("uno/foto.png"));
        picture(&dir.join("dos/foto.png"));
        std::fs::write(dir.join("a.txt"), "1").unwrap();
        let file = |p: &str| ShelfContent::File(dir.join(p));
        let items = park(&store, vec![file("uno/foto.png"), file("a.txt"), file("dos/foto.png")]);
        assert!(Format::Jpeg.has_work(&items) && !Format::Png.has_work(&items) && Format::Pdf.has_work(&items));
        assert!(!Format::Pdf.has_work(&items[1..2]));
        let images: Vec<_> = items.iter().filter(|i| Format::Jpeg.accepts(i)).cloned().collect();
        let made = write_converted(&store, &images, Format::Jpeg).unwrap();
        let names: Vec<_> = made.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["foto.jpg", "foto 2.jpg"]);
        assert!(std::fs::read(&made[0]).unwrap().starts_with(&[0xff, 0xd8]));
        let pdf = write_converted(&store, &images, Format::Pdf).unwrap();
        assert!(pdf.len() == 1 && std::fs::read(&pdf[0]).unwrap().starts_with(b"%PDF"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
