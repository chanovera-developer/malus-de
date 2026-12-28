//! El widget GTK que enseña uno, a cualquier escala. Mientras haya alguno a la vista, un solo reloj
//! los mantiene al día: los de hora cada segundo y el resto cuando cambian sus datos o el minuto.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use malus_de_common::widgets::WidgetItem;
use malus_de_ui::{glass, tokens};

use crate::data::{self, Job};
use crate::draw::Pen;
use crate::paint::{self, Action, Hit, Moment};

struct Inner {
    area: gtk4::DrawingArea,
    item: RefCell<WidgetItem>,
    sample: bool,
    scale: Cell<f64>,
    wash: Cell<f64>,
    hits: RefCell<Vec<Hit>>,
}

#[derive(Clone)]
pub struct WidgetView(Rc<Inner>);

thread_local! {
    static VIEWS: RefCell<Vec<Weak<Inner>>> = RefCell::default();
    static CLOCK: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    static MOMENT: RefCell<Option<(Instant, Moment)>> = const { RefCell::new(None) };
}

impl WidgetView {
    /// `sample` = el de la galería: datos de muestra y nada de internet.
    pub fn new(item: WidgetItem, sample: bool, scale: f64) -> Self {
        let area = gtk4::DrawingArea::new();
        area.set_overflow(gtk4::Overflow::Hidden);
        let inner = Rc::new(Inner {
            area: area.clone(),
            item: RefCell::new(item),
            sample,
            scale: Cell::new(scale),
            wash: Cell::new(1.0),
            hits: RefCell::default(),
        });
        let view = Self(inner);
        view.resize();
        let weak = Rc::downgrade(&view.0);
        area.set_draw_func(move |area, cr, _, _| {
            if let Some(inner) = weak.upgrade() {
                let hits = draw_washed(area, cr, &inner.item.borrow(), inner.sample, inner.scale.get(), inner.wash.get());
                *inner.hits.borrow_mut() = hits;
            }
        });
        VIEWS.with(|v| v.borrow_mut().push(Rc::downgrade(&view.0)));
        area.connect_map(|_| start());
        view
    }

    pub fn widget(&self) -> &gtk4::DrawingArea {
        &self.0.area
    }

    pub fn item(&self) -> WidgetItem {
        self.0.item.borrow().clone()
    }

    pub fn set_item(&self, item: WidgetItem) {
        if *self.0.item.borrow() == item {
            return;
        }
        *self.0.item.borrow_mut() = item;
        self.resize();
        self.0.area.queue_draw();
        if self.0.area.is_mapped() {
            start();
        }
    }

    pub fn set_scale(&self, scale: f64) {
        if (self.0.scale.replace(scale) - scale).abs() > 1e-4 {
            self.resize();
            self.0.area.queue_draw();
        }
    }

    /// Cuánto se ve su fondo de color (`1` = todo). Con poco queda el cristal, y el contenido va en claro.
    pub fn set_wash(&self, wash: f64) {
        if (self.0.wash.replace(wash) - wash).abs() > 1e-4 {
            self.0.area.queue_draw();
        }
    }

    fn resize(&self) {
        let (w, h) = self.0.item.borrow().size.pixels();
        let k = self.0.scale.get();
        self.0.area.set_size_request((w * k).ceil() as i32, (h * k).ceil() as i32);
    }

    /// Lo que hace un clic en (`x`, `y`), en píxeles de la vista. Lo último dibujado va encima.
    pub fn action_at(&self, x: f64, y: f64) -> Option<Action> {
        let k = self.0.scale.get();
        let hits = self.0.hits.borrow();
        hits.iter().rev().find(|h| h.contains(x / k, y / k)).map(|h| h.action.clone())
    }
}

/// Dibuja un widget en `cr` a escala `scale`, con los datos que haya ahora.
pub fn draw(host: &impl IsA<gtk4::Widget>, cr: &gtk4::cairo::Context, item: &WidgetItem, sample: bool, scale: f64) -> Vec<Hit> {
    draw_washed(host, cr, item, sample, scale, 1.0)
}

fn draw_washed(host: &impl IsA<gtk4::Widget>, cr: &gtk4::cairo::Context, item: &WidgetItem, sample: bool, scale: f64, wash: f64) -> Vec<Hit> {
    let light = !glass::widget_is_dark(host);
    let dark = wash < 0.6 || !light;
    let density = scale * f64::from(host.scale_factor());
    let _ = cr.save();
    cr.scale(scale, scale);
    let mut pen = Pen::new(cr, host, dark, tokens::accent(), density);
    (pen.wash, pen.light) = (wash, light);
    let hits = with_moment(|at| data::with(|d| paint::paint(&pen, item, d, at, sample))).unwrap_or_default();
    let _ = cr.restore();
    hits
}

/// La hora de ahora; las preferencias se releen cada pocos segundos, no en cada fotograma.
fn with_moment<R>(f: impl FnOnce(&Moment) -> R) -> Option<R> {
    MOMENT.with(|m| {
        let mut m = m.borrow_mut();
        let fresh = m.as_ref().is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(4));
        if !fresh {
            *m = Moment::now().map(|now| (Instant::now(), now));
        }
        let (_, moment) = m.as_mut()?;
        moment.now = glib::DateTime::now_local().ok()?;
        Some(f(moment))
    })
}

fn mapped() -> Vec<Rc<Inner>> {
    VIEWS.with(|v| {
        let mut v = v.borrow_mut();
        v.retain(|w| w.strong_count() > 0);
        v.iter().filter_map(Weak::upgrade).filter(|i| i.area.is_mapped()).collect()
    })
}

/// Pide los datos que falten y pone en marcha el reloj, si no lo estaba.
fn start() {
    refresh();
    CLOCK.with(|clock| {
        if clock.borrow().is_some() {
            return;
        }
        let last_minute = Cell::new(minute());
        // Un poco más de una vez por segundo se vería a saltos: se ajusta al cambio de segundo.
        *clock.borrow_mut() = Some(glib::timeout_add_local(Duration::from_millis(250), {
            let last_second = Cell::new(0_i64);
            move || {
                let now = glib::real_time() / 1_000_000;
                if last_second.replace(now) == now {
                    return glib::ControlFlow::Continue;
                }
                let views = mapped();
                if views.is_empty() {
                    CLOCK.with(|c| c.borrow_mut().take());
                    return glib::ControlFlow::Break;
                }
                let new_minute = last_minute.replace(minute()) != minute();
                for view in &views {
                    if new_minute || paint::ticks_every(view.item.borrow().kind) == 1 {
                        view.area.queue_draw();
                    }
                }
                refresh();
                glib::ControlFlow::Continue
            }
        }));
    });
}

fn minute() -> i64 {
    glib::real_time() / 60_000_000
}

/// Lee lo que toque de lo que está a la vista.
fn refresh() {
    let mut wanted = Vec::new();
    for view in mapped() {
        for job in data::jobs(&view.item.borrow(), view.sample) {
            if !wanted.contains(&job) {
                wanted.push(job);
            }
        }
    }
    data::refresh(wanted, redraw);
}

fn redraw(job: &Job) {
    for view in mapped() {
        if data::jobs(&view.item.borrow(), view.sample).iter().any(|(j, _)| j == job) {
            view.area.queue_draw();
            if data::with(|d| paint::arrival(d, job)).is_some_and(|k| k < 1.0) {
                let key = job.clone();
                view.area.add_tick_callback(move |area, _| {
                    area.queue_draw();
                    let done = data::with(|d| paint::arrival(d, &key)).is_none_or(|k| k >= 1.0);
                    if done { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
                });
            }
        }
    }
}

/// Vuelve a pintar todos los que se ven: ha cambiado el tema, el acento o el consejo del día.
pub fn redraw_all() {
    mapped().iter().for_each(|v| v.area.queue_draw());
}

/// Lo que se puede hacer sin salir de aquí: pasar al consejo siguiente y mandar al reproductor.
/// Devuelve lo que ha de resolver quien lo enseña.
pub fn handle(action: Action) -> Option<Action> {
    match action {
        Action::NextTip => {
            data::update(|d| d.tip = d.tip.wrapping_add(1));
            redraw_all();
            None
        }
        Action::Media { player, method } => {
            // Se ve al momento; la lectura siguiente lo confirma.
            data::update(|d| {
                if let Some(m) = d.media.as_mut().filter(|_| method == "PlayPause") {
                    m.playing = !m.playing;
                }
            });
            redraw_all();
            glib::spawn_future_local(async move {
                let _ = gio::spawn_blocking(move || data::media::send(&player, method)).await;
                glib::timeout_future(Duration::from_millis(350)).await;
                data::expire(&Job::Media);
                refresh();
            });
            None
        }
        other => Some(other),
    }
}
