//! Importación/exportación vCard (3.0 y 2.1) y exportación a PDF para Contactos.

use crate::model::{
    now_unix, Contact, ContactsSettings, LabeledValue, PostalAddress, ServiceHandle,
};
use std::path::Path;

/// Serializa una o más tarjetas a texto vCard (3.0 o 2.1 según `settings`).
pub fn export_vcards(contacts: &[&Contact], settings: &ContactsSettings) -> String {
    let mut out = String::new();
    for c in contacts {
        out.push_str(&export_single_vcard(c, settings));
    }
    out
}

pub fn export_single_vcard(c: &Contact, settings: &ContactsSettings) -> String {
    let v3 = settings.vcard_version_3;
    let mut out = String::new();
    out.push_str("BEGIN:VCARD\r\n");
    out.push_str(if v3 {
        "VERSION:3.0\r\n"
    } else {
        "VERSION:2.1\r\n"
    });
    out.push_str("PRODID:-//Malus DE//Contactos//ES\r\n");

    let fn_name = c.display_name(settings, "Sin nombre");
    push_line(&mut out, &format!("FN:{}", escape_vcard(&fn_name)));
    push_line(
        &mut out,
        &format!(
            "N:{};{};{};{};{}",
            escape_vcard(&c.last_name),
            escape_vcard(&c.first_name),
            escape_vcard(&c.middle_name),
            escape_vcard(&c.prefix),
            escape_vcard(&c.suffix)
        ),
    );
    if !c.nickname.trim().is_empty() {
        push_line(&mut out, &format!("NICKNAME:{}", escape_vcard(&c.nickname)));
    }
    if !c.company.trim().is_empty() || !c.department.trim().is_empty() {
        push_line(
            &mut out,
            &format!(
                "ORG:{};{}",
                escape_vcard(&c.company),
                escape_vcard(&c.department)
            ),
        );
    }
    if !c.job_title.trim().is_empty() {
        push_line(&mut out, &format!("TITLE:{}", escape_vcard(&c.job_title)));
    }
    if c.is_company {
        push_line(&mut out, "X-ABShowAs:COMPANY");
    }
    if !c.pronouns.trim().is_empty() {
        push_line(
            &mut out,
            &format!("X-PRONOUNS:{}", escape_vcard(&c.pronouns)),
        );
    }

    for p in &c.phones {
        if p.value.trim().is_empty() {
            continue;
        }
        let kind = vcard_phone_type(&p.label);
        if v3 {
            push_line(&mut out, &format!("TEL;TYPE={kind}:{}", p.value.trim()));
        } else {
            push_line(&mut out, &format!("TEL;{kind}:{}", p.value.trim()));
        }
    }

    for e in &c.emails {
        if e.value.trim().is_empty() {
            continue;
        }
        let kind = vcard_generic_type(&e.label);
        if v3 {
            push_line(
                &mut out,
                &format!("EMAIL;TYPE=INTERNET,{kind}:{}", e.value.trim()),
            );
        } else {
            push_line(&mut out, &format!("EMAIL;INTERNET;{kind}:{}", e.value.trim()));
        }
    }

    for u in &c.urls {
        if u.value.trim().is_empty() {
            continue;
        }
        let kind = vcard_generic_type(&u.label);
        if v3 {
            push_line(&mut out, &format!("URL;TYPE={kind}:{}", u.value.trim()));
        } else {
            push_line(&mut out, &format!("URL;{kind}:{}", u.value.trim()));
        }
    }

    if !c.birthday.trim().is_empty() {
        push_line(&mut out, &format!("BDAY:{}", c.birthday.trim()));
    }

    for a in &c.addresses {
        if a.is_empty() {
            continue;
        }
        let kind = vcard_generic_type(&a.label);
        let val = format!(
            ";;{};{};{};{};{}",
            escape_vcard(&a.street),
            escape_vcard(&a.city),
            escape_vcard(&a.state),
            escape_vcard(&a.postal_code),
            escape_vcard(&a.country)
        );
        if v3 {
            push_line(&mut out, &format!("ADR;TYPE={kind}:{val}"));
        } else {
            push_line(&mut out, &format!("ADR;{kind}:{val}"));
        }
    }

    for m in &c.ims {
        if m.username.trim().is_empty() {
            continue;
        }
        push_line(
            &mut out,
            &format!(
                "IMPP;X-SERVICE-TYPE={}:{}",
                escape_vcard(&m.service),
                escape_vcard(&m.username)
            ),
        );
    }

    for s in &c.socials {
        if s.username.trim().is_empty() {
            continue;
        }
        push_line(
            &mut out,
            &format!(
                "X-SOCIALPROFILE;TYPE={}:{}",
                escape_vcard(&s.service),
                escape_vcard(&s.username)
            ),
        );
    }

    if settings.export_notes_vcard && !c.notes.trim().is_empty() {
        push_line(&mut out, &format!("NOTE:{}", escape_vcard(&c.notes)));
    }

    if settings.export_photos_vcard {
        if let Some(ref b64) = c.photo_b64 {
            let clean: String = b64.chars().filter(|ch| !ch.is_whitespace()).collect();
            if !clean.is_empty() {
                if v3 {
                    push_line(&mut out, &format!("PHOTO;ENCODING=b;TYPE=PNG:{clean}"));
                } else {
                    push_line(&mut out, &format!("PHOTO;ENCODING=BASE64;PNG:{clean}"));
                }
            }
        }
    }

    out.push_str("END:VCARD\r\n");
    out
}

/// Parsea uno o más contactos desde un archivo `.vcf` (vCard 2.1, 3.0 o 4.0).
pub fn parse_vcards(raw: &str, import_batch: Option<u64>) -> Vec<Contact> {
    let unfolded = unfold_lines(raw);
    let mut contacts = Vec::new();
    let mut current: Option<Contact> = None;

    for line in unfolded {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VCARD") {
            let mut c = Contact::default();
            c.last_import_batch = import_batch;
            current = Some(c);
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VCARD") {
            if let Some(mut c) = current.take() {
                c.prune_empty_entries();
                c.updated_at = now_unix();
                if !c.is_blank() {
                    contacts.push(c);
                }
            }
            continue;
        }
        let Some(ref mut c) = current else { continue };
        let Some((lhs, rhs)) = trimmed.split_once(':') else {
            continue;
        };
        let mut parts = lhs.split(';');
        let raw_name = parts.next().unwrap_or("");
        // Quitar prefijo de grupo (`item1.TEL` -> `TEL`)
        let prop = raw_name
            .rsplit_once('.')
            .map(|(_, k)| k)
            .unwrap_or(raw_name)
            .to_ascii_uppercase();
        let params: Vec<String> = parts.map(|p| p.to_ascii_uppercase()).collect();
        let value = unescape_vcard(rhs.trim());

        match prop.as_str() {
            "UID" => {
                if !value.is_empty() {
                    c.remote_uid = Some(value);
                }
            }
            "N" => {
                let comps: Vec<&str> = rhs.split(';').collect();
                c.last_name = unescape_vcard(comps.first().copied().unwrap_or(""));
                c.first_name = unescape_vcard(comps.get(1).copied().unwrap_or(""));
                c.middle_name = unescape_vcard(comps.get(2).copied().unwrap_or(""));
                c.prefix = unescape_vcard(comps.get(3).copied().unwrap_or(""));
                c.suffix = unescape_vcard(comps.get(4).copied().unwrap_or(""));
            }
            "FN" => {
                if c.first_name.is_empty() && c.last_name.is_empty() && !value.is_empty() {
                    if let Some((f, l)) = value.split_once(' ') {
                        c.first_name = f.trim().to_string();
                        c.last_name = l.trim().to_string();
                    } else {
                        c.first_name = value;
                    }
                }
            }
            "ORG" => {
                let comps: Vec<&str> = rhs.split(';').collect();
                c.company = unescape_vcard(comps.first().copied().unwrap_or(""));
                if let Some(dept) = comps.get(1) {
                    c.department = unescape_vcard(dept);
                }
            }
            "TITLE" => c.job_title = value,
            "NICKNAME" => c.nickname = value,
            "X-ABSHOWAS" => {
                if value.eq_ignore_ascii_case("COMPANY") {
                    c.is_company = true;
                }
            }
            "X-PRONOUNS" => c.pronouns = value,
            "BDAY" => c.birthday = value,
            "NOTE" => c.notes = value,
            "TEL" => {
                if !value.is_empty() {
                    c.phones
                        .push(LabeledValue::new(label_from_params(&params, "celular"), value));
                }
            }
            "EMAIL" => {
                if !value.is_empty() {
                    c.emails
                        .push(LabeledValue::new(label_from_params(&params, "casa"), value));
                }
            }
            "URL" => {
                if !value.is_empty() {
                    c.urls.push(LabeledValue::new(
                        label_from_params(&params, "página web"),
                        value,
                    ));
                }
            }
            "ADR" => {
                let comps: Vec<&str> = rhs.split(';').collect();
                let addr = PostalAddress {
                    label: label_from_params(&params, "casa"),
                    street: unescape_vcard(comps.get(2).copied().unwrap_or("")),
                    city: unescape_vcard(comps.get(3).copied().unwrap_or("")),
                    state: unescape_vcard(comps.get(4).copied().unwrap_or("")),
                    postal_code: unescape_vcard(comps.get(5).copied().unwrap_or("")),
                    country: unescape_vcard(comps.get(6).copied().unwrap_or("")),
                };
                if !addr.is_empty() {
                    c.addresses.push(addr);
                }
            }
            "IMPP" => {
                if !value.is_empty() {
                    let service = param_value(&params, "X-SERVICE-TYPE")
                        .unwrap_or_else(|| "Jabber".to_string());
                    c.ims.push(ServiceHandle::new("casa", service, value));
                }
            }
            "X-SOCIALPROFILE" => {
                if !value.is_empty() {
                    let service =
                        param_value(&params, "TYPE").unwrap_or_else(|| "Perfil".to_string());
                    c.socials.push(ServiceHandle::new("perfil", service, value));
                }
            }
            "PHOTO" => {
                let data = rhs
                    .trim()
                    .strip_prefix("data:image/png;base64,")
                    .or_else(|| rhs.trim().strip_prefix("data:image/jpeg;base64,"))
                    .unwrap_or(rhs.trim());
                if !data.is_empty() && !data.starts_with("http") {
                    c.photo_b64 = Some(data.to_string());
                }
            }
            _ => {}
        }
    }

    contacts
}

/// Exporta uno o varios contactos a un archivo PDF limpio con Cairo.
pub fn export_pdf(
    path: &Path,
    contacts: &[&Contact],
    settings: &ContactsSettings,
    unnamed: &str,
) -> Result<(), String> {
    // A4 en puntos PostScript (595 × 842)
    const W: f64 = 595.0;
    const H: f64 = 842.0;
    const MARGIN: f64 = 48.0;

    let surface = cairo::PdfSurface::new(W, H, path).map_err(|e| e.to_string())?;
    let cr = cairo::Context::new(&surface).map_err(|e| e.to_string())?;

    let mut y = MARGIN;
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(18.0);
    cr.set_source_rgb(0.11, 0.12, 0.15);
    cr.move_to(MARGIN, y + 14.0);
    let _ = cr.show_text("Contactos");
    y += 32.0;

    for c in contacts {
        let mut lines: Vec<(String, String)> = Vec::new();
        let subtitle = c.subtitle();
        if !subtitle.is_empty() {
            lines.push(("".into(), subtitle));
        }
        for p in &c.phones {
            lines.push((p.label.clone(), p.value.clone()));
        }
        for e in &c.emails {
            lines.push((e.label.clone(), e.value.clone()));
        }
        for u in &c.urls {
            lines.push((u.label.clone(), u.value.clone()));
        }
        if !c.birthday.trim().is_empty() {
            lines.push(("cumpleaños".into(), c.birthday.clone()));
        }
        for a in &c.addresses {
            let f = a.formatted().replace('\n', ", ");
            if !f.is_empty() {
                lines.push((a.label.clone(), f));
            }
        }
        if !c.notes.trim().is_empty() {
            lines.push(("notas".into(), c.notes.replace('\n', " ")));
        }

        let block_h = 34.0 + (lines.len() as f64) * 16.0 + 14.0;
        if y + block_h > H - MARGIN {
            let _ = cr.show_page();
            y = MARGIN;
        }

        // Tarjeta suave
        cr.set_source_rgb(0.96, 0.965, 0.98);
        cr.rectangle(MARGIN, y, W - 2.0 * MARGIN, block_h - 8.0);
        let _ = cr.fill();
        cr.set_source_rgb(0.84, 0.85, 0.89);
        cr.set_line_width(0.8);
        cr.rectangle(MARGIN, y, W - 2.0 * MARGIN, block_h - 8.0);
        let _ = cr.stroke();

        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(13.0);
        cr.set_source_rgb(0.09, 0.10, 0.13);
        cr.move_to(MARGIN + 14.0, y + 22.0);
        let _ = cr.show_text(&c.display_name(settings, unnamed));

        let mut ly = y + 38.0;
        for (lbl, val) in lines {
            cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
            cr.set_font_size(10.0);
            if !lbl.is_empty() {
                cr.set_source_rgb(0.32, 0.45, 0.72);
                cr.move_to(MARGIN + 14.0, ly);
                let _ = cr.show_text(&format!("{lbl}:"));
                cr.set_source_rgb(0.18, 0.19, 0.22);
                cr.move_to(MARGIN + 104.0, ly);
                let _ = cr.show_text(&val);
            } else {
                cr.set_source_rgb(0.40, 0.42, 0.47);
                cr.move_to(MARGIN + 14.0, ly);
                let _ = cr.show_text(&val);
            }
            ly += 16.0;
        }
        y += block_h;
    }

    surface.finish();
    Ok(())
}

fn unfold_lines(raw: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw_line in raw.lines() {
        let l = raw_line.trim_end_matches('\r');
        if (l.starts_with(' ') || l.starts_with('\t')) && !lines.is_empty() {
            if let Some(last) = lines.last_mut() {
                last.push_str(&l[1..]);
            }
        } else {
            lines.push(l.to_string());
        }
    }
    lines
}

fn push_line(out: &mut String, line: &str) {
    // Plegado RFC 2426 a 74 bytes por línea
    if line.len() <= 74 {
        out.push_str(line);
        out.push_str("\r\n");
        return;
    }
    let mut cur = String::new();
    let mut first = true;
    for ch in line.chars() {
        let limit = if first { 74 } else { 73 };
        if cur.len() + ch.len_utf8() > limit {
            if !first {
                out.push(' ');
            }
            out.push_str(&cur);
            out.push_str("\r\n");
            cur.clear();
            first = false;
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        if !first {
            out.push(' ');
        }
        out.push_str(&cur);
        out.push_str("\r\n");
    }
}

fn escape_vcard(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "")
        .replace(';', "\\;")
        .replace(',', "\\,")
}

fn unescape_vcard(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(';') => out.push(';'),
                Some(',') => out.push(','),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn vcard_phone_type(label: &str) -> &'static str {
    let l = label.to_lowercase();
    if l.contains("cel") || l.contains("móvil") || l.contains("movil") || l.contains("iphone") {
        "CELL"
    } else if l.contains("trab") || l.contains("work") {
        "WORK,VOICE"
    } else if l.contains("fax") {
        "FAX"
    } else if l.contains("casa") || l.contains("home") {
        "HOME,VOICE"
    } else {
        "VOICE"
    }
}

fn vcard_generic_type(label: &str) -> &'static str {
    let l = label.to_lowercase();
    if l.contains("trab") || l.contains("work") {
        "WORK"
    } else if l.contains("casa") || l.contains("home") {
        "HOME"
    } else {
        "OTHER"
    }
}

fn label_from_params(params: &[String], fallback: &str) -> String {
    let joined = params.join(";");
    if joined.contains("CELL") {
        "celular".to_string()
    } else if joined.contains("WORK") {
        "trabajo".to_string()
    } else if joined.contains("HOME") {
        "casa".to_string()
    } else if joined.contains("FAX") {
        "fax".to_string()
    } else {
        fallback.to_string()
    }
}

fn param_value(params: &[String], key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    params.iter().find_map(|p| {
        p.strip_prefix(&prefix)
            .map(|v| v.trim_matches('"').to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vcard_roundtrip_preserves_contact_fields() {
        let mut c = Contact::default();
        c.first_name = "Babajide Alexander".into();
        c.last_name = "Allao".into();
        c.job_title = "CEO".into();
        c.company = "Oasis Techworld".into();
        c.phones
            .push(LabeledValue::new("celular", "+1 (404) 452-8575"));
        c.emails
            .push(LabeledValue::new("trabajo", "ceo@oasis.example"));
        c.notes = "Línea 1\nLínea 2".into();

        let settings = ContactsSettings::default();
        let vcf = export_vcards(&[&c], &settings);
        assert!(vcf.contains("VERSION:3.0"));
        assert!(vcf.contains("TEL;TYPE=CELL:+1 (404) 452-8575"));

        let parsed = parse_vcards(&vcf, Some(42));
        assert_eq!(parsed.len(), 1);
        let p = &parsed[0];
        assert_eq!(p.first_name, "Babajide Alexander");
        assert_eq!(p.last_name, "Allao");
        assert_eq!(p.job_title, "CEO");
        assert_eq!(p.company, "Oasis Techworld");
        assert_eq!(p.phones[0].value, "+1 (404) 452-8575");
        assert_eq!(p.emails[0].value, "ceo@oasis.example");
        assert_eq!(p.notes, "Línea 1\nLínea 2");
        assert_eq!(p.last_import_batch, Some(42));
    }
}
