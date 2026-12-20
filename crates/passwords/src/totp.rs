//! Códigos de verificación (TOTP, RFC 6238) y URIs `otpauth://totp/…`.

use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

/// Configuración de un código de verificación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totp {
    pub secret: Vec<u8>,
    pub digits: u32,
    pub period: u64,
    pub algorithm: Algorithm,
    pub issuer: Option<String>,
    pub account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TotpError {
    NotOtpAuth,
    NotTotp,
    MissingSecret,
    BadSecret,
    BadParameter(String),
}

impl std::fmt::Display for TotpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TotpError::NotOtpAuth => write!(f, "no es un enlace otpauth://"),
            TotpError::NotTotp => write!(f, "solo se admiten códigos basados en tiempo (TOTP)"),
            TotpError::MissingSecret => write!(f, "falta la clave"),
            TotpError::BadSecret => write!(f, "la clave no es Base32 válido"),
            TotpError::BadParameter(p) => write!(f, "parámetro no válido: {p}"),
        }
    }
}

impl std::error::Error for TotpError {}

impl Totp {
    /// Código con los valores habituales (6 cifras, 30 s, SHA-1) a partir de una clave Base32.
    pub fn from_base32(secret: &str) -> Result<Self, TotpError> {
        let secret = base32_decode(secret).ok_or(TotpError::BadSecret)?;
        if secret.is_empty() {
            return Err(TotpError::MissingSecret);
        }
        Ok(Self { secret, digits: 6, period: 30, algorithm: Algorithm::Sha1, issuer: None, account: None })
    }

    /// Lee `otpauth://totp/Emisor:cuenta?secret=…&issuer=…&digits=…&period=…&algorithm=…`.
    pub fn parse_uri(uri: &str) -> Result<Self, TotpError> {
        let rest = uri.trim().strip_prefix("otpauth://").ok_or(TotpError::NotOtpAuth)?;
        let (kind, rest) = rest.split_once('/').ok_or(TotpError::NotOtpAuth)?;
        if !kind.eq_ignore_ascii_case("totp") {
            return Err(TotpError::NotTotp);
        }
        let (label, query) = rest.split_once('?').unwrap_or((rest, ""));
        let label = percent_decode(label);
        let (label_issuer, account) = match label.split_once(':') {
            Some((i, a)) => (Some(i.trim().to_string()), a.trim().to_string()),
            None => (None, label.trim().to_string()),
        };
        let mut totp: Option<Totp> = None;
        let mut issuer = label_issuer;
        let (mut digits, mut period, mut algorithm) = (6u32, 30u64, Algorithm::Sha1);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let v = percent_decode(v);
            match k.to_ascii_lowercase().as_str() {
                "secret" => totp = Some(Totp::from_base32(&v)?),
                "issuer" if !v.is_empty() => issuer = Some(v),
                "digits" => {
                    digits = v.parse().ok().filter(|d| (6..=8).contains(d)).ok_or(TotpError::BadParameter("digits".into()))?
                }
                "period" => {
                    period = v.parse().ok().filter(|p| *p > 0).ok_or(TotpError::BadParameter("period".into()))?
                }
                "algorithm" => {
                    algorithm = match v.to_ascii_uppercase().as_str() {
                        "SHA1" => Algorithm::Sha1,
                        "SHA256" => Algorithm::Sha256,
                        "SHA512" => Algorithm::Sha512,
                        _ => return Err(TotpError::BadParameter("algorithm".into())),
                    }
                }
                _ => {}
            }
        }
        let mut totp = totp.ok_or(TotpError::MissingSecret)?;
        totp.digits = digits;
        totp.period = period;
        totp.algorithm = algorithm;
        totp.issuer = issuer.filter(|s| !s.is_empty());
        totp.account = Some(account).filter(|s| !s.is_empty());
        Ok(totp)
    }

    /// Acepta un enlace `otpauth://` o una clave Base32 suelta (con espacios o guiones).
    pub fn parse_any(input: &str) -> Result<Self, TotpError> {
        if input.trim().starts_with("otpauth://") {
            Self::parse_uri(input)
        } else {
            Self::from_base32(input)
        }
    }

    /// Enlace `otpauth://` equivalente (el que se guarda en el elemento).
    pub fn to_uri(&self) -> String {
        let label = match (&self.issuer, &self.account) {
            (Some(i), Some(a)) => format!("{}:{}", percent_encode(i), percent_encode(a)),
            (Some(i), None) => percent_encode(i),
            (None, Some(a)) => percent_encode(a),
            (None, None) => String::new(),
        };
        let mut uri = format!("otpauth://totp/{label}?secret={}", base32_encode(&self.secret));
        if let Some(i) = &self.issuer {
            uri.push_str(&format!("&issuer={}", percent_encode(i)));
        }
        if self.digits != 6 {
            uri.push_str(&format!("&digits={}", self.digits));
        }
        if self.period != 30 {
            uri.push_str(&format!("&period={}", self.period));
        }
        match self.algorithm {
            Algorithm::Sha1 => {}
            Algorithm::Sha256 => uri.push_str("&algorithm=SHA256"),
            Algorithm::Sha512 => uri.push_str("&algorithm=SHA512"),
        }
        uri
    }

    /// Código para el instante `unix_time`.
    pub fn code_at(&self, unix_time: u64) -> String {
        let counter = (unix_time / self.period).to_be_bytes();
        let mac = match self.algorithm {
            Algorithm::Sha1 => hmac::<Sha1>(&self.secret, &counter, 64),
            Algorithm::Sha256 => hmac::<Sha256>(&self.secret, &counter, 64),
            Algorithm::Sha512 => hmac::<Sha512>(&self.secret, &counter, 128),
        };
        let offset = (mac[mac.len() - 1] & 0x0f) as usize;
        let bin = u32::from_be_bytes([mac[offset] & 0x7f, mac[offset + 1], mac[offset + 2], mac[offset + 3]]);
        let code = bin % 10u32.pow(self.digits);
        format!("{code:0width$}", width = self.digits as usize)
    }

    /// Segundos que le quedan al código actual.
    pub fn remaining(&self, unix_time: u64) -> u64 {
        self.period - unix_time % self.period
    }
}

/// HMAC (RFC 2104) genérico sobre una función resumen de `block` bytes de bloque.
fn hmac<D: Digest>(key: &[u8], msg: &[u8], block: usize) -> Vec<u8> {
    let mut k = if key.len() > block { D::digest(key).to_vec() } else { key.to_vec() };
    k.resize(block, 0);
    let mut inner = D::new();
    inner.update(k.iter().map(|b| b ^ 0x36).collect::<Vec<u8>>());
    inner.update(msg);
    let inner = inner.finalize();
    let mut outer = D::new();
    outer.update(k.iter().map(|b| b ^ 0x5c).collect::<Vec<u8>>());
    outer.update(inner);
    outer.finalize().to_vec()
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Base32 (RFC 4648) tolerante: ignora espacios, guiones y relleno; admite minúsculas.
pub fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in input.chars().filter(|c| !matches!(c, ' ' | '-' | '=' | '\t')) {
        let v = B32.iter().position(|&b| b as char == c.to_ascii_uppercase())? as u32;
        buffer = (buffer << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in data {
        buffer = (buffer << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[((buffer >> bits) & 31) as usize] as char);
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(B32[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'@' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rfc(alg: Algorithm, key: &[u8]) -> Totp {
        Totp { secret: key.to_vec(), digits: 8, period: 30, algorithm: alg, issuer: None, account: None }
    }

    /// Vectores del apéndice B de RFC 6238.
    #[test]
    fn rfc6238_vectors() {
        let sha1 = rfc(Algorithm::Sha1, b"12345678901234567890");
        let sha256 = rfc(Algorithm::Sha256, b"12345678901234567890123456789012");
        let sha512 = rfc(
            Algorithm::Sha512,
            b"1234567890123456789012345678901234567890123456789012345678901234",
        );
        let cases: [(u64, &str, &str, &str); 6] = [
            (59, "94287082", "46119246", "90693936"),
            (1111111109, "07081804", "68084774", "25091201"),
            (1111111111, "14050471", "67062674", "99943326"),
            (1234567890, "89005924", "91819424", "93441116"),
            (2000000000, "69279037", "90698825", "38618901"),
            (20000000000, "65353130", "77737706", "47863826"),
        ];
        for (t, a, b, c) in cases {
            assert_eq!(sha1.code_at(t), a, "SHA1 t={t}");
            assert_eq!(sha256.code_at(t), b, "SHA256 t={t}");
            assert_eq!(sha512.code_at(t), c, "SHA512 t={t}");
        }
    }

    #[test]
    fn base32_round_trip_and_tolerance() {
        assert_eq!(base32_decode("JBSWY3DPEHPK3PXP").unwrap(), b"Hello!\xde\xad\xbe\xef");
        assert_eq!(base32_decode("jbsw y3dp-ehpk 3pxp====").unwrap(), b"Hello!\xde\xad\xbe\xef");
        assert_eq!(base32_encode(b"Hello!\xde\xad\xbe\xef"), "JBSWY3DPEHPK3PXP");
        assert_eq!(base32_encode(b"f"), "MY");
        assert!(base32_decode("ABC1").is_none());
    }

    #[test]
    fn otpauth_uri_parsing() {
        let t = Totp::parse_uri(
            "otpauth://totp/ACME%20Co:ana@example.com?secret=JBSWY3DPEHPK3PXP&issuer=ACME%20Co&algorithm=SHA256&digits=8&period=60",
        )
        .unwrap();
        assert_eq!(t.issuer.as_deref(), Some("ACME Co"));
        assert_eq!(t.account.as_deref(), Some("ana@example.com"));
        assert_eq!((t.digits, t.period, t.algorithm), (8, 60, Algorithm::Sha256));
        assert_eq!(Totp::parse_uri(&t.to_uri()).unwrap(), t);
        assert_eq!(t.remaining(61), 59);

        assert_eq!(Totp::parse_uri("otpauth://hotp/x?secret=AA"), Err(TotpError::NotTotp));
        assert_eq!(Totp::parse_uri("otpauth://totp/x?issuer=y"), Err(TotpError::MissingSecret));
        assert_eq!(Totp::parse_any("JBSW Y3DP").unwrap().digits, 6);
    }
}
