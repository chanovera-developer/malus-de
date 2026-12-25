//! Iconos y capturas: se decodifican en otros hilos, y las que vienen de la red se bajan por
//! tandas y se guardan un mes.

use gtk4::prelude::*;
use gtk4::{gdk, gdk_pixbuf, glib};
use malus_de_common::icon_tile::Paper;
use malus_de_ui::app_icon;
use malus_de_ui::image_decode::{decode_untrusted_image_bytes, ThumbnailFit};
use std::cell::{Cell, RefCell};
use std::collections::{hash_map::DefaultHasher, HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use store_core::catalog::IconSource;

/// Texturas que se tienen a mano.
const MAX_CACHED: usize = 700;
const KEEP_DAYS: u64 = 30;
/// Margen de la sombra alrededor de un icono.
pub const ICON_PAD: i32 = 3;

#[derive(Debug, Clone)]
enum Shape {
    /// Baldosa de icono de este lado, con su sombra.
    Tile { side: i32, pad: i32, dark: bool },
    /// Entera, sin pasar del tamaño.
    Fit { width: i32, height: i32, radius: f64 },
}

#[derive(Debug, Clone)]
struct Request {
    key: String,
    files: Vec<PathBuf>,
    named: Option<String>,
    url: Option<String>,
    shape: Shape,
    /// Ya se intentó bajar.
    fetched: bool,
}

#[derive(Default)]
struct Pool {
    /// Lo último que se pide se atiende antes: es lo que se está viendo.
    local: VecDeque<Request>,
    remote: VecDeque<Request>,
}

type Shared = Arc<(Mutex<Pool>, Condvar)>;
type Done = Box<dyn FnOnce(Option<&gdk::Texture>)>;

pub struct Images {
    shared: Shared,
    cache: RefCell<HashMap<String, gdk::Texture>>,
    waiting: RefCell<HashMap<String, Vec<Done>>>,
}

fn cached_path(url: &str) -> PathBuf {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    store_core::cache_dir().join("images").join(format!("{:016x}", h.finish()))
}

impl Images {
    pub fn new() -> Rc<Self> {
        let shared: Shared = Arc::default();
        let (tx, rx) = async_channel::unbounded::<(String, Option<gdk::Texture>)>();
        for _ in 0..3 {
            let (shared, tx) = (shared.clone(), tx.clone());
            std::thread::spawn(move || decode_loop(&shared, &tx));
        }
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                clean_old();
                fetch_loop(&shared);
            });
        }
        let this = Rc::new(Self { shared, cache: RefCell::default(), waiting: RefCell::default() });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok((key, texture)) = rx.recv().await {
                let Some(this) = weak.upgrade() else { break };
                let done = this.waiting.borrow_mut().remove(&key).unwrap_or_default();
                for f in done {
                    f(texture.as_ref());
                }
                if let Some(texture) = texture {
                    let mut cache = this.cache.borrow_mut();
                    if cache.len() >= MAX_CACHED {
                        cache.clear();
                    }
                    cache.insert(key, texture);
                }
            }
        });
        this
    }

    fn want(&self, mut request: Request, done: impl FnOnce(Option<&gdk::Texture>) + 'static) {
        request.key = format!("{:?}{:?}{:?}{:?}", request.files.first(), request.named, request.url, request.shape);
        if let Some(texture) = self.cache.borrow().get(&request.key) {
            done(Some(texture));
            return;
        }
        let mut waiting = self.waiting.borrow_mut();
        let list = waiting.entry(request.key.clone()).or_default();
        list.push(Box::new(done));
        if list.len() == 1 {
            self.shared.0.lock().unwrap_or_else(|e| e.into_inner()).local.push_front(request);
            self.shared.1.notify_all();
        }
    }

    /// Olvida los iconos dibujados: cambió el aspecto.
    pub fn forget(&self) {
        self.cache.borrow_mut().clear();
    }

    /// Icono de una app, de `size` px, que se pide al mostrarse. Ocupa [`ICON_PAD`] más por lado.
    pub fn icon(self: &Rc<Self>, source: &IconSource, size: i32) -> gtk4::Image {
        let image = gtk4::Image::builder().pixel_size(size + 2 * ICON_PAD).valign(gtk4::Align::Center).build();
        image.set_accessible_role(gtk4::AccessibleRole::Presentation);
        let (this, source) = (Rc::downgrade(self), source.clone());
        on_first_map(&image, move |image| {
            let Some(this) = this.upgrade() else { return };
            let scale = image.scale_factor();
            let shape = Shape::Tile { side: size * scale, pad: ICON_PAD * scale, dark: libadwaita::StyleManager::default().is_dark() };
            let request = Request { key: String::new(), files: source.files, named: source.named, url: source.url, shape, fetched: false };
            let weak = image.downgrade();
            this.want(request, move |texture| {
                if let Some(image) = weak.upgrade() {
                    match texture {
                        Some(t) => image.set_paintable(Some(t)),
                        None => image.set_icon_name(Some("package-x-generic")),
                    }
                }
            });
        });
        image
    }

    /// Captura entera dentro de un hueco de alto fijo: ni lo agranda ni se amplía.
    pub fn fit(self: &Rc<Self>, url: &str, width: i32, height: i32, radius: f64) -> gtk4::Overlay {
        self.fit_or(url, width, height, radius, || None)
    }

    /// [`Self::fit`] que, si la imagen no se puede traer, enseña lo que dé `missing`.
    pub fn fit_or(self: &Rc<Self>, url: &str, width: i32, height: i32, radius: f64, missing: impl Fn() -> Option<gtk4::Widget> + 'static) -> gtk4::Overlay {
        // Como capa, la imagen no cuenta para el tamaño del hueco.
        let room = gtk4::Box::builder().height_request(height).width_request(width.min(120)).hexpand(true).build();
        let frame = gtk4::Overlay::builder().child(&room).build();
        let weak = frame.downgrade();
        let shape = move |s| Shape::Fit { width: width * s, height: height * s, radius: radius * f64::from(s) };
        frame.add_overlay(&self.picture(url, shape, move || {
            if let (Some(frame), Some(other)) = (weak.upgrade(), missing()) {
                frame.add_overlay(&other);
            }
        }));
        frame
    }

    fn picture(self: &Rc<Self>, url: &str, shape: impl Fn(i32) -> Shape + 'static, missing: impl Fn() + 'static) -> gtk4::Picture {
        let picture = gtk4::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk4::ContentFit::ScaleDown)
            .build();
        let (this, url) = (Rc::downgrade(self), url.to_string());
        on_first_map(&picture, move |picture| {
            let Some(this) = this.upgrade() else { return };
            let request =
                Request { key: String::new(), files: Vec::new(), named: None, url: Some(url), shape: shape(picture.scale_factor()), fetched: false };
            let weak = picture.downgrade();
            this.want(request, move |texture| {
                match (weak.upgrade(), texture) {
                    (Some(picture), Some(t)) => picture.set_paintable(Some(t)),
                    (Some(_), None) => missing(),
                    _ => {}
                }
            });
        });
        picture
    }
}

/// Llama a `f` la primera vez que `widget` se muestra.
fn on_first_map<W: IsA<gtk4::Widget>>(widget: &W, f: impl FnOnce(&W) + 'static) {
    let f = Cell::new(Some(f));
    widget.connect_map(move |w| {
        if let Some(f) = f.take() {
            f(w);
        }
    });
}

fn decode_loop(shared: &Shared, tx: &async_channel::Sender<(String, Option<gdk::Texture>)>) {
    loop {
        let mut request = {
            let mut pool = shared.0.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(r) = pool.local.pop_front() {
                    break r;
                }
                pool = shared.1.wait(pool).unwrap_or_else(|e| e.into_inner());
            }
        };
        let texture = decode(&request);
        if texture.is_none() && !request.fetched && request.url.is_some() {
            request.fetched = true;
            shared.0.lock().unwrap_or_else(|e| e.into_inner()).remote.push_front(request);
            shared.1.notify_all();
            continue;
        }
        if tx.send_blocking((request.key, texture)).is_err() {
            return;
        }
    }
}

fn fetch_loop(shared: &Shared) {
    loop {
        let batch: Vec<Request> = {
            let mut pool = shared.0.lock().unwrap_or_else(|e| e.into_inner());
            while pool.remote.is_empty() {
                pool = shared.1.wait(pool).unwrap_or_else(|e| e.into_inner());
            }
            let n = pool.remote.len().min(16);
            pool.remote.drain(..n).collect()
        };
        let files: Vec<(String, PathBuf)> =
            batch.iter().filter_map(|r| r.url.clone()).map(|u| { let p = cached_path(&u); (u, p) }).filter(|(_, p)| !p.exists()).collect();
        store_core::http::download_all(&files);
        let mut pool = shared.0.lock().unwrap_or_else(|e| e.into_inner());
        pool.local.extend(batch);
        shared.1.notify_all();
    }
}

fn clean_old() {
    let Ok(dir) = std::fs::read_dir(store_core::cache_dir().join("images")) else { return };
    for file in dir.flatten() {
        let old = file.metadata().and_then(|m| m.accessed().or(m.modified())).ok().and_then(|t| t.elapsed().ok());
        if old.is_some_and(|d| d.as_secs() > KEEP_DAYS * 86_400) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

fn read(path: &Path, px: i32, fit: ThumbnailFit) -> Option<gdk_pixbuf::Pixbuf> {
    decode_untrusted_image_bytes(&std::fs::read(path).ok()?, px, fit).map(|(p, _, _)| p)
}

/// Arch reparte los iconos de su catálogo en JPEG XL, que el lector de imágenes ajenas no admite.
/// Vienen en un paquete firmado por la distribución, así que se leen como los del tema de iconos.
fn is_distribution_jxl(file: &Path) -> bool {
    file.extension().is_some_and(|e| e == "jxl") && file.components().any(|c| c.as_os_str() == "swcatalog") && file.is_file()
}

fn decode(r: &Request) -> Option<gdk::Texture> {
    match r.shape {
        Shape::Tile { side, pad, dark } => {
            // Algo mayor de lo justo: a las baldosas se les quita el margen transparente.
            let px = side * 5 / 4;
            let theme = r.named.as_deref().and_then(malus_de_common::apps::resolve_icon_file_path);
            let own = |p: &&PathBuf| p.components().any(|c| c.as_os_str().to_string_lossy().starts_with("Malus"));
            let from_theme = |p: &PathBuf| gdk_pixbuf::Pixbuf::from_file_at_scale(p, px, px, true).ok();
            // Primero el del tema de Malus, el mismo que saldrá en el Dock.
            let pixbuf = theme
                .as_ref()
                .filter(own)
                .and_then(from_theme)
                .or_else(|| r.files.iter().find_map(|f| if is_distribution_jxl(f) { from_theme(f) } else { read(f, px, ThumbnailFit::FitInside) }))
                .or_else(|| theme.as_ref().and_then(from_theme))
                .or_else(|| read(&cached_path(r.url.as_deref()?), px, ThumbnailFit::FitInside))?;
            app_icon::tile(&pixbuf, side, pad, &Paper::current(dark), dark)
        }
        Shape::Fit { width, height, radius } => {
            let pixbuf = read(&cached_path(r.url.as_deref()?), width.max(height), ThumbnailFit::FitInside)?;
            let scale = (f64::from(width) / f64::from(pixbuf.width())).min(f64::from(height) / f64::from(pixbuf.height()));
            let side = |n: i32| ((f64::from(n) * scale).round() as i32).max(1);
            app_icon::cover(&pixbuf, side(pixbuf.width()), side(pixbuf.height()), radius)
        }
    }
}
