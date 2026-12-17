#!/bin/sh
# Malus DE: prepara «Solicitar la autorización del administrador» de Ajustes > Wi-Fi > Avanzado.
# Uso (como root): setup-wifi-admin.sh <ruta de 49-malus-de-wifi.rules>
# Lo ejecutan install-session.sh y, en instalaciones anteriores, Ajustes con pkexec.
set -eu
RULES_SRC="$1"
FLAG_DIR=/var/lib/malus-de/wifi-admin

install -d -m 755 /var/lib/malus-de
install -d -m 1777 "$FLAG_DIR"
install -m 644 -o root -g root "$RULES_SRC" /etc/polkit-1/rules.d/49-malus-de-wifi.rules

# Con SELinux, polkitd (policykit_t) no puede ver archivos var_lib_t: la carpeta lleva la
# etiqueta de los datos de polkit, que también heredan los archivos que crean los usuarios.
if command -v selinuxenabled >/dev/null 2>&1 && selinuxenabled; then
    if command -v semanage >/dev/null 2>&1; then
        semanage fcontext -a -t policykit_var_lib_t "$FLAG_DIR(/.*)?" 2>/dev/null ||
            semanage fcontext -m -t policykit_var_lib_t "$FLAG_DIR(/.*)?"
        restorecon -R "$FLAG_DIR"
    else
        chcon -R -t policykit_var_lib_t "$FLAG_DIR"
    fi
fi
