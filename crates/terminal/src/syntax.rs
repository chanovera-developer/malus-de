//! Resaltado de sintaxis en tiempo real para la línea de comando activa.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    ValidCommand,
    InvalidCommand,
    Flag,
    StringLiteral,
    Variable,
    Operator,
    Comment,
    ExistingPath,
    Plain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxSpan {
    /// Índice de carácter (columna Unicode) de inicio inclusivo dentro de la línea de entrada.
    pub start_char: usize,
    /// Índice de carácter (columna Unicode) de fin exclusivo.
    pub end_char: usize,
    pub kind: TokenKind,
}

pub trait CommandResolver {
    fn command_exists(&self, cmd: &str, cwd: &Path) -> bool;
    fn path_exists(&self, token: &str, cwd: &Path) -> bool;
}

const SHELL_BUILTINS: &[&str] = &[
    ".", ":", "[", "alias", "bg", "bind", "break", "builtin", "case", "cd", "command", "compgen",
    "complete", "continue", "declare", "dirs", "disown", "do", "done", "echo", "elif", "else",
    "enable", "esac", "eval", "exec", "exit", "export", "false", "fc", "fg", "fi", "for",
    "function", "getopts", "hash", "help", "history", "if", "in", "jobs", "kill", "let", "local",
    "logout", "mapfile", "popd", "printf", "pushd", "pwd", "read", "readonly", "return", "select",
    "set", "shift", "shopt", "source", "suspend", "test", "then", "time", "times", "trap", "true",
    "type", "typeset", "ulimit", "umask", "unalias", "unset", "until", "wait", "while",
];

const COMMAND_PREFIX_WRAPPERS: &[&str] = &[
    "sudo", "doas", "env", "time", "nice", "nohup", "exec", "command", "builtin", "watch", "strace",
];

/// Resolutor con caché en memoria del `$PATH` (evita golpear disco en cada pulsación).
pub struct SystemCommandResolver {
    path_bins: Mutex<(Instant, HashSet<String>)>,
    path_cache: Mutex<HashMap<(String, String), (Instant, bool)>>,
}

impl Default for SystemCommandResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemCommandResolver {
    pub fn new() -> Self {
        Self {
            path_bins: Mutex::new((Instant::now() - Duration::from_secs(600), HashSet::new())),
            path_cache: Mutex::new(HashMap::new()),
        }
    }

    fn refresh_path_bins_if_needed(&self, cmd: &str) -> bool {
        let Ok(mut guard) = self.path_bins.lock() else {
            return false;
        };
        if guard.0.elapsed() > Duration::from_secs(30) {
            let mut set = HashSet::new();
            if let Some(paths) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&paths) {
                    if let Ok(entries) = std::fs::read_dir(dir) {
                        for entry in entries.flatten() {
                            if let Some(name) = entry.file_name().to_str() {
                                set.insert(name.to_string());
                            }
                        }
                    }
                }
            }
            guard.0 = Instant::now();
            guard.1 = set;
        }
        guard.1.contains(cmd)
    }
}

fn expand_tilde(token: &str) -> Option<std::path::PathBuf> {
    if token == "~" {
        return std::env::var_os("HOME").map(std::path::PathBuf::from);
    }
    if let Some(rest) = token.strip_prefix("~/") {
        return std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(rest));
    }
    None
}

impl CommandResolver for SystemCommandResolver {
    fn command_exists(&self, cmd: &str, cwd: &Path) -> bool {
        if cmd.is_empty() {
            return false;
        }
        if SHELL_BUILTINS.contains(&cmd) {
            return true;
        }
        if cmd.contains('/') {
            let p = expand_tilde(cmd).unwrap_or_else(|| {
                let pb = Path::new(cmd);
                if pb.is_absolute() {
                    pb.to_path_buf()
                } else {
                    cwd.join(pb)
                }
            });
            return p.is_file();
        }
        self.refresh_path_bins_if_needed(cmd)
    }

    fn path_exists(&self, token: &str, cwd: &Path) -> bool {
        if token.is_empty() || token.starts_with('-') || token.contains("://") {
            return false;
        }
        let key = (cwd.to_string_lossy().into_owned(), token.to_string());
        if let Ok(guard) = self.path_cache.lock() {
            if let Some((at, exists)) = guard.get(&key) {
                if at.elapsed() < Duration::from_secs(4) {
                    return *exists;
                }
            }
        }
        let candidate = expand_tilde(token).unwrap_or_else(|| {
            let pb = Path::new(token);
            if pb.is_absolute() {
                pb.to_path_buf()
            } else {
                cwd.join(pb)
            }
        });
        let exists = candidate.exists();
        if let Ok(mut guard) = self.path_cache.lock() {
            if guard.len() > 256 {
                guard.clear();
            }
            guard.insert(key, (Instant::now(), exists));
        }
        exists
    }
}

fn is_env_assignment(tok: &str) -> bool {
    let Some((lhs, _)) = tok.split_once('=') else {
        return false;
    };
    !lhs.is_empty()
        && lhs
            .chars()
            .enumerate()
            .all(|(i, c)| (i == 0 && (c.is_ascii_alphabetic() || c == '_')) || (i > 0 && (c.is_ascii_alphanumeric() || c == '_')))
}

/// Tokeniza y clasifica la línea de comando activa en rangos de columnas Unicode.
pub fn highlight_command_line(
    line: &str,
    cwd: &Path,
    resolver: &dyn CommandResolver,
) -> Vec<SyntaxSpan> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut spans = Vec::new();
    let mut i = 0usize;
    let mut expect_command = true;

    while i < n {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }

        // Comentario hasta el final de la línea
        if chars[i] == '#' && (i == 0 || chars[i - 1].is_whitespace()) {
            spans.push(SyntaxSpan {
                start_char: i,
                end_char: n,
                kind: TokenKind::Comment,
            });
            break;
        }

        // Operadores y redirecciones
        if matches!(chars[i], '|' | '&' | ';' | '>' | '<') {
            let start = i;
            if i + 1 < n
                && ((chars[i] == '|' && chars[i + 1] == '|')
                    || (chars[i] == '&' && chars[i + 1] == '&')
                    || (chars[i] == '>' && (chars[i + 1] == '>' || chars[i + 1] == '&'))
                    || (chars[i] == '<' && chars[i + 1] == '<'))
            {
                i += 2;
            } else {
                i += 1;
            }
            let op_char = chars[start];
            spans.push(SyntaxSpan {
                start_char: start,
                end_char: i,
                kind: TokenKind::Operator,
            });
            if matches!(op_char, '|' | '&' | ';') {
                expect_command = true;
            }
            continue;
        }

        // Cadenas entrecomilladas
        if chars[i] == '\'' || chars[i] == '"' {
            let quote = chars[i];
            let start = i;
            i += 1;
            while i < n {
                if quote == '"' && chars[i] == '\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            spans.push(SyntaxSpan {
                start_char: start,
                end_char: i,
                kind: TokenKind::StringLiteral,
            });
            expect_command = false;
            continue;
        }

        // Palabra / argumento / variable / comando
        let start = i;
        while i < n && !chars[i].is_whitespace() && !matches!(chars[i], '|' | '&' | ';' | '>' | '<')
        {
            if chars[i] == '\\' && i + 1 < n {
                i += 2;
                continue;
            }
            if chars[i] == '\'' || chars[i] == '"' {
                break;
            }
            i += 1;
        }
        let token: String = chars[start..i].iter().collect();

        let kind = if token.starts_with('$') {
            TokenKind::Variable
        } else if expect_command {
            if is_env_assignment(&token) {
                TokenKind::Variable
            } else if resolver.command_exists(&token, cwd) {
                let keep_expecting = COMMAND_PREFIX_WRAPPERS.contains(&token.as_str());
                expect_command = keep_expecting;
                TokenKind::ValidCommand
            } else {
                expect_command = false;
                TokenKind::InvalidCommand
            }
        } else if token.starts_with('-') {
            TokenKind::Flag
        } else if resolver.path_exists(&token, cwd) {
            TokenKind::ExistingPath
        } else {
            TokenKind::Plain
        };

        spans.push(SyntaxSpan {
            start_char: start,
            end_char: i,
            kind,
        });
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockResolver;
    impl CommandResolver for MockResolver {
        fn command_exists(&self, cmd: &str, _cwd: &Path) -> bool {
            matches!(cmd, "sudo" | "cargo" | "git" | "grep")
        }
        fn path_exists(&self, token: &str, _cwd: &Path) -> bool {
            token == "Cargo.toml"
        }
    }

    #[test]
    fn highlights_commands_wrappers_flags_strings_pipes_and_paths() {
        let spans = highlight_command_line(
            "RUST_LOG=info sudo cargo test --release \"foo\" Cargo.toml | bogus_cmd $HOME # fin",
            Path::new("/tmp"),
            &MockResolver,
        );
        let kinds: Vec<TokenKind> = spans.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Variable,       // RUST_LOG=info
                TokenKind::ValidCommand,   // sudo
                TokenKind::ValidCommand,   // cargo
                TokenKind::Plain,          // test
                TokenKind::Flag,           // --release
                TokenKind::StringLiteral,  // "foo"
                TokenKind::ExistingPath,   // Cargo.toml
                TokenKind::Operator,       // |
                TokenKind::InvalidCommand, // bogus_cmd
                TokenKind::Variable,       // $HOME
                TokenKind::Comment,        // # fin
            ]
        );
    }
}
