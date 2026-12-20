//! Backend sobre el llavero del usuario (`org.freedesktop.secrets`: gnome-keyring, KWallet o
//! KeePassXC). Cada elemento es un secreto con el esquema `org.malus_de.Passwords`; el valor
//! es el [`Item`] entero en JSON y los atributos repiten lo necesario para buscar.
//!
//! Las llamadas son síncronas (gio): la app las hace desde un hilo de trabajo. La sesión es
//! `plain`: el secreto viaja por el bus de sesión del propio usuario, como con `secret-tool`.

use crate::model::Item;
use crate::vault::{Backend, StoreError};
use gio::prelude::*;
use glib::variant::ObjectPath;
use glib::{Variant, VariantTy};
use std::collections::HashMap;
use std::time::Duration;

pub const SCHEMA: &str = "org.malus_de.Passwords";

const BUS: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const PROMPT: &str = "org.freedesktop.Secret.Prompt";
const DEFAULT_COLLECTION: &str = "/org/freedesktop/secrets/aliases/default";
const TIMEOUT_MS: i32 = 25_000;
/// Lo que se espera a que el usuario conteste el diálogo de desbloqueo del llavero.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

pub struct SecretServiceBackend {
    conn: gio::DBusConnection,
    session: String,
    collection: String,
}

fn err(e: glib::Error) -> StoreError {
    if e.matches(gio::DBusError::ServiceUnknown) || e.matches(gio::DBusError::NameHasNoOwner) {
        StoreError::Unavailable(e.message().to_string())
    } else if e.message().contains("IsLocked") || e.message().contains("is locked") {
        StoreError::Locked
    } else {
        StoreError::Other(e.message().to_string())
    }
}

fn path(p: &str) -> Variant {
    ObjectPath::try_from(p).expect("ruta D-Bus válida").to_variant()
}

impl SecretServiceBackend {
    /// Abre una sesión con el llavero y desbloquea la colección por omisión si hace falta.
    pub fn connect() -> Result<Self, StoreError> {
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(err)?;
        let reply = call(
            &conn,
            SERVICE_PATH,
            SERVICE,
            "OpenSession",
            // `(sv)` con la variante «""». Ojo: `(&str, Variant).to_variant()` volvería a envolver
            // la variante (`(s v(v(s)))`) y gnome-keyring respondería InvalidArgs.
            Some(&Variant::tuple_from_iter(["plain".to_variant(), Variant::from_variant(&"".to_variant())])),
            "(vo)",
        )?;
        let session = reply.child_value(1).str().unwrap_or_default().to_string();

        let alias = call(&conn, SERVICE_PATH, SERVICE, "ReadAlias", Some(&("default",).to_variant()), "(o)")
            .ok()
            .and_then(|r| r.child_value(0).str().map(str::to_string))
            .filter(|p| p != "/");
        let this = Self { conn, session, collection: alias.unwrap_or_else(|| DEFAULT_COLLECTION.to_string()) };
        this.unlock(std::slice::from_ref(&this.collection))?;
        Ok(this)
    }

    /// `Unlock` y, si el servicio pide confirmación, espera la respuesta del diálogo.
    fn unlock(&self, objects: &[String]) -> Result<(), StoreError> {
        if objects.is_empty() {
            return Ok(());
        }
        let list = Variant::array_from_iter_with_type(VariantTy::OBJECT_PATH, objects.iter().map(|o| path(o)));
        let reply = call(&self.conn, SERVICE_PATH, SERVICE, "Unlock", Some(&Variant::tuple_from_iter([list])), "(aoo)")?;
        let prompt = reply.child_value(1).str().unwrap_or("/").to_string();
        if prompt == "/" {
            return Ok(());
        }
        if self.run_prompt(&prompt)? {
            Ok(())
        } else {
            Err(StoreError::Locked)
        }
    }

    /// Muestra el diálogo del llavero y espera la señal `Completed`. `true` si lo aceptaron.
    fn run_prompt(&self, prompt: &str) -> Result<bool, StoreError> {
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            let main_loop = glib::MainLoop::new(Some(&ctx), false);
            let result = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
            let sub = {
                let main_loop = main_loop.clone();
                let result = result.clone();
                #[allow(deprecated)]
                self.conn.signal_subscribe(
                    Some(BUS),
                    Some(PROMPT),
                    Some("Completed"),
                    Some(prompt),
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_, _, _, _, _, params| {
                        let dismissed = params.child_value(0).get::<bool>().unwrap_or(true);
                        result.set(Some(!dismissed));
                        main_loop.quit();
                    },
                )
            };
            let call_res = call(&self.conn, prompt, PROMPT, "Prompt", Some(&("",).to_variant()), "()");
            if call_res.is_ok() {
                let main_loop2 = main_loop.clone();
                let timeout = glib::timeout_source_new(PROMPT_TIMEOUT, None, glib::Priority::DEFAULT, move || {
                    main_loop2.quit();
                    glib::ControlFlow::Break
                });
                timeout.attach(Some(&ctx));
                main_loop.run();
                timeout.destroy();
            }
            #[allow(deprecated)]
            self.conn.signal_unsubscribe(sub);
            call_res.map(|_| result.get().unwrap_or(false))
        })
        .map_err(|e| StoreError::Other(e.to_string()))?
    }

    /// Rutas de los secretos de Contraseñas que cumplen `attrs` (además del esquema).
    fn search(&self, attrs: &[(&str, &str)]) -> Result<Vec<String>, StoreError> {
        let mut map: HashMap<String, String> = attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        map.insert("xdg:schema".into(), SCHEMA.into());
        let reply = call(&self.conn, SERVICE_PATH, SERVICE, "SearchItems", Some(&(map,).to_variant()), "(aoao)")?;
        let paths = |v: Variant| -> Vec<String> {
            v.iter().filter_map(|p| p.str().map(str::to_string)).collect()
        };
        let unlocked = paths(reply.child_value(0));
        let locked = paths(reply.child_value(1));
        self.unlock(&locked)?;
        Ok(unlocked.into_iter().chain(locked).collect())
    }

    fn secret_struct(&self, value: &[u8]) -> Variant {
        Variant::tuple_from_iter([
            path(&self.session),
            Variant::array_from_fixed_array::<u8>(&[]),
            Variant::array_from_fixed_array(value),
            "application/json".to_variant(),
        ])
    }

    fn attributes(item: &Item) -> HashMap<String, String> {
        let mut a = HashMap::new();
        a.insert("xdg:schema".to_string(), SCHEMA.to_string());
        a.insert("id".to_string(), item.id.clone());
        a.insert("kind".to_string(), item.kind.as_str().to_string());
        a.insert("title".to_string(), item.display_title());
        a.insert("username".to_string(), item.username.clone());
        if let Some(d) = item.primary_domain() {
            a.insert("url".to_string(), d);
        }
        if item.is_deleted() {
            a.insert("deleted".to_string(), "true".to_string());
        }
        a
    }

    fn label(item: &Item) -> String {
        if item.is_generated() {
            // Se ve en otros gestores del llavero (Seahorse): que se sepa qué es.
            return match item.primary_domain() {
                Some(d) => format!("Contraseñas: contraseña generada ({d})"),
                None => "Contraseñas: contraseña generada".to_string(),
            };
        }
        format!("Contraseñas: {}", item.display_title())
    }

    fn set_property(&self, item_path: &str, name: &str, value: Variant) -> Result<(), StoreError> {
        call(
            &self.conn,
            item_path,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&Variant::tuple_from_iter([ITEM.to_variant(), name.to_variant(), Variant::from_variant(&value)])),
            "()",
        )
        .map(|_| ())
    }
}

impl Backend for SecretServiceBackend {
    fn load_all(&self) -> Result<Vec<Item>, StoreError> {
        let paths = self.search(&[])?;
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let list = Variant::array_from_iter_with_type(VariantTy::OBJECT_PATH, paths.iter().map(|p| path(p)));
        let reply = call(
            &self.conn,
            SERVICE_PATH,
            SERVICE,
            "GetSecrets",
            Some(&Variant::tuple_from_iter([list, path(&self.session)])),
            "(a{o(oayays)})",
        )?;
        let mut items = Vec::new();
        for entry in reply.child_value(0).iter() {
            let secret = entry.child_value(1);
            let value = secret.child_value(2);
            let bytes = value.fixed_array::<u8>().unwrap_or_default();
            match serde_json::from_slice::<Item>(bytes) {
                Ok(item) if !item.id.is_empty() => items.push(item),
                _ => tracing::warn!("secreto de Contraseñas ilegible en {}", entry.child_value(0)),
            }
        }
        Ok(items)
    }

    fn save(&self, item: &Item) -> Result<(), StoreError> {
        let json = serde_json::to_vec(item).map_err(|e| StoreError::Other(e.to_string()))?;
        let attrs = Self::attributes(item);
        let existing = self.search(&[("id", item.id.as_str())])?;
        if let Some(item_path) = existing.first() {
            call(&self.conn, item_path, ITEM, "SetSecret", Some(&Variant::tuple_from_iter([self.secret_struct(&json)])), "()")?;
            self.set_property(item_path, "Attributes", attrs.to_variant())?;
            self.set_property(item_path, "Label", Self::label(item).to_variant())?;
            for extra in existing.iter().skip(1) {
                let _ = call(&self.conn, extra, ITEM, "Delete", None, "(o)");
            }
            return Ok(());
        }
        let mut props: HashMap<String, Variant> = HashMap::new();
        props.insert(format!("{ITEM}.Label"), Self::label(item).to_variant());
        props.insert(format!("{ITEM}.Attributes"), attrs.to_variant());
        let reply = call(
            &self.conn,
            &self.collection,
            COLLECTION,
            "CreateItem",
            Some(&Variant::tuple_from_iter([props.to_variant(), self.secret_struct(&json), true.to_variant()])),
            "(oo)",
        )?;
        let prompt = reply.child_value(1).str().unwrap_or("/").to_string();
        if prompt != "/" && !self.run_prompt(&prompt)? {
            return Err(StoreError::Locked);
        }
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), StoreError> {
        for item_path in self.search(&[("id", id)])? {
            let reply = call(&self.conn, &item_path, ITEM, "Delete", None, "(o)")?;
            let prompt = reply.child_value(0).str().unwrap_or("/").to_string();
            if prompt != "/" && !self.run_prompt(&prompt)? {
                return Err(StoreError::Locked);
            }
        }
        Ok(())
    }
}

fn call(
    conn: &gio::DBusConnection,
    object: &str,
    iface: &str,
    method: &str,
    params: Option<&Variant>,
    reply_type: &str,
) -> Result<Variant, StoreError> {
    conn.call_sync(
        Some(BUS),
        object,
        iface,
        method,
        params,
        Some(VariantTy::new(reply_type).expect("tipo D-Bus válido")),
        gio::DBusCallFlags::NONE,
        TIMEOUT_MS,
        gio::Cancellable::NONE,
    )
    .map_err(err)
}
