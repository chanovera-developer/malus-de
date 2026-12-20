//! Integración ligera de shell (`OSC 7` + `OSC 133`) para `bash` y `zsh` sin tocar los
//! archivos de configuración del usuario (`~/.bashrc` / `~/.zshrc`).

use std::fs;
use std::path::PathBuf;

pub struct ShellLaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub extra_env: Vec<(String, String)>,
}

fn runtime_shell_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("malus-terminal-shell")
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

    let dir = runtime_shell_dir();
    if fs::create_dir_all(&dir).is_ok() {
        match base_name {
            "bash" => {
                let rc = dir.join("bashrc");
                if fs::write(&rc, BASH_RC_WRAPPER).is_ok() {
                    return ShellLaunchSpec {
                        program: shell,
                        args: vec!["--rcfile".into(), rc.to_string_lossy().into_owned(), "-i".into()],
                        extra_env: Vec::new(),
                    };
                }
            }
            "zsh" => {
                let zdir = dir.join("zsh");
                if fs::create_dir_all(&zdir).is_ok()
                    && fs::write(zdir.join(".zshrc"), ZSH_RC_WRAPPER).is_ok()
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
