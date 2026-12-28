//! Autorrelleno: propone en cada campo lo que se escribió antes en uno que se llama igual.
//!
//! Se guarda en las preferencias (0600), nunca los campos de contraseña, y se queda aquí.

use super::window::Win;
use malus_de_common::config::{WalletConfig, WalletDetail};
use malus_de_common::i18n::{t, tf};
use preview_core::poppler::{FieldKind, FieldValue};
use std::rc::Rc;

/// «Nombre completo:», «nombre_completo» y «NOMBRE COMPLETO» son lo mismo.
fn normal(name: &str) -> String {
    let last = name.rsplit('.').next().unwrap_or(name);
    let mut out = String::new();
    for c in last.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        };
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    // «Texto1» o «Campo 3» no dicen qué son.
    let out = out.trim().to_string();
    let word: String = out.chars().filter(|c| c.is_alphabetic()).collect();
    if word.len() < 2 || ["text", "texto", "textfield", "field", "campo", "undefined", "fill"].contains(&word.as_str()) { String::new() } else { out }
}

/// Los datos predeterminados de Ajustes > Wallet que piden los campos con ese nombre.
fn wallet_detail(key: &str) -> Option<WalletDetail> {
    match key {
        "correo" | "correo electronico" | "email" | "e mail" | "email address" | "mail" => Some(WalletDetail::Email),
        "telefono" | "numero de telefono" | "telefono movil" | "movil" | "celular" | "phone" | "phone number" | "telephone" | "mobile" => Some(WalletDetail::Phone),
        "domicilio" | "direccion" | "domicilio de envio" | "direccion de envio" | "address" | "shipping address" => Some(WalletDetail::Shipping),
        _ => None,
    }
}

/// Lo que se sabe de quien usa el equipo.
fn known(key: &str) -> Option<String> {
    if let Some(detail) = wallet_detail(key) {
        return WalletConfig::load().default_detail(detail).map(str::to_string);
    }
    let real = glib::real_name().to_string_lossy().into_owned();
    let real = Some(real).filter(|r| !r.is_empty() && r != "Unknown")?;
    let mut parts = real.split_whitespace();
    let first = parts.next()?.to_string();
    let rest = parts.collect::<Vec<_>>().join(" ");
    match key {
        "nombre completo" | "full name" | "name" | "nombre y apellidos" => Some(real),
        "nombre" | "first name" | "given name" | "nombres" => Some(if rest.is_empty() { real } else { first }),
        "apellido" | "apellidos" | "last name" | "surname" | "family name" => Some(rest).filter(|r| !r.is_empty()),
        "fecha" | "date" | "fecha de hoy" | "today" => glib::DateTime::now_local().ok()?.format("%d/%m/%Y").ok().map(|s| s.to_string()),
        _ => None,
    }
}

impl Win {
    fn fields(&self) -> Vec<(u64, i32, String, String, u32)> {
        let list = self.canvas.text_fields();
        self.canvas
            .with_doc(|d| {
                list.into_iter()
                    .filter_map(|(_, src, f)| {
                        let FieldKind::Text { password: false, max_len, .. } = f.kind else { return None };
                        let now = d.values.get(&(src, f.id)).unwrap_or(&f.value).clone();
                        let FieldValue::Text(now) = now else { return None };
                        Some((src, f.id, normal(&f.name), now, max_len as u32))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Enseña el aviso si el documento tiene campos por rellenar, y aprende de los rellenos.
    pub fn offer_autofill(self: &Rc<Self>) {
        let list = self.fields();
        let can = self.canvas.with_doc(|d| d.allows(preview_core::poppler::PERM_FORMS)).unwrap_or(false);
        let closed = self.info_closed.borrow().contains(&self.doc_id());
        self.info_bar.set_reveal_child(can && !closed && list.iter().any(|f| f.3.is_empty()));
        let new: Vec<(String, String)> = {
            let s = self.app.settings.borrow();
            let modified = self.canvas.with_doc(|d| d.is_modified()).unwrap_or(false);
            list.into_iter().filter(|f| modified && !f.2.is_empty() && !f.3.is_empty() && f.3.len() < 200 && s.autofill.get(&f.2) != Some(&f.3)).map(|f| (f.2, f.3)).collect()
        };
        if !new.is_empty() {
            self.app.set(|s| {
                for (k, v) in new {
                    if s.autofill.len() < 500 || s.autofill.contains_key(&k) {
                        s.autofill.insert(k, v);
                    }
                }
            });
        }
    }

    pub fn autofill(self: &Rc<Self>) {
        self.canvas.commit_editor();
        let fill: Vec<(u64, i32, String)> = {
            let s = self.app.settings.borrow();
            self.fields()
                .into_iter()
                .filter(|f| f.3.is_empty())
                .filter_map(|(src, id, key, _, max)| {
                    let v = s.autofill.get(&key).cloned().or_else(|| known(&key))?;
                    (max == 0 || v.chars().count() <= max as usize).then_some((src, id, v))
                })
                .collect()
        };
        if fill.is_empty() {
            self.toast.show(t("preview.autofill_nothing"));
            return;
        }
        let n = fill.len();
        self.canvas.edit(t("preview.undo_autofill"), |d| {
            for (src, id, v) in fill {
                d.values.insert((src, id), FieldValue::Text(v));
            }
        });
        self.toast.show(&if n == 1 { t("preview.autofill_one").into() } else { tf("preview.autofill_n", &[("n", &n.to_string())]) });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn field_names_are_compared_without_marks_or_case() {
        assert_eq!(super::normal("form1.Dirección_Postal:"), "direccion postal");
        assert_eq!(super::normal("Text12"), "", "un nombre genérico no vale");
    }

    #[test]
    fn wallet_fills_the_contact_fields() {
        use malus_de_common::config::WalletDetail::*;
        let asks = |name| super::wallet_detail(&super::normal(name));
        assert_eq!(asks("form1.Correo_Electrónico:"), Some(Email));
        assert_eq!(asks("Teléfono"), Some(Phone));
        assert_eq!(asks("Dirección"), Some(Shipping));
        assert_eq!(asks("Dirección IP"), None);
    }
}
