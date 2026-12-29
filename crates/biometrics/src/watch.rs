//! Escuchar el lector hasta que llegue la huella buena.

use crate::reader::{fingers, Hint, Reader, Trouble, Verdict};
use crate::Purpose;
use std::time::Duration;

/// Huellas equivocadas seguidas antes de pedir la contraseña, como en macOS.
const TRIES: u32 = 5;
/// Lo que se espera si el lector está ocupado, desconectado o la sesión está en segundo plano.
const LATER: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// El lector escucha: se puede ofrecer la huella.
    Ready,
    /// Por ahora no se puede usar, pero se sigue intentando.
    Away,
    Retry(Hint),
    NoMatch,
    /// Es la huella. Se deja de escuchar.
    Match,
    /// Demasiadas huellas equivocadas: solo vale la contraseña. Se deja de escuchar.
    TooMany,
}

/// Mientras existe, se escucha el lector. Al soltarlo queda libre.
pub struct Watch(glib::JoinHandle<()>);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Escucha el lector y cuenta lo que pasa. Si ese uso está desactivado, no hay lector o no hay
/// huellas registradas, no se avisa de nada. Se llama desde el hilo de la interfaz.
pub fn watch(purpose: Purpose, on_event: impl Fn(Event) + 'static) -> Watch {
    Watch(glib::spawn_future_local(async move {
        if !purpose.allowed() || !matches!(fingers("").await, Ok(fingers) if !fingers.is_empty()) {
            return;
        }
        let mut wrong = 0;
        loop {
            let trouble = match Reader::claim().await {
                Ok(reader) => match listen(&reader, &mut wrong, &on_event).await {
                    Ok(event) => return on_event(event),
                    Err(trouble) => trouble,
                },
                Err(trouble) => trouble,
            };
            tracing::debug!("el lector de huellas no escucha: {trouble:?}");
            on_event(Event::Away);
            glib::timeout_future(LATER).await;
        }
    }))
}

/// Escucha con el lector reservado hasta que haya un resultado definitivo. Si el lector deja de
/// funcionar (al suspender o al desconectarlo) hay que volver a reservarlo.
async fn listen(reader: &Reader, wrong: &mut u32, on_event: &impl Fn(Event)) -> Result<Event, Trouble> {
    loop {
        match reader.verify(|| on_event(Event::Ready), |hint| on_event(Event::Retry(hint))).await? {
            Verdict::Match => return Ok(Event::Match),
            Verdict::NoMatch => {
                *wrong += 1;
                if *wrong >= TRIES {
                    return Ok(Event::TooMany);
                }
                on_event(Event::NoMatch);
            }
            Verdict::Retry(_) | Verdict::Broken => return Err(Trouble::NoReader),
        }
    }
}
