#!/bin/sh
# Ajustes > Privacidad y seguridad: lo que cambia el sistema. Como root (Ajustes lo lanza con pkexec).
#
# Uso: malus-de-privacy.sh camera on|off
#      malus-de-privacy.sh admin on|off
#      malus-de-privacy.sh usb on|off
#      malus-de-privacy.sh updates on|off
#      malus-de-privacy.sh recovery-key DISPOSITIVO   < contraseña del disco; escribe la clave nueva
#
# camera:  «off» deja las cámaras solo para root, así que ninguna app puede abrirlas.
# admin:   pide la contraseña de administrador para los ajustes de todo el equipo que, si no, una
#          cuenta con la sesión abierta cambiaría sin más.
# usb:     USBGuard: los accesorios que no conoce se quedan bloqueados hasta que Malus pregunta.
#          Los que están conectados al activarlo se dan por conocidos.
# updates: instala a diario las actualizaciones de seguridad, y solo esas.
#
# Los errores que Ajustes sabe explicar salen como «@clave»; los demás, con el texto del programa que
# falló. Código 11: no se pudo instalar un paquete, cuyo nombre es la última línea.
set -eu
umask 022

STATE=/var/lib/malus-de/privacy
RULES=/etc/polkit-1/rules.d
CAMERA_RULE=/etc/udev/rules.d/72-malus-de-camera.rules
ADMIN_RULE=$RULES/48-malus-de-admin.rules
USB_POLKIT=$RULES/48-malus-de-accessories.rules
USB_RULES=/etc/usbguard/rules.d/50-malus-de.conf
UPDATES_UNIT=malus-de-security-updates
APT_CONF=/etc/apt/apt.conf.d/53malus-security-updates

die() {
    echo "$1" >&2
    exit "${2:-1}"
}

has() { command -v "$1" >/dev/null 2>&1; }

family() {
    [ ! -e /run/ostree-booted ] || { echo unsupported; return; }
    ids=" $(. /etc/os-release 2>/dev/null; echo "${ID:-} ${ID_LIKE:-}") "
    case "$ids" in
        *" arch "*) echo arch ;;
        *" fedora "* | *" rhel "* | *" centos "*) echo fedora ;;
        *" debian "* | *" ubuntu "*) echo debian ;;
        *) echo unsupported ;;
    esac
}

# install_packages PAQUETE…
install_packages() {
    case "$(family)" in
        fedora) dnf install -y "$@" >&2 || die "$1" 11 ;;
        debian) DEBIAN_FRONTEND=noninteractive apt-get install -y "$@" >&2 || die "$1" 11 ;;
        arch) pacman -S --needed --noconfirm "$@" >&2 || die "$1" 11 ;;
        *) die '@unsupported' ;;
    esac
}

# Las reglas de polkit se leen solas al cambiar. La carpeta no la puede leer cualquiera, así que lo que
# Ajustes tiene que saber se apunta aparte.
polkit_ready() { [ -d "$RULES" ] || die '@no_polkit_rules'; }

mark() { install -d "$STATE" && : >"$STATE/$1"; }

# ---- Cámara ---------------------------------------------------------------------------------

camera_devices() { find /dev -maxdepth 1 \( -name 'video[0-9]*' -o -name 'media[0-9]*' \); }

refresh_cameras() {
    udevadm control --reload
    udevadm trigger --action=change --subsystem-match=video4linux --subsystem-match=media
    udevadm settle --timeout=5 || true
}

camera() {
    case "$1" in
        off)
            install -d "${CAMERA_RULE%/*}"
            cat >"$CAMERA_RULE" <<'EOF'
# Malus DE: Privacidad y seguridad > Cámara está desactivado.
SUBSYSTEM=="video4linux|media", TAG-="uaccess", OWNER="root", GROUP="root", MODE="0600"
EOF
            refresh_cameras
            # Quitar los permisos del grupo anula también los que logind dio a la sesión.
            camera_devices | while read -r device; do chmod 0600 "$device"; done
            ;;
        on)
            rm -f "$CAMERA_RULE"
            camera_devices | while read -r device; do
                chgrp video "$device" 2>/dev/null || true
                chmod 0660 "$device"
            done
            refresh_cameras
            ;;
    esac
}

# ---- Contraseña de administrador ------------------------------------------------------------

admin() {
    polkit_ready
    case "$1" in
        on)
            cat >"$ADMIN_RULE" <<'EOF'
// Malus DE: Privacidad y seguridad > Avanzado > pedir la contraseña de administrador para los ajustes
// de todo el equipo. La red Wi-Fi a la que uno se conecta no entra.
polkit.addRule(function (action, subject) {
    var prefixes = [
        "org.freedesktop.hostname1.set-",
        "org.freedesktop.timedate1.",
        "org.freedesktop.locale1.",
        "org.freedesktop.accounts.user-administration",
        "org.freedesktop.packagekit.",
        "org.freedesktop.Flatpak.",
        "org.fedoraproject.FirewallD1.",
        "org.opensuse.cupspkhelper.mechanism.",
        "org.freedesktop.fwupd.",
        "org.freedesktop.NetworkManager.settings.modify.hostname",
        "org.freedesktop.NetworkManager.settings.modify.global-dns",
        "org.freedesktop.udisks2.modify-device-system",
        "org.freedesktop.systemd1.manage-unit",
    ];
    // Consultar no cambia nada, y buscar actualizaciones se hace solo.
    var reads = [
        "org.freedesktop.packagekit.system-sources-refresh",
        "org.freedesktop.packagekit.package-eula-accept",
        "org.freedesktop.Flatpak.appstream-update",
        "org.freedesktop.Flatpak.metadata-update",
        "org.fedoraproject.FirewallD1.info",
        "org.fedoraproject.FirewallD1.config.info",
        "org.fedoraproject.FirewallD1.policies.info",
    ];
    if (reads.indexOf(action.id) >= 0) return polkit.Result.NOT_HANDLED;
    for (var i in prefixes) {
        if (action.id.indexOf(prefixes[i]) === 0) return polkit.Result.AUTH_ADMIN;
    }
    return polkit.Result.NOT_HANDLED;
});
EOF
            mark require-admin
            ;;
        off) rm -f "$ADMIN_RULE" "$STATE/require-admin" ;;
    esac
}

# ---- Accesorios con cable -------------------------------------------------------------------

# Si el equipo solo tiene teclados USB, el primero que se conecte tiene que valer: sin él no se podría
# ni desbloquear la sesión para contestar. Los portátiles tienen el suyo.
only_usb_keyboards() {
    ! awk '/^I:/ { own = /Bus=00(11|18|1[cC])/ } /^H:/ && /kbd / && own { k = 1 }
           /^B: EV=120013/ { if (k) found = 1 } /^$/ { k = 0 } END { exit !found }' /proc/bus/input/devices
}

usb_on() {
    polkit_ready
    if ! has usbguard || ! has usbguard-dbus; then
        case "$(family)" in
            fedora) install_packages usbguard usbguard-dbus ;;
            *) install_packages usbguard ;;
        esac
    fi
    known=/etc/usbguard/rules.conf
    fresh=$(mktemp /etc/usbguard/.malus-XXXXXX)
    trap 'rm -f "$fresh"' EXIT
    { cat "$known" 2>/dev/null || true; usbguard generate-policy; } | awk 'NF && !seen[$0]++' >"$fresh"
    # Sin ninguno se bloquearía hasta el teclado.
    [ -s "$fresh" ] || [ -z "$(ls /sys/bus/usb/devices 2>/dev/null)" ] || die '@usb_unreadable'
    chmod 0600 "$fresh"
    mv "$fresh" "$known"
    trap - EXIT

    install -d -m 0700 "${USB_RULES%/*}"
    {
        echo '# Malus DE: Privacidad y seguridad > Accesorios con cable.'
        echo '# Los concentradores no hacen nada por sí mismos; lo que se conecte a ellos sí se pregunta.'
        echo 'allow with-interface match-all { 09:*:* }'
        if only_usb_keyboards; then
            echo '# Este equipo no tiene otro teclado: el primero que se conecte vale.'
            echo 'allow with-interface one-of { 03:00:01 03:01:01 } if !allowed-matches(with-interface one-of { 03:00:01 03:01:01 })'
        fi
    } >"$USB_RULES"
    chmod 0600 "$USB_RULES"

    cat >"$USB_POLKIT" <<'EOF'
// Malus DE: quien está delante del equipo contesta si un accesorio puede conectarse.
polkit.addRule(function (action, subject) {
    if (action.id === "org.usbguard.Devices1.applyDevicePolicy" && subject.active && subject.local) {
        return polkit.Result.YES;
    }
    return polkit.Result.NOT_HANDLED;
});
EOF
    systemctl enable usbguard.service usbguard-dbus.service
    systemctl restart usbguard.service usbguard-dbus.service
}

usb_off() {
    systemctl disable --now usbguard-dbus.service usbguard.service || true
    rm -f "$USB_POLKIT" "$USB_RULES"
    # El núcleo se queda como lo dejó USBGuard.
    for file in /sys/bus/usb/devices/usb*/authorized_default; do
        if [ -e "$file" ]; then echo 1 >"$file" || true; fi
    done
    for file in /sys/bus/usb/devices/*/authorized; do
        if [ "$(cat "$file" 2>/dev/null)" = 0 ]; then echo 1 >"$file" || true; fi
    done
}

# ---- Actualizaciones de seguridad -----------------------------------------------------------

updates() {
    case "$(family) $1" in
        "fedora on")
            cat >"/etc/systemd/system/$UPDATES_UNIT.service" <<'EOF'
[Unit]
Description=Malus DE: instalar las actualizaciones de seguridad
Wants=network-online.target
After=network-online.target
ConditionACPower=true

[Service]
Type=oneshot
ExecStart=/usr/bin/dnf -y upgrade --security --refresh
Nice=19
IOSchedulingClass=idle
EOF
            cat >"/etc/systemd/system/$UPDATES_UNIT.timer" <<'EOF'
[Unit]
Description=Malus DE: actualizaciones de seguridad a diario

[Timer]
OnCalendar=daily
RandomizedDelaySec=2h
Persistent=true

[Install]
WantedBy=timers.target
EOF
            systemctl daemon-reload
            systemctl enable --now "$UPDATES_UNIT.timer"
            ;;
        "fedora off")
            systemctl disable --now "$UPDATES_UNIT.timer" || true
            rm -f "/etc/systemd/system/$UPDATES_UNIT.service" "/etc/systemd/system/$UPDATES_UNIT.timer"
            systemctl daemon-reload
            ;;
        "debian on")
            has unattended-upgrade || install_packages unattended-upgrades
            cat >"$APT_CONF" <<'EOF'
// Malus DE: Privacidad y seguridad > Mejoras de seguridad en segundo plano.
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Unattended-Upgrade "1";
EOF
            systemctl enable --now apt-daily.timer apt-daily-upgrade.timer
            ;;
        "debian off")
            # Ubuntu las trae activadas en otro archivo: no basta con quitar el nuestro.
            cat >"$APT_CONF" <<'EOF'
// Malus DE: Privacidad y seguridad > Mejoras de seguridad en segundo plano.
APT::Periodic::Unattended-Upgrade "0";
EOF
            ;;
        *) die '@unsupported' ;;
    esac
}

# ---- Clave de recuperación del disco --------------------------------------------------------

recovery_key() {
    device=$1
    has systemd-cryptenroll && has cryptsetup || die '@no_cryptenroll'
    cryptsetup isLuks --type luks2 "$device" || die '@not_luks2'
    IFS= read -r PASSWORD || [ -n "$PASSWORD" ] || die '@bad_passphrase'
    printf %s "$PASSWORD" | cryptsetup open --test-passphrase --key-file - "$device" 2>/dev/null ||
        die '@bad_passphrase'
    export PASSWORD
    # Solo vale la última: la anterior se borra al crearla. La clave sale por la salida estándar.
    key=$(systemd-cryptenroll --wipe-slot=recovery --recovery-key "$device" 2>/dev/null) || die '@enroll_failed'
    unset PASSWORD
    key=$(printf '%s\n' "$key" | grep -Eo '[a-z]{8}(-[a-z]{8}){7}' | head -n 1)
    [ -n "$key" ] || die '@enroll_failed'
    mark "recovery-$(cryptsetup luksUUID "$device")"
    printf '%s\n' "$key"
}

case "$#:${1:-} ${2:-}" in
    "2:camera on" | "2:camera off") camera "$2" ;;
    "2:admin on" | "2:admin off") admin "$2" ;;
    "2:usb on") usb_on ;;
    "2:usb off") usb_off ;;
    "2:updates on" | "2:updates off") updates "$2" ;;
    2:recovery-key\ *) recovery_key "$2" ;;
    *) die "Uso: $0 camera|admin|usb|updates on|off, recovery-key DISPOSITIVO" 64 ;;
esac
