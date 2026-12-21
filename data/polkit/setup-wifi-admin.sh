#!/bin/sh
# Malus DE: prepara «Solicitar la autorización del administrador» de Ajustes > Wi-Fi > Avanzado.
# Uso (como root): setup-wifi-admin.sh <ruta de 49-malus-de-wifi.rules | ->
# Lo ejecutan install-session.sh y, en instalaciones anteriores, Ajustes con pkexec. Ajustes
# pasa «-» y la regla por la entrada estándar: un archivo del usuario en /tmp podría
# cambiarse mientras se pide la contraseña (ADR 0024, M1).
set -eu
RULES_SRC="$1"
FLAG_DIR=/var/lib/malus-de/wifi-admin

install -d -m 755 /var/lib/malus-de
install -d -m 1777 "$FLAG_DIR"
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
