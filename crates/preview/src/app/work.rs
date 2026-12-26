//! Hilos de trabajo: dibujar páginas, leer su texto y reconocerlo en las imágenes.
//!
//! Cada [`Pool`] es un hilo con una cola que la interfaz **sustituye entera** cada vez: lo que ya
//! no se ve deja de pedirse, y lo que se ve ahora va delante.

use preview_core::document::{Page, Renderer, Source, Values};
use preview_core::geom::Rect;
use preview_core::model::render::{Prepared, Quality};
use preview_core::model::trace::Tracer;
use preview_core::poppler::{Field, Link};
use preview_core::raster::Raster;
use preview_core::settings::Engine;
use preview_core::text::PageText;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

/// Pasadas del trazador de rayos antes de darlo por terminado.
const RAY_PASSES: usize = 96;

#[derive(Clone)]
pub enum What {
    /// Trozo de página a `scale` píxeles por unidad.
    Page { scale: f64, area: Rect, annots: bool },
    Model { w: usize, h: usize, quality: Quality },
    /// Texto, enlaces y campos; en una imagen, reconociendo su texto.
    Info,
}

#[derive(Clone)]
pub struct Job {
    pub page: Arc<Page>,
    pub values: Arc<Values>,
    pub what: What,
    /// Perfil de pantalla que se simula.
    pub proof: Option<Arc<Vec<u8>>>,
}

pub type Key = (usize, usize, [u64; 6]);

impl Job {
    /// Igual para dos encargos que darían lo mismo.
    pub fn key(&self) -> Key {
        let v = if matches!(self.page.source, Source::Pdf(..)) { Arc::as_ptr(&self.values) as usize } else { 0 };
        let proof = self.proof.as_ref().map_or(0, |p| Arc::as_ptr(p) as u64);
        let k = match &self.what {
            What::Page { scale, area, annots } => {
                [scale.to_bits(), area.x.to_bits(), area.y.to_bits(), area.w.to_bits(), area.h.to_bits(), proof << 1 | u64::from(*annots)]
            }
            What::Model { w, h, quality } => [*w as u64, *h as u64, u64::from(*quality == Quality::Full), 1, 0, proof],
            What::Info => [2; 6],
        };
        (Arc::as_ptr(&self.page) as usize, v, k)
    }
}

#[derive(Debug, Default)]
pub struct Info {
    pub text: PageText,
    pub links: Vec<Link>,
    pub fields: Vec<Field>,
}

pub enum Output {
    Image(Raster),
    Info(Arc<Info>),
}

pub struct Done {
    pub job: Job,
    pub output: Output,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    running: Option<Key>,
    closed: bool,
}

pub struct Pool {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

impl Pool {
    pub fn new(name: &str, on_done: impl Fn(Done) + 'static) -> Self {
        let shared: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
        let (tx, rx) = async_channel::unbounded();
        let s = shared.clone();
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || run(&s, &tx));
        if let Err(e) = spawned {
            tracing::error!("No se pudo crear el hilo de dibujo: {e}");
        }
        glib::spawn_future_local(async move {
            while let Ok(d) = rx.recv().await {
                on_done(d);
            }
        });
        Self { shared }
    }

    /// Lo que hace falta ahora, por orden. Olvida lo pedido antes que no esté aquí.
    pub fn want(&self, jobs: Vec<Job>) {
        let Ok(mut q) = self.shared.0.lock() else { return };
        let running = q.running;
        q.jobs = jobs.into_iter().filter(|j| Some(j.key()) != running).collect();
        self.shared.1.notify_one();
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        if let Ok(mut q) = self.shared.0.lock() {
            q.closed = true;
            q.jobs.clear();
        }
        self.shared.1.notify_one();
    }
}

fn run(shared: &(Mutex<Queue>, Condvar), tx: &async_channel::Sender<Done>) {
    let mut renderer = Renderer::new();
    let mut values: Arc<Values> = Arc::default();
    let mut scene: Option<Prepared> = None;
    loop {
        let job = {
            let Ok(mut q) = shared.0.lock() else { return };
            q.running = None;
            loop {
                if q.closed {
                    return;
                }
                if let Some(j) = q.jobs.pop_front() {
                    q.running = Some(j.key());
                    break j;
                }
                q = match shared.1.wait(q) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
        };
        if !Arc::ptr_eq(&values, &job.values) {
            values = job.values.clone();
            renderer.set_values((*values).clone());
        }
        // Un archivo raro no debe llevarse el hilo por delante.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&mut renderer, &mut scene, &job, shared, tx)));
        match r {
            Ok(Some(output)) => {
                if tx.send_blocking(Done { job, output }).is_err() {
                    return;
                }
            }
            Ok(None) => {}
            Err(_) => {
                tracing::error!("Fallo al dibujar una página");
                renderer = Renderer::new();
                renderer.set_values((*values).clone());
            }
        }
    }
}

fn work(r: &mut Renderer, scene: &mut Option<Prepared>, job: &Job, shared: &(Mutex<Queue>, Condvar), tx: &async_channel::Sender<Done>) -> Option<Output> {
    let proof = |mut img: Raster| {
        if let Some(p) = &job.proof {
            preview_core::icc::soft_proof(Arc::<Vec<u8>>::make_mut(&mut img.px), p);
        }
        img
    };
    match (&job.what, &job.page.source) {
        (What::Info, Source::Image(img)) => {
            Some(Output::Info(Arc::new(Info { text: preview_core::ocr::recognize(img).unwrap_or_default(), ..Info::default() })))
        }
        (What::Info, _) => Some(Output::Info(Arc::new(Info { text: r.text(&job.page), links: r.links(&job.page), fields: r.fields(&job.page) }))),
        (What::Page { scale, area, annots }, _) => {
            r.render(&job.page, *scale, *area, *annots).inspect_err(|e| tracing::warn!("Página sin dibujar: {e}")).ok().map(|i| Output::Image(proof(i)))
        }
        (What::Model { w, h, quality }, Source::Model(s, view)) => {
            if scene.as_ref().is_none_or(|p| !Arc::ptr_eq(&p.scene, s)) {
                *scene = Some(Prepared::new(s.clone()));
            }
            let first = scene.as_ref()?.draw(view, *w, *h, *quality);
            if view.engine != Engine::RayTracer || *quality == Quality::Draft {
                return Some(Output::Image(proof(first)));
            }
            // Con rayos: primero la imagen rápida y luego cada vez más limpia, hasta que se pida otra.
            let send = |i: Raster| tx.send_blocking(Done { job: job.clone(), output: Output::Image(proof(i)) }).is_ok();
            send(first);
            let mut t = Tracer::new((**s).clone(), *view, *w, *h);
            for n in 1..=RAY_PASSES {
                t.step();
                let busy = shared.0.lock().map_or(true, |q| q.closed || !q.jobs.is_empty());
                if busy {
                    return None;
                }
                if (n >= 4 && n.is_power_of_two()) || n % 24 == 0 {
                    send(t.image());
                }
            }
            None
        }
        _ => None,
    }
}

/// Hace algo lento en otro hilo y sigue con el resultado en el de la interfaz.
pub fn background<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + 'static) {
    glib::spawn_future_local(async move {
        match gio::spawn_blocking(f).await {
            Ok(v) => then(v),
            Err(_) => tracing::error!("Una tarea en segundo plano falló"),
        }
    });
}
