#!/usr/bin/env bash
# ==============================================================================
# Malus DE - Instalador Todo-en-Uno (Fedora / Arch / Debian y derivadas)
#
# Instalación con una sola línea:
#   curl -fsSL https://raw.githubusercontent.com/chanovera-developer/malus-de/main/automate-install.sh | bash
#
# Qué hace:
#   1. Detecta la distribución e instala sus dependencias de runtime y compilación.
#   2. Clona (o reutiliza) el repositorio y compila en perfil Release.
#   3. Instala binarios y registra la sesión "Malus DE" (/usr/share/wayland-sessions).
#   4. Detecta el gestor de inicio de sesión (GDM, SDDM, LightDM, LXDM, greetd, Ly...).
#      Si no hay ninguno (distro solo-terminal) instala por defecto el gestor gráfico
#      nativo de Malus DE (greetd + malus-greeter), u ofrece TTY / otros gestores.
#   5. Con un gestor de login gráfico, activa la pantalla de arranque (Plymouth).
# ==============================================================================
set -euo pipefail

# Todo el script va dentro de { ... } para que bash lo lea completo antes de ejecutar nada.
# Con `curl | bash` la entrada estándar es el propio script: sin las llaves, cualquier comando
# que lea stdin (sudo, dnf...) se come un trozo y bash sigue a mitad de una línea. También evita
# ejecutar a medias una descarga cortada. No añadir código después de la llave de cierre.
{

REPO_URL="https://github.com/chanovera-developer/malus-de.git"
BRANCH="${MALUS_BRANCH:-main}"
INSTALL_DIR="${MALUS_DIR:-}"
SKIP_BUILD=false
DEV_MODE=false
ASSUME_YES=false
FORCE_TTY_AUTOSTART=false
FORCE_DM=""
NO_PLYMOUTH=false

usage() {
    cat <<'EOF'
Uso: automate-install.sh [opciones]

  --dir RUTA        Carpeta donde clonar/compilar (por defecto: ~/malus-de)
  --branch RAMA     Rama de Git (por defecto: main)
  --skip-build      Omitir `cargo build` si ya está compilado
  --dev             Modo desarrollo: instala además clippy y rustfmt
  --tty-autostart   Sin gestor de login: iniciar Malus DE automáticamente en TTY1
  --dm NOMBRE       Instalar gestor de login: malus (nativo) | greetd | sddm | lightdm | gdm | tuigreet
  --no-plymouth     No instalar la pantalla de arranque gráfica (Plymouth)
  -y, --yes         No preguntar (en modo CLI instala Malus DE Greeter por defecto)
  -h, --help        Mostrar esta ayuda

Uso por tubería con opciones:
  curl -fsSL <url>/automate-install.sh | bash -s -- --dm malus
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --dir) INSTALL_DIR="${2:-}"; shift 2 ;;
        --branch) BRANCH="${2:-}"; shift 2 ;;
        --skip-build) SKIP_BUILD=true; shift ;;
        --dev) DEV_MODE=true; shift ;;
        --tty-autostart) FORCE_TTY_AUTOSTART=true; shift ;;
        --dm) FORCE_DM="${2:-}"; shift 2 ;;
        --no-plymouth) NO_PLYMOUTH=true; shift ;;
        -y|--yes) ASSUME_YES=true; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "❌ Opción desconocida: $1" >&2; usage >&2; exit 1 ;;
    esac
done

echo "============================================================"
echo "🍎 MALUS DE — INSTALADOR TODO-EN-UNO"
echo "   (proyecto en desarrollo, pueden existir errores)"
echo "============================================================"

# ------------------------------------------------------------------------------
# Privilegios
# ------------------------------------------------------------------------------
SUDO=""
TARGET_USER="${USER:-$(id -un)}"
TARGET_HOME="$HOME"
if [ "$(id -u)" -ne 0 ]; then
    command -v sudo >/dev/null 2>&1 || { echo "❌ Se requiere 'sudo' o ejecutar como root." >&2; exit 1; }
    SUDO="sudo"
    echo "🔑 Solicitando permisos de administrador..."
    sudo -v
elif [ -n "${SUDO_USER:-}" ] && [ "$SUDO_USER" != "root" ]; then
    TARGET_USER="$SUDO_USER"
    TARGET_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6 || echo "$HOME")"
fi
TARGET_GROUP="$(id -gn "$TARGET_USER" 2>/dev/null || echo "$TARGET_USER")"

# Ejecuta un comando como el usuario destino. Si el script corre como root (p. ej. con
# `sudo bash`), el código fuente, Rust y la compilación deben quedar a nombre del usuario:
# archivos de root en su home rompen las siguientes actualizaciones sin sudo.
as_user() {
    if [ "$(id -u)" -eq 0 ] && [ "$TARGET_USER" != "root" ]; then
        sudo -u "$TARGET_USER" -H env "PATH=$TARGET_HOME/.cargo/bin:$PATH" "$@"
    else
        "$@"
    fi
}

# Devuelve al usuario destino los archivos de `dir` que pertenezcan a otro (normalmente root,
# por una instalación anterior ejecutada con sudo).
fix_ownership() {
    local dir="$1"
    [ -e "$dir" ] || return 0
    if [ -n "$(find "$dir" ! -user "$TARGET_USER" -print -quit 2>/dev/null)" ]; then
        echo "🔧 Hay archivos en $dir que no pertenecen a $TARGET_USER (¿instalación anterior con sudo?); corrigiendo permisos..."
        $SUDO chown -R "$TARGET_USER:$TARGET_GROUP" "$dir"
    fi
}

# Entrada interactiva incluso con `curl | bash` (stdin es la tubería)
HAVE_TTY=false
if [ "$ASSUME_YES" = false ] && [ -r /dev/tty ] && [ -w /dev/tty ] && (: </dev/tty) 2>/dev/null; then
    HAVE_TTY=true
fi
ask() { # ask "pregunta" default -> REPLY
    local prompt="$1" def="${2:-}"
    REPLY="$def"
    if [ "$HAVE_TTY" = true ]; then
        read -r -p "$prompt" REPLY </dev/tty || REPLY="$def"
        REPLY="${REPLY:-$def}"
    fi
}

# ------------------------------------------------------------------------------
# 1. Detección de distribución
# ------------------------------------------------------------------------------
[ -r /etc/os-release ] || { echo "❌ No se encontró /etc/os-release." >&2; exit 1; }
OS_ID="$(. /etc/os-release && printf '%s' "${ID:-}")"
ID_LIKE="$(. /etc/os-release && printf '%s' "${ID_LIKE:-}")"
OS_NAME="$(. /etc/os-release && printf '%s' "${PRETTY_NAME:-$OS_ID}")"
IDS=" $OS_ID $ID_LIKE "

if [[ "$IDS" == *" arch "* ]]; then
    FAMILY="arch"
elif [[ "$IDS" == *" fedora "* || "$IDS" == *" rhel "* || "$IDS" == *" centos "* ]]; then
    FAMILY="fedora"
elif [[ "$IDS" == *" debian "* || "$IDS" == *" ubuntu "* ]]; then
    FAMILY="debian"
else
    echo "❌ Distribución no soportada: $OS_NAME (ID=$OS_ID, ID_LIKE=$ID_LIKE)." >&2
    echo "   Soportadas: Fedora/RHEL, Arch y derivadas, Debian/Ubuntu y derivadas." >&2
    exit 1
fi
echo "🐧 Distribución detectada: $OS_NAME  (familia: $FAMILY)"

# ------------------------------------------------------------------------------
# 2. Listas de dependencias por distribución (runtime + compilación)
# ------------------------------------------------------------------------------
PKGS_FEDORA=(
    mesa-dri-drivers mesa-vulkan-drivers xorg-x11-server-Xwayland libseat
    gtk4 libadwaita gtk4-layer-shell gsettings-desktop-schemas adwaita-icon-theme
    rsms-inter-fonts rsms-inter-vf-fonts
    pipewire wireplumber pipewire-utils pipewire-pulseaudio
    gstreamer1 gstreamer1-plugins-base pipewire-gstreamer
    NetworkManager NetworkManager-wifi NetworkManager-config-connectivity-fedora bluez bluez-tools
    NetworkManager-l2tp go-l2tp libreswan kernel-modules-extra NetworkManager-vpnc NetworkManager-strongswan
    gvfs gvfs-goa gvfs-fuse udisks2 libcanberra-gtk3
    polkit gnome-keyring gnome-keyring-pam libsecret gnome-online-accounts
    xdg-desktop-portal xdg-desktop-portal-gtk wl-clipboard libnotify pam ffmpeg-free bubblewrap poppler-utils poppler-glib libgexiv2 lcms2 speech-dispatcher-utils openssl
    qt5-qtwayland qt6-qtwayland
    tesseract tesseract-langpack-spa tesseract-langpack-eng
    android-tools scrcpy
    dnf5-plugin-automatic
    rust cargo gcc pkgconf-pkg-config git curl
    gtk4-devel libadwaita-devel gtk4-layer-shell-devel gdk-pixbuf2-devel
    'pkgconfig(gbm)' libdrm-devel wayland-devel libinput-devel libseat-devel
    systemd-devel libxkbcommon-devel
)
PKGS_ARCH=(
    mesa vulkan-radeon vulkan-intel libva-mesa-driver xorg-xwayland seatd
    pipewire pipewire-pulse wireplumber networkmanager bluez bluez-utils
    gstreamer gst-plugins-base gst-plugin-pipewire
    networkmanager-l2tp xl2tpd strongswan networkmanager-vpnc networkmanager-strongswan
    power-profiles-daemon polkit gnome-keyring libsecret gnome-online-accounts
    gtk4 libadwaita gtk4-layer-shell
    xdg-desktop-portal xdg-desktop-portal-gtk wl-clipboard libcanberra libnotify
    ffmpeg bubblewrap poppler poppler-glib libgexiv2 lcms2 speech-dispatcher openssl gvfs gvfs-goa gvfs-onedrive udisks2 inter-font adwaita-icon-theme gsettings-desktop-schemas
    qt5-wayland qt6-wayland
    tesseract tesseract-data-spa tesseract-data-eng
    android-tools scrcpy
    pacman-contrib
    base-devel rust git curl pkgconf
    libdrm wayland libinput libxkbcommon dbus systemd-libs pam
)
PKGS_DEBIAN=(
    mesa-va-drivers mesa-vulkan-drivers xwayland libseat1
    pipewire pipewire-pulse wireplumber network-manager network-manager-config-connectivity-debian bluez bluez-tools
    pipewire-bin gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-pipewire
    network-manager-l2tp xl2tpd strongswan network-manager-vpnc network-manager-strongswan
    power-profiles-daemon policykit-1 gnome-keyring libpam-gnome-keyring gnome-online-accounts
    libsecret-1-0 libsecret-tools libgtk-4-1 libadwaita-1-0 libgtk4-layer-shell0
    xdg-desktop-portal xdg-desktop-portal-gtk wl-clipboard libcanberra-gtk3-module gnome-session-canberra
    libnotify-bin ffmpeg bubblewrap poppler-utils libpoppler-glib8t64 libpoppler-glib8 libgexiv2-2 liblcms2-2 speech-dispatcher openssl gvfs gvfs-backends gvfs-fuse udisks2 fonts-inter
    adwaita-icon-theme gsettings-desktop-schemas qtwayland5 qt6-wayland
    tesseract-ocr tesseract-ocr-spa
    adb scrcpy
    build-essential cargo rustc pkg-config git curl ca-certificates
    libgtk-4-dev libadwaita-1-dev libgtk4-layer-shell-dev libgdk-pixbuf-2.0-dev
    libgbm-dev libdrm-dev libwayland-dev libinput-dev libseat-dev libudev-dev
    libxkbcommon-dev
)

# Instala paquetes ignorando los que no existan en los repos de esta versión.
pkg_install() {
    case "$FAMILY" in
        fedora)
            $SUDO dnf install -y --skip-unavailable --setopt=install_weak_deps=True "$@" ;;
        arch)
            local p avail=()
            for p in "$@"; do
                if pacman -Si "$p" >/dev/null 2>&1 || pacman -Qi "$p" >/dev/null 2>&1; then
                    avail+=("$p")
                else
                    echo "   ⚠ Paquete no disponible, se omite: $p"
                fi
            done
            $SUDO pacman -S --needed --noconfirm "${avail[@]}" ;;
        debian)
            local p avail=()
            for p in "$@"; do
                if apt-cache show "$p" >/dev/null 2>&1; then
                    avail+=("$p")
                else
                    echo "   ⚠ Paquete no disponible, se omite: $p"
                fi
            done
            $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y "${avail[@]}" ;;
    esac
}

echo ""
echo "📦 [1/5] Instalando dependencias ($FAMILY)..."
case "$FAMILY" in
    fedora)
        PKGS=("${PKGS_FEDORA[@]}")
        # tuned-ppd y power-profiles-daemon proporcionan ppd-service y son excluyentes.
        if ! rpm -q --whatprovides ppd-service >/dev/null 2>&1; then
            PKGS+=(power-profiles-daemon)
        fi
        # scrcpy no está en los repos oficiales de Fedora; se habilita el COPR (zeno/scrcpy)
        # salvo que ya esté disponible o se indique otro con MALUS_SCRCPY_COPR.
        if ! dnf info scrcpy >/dev/null 2>&1; then
            echo "📱 Habilitando repositorio COPR (${MALUS_SCRCPY_COPR:-zeno/scrcpy}) para scrcpy..."
            $SUDO dnf copr enable -y "${MALUS_SCRCPY_COPR:-zeno/scrcpy}" >/dev/null 2>&1 \
                || echo "   ⚠ No se pudo habilitar el COPR de scrcpy; la duplicación Android quedará opcional."
        fi
        ;;
    arch)
        PKGS=("${PKGS_ARCH[@]}")
        $SUDO pacman -Sy --noconfirm >/dev/null 2>&1 || true
        ;;
    debian)
        PKGS=("${PKGS_DEBIAN[@]}")
        $SUDO apt-get update
        ;;
esac
pkg_install "${PKGS[@]}"

$SUDO systemctl enable NetworkManager >/dev/null 2>&1 || true
$SUDO systemctl enable bluetooth >/dev/null 2>&1 || true

# VPN L2TP sobre IPSec (Ajustes > VPN): Fedora bloquea los módulos L2TP del kernel y
# Libreswan >= 5 desactiva IKEv1, que es el que usa L2TP (ver README.Fedora de NetworkManager-l2tp).
for f in /etc/modprobe.d/l2tp_netlink-blacklist.conf /etc/modprobe.d/l2tp_ppp-blacklist.conf; do
    if [ -f "$f" ]; then
        $SUDO sed -i -e 's/^blacklist l2tp/#blacklist l2tp/' "$f"
    fi
done
if [ -f /etc/ipsec.conf ] && grep -q '^[[:space:]]*#[[:space:]]*ikev1-policy=' /etc/ipsec.conf; then
    $SUDO sed -i -e 's/^[[:space:]]*#[[:space:]]*ikev1-policy=.*/\tikev1-policy=accept/' /etc/ipsec.conf
fi

if ! command -v cargo >/dev/null 2>&1; then
    echo "🦀 cargo no disponible en los repos; instalando Rust con rustup..."
    curl -fsSL https://sh.rustup.rs | as_user sh -s -- -y --profile minimal
    # shellcheck disable=SC1091
    . "$TARGET_HOME/.cargo/env"
fi

# Modo desarrollo: herramientas para trabajar en el código (`cargo clippy`, `cargo fmt`).
# En Arch ya vienen dentro del paquete `rust`.
if [ "$DEV_MODE" = true ]; then
    echo "🛠️  Modo desarrollo: instalando clippy y rustfmt..."
    if command -v rustup >/dev/null 2>&1 || [ -x "$TARGET_HOME/.cargo/bin/rustup" ]; then
        as_user rustup component add clippy rustfmt
    else
        case "$FAMILY" in
            fedora) pkg_install clippy rustfmt ;;
            debian) pkg_install rust-clippy rustfmt ;;
            arch) ;;
        esac
    fi
    if as_user cargo clippy --version >/dev/null 2>&1; then
        echo "   ✔ $(as_user cargo clippy --version)"
    else
        echo "   ⚠ clippy no quedó disponible; instálalo a mano." >&2
    fi
fi

# ------------------------------------------------------------------------------
# 3. Código fuente y compilación
# ------------------------------------------------------------------------------
echo ""
echo "📥 [2/5] Preparando el código fuente..."
if [ -z "$INSTALL_DIR" ]; then
    SELF_DIR=""
    if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
        SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    fi
    if [ -n "$SELF_DIR" ] && grep -q 'malus-de-compositor' "$SELF_DIR/Cargo.toml" 2>/dev/null; then
        INSTALL_DIR="$SELF_DIR"
        echo "📂 Usando repositorio local: $INSTALL_DIR"
    else
        INSTALL_DIR="$TARGET_HOME/malus-de"
    fi
fi

if [ -d "$INSTALL_DIR/.git" ]; then
    fix_ownership "$INSTALL_DIR"
    if [ -n "$(as_user git -C "$INSTALL_DIR" status --porcelain 2>/dev/null)" ]; then
        echo "🔄 Hay cambios locales en $INSTALL_DIR; no se actualiza el repositorio."
    else
        echo "🔄 Actualizando $INSTALL_DIR ($BRANCH)..."
        as_user git -C "$INSTALL_DIR" fetch origin "$BRANCH"
        as_user git -C "$INSTALL_DIR" checkout "$BRANCH"
        as_user git -C "$INSTALL_DIR" pull --ff-only origin "$BRANCH"
    fi
else
    as_user mkdir -p "$(dirname "$INSTALL_DIR")"
    echo "⬇️  Clonando $REPO_URL en $INSTALL_DIR..."
    as_user git clone --branch "$BRANCH" "$REPO_URL" "$INSTALL_DIR"
fi

# Actualizaciones automáticas (Ajustes > General > Actualización de software): buscar y
# descargar una vez al día, sin instalar (dnf5-automatic, apt-daily o checkupdates).
if $SUDO sh "$INSTALL_DIR/scripts/malus-de-auto-updates.sh" enable >/dev/null 2>&1; then
    echo "   ✔ Actualizaciones automáticas activadas (buscar y descargar a diario)"
else
    echo "   ⚠ No se pudieron activar las actualizaciones automáticas"
fi

if [ "$SKIP_BUILD" = false ]; then
    echo ""
    echo "🛠️  [3/5] Compilando en perfil Release (puede tardar varios minutos)..."
    # `target/` de una compilación anterior como root también impediría compilar.
    fix_ownership "$INSTALL_DIR/target"
    (cd "$INSTALL_DIR" && as_user cargo build --release --workspace)
else
    echo ""
    echo "⏭️  [3/5] Compilación omitida (--skip-build)."
fi

echo ""
echo "🚀 [4/5] Instalando binarios, temas, iconos y sesión..."
$SUDO bash "$INSTALL_DIR/scripts/install-session.sh" --skip-build

# ------------------------------------------------------------------------------
# 4. Gestor de inicio de sesión
# ------------------------------------------------------------------------------
echo ""
echo "⚙️  [5/5] Configurando el inicio de sesión..."

detect_dm() {
    local dm unit
    unit="$(readlink -f /etc/systemd/system/display-manager.service 2>/dev/null || true)"
    if [ -n "$unit" ] && [ -e "$unit" ]; then
        dm="$(basename "$unit" .service)"
        case "$dm" in gdm3) dm="gdm" ;; esac
        echo "$dm"; return
    fi
    for dm in gdm gdm3 sddm lightdm lxdm greetd ly cosmic-greeter; do
        if systemctl is-enabled "$dm.service" >/dev/null 2>&1 || systemctl is-active "$dm.service" >/dev/null 2>&1; then
            case "$dm" in gdm3) dm="gdm" ;; esac
            echo "$dm"; return
        fi
    done
}

ACTIVE_DM="$(detect_dm || true)"
SESSION_FILE="/usr/share/wayland-sessions/malus.desktop"

write_tty_autostart() {
    local prof="$TARGET_HOME/.bash_profile"
    touch "$prof"
    if ! grep -q '/usr/local/bin/malus-session' "$prof" 2>/dev/null; then
        cat >>"$prof" <<'EOF'

# Iniciar Malus DE automáticamente en TTY1
if [ -z "$WAYLAND_DISPLAY" ] && [ -z "$DISPLAY" ] && [ "${XDG_VTNR:-0}" -eq 1 ]; then
    /usr/local/bin/malus-session
fi
EOF
        chown "$TARGET_USER:$(id -gn "$TARGET_USER")" "$prof" 2>/dev/null || true
        echo "   ✔ Autoinicio en TTY1 añadido a $prof"
    else
        echo "   ✔ Autoinicio en TTY1 ya estaba configurado en $prof"
    fi
}

install_dm() {
    local dm="$1"
    case "$dm" in
        malus|greetd)
            echo "🔐 Instalando Malus DE Login Greeter nativo (greetd + malus-greeter)..."
            $SUDO bash "$INSTALL_DIR/scripts/install-greeter.sh"
            ACTIVE_DM="greetd"
            return 0
            ;;
        gdm)     case "$FAMILY" in debian) pkg_install gdm3 ;; *) pkg_install gdm ;; esac ;;
        sddm)    pkg_install sddm ;;
        lightdm) case "$FAMILY" in
                     fedora) pkg_install lightdm lightdm-gtk ;;
                     arch)   pkg_install lightdm lightdm-gtk-greeter ;;
                     debian) pkg_install lightdm lightdm-gtk-greeter ;;
                 esac ;;
        tuigreet)
            case "$FAMILY" in
                arch) pkg_install greetd greetd-tuigreet ;;
                *)    pkg_install greetd tuigreet ;;
            esac
            local greeter="agreety --cmd /usr/local/bin/malus-session"
            if command -v tuigreet >/dev/null 2>&1; then
                greeter="tuigreet --time --remember --cmd /usr/local/bin/malus-session"
            fi
            $SUDO mkdir -p /etc/greetd
            $SUDO tee /etc/greetd/config.toml >/dev/null <<EOF
[terminal]
vt = 1

[default_session]
command = "$greeter"
user = "greeter"
EOF
            dm="greetd"
            ;;
        *) echo "❌ Gestor no soportado: $dm" >&2; return 1 ;;
    esac
    local unit="$dm"
    [ "$dm" = "gdm" ] && [ "$FAMILY" = "debian" ] && unit="gdm3"
    $SUDO systemctl set-default graphical.target >/dev/null 2>&1 || true
    $SUDO systemctl enable -f "$unit.service"
    ACTIVE_DM="$dm"
    echo "   ✔ $dm instalado y habilitado para el próximo arranque"
}

LAUNCH_NOW=false
if [ -n "$FORCE_DM" ]; then
    install_dm "$FORCE_DM"
    [ "$FORCE_TTY_AUTOSTART" = true ] && write_tty_autostart
elif [ -n "$ACTIVE_DM" ]; then
    echo "🔎 Gestor de inicio de sesión detectado: ${ACTIVE_DM^^}"
    if [ -f "$SESSION_FILE" ]; then
        echo "   ✔ Entrada 'Malus DE' registrada en $SESSION_FILE"
    else
        echo "   ⚠ No se encontró $SESSION_FILE (revisa la salida del paso 4)"
    fi
    case "$ACTIVE_DM" in
        greetd)
            if grep -q 'malus-greeter' /etc/greetd/config.toml 2>/dev/null; then
                echo "   ✔ /etc/greetd/config.toml ya usa Malus DE Login Greeter"
            elif grep -q 'malus-session' /etc/greetd/config.toml 2>/dev/null; then
                echo "   ✔ /etc/greetd/config.toml ya apunta a malus-session"
            else
                echo "   ℹ greetd lanza el comando fijado en /etc/greetd/config.toml."
                echo "     Para usar la pantalla de inicio nativa de Malus DE ejecuta:"
                echo "       sudo $INSTALL_DIR/scripts/install-greeter.sh"
            fi ;;
        ly)
            echo "   ℹ Ly lee /usr/share/wayland-sessions; elige 'Malus DE' con ← →." ;;
    esac
    [ "$FORCE_TTY_AUTOSTART" = true ] && write_tty_autostart
else
    echo "🖥️  No se detectó ningún gestor de inicio de sesión gráfico (sistema solo-terminal)."
    CHOICE=""
    if [ "$FORCE_TTY_AUTOSTART" = true ]; then
        CHOICE="3"
    elif [ "$ASSUME_YES" = true ]; then
        CHOICE="1"
    else
        echo ""
        echo "¿Cómo quieres arrancar Malus DE?"
        echo "  1) Malus DE Greeter (pantalla de login gráfica nativa y exclusiva — recomendado)"
        echo "  2) Desde la terminal (ejecutar /usr/local/bin/malus-session)"
        echo "  3) Desde la terminal con autoinicio al entrar en TTY1"
        echo "  4) Instalar otro gestor de inicio (SDDM, LightDM, GDM o tuigreet)"
        ask "Opción [1]: " "1"
        CHOICE="$REPLY"
    fi
    case "$CHOICE" in
        1) install_dm "malus" ;;
        3) write_tty_autostart ;;
        4)
            echo ""
            echo "Otros gestores disponibles:"
            echo "  1) Malus DE Greeter (nativo, gráfico)"
            echo "  2) SDDM     (ligero, gráfico)"
            echo "  3) LightDM  (ligero, gráfico)"
            echo "  4) GDM      (GNOME; arrastra muchas dependencias)"
            echo "  5) tuigreet (greetd en modo texto)"
            ask "Opción [1]: " "1"
            case "$REPLY" in
                2) DM="sddm" ;; 3) DM="lightdm" ;; 4) DM="gdm" ;; 5) DM="tuigreet" ;; *) DM="malus" ;;
            esac
            install_dm "$DM"
            ;;
        *) LAUNCH_NOW=false ;;
    esac
fi

# ------------------------------------------------------------------------------
# Pantalla de arranque (Plymouth)
# ------------------------------------------------------------------------------
# Solo con una entrada gráfica: arrancando en TTY, Plymouth taparía la consola. El
# greeter de texto (tuigreet/agreety) y Ly tampoco la aprovechan.
has_graphical_login() {
    case "$ACTIVE_DM" in
        gdm|sddm|lightdm|lxdm|cosmic-greeter) return 0 ;;
        greetd) grep -q 'malus-greeter' /etc/greetd/config.toml 2>/dev/null ;;
        *) return 1 ;;
    esac
}

if [ "$NO_PLYMOUTH" = false ] && has_graphical_login; then
    echo ""
    $SUDO bash "$INSTALL_DIR/scripts/install-plymouth.sh" \
        || echo "   ⚠ No se pudo configurar Plymouth; el sistema arrancará sin pantalla de arranque gráfica."
fi

# ------------------------------------------------------------------------------
# Resumen
# ------------------------------------------------------------------------------
echo ""
echo "============================================================"
echo "🎉 ¡MALUS DE INSTALADO!"
echo "============================================================"
if [ -n "$ACTIVE_DM" ]; then
    echo "Cierra sesión (o reinicia) y elige 'Malus DE' en la pantalla de login (${ACTIVE_DM^^})."
    echo "También puedes iniciarlo desde una TTY con: /usr/local/bin/malus-session"
else
    echo "Para iniciar Malus DE desde la terminal (TTY real, no SSH):"
    echo "  /usr/local/bin/malus-session"
fi
echo "Terminal incluida: Terminal de Malus (malus-de-terminal)"
echo "Registro de sesión: ~/.local/share/malus-de/session.log"
echo "============================================================"

exit 0
}
