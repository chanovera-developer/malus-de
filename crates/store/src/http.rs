//! Descargas por `curl`, como en Contraseñas: solo HTTPS y sin nada que identifique al usuario.

use std::path::Path;
use std::process::{Command, Stdio};

const AGENT: &str = "malus-de-store";

fn curl(timeout_secs: u32, max_bytes: u64) -> Command {
    let mut c = Command::new("curl");
    c.args(["-sSL", "--fail", "--proto", "=https", "--proto-redir", "=https", "-A", AGENT])
        .args(["--connect-timeout", "10", "--max-time", &timeout_secs.to_string()])
        .args(["--max-filesize", &max_bytes.to_string()])
        .stdin(Stdio::null());
    c
}

fn error(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.trim().trim_start_matches("curl: ").to_string()
}

/// Una dirección que se puede pasar a `curl`: HTTPS, sin espacios ni caracteres de control.
pub fn is_url(url: &str) -> bool {
    url.strip_prefix("https://")
        .is_some_and(|rest| rest.len() > 2 && !rest.starts_with('/') && !url.contains(|c: char| c.is_whitespace() || c.is_control()))
}

pub fn get(url: &str, timeout_secs: u32) -> Result<Vec<u8>, String> {
    if !is_url(url) {
        return Err(format!("dirección no válida: {url}"));
    }
    // `--globoff`: los corchetes y llaves de una dirección no son un patrón.
    let out = curl(timeout_secs, 64 << 20)
        .args(["--globoff", "--", url])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if out.status.success() { Ok(out.stdout) } else { Err(error(&out.stderr)) }
}

/// Envía un JSON y devuelve la respuesta, también la de un error: el servidor explica en ella por qué.
pub fn post(url: &str, json: &str) -> Result<Vec<u8>, String> {
    use std::io::Write;
    if !is_url(url) {
        return Err(format!("dirección no válida: {url}"));
    }
    let mut child = Command::new("curl")
        .args(["-sS", "--proto", "=https", "-A", AGENT, "--connect-timeout", "10", "--max-time", "30"])
        .args(["--max-filesize", "4194304", "-H", "Content-Type: application/json", "--data-binary", "@-"])
        .args(["--globoff", "--", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(out.stdout) } else { Err(error(&out.stderr)) }
}

/// Si la dirección existe, sin descargarla.
pub fn exists(url: &str) -> bool {
    is_url(url)
        && curl(15, 64 << 20)
            .args(["--head", "--globoff", "-o", "/dev/null", "--", url])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// Descarga a un archivo, que solo aparece si llega entero. Con `If-Modified-Since` del que ya
/// hubiera: `false` si no ha cambiado.
pub fn download(url: &str, to: &Path, timeout_secs: u32) -> Result<bool, String> {
    if !is_url(url) {
        return Err(format!("dirección no válida: {url}"));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = to.with_extension(format!("part{}", std::process::id()));
    let mut c = curl(timeout_secs, 512 << 20);
    if to.exists() {
        c.arg("-z").arg(to);
    }
    let out = c.args(["--globoff", "-R", "-o"]).arg(&part).args(["--", url]).output().map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(error(&out.stderr));
    }
    if std::fs::metadata(&part).map_or(0, |m| m.len()) == 0 {
        let _ = std::fs::remove_file(&part);
        return if to.exists() { Ok(false) } else { Err("respuesta vacía".into()) };
    }
    std::fs::rename(&part, to).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Descarga varias a la vez por la misma conexión. Las que fallan no dejan archivo.
pub fn download_all(files: &[(String, std::path::PathBuf)]) {
    let mut c = curl(40, 32 << 20);
    c.args(["-Z", "--parallel-max", "8", "--globoff", "--remove-on-error"]);
    let mut any = false;
    for (url, to) in files.iter().filter(|(url, _)| is_url(url)) {
        if let Some(dir) = to.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        c.arg("-o").arg(to.with_extension("part")).arg("--url").arg(url);
        any = true;
    }
    if !any {
        return;
    }
    let _ = c.stderr(Stdio::null()).status();
    for (_, to) in files {
        let part = to.with_extension("part");
        if std::fs::metadata(&part).is_ok_and(|m| m.len() > 0) {
            let _ = std::fs::rename(&part, to);
        } else {
            let _ = std::fs::remove_file(&part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_url;

    #[test]
    fn only_clean_https_addresses() {
        assert!(is_url("https://dl.flathub.org/repo/flathub.flatpakrepo"));
        for bad in ["http://a.org/x", "file:///etc/passwd", "https://", "https:///x", "-o/etc/x", "https://a.org/x y", "https://a.org/\nx"] {
            assert!(!is_url(bad), "{bad}");
        }
    }
}
