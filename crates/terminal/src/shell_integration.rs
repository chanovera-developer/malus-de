//! Integración ligera de shell (`OSC 7` + `OSC 133`) para `bash` y `zsh` sin tocar los
//! archivos de configuración del usuario (`~/.bashrc` / `~/.zshrc`).

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub struct ShellLaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub extra_env: Vec<(String, String)>,
}

fn ensure_private_shell_dir(dir: &Path) -> bool {
    let uid = unsafe { libc::geteuid() };
    if let Some(parent) = dir.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return false,
    }
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_dir() && meta.uid() == uid => {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            true
        }
        _ => false,
    }
}

fn write_private_shell_file(path: &Path, contents: &str) -> bool {
    let uid = unsafe { libc::geteuid() };
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.file_type().is_file() || meta.uid() != uid {
            return false;
        }
    }
    let Ok(mut file) = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
    else {
        return false;
    };
    let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    file.write_all(contents.as_bytes()).is_ok()
}

/// Directorio privado (`0700`, propiedad del usuario actual) para los scripts de shell;
/// nunca usa `/tmp` compartido (ADR 0024, M13).
fn runtime_shell_dir() -> Option<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        if fs::symlink_metadata(&runtime).is_ok_and(|m| m.file_type().is_dir() && m.uid() == uid) {
            let dir = runtime.join("malus-terminal-shell");
            if ensure_private_shell_dir(&dir) {
                return Some(dir);
            }
        }
    }
    if let Some(cache) = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        let dir = cache.join("malus-de").join("terminal-shell");
        if ensure_private_shell_dir(&dir) {
            return Some(dir);
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        let dir = home.join(".cache").join("malus-de").join("terminal-shell");
        if ensure_private_shell_dir(&dir) {
            return Some(dir);
        }
    }
    None
}

const BASH_RC_WRAPPER: &str = r#"# Malus DE Terminal — integración ligera OSC 7 / OSC 133 (no modifica ~/.bashrc)
if [ -r /etc/profile ]; then
    . /etc/profile
fi
if [ -r "$HOME/.bash_profile" ]; then
    . "$HOME/.bash_profile"
elif [ -r "$HOME/.bash_login" ]; then
    . "$HOME/.bash_login"
elif [ -r "$HOME/.profile" ]; then
    . "$HOME/.profile"
fi
if [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi

__malus_osc7() {
    printf '\033]7;file://%s%s\007' "${HOSTNAME:-localhost}" "$PWD"
}
__malus_cmd_running=0
__malus_preexec() {
    if [ "${__malus_cmd_running:-0}" = "0" ] && [ "${BASH_COMMAND:-}" != "__malus_precmd" ]; then
        __malus_cmd_running=1
        printf '\033]133;C\007'
    fi
}
__malus_precmd() {
    local rc=$?
    if [ "${__malus_cmd_running:-0}" = "1" ]; then
        printf '\033]133;D;%d\007' "$rc"
        __malus_cmd_running=0
    fi
    __malus_osc7
    printf '\033]133;A\007'
}

case "${PS1:-}" in
    *"133;B"*) ;;
    *) PS1="${PS1}\[\033]133;B\007\]" ;;
esac

if [[ -z "${PROMPT_COMMAND:-}" ]]; then
    PROMPT_COMMAND="__malus_precmd"
elif [[ "$PROMPT_COMMAND" != *"__malus_precmd"* ]]; then
    PROMPT_COMMAND="__malus_precmd;${PROMPT_COMMAND}"
fi
trap '__malus_preexec' DEBUG
"#;

const ZSH_RC_WRAPPER: &str = r#"# Malus DE Terminal — integración ligera OSC 7 / OSC 133 (no modifica ~/.zshrc)
if [ -n "${MALUS_ORIG_ZDOTDIR:-}" ]; then
    ZDOTDIR="$MALUS_ORIG_ZDOTDIR"
else
    unset ZDOTDIR
fi
if [ -r "${ZDOTDIR:-$HOME}/.zshenv" ]; then . "${ZDOTDIR:-$HOME}/.zshenv"; fi
if [ -r "${ZDOTDIR:-$HOME}/.zprofile" ]; then . "${ZDOTDIR:-$HOME}/.zprofile"; fi
if [ -r "${ZDOTDIR:-$HOME}/.zshrc" ]; then . "${ZDOTDIR:-$HOME}/.zshrc"; fi

__malus_precmd() {
    local rc=$?
    if [ "${__malus_cmd_running:-0}" = "1" ]; then
        printf '\033]133;D;%d\007' "$rc"
        __malus_cmd_running=0
    fi
    printf '\033]7;file://%s%s\007' "${HOST:-localhost}" "$PWD"
    printf '\033]133;A\007'
}
__malus_preexec() {
    __malus_cmd_running=1
    printf '\033]133;C\007'
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd __malus_precmd
add-zsh-hook preexec __malus_preexec
if [[ "$PROMPT" != *"133;B"* ]]; then
    PROMPT="${PROMPT}%{\033]133;B\007%}"
fi
"#;

/// Prepara los argumentos de lanzamiento del shell del usuario con hooks seguros `OSC 7` / `OSC 133`.
pub fn build_shell_launch_spec() -> ShellLaunchSpec {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string());
    let base_name = std::path::Path::new(&shell)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("bash");

    if let Some(dir) = runtime_shell_dir() {
        match base_name {
            "bash" => {
                let rc = dir.join("bashrc");
                if write_private_shell_file(&rc, BASH_RC_WRAPPER) {
                    return ShellLaunchSpec {
                        program: shell,
                        args: vec!["--rcfile".into(), rc.to_string_lossy().into_owned(), "-i".into()],
                        extra_env: Vec::new(),
                    };
                }
            }
            "zsh" => {
                let zdir = dir.join("zsh");
                if ensure_private_shell_dir(&zdir)
                    && write_private_shell_file(&zdir.join(".zshrc"), ZSH_RC_WRAPPER)
                {
                    let mut extra = vec![("ZDOTDIR".into(), zdir.to_string_lossy().into_owned())];
                    if let Ok(orig) = std::env::var("ZDOTDIR") {
                        extra.push(("MALUS_ORIG_ZDOTDIR".into(), orig));
                    }
                    return ShellLaunchSpec {
                        program: shell,
                        args: vec!["-i".into()],
                        extra_env: extra,
                    };
                }
            }
            _ => {}
        }
    }

    ShellLaunchSpec {
        program: shell,
        args: vec!["-i".into()],
        extra_env: Vec::new(),
    }
}
