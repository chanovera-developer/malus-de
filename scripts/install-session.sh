#!/usr/bin/env bash
# ==============================================================================
# Malus DE - Instalador de Sesión GDM y Binarios del Sistema
# ==============================================================================
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

echo "============================================================"
echo "🍎 INSTALADOR DE SESIÓN MALUS DE PARA GDM Y LINUX"
echo "============================================================"

# 1. Compilar binarios como el usuario normal ANTES de elevar privilegios
if [ "$(id -u)" -ne 0 ]; then
    echo "👤 Usuario detectado: $USER (Home: $HOME)"
    echo "📂 Directorio del proyecto: $PROJECT_DIR"
    echo ""
    echo "📦 [1/4] Compilando binarios de Malus DE en perfil Release..."
    (cd "$PROJECT_DIR" && cargo build --release --workspace)

    echo ""
    echo "🔑 Elevando permisos de administrador para instalar archivos en /usr/local y /usr/share..."
    if grep -q '^NoNewPrivs:[[:space:]]*1' /proc/self/status 2>/dev/null; then
        echo "ℹ️  Detectado entorno con 'NoNewPrivs=1' (terminal integrada/sandbox)."
        if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --pty --wait --collect true >/dev/null 2>&1; then
            exec systemd-run --user --pty --wait --collect \
                --setenv="SUDO_USER=$USER" \
                sudo bash "$0" --skip-build "$@"
        elif command -v run0 >/dev/null 2>&1; then
            exec run0 --setenv="SUDO_USER=$USER" bash "$0" --skip-build "$@"
        fi
    fi
    exec sudo bash "$0" --skip-build "$@"
fi

if [ "${1:-}" != "--skip-build" ]; then
    TARGET_USER="${SUDO_USER:-$USER}"
    echo "📦 [1/4] Compilando binarios de Malus DE en perfil Release..."
    su - "$TARGET_USER" -s /bin/bash -c 'cd "$1" && cargo build --release --workspace' -- _ "$PROJECT_DIR"
else
    shift
fi

# 2. Instalar binarios en /usr/local/bin
echo "🚀 [2/4] Instalando binarios ejecutables en /usr/local/bin/..."
mkdir -p /usr/local/bin

BINARIES=(
    "malus-de-compositor"
    "malus-de-shell"
    "malus-de-canopy"
    "malus-de-assistant"
    "malus-de-screenshot"
    "malus-de-clipboard"
    "malus-de-clipboard-ui"
    "malus-de-session-lock"
    "malus-de-polkit-agent"
    "malus-de-polkit-dialog"
    "malus-de-link"
    "malus-de-ctl"
    "malus-de-settings"
    "malus-de-branches"
    "malus-de-portal"
    "malus-de-crash-reporter"
    "malus-de-passwords"
    "malus-de-preview"
    "malus-de-notes"
    "malus-de-camera"
    "malus-de-clock"
    "malus-de-contacts"
    "malus-de-store"
    "malus-de-terminal"
    "malus-de-spatial-viewer"
)

for bin in "${BINARIES[@]}"; do
    SRC="$PROJECT_DIR/target/release/$bin"
    if [ -f "$SRC" ]; then
        install -m 755 "$SRC" "/usr/local/bin/$bin"
        echo "   ✔ /usr/local/bin/$bin"
    else
        echo "   ⚠ No encontrado: $SRC"
    fi
done

# Retirar binarios separados del shell ya consolidados en malus-de-shell (ADR 0026)
for obsolete in malus-de-top-bar malus-de-dock malus-de-notifications malus-de-wallpaper; do
    if [ -e "/usr/local/bin/$obsolete" ]; then
        rm -f "/usr/local/bin/$obsolete"
        echo "   🧹 Retirado binario obsoleto /usr/local/bin/$obsolete"
    fi
done

# Instalar iconos específicos y temas de iconos integrados de Malus DE (Malus + Phosphor + Colloid)
mkdir -p /usr/local/share/malus-de/icons /usr/share/icons
cp -f "$PROJECT_DIR/assets/icons/control-center-symbolic.svg" \
    /usr/local/share/malus-de/icons/control-center-symbolic.svg
chmod 644 /usr/local/share/malus-de/icons/control-center-symbolic.svg
for lic in Colloid-LICENSE Phosphor-LICENSE; do
    if [ -f "$PROJECT_DIR/assets/icons/$lic" ]; then
        cp -f "$PROJECT_DIR/assets/icons/$lic" "/usr/local/share/malus-de/icons/$lic"
        chmod 644 "/usr/local/share/malus-de/icons/$lic"
    fi
done
for icon_theme in Colloid-Light Colloid-Dark Malus Malus-Dark; do
    if [ -d "$PROJECT_DIR/assets/icons/$icon_theme" ]; then
        rm -rf "/usr/local/share/malus-de/icons/$icon_theme" "/usr/share/icons/$icon_theme"
        cp -a "$PROJECT_DIR/assets/icons/$icon_theme" "/usr/local/share/malus-de/icons/"
        cp -a "$PROJECT_DIR/assets/icons/$icon_theme" "/usr/share/icons/"
        if command -v gtk-update-icon-cache >/dev/null 2>&1; then
            gtk-update-icon-cache -f -t "/usr/share/icons/$icon_theme" 2>/dev/null || true
            gtk-update-icon-cache -f -t "/usr/local/share/malus-de/icons/$icon_theme" 2>/dev/null || true
        fi
        echo "   ✔ /usr/share/icons/$icon_theme"
    fi
done

# Instalar el fondo SVG de los popovers del dock
mkdir -p /usr/local/share/malus-de/dock
cp -f "$PROJECT_DIR/assets/dock/macos-popover.svg" \
    /usr/local/share/malus-de/dock/macos-popover.svg
chmod 644 /usr/local/share/malus-de/dock/macos-popover.svg

# Instalar el fondo de pantalla predeterminado y su licencia
if [ -d "$PROJECT_DIR/assets/wallpapers" ]; then
    echo "Instalando fondo de pantalla predeterminado en /usr/local/share/malus-de/wallpapers..."
    mkdir -p /usr/local/share/malus-de/wallpapers
    cp -rf "$PROJECT_DIR/assets/wallpapers/." /usr/local/share/malus-de/wallpapers/
    find /usr/local/share/malus-de/wallpapers -type d -exec chmod 755 {} +
    find /usr/local/share/malus-de/wallpapers -type f -exec chmod 644 {} +
fi

# Imágenes sugeridas para la foto de la cuenta
if [ -d "$PROJECT_DIR/assets/account-pictures" ]; then
    mkdir -p /usr/local/share/malus-de/account-pictures
    cp -rf "$PROJECT_DIR/assets/account-pictures/." /usr/local/share/malus-de/account-pictures/
    chmod 755 /usr/local/share/malus-de/account-pictures
    find /usr/local/share/malus-de/account-pictures -type f -exec chmod 644 {} +
fi

# Instalar los temas declarativos compartidos por los componentes de Malus DE
mkdir -p /usr/local/share/malus-de/themes
cp -R "$PROJECT_DIR/assets/themes/." /usr/local/share/malus-de/themes/
find /usr/local/share/malus-de/themes -type f -exec chmod 644 {} +

# Instalar temas de cursores macOS integrados en el sistema y en Malus DE
if [ -d "$PROJECT_DIR/assets/cursors/macOS" ]; then
    echo "🖱️ Instalando temas de cursores macOS en /usr/share/icons y /usr/local/share/malus-de/cursors..."
    mkdir -p /usr/local/share/malus-de/cursors /usr/share/icons
    cp -Rf "$PROJECT_DIR/assets/cursors/macOS" /usr/local/share/malus-de/cursors/
    cp -Rf "$PROJECT_DIR/assets/cursors/macOS" /usr/share/icons/
    if [ -d "$PROJECT_DIR/assets/cursors/macOS-White" ]; then
        cp -Rf "$PROJECT_DIR/assets/cursors/macOS-White" /usr/local/share/malus-de/cursors/
        cp -Rf "$PROJECT_DIR/assets/cursors/macOS-White" /usr/share/icons/
    fi
    echo "   ✔ /usr/share/icons/macOS y /usr/local/share/malus-de/cursors/macOS"
fi

# Instalar lanzadores .desktop de aplicaciones de Malus DE
mkdir -p /usr/share/applications
cp -f "$PROJECT_DIR/data/dev.malus.Settings.desktop" /usr/share/applications/dev.malus.Settings.desktop
chmod 644 /usr/share/applications/dev.malus.Settings.desktop
echo "   ✔ /usr/share/applications/dev.malus.Settings.desktop"
if [ -f "$PROJECT_DIR/data/dev.malus.Apps.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Apps.desktop" /usr/share/applications/dev.malus.Apps.desktop
    chmod 644 /usr/share/applications/dev.malus.Apps.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Apps.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Clipboard.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Clipboard.desktop" /usr/share/applications/dev.malus.Clipboard.desktop
    chmod 644 /usr/share/applications/dev.malus.Clipboard.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Clipboard.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Passwords.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Passwords.desktop" /usr/share/applications/dev.malus.Passwords.desktop
    chmod 644 /usr/share/applications/dev.malus.Passwords.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Passwords.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Preview.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Preview.desktop" /usr/share/applications/dev.malus.Preview.desktop
    chmod 644 /usr/share/applications/dev.malus.Preview.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Preview.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Notes.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Notes.desktop" /usr/share/applications/dev.malus.Notes.desktop
    chmod 644 /usr/share/applications/dev.malus.Notes.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Notes.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Camera.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Camera.desktop" /usr/share/applications/dev.malus.Camera.desktop
    chmod 644 /usr/share/applications/dev.malus.Camera.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Camera.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Clock.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Clock.desktop" /usr/share/applications/dev.malus.Clock.desktop
    chmod 644 /usr/share/applications/dev.malus.Clock.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Clock.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Contacts.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Contacts.desktop" /usr/share/applications/dev.malus.Contacts.desktop
    chmod 644 /usr/share/applications/dev.malus.Contacts.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Contacts.desktop"
fi
if [ -f "$PROJECT_DIR/data/mime/dev.malus.Preview.xml" ]; then
    mkdir -p /usr/share/mime/packages
    cp -f "$PROJECT_DIR/data/mime/dev.malus.Preview.xml" /usr/share/mime/packages/dev.malus.Preview.xml
    chmod 644 /usr/share/mime/packages/dev.malus.Preview.xml
    if command -v update-mime-database >/dev/null 2>&1; then
        update-mime-database /usr/share/mime >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/mime/packages/dev.malus.Preview.xml"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Store.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Store.desktop" /usr/share/applications/dev.malus.Store.desktop
    chmod 644 /usr/share/applications/dev.malus.Store.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Store.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Terminal.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Terminal.desktop" /usr/share/applications/dev.malus.Terminal.desktop
    chmod 644 /usr/share/applications/dev.malus.Terminal.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Terminal.desktop"
fi
if [ -f "$PROJECT_DIR/data/dev.malus.Branches.desktop" ]; then
    cp -f "$PROJECT_DIR/data/dev.malus.Branches.desktop" /usr/share/applications/dev.malus.Branches.desktop
    chmod 644 /usr/share/applications/dev.malus.Branches.desktop
    echo "   ✔ /usr/share/applications/dev.malus.Branches.desktop"
fi
if [ -f "$PROJECT_DIR/data/org.freedesktop.FileManager1.service" ]; then
    mkdir -p /usr/local/share/dbus-1/services
    cp -f "$PROJECT_DIR/data/org.freedesktop.FileManager1.service" /usr/local/share/dbus-1/services/org.freedesktop.FileManager1.service
    chmod 644 /usr/local/share/dbus-1/services/org.freedesktop.FileManager1.service
    echo "   ✔ /usr/local/share/dbus-1/services/org.freedesktop.FileManager1.service"
fi
if [ -f "$PROJECT_DIR/data/icons/branches-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/branches-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Branches.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Branches.svg
    cp -f "$PROJECT_DIR/data/icons/branches-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Branches.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Branches.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Branches.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/passwords-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/passwords-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg
    cp -f "$PROJECT_DIR/data/icons/passwords-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Passwords.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/preview-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/preview-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Preview.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Preview.svg
    cp -f "$PROJECT_DIR/data/icons/preview-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Preview.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Preview.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Preview.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/notes-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/notes-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Notes.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Notes.svg
    cp -f "$PROJECT_DIR/data/icons/notes-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Notes.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Notes.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Notes.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/camera-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/camera-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Camera.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Camera.svg
    cp -f "$PROJECT_DIR/data/icons/camera-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Camera.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Camera.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Camera.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/clock-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/clock-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Clock.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Clock.svg
    cp -f "$PROJECT_DIR/data/icons/clock-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Clock.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Clock.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Clock.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/contacts-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/contacts-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Contacts.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Contacts.svg
    cp -f "$PROJECT_DIR/data/icons/contacts-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Contacts.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Contacts.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Contacts.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/store-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/store-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Store.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Store.svg
    cp -f "$PROJECT_DIR/data/icons/store-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Store.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Store.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Store.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/terminal-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/terminal-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Terminal.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Terminal.svg
    cp -f "$PROJECT_DIR/data/icons/terminal-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Terminal.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Terminal.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Terminal.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/apps-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/apps-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg
    cp -f "$PROJECT_DIR/data/icons/apps-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Apps.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/clipboard-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/clipboard-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Clipboard.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Clipboard.svg
    cp -f "$PROJECT_DIR/data/icons/clipboard-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Clipboard.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Clipboard.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Clipboard.svg"
fi
if [ -f "$PROJECT_DIR/data/icons/settings-logo.svg" ]; then
    mkdir -p /usr/share/icons/hicolor/scalable/apps /usr/local/share/icons/hicolor/scalable/apps
    cp -f "$PROJECT_DIR/data/icons/settings-logo.svg" /usr/share/icons/hicolor/scalable/apps/dev.malus.Settings.svg
    chmod 644 /usr/share/icons/hicolor/scalable/apps/dev.malus.Settings.svg
    cp -f "$PROJECT_DIR/data/icons/settings-logo.svg" /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Settings.svg
    chmod 644 /usr/local/share/icons/hicolor/scalable/apps/dev.malus.Settings.svg
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    echo "   ✔ /usr/share/icons/hicolor/scalable/apps/dev.malus.Settings.svg"
fi
# Ajustes > Wi-Fi > Avanzado: regla de polkit fija y carpeta de opciones (1777, como /tmp), para
# que activar «Solicitar la autorización del administrador» no pida contraseña cada vez.
if [ -d /etc/polkit-1/rules.d ] && [ -f "$PROJECT_DIR/data/polkit/49-malus-de-wifi.rules" ]; then
    if sh "$PROJECT_DIR/data/polkit/setup-wifi-admin.sh" "$PROJECT_DIR/data/polkit/49-malus-de-wifi.rules"; then
        echo "   ✔ /etc/polkit-1/rules.d/49-malus-de-wifi.rules"
    else
        echo "   ⚠ No se pudo preparar Wi-Fi > Avanzado (polkit/SELinux); Ajustes lo reintentará"
    fi
else
    echo "   ⚠ polkit sin /etc/polkit-1/rules.d: Wi-Fi > Avanzado no podrá pedir autorización"
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
    echo "   ✔ Base de datos de lanzadores actualizada (/usr/share/applications)"
fi
REAL_USER="${SUDO_USER:-$USER}"
REAL_HOME="$(getent passwd "$REAL_USER" 2>/dev/null | cut -d: -f6 || true)"
if command -v xdg-mime >/dev/null 2>&1 && [ -n "$REAL_USER" ] && [ -n "$REAL_HOME" ]; then
    if [ "$(id -u)" -eq 0 ] && [ "$REAL_USER" != "root" ]; then
        su - "$REAL_USER" -s /bin/sh -c 'XDG_DATA_HOME="$1/.local/share" xdg-mime default dev.malus.Branches.desktop inode/directory' -- _ "$REAL_HOME" >/dev/null 2>&1 || true
        su - "$REAL_USER" -s /bin/sh -c 'XDG_DATA_HOME="$1/.local/share" xdg-mime default dev.malus.Branches.desktop x-scheme-handler/trash' -- _ "$REAL_HOME" >/dev/null 2>&1 || true
    else
        xdg-mime default dev.malus.Branches.desktop inode/directory >/dev/null 2>&1 || true
        xdg-mime default dev.malus.Branches.desktop x-scheme-handler/trash >/dev/null 2>&1 || true
    fi
    echo "   ✔ Branches registrado como explorador predeterminado (inode/directory, trash)"
fi
if command -v busctl >/dev/null 2>&1 && [ -n "$REAL_USER" ]; then
    REAL_UID="$(id -u "$REAL_USER" 2>/dev/null || true)"
    if [ -n "$REAL_UID" ] && [ -S "/run/user/$REAL_UID/bus" ]; then
        if [ "$(id -u)" -eq 0 ] && [ "$REAL_USER" != "root" ]; then
            su - "$REAL_USER" -s /bin/sh -c 'DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$1/bus" busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig' -- _ "$REAL_UID" >/dev/null 2>&1 || true
        else
            busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true
        fi
        echo "   ✔ Configuración del bus D-Bus de sesión recargada (org.freedesktop.FileManager1)"
    fi
fi

# Instalar script de inicio de sesión y lanzador de greeter
cp -f "$SCRIPT_DIR/malus-session" "/usr/local/bin/malus-session"
chmod 755 "/usr/local/bin/malus-session"
echo "   ✔ /usr/local/bin/malus-session"
if [ -f "$SCRIPT_DIR/malus-greeter" ]; then
    cp -f "$SCRIPT_DIR/malus-greeter" "/usr/local/bin/malus-greeter"
    chmod 755 "/usr/local/bin/malus-greeter"
    echo "   ✔ /usr/local/bin/malus-greeter"
fi
cp -f "$SCRIPT_DIR/update_user_dirs.py" "/usr/local/bin/malus-user-dirs"
chmod 755 "/usr/local/bin/malus-user-dirs"
echo "   ✔ /usr/local/bin/malus-user-dirs"
if [ -f "$SCRIPT_DIR/malus-de-phone-camera-setup.sh" ]; then
    mkdir -p /usr/local/libexec
    cp -f "$SCRIPT_DIR/malus-de-phone-camera-setup.sh" "/usr/local/libexec/malus-de-phone-camera-setup.sh"
    chmod 755 "/usr/local/libexec/malus-de-phone-camera-setup.sh"
    echo "   ✔ /usr/local/libexec/malus-de-phone-camera-setup.sh"
fi

# Instalar wrapper universal para editores Electron (Antigravity IDE, VS Code, etc.)
if [ -f "$SCRIPT_DIR/malus-ide-wrapper" ]; then
    cp -f "$SCRIPT_DIR/malus-ide-wrapper" "/usr/local/bin/malus-ide-wrapper"
    chmod 755 "/usr/local/bin/malus-ide-wrapper"
    ln -sf "/usr/local/bin/malus-ide-wrapper" "/usr/local/bin/antigravity-ide-wrapper"
    ln -sf "/usr/local/bin/malus-ide-wrapper" "/usr/local/bin/code-wrapper"
    echo "   ✔ /usr/local/bin/malus-ide-wrapper (antigravity-ide-wrapper, code-wrapper)"

    # Si existe una copia previa en ~/.local/bin del usuario, reemplazarla sin escribir como root en $HOME
    REAL_USER="${SUDO_USER:-$USER}"
    REAL_HOME="$(getent passwd "$REAL_USER" 2>/dev/null | cut -d: -f6 || true)"
    if [ -n "$REAL_HOME" ] && [ -d "$REAL_HOME/.local/bin" ]; then
        if [ "$(id -u)" -eq 0 ] && [ "$REAL_USER" != "root" ]; then
            su - "$REAL_USER" -s /bin/sh -c '
                for user_wrap in malus-ide-wrapper antigravity-ide-wrapper code-wrapper; do
                    target="$1/.local/bin/$user_wrap"
                    if [ -e "$target" ] || [ -L "$target" ]; then
                        ln -sf "/usr/local/bin/malus-ide-wrapper" "$target"
                        echo "   ✔ Actualizado enlace de usuario $target"
                    fi
                done
            ' -- _ "$REAL_HOME"
        else
            for user_wrap in malus-ide-wrapper antigravity-ide-wrapper code-wrapper; do
                if [ -e "$REAL_HOME/.local/bin/$user_wrap" ] || [ -L "$REAL_HOME/.local/bin/$user_wrap" ]; then
                    ln -sf "/usr/local/bin/malus-ide-wrapper" "$REAL_HOME/.local/bin/$user_wrap"
                    echo "   ✔ Actualizado enlace de usuario $REAL_HOME/.local/bin/$user_wrap"
                fi
            done
        fi
    fi
elif [ -f "$SCRIPT_DIR/antigravity-ide-wrapper" ]; then
    cp -f "$SCRIPT_DIR/antigravity-ide-wrapper" "/usr/local/bin/antigravity-ide-wrapper"
    chmod 755 "/usr/local/bin/antigravity-ide-wrapper"
    echo "   ✔ /usr/local/bin/antigravity-ide-wrapper"
fi

# 3. Instalar target de systemd para gestión de sesión gráfica y portales
echo "⚙️ [3/4] Instalando malus-session.target para systemd..."
mkdir -p /usr/lib/systemd/user
cat << 'EOF' > /usr/lib/systemd/user/malus-session.target
[Unit]
Description=Malus DE Session
BindsTo=graphical-session.target
Wants=graphical-session.target
After=graphical-session-pre.target
EOF
chmod 644 /usr/lib/systemd/user/malus-session.target
echo "   ✔ /usr/lib/systemd/user/malus-session.target"

# Instalar preferencia de backend para xdg-desktop-portal específico de Malus DE
echo "🗂️ Instalando preferencia de portal para Malus DE..."
mkdir -p /etc/xdg/xdg-desktop-portal /usr/share/xdg-desktop-portal
for name in malus-portals.conf Malus-portals.conf; do
    cp -f "$PROJECT_DIR/data/malus-portals.conf" "/etc/xdg/xdg-desktop-portal/$name"
    cp -f "$PROJECT_DIR/data/malus-portals.conf" "/usr/share/xdg-desktop-portal/$name"
    chmod 644 "/etc/xdg/xdg-desktop-portal/$name" "/usr/share/xdg-desktop-portal/$name"
done
echo "   ✔ /etc/xdg/xdg-desktop-portal/malus-portals.conf"
echo "   ✔ /usr/share/xdg-desktop-portal/malus-portals.conf"

# Backend de portal propio (panel Abrir/Guardar como hoja, ADR 0016). xdg-desktop-portal sólo
# busca los `.portal` en /usr/share; el servicio D-Bus puede ir en /usr/local/share.
mkdir -p /usr/share/xdg-desktop-portal/portals /usr/local/share/dbus-1/services
cp -f "$PROJECT_DIR/data/malus.portal" /usr/share/xdg-desktop-portal/portals/malus.portal
cp -f "$PROJECT_DIR/data/org.freedesktop.impl.portal.desktop.malus.service" \
    /usr/local/share/dbus-1/services/org.freedesktop.impl.portal.desktop.malus.service
chmod 644 /usr/share/xdg-desktop-portal/portals/malus.portal \
    /usr/local/share/dbus-1/services/org.freedesktop.impl.portal.desktop.malus.service
echo "   ✔ /usr/share/xdg-desktop-portal/portals/malus.portal"
echo "   ✔ /usr/local/share/dbus-1/services/org.freedesktop.impl.portal.desktop.malus.service"

# Asegurar que XWayland esté instalado (solo como respaldo para apps sin soporte nativo de Wayland)
if ! command -v Xwayland >/dev/null 2>&1; then
    echo "🪟 Instalando servidor XWayland..."
    if command -v dnf >/dev/null 2>&1; then
        dnf install -y xorg-x11-server-Xwayland
    elif command -v apt-get >/dev/null 2>&1; then
        apt-get update && apt-get install -y xwayland
    elif command -v pacman >/dev/null 2>&1; then
        pacman -S --noconfirm --needed xorg-xwayland
    fi
fi

# Asegurar que los plugins Qt Wayland estén instalados para que apps Qt5/Qt6 corran nativamente en Wayland
if command -v dnf >/dev/null 2>&1; then
    if ! rpm -q qt6-qtwayland >/dev/null 2>&1 || ! rpm -q qt5-qtwayland >/dev/null 2>&1; then
        echo "🧩 Instalando plugins Qt Wayland (qt5-qtwayland, qt6-qtwayland)..."
        dnf install -y --skip-unavailable qt5-qtwayland qt6-qtwayland
    fi
elif command -v apt-get >/dev/null 2>&1; then
    if ! dpkg -s qt6-wayland >/dev/null 2>&1 || ! dpkg -s qtwayland5 >/dev/null 2>&1; then
        echo "🧩 Instalando plugins Qt Wayland (qtwayland5, qt6-wayland)..."
        apt-get update
        for pkg in qt6-wayland qtwayland5; do
            if apt-cache show "$pkg" >/dev/null 2>&1; then
                apt-get install -y "$pkg" || true
            fi
        done
    fi
elif command -v pacman >/dev/null 2>&1; then
    if ! pacman -Qi qt6-wayland >/dev/null 2>&1 || ! pacman -Qi qt5-wayland >/dev/null 2>&1; then
        echo "🧩 Instalando plugins Qt Wayland (qt5-wayland, qt6-wayland)..."
        pacman -S --noconfirm --needed qt5-wayland qt6-wayland
    fi
fi

# Asegurar que xdg-desktop-portal-gtk esté instalado (requerido para portales aislados sin dependencias de Mutter)
if [ ! -f "/usr/libexec/xdg-desktop-portal-gtk" ] && [ ! -f "/usr/lib/xdg-desktop-portal-gtk" ]; then
    echo "🗂️ Instalando portal GTK independiente (xdg-desktop-portal-gtk)..."
    if command -v dnf >/dev/null 2>&1; then
        dnf install -y xdg-desktop-portal-gtk
    elif command -v apt-get >/dev/null 2>&1; then
        apt-get update && apt-get install -y xdg-desktop-portal-gtk
    elif command -v pacman >/dev/null 2>&1; then
        pacman -S --noconfirm --needed xdg-desktop-portal-gtk
    fi
fi

# PollenDrop (LocalSend): openssl crea su certificado; sin él las transferencias van sin cifrar y
# los móviles, que cifran por defecto, pueden no conectar.
if ! command -v openssl >/dev/null 2>&1; then
    echo "📡 Instalando openssl para PollenDrop..."
    if command -v dnf >/dev/null 2>&1; then
        dnf install -y openssl
    elif command -v apt-get >/dev/null 2>&1; then
        apt-get update && apt-get install -y openssl
    elif command -v pacman >/dev/null 2>&1; then
        pacman -S --noconfirm --needed openssl
    fi || echo "   ⚠ No se pudo instalar openssl; PollenDrop funcionará sin cifrar"
fi
if LINK_FIREWALL="$(sh "$SCRIPT_DIR/malus-de-link-firewall.sh" --with-kdeconnect)"; then
    echo "   ✔ PollenDrop: puertos 53317 y 1714–1764 TCP/UDP ($LINK_FIREWALL)"
else
    echo "   ⚠ No se pudieron abrir los puertos 53317 y 1714–1764; otros equipos o teléfonos podrían no conectar"
fi

# Servicio PAM propio para la pantalla de bloqueo y las contraseñas de Malus (ADR 0024, B4).
# Hereda la pila de la distribución; el administrador puede editarlo (huella, faillock) sin
# tocar `login`. No se sobrescribe si ya existe.
if [ ! -e /etc/pam.d/malus-de ]; then
    if [ -f /etc/pam.d/system-auth ] || [ -f /usr/lib/pam.d/system-auth ]; then
        PAM_MALUS_BODY="auth     include  system-auth
account  include  system-auth"
    elif [ -f /etc/pam.d/common-auth ]; then
        PAM_MALUS_BODY="@include common-auth
@include common-account"
    else
        PAM_MALUS_BODY=""
    fi
    if [ -n "$PAM_MALUS_BODY" ]; then
        printf '#%%PAM-1.0\n# Malus DE: pantalla de bloqueo y app Contraseñas.\n%s\n' "$PAM_MALUS_BODY" > /etc/pam.d/malus-de
        chmod 644 /etc/pam.d/malus-de
        echo "🔐 Servicio PAM /etc/pam.d/malus-de instalado."
    else
        echo "⚠️  Ni system-auth ni common-auth: Malus usará los servicios PAM genéricos."
    fi
fi

# Asegurar que el servicio de llavero (org.freedesktop.secrets) esté instalado
if ! command -v gnome-keyring-daemon >/dev/null 2>&1; then
    echo "🔐 Instalando servicio de llavero del sistema (gnome-keyring)..."
    if command -v dnf >/dev/null 2>&1; then
        dnf install -y gnome-keyring gnome-keyring-pam
    elif command -v apt-get >/dev/null 2>&1; then
        apt-get update && apt-get install -y gnome-keyring libpam-gnome-keyring
    elif command -v pacman >/dev/null 2>&1; then
        pacman -S --noconfirm --needed gnome-keyring
    fi
fi

# Asegurar que Cuentas en línea (org.gnome.OnlineAccounts) esté instalado por defecto
# (usado por Ajustes > Cuentas de Internet, Contactos y Branches).
if [ ! -f "/usr/libexec/goa-daemon" ] && [ ! -f "/usr/lib/goa-daemon" ] && [ ! -f "/usr/lib/gnome-online-accounts/goa-daemon" ]; then
    echo "☁️ Instalando Cuentas en línea (gnome-online-accounts)..."
    if command -v dnf >/dev/null 2>&1; then
        dnf install -y --skip-unavailable gnome-online-accounts gvfs-goa gvfs-fuse || true
    elif command -v apt-get >/dev/null 2>&1; then
        apt-get update && apt-get install -y gnome-online-accounts gvfs-backends gvfs-fuse || true
    elif command -v pacman >/dev/null 2>&1; then
        pacman -S --noconfirm --needed gnome-online-accounts gvfs-goa || true
    fi
fi

# Instalar políticas globales para soporte nativo de userChrome.css en Firefox y para que
# Abrir/Guardar pase por el portal (la hoja de Malus, ADR 0016)
echo "🦊 Instalando políticas de distribución para Mozilla Firefox..."
mkdir -p /etc/firefox/policies
cat << 'EOF' > /etc/firefox/policies/policies.json
{
  "policies": {
    "Preferences": {
      "toolkit.legacyUserProfileCustomizations.stylesheets": {
        "Value": true,
        "Status": "default"
      },
      "widget.use-xdg-desktop-portal.file-picker": {
        "Value": 1,
        "Status": "default"
      }
    }
  }
}
EOF
chmod 644 /etc/firefox/policies/policies.json
echo "   ✔ /etc/firefox/policies/policies.json"

# 4. Instalar entrada de sesión Wayland para GDM
echo "🖥️ [4/4] Instalando archivo de sesión para GDM en /usr/share/wayland-sessions/..."
mkdir -p /usr/share/wayland-sessions

cp -f "$SCRIPT_DIR/malus.desktop" "/usr/share/wayland-sessions/malus.desktop"
chmod 644 "/usr/share/wayland-sessions/malus.desktop"
echo "   ✔ /usr/share/wayland-sessions/malus.desktop"

ENABLE_GREETER=0
for arg in "$@"; do
    if [ "$arg" = "--enable-greeter" ]; then
        ENABLE_GREETER=1
    fi
done
if [ "$ENABLE_GREETER" -eq 1 ] && [ -x "$SCRIPT_DIR/install-greeter.sh" ]; then
    echo ""
    bash "$SCRIPT_DIR/install-greeter.sh"
fi

echo ""
echo "============================================================"
echo "🎉 ¡INSTALACIÓN COMPLETADA CON ÉXITO!"
echo "============================================================"
echo "Para acceder a Malus DE:"
echo "1. Cierra tu sesión actual (Cerrar sesión / Log Out)."
echo "2. En tu pantalla de login (GDM, SDDM, LightDM, etc.), selecciona tu usuario."
echo "3. Abre el selector de sesión/escritorio (⚙️ en GDM, menú de sesión en SDDM/LightDM)."
echo "4. Elige 'Malus DE' (Wayland) en la lista de entornos."
echo "5. Introduce tu contraseña para iniciar Malus DE (o ejecuta /usr/local/bin/malus-session desde TTY)."
echo "============================================================"
