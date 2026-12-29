//! Lo que enseñan los widgets. Cada fuente se lee fuera del hilo principal, solo mientras haya a la
//! vista un widget que la use, y avisa al llegar algo nuevo.

pub mod album;
pub mod battery;
pub mod events;
pub mod files;
pub mod holidays;
pub use malus_de_common::media;
pub mod system;
pub mod weather;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use malus_de_common::widgets::{City, WidgetItem, WidgetKind};

use crate::usage::Day;

/// Algo que hay que leer. Las del clima y las fotos dependen de lo que se haya elegido.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Job {
    Battery,
    Weather(String),
    Events,
    Files,
    Notes,
    Album(Option<PathBuf>),
    Usage,
    System,
    Media,
    Apps,
}

/// Lo último que se ha leído.
#[derive(Default)]
pub struct Data {
    pub battery: Vec<battery::Power>,
    pub weather: HashMap<String, weather::Weather>,
    /// Ciudades cuya última petición falló.
    pub offline: HashSet<String>,
    /// Cuándo llegó por primera vez el tiempo de cada una: entra con un fundido.
    pub arrived: HashMap<String, Instant>,
    pub events: Vec<events::Event>,
    pub files: Vec<files::RecentFile>,
    pub notes: Vec<files::Note>,
    pub album: HashMap<Option<PathBuf>, album::Photo>,
    pub usage: Day,
    pub system: system::Load,
    pub media: Option<media::Media>,
    pub apps: Vec<files::App>,
    /// Consejo que se enseña ahora.
    pub tip: usize,
}

type Apply = Box<dyn FnOnce(&mut Data) + Send>;

#[derive(Default)]
struct Hub {
    asked: HashMap<Job, Instant>,
    busy: HashSet<Job>,
}

thread_local! {
    static DATA: RefCell<Data> = RefCell::new(Data { tip: today_number(), ..Default::default() });
    static HUB: RefCell<Hub> = RefCell::default();
}

/// Un consejo distinto cada día.
fn today_number() -> usize {
    glib::DateTime::now_local().map_or(0, |d| d.day_of_year() as usize)
}

/// Lee los datos que hay ahora.
pub fn with<R>(f: impl FnOnce(&Data) -> R) -> R {
    DATA.with(|d| f(&d.borrow()))
}

pub fn update(f: impl FnOnce(&mut Data)) {
    DATA.with(|d| f(&mut d.borrow_mut()));
}

/// La zona horaria `id`, si existe: a GLib le vale cualquier nombre y devuelve UTC.
pub(crate) fn zone(id: &str) -> Option<glib::TimeZone> {
    let zone = glib::TimeZone::new(Some(id));
    (zone.identifier() != "UTC" || id.ends_with("UTC")).then_some(zone)
}

pub fn city_key(city: &City) -> String {
    format!("{:.2},{:.2}", city.lat, city.lon)
}

impl Job {
    /// Cada cuánto se vuelve a leer mientras se ve.
    fn every(&self) -> Duration {
        Duration::from_secs(match self {
            Job::System | Job::Media => 2,
            Job::Battery | Job::Files | Job::Notes | Job::Usage => 20,
            Job::Events | Job::Apps => 60,
            Job::Album(_) => 300,
            Job::Weather(_) => 20 * 60,
        })
    }

    fn read(&self, city: Option<City>) -> Option<Apply> {
        fn put<T: Send + 'static>(value: T, set: impl FnOnce(&mut Data, T) + Send + 'static) -> Option<Apply> {
            Some(Box::new(move |d| set(d, value)))
        }
        match self {
            Job::Battery => put(battery::read(), |d, v| d.battery = v),
            Job::Weather(key) => {
                let (key, got) = (key.clone(), weather::read(&city?));
                Some(Box::new(move |d| match got {
                    Some(w) => {
                        d.offline.remove(&key);
                        d.arrived.entry(key.clone()).or_insert_with(Instant::now);
                        d.weather.insert(key, w);
                    }
                    None => {
                        d.offline.insert(key);
                    }
                }))
            }
            Job::Events => put(events::read(), |d, v| d.events = v),
            Job::Files => put(files::recent(), |d, v| d.files = v),
            Job::Notes => put(files::notes(), |d, v| d.notes = v),
            Job::Album(folder) => {
                let (key, photo) = (folder.clone(), album::read(folder.as_deref()));
                Some(Box::new(move |d| {
                    d.album.insert(key, photo);
                }))
            }
            Job::Usage => put(crate::usage::today(), |d, v| d.usage = v),
            Job::System => put(system::read(), |d, v| d.system = v),
            Job::Media => put(media::read(), |d, v| d.media = v),
            Job::Apps => put(files::dock_apps(), |d, v| d.apps = v),
        }
    }
}

/// Lo que necesita un widget. `sample` = el de la galería, que no pide nada a internet.
pub fn jobs(item: &WidgetItem, sample: bool) -> Vec<(Job, Option<City>)> {
    use WidgetKind as K;
    let one = |job| vec![(job, None)];
    match item.kind {
        K::AppFolder => one(Job::Apps),
        K::Battery => one(Job::Battery),
        K::RecentFiles => one(Job::Files),
        K::UpNext | K::Agenda => one(Job::Events),
        K::Forecast | K::WeatherDetails | K::DailyForecast | K::Sun if !sample => {
            crate::cities::of(item).map(|c| (Job::Weather(city_key(&c)), Some(c))).into_iter().collect()
        }
        K::Album => one(Job::Album(item.folder.clone())),
        K::NowPlaying => one(Job::Media),
        K::NotesFolder | K::Note => one(Job::Notes),
        K::Performance => one(Job::System),
        K::DailyActivity => one(Job::Usage),
        _ => Vec::new(),
    }
}

/// Lee lo que ya toque de `wanted` y llama a `on_ready` con lo que haya llegado.
pub fn refresh(wanted: Vec<(Job, Option<City>)>, on_ready: impl Fn(&Job) + Clone + 'static) {
    for (job, city) in wanted {
        let due = HUB.with(|h| {
            let mut h = h.borrow_mut();
            // Sin conexión se vuelve a probar antes.
            let failed = matches!(&job, Job::Weather(key) if with(|d| d.offline.contains(key)));
            let every = if failed { Duration::from_secs(60) } else { job.every() };
            let due = h.asked.get(&job).is_none_or(|at| at.elapsed() >= every);
            due && h.busy.insert(job.clone())
        });
        if !due {
            continue;
        }
        let on_ready = on_ready.clone();
        glib::spawn_future_local(async move {
            let reader = job.clone();
            let got = gio::spawn_blocking(move || reader.read(city)).await;
            HUB.with(|h| {
                let mut h = h.borrow_mut();
                h.busy.remove(&job);
                h.asked.insert(job.clone(), Instant::now());
            });
            if let Ok(Some(apply)) = got {
                update(apply);
                on_ready(&job);
            }
        });
    }
}

/// Que se lea otra vez en cuanto se pueda.
pub fn expire(job: &Job) {
    HUB.with(|h| h.borrow_mut().asked.remove(job));
}

/// Descarga por HTTPS, sin nada que identifique al usuario. Bloquea.
pub(crate) fn fetch(url: &str) -> Option<Vec<u8>> {
    let out = Command::new("curl")
        .args(["-sSL", "--fail", "--proto", "=https", "--proto-redir", "=https", "-A", "malus-de"])
        .args(["--connect-timeout", "8", "--max-time", "20", "--max-filesize", "2097152", "--globoff", "--", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Carpeta de datos propia (`~/.local/share/malus-de`).
pub(crate) fn data_dir() -> PathBuf {
    glib::user_data_dir().join("malus-de")
}
