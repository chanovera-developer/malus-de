#!/bin/sh
# Abre el puerto de Malus Link (LocalSend) en el cortafuegos: 53317 por TCP para los archivos
# y por UDP para que los equipos se encuentren. Como root: lo usa install-session.sh, y Malus Link
# con pkexec cuando el usuario pulsa «Permitir» (crates/link/src/firewall.rs).
#
# Uso: malus-de-link-firewall.sh [zona de firewalld]
#
# firewalld: solo la zona indicada o, sin ella, la predeterminada; las demás no cambian. No
#            recarga, para no borrar reglas temporales ajenas. Apunta la zona en una marca, porque
#            según la política de polkit leer las reglas pide la contraseña.
# ufw:       solo si está activo. Deja una marca, porque solo root puede leer sus reglas.
# Sin ninguno de los dos no hace nada. Sale con 1 si el cortafuegos rechaza la regla.
#
# Para cerrarlo: firewall-cmd [--permanent] --remove-port=53317/tcp --remove-port=53317/udp;
#                quitar la zona de /var/lib/malus-de/link-firewalld-zones
#                ufw delete allow 53317/tcp; ufw delete allow 53317/udp;
#                rm -f /var/lib/malus-de/link-ufw-allowed
set -eu

PORT=53317
KDC_RANGE=1714-1764
UFW_MARKER=/var/lib/malus-de/link-ufw-allowed
ZONES_MARKER=/var/lib/malus-de/link-firewalld-zones
WITH_KDC=0
ZONE_ARG=""
for arg in "$@"; do
    if [ "$arg" = "--with-kdeconnect" ]; then
        WITH_KDC=1
    else
        ZONE_ARG="$arg"
    fi
done

if command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
    zone="${ZONE_ARG:-$(firewall-cmd --get-default-zone)}"
    for scope in "" --permanent; do
        # shellcheck disable=SC2086 # $scope vacío no debe pasar como argumento
        firewall-cmd $scope --zone="$zone" --add-port="$PORT/tcp" --add-port="$PORT/udp" >/dev/null
        if [ "$WITH_KDC" = "1" ]; then
            # shellcheck disable=SC2086
            firewall-cmd $scope --zone="$zone" --add-port="$KDC_RANGE/tcp" --add-port="$KDC_RANGE/udp" >/dev/null
        fi
    done
    if ! grep -qxF -- "$zone" "$ZONES_MARKER" 2>/dev/null; then
        (umask 022 && mkdir -p "${ZONES_MARKER%/*}" && echo "$zone" >>"$ZONES_MARKER") || true
    fi
    echo "firewalld, zona $zone"
elif command -v ufw >/dev/null 2>&1 && LC_ALL=C ufw status 2>/dev/null | grep -q '^Status: active'; then
    for proto in tcp udp; do
        ufw allow "$PORT/$proto" comment 'Malus Link (LocalSend)' >/dev/null
        if [ "$WITH_KDC" = "1" ]; then
            ufw allow "1714:1764/$proto" comment 'Malus Link (KDE Connect)' >/dev/null
        fi
    done
    (umask 022 && mkdir -p "${UFW_MARKER%/*}" && : >"$UFW_MARKER") || true
    echo "ufw"
else
    echo "sin cortafuegos activo"
fi
