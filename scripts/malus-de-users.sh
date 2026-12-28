#!/bin/sh
# Ajustes > Usuarios y grupos: las cuentas de este equipo. Como root (Ajustes lo lanza con pkexec).
#
# Uso: malus-de-users.sh create admin|standard|sharing NOMBRE   < nombre completo, contraseña y pista (una por línea)
#      malus-de-users.sh password NOMBRE                        < contraseña y pista
#      malus-de-users.sh edit NOMBRE admin|standard|same        < nombre completo (vacío: el que tenía)
#      malus-de-users.sh picture NOMBRE                         < un PNG en base64
#      malus-de-users.sh delete NOMBRE archive|keep|erase
#      malus-de-users.sh group add|members NOMBRE               < sus miembros, uno por línea
#      malus-de-users.sh group delete NOMBRE
#      malus-de-users.sh autologin on NOMBRE
#      malus-de-users.sh autologin off
#      malus-de-users.sh guest on                               < nombre que se enseña
#      malus-de-users.sh guest off
#      malus-de-users.sh servers install
#      malus-de-users.sh emoji install
#
# Las contraseñas llegan por la entrada estándar, nunca como argumento, que cualquiera puede leer en /proc.
#
# delete: archive guarda la carpeta de inicio en «deleted-users», junto a ella; keep la deja; erase la borra.
#
# guest: una cuenta sin contraseña cuya carpeta de inicio vive en memoria. systemd la monta al entrar y la
#        quita al salir, así que no queda nada de lo que se haya hecho.
#
# Los errores que Ajustes sabe explicar salen como «@clave»; los demás, con el texto del programa que falló.
set -eu
umask 022

SHARING_GROUP=malus-sharing
GUEST=malus-guest
HINTS=/var/lib/malus-de/password-hints
PICTURES=/var/lib/AccountsService/icons
GREETD=/etc/greetd/config.toml
UNITS=/etc/systemd/system
LOGIND=/etc/systemd/logind.conf.d/50-malus-guest.conf

die() {
    echo "$1" >&2
    exit "${2:-1}"
}

has() { command -v "$1" >/dev/null 2>&1; }

exists() { getent passwd "$1" >/dev/null; }

# field NOMBRE N: el campo N de su línea de /etc/passwd.
field() { getent passwd "$1" | cut -d: -f"$2"; }

# Un nombre de cuenta o de grupo que acepta cualquier distribución.
check_name() {
    case "$1" in
        '' | [!a-z_]* | *[!a-z0-9_-]*) die '@bad_name' ;;
    esac
    [ "${#1}" -le 32 ] || die '@bad_name'
}

# Solo cuentas de personas: ni las del sistema ni la de invitado.
check_person() {
    check_name "$1"
    exists "$1" || die '@missing'
    uid=$(field "$1" 3)
    if [ "$uid" -lt 1000 ] || [ "$uid" -ge 65534 ] || [ "$1" = "$GUEST" ]; then die '@missing'; fi
}

# El grupo que administra: «sudo» en Debian y Ubuntu, «wheel» en las demás.
admin_group() {
    for g in sudo wheel; do
        if getent group "$g" >/dev/null; then
            echo "$g"
            return 0
        fi
    done
    die '@no_admin_group'
}

members() { getent group "$1" | cut -d: -f4 | tr ',' '\n' | sed '/^$/d'; }

is_member() { members "$1" | grep -qxF -- "$2"; }

# Quitar a quien administra: ni a uno mismo ni al último.
check_not_last() {
    if [ "${PKEXEC_UID:-}" = "$(field "$1" 3)" ]; then die '@yourself'; fi
    for g in sudo wheel; do
        if is_member "$g" "$1" && ! members "$g" | grep -vxF -- "$1" | grep -q .; then die '@last_admin'; fi
    done
}

# La sesión de alguien que acaba de salir tarda unos segundos en cerrarse del todo.
check_logged_out() {
    has pgrep || return 0
    pgrep -u "$1" >/dev/null || return 0
    if loginctl list-sessions --no-legend 2>/dev/null | awk '{print $3}' | grep -qxF -- "$1"; then die '@logged_in'; fi
    loginctl terminate-user "$1" >/dev/null 2>&1 || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        pgrep -u "$1" >/dev/null || return 0
        sleep 0.5
    done
    die '@logged_in'
}

relabel() {
    if has restorecon; then restorecon -R "$@" >/dev/null 2>&1 || true; fi
}

set_password() { printf '%s:%s\n' "$1" "$2" | chpasswd >&2; }

# set_hint NOMBRE PISTA [SE_ENSEÑA]: la leen la pantalla de bloqueo y la de inicio de sesión. Es de su dueño, que
# así la cambia sin permiso de administrador. La primera línea dice si se enseña.
set_hint() {
    show=${3:-}
    if [ -z "$show" ] && [ -f "$HINTS/$1" ]; then show=$(head -n 1 "$HINTS/$1"); fi
    if [ "$show" != 1 ]; then show=0; fi
    mkdir -p "$HINTS"
    printf '%s\n%s\n' "$show" "$2" >"$HINTS/.$1.new"
    chown "$1:" "$HINTS/.$1.new"
    mv -f "$HINTS/.$1.new" "$HINTS/$1"
    relabel "$HINTS"
}

create() {
    kind=$1 user=$2
    check_name "$user"
    if exists "$user" || getent group "$user" >/dev/null; then die '@exists'; fi
    IFS= read -r full
    IFS= read -r password
    IFS= read -r hint || true
    [ -n "$password" ] || die '@no_password'
    if [ "$kind" = sharing ]; then
        # Solo entra a las carpetas compartidas: ni sesión ni carpeta de inicio.
        if ! has smbpasswd || [ ! -f /etc/samba/smb.conf ]; then die '@no_samba'; fi
        getent group "$SHARING_GROUP" >/dev/null || groupadd -r "$SHARING_GROUP" >&2
        useradd -M -d /nonexistent -s "$(command -v nologin || echo /usr/sbin/nologin)" -c "$full" -G "$SHARING_GROUP" "$user" >&2
        if ! printf '%s\n%s\n' "$password" "$password" | smbpasswd -s -a "$user" >&2; then
            userdel "$user" >/dev/null 2>&1 || true
            die 'smbpasswd'
        fi
        return 0
    fi
    set -- -m -c "$full"
    # En Debian, useradd pone /bin/sh si no se le dice otra cosa.
    if [ -x /bin/bash ]; then set -- "$@" -s /bin/bash; fi
    if [ "$kind" = admin ]; then
        group=$(admin_group)
        set -- "$@" -G "$group"
    fi
    useradd "$@" "$user" >&2
    if ! set_password "$user" "$password"; then
        userdel -r "$user" >/dev/null 2>&1 || true
        die 'chpasswd'
    fi
    if [ -n "$hint" ]; then set_hint "$user" "$hint" 1; fi
}

password() {
    check_person "$1"
    IFS= read -r password
    IFS= read -r hint || true
    [ -n "$password" ] || die '@no_password'
    if is_member "$SHARING_GROUP" "$1"; then
        printf '%s\n%s\n' "$password" "$password" | smbpasswd -s -a "$1" >&2
        return 0
    fi
    set_password "$1" "$password"
    # La pista anterior era de la otra contraseña. Si su dueño las tenía a la vista, se respeta.
    show=
    own=$(field "$1" 6)/.config/malus-de/lockscreen.toml
    if [ ! -f "$HINTS/$1" ] && grep -q '^show_password_hints = true' "$own" 2>/dev/null; then show=1; fi
    if [ -n "$hint" ] || [ -f "$HINTS/$1" ] || [ -n "$show" ]; then set_hint "$1" "$hint" $show; fi
}

edit() {
    check_person "$1"
    IFS= read -r full || true
    case "$2" in
        admin)
            group=$(admin_group)
            is_member "$group" "$1" || usermod -aG "$group" "$1" >&2
            ;;
        standard)
            check_not_last "$1"
            for g in sudo wheel; do
                if is_member "$g" "$1"; then gpasswd -d "$1" "$g" >&2; fi
            done
            ;;
        same) ;;
        *) die "edit: $2" 2 ;;
    esac
    if [ -n "$full" ]; then
        # Detrás de la primera coma van el despacho y los teléfonos: se quedan como están.
        rest=$(field "$1" 5 | sed -n 's/^[^,]*,/,/p')
        usermod -c "$full$rest" "$1" >&2
    fi
}

picture() {
    check_person "$1"
    mkdir -p "$PICTURES"
    new=$(mktemp "$PICTURES/.malus.XXXXXX")
    trap 'rm -f "${new:?}"' EXIT
    head -c 6000000 | base64 -d >"$new" 2>/dev/null || die '@bad_picture'
    # La firma de un PNG.
    [ "$(head -c 8 "$new" | od -An -tx1 | tr -d ' \n')" = 89504e470d0a1a0a ] || die '@bad_picture'
    chown "$1:" "$new"
    chmod 644 "$new"
    mv -f "$new" "$PICTURES/$1"
    relabel "$PICTURES"
    # AccountsService, donde lo hay, dice qué imagen usar.
    account=/var/lib/AccountsService/users/$1
    if [ -f "$account" ]; then
        sed -i '/^Icon=/d' "$account"
        sed -i "s|^\[User\]\$|&\nIcon=$PICTURES/$1|" "$account"
    fi
}

delete() {
    user=$1
    check_person "$user"
    check_not_last "$user"
    check_logged_out "$user"
    home=$(field "$user" 6)
    case "$home" in
        /*/*) ;;
        *) home= ;;
    esac
    if [ -z "$home" ] || [ ! -d "$home" ] || [ "$(stat -c %u "$home")" != "$(field "$user" 3)" ]; then home=; fi
    if [ "$2" = archive ] && [ -n "$home" ]; then
        # Si no cabe, se para antes de haber borrado nada.
        store=$(dirname "$home")/deleted-users
        mkdir -p "$store"
        chmod 700 "$store"
        file=$store/$user-$(date +%Y-%m-%d-%H%M%S).tar.gz
        if ! tar -C "$(dirname "$home")" -czf "$file" "$(basename "$home")" >&2; then
            rm -f "${file:?}"
            die '@no_archive'
        fi
        chmod 600 "$file"
    fi
    if [ "$(autologin_user)" = "$user" ]; then autologin_off; fi
    if has smbpasswd; then smbpasswd -x "$user" >/dev/null 2>&1 || true; fi
    loginctl disable-linger "$user" >/dev/null 2>&1 || true
    if [ "$2" = keep ] || [ -z "$home" ]; then userdel "$user" >&2; else userdel -r "$user" >&2; fi
    rm -f "${PICTURES:?}/${user:?}" "${HINTS:?}/${user:?}" "/var/lib/AccountsService/users/${user:?}"
}

# ---- Grupos ----

check_group() {
    check_name "$1"
    gid=$(getent group "$1" | cut -d: -f3)
    if [ -z "$gid" ] || [ "$gid" -lt 1000 ] || [ "$gid" -ge 65534 ]; then die '@missing'; fi
}

group_members() {
    list=
    while IFS= read -r member; do
        [ -n "$member" ] || continue
        check_person "$member"
        list=${list:+$list,}$member
    done
    gpasswd -M "$list" "$1" >&2
}

group() {
    check_name "$2"
    case "$1" in
        add)
            if getent group "$2" >/dev/null || exists "$2"; then die '@exists'; fi
            groupadd "$2" >&2
            group_members "$2"
            ;;
        members)
            check_group "$2"
            group_members "$2"
            ;;
        delete)
            check_group "$2"
            groupdel "$2" >&2
            ;;
        *) die "group: $1" 2 ;;
    esac
}

# ---- Entrar sin contraseña ----

manager() { basename "$(readlink -f "$UNITS/display-manager.service")" .service; }

gdm_conf() {
    for f in /etc/gdm/custom.conf /etc/gdm3/custom.conf /etc/gdm3/daemon.conf; do
        if [ -f "$f" ]; then
            echo "$f"
            return 0
        fi
    done
}

autologin_user() {
    case "$(manager)" in
        greetd) awk -F'"' '/^[ \t]*\[/ { on = /^[ \t]*\[initial_session\]/ } on && /^[ \t]*user[ \t]*=/ { print $2 }' "$GREETD" 2>/dev/null || true ;;
        gdm | gdm3)
            f=$(gdm_conf)
            [ -z "$f" ] || sed -n 's/^AutomaticLogin=//p' "$f"
            ;;
    esac
}

# rewrite ARCHIVO < contenido nuevo: conserva permisos y etiqueta.
rewrite() {
    new=$(mktemp)
    cat >"$new"
    if [ ! -s "$new" ]; then
        rm -f "${new:?}"
        die "$1"
    fi
    cat "$new" >"$1"
    rm -f "${new:?}"
}

greetd_without() {
    awk '/^[ \t]*\[/ { skip = /^[ \t]*\[initial_session\]/ } skip { next } { line[++n] = $0 } END { while (n && line[n] ~ /^[ \t]*$/) n--; for (i = 1; i <= n; i++) print line[i] }' "$GREETD"
}

gdm_with() {
    awk -v user="$2" '
        function put() { if (user != "") { print "AutomaticLoginEnable=True"; print "AutomaticLogin=" user }; done = 1 }
        /^[ \t]*AutomaticLogin(Enable)?[ \t]*=/ { next }
        { print }
        /^\[daemon\]/ && !done { put() }
        END { if (!done && user != "") { print ""; print "[daemon]"; put() } }' "$1"
}

# La orden de la sesión sale de un archivo del sistema, no de quien lo pide.
session_command() {
    for f in /usr/local/share/wayland-sessions/malus.desktop /usr/share/wayland-sessions/malus.desktop; do
        [ -f "$f" ] || continue
        sed -n 's/^Exec=//p' "$f" | sed 's/ *%[a-zA-Z]//g' | head -n 1
        return 0
    done
}

autologin_on() {
    check_person "$1"
    case "$(manager)" in
        greetd)
            command=$(session_command)
            case "$command" in
                '' | *'"'* | *'\'*) die '@autologin_unsupported' ;;
            esac
            [ -w "$GREETD" ] || die '@autologin_unsupported'
            { greetd_without; printf '\n[initial_session]\ncommand = "%s"\nuser = "%s"\n' "$command" "$1"; } | rewrite "$GREETD"
            ;;
        gdm | gdm3)
            f=$(gdm_conf)
            [ -n "$f" ] || die '@autologin_unsupported'
            gdm_with "$f" "$1" | rewrite "$f"
            ;;
        *) die '@autologin_unsupported' ;;
    esac
}

autologin_off() {
    case "$(manager)" in
        greetd) greetd_without | rewrite "$GREETD" ;;
        gdm | gdm3)
            f=$(gdm_conf)
            [ -z "$f" ] || gdm_with "$f" '' | rewrite "$f"
            ;;
    esac
}

# ---- Invitado ----

guest_on() {
    IFS= read -r full || true
    if ! exists "$GUEST"; then
        useradd -M -d "/home/$GUEST" -c "${full:-Guest}" "$GUEST" >&2
        if [ -x /bin/bash ]; then usermod -s /bin/bash "$GUEST" >&2; fi
    fi
    passwd -d "$GUEST" >&2
    uid=$(field "$GUEST" 3) gid=$(field "$GUEST" 4) home=$(field "$GUEST" 6)
    mkdir -p "$home"
    relabel "$home"
    options=mode=0700,uid=$uid,gid=$gid,size=50%,nosuid,nodev
    if has selinuxenabled && selinuxenabled; then
        options=$options,rootcontext=$(matchpathcon -n "$home" 2>/dev/null || echo system_u:object_r:user_home_dir_t:s0)
    fi
    # En una unidad de systemd, «%» se escribe doble.
    options=$(printf '%s' "$options" | sed 's/%/%%/g')
    cat >"$UNITS/malus-guest-home.service" <<UNIT
# Lo escribe Ajustes > Usuarios y grupos al activar la cuenta de invitado, y lo quita al desactivarla.
[Unit]
Description=Carpeta de inicio de la cuenta de invitado, en memoria (Malus DE)
StopWhenUnneeded=yes

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=$(command -v mount) -t tmpfs -o $options malus-guest $home
ExecStart=/bin/sh -c 'cp -r /etc/skel/. $home/ && chown -R $uid:$gid $home'
ExecStop=-$(command -v umount) -l $home
ExecStop=-$(command -v find) /tmp /var/tmp /dev/shm -xdev -depth -uid $uid -delete
UNIT
    mkdir -p "$UNITS/user-runtime-dir@$uid.service.d"
    cat >"$UNITS/user-runtime-dir@$uid.service.d/malus-guest.conf" <<UNIT
[Unit]
Requires=malus-guest-home.service
After=malus-guest-home.service
UNIT
    systemctl daemon-reload >&2
    # Lo que siga abierto al salir mantendría la carpeta montada. Si ya se cierra lo de todos, no hay nada que añadir.
    if [ "$(busctl get-property org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager KillUserProcesses 2>/dev/null)" != 'b true' ]; then
        mkdir -p "$(dirname "$LOGIND")"
        printf '# Cuenta de invitado de Malus DE.\n[Login]\nKillUserProcesses=yes\nKillOnlyUsers=%s\n' "$GUEST" >"$LOGIND"
        systemctl reload systemd-logind.service >/dev/null 2>&1 || true
    fi
}

guest_off() {
    exists "$GUEST" || return 0
    check_logged_out "$GUEST"
    uid=$(field "$GUEST" 3) home=$(field "$GUEST" 6)
    systemctl stop malus-guest-home.service >/dev/null 2>&1 || true
    userdel "$GUEST" >&2
    rm -f "${UNITS:?}/malus-guest-home.service" "${UNITS:?}/user-runtime-dir@${uid:?}.service.d/malus-guest.conf"
    rmdir "$UNITS/user-runtime-dir@$uid.service.d" "$home" 2>/dev/null || true
    systemctl daemon-reload >&2
    if [ -f "$LOGIND" ]; then
        rm -f "${LOGIND:?}"
        systemctl reload systemd-logind.service >/dev/null 2>&1 || true
    fi
}

# ---- Servidores de cuentas ----

servers_install() {
    if has dnf; then
        dnf install -y realmd sssd adcli oddjob oddjob-mkhomedir samba-common-tools >&2
    elif has apt-get; then
        DEBIAN_FRONTEND=noninteractive apt-get install -y realmd sssd sssd-tools adcli libnss-sss libpam-sss samba-common-bin >&2
    else
        die realmd 11
    fi
}

# ---- Imagen de la cuenta ----

emoji_install() {
    if has dnf; then
        dnf install -y google-noto-color-emoji-fonts >&2
    elif has apt-get; then
        DEBIAN_FRONTEND=noninteractive apt-get install -y fonts-noto-color-emoji >&2
    else
        die 'Noto Color Emoji' 11
    fi
}

case "${1:-} ${2:-}" in
    "create admin" | "create standard" | "create sharing") create "$2" "${3:-}" ;;
    "password "*) password "$2" ;;
    "edit "*) edit "$2" "${3:-}" ;;
    "picture "*) picture "$2" ;;
    "delete "*)
        case "${3:-}" in
            archive | keep | erase) delete "$2" "$3" ;;
            *) die "delete: ${3:-}" 2 ;;
        esac
        ;;
    "group "*) group "$2" "${3:-}" ;;
    "autologin on") autologin_on "${3:-}" ;;
    "autologin off") autologin_off ;;
    "guest on") guest_on ;;
    "guest off") guest_off ;;
    "servers install") servers_install ;;
    "emoji install") emoji_install ;;
    *) die "uso: $0 create|password|edit|picture|delete|group|autologin|guest|servers|emoji …" 2 ;;
esac
