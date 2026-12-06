#!/usr/bin/env python3
import os
import re
import sys
from pathlib import Path


USER_DIRS = (
    ("XDG_DESKTOP_DIR", ("Desktop", "Escritorio")),
    ("XDG_DOWNLOAD_DIR", ("Downloads", "Descargas")),
    ("XDG_TEMPLATES_DIR", ("Templates", "Plantillas")),
    ("XDG_PUBLICSHARE_DIR", ("Public", "Público")),
    ("XDG_DOCUMENTS_DIR", ("Documents", "Documentos")),
    ("XDG_MUSIC_DIR", ("Music", "Música")),
    ("XDG_PICTURES_DIR", ("Pictures", "Imágenes")),
    ("XDG_VIDEOS_DIR", ("Videos", "Vídeos")),
)


def resolve_language(preference, environ=os.environ):
    if preference.lower() in ("es", "en"):
        return preference.lower()
    for key in ("LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"):
        value = environ.get(key, "").split(":", 1)[0].lower()
        if value:
            return "es" if value.startswith("es") else "en"
    return "en"


def user_dir_path(value, home):
    if value.startswith("$HOME/"):
        return home / value[len("$HOME/") :]
    path = Path(value)
    if path.is_absolute():
        return path
    return None


def update_user_dirs(config_file, home, language):
    config_file = Path(config_file)
    home = Path(home).expanduser().absolute()
    config_file.parent.mkdir(parents=True, exist_ok=True)
    try:
        lines = config_file.read_text(encoding="utf-8").splitlines()
    except FileNotFoundError:
        lines = []

    updated_lines = list(lines)
    output_paths = []
    for key, names in USER_DIRS:
        target_name = names[1] if language == "es" else names[0]
        pattern = re.compile(rf"^{re.escape(key)}=\"(.*)\"$")
        line_index = next(
            (i for i, line in enumerate(updated_lines) if pattern.match(line)),
            None,
        )
        if line_index is None:
            updated_lines.append(f'{key}="$HOME/{target_name}"')
            current_path = home / target_name
        else:
            match = pattern.match(updated_lines[line_index])
            value = match.group(1)
            current_path = user_dir_path(value, home)
            if current_path is None:
                continue

            if current_path.parent == home and current_path.name in names:
                target_path = home / target_name
                if current_path.name != target_name:
                    if current_path.is_dir() and not current_path.is_symlink():
                        if not target_path.exists():
                            current_path.rename(target_path)
                            current_path = target_path
                    elif not current_path.exists():
                        current_path = target_path

                    if current_path == target_path:
                        updated_lines[line_index] = f'{key}="$HOME/{target_name}"'

        if not current_path.is_dir():
            current_path.mkdir(parents=True, exist_ok=True)
        output_paths.append(str(current_path))

    if updated_lines != lines:
        config_file.write_text("\n".join(updated_lines) + "\n", encoding="utf-8")
    return output_paths


def main():
    if len(sys.argv) != 2:
        print("Usage: malus-user-dirs <system|es|en>", file=sys.stderr)
        return 2
    preference = sys.argv[1]
    language = resolve_language(preference)
    config_home = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config"))
    if config_home.name != "malus-de":
        config_home = config_home / "malus-de"
    config_file = config_home / "user-dirs.dirs"
    for path in update_user_dirs(config_file, Path.home(), language):
        print(path)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
