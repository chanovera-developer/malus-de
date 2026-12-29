//! Lecturas de disco de Canopy, fuera del hilo que dibuja.
//!
//! Decodificar un icono cuesta varios milisegundos y la cuadrícula enseña más de quince a la vez: hecho
//! dentro del fotograma, detenía todo el escritorio. Aquí lo hace un hilo aparte, y Canopy recoge lo que
//! haya llegado en cada fotograma ([`CanopyLoader::poll`]).

use cairo::{Format, ImageSurface};
use malus_de_common::canopy::{History, QuickKeys};
use malus_de_common::clipboard::{read_history, HistoryEntry};
use malus_de_common::config::CanopyConfig;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;

/// Tamaños a los que Canopy pide iconos: cuadrícula, filas, arrastre y «puff» del Dock.
const ICON_SIZES: [i32; 4] = [48, 52, 44, 34];

/// Un icono decodificado. `ImageSurface` no puede pasar de un hilo a otro; sus píxeles, sí.
pub(crate) struct IconPixels {
    pub data: Vec<u8>,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
}

impl IconPixels {
    pub(crate) fn into_surface(self) -> Option<ImageSurface> {
        ImageSurface::create_for_data(self.data, Format::ARgb32, self.width, self.height, self.stride)
            .ok()
    }
}

enum Request {
    Icon { name: String, size: i32 },
    Settings,
    /// Apunta en el historial que buscando algo se eligió un resultado.
    Remember { query: String, target: Option<String> },
    /// Da unas teclas rápidas a un resultado, o se las quita.
    QuickKeys { target: String, title: String, keys: String },
}

enum Loaded {
    Icon { name: String, size: i32, pixels: Option<IconPixels> },
    Settings(Box<Settings>),
    Saved,
}

#[derive(Clone)]
pub(crate) enum Icon {
    Ready(ImageSurface),
    /// Todavía no ha llegado.
    Pending,
    /// No existe o no se puede leer.
    Missing,
}

struct Slot {
    icon: Icon,
    /// Pedido al hilo y sin respuesta.
    loading: bool,
    /// Hay que releerlo, pero mientras tanto sirve.
    stale: bool,
}

/// Lo que Canopy vuelve a leer cada vez que se abre.
#[derive(Default)]
pub(crate) struct Settings {
    pub config: CanopyConfig,
    /// Lo copiado que aún se puede enseñar, de lo más reciente a lo más antiguo.
    pub clips: Vec<HistoryEntry>,
    pub history: History,
    pub quick_keys: QuickKeys,
}

impl Settings {
    pub(crate) fn load() -> Self {
        let config = CanopyConfig::load();
        let mut clips = if config.show_clipboard { read_history(usize::MAX) } else { Vec::new() };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
        clips.retain(|clip| !clip.preview.trim().is_empty() && is_available(clip.copied_at, now, &config));
        let mut quick_keys = QuickKeys::load();
        // Las de un archivo que ya no está no llevan a ninguna parte; se guardan por si vuelve.
        quick_keys.quick_keys.retain(|known| match known.target.strip_prefix("file:") {
            Some(path) => std::path::Path::new(path).exists(),
            None => true,
        });
        Self { config, clips, history: History::load(), quick_keys }
    }
}

/// Si algo copiado en `copied_at` se puede enseñar todavía. Lo que no consta, sí.
fn is_available(copied_at: u64, now: u64, config: &CanopyConfig) -> bool {
    let keep = config.clipboard_retention_minutes.saturating_mul(60);
    keep == 0 || copied_at == 0 || now.saturating_sub(copied_at) <= keep
}

pub(crate) struct CanopyLoader {
    requests: Sender<Request>,
    loaded: Receiver<Loaded>,
    icons: HashMap<(String, i32), Slot>,
    /// Cambia cada vez que llega algo que se ve.
    version: u64,
}

impl CanopyLoader {
    pub(crate) fn new() -> Self {
        let (requests, inbox) = channel();
        let (outbox, loaded) = channel();
        let spawned = std::thread::Builder::new()
            .name("malus-canopy-io".to_string())
            .spawn(move || {
                // Termina al soltar `CanopyLoader`, que cierra los dos canales.
                while let Ok(request) = inbox.recv() {
                    if outbox.send(load(request)).is_err() {
                        break;
                    }
                }
            });
        if let Err(err) = spawned {
            warn!("⚠️ [Canopy] No se pudo iniciar el hilo de lecturas: {err}");
        }
        Self { requests, loaded, icons: HashMap::new(), version: 0 }
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// Pide releer la configuración y el portapapeles. Llegan por [`Self::poll`], salvo que no haya
    /// hilo: entonces se leen aquí mismo.
    pub(crate) fn request_settings(&mut self) -> Option<Settings> {
        self.request(Request::Settings)
    }

    pub(crate) fn remember(&mut self, query: String, target: Option<String>) {
        let _ = self.request(Request::Remember { query, target });
    }

    pub(crate) fn set_quick_keys(&mut self, target: String, title: String, keys: String) {
        let _ = self.request(Request::QuickKeys { target, title, keys });
    }

    /// Los iconos que cumplan `which` se releen la próxima vez que hagan falta.
    pub(crate) fn mark_stale(&mut self, which: impl Fn(&str, &Icon) -> bool) {
        for ((name, _), slot) in &mut self.icons {
            slot.stale |= which(name, &slot.icon);
        }
    }

    /// El icono, si ya está. Si no, lo pide.
    pub(crate) fn icon(&mut self, name: &str, size: i32) -> Icon {
        if name.is_empty() {
            return Icon::Missing;
        }
        let key = (name.to_string(), size);
        let slot = self.icons.entry(key.clone()).or_insert(Slot {
            icon: Icon::Pending,
            loading: false,
            stale: true,
        });
        if slot.stale && !slot.loading {
            slot.stale = false;
            slot.loading = true;
            let _ = self.request(Request::Icon { name: key.0.clone(), size });
        }
        let icon = self.icons[&key].icon.clone();
        if !matches!(icon, Icon::Pending) {
            return icon;
        }
        // Mientras llega este tamaño vale cualquier otro que ya esté.
        ICON_SIZES
            .iter()
            .filter_map(|other| self.icons.get(&(key.0.clone(), *other)))
            .find(|slot| matches!(slot.icon, Icon::Ready(_)))
            .map_or(Icon::Pending, |slot| slot.icon.clone())
    }

    /// Recoge lo que haya llegado, sin esperar.
    pub(crate) fn poll(&mut self) -> Option<Settings> {
        let mut settings = None;
        while let Ok(loaded) = self.loaded.try_recv() {
            settings = self.accept(loaded).or(settings);
        }
        settings
    }

    fn request(&mut self, request: Request) -> Option<Settings> {
        let unsent = self.requests.send(request).err()?;
        self.accept(load(unsent.0))
    }

    fn accept(&mut self, loaded: Loaded) -> Option<Settings> {
        self.version += 1;
        match loaded {
            Loaded::Icon { name, size, pixels } => {
                if let Some(slot) = self.icons.get_mut(&(name, size)) {
                    slot.icon = pixels
                        .and_then(IconPixels::into_surface)
                        .map_or(Icon::Missing, Icon::Ready);
                    slot.loading = false;
                }
                None
            }
            Loaded::Settings(settings) => Some(*settings),
            Loaded::Saved => None,
        }
    }
}

fn load(request: Request) -> Loaded {
    match request {
        Request::Icon { name, size } => {
            let pixels = crate::canopy_visual::load_icon_pixels(&name, size);
            Loaded::Icon { name, size, pixels }
        }
        Request::Settings => Loaded::Settings(Box::new(Settings::load())),
        // Se lee antes de guardar: Ajustes puede haberlo vaciado.
        Request::Remember { query, target } => {
            let mut history = History::load();
            history.remember(&query, target.as_deref());
            if let Err(err) = history.save() {
                warn!("⚠️ [Canopy] No se pudo guardar el historial: {err}");
            }
            Loaded::Saved
        }
        Request::QuickKeys { target, title, keys } => {
            let mut known = QuickKeys::load();
            known.set(&target, &title, &keys);
            if let Err(err) = known.save() {
                warn!("⚠️ [Canopy] No se pudieron guardar las teclas rápidas: {err}");
            }
            Loaded::Saved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait(loader: &mut CanopyLoader) {
        let version = loader.version();
        let limit = Instant::now() + Duration::from_secs(20);
        while loader.version() == version {
            assert!(Instant::now() < limit, "el hilo no respondió");
            std::thread::sleep(Duration::from_millis(2));
            loader.poll();
        }
    }

    fn malus_icon() -> String {
        format!("{}/../../data/icons/terminal-logo.svg", env!("CARGO_MANIFEST_DIR"))
    }

    #[test]
    fn icons_arrive_later_and_another_size_fills_in_meanwhile() {
        let mut loader = CanopyLoader::new();
        let icon = malus_icon();
        assert!(matches!(loader.icon(&icon, 48), Icon::Pending));
        // Pedirlo otra vez no lo encola de nuevo.
        assert!(matches!(loader.icon(&icon, 48), Icon::Pending));
        wait(&mut loader);
        let Icon::Ready(surface) = loader.icon(&icon, 48) else { panic!("no llegó") };
        assert_eq!((surface.width(), surface.height()), (48, 48));

        let Icon::Ready(other) = loader.icon(&icon, 44) else { panic!("sin sustituto") };
        assert_eq!(other.width(), 48);
        wait(&mut loader);
        let Icon::Ready(own) = loader.icon(&icon, 44) else { panic!("no llegó") };
        assert_eq!(own.width(), 44);
        assert_eq!(loader.version(), 2);
    }

    #[test]
    fn a_stale_icon_stays_visible_while_it_is_read_again() {
        let mut loader = CanopyLoader::new();
        let icon = malus_icon();
        loader.icon(&icon, 34);
        wait(&mut loader);
        loader.mark_stale(|name, _| name == icon);
        assert!(matches!(loader.icon(&icon, 34), Icon::Ready(_)));
        wait(&mut loader);
        assert!(matches!(loader.icon(&icon, 34), Icon::Ready(_)));
        assert_eq!(loader.version(), 2);
    }

    #[test]
    fn what_was_copied_too_long_ago_is_not_shown() {
        let config = CanopyConfig { clipboard_retention_minutes: 30, ..CanopyConfig::default() };
        assert!(is_available(10_000, 10_000 + 30 * 60, &config));
        assert!(!is_available(10_000, 10_001 + 30 * 60, &config));
        assert!(is_available(0, 10_000_000, &config), "lo guardado antes de apuntar la hora");
    }

    #[test]
    fn missing_icons_are_not_asked_for_again_until_marked() {
        let mut loader = CanopyLoader::new();
        assert!(matches!(loader.icon("", 48), Icon::Missing));
        assert!(matches!(loader.icon("malus-no-existe", 48), Icon::Pending));
        wait(&mut loader);
        assert!(matches!(loader.icon("malus-no-existe", 48), Icon::Missing));
        assert!(!loader.icons[&("malus-no-existe".to_string(), 48)].loading);
        loader.mark_stale(|_, icon| matches!(icon, Icon::Missing));
        assert!(matches!(loader.icon("malus-no-existe", 48), Icon::Missing));
        assert!(loader.icons[&("malus-no-existe".to_string(), 48)].loading);
    }

    #[test]
    fn without_the_thread_it_reads_on_the_spot() {
        let mut loader = CanopyLoader::new();
        let (requests, inbox) = channel();
        drop(inbox);
        loader.requests = requests;
        assert!(matches!(loader.icon(&malus_icon(), 48), Icon::Ready(_)));
        assert!(loader.request_settings().is_some());
    }
}
