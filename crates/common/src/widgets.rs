//! Widgets del centro de notificaciones y del escritorio: el catálogo y los que ha puesto el usuario
//! (`~/.config/malus-de/widgets.toml`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::t;

/// Tamaño de un widget, en la cuadrícula de dos columnas de la barra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetSize {
    Small,
    Medium,
    Large,
}

impl WidgetSize {
    /// Lado de una celda y separación (px lógicos).
    pub const CELL: f64 = 164.0;
    pub const GAP: f64 = 16.0;

    pub fn pixels(self) -> (f64, f64) {
        let double = Self::CELL * 2.0 + Self::GAP;
        match self {
            Self::Small => (Self::CELL, Self::CELL),
            Self::Medium => (double, Self::CELL),
            Self::Large => (double, double),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        [Self::Small, Self::Medium, Self::Large].into_iter().find(|s| s.id() == id)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Small => t("widgets.size_small"),
            Self::Medium => t("widgets.size_medium"),
            Self::Large => t("widgets.size_large"),
        }
    }
}

const S: &[WidgetSize] = &[WidgetSize::Small];
const L: &[WidgetSize] = &[WidgetSize::Large];
const SM: &[WidgetSize] = &[WidgetSize::Small, WidgetSize::Medium];
const SML: &[WidgetSize] = &[WidgetSize::Small, WidgetSize::Medium, WidgetSize::Large];

/// Apps a las que pertenecen, con su icono, en el orden de la barra lateral de la galería (alfabético
/// en español; la galería las ordena en el idioma de la sesión).
macro_rules! apps {
    ($($variant:ident $id:literal $icon:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum WidgetApp {
            $($variant,)*
        }

        impl WidgetApp {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            pub fn display_name(self) -> &'static str {
                match self {
                    $(Self::$variant => t(concat!("widgets.app_", $id)),)*
                }
            }

            pub fn icon_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $icon,)*
                }
            }
        }
    };
}

apps! {
    Apps "apps" "view-app-grid",
    Batteries "batteries" "battery",
    Branches "branches" "dev.malus.Branches",
    Calendar "calendar" "org.gnome.Calendar",
    Weather "weather" "org.gnome.Weather",
    Tips "tips" "applications-featured",
    Photos "photos" "org.gnome.Photos",
    Music "music" "org.gnome.Music",
    Notes "notes" "org.gnome.Notes",
    Clipboard "clipboard" "dev.malus.Clipboard",
    Clock "clock" "org.gnome.clocks",
    System "system" "utilities-system-monitor",
    ScreenTime "screen_time" "hourglass",
}

/// Una fila por widget: variante, identificador (el que se guarda), app y tamaños posibles.
macro_rules! kinds {
    ($($variant:ident $id:literal $app:ident $sizes:ident;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum WidgetKind {
            $(#[serde(rename = $id)] $variant,)*
        }

        impl WidgetKind {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            pub fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id,)*
                }
            }

            pub fn app(self) -> WidgetApp {
                match self {
                    $(Self::$variant => WidgetApp::$app,)*
                }
            }

            pub fn sizes(self) -> &'static [WidgetSize] {
                match self {
                    $(Self::$variant => $sizes,)*
                }
            }

            pub fn display_name(self) -> &'static str {
                match self {
                    $(Self::$variant => t(concat!("widgets.name_", $id)),)*
                }
            }

            pub fn description(self) -> &'static str {
                match self {
                    $(Self::$variant => t(concat!("widgets.about_", $id)),)*
                }
            }
        }
    };
}

kinds! {
    AppFolder "app_folder" Apps SML;
    Battery "battery" Batteries SML;
    RecentFiles "recent_files" Branches SML;
    UpNext "up_next" Calendar SML;
    Date "date" Calendar S;
    Month "month" Calendar S;
    Agenda "agenda" Calendar L;
    Forecast "forecast" Weather SML;
    WeatherDetails "weather_details" Weather S;
    DailyForecast "daily_forecast" Weather S;
    Sun "sun" Weather S;
    Tips "tips" Tips SML;
    Album "album" Photos SML;
    NowPlaying "now_playing" Music SM;
    NotesFolder "notes_folder" Notes SML;
    Note "note" Notes S;
    Shelf "shelf" Clipboard SML;
    ClockDigital "clock_digital" Clock S;
    ClockOne "clock_1" Clock S;
    ClockTwo "clock_2" Clock S;
    ClockThree "clock_3" Clock S;
    CityDigital "city_digital" Clock S;
    CityOne "city_1" Clock S;
    CityTwo "city_2" Clock S;
    CityThree "city_3" Clock S;
    WorldClock "world_clock" Clock SM;
    Performance "performance" System SM;
    DailyActivity "daily_activity" ScreenTime SML;
}

impl WidgetKind {
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.id() == id)
    }

    /// Cuántas ciudades se eligen en él.
    pub fn cities(self) -> usize {
        match self {
            Self::Forecast | Self::WeatherDetails | Self::DailyForecast | Self::Sun => 1,
            Self::CityDigital | Self::CityOne | Self::CityTwo | Self::CityThree => 1,
            Self::WorldClock => 4,
            _ => 0,
        }
    }

    /// Necesita que se elija una ciudad antes de enseñar nada: hasta entonces no sale ningún dato del
    /// equipo.
    pub fn asks_for_city(self) -> bool {
        self.app() == WidgetApp::Weather
    }

    /// Se le puede elegir una carpeta.
    pub fn has_folder(self) -> bool {
        self == Self::Album
    }
}

/// Una ciudad elegida, con lo que hace falta para su hora y su tiempo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct City {
    pub name: String,
    /// Zona horaria IANA («America/Mexico_City»).
    pub zone: String,
    pub lat: f64,
    pub lon: f64,
}

/// Un widget de la barra.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetItem {
    pub id: u32,
    pub kind: WidgetKind,
    pub size: WidgetSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cities: Vec<City>,
}

impl WidgetItem {
    pub fn new(kind: WidgetKind, size: WidgetSize) -> Self {
        Self { id: 0, kind, size, folder: None, cities: Vec::new() }
    }
}

/// Un widget del escritorio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesktopWidget {
    /// Identidad de su pantalla, la misma con la que se recuerdan los iconos.
    pub display: String,
    /// Su esquina en ella (px lógicos).
    pub x: f64,
    pub y: f64,
    #[serde(flatten)]
    pub item: WidgetItem,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetsConfig {
    /// Se ha quitado el consejo de arriba de la galería.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tip_hidden: bool,
    /// Los del centro de notificaciones, por orden.
    #[serde(rename = "widget")]
    pub items: Vec<WidgetItem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub desktop: Vec<DesktopWidget>,
    /// Las ciudades que se han elegido alguna vez: «Tus ubicaciones».
    #[serde(rename = "place", skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<City>,
}

/// Cuántas se recuerdan.
const PLACES: usize = 12;

/// Un widget que ya no existe (o el de una versión más nueva) no se lleva por delante a los demás.
#[derive(Default, Deserialize)]
struct Loose {
    #[serde(default)]
    tip_hidden: bool,
    #[serde(default)]
    widget: Vec<toml::Value>,
    #[serde(default)]
    desktop: Vec<toml::Value>,
    #[serde(default)]
    place: Vec<toml::Value>,
}

impl WidgetsConfig {
    pub fn path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/widgets.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Self {
        let raw = std::fs::read_to_string(path).unwrap_or_default();
        let loose: Loose = toml::from_str(&raw).unwrap_or_default();
        let mut cfg = Self { tip_hidden: loose.tip_hidden, ..Default::default() };
        cfg.places = loose.place.into_iter().filter_map(|p| p.try_into().ok()).take(PLACES).collect();
        for value in loose.widget {
            if let Ok(item) = value.try_into::<WidgetItem>() {
                let item = cfg.adopt(item);
                cfg.items.push(item);
            }
        }
        for value in loose.desktop {
            if let Ok(w) = value.try_into::<DesktopWidget>() {
                if w.x.is_finite() && w.y.is_finite() {
                    let item = cfg.adopt(w.item);
                    cfg.desktop.push(DesktopWidget { item, ..w });
                }
            }
        }
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let raw = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::config::write_file_atomic_if_changed(path, &raw).map(|_| ())
    }

    /// Su tamaño ha de ser uno de los suyos, y su número, único.
    fn adopt(&self, item: WidgetItem) -> WidgetItem {
        let size = if item.kind.sizes().contains(&item.size) { item.size } else { item.kind.sizes()[0] };
        let id = if self.all().any(|i| i.id == item.id) { self.free_id() } else { item.id };
        WidgetItem { id, size, ..item }
    }

    fn all(&self) -> impl Iterator<Item = &WidgetItem> {
        self.items.iter().chain(self.desktop.iter().map(|w| &w.item))
    }

    fn free_id(&self) -> u32 {
        self.all().map(|i| i.id).max().unwrap_or(0) + 1
    }

    /// Las ciudades que se han elegido, y las que enseñan los widgets.
    pub fn known_places(&self) -> Vec<City> {
        let mut out: Vec<City> = Vec::new();
        for city in self.places.iter().chain(self.all().flat_map(|i| &i.cities)) {
            if !out.iter().any(|c| c.name == city.name) {
                out.push(city.clone());
            }
        }
        out
    }

    /// La recuerda; si ya hay muchas, olvida la más antigua.
    pub fn remember_place(&mut self, city: &City) {
        self.places.retain(|c| c.name != city.name);
        self.places.push(city.clone());
        if self.places.len() > PLACES {
            self.places.remove(0);
        }
    }

    /// Lo pone en el escritorio y devuelve su número.
    pub fn insert_on_desktop(&mut self, mut item: WidgetItem, display: &str, (x, y): (f64, f64)) -> u32 {
        item.id = self.free_id();
        let id = item.id;
        self.desktop.push(DesktopWidget { display: display.to_string(), x, y, item });
        id
    }

    /// Lleva al escritorio el widget `id`, esté donde esté.
    pub fn move_to_desktop(&mut self, id: u32, display: &str, (x, y): (f64, f64)) {
        if let Some(item) = self.get(id).cloned() {
            self.remove(id);
            self.desktop.push(DesktopWidget { display: display.to_string(), x, y, item });
        }
    }

    /// Lo lleva al final de los del centro de notificaciones.
    pub fn move_to_center(&mut self, id: u32) {
        if let Some(item) = self.get(id).cloned() {
            self.remove(id);
            self.items.push(item);
        }
    }

    pub fn get(&self, id: u32) -> Option<&WidgetItem> {
        self.all().find(|i| i.id == id)
    }

    /// Lo pone en el puesto `at` (el último, si se pasa) y devuelve su número.
    pub fn insert(&mut self, at: usize, mut item: WidgetItem) -> u32 {
        item.id = self.free_id();
        let id = item.id;
        self.items.insert(at.min(self.items.len()), item);
        id
    }

    pub fn remove(&mut self, id: u32) {
        self.items.retain(|i| i.id != id);
        self.desktop.retain(|w| w.item.id != id);
    }

    /// Lo lleva al puesto `to` de los que quedan sin él.
    pub fn move_to(&mut self, id: u32, to: usize) {
        if let Some(from) = self.items.iter().position(|i| i.id == id) {
            let item = self.items.remove(from);
            self.items.insert(to.min(self.items.len()), item);
        }
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut WidgetItem> {
        self.items.iter_mut().chain(self.desktop.iter_mut().map(|w| &mut w.item)).find(|i| i.id == id)
    }
}

/// Un sitio del escritorio: esquina, ancho y alto (px lógicos de su pantalla).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Place {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Hay menos de `gap` entre los dos.
    pub fn crowds(&self, other: &Self, gap: f64) -> bool {
        let near = |a: f64, aw: f64, b: f64, bw: f64| a + aw + gap > b + 0.5 && b + bw + gap > a + 0.5;
        near(self.x, self.w, other.x, other.w) && near(self.y, self.h, other.y, other.h)
    }
}

/// A menos de esto de quedar alineado con otro, o con el borde, se alinea.
const MAGNET: f64 = 12.0;

/// Dónde queda un widget de `size` que se suelta con la esquina en `at`: donde se ha soltado, alineado con
/// lo que tenga cerca, o en el sitio más próximo en el que no pise a los demás.
pub fn settle(size: (f64, f64), at: (f64, f64), others: &[Place], area: Place) -> (f64, f64) {
    let gap = WidgetSize::GAP;
    // Las posiciones que se tocan con algo, en un eje.
    let guides = |low: f64, room: f64, side: f64, spans: &mut dyn Iterator<Item = (f64, f64)>| {
        let high = (low + room - side).max(low);
        let mut out = vec![low, high];
        for (start, length) in spans {
            out.extend([start, start + length - side, start + length + gap, start - gap - side]);
        }
        out.retain(|v| *v >= low - 0.5 && *v <= high + 0.5);
        (out, high)
    };
    let (mut xs, right) = guides(area.x, area.w, size.0, &mut others.iter().map(|o| (o.x, o.w)));
    let (mut ys, bottom) = guides(area.y, area.h, size.1, &mut others.iter().map(|o| (o.y, o.h)));
    let held = (at.0.clamp(area.x, right), at.1.clamp(area.y, bottom));
    let pull = |v: f64, guides: &[f64]| {
        let near = guides.iter().copied().min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
        near.filter(|g| (g - v).abs() <= MAGNET).unwrap_or(v)
    };
    let free = |(x, y): (f64, f64)| {
        let here = Place::new(x, y, size.0, size.1);
        !others.iter().any(|o| here.crowds(o, gap))
    };
    let pulled = (pull(held.0, &xs), pull(held.1, &ys));
    if let Some(at) = [pulled, held].into_iter().find(|at| free(*at)) {
        return at;
    }
    xs.push(held.0);
    ys.push(held.1);
    xs.iter()
        .flat_map(|x| ys.iter().map(move |y| (*x, *y)))
        .filter(|at| free(*at))
        .min_by(|a, b| (a.0 - held.0).hypot(a.1 - held.1).total_cmp(&(b.0 - held.0).hypot(b.1 - held.1)))
        // No cabe en ninguna parte: encima de otro.
        .unwrap_or(held)
}

/// Dónde queda cada widget guardado (tamaño y esquina) en una pantalla que ahora mide `area`. El que cabe
/// donde estaba no se mueve; si dos se pisan, el primero manda.
pub fn arrange_desktop(widgets: &[(WidgetSize, (f64, f64))], area: Place) -> Vec<(f64, f64)> {
    let mut taken: Vec<Place> = Vec::with_capacity(widgets.len());
    for (size, at) in widgets {
        let (w, h) = size.pixels();
        let here = Place::new(at.0, at.1, w, h);
        let inside = here.x >= area.x - 0.5
            && here.y >= area.y - 0.5
            && here.x + w <= area.x + area.w + 0.5
            && here.y + h <= area.y + area.h + 0.5;
        // De lo que se puso con otra separación solo importa que no se pise.
        let fits = inside && !taken.iter().any(|t| here.crowds(t, 0.0));
        let (x, y) = if fits { *at } else { settle((w, h), *at, &taken, area) };
        taken.push(Place::new(x, y, w, h));
    }
    taken.iter().map(|t| (t.x, t.y)).collect()
}

type Listener = Box<dyn Fn()>;

thread_local! {
    /// Lo que ocupan los widgets en el escritorio de cada pantalla. Quien los pone y quien coloca los
    /// iconos viven en el mismo proceso.
    static TAKEN: RefCell<Vec<(String, Vec<Place>)>> = const { RefCell::new(Vec::new()) };
    static ON_TAKEN: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

/// Los widgets del escritorio ocupan ahora estos sitios.
pub fn set_taken(taken: Vec<(String, Vec<Place>)>) {
    if TAKEN.with(|t| std::mem::replace(&mut *t.borrow_mut(), taken.clone()) != taken) {
        ON_TAKEN.with(|f| {
            if let Some(f) = f.borrow().as_ref() {
                f();
            }
        });
    }
}

/// Lo que ocupan en la pantalla `display`.
pub fn taken(display: &str) -> Vec<Place> {
    TAKEN.with(|t| t.borrow().iter().find(|(d, _)| d == display).map(|(_, p)| p.clone()).unwrap_or_default())
}

/// Avisa a `f` cada vez que cambian.
pub fn on_taken(f: impl Fn() + 'static) {
    ON_TAKEN.with(|l| *l.borrow_mut() = Some(Box::new(f)));
}

/// Unidades y primer día de la semana elegidos en Ajustes > General > Idioma y región.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct Region {
    pub celsius: bool,
    /// `0` = métrico, `1` = estadounidense, `2` = imperial.
    pub measurement_system: usize,
    /// `0` = domingo, `1` = lunes, `2` = sábado.
    pub first_weekday: usize,
}

impl Default for Region {
    fn default() -> Self {
        Self { celsius: true, measurement_system: 0, first_weekday: 0 }
    }
}

impl Region {
    pub fn load() -> Self {
        let raw = std::fs::read_to_string(WidgetsConfig::path().with_file_name("general-settings.toml"));
        raw.ok().and_then(|raw| toml::from_str(&raw).ok()).unwrap_or_default()
    }

    /// Una temperatura en °C, en los grados elegidos.
    pub fn degrees(&self, celsius: f64) -> f64 {
        if self.celsius { celsius } else { celsius * 1.8 + 32.0 }
    }
}

/// Esquina de cada widget (px lógicos, desde la del primero) y alto total. Los pequeños van de dos en
/// dos; si a uno no le sigue otro, su hueco se queda libre.
pub fn arrange(sizes: &[WidgetSize]) -> (Vec<(f64, f64)>, f64) {
    let mut at = Vec::with_capacity(sizes.len());
    let (mut y, mut half) = (0.0, false);
    let row = WidgetSize::CELL + WidgetSize::GAP;
    for size in sizes {
        if *size == WidgetSize::Small {
            at.push((if half { row } else { 0.0 }, y));
            if half {
                y += row;
            }
            half = !half;
        } else {
            if half {
                y += row;
                half = false;
            }
            at.push((0.0, y));
            y += size.pixels().1 + WidgetSize::GAP;
        }
    }
    if half {
        y += row;
    }
    (at, (y - WidgetSize::GAP).max(0.0))
}

/// Puesto en el que cae un widget de tamaño `size` cuya esquina está en (`x`, `y`) entre los demás:
/// el que deja su sitio más cerca de donde está.
pub fn nearest_place(others: &[WidgetSize], size: WidgetSize, x: f64, y: f64) -> usize {
    let distance = |at: usize| {
        let mut all = others.to_vec();
        all.insert(at, size);
        let (px, py) = arrange(&all).0[at];
        (px - x).hypot(py - y)
    };
    (0..=others.len()).min_by(|a, b| distance(*a).total_cmp(&distance(*b))).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use WidgetSize::{Large, Medium, Small};

    #[test]
    fn every_widget_has_a_size_a_name_and_a_unique_id() {
        for (i, kind) in WidgetKind::ALL.iter().enumerate() {
            assert!(!kind.sizes().is_empty());
            assert_eq!(WidgetKind::from_id(kind.id()), Some(*kind));
            assert!(WidgetKind::ALL[..i].iter().all(|k| k.id() != kind.id()));
            for text in [kind.display_name(), kind.description(), kind.app().display_name()] {
                assert!(!text.starts_with("widgets."), "falta el texto {text}");
            }
        }
        assert!(WidgetApp::ALL.iter().all(|a| WidgetKind::ALL.iter().any(|k| k.app() == *a)));
    }

    #[test]
    fn small_ones_go_in_pairs_and_the_rest_take_the_row() {
        let (at, height) = arrange(&[Small, Small, Medium, Small, Large]);
        assert_eq!(at, [(0.0, 0.0), (180.0, 0.0), (0.0, 180.0), (0.0, 360.0), (0.0, 540.0)]);
        assert_eq!(height, 540.0 + 344.0);
        assert_eq!(arrange(&[]).1, 0.0);
        assert_eq!(arrange(&[Small]).1, 164.0);
    }

    #[test]
    fn a_dragged_widget_lands_where_it_is_held() {
        let others = [Medium, Medium];
        assert_eq!(nearest_place(&others, Medium, 10.0, -30.0), 0);
        assert_eq!(nearest_place(&others, Medium, 0.0, 170.0), 1);
        assert_eq!(nearest_place(&others, Large, 0.0, 900.0), 2);
        // Junto a otro pequeño, a su derecha.
        assert_eq!(nearest_place(&[Small], Small, 170.0, 5.0), 1);
        assert_eq!(nearest_place(&[], Small, 170.0, 5.0), 0);
    }

    const DESK: Place = Place { x: 16.0, y: 40.0, w: 1408.0, h: 844.0 };

    #[test]
    fn a_desktop_widget_stays_where_it_is_dropped() {
        let size = Medium.pixels();
        assert_eq!(settle(size, (485.0, 172.0), &[], DESK), (485.0, 172.0));
        // Junto a un borde se pega a él, y no se sale.
        assert_eq!(settle(size, (22.0, 33.0), &[], DESK), (16.0, 40.0));
        assert_eq!(settle(size, (4000.0, 4000.0), &[], DESK), (1080.0, 720.0));
        // Al lado de otro, se alinea con él y deja la separación de siempre.
        let other = Place::new(300.0, 200.0, 344.0, 164.0);
        assert_eq!(settle(size, (668.0, 207.0), &[other], DESK), (660.0, 200.0));
    }

    #[test]
    fn a_desktop_widget_never_covers_another() {
        let others = [Place::new(300.0, 200.0, 344.0, 164.0), Place::new(660.0, 200.0, 164.0, 164.0)];
        for size in [Small, Medium, Large] {
            for at in [(310.0, 210.0), (500.0, 260.0), (650.0, 190.0), (16.0, 40.0)] {
                let (x, y) = settle(size.pixels(), at, &others, DESK);
                let here = Place::new(x, y, size.pixels().0, size.pixels().1);
                assert!(!others.iter().any(|o| here.crowds(o, WidgetSize::GAP)), "{size:?} {at:?} -> {x} {y}");
                assert!(x >= DESK.x && x + here.w <= DESK.x + DESK.w && y >= DESK.y && y + here.h <= DESK.y + DESK.h);
            }
        }
        // Sin sitio, se queda dentro de la pantalla.
        let full = [DESK];
        assert_eq!(settle(Small.pixels(), (100.0, 100.0), &full, DESK), (100.0, 100.0));
    }

    #[test]
    fn a_smaller_screen_brings_widgets_back_inside() {
        let saved = [(Small, (1200.0, 700.0)), (Small, (100.0, 100.0)), (Medium, (110.0, 110.0))];
        assert_eq!(arrange_desktop(&saved[..2], DESK), [(1200.0, 700.0), (100.0, 100.0)]);
        let at = arrange_desktop(&saved, Place::new(16.0, 40.0, 800.0, 500.0));
        assert_eq!(at[0], (652.0, 376.0));
        assert_eq!(at[1], (100.0, 100.0));
        assert_ne!(at[2], (110.0, 110.0));
    }

    #[test]
    fn widgets_move_between_the_list_and_the_desktop() {
        let mut cfg = WidgetsConfig::default();
        let a = cfg.insert(0, WidgetItem::new(WidgetKind::Battery, Small));
        let b = cfg.insert_on_desktop(WidgetItem::new(WidgetKind::Month, Small), "Pantalla A", (40.0, 50.0));
        assert_ne!(a, b);
        cfg.move_to_desktop(a, "Pantalla B", (1.0, 2.0));
        assert!(cfg.items.is_empty() && cfg.get(a).is_some());
        cfg.move_to_desktop(b, "Pantalla B", (9.0, 9.0));
        assert_eq!(cfg.desktop.len(), 2);
        cfg.get_mut(a).unwrap().size = Medium;

        let path = std::env::temp_dir().join(format!("malus-desktop-widgets-{}.toml", std::process::id()));
        cfg.get_mut(b).unwrap().cities.push(City { name: "Lugo".into(), zone: "Europe/Madrid".into(), lat: 43.0, lon: -7.5 });
        cfg.save_to(&path).unwrap();
        assert_eq!(WidgetsConfig::load_from(&path), cfg);
        let _ = std::fs::remove_file(&path);
        cfg.remove(b);
        assert_eq!(cfg.desktop.len(), 1);
    }

    #[test]
    fn icons_hear_about_the_places_widgets_take() {
        let heard = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = heard.clone();
        on_taken(move || count.set(count.get() + 1));
        let spot = Place::new(1.0, 2.0, 3.0, 4.0);
        set_taken(vec![("A".into(), vec![spot])]);
        set_taken(vec![("A".into(), vec![spot])]);
        assert_eq!((heard.get(), taken("A"), taken("B").len()), (1, vec![spot], 0));
    }

    #[test]
    fn the_file_survives_unknown_widgets_and_wrong_sizes() {
        let path = std::env::temp_dir().join(format!("malus-widgets-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            "[[widget]]\nid = 1\nkind = \"del_futuro\"\nsize = \"small\"\n\
             [[widget]]\nid = 2\nkind = \"month\"\nsize = \"large\"\n\
             [[widget]]\nid = 2\nkind = \"battery\"\nsize = \"medium\"\n",
        )
        .unwrap();
        let mut cfg = WidgetsConfig::load_from(&path);
        let got: Vec<_> = cfg.items.iter().map(|i| (i.id, i.kind, i.size)).collect();
        assert_eq!(got, [(2, WidgetKind::Month, Small), (3, WidgetKind::Battery, Medium)]);

        let mut city = WidgetItem::new(WidgetKind::Forecast, Large);
        city.cities.push(City { name: "Lugo".into(), zone: "Europe/Madrid".into(), lat: 43.0, lon: -7.5 });
        assert_eq!(cfg.insert(0, city), 4);
        cfg.move_to(3, 0);
        cfg.remove(2);
        cfg.save_to(&path).unwrap();
        let back = WidgetsConfig::load_from(&path);
        assert_eq!(back, cfg);
        assert_eq!(back.items.iter().map(|i| i.id).collect::<Vec<_>>(), [3, 4]);
        std::fs::write(&path, "no es toml [").unwrap();
        assert_eq!(WidgetsConfig::load_from(&path), WidgetsConfig::default());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn chosen_places_are_remembered_once_and_not_forever() {
        let city = |name: &str| City { name: name.into(), zone: "Europe/Madrid".into(), lat: 1.0, lon: 2.0 };
        let mut cfg = WidgetsConfig::default();
        let mut item = WidgetItem::new(WidgetKind::Forecast, WidgetSize::Small);
        item.cities = vec![city("Lugo")];
        cfg.insert(0, item);
        cfg.remember_place(&city("Vigo"));
        cfg.remember_place(&city("Lugo"));
        assert_eq!(cfg.known_places().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Vigo", "Lugo"]);
        let dir = std::env::temp_dir().join(format!("malus-places-{}", std::process::id()));
        let path = dir.join("widgets.toml");
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_to(&path).unwrap();
        assert_eq!(WidgetsConfig::load_from(&path).places, cfg.places);
        std::fs::remove_dir_all(&dir).unwrap();
        (0..30).for_each(|i| cfg.remember_place(&city(&i.to_string())));
        assert_eq!((cfg.places.len(), cfg.places[PLACES - 1].name.as_str()), (PLACES, "29"));
    }
}
