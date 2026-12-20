#!/bin/sh
# Actualizaciones automáticas de Malus DE: buscar y descargar una vez al día, sin instalar.
# Lo usan automate-install.sh y Ajustes > General > Actualización de software.
#
# Uso: malus-de-auto-updates.sh enable|disable|status|check
#   enable / disable: como root.
#   status: sale con 0 si están activadas, 1 si no, 2 si la distribución no está soportada.
#   check:  escribe cuántos paquetes tienen actualización (sin root).
#
# Fedora: dnf5-automatic.timer. Su configuración por defecto ya descarga sin instalar
#         (/usr/share/dnf5/dnf5-plugins/automatic.conf); /etc/dnf/automatic.conf no se toca.
# Debian: apt-daily.timer con nuestro /etc/apt/apt.conf.d/52malus-auto-updates; no toca la
#         instalación desatendida que el administrador tenga en 20auto-upgrades.
# Arch:   checkupdates --download (pacman-contrib) con un temporizador propio: descarga a la
#         caché con una copia temporal de la base de datos, sin tocar la del sistema.
set -eu

APT_CONF=/etc/apt/apt.conf.d/52malus-auto-updates
ARCH_UNIT=malus-de-download-updates

family() {
    ids=" $(. /etc/os-release 2>/dev/null; echo "${ID:-} ${ID_LIKE:-}") "
    case "$ids" in
        *" arch "*) echo arch ;;
        *" fedora "* | *" rhel "* | *" centos "*) echo fedora ;;
        *" debian "* | *" ubuntu "*) echo debian ;;
        *) echo unsupported ;;
    esac
}

fedora() {
    case "$1" in
        enable)
            rpm -q dnf5-plugin-automatic >/dev/null 2>&1 || dnf install -y dnf5-plugin-automatic
            systemctl enable --now dnf5-automatic.timer
            ;;
        disable) systemctl disable --now dnf5-automatic.timer ;;
        status) systemctl is-enabled --quiet dnf5-automatic.timer ;;
        # Solo las líneas de paquete (nombre.arq versión repo) antes de «Obsoleting packages»:
        # dnf5 añade cabeceras y repite ahí paquetes con la versión instalada.
        check)
            LC_ALL=C dnf check-update -q --cacheonly 2>/dev/null |
                awk '/^Obsoleting/ { exit } NF >= 3 { n++ } END { print n + 0 }'
            ;;
    esac
}

debian() {
    case "$1" in
        enable)
            cat >"$APT_CONF" <<'EOF'
// Malus DE: buscar y descargar actualizaciones a diario, sin instalarlas.
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Download-Upgradeable-Packages "1";
EOF
            systemctl enable --now apt-daily.timer
            ;;
        disable) rm -f "$APT_CONF" ;;
        status) [ -f "$APT_CONF" ] ;;
        check) LC_ALL=C apt list --upgradable 2>/dev/null | grep -c 'upgradable from' || true ;;
    esac
}

arch() {
    case "$1" in
        enable)
            pacman -Q pacman-contrib >/dev/null 2>&1 || pacman -S --needed --noconfirm pacman-contrib
            cat >"/etc/systemd/system/$ARCH_UNIT.service" <<'EOF'
[Unit]
Description=Malus DE: descargar actualizaciones de paquetes
Wants=network-online.target
After=network-online.target

[Service]
Type=oneshot
ExecStart=/usr/bin/checkupdates --download
# checkupdates sale con 2 cuando no hay actualizaciones.
SuccessExitStatus=2
EOF
            cat >"/etc/systemd/system/$ARCH_UNIT.timer" <<'EOF'
[Unit]
Description=Malus DE: descarga diaria de actualizaciones

[Timer]
OnCalendar=daily
RandomizedDelaySec=1h
Persistent=true

[Install]
WantedBy=timers.target
EOF
            systemctl daemon-reload
            systemctl enable --now "$ARCH_UNIT.timer"
            ;;
        disable) systemctl disable --now "$ARCH_UNIT.timer" ;;
        status) systemctl is-enabled --quiet "$ARCH_UNIT.timer" ;;
        check)
            if command -v checkupdates >/dev/null 2>&1; then
                checkupdates 2>/dev/null | grep -c . || true
            else
                echo 0
            fi
            ;;
    esac
}

action="${1:-}"
case "$action" in
    enable | disable | status | check) ;;
    *)
        echo "Uso: $0 enable|disable|status|check" >&2
        exit 64
        ;;
esac

fam="$(family)"
case "$fam" in
    fedora | debian | arch)
        if [ "$action" = status ]; then
            # Cualquier fallo de la consulta cuenta como «desactivadas».
            if "$fam" status 2>/dev/null; then exit 0; else exit 1; fi
        fi
        "$fam" "$action"
        ;;
    *)
        echo "Distribución no soportada para las actualizaciones automáticas." >&2
        exit 2
        ;;
esac
