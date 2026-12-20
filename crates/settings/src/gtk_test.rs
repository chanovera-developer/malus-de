//! Hilo único para las pruebas que usan GTK.
//!
//! gtk-rs solo deja inicializar GTK desde un hilo, y el arnés de pruebas ejecuta cada prueba en
//! un hilo propio: la segunda prueba con GTK fallaba con «Attempted to initialize GTK from two
//! different threads». [`run`] ejecuta el cuerpo de la prueba en un hilo dedicado, el mismo para
//! todas, que inicializa GTK y libadwaita una sola vez.

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send>;
type JobResult = std::thread::Result<()>;

/// `None` si GTK no pudo inicializarse (sin pantalla): las pruebas se saltan, como antes.
fn worker() -> &'static Option<Mutex<Sender<(Job, Sender<JobResult>)>>> {
    static WORKER: OnceLock<Option<Mutex<Sender<(Job, Sender<JobResult>)>>>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (job_tx, job_rx) = mpsc::channel::<(Job, Sender<JobResult>)>();
        let (ready_tx, ready_rx) = mpsc::channel::<bool>();
        std::thread::Builder::new()
            .name("gtk-test".into())
            .spawn(move || {
                let ok = gtk4::init().is_ok();
                if ok {
                    let _ = libadwaita::init();
                }
                let _ = ready_tx.send(ok);
                if !ok {
                    return;
                }
                for (job, reply) in job_rx {
                    let _ = reply.send(panic::catch_unwind(AssertUnwindSafe(job)));
                }
            })
            .ok()?;
        ready_rx.recv().unwrap_or(false).then(|| Mutex::new(job_tx))
    })
}

/// Ejecuta `f` en el hilo de GTK y espera a que termine. Si `f` entra en pánico (una aserción
/// que falla), el pánico se relanza en el hilo de la prueba. Sin GTK disponible no hace nada.
pub(crate) fn run(f: impl FnOnce() + Send + 'static) {
    let Some(worker) = worker() else { return };
    let (reply_tx, reply_rx) = mpsc::channel();
    worker
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .send((Box::new(f), reply_tx))
        .expect("hilo de GTK de las pruebas");
    if let Err(payload) = reply_rx.recv().expect("respuesta del hilo de GTK") {
        panic::resume_unwind(payload);
    }
}
