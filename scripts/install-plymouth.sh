#!/usr/bin/env bash
# ==============================================================================
# Malus DE - Pantalla de arranque gráfica (Plymouth)
#
# Instala Plymouth, elige el tema (bgrt: logo del fabricante + spinner; si no
# existe, spinner), lo incluye en el initramfs y añade los parámetros del kernel
# que lo activan. Con el disco cifrado (LUKS), la contraseña también se pide en
# la pantalla gráfica.
#
# Solo tiene sentido con un gestor de login gráfico: greetd, GDM, SDDM y LightDM
# esperan a que Plymouth termine (plymouth-quit-wait.service) antes de abrir la
# pantalla, así que el compositor no compite con él por el DRM.
#
# Es idempotente: si ya está todo configurado, no regenera el initramfs.
#
# Reversión:
#   Fedora:  sudo grubby --update-kernel=ALL --remove-args="rhgb quiet"
#   GRUB:    quitar "quiet splash" de GRUB_CMDLINE_LINUX_DEFAULT y regenerar grub.cfg
# ==============================================================================
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
    exec sudo bash "$0" "$@"
fi

echo "🌅 Configurando la pantalla de arranque (Plymouth)..."

FAMILY=""
if command -v dnf >/dev/null 2>&1; then FAMILY="fedora"
elif command -v pacman >/dev/null 2>&1; then FAMILY="arch"
elif command -v apt-get >/dev/null 2>&1; then FAMILY="debian"
else
    echo "   ⚠ Gestor de paquetes no soportado; se omite Plymouth."
    exit 0
fi

# Si algo cambia, hay que regenerar el initramfs (Plymouth y su tema viven ahí).
REBUILD_INITRAMFS=false

# ------------------------------------------------------------------------------
# 1. Paquetes
# ------------------------------------------------------------------------------
if ! command -v plymouthd >/dev/null 2>&1 && [ ! -x /usr/sbin/plymouthd ]; then
    case "$FAMILY" in
        fedora) dnf install -y --skip-unavailable plymouth plymouth-system-theme plymouth-theme-spinner ;;
        debian) apt-get install -y plymouth plymouth-themes ;;
        arch)   pacman -S --noconfirm --needed plymouth ;;
    esac
    REBUILD_INITRAMFS=true
    echo "   ✔ Plymouth instalado"
else
    echo "   ✔ Plymouth ya estaba instalado"
fi

# ------------------------------------------------------------------------------
# 2. Tema
# ------------------------------------------------------------------------------
THEME=""
for t in bgrt spinner; do
    if [ -d "/usr/share/plymouth/themes/$t" ]; then THEME="$t"; break; fi
done
if [ -n "$THEME" ] && command -v plymouth-set-default-theme >/dev/null 2>&1; then
    CURRENT="$(plymouth-set-default-theme 2>/dev/null || true)"
    if [ "$CURRENT" != "$THEME" ]; then
        plymouth-set-default-theme "$THEME"
        REBUILD_INITRAMFS=true
        echo "   ✔ Tema de arranque: $THEME"
    else
        echo "   ✔ Tema de arranque ya era: $THEME"
    fi
else
    echo "   ℹ Se mantiene el tema de arranque por defecto de la distribución"
fi

# ------------------------------------------------------------------------------
# 3. Arch: el hook de mkinitcpio no se añade solo
# ------------------------------------------------------------------------------
if [ "$FAMILY" = "arch" ] && [ -f /etc/mkinitcpio.conf ]; then
    if grep -Eq '^HOOKS=\(.*\bplymouth\b' /etc/mkinitcpio.conf; then
        echo "   ✔ Hook plymouth ya presente en mkinitcpio.conf"
    elif grep -Eq '^HOOKS=\(.*\b(systemd|udev)\b' /etc/mkinitcpio.conf; then
        # Va justo después de systemd/udev, y por tanto antes de encrypt/sd-encrypt.
        cp -f /etc/mkinitcpio.conf /etc/mkinitcpio.conf.bak.malus
        sed -Ei '/^HOOKS=\(/ s/\b(systemd|udev)\b/\1 plymouth/' /etc/mkinitcpio.conf
        REBUILD_INITRAMFS=true
        echo "   ✔ Hook plymouth añadido a /etc/mkinitcpio.conf (respaldo en .bak.malus)"
    else
        echo "   ⚠ No se reconoce la línea HOOKS de /etc/mkinitcpio.conf; añade 'plymouth' a mano"
    fi
fi

# ------------------------------------------------------------------------------
# 4. Parámetros del kernel
# ------------------------------------------------------------------------------
if [ "$FAMILY" = "fedora" ] && command -v grubby >/dev/null 2>&1; then
    # grubby actualiza todas las entradas BLS y GRUB_CMDLINE_LINUX de /etc/default/grub,
    # así los kernels que se instalen después también arrancan con Plymouth.
    MISSING=""
    for arg in rhgb quiet; do
        grubby --info=ALL 2>/dev/null | grep '^args=' | grep -qvw "$arg" && MISSING="$MISSING $arg"
    done
    if [ -n "$MISSING" ]; then
        grubby --update-kernel=ALL --args="rhgb quiet"
        echo "   ✔ Parámetros del kernel: rhgb quiet"
    else
        echo "   ✔ El kernel ya arranca con rhgb quiet"
    fi
elif [ -f /etc/default/grub ]; then
    CHANGED_GRUB=false
    for arg in quiet splash; do
        if ! grep -Eq "^GRUB_CMDLINE_LINUX_DEFAULT=.*\b$arg\b" /etc/default/grub; then
            [ "$CHANGED_GRUB" = false ] && cp -f /etc/default/grub /etc/default/grub.bak.malus
            if grep -q '^GRUB_CMDLINE_LINUX_DEFAULT=' /etc/default/grub; then
                sed -Ei "s/^(GRUB_CMDLINE_LINUX_DEFAULT=\")(.*)\"/\1\2 $arg\"/; s/^(GRUB_CMDLINE_LINUX_DEFAULT=\") /\1/" /etc/default/grub
            else
                echo "GRUB_CMDLINE_LINUX_DEFAULT=\"$arg\"" >> /etc/default/grub
            fi
            CHANGED_GRUB=true
        fi
    done
    if [ "$CHANGED_GRUB" = true ]; then
        if command -v update-grub >/dev/null 2>&1; then
            update-grub
        elif command -v grub-mkconfig >/dev/null 2>&1; then
            grub-mkconfig -o /boot/grub/grub.cfg
        elif command -v grub2-mkconfig >/dev/null 2>&1; then
            grub2-mkconfig -o /boot/grub2/grub.cfg
        fi
        echo "   ✔ Parámetros del kernel: quiet splash (respaldo en /etc/default/grub.bak.malus)"
    else
        echo "   ✔ GRUB ya arranca con quiet splash"
    fi
else
    echo "   ⚠ No se detectó GRUB. Añade 'quiet splash' a los parámetros del kernel de tu"
    echo "     cargador de arranque (p. ej. /etc/kernel/cmdline o las entradas de systemd-boot)."
fi

# ------------------------------------------------------------------------------
# 5. Initramfs
# ------------------------------------------------------------------------------
if [ "$REBUILD_INITRAMFS" = true ]; then
    echo "   ⏳ Regenerando el initramfs (puede tardar un minuto)..."
    case "$FAMILY" in
        fedora) dracut -f --regenerate-all ;;
        debian) update-initramfs -u -k all ;;
        arch)   mkinitcpio -P ;;
    esac
    echo "   ✔ Initramfs regenerado"
else
    echo "   ✔ El initramfs ya incluía Plymouth"
fi

echo "   ✔ Pantalla de arranque lista para el próximo reinicio"
