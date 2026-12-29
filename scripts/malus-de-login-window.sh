#!/bin/sh
# Ajustes > Pantalla bloqueada: lo que enseña la ventana de inicio de sesión. Como root (Ajustes lo lanza
# con pkexec).
#
# Uso: malus-de-login-window.sh mode list|name
#      malus-de-login-window.sh power on|off
#      malus-de-login-window.sh message on        < el mensaje, en una línea
#      malus-de-login-window.sh message off
#      malus-de-login-window.sh aids none|AYUDA[,AYUDA…]
#
# AYUDA: reader, zoom, keyboard, sticky, slow o mouse.
#
# Queda en un archivo que puede leer cualquiera, porque la ventana sale antes de entrar en ninguna cuenta.
set -eu
umask 022

DIR=/var/lib/malus-de
FILE=$DIR/login-window

usage() {
    echo '@usage' >&2
    exit 2
}

# keep CLAVE VALOR: cambia esa línea y conserva las demás.
keep() {
    install -d -m 0755 "$DIR"
    new=$(mktemp "$FILE.XXXXXX")
    trap 'rm -f "$new"' EXIT
    { grep -v "^$1=" "$FILE" 2>/dev/null || true; } >"$new"
    printf '%s=%s\n' "$1" "$2" >>"$new"
    chmod 0644 "$new"
    mv -f "$new" "$FILE"
    if command -v restorecon >/dev/null 2>&1; then restorecon "$FILE" || true; fi
}

[ $# -eq 2 ] || usage
case "$1 $2" in
    'mode list' | 'mode name') keep mode "$2" ;;
    'power on' | 'power off') keep power "$2" ;;
    'message off') keep message '' ;;
    'message on')
        text=$(head -c 1200 | tr '\n\r\t' '   ' | tr -d '\000-\037\177')
        [ -n "$text" ] || usage
        keep message "$text"
        ;;
    'aids none') keep aids none ;;
    aids\ *)
        rest=$2,
        while [ -n "$rest" ]; do
            case "${rest%%,*}" in
                reader | zoom | keyboard | sticky | slow | mouse) ;;
                *) usage ;;
            esac
            rest=${rest#*,}
        done
        keep aids "$2"
        ;;
    *) usage ;;
esac
