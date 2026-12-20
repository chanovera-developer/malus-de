//! Hilo del llavero: tiene el [`Vault`] y hace las llamadas a Secret Service, que pueden
//! esperar a que el usuario conteste el diálogo de desbloqueo. La interfaz manda órdenes y
//! recibe una copia de los elementos tras cada una.

use passwords_core::model::Item;
use passwords_core::secret_service::SecretServiceBackend;
use passwords_core::vault::{Backend, MemoryBackend, StoreError, Vault};
use passwords_core::now_unix;
use std::sync::mpsc;

pub enum Command {
    Load,
    Add(Item),
    Update(Item),
    Trash(String),
    Restore(String),
    DeleteNow(String),
    SetHiddenWarnings(String, bool),
    /// Apunta una contraseña del generador en «Contraseñas generadas» (contraseña y sitios).
    RecordGenerated(String, Vec<String>),
    /// Olvida los elementos (la app se bloqueó).
    Forget,
}

pub enum Reply {
    /// Elementos tras la orden y, si la orden creó o tocó uno, su `id` para seleccionarlo.
    Items { items: Vec<Item>, focus: Option<String> },
    Error(StoreError),
}

/// `MALUS_PASSWORDS_MEMORY=1` usa un llavero en memoria con elementos de ejemplo (pruebas y
/// capturas). Nunca toca el llavero real.
pub fn memory_mode() -> bool {
    std::env::var_os("MALUS_PASSWORDS_MEMORY").is_some()
}

fn open_backend() -> Result<Box<dyn Backend>, StoreError> {
    if memory_mode() {
        let backend = MemoryBackend::default();
        for item in sample_items() {
            backend.save(&item)?;
        }
        return Ok(Box::new(backend));
    }
    Ok(Box::new(SecretServiceBackend::connect()?))
}

fn sample_items() -> Vec<Item> {
    use passwords_core::model::ItemKind;
    let now = now_unix();
    let make = |title: &str, user: &str, url: &str, password: &str, totp: Option<&str>, age_days: i64| Item {
        id: passwords_core::vault::new_id(),
        kind: ItemKind::Password,
        title: title.into(),
        username: user.into(),
        urls: vec![url.into()],
        password: password.into(),
        totp: totp.map(str::to_string),
        created: now - age_days * 86_400,
        modified: now - age_days * 43_200,
        ..Default::default()
    };
    let mut deleted = make("Foro viejo", "ana", "foro.example.org", "gatito", None, 40);
    deleted.deleted_at = Some(now - 3 * 86_400);
    vec![
        make("GitHub", "ana@example.com", "https://github.com", "hocpug-9tazzy-Wefzib", Some("otpauth://totp/GitHub:ana?secret=JBSWY3DPEHPK3PXP&issuer=GitHub"), 120),
        make("Banco", "ana.perez", "https://banco.example.com", "123456", None, 300),
        make("Correo", "ana@example.com", "mail.example.com", "Primavera-2024", None, 90),
        make("Tienda", "ana@example.com", "tienda.example.com", "Primavera-2024", None, 30),
        make("Fedora", "anap", "accounts.fedoraproject.org", "vuxkeb-Jyzme7-ruqgaw", None, 10),
        deleted,
    ]
}

pub fn spawn() -> (mpsc::Sender<Command>, async_channel::Receiver<Reply>) {
    let (tx, rx) = mpsc::channel::<Command>();
    let (reply_tx, reply_rx) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("passwords-keyring".into())
        .spawn(move || {
            let mut vault: Option<Vault> = None;
            for command in rx {
                if let Command::Forget = command {
                    if let Some(v) = vault.as_mut() {
                        v.forget();
                    }
                    continue;
                }
                if vault.is_none() {
                    match open_backend() {
                        Ok(backend) => vault = Some(Vault::new(backend)),
                        Err(e) => {
                            let _ = reply_tx.send_blocking(Reply::Error(e));
                            continue;
                        }
                    }
                }
                let v = vault.as_mut().expect("vault abierto");
                let now = now_unix();
                let result = match command {
                    Command::Load => v.load(now).map(|_| None),
                    Command::Add(item) => v.add(item, now).map(Some),
                    Command::Update(item) => {
                        let id = item.id.clone();
                        v.update(item, now).map(|_| Some(id))
                    }
                    Command::Trash(id) => v.trash(&id, now).map(|_| None),
                    Command::Restore(id) => v.restore(&id).map(|_| Some(id)),
                    Command::DeleteNow(id) => v.delete_now(&id).map(|_| None),
                    Command::SetHiddenWarnings(id, hidden) => v.set_hidden_warnings(&id, hidden).map(|_| Some(id)),
                    // Sin `focus`: no se selecciona nada en la lista.
                    Command::RecordGenerated(password, urls) => v.record_generated(&password, urls, now).map(|_| None),
                    Command::Forget => unreachable!(),
                };
                let reply = match result {
                    Ok(focus) => Reply::Items { items: v.library().items().to_vec(), focus },
                    Err(e) => {
                        // Un llavero que desapareció (se reinició el servicio): volver a abrirlo
                        // en la próxima orden.
                        if matches!(e, StoreError::Unavailable(_)) {
                            vault = None;
                        }
                        Reply::Error(e)
                    }
                };
                if reply_tx.send_blocking(reply).is_err() {
                    break;
                }
            }
        })
        .expect("hilo del llavero");
    (tx, reply_rx)
}
