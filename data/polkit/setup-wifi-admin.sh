#!/bin/sh
# Malus DE: prepara «Solicitar la autorización del administrador» de Ajustes > Wi-Fi > Avanzado.
# Uso (como root): setup-wifi-admin.sh <ruta de 49-malus-de-wifi.rules | -> [change_networks: 0|1] [toggle_wifi: 0|1]
# Lo ejecutan install-session.sh y Ajustes con pkexec. La carpeta /var/lib/malus-de/wifi-admin
# es 0755 propiedad de root:root (ADR 0024, M9) para que ni la propia sesión ni otros usuarios
# puedan borrar o plantar los marcadores sin contraseña de administrador.
set -eu
RULES_SRC="$1"
CHANGE_NET="${2:-}"
TOGGLE_WIFI="${3:-}"
FLAG_DIR=/var/lib/malus-de/wifi-admin

install -d -m 755 -o root -g root /var/lib/malus-de
install -d -m 755 -o root -g root "$FLAG_DIR"
chown root:root "$FLAG_DIR"
chmod 755 "$FLAG_DIR"
RULES_DST=/etc/polkit-1/rules.d/49-malus-de-wifi.rules
if [ "$RULES_SRC" = "-" ]; then
    # polkitd solo carga *.rules: el archivo a medio escribir no cuenta hasta el mv.
    umask 022
    cat >"$RULES_DST.malus-new"
    chown root:root "$RULES_DST.malus-new"
    chmod 644 "$RULES_DST.malus-new"
    mv -f "$RULES_DST.malus-new" "$RULES_DST"
else
    install -m 644 -o root -g root "$RULES_SRC" "$RULES_DST"
fi

apply_flag() {
    name="$1"
    val="$2"
    case "$val" in
        1)
            umask 022
            : >"$FLAG_DIR/$name"
            chown root:root "$FLAG_DIR/$name"
            chmod 644 "$FLAG_DIR/$name"
            ;;
        0)
            rm -f "$FLAG_DIR/$name"
            ;;
    esac
}
[ -n "$CHANGE_NET" ] && apply_flag "change-networks" "$CHANGE_NET"
[ -n "$TOGGLE_WIFI" ] && apply_flag "toggle-wifi" "$TOGGLE_WIFI"

# Con SELinux, polkitd (policykit_t) no puede ver archivos var_lib_t: la carpeta lleva la
# etiqueta de los datos de polkit, que también heredan los archivos dentro.
if command -v selinuxenabled >/dev/null 2>&1 && selinuxenabled; then
    if command -v semanage >/dev/null 2>&1; then
        semanage fcontext -a -t policykit_var_lib_t "$FLAG_DIR(/.*)?" 2>/dev/null ||
            semanage fcontext -m -t policykit_var_lib_t "$FLAG_DIR(/.*)?"
        restorecon -R "$FLAG_DIR"
    else
        chcon -R -t policykit_var_lib_t "$FLAG_DIR"
    fi
fi
