#!/usr/bin/env bash
set -e

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [ -d "$DIR/target/release" ] && [ -x "$DIR/target/release/malus-de-compositor" ]; then
    BIN_DIR="$DIR/target/release"
else
    BIN_DIR="$DIR/target/debug"
fi

# Aislar configuración de usuario de GNOME/GTK para Malus DE (macOS: botones a la izquierda)
HOST_XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
export XDG_CONFIG_HOME="$HOME/.config/malus-de"
if [ -f "$XDG_CONFIG_HOME/locale.toml" ]; then
    MALUS_LOCALE_PREF="$(grep -E '^[[:space:]]*language[[:space:]]*=' "$XDG_CONFIG_HOME/locale.toml" 2>/dev/null | head -n 1 | sed -E 's/.*=[[:space:]]*"?([^"[:space:]#]+)"?.*/\1/' || true)"
    case "$MALUS_LOCALE_PREF" in
        es|ES) export LANGUAGE="es" ;;
        en|EN) export LANGUAGE="en" ;;
    esac
fi
export XDG_CURRENT_DESKTOP="Malus:GNOME"
export XDG_SESSION_DESKTOP="malus"
export XDG_SESSION_TYPE="wayland"
export GSETTINGS_BACKEND="keyfile"
export FREETYPE_PROPERTIES="${FREETYPE_PROPERTIES:-truetype:interpreter-version=40 cff:no-stem-darkening=0 autofitter:no-stem-darkening=0}"
export UBUNTU_MENUPROXY=1
export GTK_MODULES="${GTK_MODULES:+$GTK_MODULES:}appmenu-gtk-module"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings" "$XDG_CONFIG_HOME/gtk-3.0" "$XDG_CONFIG_HOME/gtk-4.0"

# Limpiar configuraciones que versiones anteriores pudieron haber filtrado al host GNOME
if [ -f "$HOST_XDG_CONFIG_HOME/gtk-3.0/settings.ini" ] && grep -q "close,minimize,maximize:" "$HOST_XDG_CONFIG_HOME/gtk-3.0/settings.ini" 2>/dev/null; then
    rm -f "$HOST_XDG_CONFIG_HOME/gtk-3.0/settings.ini" 2>/dev/null || true
fi
if [ -f "$HOST_XDG_CONFIG_HOME/gtk-4.0/settings.ini" ] && grep -q "close,minimize,maximize:" "$HOST_XDG_CONFIG_HOME/gtk-4.0/settings.ini" 2>/dev/null; then
    rm -f "$HOST_XDG_CONFIG_HOME/gtk-4.0/settings.ini" 2>/dev/null || true
fi

# Limpiar valores que versiones anteriores filtraron al entorno global de systemd.
if command -v systemctl >/dev/null 2>&1; then
    MANAGER_ENV="$(systemctl --user show-environment 2>/dev/null || true)"
    if grep -Fxq "XDG_CONFIG_HOME=$HOME/.config/malus-de" <<< "$MANAGER_ENV" \
        || grep -Fxq "GSETTINGS_BACKEND=keyfile" <<< "$MANAGER_ENV" \
        || grep -Fxq "GTK_USE_PORTAL=1" <<< "$MANAGER_ENV"; then
        systemctl --user unset-environment XDG_CONFIG_HOME GSETTINGS_BACKEND GTK_USE_PORTAL \
            || echo "⚠️ No se pudieron limpiar variables de configuración heredadas de Malus."
    fi
fi

# Mantener disponibles en Nautilus las carpetas especiales XDG del usuario.
USER_DIRS_FILE="$XDG_CONFIG_HOME/user-dirs.dirs"
HOST_USER_DIRS_FILE="$HOST_XDG_CONFIG_HOME/user-dirs.dirs"
if [ ! -f "$USER_DIRS_FILE" ] && [ -f "$HOST_USER_DIRS_FILE" ]; then
    cp "$HOST_USER_DIRS_FILE" "$USER_DIRS_FILE"
fi
touch "$USER_DIRS_FILE"

USER_DIR_PATHS=()

ensure_user_dir() {
    key="$1"
    default_dir="$2"
    path="$(sed -n "s/^${key}=\"\\(.*\\)\"$/\\1/p" "$USER_DIRS_FILE" | head -n 1)"
    if [ -z "$path" ]; then
        printf '%s="$HOME/%s"\n' "$key" "$default_dir" >> "$USER_DIRS_FILE"
        path="$HOME/$default_dir"
    else
        case "$path" in
            '$HOME/'*) path="$HOME/${path#\$HOME/}" ;;
            /*) ;;
            *) return 0 ;;
        esac
    fi
    mkdir -p "$path"
    USER_DIR_PATHS+=("$path")
}

ensure_user_dir XDG_DESKTOP_DIR Escritorio
ensure_user_dir XDG_DOWNLOAD_DIR Downloads
ensure_user_dir XDG_TEMPLATES_DIR Templates
ensure_user_dir XDG_PUBLICSHARE_DIR Public
ensure_user_dir XDG_DOCUMENTS_DIR Documents
ensure_user_dir XDG_MUSIC_DIR Music
ensure_user_dir XDG_PICTURES_DIR Pictures
ensure_user_dir XDG_VIDEOS_DIR Videos

# TODO: Revisar por qué Nautilus no muestra sus ubicaciones nativas en la sidebar,
# más allá de los marcadores importados o añadidos aquí.
# Nautilus separa los marcadores de sus ubicaciones nativas; mantener las carpetas XDG visibles allí.
python3 - "$XDG_CONFIG_HOME/gtk-3.0/bookmarks" "$XDG_CONFIG_HOME/gtk-4.0/bookmarks" \
    "$HOST_XDG_CONFIG_HOME/gtk-3.0/bookmarks" "$XDG_CONFIG_HOME/gtk-3.0/.gnome-bookmarks-imported" \
    "${USER_DIR_PATHS[@]}" <<'PY'
import os
import sys
from pathlib import Path

bookmark_files = sys.argv[1:3]
host_bookmark_file = Path(sys.argv[3])
import_marker = Path(sys.argv[4])
user_dirs = {
    Path(os.path.abspath(user_dir)).as_uri(): Path(user_dir).name
    for user_dir in sys.argv[5:]
}

try:
    host_lines = host_bookmark_file.read_text(encoding="utf-8").splitlines()
except FileNotFoundError:
    host_lines = None
import_host_bookmarks = not import_marker.exists() and host_lines is not None

for bookmark_file in bookmark_files:
    path = Path(bookmark_file)
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except FileNotFoundError:
        lines = []

    needs_write = False
    if import_host_bookmarks:
        existing_uris = {line.split(maxsplit=1)[0] for line in lines if line.split(maxsplit=1)}
        for line in host_lines:
            parts = line.split(maxsplit=1)
            if parts and parts[0] not in existing_uris:
                lines.append(line)
                existing_uris.add(parts[0])
                needs_write = True

    updated_lines = []
    seen_user_dirs = set()
    for line in lines:
        parts = line.split(maxsplit=1)
        uri = parts[0] if parts else ""
        if uri in user_dirs:
            if uri in seen_user_dirs:
                continue
            seen_user_dirs.add(uri)
            if len(parts) == 1:
                line = f"{uri} {user_dirs[uri]}"
        updated_lines.append(line)

    for uri, label in user_dirs.items():
        if uri not in seen_user_dirs:
            updated_lines.append(f"{uri} {label}")

    if needs_write or updated_lines != lines:
        path.write_text("\n".join(updated_lines) + "\n", encoding="utf-8")

if import_host_bookmarks:
    import_marker.touch()
PY

MALUS_BUTTON_LAYOUT="close,minimize,maximize:"
if grep -Eq '^[[:space:]]*window_buttons_right[[:space:]]*=[[:space:]]*true' "$XDG_CONFIG_HOME/appearance-settings.toml" 2>/dev/null; then
    MALUS_BUTTON_LAYOUT=":minimize,maximize,close"
fi

if [ ! -f "$XDG_CONFIG_HOME/glib-2.0/settings/keyfile" ]; then
cat << EOF > "$XDG_CONFIG_HOME/glib-2.0/settings/keyfile"
[org/gnome/desktop/wm/preferences]
button-layout='$MALUS_BUTTON_LAYOUT'

[org/gnome/desktop/interface]
color-scheme='prefer-light'
cursor-theme='macOS'
cursor-size=24
document-font-name='Inter 11'
font-antialiasing='grayscale'
font-hinting='slight'
font-name='Inter 11'
font-rendering='manual'
font-rgba-order='rgb'
gtk-theme='Adwaita'
icon-theme='Malus'

[org/gnome/settings-daemon/plugins/xsettings]
overrides={'Gtk/ShellShowsAppMenu': <1>, 'Gtk/ShellShowsMenubar': <1>}
EOF
fi

# Aplicar y asegurar el diseño configurado de botones en el keyfile aislado de Malus DE
gsettings set org.gnome.desktop.wm.preferences button-layout "$MALUS_BUTTON_LAYOUT" || true

# Nautilus usa esta configuración aislada para montar medios extraíbles.
if ! gsettings set org.gnome.desktop.media-handling automount true; then
    echo "No se pudo activar el automontaje de medios en la configuración de Malus DE." >&2
    exit 1
fi
if ! gsettings set org.gnome.desktop.media-handling automount-open false; then
    echo "No se pudo desactivar la apertura automática de ventanas para medios montados." >&2
    exit 1
fi

# Asegurar que los temas de iconos integrados (Malus + Phosphor + Colloid) estén disponibles en el entorno del usuario
mkdir -p "$HOME/.local/share/icons" "$HOME/.icons"
for icon_theme in "Colloid-Light" "Colloid-Dark" "Malus" "Malus-Dark"; do
    if [ -f "$DIR/assets/icons/$icon_theme/index.theme" ]; then
        if [ ! -f "$HOME/.local/share/icons/$icon_theme/index.theme" ]; then
            cp -a "$DIR/assets/icons/$icon_theme" "$HOME/.local/share/icons/" 2>/dev/null || true
            if command -v gtk-update-icon-cache >/dev/null 2>&1; then
                gtk-update-icon-cache -f -t "$HOME/.local/share/icons/$icon_theme" 2>/dev/null || true
            fi
        elif [ "$icon_theme" = "Malus" ] || [ "$icon_theme" = "Malus-Dark" ]; then
            rm -rf "$HOME/.local/share/icons/$icon_theme"
            cp -a "$DIR/assets/icons/$icon_theme" "$HOME/.local/share/icons/" 2>/dev/null || true
            if command -v gtk-update-icon-cache >/dev/null 2>&1; then
                gtk-update-icon-cache -f -t "$HOME/.local/share/icons/$icon_theme" 2>/dev/null || true
            fi
        fi
    fi
done

# Asegurar que el tema de cursores macOS integrado esté disponible en el entorno del usuario
mkdir -p "$HOME/.local/share/icons" "$HOME/.icons"
for variant in "macOS" "macOS-White"; do
    if [ -d "$DIR/assets/cursors/$variant/cursors" ]; then
        if [ ! -d "$HOME/.local/share/icons/$variant/cursors" ]; then
            cp -Rf "$DIR/assets/cursors/$variant" "$HOME/.local/share/icons/" 2>/dev/null || true
        else
            cp -f "$DIR/assets/cursors/$variant/index.theme" "$DIR/assets/cursors/$variant/cursor.theme" "$HOME/.local/share/icons/$variant/" 2>/dev/null || true
        fi
        if [ ! -d "$HOME/.icons/$variant/cursors" ]; then
            cp -Rf "$DIR/assets/cursors/$variant" "$HOME/.icons/" 2>/dev/null || true
        else
            cp -f "$DIR/assets/cursors/$variant/index.theme" "$DIR/assets/cursors/$variant/cursor.theme" "$HOME/.icons/$variant/" 2>/dev/null || true
        fi
    fi
done

CURSOR_THEME="$(gsettings get org.gnome.desktop.interface cursor-theme 2>/dev/null | sed "s/^'//; s/'$//")" || CURSOR_THEME=""
CURSOR_SIZE="$(gsettings get org.gnome.desktop.interface cursor-size 2>/dev/null)" || CURSOR_SIZE=""
if [ -z "$CURSOR_THEME" ] || [ "$CURSOR_THEME" = "Adwaita" ] || [ "$CURSOR_THEME" = "default" ]; then
    CURSOR_THEME="macOS"
    gsettings set org.gnome.desktop.interface cursor-theme "macOS" 2>/dev/null || true
fi
case "$CURSOR_SIZE" in
    ''|*[!0-9]*) CURSOR_SIZE=24 ;;
esac
export XCURSOR_PATH="$HOME/.local/share/icons:$HOME/.icons:$DIR/assets/cursors:/usr/local/share/malus-de/cursors:/usr/share/icons${XCURSOR_PATH:+:$XCURSOR_PATH}"
export XCURSOR_THEME="$CURSOR_THEME"
export XCURSOR_SIZE="$CURSOR_SIZE"

if [ ! -f "$XDG_CONFIG_HOME/gtk-3.0/settings.ini" ]; then
cat << EOF > "$XDG_CONFIG_HOME/gtk-3.0/settings.ini"
[Settings]
gtk-decoration-layout=$MALUS_BUTTON_LAYOUT
gtk-application-prefer-dark-theme=0
gtk-cursor-theme-name=$CURSOR_THEME
gtk-cursor-theme-size=$CURSOR_SIZE
gtk-font-name=Inter 11
gtk-theme-name=Adwaita
EOF
else
    sed -i "s/^gtk-cursor-theme-name=.*/gtk-cursor-theme-name=$CURSOR_THEME/" "$XDG_CONFIG_HOME/gtk-3.0/settings.ini" 2>/dev/null || true
    sed -i "s/^gtk-decoration-layout=.*/gtk-decoration-layout=$MALUS_BUTTON_LAYOUT/" "$XDG_CONFIG_HOME/gtk-3.0/settings.ini" 2>/dev/null || true
fi

if [ ! -f "$XDG_CONFIG_HOME/gtk-4.0/settings.ini" ]; then
cat << EOF > "$XDG_CONFIG_HOME/gtk-4.0/settings.ini"
[Settings]
gtk-decoration-layout=$MALUS_BUTTON_LAYOUT
gtk-application-prefer-dark-theme=0
gtk-cursor-theme-name=$CURSOR_THEME
gtk-cursor-theme-size=$CURSOR_SIZE
gtk-font-name=Inter 11
gtk-theme-name=Adwaita
EOF
else
    sed -i "s/^gtk-cursor-theme-name=.*/gtk-cursor-theme-name=$CURSOR_THEME/" "$XDG_CONFIG_HOME/gtk-4.0/settings.ini" 2>/dev/null || true
    sed -i "s/^gtk-decoration-layout=.*/gtk-decoration-layout=$MALUS_BUTTON_LAYOUT/" "$XDG_CONFIG_HOME/gtk-4.0/settings.ini" 2>/dev/null || true
fi

DEFAULT_GTK_ICON_THEME="Malus"
if grep -q "color-scheme='prefer-dark'" "$XDG_CONFIG_HOME/glib-2.0/settings/keyfile" 2>/dev/null; then
    DEFAULT_GTK_ICON_THEME="Malus-Dark"
fi

for GTK_SETTINGS in "$XDG_CONFIG_HOME/gtk-3.0/settings.ini" "$XDG_CONFIG_HOME/gtk-4.0/settings.ini"; do
    if ! grep -q '^gtk-icon-theme-name=' "$GTK_SETTINGS"; then
        printf '\ngtk-icon-theme-name=%s\n' "$DEFAULT_GTK_ICON_THEME" >> "$GTK_SETTINGS"
    else
        sed -i "s/^gtk-icon-theme-name=Adwaita$/gtk-icon-theme-name=$DEFAULT_GTK_ICON_THEME/" "$GTK_SETTINGS" 2>/dev/null || true
    fi
    if ! grep -q '^gtk-font-name=' "$GTK_SETTINGS"; then
        printf 'gtk-font-name=Inter 11\n' >> "$GTK_SETTINGS"
    fi
    for xft_kv in \
        "gtk-xft-antialias=1" \
        "gtk-xft-hinting=1" \
        "gtk-xft-hintstyle=hintslight" \
        "gtk-xft-rgba=none" \
        "gtk-hint-font-metrics=1"; do
        xft_key="${xft_kv%%=*}"
        if ! grep -q "^${xft_key}=" "$GTK_SETTINGS"; then
            printf '%s\n' "$xft_kv" >> "$GTK_SETTINGS"
        fi
    done
done

mkdir -p "$XDG_CONFIG_HOME/fontconfig/conf.d"
if [ ! -f "$XDG_CONFIG_HOME/fontconfig/conf.d/10-malus-inter.conf" ] \
    || ! grep -q 'hintslight' "$XDG_CONFIG_HOME/fontconfig/conf.d/10-malus-inter.conf" 2>/dev/null; then
cat << 'EOF' > "$XDG_CONFIG_HOME/fontconfig/conf.d/10-malus-inter.conf"
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <!-- Fuente predeterminada del entorno Malus DE: Inter -->
  <alias>
    <family>sans-serif</family>
    <prefer>
      <family>Inter</family>
    </prefer>
  </alias>
  <alias>
    <family>sans</family>
    <prefer>
      <family>Inter</family>
    </prefer>
  </alias>
  <alias>
    <family>system-ui</family>
    <prefer>
      <family>Inter</family>
    </prefer>
  </alias>

  <!-- Renderizado estilo macOS: suavizado en escala de grises sin fringing RGB,
       hinting vertical ligero (autofitter con stem darkening) y métricas horizontales puras -->
  <match target="font">
    <edit name="antialias" mode="assign">
      <bool>true</bool>
    </edit>
    <edit name="hinting" mode="assign">
      <bool>true</bool>
    </edit>
    <edit name="hintstyle" mode="assign">
      <const>hintslight</const>
    </edit>
    <edit name="autohint" mode="assign">
      <bool>true</bool>
    </edit>
    <edit name="rgba" mode="assign">
      <const>none</const>
    </edit>
    <edit name="lcdfilter" mode="assign">
      <const>lcddefault</const>
    </edit>
    <edit name="embeddedbitmap" mode="assign">
      <bool>false</bool>
    </edit>
  </match>
</fontconfig>
EOF
fi

echo "============================================================"
echo "🍎 INICIANDO SESIÓN COMPLETA DE MALUS DE (MODO ANIDADO WINIT)"
echo "============================================================"

# Limpiar procesos previos si existieran
killall malus-de-compositor malus-de-top-bar malus-de-dock malus-de-spotlight malus-de-wallpaper malus-de-notifications malus-de-link malus-de-session-lock gnome-calculator 2>/dev/null || true

# 1. Iniciar Compositor Wayland Smithay
echo "🚀 [1/5] Iniciando Compositor Wayland..."
"$BIN_DIR/malus-de-compositor" --backend winit &
COMPOSITOR_PID=$!

# Esperar a que el socket Wayland esté listo
sleep 1.2
export WAYLAND_DISPLAY="wayland-1"
export GDK_BACKEND="wayland"
export GSK_RENDERER="cairo"

# Inicializar el llavero del sistema (FreeDesktop Secret Service: org.freedesktop.secrets)
if command -v gnome-keyring-daemon >/dev/null 2>&1; then
    if [ ! -S "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/keyring/control" ]; then
        systemctl --user start gnome-keyring-daemon.socket 2>/dev/null || true
    fi
    eval "$(gnome-keyring-daemon --start --daemonize --components=secrets,pkcs11,ssh 2>/dev/null)" || true
    export SSH_AUTH_SOCK
fi

# Inicializar el agente de autenticación Polkit (para pedir contraseña gráfica al instalar software y paquetes)
POLKIT_AGENT_PID=""
for agent_bin in \
    "/usr/libexec/polkit-mate-authentication-agent-1" \
    "/usr/libexec/polkit-gnome-authentication-agent-1" \
    "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1" \
    "/usr/libexec/xfce-polkit" \
    "/usr/bin/lxpolkit"; do
    if [ -x "$agent_bin" ]; then
        echo "🛡️ Iniciando agente de autenticación Polkit ($agent_bin)..."
        "$agent_bin" &
        POLKIT_AGENT_PID=$!
        break
    fi
done

# Actualizar el entorno D-Bus con el display Wayland y configuración aislada de Malus DE
dbus-update-activation-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE GDK_BACKEND GSK_RENDERER SSH_AUTH_SOCK XDG_CONFIG_HOME GSETTINGS_BACKEND 2>/dev/null || true
if command -v systemctl >/dev/null 2>&1; then
    systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE GDK_BACKEND GSK_RENDERER SSH_AUTH_SOCK XDG_CONFIG_HOME GSETTINGS_BACKEND 2>/dev/null || true
    systemctl --user unset-environment GTK_USE_PORTAL 2>/dev/null || true
    systemctl --user restart xdg-desktop-portal-gtk xdg-desktop-portal 2>/dev/null || true
fi
export MALUS_ISOLATED_ENV_READY=1
if [ -n "${XDG_RUNTIME_DIR:-}" ]; then
    : > "$XDG_RUNTIME_DIR/malus-isolated-env-ready" 2>/dev/null || true
fi


# 2. Iniciar Demonio de Fondo de Pantalla (Layer Background)
echo "🎨 [2/5] Iniciando Fondo de Pantalla..."
"$BIN_DIR/malus-de-wallpaper" &
WALLPAPER_PID=$!

# 3. Iniciar Top Bar (Layer Top)
echo "🍏 [3/5] Iniciando Top Bar (macOS Menubar & Control Center)..."
"$BIN_DIR/malus-de-top-bar" &
TOPBAR_PID=$!

# 4. Iniciar Dock (Layer Top / Bottom)
echo "🛳  [4/5] Iniciando Floating Dock..."
"$BIN_DIR/malus-de-dock" &
DOCK_PID=$!

# 5. Iniciar Demonio de Notificaciones (Layer Overlay)
echo "🔔 [5/5] Iniciando Servidor de Notificaciones D-Bus..."
"$BIN_DIR/malus-de-notifications" &
NOTIF_PID=$!

# 6. Iniciar Demonio Malus Link & AirDrop (D-Bus org.malus_de.Link)
echo "📡 [6/6] Iniciando Demonio de Enlace y AirDrop (malus-de-link)..."
"$BIN_DIR/malus-de-link" &
LINK_PID=$!

# 7. Iniciar Aplicación de prueba (Calculadora GNOME)
echo "🧮 Lanzando ventana de prueba (gnome-calculator)..."
gnome-calculator &
CALC_PID=$!

echo "============================================================"
echo "✨ ENTORNO DE ESCRITORIO MALUS DE EN EJECUCIÓN"
echo "   Socket activo: WAYLAND_DISPLAY=$WAYLAND_DISPLAY"
echo "   Presiona Ctrl+C en esta terminal para finalizar la sesión."
echo "============================================================"

cleanup() {
    echo ""
    echo "🛑 Cerrando sesión de Malus DE..."
    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user unset-environment XDG_CONFIG_HOME GSETTINGS_BACKEND GTK_USE_PORTAL 2>/dev/null || true
        dbus-update-activation-environment --systemd XDG_CONFIG_HOME="" GSETTINGS_BACKEND="" GTK_USE_PORTAL="" 2>/dev/null || true
        systemctl --user restart xdg-desktop-portal 2>/dev/null || true
    fi
    [ -n "$POLKIT_AGENT_PID" ] && kill "$POLKIT_AGENT_PID" 2>/dev/null || true
    kill "$CALC_PID" 2>/dev/null || true
    kill "$LINK_PID" 2>/dev/null || true
    kill "$NOTIF_PID" 2>/dev/null || true
    kill "$DOCK_PID" 2>/dev/null || true
    kill "$TOPBAR_PID" 2>/dev/null || true
    kill "$WALLPAPER_PID" 2>/dev/null || true
    kill "$COMPOSITOR_PID" 2>/dev/null || true
    echo "Sesión finalizada limpiamente."
}

trap cleanup EXIT INT TERM

wait "$COMPOSITOR_PID"
