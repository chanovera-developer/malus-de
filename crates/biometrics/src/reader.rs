//! `fprintd`: qué lector hay, qué dedos tiene registrados y las dos cosas que sabe hacer con uno,
//! registrarlo y comprobarlo.
//!
//! Cada [`Reader`] usa su propia conexión: al cerrarla, `fprintd` suelta el lector y deja lo que
//! estuviera haciendo, también si el proceso muere.

use glib::variant::{ToVariant, Variant};

const BUS: &str = "net.reactivated.Fprint";
const MANAGER: &str = "/net/reactivated/Fprint/Manager";
const DEVICE: &str = "net.reactivated.Fprint.Device";
/// Una petición de contraseña de por medio puede tardar lo que tarde la persona.
const NO_LIMIT: i32 = i32::MAX;
const USUAL: i32 = 10_000;

/// Los dedos que admite `fprintd`, en el orden en que se ofrecen.
pub const FINGERS: [&str; 10] = [
    "right-index-finger",
    "left-index-finger",
    "right-thumb",
    "left-thumb",
    "right-middle-finger",
    "left-middle-finger",
    "right-ring-finger",
    "left-ring-finger",
    "right-little-finger",
    "left-little-finger",
];

/// Por qué no se puede usar el lector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// `fprintd` no está instalado o no arranca.
    NoService,
    /// No hay ningún lector conectado.
    NoReader,
    /// Otra app lo está usando.
    Busy,
    /// No se dio permiso, o se cerró la petición de contraseña.
    Denied,
    /// No hay ninguna huella registrada.
    NoPrints,
    Other(String),
}

impl Trouble {
    fn from(err: &glib::Error) -> Self {
        let remote = gio::DBusError::remote_error(err).map(|name| name.to_string()).unwrap_or_default();
        match remote.rsplit('.').next().unwrap_or_default() {
            "NoSuchDevice" => Self::NoReader,
            "AlreadyInUse" => Self::Busy,
            "NoEnrolledPrints" => Self::NoPrints,
            "PermissionDenied" | "AccessDenied" => Self::Denied,
            "ServiceUnknown" | "NameHasNoOwner" | "SpawnFailed" | "Failed" => Self::NoService,
            _ if remote.starts_with("org.freedesktop.DBus.Error.Spawn") => Self::NoService,
            _ => Self::Other(err.message().to_string()),
        }
    }
}

/// Qué hay que hacer distinto para que el lector lea bien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Again,
    Longer,
    Slower,
    Center,
    Lift,
}

impl Hint {
    fn of(result: &str) -> Option<Self> {
        Some(match result.split_once('-')?.1 {
            "retry-scan" => Self::Again,
            "swipe-too-short" => Self::Longer,
            "too-fast" => Self::Slower,
            "finger-not-centered" => Self::Center,
            "remove-and-retry" => Self::Lift,
            _ => return None,
        })
    }
}

/// Lo que va pasando mientras se registra un dedo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// El lector tiene otra captura buena.
    Captured,
    Retry(Hint),
    Completed,
    /// Ese dedo ya está registrado.
    Duplicate,
    /// En el lector no caben más.
    Full,
    Unplugged,
    Failed,
}

impl Progress {
    fn of(result: &str) -> Self {
        match result {
            "enroll-stage-passed" => Self::Captured,
            "enroll-completed" => Self::Completed,
            "enroll-duplicate" => Self::Duplicate,
            "enroll-data-full" => Self::Full,
            "enroll-disconnected" => Self::Unplugged,
            other => Hint::of(other).map_or(Self::Failed, Self::Retry),
        }
    }
}

/// Lo que dice una comprobación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Match,
    NoMatch,
    Retry(Hint),
    /// El lector dejó de comprobar sin decidir nada.
    Broken,
}

impl Verdict {
    fn of(result: &str) -> Self {
        match result {
            "verify-match" => Self::Match,
            "verify-no-match" => Self::NoMatch,
            other => Hint::of(other).map_or(Self::Broken, Self::Retry),
        }
    }
}

fn address() -> Result<String, Trouble> {
    gio::functions::dbus_address_get_for_bus_sync(gio::BusType::System, gio::Cancellable::NONE)
        .map(|address| address.to_string())
        .map_err(|_| Trouble::NoService)
}

const FLAGS: gio::DBusConnectionFlags =
    gio::DBusConnectionFlags::AUTHENTICATION_CLIENT.union(gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION);

/// Una conexión propia que se cierra al soltarla.
struct Link(gio::DBusConnection);

impl Drop for Link {
    fn drop(&mut self) {
        self.0.close(gio::Cancellable::NONE, |_| {});
    }
}

impl Link {
    async fn open() -> Result<Self, Trouble> {
        gio::DBusConnection::for_address_future(&address()?, FLAGS, None)
            .await
            .map(Self)
            .map_err(|_| Trouble::NoService)
    }

    async fn call(&self, path: &str, interface: &str, method: &str, args: Option<&Variant>, timeout: i32) -> Result<Variant, Trouble> {
        self.0
            .call_future(Some(BUS), path, interface, method, args, None, gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION, timeout)
            .await
            .map_err(|err| Trouble::from(&err))
    }

    async fn device(&self) -> Result<String, Trouble> {
        let reply = self.call(MANAGER, "net.reactivated.Fprint.Manager", "GetDefaultDevice", None, USUAL).await?;
        reply.child_value(0).str().map(str::to_owned).ok_or(Trouble::NoReader)
    }
}

/// Los dedos registrados de `user` (vacío: quien usa la sesión). Falla si no hay lector.
pub async fn fingers(user: &str) -> Result<Vec<String>, Trouble> {
    let link = Link::open().await?;
    let device = link.device().await?;
    match link.call(&device, DEVICE, "ListEnrolledFingers", Some(&(user,).to_variant()), USUAL).await {
        Ok(reply) => {
            let mut fingers = reply.child_value(0).get::<Vec<String>>().unwrap_or_default();
            fingers.sort_by_key(|finger| FINGERS.iter().position(|known| known == finger));
            Ok(fingers)
        }
        Err(Trouble::NoPrints) => Ok(Vec::new()),
        Err(trouble) => Err(trouble),
    }
}

/// El lector, reservado para quien usa la sesión.
pub struct Reader {
    link: Link,
    path: String,
    /// Cuántas capturas pide para registrar un dedo.
    pub stages: u32,
    /// El dedo se pasa por encima en vez de apoyarlo.
    pub swipe: bool,
}

impl Reader {
    pub async fn claim() -> Result<Self, Trouble> {
        let link = Link::open().await?;
        let path = link.device().await?;
        link.call(&path, DEVICE, "Claim", Some(&("",).to_variant()), USUAL).await?;
        let mut reader = Self { link, path, stages: 5, swipe: false };
        if let Some(stages) = reader.property("num-enroll-stages").await.and_then(|value| value.get::<i32>()) {
            reader.stages = u32::try_from(stages).unwrap_or(0).max(1);
        }
        reader.swipe = reader.property("scan-type").await.is_some_and(|value| value.str() == Some("swipe"));
        Ok(reader)
    }

    async fn property(&self, name: &str) -> Option<Variant> {
        let args = (DEVICE, name).to_variant();
        let reply = self.link.call(&self.path, "org.freedesktop.DBus.Properties", "Get", Some(&args), USUAL).await.ok()?;
        reply.child_value(0).as_variant()
    }

    async fn call(&self, method: &str, args: Option<&Variant>, timeout: i32) -> Result<Variant, Trouble> {
        self.link.call(&self.path, DEVICE, method, args, timeout).await
    }

    /// Los avisos de `signal`, desde antes de empezar para no perder ninguno. Solo los de `fprintd`:
    /// el bus del sistema no deja que otro programa use su nombre.
    fn results(&self, signal: &str) -> Results {
        let (send, results) = async_channel::unbounded();
        #[allow(deprecated)]
        let id = self.link.0.signal_subscribe(
            Some(BUS),
            Some(DEVICE),
            Some(signal),
            Some(&self.path),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, args| {
                if let Some(result) = args.child_value(0).str() {
                    let _ = send.try_send(result.to_owned());
                }
            },
        );
        Results { link: self.link.0.clone(), id: Some(id), results }
    }

    /// Empieza a registrar `finger`. Puede pedir la contraseña antes de contestar.
    pub async fn enroll(&self, finger: &str) -> Result<Enrolling<'_>, Trouble> {
        let results = self.results("EnrollStatus");
        self.call("EnrollStart", Some(&(finger,).to_variant()), NO_LIMIT).await?;
        Ok(Enrolling { reader: self, results })
    }

    /// Borra un dedo. Puede pedir la contraseña.
    pub async fn delete(&self, finger: &str) -> Result<(), Trouble> {
        self.call("DeleteEnrolledFinger", Some(&(finger,).to_variant()), NO_LIMIT).await.map(|_| ())
    }

    /// Espera un dedo y dice si es uno de los registrados. `ready` se llama cuando ya escucha.
    pub(crate) async fn verify(&self, ready: impl Fn(), retry: impl Fn(Hint)) -> Result<Verdict, Trouble> {
        let results = self.results("VerifyStatus");
        self.call("VerifyStart", Some(&("any",).to_variant()), USUAL).await?;
        ready();
        loop {
            match results.next().await.map_or(Verdict::Broken, |result| Verdict::of(&result)) {
                Verdict::Retry(hint) => retry(hint),
                verdict => {
                    // Hay que parar aunque ya haya decidido, o no deja empezar otra vez.
                    let _ = self.call("VerifyStop", None, USUAL).await;
                    return Ok(verdict);
                }
            }
        }
    }
}

struct Results {
    link: gio::DBusConnection,
    id: Option<gio::SignalSubscriptionId>,
    results: async_channel::Receiver<String>,
}

impl Results {
    /// El siguiente aviso, o nada si se cerró la conexión con `fprintd`.
    async fn next(&self) -> Option<String> {
        self.results.recv().await.ok()
    }
}

impl Drop for Results {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            #[allow(deprecated)]
            self.link.signal_unsubscribe(id);
        }
    }
}

/// Un registro en marcha. Se abandona soltando el [`Reader`].
pub struct Enrolling<'a> {
    reader: &'a Reader,
    results: Results,
}

impl Enrolling<'_> {
    pub async fn next(&self) -> Progress {
        let progress = self.results.next().await.map_or(Progress::Unplugged, |result| Progress::of(&result));
        if !matches!(progress, Progress::Captured | Progress::Retry(_)) {
            let _ = self.reader.call("EnrollStop", None, USUAL).await;
        }
        progress
    }
}

/// Reserva el lector sin usarlo hasta soltar lo que devuelve. Bloquea. Si ya está reservado no
/// devuelve nada, pero tampoco hace falta: el efecto es el mismo.
pub fn hold() -> Option<Held> {
    let bus = gio::DBusConnection::for_address_sync(&address().ok()?, FLAGS, None, gio::Cancellable::NONE).ok()?;
    let held = Held(bus);
    let call = |path: &str, interface: &str, method: &str, args: Option<&Variant>| {
        held.0.call_sync(Some(BUS), path, interface, method, args, None, gio::DBusCallFlags::NONE, USUAL, gio::Cancellable::NONE).ok()
    };
    let device = call(MANAGER, "net.reactivated.Fprint.Manager", "GetDefaultDevice", None)?;
    call(device.child_value(0).str()?, DEVICE, "Claim", Some(&("",).to_variant()))?;
    Some(held)
}

/// El lector reservado sin usarlo.
pub struct Held(gio::DBusConnection);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.close_sync(gio::Cancellable::NONE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_what_fprintd_says() {
        assert_eq!(Progress::of("enroll-stage-passed"), Progress::Captured);
        assert_eq!(Progress::of("enroll-retry-scan"), Progress::Retry(Hint::Again));
        assert_eq!(Progress::of("enroll-swipe-too-short"), Progress::Retry(Hint::Longer));
        assert_eq!(Progress::of("enroll-unknown-error"), Progress::Failed);
        assert_eq!(Verdict::of("verify-match"), Verdict::Match);
        assert_eq!(Verdict::of("verify-no-match"), Verdict::NoMatch);
        assert_eq!(Verdict::of("verify-remove-and-retry"), Verdict::Retry(Hint::Lift));
        // Lo que no se entiende nunca es un acierto.
        for other in ["", "verify", "verify-match-x", "enroll-completed", "verify-disconnected"] {
            assert_eq!(Verdict::of(other), Verdict::Broken, "{other}");
        }
    }
}
