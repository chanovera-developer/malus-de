#!/bin/sh
# Abre el puerto de Malus Link (LocalSend) en el cortafuegos: 53317 por TCP para los archivos
# y por UDP para que los equipos se encuentren. Lo usa install-session.sh, como root.
#
# firewalld: solo la zona predeterminada; las redes que el administrador haya puesto en otra
#            zona no cambian. No recarga, para no borrar reglas temporales ajenas.
# ufw:       solo si está activo.
# Sin ninguno de los dos no hace nada. Sale con 1 si el cortafuegos rechaza la regla.
#
# Para cerrarlo: firewall-cmd [--permanent] --remove-port=53317/tcp --remove-port=53317/udp
#                ufw delete allow 53317/tcp; ufw delete allow 53317/udp
set -eu

PORT=53317

if command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
    zone="$(firewall-cmd --get-default-zone)"
    for scope in "" --permanent; do
        # shellcheck disable=SC2086 # $scope vacío no debe pasar como argumento
        firewall-cmd $scope --zone="$zone" --add-port="$PORT/tcp" --add-port="$PORT/udp" >/dev/null
    done
    echo "firewalld, zona $zone"
elif command -v ufw >/dev/null 2>&1 && LC_ALL=C ufw status 2>/dev/null | grep -q '^Status: active'; then
    for proto in tcp udp; do
        ufw allow "$PORT/$proto" comment 'Malus Link (LocalSend)' >/dev/null
    done
    echo "ufw"
else
    echo "sin cortafuegos activo"
fi
