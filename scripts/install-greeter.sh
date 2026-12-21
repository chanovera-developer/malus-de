#!/usr/bin/env bash
# ==============================================================================
# Malus DE - Instalador de Gestor de Inicio de Sesión Nativo (greetd + Malus Greeter)
# Reemplaza GDM / SDDM / LightDM por malus-de-session-lock --greeter sobre malus-de-compositor.
# ==============================================================================
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

echo "============================================================"
echo "🔐 INSTALADOR DE MALUS DE LOGIN GREETER (greetd)"
echo "============================================================"

if [ "$(id -u)" -ne 0 ]; then
    echo "🔑 Se requieren permisos de administrador para configurar greetd y systemd..."
    if grep -q '^NoNewPrivs:[[:space:]]*1' /proc/self/status 2>/dev/null; then
        if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --pty --wait --collect true >/dev/null 2>&1; then
            exec systemd-run --user --pty --wait --collect \
                --setenv="SUDO_USER=$USER" \
                sudo bash "$0" "$@"
        elif command -v run0 >/dev/null 2>&1; then
            exec run0 --setenv="SUDO_USER=$USER" bash "$0" "$@"
        fi
    fi
    exec sudo bash "$0" "$@"
fi

# 1. Instalar greetd y módulo PAM de gnome-keyring si no están presentes
if ! command -v greetd >/dev/null 2>&1; then
    echo "📦 [1/5] Instalando greetd y soporte de llavero PAM..."
    if command -v dnf >/dev/null 2>&1; then
        dnf install -y greetd gnome-keyring gnome-keyring-pam
    elif command -v apt-get >/dev/null 2>&1; then
        apt-get update && apt-get install -y greetd gnome-keyring libpam-gnome-keyring
    elif command -v pacman >/dev/null 2>&1; then
        pacman -S --noconfirm --needed greetd gnome-keyring
    else
        echo "❌ Gestor de paquetes no soportado. Instala 'greetd' manualmente y vuelve a ejecutar."
        exit 1
    fi
else
    echo "✔ [1/5] greetd ya está instalado."
    if command -v dnf >/dev/null 2>&1 && ! rpm -q gnome-keyring-pam >/dev/null 2>&1; then
        dnf install -y gnome-keyring gnome-keyring-pam || true
    fi
fi

# 2. Asegurar binarios y script lanzador en /usr/local/bin
echo "🚀 [2/5] Instalando lanzador /usr/local/bin/malus-greeter..."
mkdir -p /usr/local/bin
cp -f "$SCRIPT_DIR/malus-greeter" /usr/local/bin/malus-greeter
chmod 755 /usr/local/bin/malus-greeter

for bin in malus-de-compositor malus-de-session-lock; do
    SRC="$PROJECT_DIR/target/release/$bin"
    if [ -f "$SRC" ]; then
        cp -f "$SRC" "/usr/local/bin/$bin"
        chmod 755 "/usr/local/bin/$bin"
        echo "   ✔ /usr/local/bin/$bin"
    elif [ ! -x "/usr/local/bin/$bin" ]; then
        echo "❌ No se encontró /usr/local/bin/$bin ni $SRC."
        echo "   Compila primero con: cargo build --release -p malus-de-compositor -p malus-de-session-lock"
        exit 1
    fi
done

# 3. Preparar usuario 'greeter' y caché legible para fondo de pantalla y avatares
echo "🖼️ [3/5] Preparando /var/cache/malus-de/greeter y sincronizando fondo/avatar..."
GREETER_USER="greeter"
if ! id -u "$GREETER_USER" >/dev/null 2>&1; then
    if id -u _greeter >/dev/null 2>&1; then
        GREETER_USER="_greeter"
    else
        useradd -M -G video,input -s /sbin/nologin "$GREETER_USER" 2>/dev/null || true
    fi
fi

# En Fedora/Linux el usuario greeter necesita acceso a video/input para DRM/libinput
usermod -aG video,input "$GREETER_USER" 2>/dev/null || true

CACHE_DIR="/var/cache/malus-de/greeter"
mkdir -p "$CACHE_DIR" /var/lib/AccountsService/icons
chown "$GREETER_USER":"$GREETER_USER" "$CACHE_DIR" 2>/dev/null || true
chmod 755 "$CACHE_DIR"

REAL_USER="${SUDO_USER:-}"
if [ -n "$REAL_USER" ] && [ "$REAL_USER" != "root" ]; then
    REAL_HOME="$(getent passwd "$REAL_USER" 2>/dev/null | cut -d: -f6 || true)"
    if [ -n "$REAL_HOME" ]; then
        # Copiar wallpaper del usuario al caché del greeter (porque $HOME suele ser 0700)
        for ext in webp png jpg jpeg svg; do
            WP_SRC="$REAL_HOME/.config/malus-de/wallpaper.$ext"
            if [ -f "$WP_SRC" ]; then
                cp -f "$WP_SRC" "$CACHE_DIR/wallpaper-$REAL_USER.$ext"
                cp -f "$WP_SRC" "$CACHE_DIR/wallpaper.$ext"
                chmod 644 "$CACHE_DIR/wallpaper-$REAL_USER.$ext" "$CACHE_DIR/wallpaper.$ext"
                echo "   ✔ Fondo de pantalla sincronizado ($WP_SRC -> $CACHE_DIR/wallpaper.$ext)"
                break
            fi
        done
        # Copiar avatar del usuario si existe ~/.face y no está ya en AccountsService
        if [ ! -f "/var/lib/AccountsService/icons/$REAL_USER" ]; then
            for face in "$REAL_HOME/.face" "$REAL_HOME/.face.icon"; do
                if [ -f "$face" ]; then
                    cp -f "$face" "/var/lib/AccountsService/icons/$REAL_USER"
                    chmod 644 "/var/lib/AccountsService/icons/$REAL_USER"
                    echo "   ✔ Avatar sincronizado en /var/lib/AccountsService/icons/$REAL_USER"
                    break
                fi
            done
        fi
        # Si el usuario tenía un depósito antiguo `Default_Keyring` (creado desde TTY sin PAM)
        # y `login.keyring` no existe o está vacío, migrarlo a `login` (con respaldo .bak) para
        # que pam_gnome_keyring lo desbloquee automáticamente al iniciar sesión desde greetd.
        KR_DIR="$REAL_HOME/.local/share/keyrings"
        if [ -d "$KR_DIR" ] && [ -f "$KR_DIR/Default_Keyring.keyring" ]; then
            CUR_DEF="$(tr -d '\r\n' < "$KR_DIR/default" 2>/dev/null || true)"
            if [ "$CUR_DEF" = "Default_Keyring" ]; then
                LOGIN_SZ=0
                if [ -f "$KR_DIR/login.keyring" ]; then
                    LOGIN_SZ="$(wc -c < "$KR_DIR/login.keyring" 2>/dev/null || echo 0)"
                fi
                if [ "$LOGIN_SZ" -le 256 ]; then
                    REAL_GRP="$(id -gn "$REAL_USER" 2>/dev/null || echo "$REAL_USER")"
                    cp -f "$KR_DIR/Default_Keyring.keyring" "$KR_DIR/Default_Keyring.keyring.bak"
                    mv -f "$KR_DIR/Default_Keyring.keyring" "$KR_DIR/login.keyring"
                    printf 'login' > "$KR_DIR/default"
                    chown "$REAL_USER:$REAL_GRP" "$KR_DIR/Default_Keyring.keyring.bak" "$KR_DIR/login.keyring" "$KR_DIR/default"
                    chmod 600 "$KR_DIR/Default_Keyring.keyring.bak" "$KR_DIR/login.keyring"
                    chmod 644 "$KR_DIR/default"
                    echo "   ✔ Depósito Default_Keyring migrado a 'login' para desbloqueo automático"
                fi
            fi
        fi
    fi
fi

# 4. Escribir /etc/greetd/config.toml y asegurar PAM + gnome-keyring
echo "⚙️ [4/5] Configurando /etc/greetd/config.toml y PAM..."
mkdir -p /etc/greetd
if [ -f /etc/greetd/config.toml ] && [ ! -f /etc/greetd/config.toml.bak.malus ]; then
    cp -f /etc/greetd/config.toml /etc/greetd/config.toml.bak.malus
fi

cat << EOF > /etc/greetd/config.toml
[terminal]
vt = 1

[default_session]
command = "/usr/local/bin/malus-greeter"
user = "${GREETER_USER}"
EOF
chmod 644 /etc/greetd/config.toml
echo "   ✔ /etc/greetd/config.toml (user=${GREETER_USER})"

# Habilitar desbloqueo automático del depósito de secretos (gnome-keyring) en PAM para greetd.
# En Fedora, el archivo de fábrica puede vivir en `/usr/lib/pam.d/greetd` (que ya incluye
# `pam_gnome_keyring.so`); solo creamos/editamos `/etc/pam.d/greetd` si falta soporte de keyring.
PAM_GREETD_SRC=""
if [ -f /etc/pam.d/greetd ]; then
    PAM_GREETD_SRC="/etc/pam.d/greetd"
elif [ -f /usr/lib/pam.d/greetd ]; then
    PAM_GREETD_SRC="/usr/lib/pam.d/greetd"
fi

if [ -n "$PAM_GREETD_SRC" ]; then
    if grep -q "pam_gnome_keyring.so" "$PAM_GREETD_SRC" 2>/dev/null; then
        echo "   ✔ $PAM_GREETD_SRC ya incluye pam_gnome_keyring.so (auto-desbloqueo activo)"
    elif [ -f /usr/lib64/security/pam_gnome_keyring.so ] || [ -f /usr/lib/security/pam_gnome_keyring.so ] || [ -f /lib/x86_64-linux-gnu/security/pam_gnome_keyring.so ]; then
        if [ -f /etc/pam.d/greetd ] && [ ! -f /etc/pam.d/greetd.bak.malus ]; then
            cp -f /etc/pam.d/greetd /etc/pam.d/greetd.bak.malus
        fi
        if [ -f /etc/pam.d/system-auth ] && [ -f /etc/pam.d/postlogin ] && { [ -f /usr/lib64/security/pam_selinux.so ] || [ -f /usr/lib/security/pam_selinux.so ]; }; then
            cat << 'EOF' > /etc/pam.d/greetd
#%PAM-1.0
auth       substack     system-auth
auth       include      postlogin
-auth      optional     pam_gnome_keyring.so
account    required     pam_nologin.so
account    include      system-auth
password   include      system-auth
session    required     pam_selinux.so close
session    required     pam_loginuid.so
-session   optional     pam_gnome_keyring.so auto_start
session    required     pam_selinux.so open
session    optional     pam_keyinit.so force revoke
session    include      system-auth
session    include      postlogin
EOF
            chmod 644 /etc/pam.d/greetd
            echo "   ✔ /etc/pam.d/greetd configurado con substack + pam_gnome_keyring.so"
        else
            cp -f "$PAM_GREETD_SRC" /etc/pam.d/greetd 2>/dev/null || true
            printf '\n-auth      optional     pam_gnome_keyring.so\n-session   optional     pam_gnome_keyring.so auto_start\n' >> /etc/pam.d/greetd
            echo "   ✔ Desbloqueo de gnome-keyring añadido a /etc/pam.d/greetd"
        fi
    fi
fi

# Configurar y restaurar contextos SELinux en Fedora.
# greetd corre bajo el dominio xdm_t, que no tiene permiso para crear archivos en var_t
# (etiqueta por defecto de /var/cache/*). Asignamos xdm_var_lib_t (igual que /var/cache/gdm
# y /var/lib/greetd) para permitir greeter.log y state.json en modo Enforcing.
if command -v restorecon >/dev/null 2>&1; then
    restorecon -RF /usr/local/bin/malus-greeter /usr/local/bin/malus-de-compositor /usr/local/bin/malus-de-session-lock /etc/greetd 2>/dev/null || true
fi
if command -v semanage >/dev/null 2>&1 && (
    semanage fcontext -a -t xdm_var_lib_t "${CACHE_DIR}(/.*)?" 2>/dev/null \
    || semanage fcontext -m -t xdm_var_lib_t "${CACHE_DIR}(/.*)?" 2>/dev/null
); then
    if command -v restorecon >/dev/null 2>&1; then
        restorecon -RF "$CACHE_DIR" 2>/dev/null || true
    fi
elif command -v chcon >/dev/null 2>&1; then
    chcon -R -t xdm_var_lib_t "$CACHE_DIR" 2>/dev/null || true
fi

# 5. Activar greetd.service reemplazando GDM/SDDM/LightDM
echo "🔁 [5/5] Activando greetd.service..."
for dm in gdm sddm lightdm lxdm ly; do
    if systemctl is-enabled "${dm}.service" >/dev/null 2>&1; then
        systemctl disable "${dm}.service"
        echo "   ✔ Deshabilitado ${dm}.service"
    fi
done
systemctl enable greetd.service
systemctl set-default graphical.target >/dev/null 2>&1 || true
echo "   ✔ greetd.service habilitado para el próximo arranque"

echo ""
echo "============================================================"
echo "🎉 ¡MALUS DE LOGIN GREETER CONFIGURADO!"
echo "============================================================"
echo "En el próximo reinicio arrancarás directamente en la pantalla"
echo "de inicio de sesión de Malus DE (sin GDM ni TTY)."
echo ""
echo "🛟 Plan de reversión rápida desde cualquier TTY (Ctrl+Alt+F3):"
echo "   sudo systemctl disable --now greetd && sudo systemctl enable --now gdm"
echo "============================================================"
