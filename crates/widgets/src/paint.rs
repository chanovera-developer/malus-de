//! El aspecto de cada widget. Se dibujan a su tamaño real ([`WidgetSize::pixels`]); quien quiera uno
//! más pequeño (la galería) escala el contexto.

mod calendar;
mod clocks;
mod media;
mod scenery;
mod shelf;
mod status;
mod weather;

use std::cell::RefCell;
use std::path::PathBuf;

use gtk4::cairo;
use malus_de_common::config::MenuBarConfig;
use malus_de_common::i18n::t;
use malus_de_common::widgets::{Region, WidgetItem, WidgetKind, WidgetSize};
use malus_de_ui::shape;
use malus_de_ui::tokens::Rgba;

pub(crate) use scenery::lightning;

use crate::data::weather::Sky;
use crate::data::{Data, Job};
use crate::draw::{Pen, Type, WHITE};

/// Esquina de los widgets: el squircle del sistema con el radio de los globos de notificación.
pub const RADIUS: f64 = 44.0;
pub const EXPONENT: f64 = malus_de_ui::tokens::SQUIRCLE_EXPONENT;

/// Lo que hace un clic.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Abre un archivo o una carpeta con su app.
    Open(PathBuf),
    /// Abre la app Notas (o una nota concreta por su identificador).
    Note(Option<String>),
    /// Una app del Dock: su icono, con el que se sabe si ya está abierta, y su orden.
    Launch { icon: String, command: String },
    /// La primera app instalada de estas.
    App(&'static [&'static str]),
    /// Una sección de Ajustes.
    Settings(&'static str),
    /// Orden al reproductor.
    Media { player: String, method: &'static str },
    NextTip,
    ChooseCity,
    /// Saca el estante de la bandeja de paso. Arrastrando desde ahí se llevan `take`.
    Shelf { take: Vec<u64> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub action: Action,
}

impl Hit {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

/// Los que son un cristal oscuro con el contenido en blanco, y no una tarjeta.
pub fn is_glass(kind: WidgetKind) -> bool {
    use WidgetKind as K;
    matches!(kind, K::AppFolder | K::Battery | K::ClockOne | K::NowPlaying | K::Performance)
}

/// Los que se quedan en gris ellos mismos al atenuarse. Pasarlos por un filtro en cada fotograma de su
/// animación costaría más que dibujarlos.
pub fn fades_itself(kind: WidgetKind) -> bool {
    use WidgetKind as K;
    matches!(kind, K::Forecast | K::WeatherDetails | K::DailyForecast | K::Sun)
}

/// Cada cuánto cambia por sí solo lo que enseña (segundos); los datos nuevos avisan aparte.
pub fn ticks_every(kind: WidgetKind) -> u32 {
    use WidgetKind as K;
    match kind {
        K::ClockDigital | K::ClockOne | K::ClockTwo | K::ClockThree => 1,
        K::CityDigital | K::CityOne | K::CityTwo | K::CityThree | K::WorldClock => 1,
        _ => 60,
    }
}

/// Lo que tarda en aparecer el tiempo sobre las barras de carga (segundos).
const ARRIVAL: f64 = 0.28;

/// Cuánto ha aparecido ya el tiempo de `job` desde que llegó (`1` = del todo).
pub fn arrival(data: &Data, job: &Job) -> Option<f64> {
    let Job::Weather(key) = job else { return None };
    Some((data.arrived.get(key)?.elapsed().as_secs_f64() / ARRIVAL).min(1.0))
}

/// Cuántas veces por segundo se redibuja para animar su cielo. `None` = no tiene, o aún no ha llegado.
pub fn sky_frames(item: &WidgetItem, data: &Data, sample: bool) -> Option<f64> {
    if !fades_itself(item.kind) {
        return None;
    }
    if sample {
        return Some(scenery::frames(Sky::Clear));
    }
    let key = crate::data::city_key(&crate::cities::of(item)?);
    data.weather.get(&key).map(|w| scenery::frames(w.sky))
}

/// Traza el contorno de un widget.
pub fn outline(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    shape::superellipse(cr, x, y, w, h, RADIUS, EXPONENT);
}

/// Lo que no cambia de un widget a otro: hora, idioma y unidades.
pub struct Moment {
    pub now: glib::DateTime,
    pub region: Region,
    pub clock_24h: bool,
}

impl Moment {
    pub fn now() -> Option<Self> {
        Some(Self {
            now: glib::DateTime::now_local().ok()?,
            region: Region::load(),
            clock_24h: MenuBarConfig::load().clock_24h,
        })
    }

    /// «9:41» o «9:41 a.m.».
    fn time(&self, at: &glib::DateTime) -> String {
        let (h, m) = (at.hour(), at.minute());
        if self.clock_24h {
            return format!("{h}:{m:02}");
        }
        let half = t(if h < 12 { "widgets.format.am" } else { "widgets.format.pm" });
        format!("{}:{m:02} {half}", twelve(h))
    }

    /// «18:06» o «6:06 pm»: para donde no cabe [`Self::time`].
    fn time_short(&self, at: &glib::DateTime) -> String {
        if self.clock_24h {
            return self.time(at);
        }
        let half = t(if at.hour() < 12 { "widgets.format.am_short" } else { "widgets.format.pm_short" });
        format!("{}:{:02} {half}", twelve(at.hour()), at.minute())
    }

    /// Solo la hora: «14 h» o «2 pm».
    fn hour(&self, hour: i32) -> String {
        if self.clock_24h {
            return format!("{hour} h");
        }
        let half = t(if hour < 12 { "widgets.format.am_short" } else { "widgets.format.pm_short" });
        format!("{} {half}", twelve(hour))
    }
}

fn twelve(hour: i32) -> i32 {
    (hour + 11) % 12 + 1
}

/// Un widget mientras se dibuja.
struct Scene<'a> {
    p: &'a Pen<'a>,
    data: &'a Data,
    at: &'a Moment,
    item: &'a WidgetItem,
    w: f64,
    h: f64,
    /// El de la galería: enseña datos de muestra en vez de pedir que se configure.
    sample: bool,
    hits: RefCell<Vec<Hit>>,
}

/// Dibuja `item` y dice dónde se puede hacer clic.
pub fn paint(p: &Pen, item: &WidgetItem, data: &Data, at: &Moment, sample: bool) -> Vec<Hit> {
    use WidgetKind as K;
    let (w, h) = item.size.pixels();
    let _ = p.cr.save();
    outline(p.cr, 0.0, 0.0, w, h);
    p.cr.clip();
    p.cr.new_path();
    // Los de cristal llevan siempre el contenido claro.
    let glass = is_glass(item.kind);
    let s = Scene { p, data, at, item, w, h, sample, hits: RefCell::default() };
    if !glass {
        s.fill(s.card());
    }
    match item.kind {
        K::AppFolder => s.app_folder(),
        K::Battery => s.battery(),
        K::RecentFiles => s.recent_files(),
        K::UpNext => s.up_next(),
        K::Date => s.date(),
        K::Month => s.month(),
        K::Agenda => s.agenda(),
        K::Forecast | K::WeatherDetails | K::DailyForecast | K::Sun => s.weather(),
        K::Tips => s.tips(),
        K::Album => s.album(),
        K::NowPlaying => s.now_playing(),
        K::NotesFolder => s.notes_folder(),
        K::Note => s.note(),
        K::ClockDigital | K::CityDigital => s.digital(),
        K::ClockOne | K::ClockTwo | K::ClockThree | K::CityOne | K::CityTwo | K::CityThree => s.analog(),
        K::WorldClock => s.world(),
        K::Performance => s.performance(),
        K::DailyActivity => s.daily_activity(),
        K::Shelf => s.shelf(),
    }
    let _ = p.cr.restore();
    s.hits.into_inner()
}

impl Scene<'_> {
    fn small(&self) -> bool {
        self.item.size == WidgetSize::Small
    }

    fn large(&self) -> bool {
        self.item.size == WidgetSize::Large
    }

    fn card(&self) -> Rgba {
        self.p.back(WHITE, Rgba::hex(0x232325))
    }

    /// Un tono más marcado que la tarjeta, para las zonas de al lado.
    fn panel(&self) -> Rgba {
        self.p.back(Rgba::hex(0xe9e9eb), Rgba::hex(0x2f2f32)).with_alpha(self.p.wash)
    }

    fn fill(&self, color: Rgba) {
        self.backdrop(self.h, color, color);
    }

    /// El fondo de color, desde arriba hasta `h`. Sustituye al que haya: atenuado es translúcido.
    fn backdrop(&self, h: f64, top: Rgba, bottom: Rgba) {
        let wash = |c: Rgba| c.with_alpha(c.a * self.p.wash);
        self.p.cr.set_operator(cairo::Operator::Source);
        self.gradient(0.0, 0.0, self.w, h, wash(top), wash(bottom));
        self.p.cr.set_operator(cairo::Operator::Over);
    }

    fn gradient(&self, x: f64, y: f64, w: f64, h: f64, top: Rgba, bottom: Rgba) {
        let g = cairo::LinearGradient::new(0.0, y, 0.0, y + h);
        let (top, bottom) = (self.p.tone(top), self.p.tone(bottom));
        g.add_color_stop_rgba(0.0, top.r, top.g, top.b, top.a);
        g.add_color_stop_rgba(1.0, bottom.r, bottom.g, bottom.b, bottom.a);
        if self.p.cr.set_source(&g).is_ok() {
            self.p.cr.rectangle(x, y, w, h);
            let _ = self.p.cr.fill();
        }
    }

    fn hit(&self, x: f64, y: f64, w: f64, h: f64, action: Action) {
        self.hits.borrow_mut().push(Hit { x, y, w, h, action });
    }

    fn hit_all(&self, action: Action) {
        self.hit(0.0, 0.0, self.w, self.h, action);
    }

    /// Un aviso en medio: lo que se enseña cuando no hay nada.
    fn message(&self, icon: &str, text: &str, color: Rgba) {
        let size = if self.small() { 44.0 } else { 52.0 };
        let style = Type::semibold(12.0, color).within(self.w - 36.0).center().lines(3);
        let text_h = self.p.measure(text, style).1;
        let y = (self.h - size - 8.0 - text_h) / 2.0;
        self.p.icon(icon, (self.w - size) / 2.0, y, size);
        self.p.text(text, self.w / 2.0, y + size + 8.0, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{events::Event, files, media::Media, weather::Weather};
    use malus_de_common::widgets::City;

    fn moment(hour: i32) -> Moment {
        let zone = glib::TimeZone::utc();
        Moment {
            now: glib::DateTime::new(&zone, 2026, 12, 27, hour, 11, 38.0).unwrap(),
            region: Region::default(),
            clock_24h: hour % 2 == 0,
        }
    }

    #[test]
    fn a_dimmed_widget_keeps_little_of_its_background() {
        let opacity = |kind, wash| {
            let item = WidgetItem::new(kind, WidgetSize::Small);
            let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 164, 164).unwrap();
            let cr = cairo::Context::new(&surface).unwrap();
            let mut pen = Pen::for_test(&cr, true);
            pen.wash = wash;
            paint(&pen, &item, &full_data(), &moment(11), true);
            drop(pen);
            drop(cr);
            let row = surface.stride() as usize * 159;
            let alpha = surface.data().unwrap()[row + 82 * 4 + 3];
            f64::from(alpha) / 255.0
        };
        // Con dos fondos, uno encima de otro, tampoco se suman.
        for kind in [WidgetKind::Month, WidgetKind::Forecast, WidgetKind::Tips, WidgetKind::CityOne] {
            assert_eq!(opacity(kind, 1.0), 1.0, "{kind:?}");
            assert!((opacity(kind, 0.2) - 0.2).abs() < 0.01, "{kind:?}");
        }
    }

    /// Dibuja en una imagen y dice cuántos píxeles tienen algo.
    fn draw(item: &WidgetItem, data: &Data, at: &Moment, dark: bool, sample: bool) -> (usize, Vec<Hit>) {
        let (w, h) = item.size.pixels();
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).unwrap();
        let hits = {
            let cr = cairo::Context::new(&surface).unwrap();
            let pen = Pen::for_test(&cr, dark);
            let hits = paint(&pen, item, data, at, sample);
            assert!(cr.status().is_ok(), "{:?}", item.kind);
            hits
        };
        // Para mirarlos: `MALUS_WIDGETS_PNG=/ruta cargo test -p malus-de-widgets`.
        if let Some(dir) = std::env::var_os("MALUS_WIDGETS_PNG") {
            let name = format!("{}-{}-{dark}-{}.png", item.kind.id(), item.size.id(), data.files.len());
            #[allow(deprecated)]
            let image = gtk4::gdk::pixbuf_get_from_surface(&surface, 0, 0, w as i32, h as i32).unwrap();
            image.savev(PathBuf::from(dir).join(name), "png", &[]).unwrap();
        }
        let painted = surface.data().unwrap().chunks_exact(4).filter(|p| p[3] != 0).count();
        (painted, hits)
    }

    fn full_data() -> Data {
        let day = crate::data::events::local_day(moment(11).now.to_unix());
        let at = moment(11).now.to_unix();
        let event = |title: &str, day, start, holiday| Event {
            title: title.into(),
            day,
            start,
            end: start + 3600,
            all_day: start == 0,
            holiday,
        };
        let mut data = Data {
            battery: (0..9)
                .map(|i| crate::data::battery::Power {
                    name: format!("Dispositivo {i} con un nombre muy largo"),
                    device: [crate::data::battery::Device::Computer, crate::data::battery::Device::Mouse][i % 2],
                    level: (i * 12) as u8,
                    charging: i == 1,
                })
                .collect(),
            events: (0..14)
                .map(|i| {
                    let start = if i % 2 == 0 { 0 } else { at + i * 7200 };
                    event("Un evento con un nombre bastante largo", day + i / 3, start, i % 4 == 0)
                })
                .collect(),
            files: (0..12)
                .map(|i| files::RecentFile { path: format!("/x/Documento número {i}.pdf").into(), icon: String::new(), at })
                .collect(),
            notes: (0..12)
                .map(|i| files::Note {
                    path: format!("/x/{i}.txt").into(),
                    note_id: None,
                    title: "Lista de la compra para la semana".into(),
                    text: "pan leche y huevos ".repeat(9),
                    modified: at - i * 90_000,
                })
                .collect(),
            media: Some(Media {
                player: "p".into(),
                title: "Una canción con un título largo de verdad".into(),
                artist: "Artista".into(),
                playing: true,
                art: None,
            }),
            apps: (0..20)
                .map(|i| files::App { name: "Antigravity".into(), icon: String::new(), command: format!("app-{i}") })
                .collect(),
            ..Default::default()
        };
        data.usage = crate::usage::Day {
            enabled: true,
            minutes: 199,
            hours: std::array::from_fn(|i| (i as u32 * 13) % 61),
            apps: (0..6).map(|i| (format!("App {i}"), String::new(), 60 - i)).collect(),
        };
        data.system = crate::data::system::Load {
            cpu: 0.42,
            memory: 0.61,
            disk: 0.98,
            memory_bytes: (9 << 30, 16 << 30),
            disk_bytes: (490 << 30, 500 << 30),
        };
        data
    }

    #[test]
    fn every_widget_is_drawn_at_every_size_with_and_without_data() {
        let city = City { name: "Ciudad de prueba con nombre largo".into(), zone: "Asia/Tokyo".into(), lat: 1.0, lon: 2.0 };
        let empty = Data::default();
        let mut full = full_data();
        full.weather.insert(crate::data::city_key(&city), Weather::sample(moment(11).now.to_unix()));
        for kind in WidgetKind::ALL {
            for size in kind.sizes() {
                let mut item = WidgetItem::new(*kind, *size);
                let area = (size.pixels().0 * size.pixels().1) as usize;
                for dark in [false, true] {
                    for (data, sample) in [(&empty, true), (&empty, false), (&full, false)] {
                        if std::ptr::eq(data, &full) {
                            item.cities = vec![city.clone(); kind.cities()];
                        }
                        let (painted, hits) = draw(&item, data, &moment(if dark { 20 } else { 11 }), dark, sample);
                        let least = if is_glass(*kind) { 40 } else { area * 9 / 10 };
                        assert!(painted > least, "{kind:?} {size:?}: {painted}");
                        let (w, h) = size.pixels();
                        for hit in hits {
                            let inside = hit.x >= 0.0 && hit.y >= 0.0 && hit.x + hit.w <= w + 0.5 && hit.y + hit.h <= h + 0.5;
                            assert!(inside && hit.w > 0.0 && hit.h > 0.0, "{kind:?} {size:?}: {hit:?}");
                        }
                    }
                }
            }
        }
    }

    /// Un pronóstico con este cielo, en el segundo `motion` de su animación.
    fn sky_frame(sky: Sky, day: bool, size: WidgetSize, motion: f64, front: Option<&crate::draw::Front>) -> cairo::ImageSurface {
        washed_sky_frame(sky, day, size, motion, front, 1.0)
    }

    fn washed_sky_frame(
        sky: Sky,
        day: bool,
        size: WidgetSize,
        motion: f64,
        front: Option<&crate::draw::Front>,
        wash: f64,
    ) -> cairo::ImageSurface {
        let city = City { name: "Lugo".into(), zone: "Europe/Madrid".into(), lat: 1.0, lon: 2.0 };
        let at = moment(11);
        let mut data = Data::default();
        let weather = Weather { sky, day, wind: 16.0, ..Weather::sample(at.now.to_unix()) };
        data.weather.insert(crate::data::city_key(&city), weather);
        let mut item = WidgetItem::new(WidgetKind::Forecast, size);
        item.cities = vec![city];
        let (w, h) = size.pixels();
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 2 * w as i32, 2 * h as i32).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        cr.scale(2.0, 2.0);
        let mut pen = Pen::for_test(&cr, true);
        (pen.motion, pen.front, pen.density) = (motion, front, 2.0);
        (pen.wash, pen.gray) = (wash, 1.0 - wash);
        paint(&pen, &item, &data, &at, false);
        assert!(cr.status().is_ok(), "{sky:?}");
        drop(pen);
        drop(cr);
        surface
    }

    #[test]
    fn every_sky_moves_and_the_same_instant_looks_the_same() {
        const SKIES: [Sky; 8] =
            [Sky::Clear, Sky::Partly, Sky::Cloudy, Sky::Fog, Sky::Drizzle, Sky::Rain, Sky::Snow, Sky::Storm];
        // Para mirarlos: `MALUS_WIDGETS_PNG=/ruta`.
        let folder = std::env::var_os("MALUS_WIDGETS_PNG").map(PathBuf::from);
        for sky in SKIES {
            for day in [true, false] {
                let pixels = |motion| sky_frame(sky, day, WidgetSize::Medium, motion, None).data().unwrap().to_vec();
                assert!(pixels(3.0) == pixels(3.0), "{sky:?}");
                assert!(pixels(3.0) != pixels(3.2), "{sky:?}");
                // Con los textos guardados se ve lo mismo.
                let front = crate::draw::Front::default();
                let kept = |motion| sky_frame(sky, day, WidgetSize::Medium, motion, Some(&front)).data().unwrap().to_vec();
                kept(1.0);
                // Solo cambian unos pocos píxeles, donde se tocan dos letras.
                let far = kept(3.0).iter().zip(pixels(3.0)).filter(|(a, b)| a.abs_diff(*b) > 3).count();
                assert!(far < 500, "{sky:?}: {far}");
                let Some(folder) = &folder else { continue };
                let started = std::time::Instant::now();
                for i in 0..20 {
                    let image = sky_frame(sky, day, WidgetSize::Medium, 2.0 + f64::from(i) / 30.0, Some(&front));
                    if i == 4 {
                        #[allow(deprecated)]
                        let image = gtk4::gdk::pixbuf_get_from_surface(&image, 0, 0, image.width(), image.height()).unwrap();
                        image.savev(folder.join(format!("cielo-{sky:?}-{day}.png")), "png", &[]).unwrap();
                    }
                }
                println!("{sky:?} {day}: {:.2} ms", started.elapsed().as_secs_f64() * 50.0);
            }
        }
    }

    #[test]
    fn a_dimmed_sky_is_gray_and_still_moves() {
        let pixels = |motion| {
            let front = crate::draw::Front::default();
            washed_sky_frame(Sky::Rain, true, WidgetSize::Large, motion, Some(&front), 0.0).data().unwrap().to_vec()
        };
        let frame = pixels(3.0);
        assert!(frame != pixels(3.2));
        let tint = |p: &[u8]| p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap();
        assert!(frame.chunks_exact(4).all(|p| tint(p) <= 4));
    }

    #[test]
    fn a_new_weather_widget_shows_the_place_of_the_time_zone() {
        let item = WidgetItem::new(WidgetKind::Forecast, WidgetSize::Small);
        let (_, hits) = draw(&item, &Data::default(), &moment(11), false, false);
        // Solo pide ciudad si el equipo no tiene zona horaria.
        let asks = hits.iter().any(|h| h.action == Action::ChooseCity);
        assert_eq!(asks, crate::cities::here().is_none());
        assert!(draw(&item, &Data::default(), &moment(11), false, true).1.iter().all(|h| h.action != Action::ChooseCity));
    }

    #[test]
    fn hours_are_written_as_the_clock_says() {
        let half = moment(11);
        assert_eq!((half.hour(0), half.hour(13)), (format!("12 {}", t("widgets.format.am_short")), format!("1 {}", t("widgets.format.pm_short"))));
        assert_eq!(half.time(&moment(12).now), format!("12:11 {}", t("widgets.format.pm")));
        assert_eq!(moment(12).time(&moment(20).now), "20:11");
    }
}
