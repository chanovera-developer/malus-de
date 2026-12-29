#!/bin/sh
# El filtro de sitios web de Tiempo en pantalla (Ajustes). Lo ejecuta Ajustes como administrador.
#
#   malus-de-web-filter set     lee por la entrada una línea con las políticas de Chromium, otra con las de
#                               Firefox (vacías, para quitarlas) y, detrás, lo que se eligió
#
# Solo escribe en los archivos de abajo.
set -eu
umask 022
PATH=/usr/sbin:/usr/bin:/sbin:/bin

root=${MALUS_ROOT:-}
name=malus-de-web-filter.json

fail() {
    echo "$1" >&2
    exit 1
}

# Deja $2 en el archivo $1, o lo quita si está vacío.
put() {
    if [ -z "$2" ]; then
        rm -f -- "$1"
        return
    fi
    mkdir -p -- "$(dirname -- "$1")"
    printf '%s\n' "$2" > "$1.malus-new"
    mv -f -- "$1.malus-new" "$1"
}

is_object() {
    case $1 in '' | '{'*'}') ;; *) return 1 ;; esac
}

[ "${1:-}" = set ] && [ $# -eq 1 ] || fail "uso: malus-de-web-filter set"
IFS= read -r chromium || fail "falta la política de Chromium"
IFS= read -r firefox || fail "falta la política de Firefox"
state=$(cat)
is_object "$chromium" && is_object "$firefox" || fail "la política no es válida"

for dir in chromium opt/chrome brave opt/edge vivaldi; do
    put "$root/etc/$dir/policies/managed/$name" "$chromium"
done
put "$root/etc/firefox/policies/policies.json" "$firefox"
put "$root/var/lib/malus-de/web-filter" "$state"
