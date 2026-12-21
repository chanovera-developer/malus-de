//! Motor local de historial y autosugerencias fantasma (*fish-style*) con filtro de privacidad.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ENTRIES: usize = 8_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub cmd: String,
    pub cwd: String,
    pub ts: u64,
    pub count: u32,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryStore {
    entries: Vec<HistoryEntry>,
    path: Option<PathBuf>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Comprueba si un comando parece contener secretos o credenciales para excluirlo del historial.
pub fn is_sensitive_command(cmd: &str) -> bool {
    let upper = cmd.to_ascii_uppercase();
    const PATTERNS: &[&str] = &[
        "PASSWORD=",
        "PASSWD=",
        "SECRET=",
        "TOKEN=",
        "API_KEY=",
        "AWS_SECRET",
        "AUTHORIZATION:",
        "BEARER ",
        "--PASSWORD ",
        "--TOKEN ",
        "GH_TOKEN=",
    ];
    PATTERNS.iter().any(|p| upper.contains(p))
}

impl HistoryStore {
    /// Ruta del historial persistente bajo `XDG_DATA_HOME` o `$HOME/.local/share`;
    /// nunca recurre a `/tmp` compartido (ADR 0024, B8).
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".local/share"))
            })?;
        Some(base.join("malus-de").join("terminal-history.jsonl"))
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn load_default() -> Self {
        let mut store = match Self::default_path() {
            Some(path) => Self::load_from(&path),
            None => Self::in_memory(),
        };
        if store.entries.is_empty() {
            store.seed_from_shell_histories();
        }
        store
    }

    pub fn load_from(path: &Path) -> Self {
        let mut by_key: HashMap<(String, String), HistoryEntry> = HashMap::new();
        if let Ok(file) = fs::File::open(path) {
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                if let Ok(entry) = serde_json::from_str::<HistoryEntry>(&line) {
                    if entry.cmd.trim().is_empty() || is_sensitive_command(&entry.cmd) {
                        continue;
                    }
                    let key = (entry.cmd.clone(), entry.cwd.clone());
                    by_key
                        .entry(key)
                        .and_modify(|e| {
                            e.count = e.count.saturating_add(entry.count.max(1));
                            e.ts = e.ts.max(entry.ts);
                        })
                        .or_insert(entry);
                }
            }
        }
        let mut entries: Vec<HistoryEntry> = by_key.into_values().collect();
        entries.sort_by(|a, b| b.ts.cmp(&a.ts));
        if entries.len() > MAX_ENTRIES {
            entries.truncate(MAX_ENTRIES);
        }
        Self {
            entries,
            path: Some(path.to_path_buf()),
        }
    }

    /// Semilla inicial ligera desde `~/.bash_history`, `~/.zsh_history` y `fish_history`.
    fn seed_from_shell_histories(&mut self) {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let mut imported: Vec<String> = Vec::new();
        for rel in [".bash_history", ".zsh_history", ".local/share/fish/fish_history"] {
            let p = home.join(rel);
            let Ok(bytes) = fs::read(&p) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            for line in text.lines() {
                let parsed = if rel.ends_with("zsh_history") {
                    line.strip_prefix(": ")
                        .and_then(|rest| rest.split_once(';').map(|(_, c)| c))
                        .unwrap_or(line)
                } else if rel.ends_with("fish_history") {
                    match line.strip_prefix("- cmd: ") {
                        Some(c) => c,
                        None => continue,
                    }
                } else {
                    line
                };
                let trimmed = parsed.trim();
                if !trimmed.is_empty() && !trimmed.starts_with('#') && !is_sensitive_command(trimmed)
                {
                    imported.push(trimmed.to_string());
                }
            }
        }
        let base_ts = now_secs().saturating_sub(imported.len() as u64);
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (idx, cmd) in imported.into_iter().enumerate() {
            if let Some(&pos) = seen.get(&cmd) {
                self.entries[pos].count = self.entries[pos].count.saturating_add(1);
                self.entries[pos].ts = base_ts + idx as u64;
            } else {
                seen.insert(cmd.clone(), self.entries.len());
                self.entries.push(HistoryEntry {
                    cmd,
                    cwd: String::new(),
                    ts: base_ts + idx as u64,
                    count: 1,
                });
            }
        }
        self.entries.sort_by(|a, b| b.ts.cmp(&a.ts));
        if self.entries.len() > MAX_ENTRIES {
            self.entries.truncate(MAX_ENTRIES);
        }
    }

    /// Registra un comando ejecutado. Respeta privacidad (`!echo_enabled`, espacio inicial, secretos).
    pub fn record(&mut self, raw_cmd: &str, cwd: &Path, echo_enabled: bool) {
        if !echo_enabled || raw_cmd.starts_with(' ') || raw_cmd.starts_with('\t') {
            return;
        }
        let cmd = raw_cmd.trim();
        if cmd.is_empty() || cmd.len() > 2048 || is_sensitive_command(cmd) {
            return;
        }
        let cwd_str = cwd.to_string_lossy().into_owned();
        let ts = now_secs();

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.cmd == cmd && e.cwd == cwd_str)
        {
            existing.count = existing.count.saturating_add(1);
            existing.ts = ts;
        } else {
            self.entries.push(HistoryEntry {
                cmd: cmd.to_string(),
                cwd: cwd_str.clone(),
                ts,
                count: 1,
            });
            if self.entries.len() > MAX_ENTRIES {
                self.entries.sort_by(|a, b| b.ts.cmp(&a.ts));
                self.entries.truncate(MAX_ENTRIES);
            }
        }

        if let Some(ref path) = self.path {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(path)
            {
                let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
                let entry = HistoryEntry {
                    cmd: cmd.to_string(),
                    cwd: cwd_str,
                    ts,
                    count: 1,
                };
                if let Ok(json) = serde_json::to_string(&entry) {
                    let _ = writeln!(file, "{json}");
                }
            }
        }
    }

    /// Devuelve sugerencias ordenadas por relevancia para el prefijo escrito en la carpeta `cwd`.
    pub fn suggest(&self, prefix: &str, cwd: &Path, limit: usize) -> Vec<String> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        let cwd_str = cwd.to_string_lossy();
        let now = now_secs().max(1);

        let mut scored: Vec<(f64, &str)> = Vec::new();
        for e in &self.entries {
            if !e.cmd.starts_with(prefix) || e.cmd.len() <= prefix.len() {
                continue;
            }
            let dir_bonus = if !cwd_str.is_empty() && e.cwd == cwd_str {
                500.0
            } else if !e.cwd.is_empty()
                && !cwd_str.is_empty()
                && (cwd_str.starts_with(&e.cwd) || e.cwd.starts_with(cwd_str.as_ref()))
            {
                180.0
            } else {
                0.0
            };
            let freq_score = ((e.count as f64) + 1.0).log2() * 42.0;
            let age_hours = now.saturating_sub(e.ts) as f64 / 3600.0;
            let recency_score = 120.0 / (1.0 + age_hours / 24.0);
            scored.push((dir_bonus + freq_score + recency_score, e.cmd.as_str()));
        }

        scored.sort_by(|a, b| b.0.total_cmp(&a.0));

        let mut out = Vec::with_capacity(limit);
        let mut seen = HashSet::new();
        for (_, cmd) in scored {
            if seen.insert(cmd) {
                out.push(cmd.to_string());
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// Calcula el sufijo fantasma a pintar después del cursor (`full_suggestion[prefix.len()..]`).
    pub fn ghost_suffix<'a>(prefix: &str, full_suggestion: &'a str) -> Option<&'a str> {
        full_suggestion
            .strip_prefix(prefix)
            .filter(|s| !s.is_empty())
    }

    /// Devuelve el fragmento correspondiente a aceptar la siguiente palabra (`⌥→`).
    pub fn next_word_fragment<'a>(prefix: &str, full_suggestion: &'a str) -> Option<&'a str> {
        let rest = Self::ghost_suffix(prefix, full_suggestion)?;
        let mut end = 0usize;
        let mut seen_non_ws = false;
        for (idx, ch) in rest.char_indices() {
            if ch.is_whitespace() || ch == '/' {
                if seen_non_ws {
                    end = if ch == '/' { idx + ch.len_utf8() } else { idx };
                    break;
                }
            } else {
                seen_non_ws = true;
            }
            end = idx + ch.len_utf8();
        }
        let slice = &rest[..end];
        if slice.is_empty() {
            None
        } else {
            Some(slice)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prioritizes_same_cwd_and_filters_secrets() {
        let mut store = HistoryStore::in_memory();
        let proj = Path::new("/home/dev/malus-de");
        let other = Path::new("/home/dev/other");

        store.record("cargo build --release -p malus-de-compositor", proj, true);
        store.record("cargo test --workspace", other, true);
        store.record("cargo test --workspace", other, true);
        store.record("cargo test --workspace", other, true);
        // Secretos y prompts con ECHO=off jamás se guardan
        store.record("cargo publish --token secret123", proj, true);
        store.record("API_KEY=xyz cargo run", proj, true);
        store.record("cargo secret-pass", proj, false);
        store.record(" cargo hidden-space", proj, true);

        let suggestions = store.suggest("cargo ", proj, 5);
        assert_eq!(suggestions[0], "cargo build --release -p malus-de-compositor");
        assert_eq!(suggestions[1], "cargo test --workspace");
        assert_eq!(suggestions.len(), 2);
    }

    #[test]
    fn extracts_next_word_fragment_for_alt_right() {
        assert_eq!(
            HistoryStore::next_word_fragment("git ", "git commit -m \"hola\""),
            Some("commit")
        );
        assert_eq!(
            HistoryStore::next_word_fragment("cd ", "cd src/app/window.rs"),
            Some("src/")
        );
    }
}
