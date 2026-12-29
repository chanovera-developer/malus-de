//! La huella en la pantalla de bloqueo.
//!
//! Se escucha una sola vez por bloqueo, no por ventana: las ventanas se rehacen al conectar un
//! monitor, y con ellas se perdería la cuenta de huellas equivocadas.

use malus_de_biometrics::{watch, Event, Purpose, Watch};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Show = Rc<dyn Fn(Event)>;

#[derive(Default)]
pub struct Touch {
    watch: RefCell<Option<Watch>>,
    inner: Rc<Inner>,
}

#[derive(Default)]
struct Inner {
    show: RefCell<Option<Show>>,
    last: Cell<Option<Event>>,
}

impl Inner {
    fn tell(&self, event: Event) {
        self.last.set(Some(event));
        let show = self.show.borrow().clone();
        if let Some(show) = show {
            show(event);
        }
    }
}

impl Touch {
    /// Empieza a escuchar. `switched`: se bloqueó para cambiar de usuario, que tiene su propio ajuste.
    pub fn listen(&self, switched: bool) {
        let inner = self.inner.clone();
        let purpose = if switched { Purpose::UserSwitch } else { Purpose::Unlock };
        *self.watch.borrow_mut() = Some(watch(purpose, move |event| inner.tell(event)));
    }

    /// La ventana que enseña lo que pasa. Recibe enseguida lo último, si ya se escuchaba.
    pub fn show_in(&self, show: Show) {
        *self.inner.show.borrow_mut() = Some(show.clone());
        // Una huella buena mientras se rehacía la ventana también abre la sesión.
        if let Some(event) = self.inner.last.get() {
            show(event);
        }
    }

    pub fn forget_window(&self) {
        *self.inner.show.borrow_mut() = None;
    }
}
