#!/bin/sh
# Ajustes > General > Compartir: activa y desactiva los servicios que dejan entrar a otros
# equipos de la red. Como root (Ajustes lo lanza con pkexec).
#
# Uso: malus-de-sharing.sh ssh on|off
#      malus-de-sharing.sh printers on|off
#      malus-de-sharing.sh printing on|windows
#      malus-de-sharing.sh accounts on
#      malus-de-sharing.sh files on USUARIO   < contraseña (1.ª línea, puede ir vacía) + carpetas
#      malus-de-sharing.sh files off
#      malus-de-sharing.sh hostname set NOMBRE
#
# Instala el paquete que falte (dnf, apt o pacman) y abre el cortafuegos (firewalld, solo la zona
# de la red en uso, o ufw). Lo que abre queda anotado en $STATE, y al desactivar se cierra solo eso:
# las reglas que ya estaban no se tocan.
#
# printing: deja listo este equipo para imprimir (CUPS) y escanear (SANE), sin compartir nada ni tocar
#        el cortafuegos; con windows, para usar las impresoras que comparten otros equipos (Samba).
#
# accounts: instala GNOME Online Accounts, para Ajustes > Cuentas de Internet, y lo que enseña sus
#        archivos. No comparte nada.
#
# files: las carpetas van en /etc/samba/malus-de-shares.conf, que smb.conf incluye al final. Si la
#        configuración nueva no es válida se deja la anterior.
#
# hostname: además de cambiar el nombre, hace que NOMBRE.local responda en la red (mDNS, con Avahi).
#
# Sale con 10 si falta la contraseña de Samba del usuario, con 11 si no sabe instalar el paquete y
# con 12 si el nombre cambió pero no se pudo anunciar en la red.
set -eu
umask 022

# Solo para las pruebas: pkexec limpia el entorno, así que con root siempre valen /etc y /var/lib.
ETC=${MALUS_TEST_ETC:-/etc}
STATE=${MALUS_TEST_STATE:-/var/lib/malus-de/sharing}
SHARES=$ETC/samba/malus-de-shares.conf
SMB_CONF=$ETC/samba/smb.conf

die() {
    echo "$1" >&2
    exit "${2:-1}"
}

has() { command -v "$1" >/dev/null 2>&1; }

# install_for PROGRAMA PAQUETE_DNF PAQUETE_APT PAQUETE_PACMAN
install_for() {
    if has "$1"; then return 0; fi
    if has dnf; then
        dnf install -y "$2" >&2
    elif has apt-get; then
        DEBIAN_FRONTEND=noninteractive apt-get install -y "$3" >&2
    elif has pacman; then
        pacman -S --needed --noconfirm "$4" >&2
    else
        die "$2" 11
    fi
    has "$1" || die "$1" 11
}

# El primer servicio que exista: cada distribución lo llama de una forma.
unit() {
    for u in "$@"; do
        if systemctl cat "$u" >/dev/null 2>&1; then
            echo "$u"
            return 0
        fi
    done
    die "$1"
}

# Zona de firewalld de la red en uso (la interfaz física con la ruta por defecto, no una VPN).
zone() {
    for dev in $(ip -o route show default 2>/dev/null | sed -n 's/.* dev \([^ ]*\).*/\1/p'); do
        [ -e "/sys/class/net/$dev/device" ] || continue
        z=$(firewall-cmd --get-zone-of-interface="$dev" 2>/dev/null) || z=
        if [ -n "$z" ] && [ "$z" != "no zone" ]; then
            echo "$z"
            return 0
        fi
    done
    firewall-cmd --get-default-zone
}

# open_firewall NOMBRE SERVICIO_FIREWALLD PUERTO_TCP (vacío: con ufw no hace falta abrir nada)
open_firewall() {
    mkdir -p "$STATE"
    if has firewall-cmd && firewall-cmd --state >/dev/null 2>&1; then
        z=$(zone)
        # Temporal y permanente por separado: así no hace falta recargar, que borraría reglas ajenas.
        if ! firewall-cmd --zone="$z" --query-service="$2" >/dev/null 2>&1; then
            firewall-cmd --zone="$z" --add-service="$2" >/dev/null
            grep -qxF "runtime $z $2" "$STATE/$1" 2>/dev/null || echo "runtime $z $2" >>"$STATE/$1"
        fi
        if ! firewall-cmd --permanent --zone="$z" --query-service="$2" >/dev/null 2>&1; then
            firewall-cmd --permanent --zone="$z" --add-service="$2" >/dev/null
            grep -qxF "permanent $z $2" "$STATE/$1" 2>/dev/null || echo "permanent $z $2" >>"$STATE/$1"
        fi
    elif [ -n "$3" ] && has ufw && LC_ALL=C ufw status 2>/dev/null | grep -q '^Status: active'; then
        if ! LC_ALL=C ufw status | grep -qE "^$3(/tcp)? +ALLOW"; then
            ufw allow "$3/tcp" comment 'Malus DE (Compartir)' >/dev/null
            echo "ufw - $3" >>"$STATE/$1"
        fi
    fi
}

close_firewall() {
    [ -f "$STATE/$1" ] || return 0
    while read -r kind z what; do
        case "$kind" in
            runtime) firewall-cmd --zone="$z" --remove-service="$what" >/dev/null 2>&1 || true ;;
            permanent) firewall-cmd --permanent --zone="$z" --remove-service="$what" >/dev/null 2>&1 || true ;;
            ufw) ufw delete allow "$what/tcp" >/dev/null 2>&1 || true ;;
        esac
    done <"$STATE/$1"
    rm -f "$STATE/$1"
}

ssh_on() {
    install_for sshd openssh-server openssh-server openssh
    ssh=$(unit ssh.service sshd.service)
    systemctl enable --now "$ssh" >&2
    open_firewall ssh ssh 22
}

ssh_off() {
    # Con activación por socket, parar solo el servicio lo dejaría volver a arrancar.
    for s in ssh.socket sshd.socket; do
        if systemctl is-active --quiet "$s" || systemctl is-enabled --quiet "$s" 2>/dev/null; then
            systemctl disable --now "$s" >&2
        fi
    done
    ssh=$(unit ssh.service sshd.service)
    systemctl disable --now "$ssh" >&2
    close_firewall ssh
}

printing_on() {
    install_for cupsd cups cups cups
    cups=$(unit cups.service)
    systemctl enable --now "$cups" >&2
    # Sin los escáneres se puede imprimir igual: si no se pueden instalar, se sigue.
    (install_for scanimage sane-backends sane-utils sane) || true
    if has dnf; then dnf install -y sane-airscan >&2 || true
    elif has apt-get; then DEBIAN_FRONTEND=noninteractive apt-get install -y sane-airscan >&2 || true
    elif has pacman; then pacman -S --needed --noconfirm sane-airscan >&2 || true
    fi
}

accounts_on() {
    # Sin los archivos (OneDrive, Nextcloud) las cuentas funcionan igual: si no se pueden instalar, se sigue.
    if has dnf; then
        dnf install -y gnome-online-accounts >&2
        dnf install -y gvfs-goa gvfs-fuse >&2 || true
    elif has apt-get; then
        DEBIAN_FRONTEND=noninteractive apt-get install -y gnome-online-accounts >&2
        DEBIAN_FRONTEND=noninteractive apt-get install -y gvfs-backends gvfs-fuse >&2 || true
    elif has pacman; then
        pacman -S --needed --noconfirm gnome-online-accounts >&2
        pacman -S --needed --noconfirm gvfs-goa gvfs-onedrive >&2 || true
    else
        die gnome-online-accounts 11
    fi
}

printers_on() {
    install_for cupsd cups cups cups
    cups=$(unit cups.service)
    systemctl enable --now "$cups" >&2
    cupsctl --share-printers
    # Las colas creadas antes pueden estar marcadas como no compartidas.
    LC_ALL=C lpstat -v 2>/dev/null | sed -n 's/^device for \([^:]*\):.*/\1/p' | while read -r queue; do
        lpadmin -p "$queue" -o printer-is-shared=true || true
    done
    open_firewall printers ipp 631
}

printers_off() {
    # CUPS sigue en marcha: hace falta para imprimir desde este equipo.
    cupsctl --no-share-printers
    close_firewall printers
}

files_on() {
    user=$1
    id -u -- "$user" >/dev/null
    IFS= read -r password || true
    new=$(mktemp)
    trap 'rm -f "$new" "$new.smb" "$new.old"' EXIT
    cat >"$new"

    had_samba=0
    if has smbd; then had_samba=1; fi
    install_for smbd samba samba samba
    smb=$(unit smbd.service smb.service)
    mkdir -p "$ETC/samba"

    # El smb.conf de fábrica comparte la carpeta personal entera de cada usuario ([homes]). Aquí solo
    # se comparte lo elegido, salvo que alguien ya usara Samba antes en este equipo.
    homes=0
    if [ -f "$SHARES" ]; then
        if grep -q '^\[homes\]' "$SHARES"; then homes=1; fi
    elif [ "$had_samba" = 0 ] || ! systemctl is-enabled --quiet "$smb" 2>/dev/null; then
        homes=1
    fi
    if [ "$homes" = 1 ]; then
        printf '\n[homes]\n   available = no\n' >>"$new"
    fi

    if [ -n "$password" ]; then
        printf '%s\n%s\n' "$password" "$password" | smbpasswd -s -a "$user" >&2
        smbpasswd -e "$user" >&2
    elif ! pdbedit -L -u "$user" >/dev/null 2>&1; then
        die "smbpasswd" 10
    fi

    if [ -f "$SMB_CONF" ]; then cp -p "$SMB_CONF" "$new.smb"; else printf '[global]\n' >"$new.smb"; fi
    if [ -f "$SHARES" ]; then cp -p "$SHARES" "$new.old"; fi
    cat "$new" >"$SHARES"
    chmod 644 "$SHARES"
    if ! grep -qF "include = $SHARES" "$SMB_CONF" 2>/dev/null; then
        [ -f "$SMB_CONF" ] || printf '[global]\n' >"$SMB_CONF"
        printf '\n# Carpetas de Ajustes > General > Compartir (Malus DE).\ninclude = %s\n' "$SHARES" >>"$SMB_CONF"
    fi
    if ! testparm -s "$SMB_CONF" >/dev/null 2>&1; then
        cat "$new.smb" >"$SMB_CONF"
        if [ -f "$new.old" ]; then cat "$new.old" >"$SHARES"; else rm -f "$SHARES"; fi
        die "testparm: smb.conf"
    fi

    # SELinux (Fedora) no deja a Samba entrar en /home sin este permiso.
    mkdir -p "$STATE"
    if has selinuxenabled && selinuxenabled && getsebool samba_enable_home_dirs | grep -q 'off$'; then
        setsebool -P samba_enable_home_dirs on
        : >"$STATE/files-selinux"
    fi

    systemctl enable "$smb" >&2
    systemctl reload-or-restart "$smb" >&2
    open_firewall files samba 445
}

files_off() {
    smb=$(unit smbd.service smb.service)
    systemctl disable --now "$smb" >&2
    close_firewall files
    if [ -f "$STATE/files-selinux" ]; then
        setsebool -P samba_enable_home_dirs off || true
        rm -f "$STATE/files-selinux"
    fi
}

# El nombre que Avahi anuncia ahora mismo.
announced() {
    busctl --system call org.freedesktop.Avahi / org.freedesktop.Avahi.Server GetHostName 2>/dev/null |
        sed -n 's/^s "\(.*\)"$/\1/p'
}

announce() {
    install_for avahi-daemon avahi avahi-daemon avahi
    systemctl enable --now avahi-daemon.service >&2
    # Avahi solo lee el nombre del equipo al arrancar. Decírselo no corta a quien lo esté usando;
    # reiniciarlo, sí, y queda para cuando no lo acepte.
    if [ "$(announced)" != "$1" ]; then
        busctl --system call org.freedesktop.Avahi / org.freedesktop.Avahi.Server SetHostName s "$1" >/dev/null 2>&1 ||
            systemctl restart avahi-daemon.service >&2
    fi
    # Con ufw no hace falta: sus reglas de fábrica ya dejan pasar mDNS.
    open_firewall hostname mdns ''
}

hostname_set() {
    case "$1" in
        '' | -* | *- | *[!A-Za-z0-9-]*) die "hostname: $1" 2 ;;
    esac
    hostnamectl set-hostname "$1" >&2
    # Sin `||`: dentro de una condición `set -e` no actuaría.
    set +e
    (set -e; announce "$1")
    code=$?
    set -e
    [ "$code" = 0 ] || die "avahi" 12
}

case "${1:-} ${2:-}" in
    "ssh on") ssh_on ;;
    "ssh off") ssh_off ;;
    "printing on") printing_on ;;
    "printing windows") install_for smbclient samba-client smbclient smbclient ;;
    "accounts on") accounts_on ;;
    "printers on") printers_on ;;
    "printers off") printers_off ;;
    "files on") files_on "${3:?}" ;;
    "files off") files_off ;;
    "hostname set") hostname_set "${3:-}" ;;
    *) die "uso: $0 ssh|printers|files on|off, printing on|windows, accounts on, hostname set NOMBRE" 2 ;;
esac
