//! Cifrado de notas bloqueadas (ADR 0029, punto 6):
//! - Una clave maestra aleatoria de 256 bits cifra el cuerpo de cada nota (`body.enc`) con AES-256-GCM.
//! - La contraseña de Notas envuelve esa clave maestra en `key.json` usando PBKDF2-HMAC-SHA256 (600 000 vueltas).
//! - Cambiar la contraseña solo vuelve a envolver `key.json`, sin recifrar las notas.

use crate::doc::Block;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::pbkdf2;
use serde::{Deserialize, Serialize};
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

pub const ITERATIONS: u32 = 600_000;
const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;

/// Clave maestra en memoria. Se borra al soltarla.
#[derive(Clone)]
pub struct MasterKey([u8; KEY_LEN]);

impl Drop for MasterKey {
    fn drop(&mut self) {
        self.0.iter_mut().for_each(|b| unsafe { std::ptr::write_volatile(b, 0) });
    }
}

impl MasterKey {
    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeyFile {
    version: u8,
    iterations: u32,
    salt: String,
    nonce: String,
    wrapped: String,
}

fn key_path(dir: &Path) -> PathBuf {
    dir.join("key.json")
}

pub fn has_password(dir: &Path) -> bool {
    key_path(dir).exists()
}

fn random_bytes<const N: usize>() -> io::Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::getrandom(&mut buf).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(buf)
}

fn derive(password: &str, salt: &[u8], iterations: u32) -> [u8; KEY_LEN] {
    let mut out = [0u8; KEY_LEN];
    let iters = NonZeroU32::new(iterations.max(1)).expect("nonzero");
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, iters, salt, password.as_bytes(), &mut out);
    out
}

fn seal(key_bytes: &[u8; KEY_LEN], aad: &[u8], plaintext: &[u8]) -> io::Result<([u8; NONCE_LEN], Vec<u8>)> {
    let nonce_bytes = random_bytes::<NONCE_LEN>()?;
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key_bytes).map_err(|_| io::Error::other("clave inválida"))?);
    let mut buf = plaintext.to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce_bytes), Aad::from(aad), &mut buf)
        .map_err(|_| io::Error::other("no se pudo cifrar"))?;
    Ok((nonce_bytes, buf))
}

fn open(key_bytes: &[u8; KEY_LEN], aad: &[u8], nonce_bytes: [u8; NONCE_LEN], ciphertext: &[u8]) -> io::Result<Vec<u8>> {
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key_bytes).map_err(|_| io::Error::other("clave inválida"))?);
    let mut buf = ciphertext.to_vec();
    let plain = key
        .open_in_place(Nonce::assume_unique_for_key(nonce_bytes), Aad::from(aad), &mut buf)
        .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "contraseña incorrecta o datos alterados"))?;
    Ok(plain.to_vec())
}

fn write_key_file(dir: &Path, master: &MasterKey, password: &str, iterations: u32) -> io::Result<()> {
    let salt = random_bytes::<SALT_LEN>()?;
    let kek = derive(password, &salt, iterations);
    let (nonce, wrapped) = seal(&kek, b"malus-notes-key-v1", &master.0)?;
    let kf = KeyFile {
        version: 1,
        iterations,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
        wrapped: B64.encode(wrapped),
    };
    let bytes = serde_json::to_vec_pretty(&kf).map_err(io::Error::other)?;
    crate::store::write_file(&key_path(dir), &bytes)
}

/// Crea una clave maestra nueva protegida con `password`.
pub fn setup_password(dir: &Path, password: &str) -> io::Result<MasterKey> {
    setup_password_with(dir, password, ITERATIONS)
}

fn setup_password_with(dir: &Path, password: &str, iterations: u32) -> io::Result<MasterKey> {
    let master = MasterKey(random_bytes::<KEY_LEN>()?);
    write_key_file(dir, &master, password, iterations)?;
    Ok(master)
}

/// Desenvuelve la clave maestra con `password`.
pub fn unlock_password(dir: &Path, password: &str) -> io::Result<MasterKey> {
    let raw = std::fs::read(key_path(dir))?;
    let kf: KeyFile = serde_json::from_slice(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let salt = B64.decode(&kf.salt).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let nonce_vec = B64.decode(&kf.nonce).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let nonce: [u8; NONCE_LEN] = nonce_vec.try_into().map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "nonce"))?;
    let wrapped = B64.decode(&kf.wrapped).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let kek = derive(password, &salt, kf.iterations);
    let plain = open(&kek, b"malus-notes-key-v1", nonce, &wrapped)?;
    let key: [u8; KEY_LEN] = plain.try_into().map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "key"))?;
    Ok(MasterKey(key))
}

/// Cambia la contraseña volviendo a envolver la misma clave maestra.
pub fn change_password(dir: &Path, current: &str, new_password: &str) -> io::Result<MasterKey> {
    change_password_with(dir, current, new_password, ITERATIONS)
}

fn change_password_with(dir: &Path, current: &str, new_password: &str, iterations: u32) -> io::Result<MasterKey> {
    let master = unlock_password(dir, current)?;
    write_key_file(dir, &master, new_password, iterations)?;
    Ok(master)
}

/// Cifra el contenido de una nota para guardarlo en `body.enc` (nonce || ciphertext+tag).
pub fn encrypt_blocks(master: &MasterKey, note_id: &str, blocks: &[Block]) -> io::Result<Vec<u8>> {
    let plain = serde_json::to_vec(blocks).map_err(io::Error::other)?;
    let (nonce, cipher) = seal(&master.0, note_id.as_bytes(), &plain)?;
    let mut out = Vec::with_capacity(NONCE_LEN + cipher.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&cipher);
    Ok(out)
}

/// Descifra `body.enc` y devuelve los bloques de la nota.
pub fn decrypt_blocks(master: &MasterKey, note_id: &str, bytes: &[u8]) -> io::Result<Vec<Block>> {
    if bytes.len() <= NONCE_LEN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "archivo vacío"));
    }
    let nonce: [u8; NONCE_LEN] = bytes[..NONCE_LEN].try_into().unwrap();
    let plain = open(&master.0, note_id.as_bytes(), nonce, &bytes[NONCE_LEN..])?;
    serde_json::from_slice(&plain).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Style;

    #[test]
    fn encrypt_decrypt_and_change_password() {
        let dir = std::env::temp_dir().join(format!("malus-crypto-{}", crate::new_id()));
        let key = setup_password_with(&dir, "secreto1", 2_000).unwrap();
        assert!(has_password(&dir));
        assert!(unlock_password(&dir, "mala").is_err());

        let blocks = vec![Block::paragraph(Style::Title, "Privada"), Block::paragraph(Style::Body, "Contenido cifrado")];
        let enc = encrypt_blocks(&key, "note-1", &blocks).unwrap();
        assert_eq!(decrypt_blocks(&key, "note-1", &enc).unwrap(), blocks);
        assert!(decrypt_blocks(&key, "otra-nota", &enc).is_err());

        let key2 = change_password_with(&dir, "secreto1", "secreto2", 2_000).unwrap();
        assert!(unlock_password(&dir, "secreto1").is_err());
        assert_eq!(decrypt_blocks(&key2, "note-1", &enc).unwrap(), blocks);

        let mut tampered = enc.clone();
        *tampered.last_mut().unwrap() ^= 0xff;
        assert!(decrypt_blocks(&key2, "note-1", &tampered).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
