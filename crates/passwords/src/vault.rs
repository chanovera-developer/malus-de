//! La colección de elementos: categorías, búsqueda, orden y Eliminado de 30 días.

use crate::model::{Item, ItemKind, PasswordChange};
use crate::strength;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;

/// Lo que tarda un elemento de Eliminado en borrarse del todo.
pub const TRASH_RETENTION_SECS: i64 = 30 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// El llavero está bloqueado y el usuario no lo desbloqueó.
    Locked,
    /// No hay servicio de llavero en la sesión.
    Unavailable(String),
    Other(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Locked => write!(f, "el llavero está bloqueado"),
            StoreError::Unavailable(e) => write!(f, "no hay llavero disponible: {e}"),
            StoreError::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StoreError {}

/// Dónde se guardan los elementos.
pub trait Backend {
    fn load_all(&self) -> Result<Vec<Item>, StoreError>;
    /// Crea o reemplaza el elemento con ese `id`.
    fn save(&self, item: &Item) -> Result<(), StoreError>;
    fn delete(&self, id: &str) -> Result<(), StoreError>;
}

/// Backend en memoria (pruebas y vista previa).
#[derive(Default)]
pub struct MemoryBackend {
    items: RefCell<HashMap<String, Item>>,
}

impl Backend for MemoryBackend {
    fn load_all(&self) -> Result<Vec<Item>, StoreError> {
        Ok(self.items.borrow().values().cloned().collect())
    }
    fn save(&self, item: &Item) -> Result<(), StoreError> {
        self.items.borrow_mut().insert(item.id.clone(), item.clone());
        Ok(())
    }
    fn delete(&self, id: &str) -> Result<(), StoreError> {
        self.items.borrow_mut().remove(id);
        Ok(())
    }
}

/// Mosaicos de la barra lateral.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    All,
    Passkeys,
    Codes,
    WiFi,
    Security,
    Deleted,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::All,
        Category::Passkeys,
        Category::Codes,
        Category::WiFi,
        Category::Security,
        Category::Deleted,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Category::All => "all",
            Category::Passkeys => "passkeys",
            Category::Codes => "codes",
            Category::WiFi => "wifi",
            Category::Security => "security",
            Category::Deleted => "deleted",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    Title,
    Username,
    Website,
    DateCreated,
    DateModified,
}

/// Aviso de Seguridad de un elemento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warning {
    /// En filtraciones conocidas (Have I Been Pwned): la más grave.
    Breached,
    Weak,
    Reused,
}

/// Los elementos, de solo lectura: categorías, avisos, búsqueda y orden. La interfaz guarda
/// una copia y el [`Vault`] la mantiene al día.
#[derive(Debug, Clone, Default)]
pub struct Library {
    items: Vec<Item>,
}

impl Library {
    pub fn new(items: Vec<Item>) -> Self {
        Self { items }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn get(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// Avisos de Seguridad de un elemento (vacío si está oculto o en Eliminado).
    pub fn warnings(&self, item: &Item) -> Vec<Warning> {
        let mut out = Vec::new();
        if item.is_deleted() || item.is_generated() || item.is_wifi() || item.password.is_empty() {
            return out;
        }
        if item.is_breached() {
            out.push(Warning::Breached);
        }
        if strength::is_weak(&item.password) {
            out.push(Warning::Weak);
        }
        let reused = self
            .items
            .iter()
            .any(|o| o.id != item.id && !o.is_deleted() && !o.is_generated() && !o.is_wifi() && o.password == item.password);
        if reused {
            out.push(Warning::Reused);
        }
        out
    }

    fn in_category(&self, item: &Item, category: Category) -> bool {
        if item.is_generated() {
            return false;
        }
        // Las redes Wi-Fi solo salen en su mosaico (como en macOS, no en Todo).
        if item.is_wifi() {
            return category == Category::WiFi;
        }
        match category {
            Category::Deleted => item.is_deleted(),
            _ if item.is_deleted() => false,
            Category::All => true,
            Category::Codes => item.totp.is_some(),
            Category::Security => !item.hidden_warnings && !self.warnings(item).is_empty(),
            Category::WiFi => false,
            // Fase futura: llaves de acceso (navegador propio).
            Category::Passkeys => false,
        }
    }

    pub fn count(&self, category: Category) -> usize {
        self.items.iter().filter(|i| self.in_category(i, category)).count()
    }

    /// Elementos de una categoría que coinciden con la búsqueda, ordenados.
    pub fn list(&self, category: Category, query: &str, order: SortOrder) -> Vec<&Item> {
        let mut out: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| self.in_category(i, category) && i.matches(query))
            .collect();
        let key = |i: &Item| i.display_title().to_lowercase();
        match order {
            SortOrder::Title => out.sort_by_key(|i| key(i)),
            SortOrder::Username => out.sort_by_key(|i| (i.username.to_lowercase(), key(i))),
            SortOrder::Website => out.sort_by_key(|i| (i.primary_domain().unwrap_or_default(), key(i))),
            SortOrder::DateCreated => out.sort_by_key(|i| std::cmp::Reverse(i.created)),
            SortOrder::DateModified => out.sort_by_key(|i| std::cmp::Reverse(i.modified)),
        }
        // La red Wi-Fi conectada, siempre primera (orden estable para el resto).
        out.sort_by_key(|i| !i.wifi.as_ref().is_some_and(|w| w.connected));
        out
    }

    /// «Contraseñas generadas», de la más reciente a la más antigua.
    pub fn generated(&self) -> Vec<&Item> {
        let mut out: Vec<&Item> = self.items.iter().filter(|i| i.is_generated()).collect();
        out.sort_by_key(|i| std::cmp::Reverse(i.created));
        out
    }

    /// Contraseñas en uso con más de un elemento.
    pub fn reused_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| !i.is_deleted() && self.warnings(i).contains(&Warning::Reused))
            .count()
    }
}

/// Los elementos cargados y el backend donde se guardan.
pub struct Vault {
    backend: Box<dyn Backend>,
    lib: Library,
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.forget();
    }
}

impl Vault {
    pub fn new(backend: Box<dyn Backend>) -> Self {
        Self { backend, lib: Library::default() }
    }

    /// Lee todo del backend y borra lo que lleva más de 30 días en Eliminado.
    pub fn load(&mut self, now: i64) -> Result<(), StoreError> {
        self.lib.items = self.backend.load_all()?;
        self.purge_expired(now)?;
        Ok(())
    }

    pub fn library(&self) -> &Library {
        &self.lib
    }

    /// Olvida los elementos cargados (al bloquear o cerrar la app), sobrescribiendo antes los
    /// secretos en memoria con ceros (ADR 0024, B13).
    pub fn forget(&mut self) {
        for item in &mut self.lib.items {
            item.zeroize_secrets();
        }
        self.lib.items.clear();
    }

    /// Guarda un elemento nuevo; le pone `id` y fechas. Devuelve el `id`.
    pub fn add(&mut self, mut item: Item, now: i64) -> Result<String, StoreError> {
        if item.id.is_empty() {
            item.id = new_id();
        }
        item.created = now;
        item.modified = now;
        item.deleted_at = None;
        self.backend.save(&item)?;
        let id = item.id.clone();
        self.lib.items.push(item);
        Ok(id)
    }

    /// Apunta una contraseña del generador en «Contraseñas generadas», con los sitios que
    /// tuviera el elemento al generarla. Si ya estaba apuntada, no la repite. Devuelve su `id`.
    pub fn record_generated(&mut self, password: &str, urls: Vec<String>, now: i64) -> Result<String, StoreError> {
        if let Some(existing) = self.lib.items.iter().find(|i| i.is_generated() && i.password == password) {
            return Ok(existing.id.clone());
        }
        let item = Item { kind: ItemKind::Generated, password: password.to_string(), urls, ..Default::default() };
        self.add(item, now)
    }

    /// Guarda los cambios de un elemento. Si cambió la contraseña, la anterior pasa al historial.
    pub fn update(&mut self, mut item: Item, now: i64) -> Result<(), StoreError> {
        let Some(pos) = self.lib.items.iter().position(|i| i.id == item.id) else {
            return Err(StoreError::Other(format!("no existe el elemento {}", item.id)));
        };
        let old = &self.lib.items[pos];
        if !old.password.is_empty() && old.password != item.password {
            item.history = old.history.clone();
            item.history.insert(
                0,
                PasswordChange { password: old.password.clone(), changed_at: now },
            );
        }
        // Una contraseña nueva hay que volver a comprobarla.
        if old.password != item.password {
            item.breach = None;
        }
        item.created = old.created;
        item.modified = now;
        self.backend.save(&item)?;
        self.lib.items[pos] = item;
        Ok(())
    }

    fn set_deleted(&mut self, id: &str, deleted_at: Option<i64>) -> Result<(), StoreError> {
        let Some(pos) = self.lib.items.iter().position(|i| i.id == id) else {
            return Ok(());
        };
        let mut item = self.lib.items[pos].clone();
        item.deleted_at = deleted_at;
        self.backend.save(&item)?;
        self.lib.items[pos] = item;
        Ok(())
    }

    /// Lo manda a Eliminado.
    pub fn trash(&mut self, id: &str, now: i64) -> Result<(), StoreError> {
        self.set_deleted(id, Some(now))
    }

    /// Lo saca de Eliminado.
    pub fn restore(&mut self, id: &str) -> Result<(), StoreError> {
        self.set_deleted(id, None)
    }

    /// Lo borra del todo.
    pub fn delete_now(&mut self, id: &str) -> Result<(), StoreError> {
        self.backend.delete(id)?;
        self.lib.items.retain(|i| i.id != id);
        Ok(())
    }

    /// Apunta el resultado de comprobar un elemento en Have I Been Pwned, si su contraseña sigue
    /// siendo la comprobada. No cambia la fecha de modificación.
    pub fn set_breach(&mut self, id: &str, hash: &str, breached: bool, now: i64) -> Result<(), StoreError> {
        let Some(pos) = self.lib.items.iter().position(|i| i.id == id) else {
            return Ok(());
        };
        if crate::breach::sha1_hex(&self.lib.items[pos].password) != hash {
            return Ok(());
        }
        let mut item = self.lib.items[pos].clone();
        item.breach = Some(crate::breach::BreachStatus { checked_at: now, hash: hash.to_string(), breached });
        self.backend.save(&item)?;
        self.lib.items[pos] = item;
        Ok(())
    }

    /// Cambia «Ocultar recomendación».
    pub fn set_hidden_warnings(&mut self, id: &str, hidden: bool) -> Result<(), StoreError> {
        let Some(pos) = self.lib.items.iter().position(|i| i.id == id) else {
            return Ok(());
        };
        let mut item = self.lib.items[pos].clone();
        item.hidden_warnings = hidden;
        self.backend.save(&item)?;
        self.lib.items[pos] = item;
        Ok(())
    }

    /// Borra lo que lleva más de 30 días en Eliminado. Devuelve cuántos borró.
    pub fn purge_expired(&mut self, now: i64) -> Result<usize, StoreError> {
        let expired: Vec<String> = self
            .lib
            .items
            .iter()
            .filter(|i| i.deleted_at.is_some_and(|d| now - d >= TRASH_RETENTION_SECS))
            .map(|i| i.id.clone())
            .collect();
        for id in &expired {
            self.delete_now(id)?;
        }
        Ok(expired.len())
    }
}

impl std::ops::Deref for Vault {
    type Target = Library;
    fn deref(&self) -> &Library {
        &self.lib
    }
}

/// Identificador nuevo: 128 bits aleatorios en hexadecimal.
pub fn new_id() -> String {
    crate::random_bytes::<16>().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ItemKind;

    fn vault() -> Vault {
        Vault::new(Box::new(MemoryBackend::default()))
    }

    fn account(title: &str, user: &str, password: &str) -> Item {
        Item {
            title: title.into(),
            username: user.into(),
            password: password.into(),
            ..Item::new(ItemKind::Password)
        }
    }

    #[test]
    fn add_update_keeps_password_history() {
        let mut v = vault();
        let id = v.add(account("GitHub", "ana", "primera-Clave-1"), 100).unwrap();
        let mut item = v.get(&id).unwrap().clone();
        item.password = "segunda-Clave-2".into();
        v.update(item, 200).unwrap();
        let item = v.get(&id).unwrap();
        assert_eq!(item.created, 100);
        assert_eq!(item.modified, 200);
        assert_eq!(item.history.len(), 1);
        assert_eq!(item.history[0].password, "primera-Clave-1");
        assert_eq!(item.history[0].changed_at, 200);
    }

    #[test]
    fn trash_restore_and_purge_after_30_days() {
        let mut v = vault();
        let a = v.add(account("A", "a", "xk3-Lmq9-vvz8-Pq"), 0).unwrap();
        let b = v.add(account("B", "b", "yr7-Ndq2-hhc4-Tz"), 0).unwrap();
        v.trash(&a, 1_000).unwrap();
        v.trash(&b, 1_000 + TRASH_RETENTION_SECS / 2).unwrap();
        assert_eq!(v.count(Category::All), 0);
        assert_eq!(v.count(Category::Deleted), 2);

        v.restore(&b).unwrap();
        assert_eq!(v.count(Category::All), 1);

        v.trash(&b, 2_000).unwrap();
        assert_eq!(v.purge_expired(1_000 + TRASH_RETENTION_SECS).unwrap(), 1);
        assert!(v.get(&a).is_none());
        assert!(v.get(&b).is_some());
    }

    #[test]
    fn load_purges_expired_items_from_backend() {
        let backend = MemoryBackend::default();
        let mut old = account("Viejo", "v", "x");
        old.id = "old".into();
        old.deleted_at = Some(0);
        backend.save(&old).unwrap();
        let mut v = Vault::new(Box::new(backend));
        v.load(TRASH_RETENTION_SECS + 1).unwrap();
        assert!(v.items().is_empty());
    }

    #[test]
    fn breached_passwords_go_to_security_until_changed() {
        let mut v = vault();
        let id = v.add(account("Foro", "ana", "hocpug-9tazzy-Wefzib"), 10).unwrap();
        let hash = crate::breach::sha1_hex("hocpug-9tazzy-Wefzib");
        // Un resultado de otra contraseña (cambió mientras se comprobaba) no se apunta.
        v.set_breach(&id, &crate::breach::sha1_hex("vieja"), true, 20).unwrap();
        assert!(v.get(&id).unwrap().breach.is_none());
        v.set_breach(&id, &hash, true, 20).unwrap();
        let item = v.get(&id).unwrap().clone();
        assert_eq!(item.modified, 10, "comprobar no cuenta como modificación");
        assert_eq!(v.warnings(&item), vec![Warning::Breached]);
        assert_eq!(v.count(Category::Security), 1);

        let mut changed = item.clone();
        changed.password = "vuxkeb-Jyzme7-ruqgaw".into();
        v.update(changed, 30).unwrap();
        let item = v.get(&id).unwrap();
        assert!(item.breach.is_none());
        assert_eq!(v.count(Category::Security), 0);
    }

    #[test]
    fn wifi_networks_only_show_in_their_tile() {
        let mut items = crate::wifi::sample();
        items.push(account("GitHub", "ana", "123456"));
        // Una red con la misma contraseña débil que una cuenta: ni débil ni reutilizada.
        items[0].password = "123456".into();
        let lib = Library::new(items);
        assert_eq!(lib.count(Category::WiFi), 4);
        assert_eq!(lib.count(Category::All), 1);
        assert!(lib.list(Category::All, "", SortOrder::Title).iter().all(|i| !i.is_wifi()));
        assert!(lib.warnings(&lib.items()[0]).is_empty());
        let github = lib.items().iter().find(|i| i.title == "GitHub").unwrap();
        assert_eq!(lib.warnings(github), vec![Warning::Weak]);
        assert_eq!(lib.list(Category::WiFi, "ofi", SortOrder::Title).len(), 1);
        // La conectada («Casa») va primera aunque no le toque por orden alfabético.
        let titles: Vec<&str> = lib.list(Category::WiFi, "", SortOrder::Title).iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["Casa", "Biblioteca", "Oficina 5G", "Universidad"]);
    }

    #[test]
    fn generated_passwords_stay_out_of_categories_and_security() {
        let mut v = vault();
        let id = v.add(account("GitHub", "ana", "hocpug-9tazzy-Wefzib"), 10).unwrap();
        // La misma contraseña apuntada como generada: no cuenta como reutilizada.
        let gen = v.record_generated("hocpug-9tazzy-Wefzib", vec!["github.com".into()], 20).unwrap();
        // Repetirla no la duplica.
        assert_eq!(v.record_generated("hocpug-9tazzy-Wefzib", vec![], 30).unwrap(), gen);
        // Una débil generada a mano tampoco sale en Seguridad.
        v.record_generated("123456", vec![], 40).unwrap();

        let item = v.get(&id).unwrap().clone();
        assert!(v.warnings(&item).is_empty());
        for category in Category::ALL {
            assert!(v.list(category, "", SortOrder::Title).iter().all(|i| !i.is_generated()), "{category:?}");
        }
        assert_eq!(v.count(Category::All), 1);
        assert_eq!(v.count(Category::Security), 0);

        let generated = v.generated();
        assert_eq!(generated.len(), 2);
        // La más reciente primero.
        assert_eq!(generated[0].password, "123456");
        assert_eq!(generated[1].urls, vec!["github.com".to_string()]);
    }

    #[test]
    fn categories_search_and_security() {
        let mut v = vault();
        v.add(account("Banco", "ana", "123456"), 0).unwrap();
        let mut code = account("Correo", "ana@correo.es", "Gq7-wPz2-Lmv8-Hd4r");
        code.totp = Some("otpauth://totp/Correo?secret=JBSWY3DPEHPK3PXP".into());
        v.add(code, 0).unwrap();
        v.add(account("Foro", "ana.foro", "reusada-Clave-77"), 0).unwrap();
        v.add(account("Tienda", "ana", "reusada-Clave-77"), 0).unwrap();

        assert_eq!(v.count(Category::All), 4);
        assert_eq!(v.count(Category::Codes), 1);
        // Débil (123456) y las dos reutilizadas.
        assert_eq!(v.count(Category::Security), 3);
        assert_eq!(v.reused_count(), 2);

        let banco = v.list(Category::All, "banco", SortOrder::Title)[0].id.clone();
        v.set_hidden_warnings(&banco, true).unwrap();
        assert_eq!(v.count(Category::Security), 2);

        let titles: Vec<String> =
            v.list(Category::All, "ana", SortOrder::Title).iter().map(|i| i.title.clone()).collect();
        assert_eq!(titles, ["Banco", "Correo", "Foro", "Tienda"]);
    }

    #[test]
    fn ids_are_unique_hex() {
        let a = new_id();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, new_id());
    }
}
