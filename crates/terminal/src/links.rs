//! Detección de enlaces interactivos (`⌘+clic`): URLs, rutas locales y `archivo:línea:col`.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    FilePath {
        path: PathBuf,
        line: Option<u32>,
        col: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedLink {
    pub start_col: usize,
    pub end_col: usize,
    pub target: LinkTarget,
}

fn trim_trailing_punct(s: &str) -> &str {
    s.trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | ']' | '}' | '\'' | '"'))
}

fn parse_file_location(token: &str) -> (&str, Option<u32>, Option<u32>) {
    let parts: Vec<&str> = token.rsplitn(3, ':').collect();
    if parts.len() == 3 {
        if let (Ok(col), Ok(line)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>()) {
            return (parts[2], Some(line), Some(col));
        }
    }
    if parts.len() >= 2 {
        if let Ok(line) = parts[0].parse::<u32>() {
            let prefix = &token[..token.len() - parts[0].len() - 1];
            return (prefix, Some(line), None);
        }
    }
    (token, None, None)
}

/// Busca el enlace (URL o archivo existente relativo a `cwd`) bajo la columna `col` de una fila.
pub fn detect_link_at(row_text: &str, col: usize, cwd: &Path) -> Option<DetectedLink> {
    let chars: Vec<char> = row_text.chars().collect();
    if col >= chars.len() || chars[col].is_whitespace() {
        return None;
    }

    let is_sep = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | '[' | '{');
    let mut start = col;
    while start > 0 && !is_sep(chars[start - 1]) {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && !is_sep(chars[end]) {
        end += 1;
    }

    let raw: String = chars[start..end].iter().collect();
    let clean = trim_trailing_punct(&raw);
    if clean.is_empty() {
        return None;
    }
    let clean_len = clean.chars().count();
    let end_col = start + clean_len;
    if col >= end_col {
        return None;
    }

    if clean.starts_with("https://") || clean.starts_with("http://") {
        return Some(DetectedLink {
            start_col: start,
            end_col,
            target: LinkTarget::Url(clean.to_string()),
        });
    }

    let (path_str, line, column) = parse_file_location(clean);
    if path_str.is_empty() || path_str.starts_with('-') {
        return None;
    }
    let resolved = if let Some(rest) = path_str.strip_prefix("~/") {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(rest))
            .unwrap_or_else(|| PathBuf::from(path_str))
    } else {
        let p = Path::new(path_str);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            cwd.join(p)
        }
    };

    if resolved.exists() {
        Some(DetectedLink {
            start_col: start,
            end_col,
            target: LinkTarget::FilePath {
                path: resolved,
                line,
                col: column,
            },
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_urls_and_compiler_file_line_col() {
        let row = "Ver https://malus-de.org/docs. y error en Cargo.toml:12:4";
        let url = detect_link_at(row, 10, Path::new("/tmp")).unwrap();
        assert_eq!(
            url.target,
            LinkTarget::Url("https://malus-de.org/docs".to_string())
        );

        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let file = detect_link_at(row, 45, repo).unwrap();
        assert_eq!(
            file.target,
            LinkTarget::FilePath {
                path: repo.join("Cargo.toml"),
                line: Some(12),
                col: Some(4),
            }
        );
    }
}
