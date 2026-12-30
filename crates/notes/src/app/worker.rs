//! Escribe en disco en otro hilo, en orden.

use notes_core::store::Op;
use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::JoinHandle;

pub struct Writer {
    tx: RefCell<Option<mpsc::Sender<Vec<Op>>>>,
    thread: RefCell<Option<JoinHandle<()>>>,
}

impl Writer {
    /// `failed` recibe el error de lo que no se haya podido escribir.
    pub fn new(failed: async_channel::Sender<String>) -> Self {
        let (tx, rx) = mpsc::channel::<Vec<Op>>();
        let thread = std::thread::spawn(move || {
            for op in rx.into_iter().flatten() {
                if let Err(e) = op.run() {
                    tracing::error!("No se pudo guardar: {e}");
                    let _ = failed.try_send(e.to_string());
                }
            }
        });
        Self { tx: RefCell::new(Some(tx)), thread: RefCell::new(Some(thread)) }
    }

    pub fn send(&self, ops: Vec<Op>) {
        if let Some(tx) = self.tx.borrow().as_ref().filter(|_| !ops.is_empty()) {
            let _ = tx.send(ops);
        }
    }

    /// Espera a que esté todo escrito (al salir).
    pub fn finish(&self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
