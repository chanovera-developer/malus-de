#!/bin/sh
# Configura el módulo del kernel `v4l2loopback` de forma persistente para usar
# la cámara de un teléfono Android como webcam en Malus DE (ADR 0019, Fase 2b).
# Se ejecuta como root a través de `pkexec`.
set -eu

mkdir -p /etc/modules-load.d /etc/modprobe.d

cat <<'EOF' >/etc/modules-load.d/malus-phone-camera.conf
v4l2loopback
EOF

cat <<'EOF' >/etc/modprobe.d/malus-phone-camera.conf
options v4l2loopback exclusive_caps=1 card_label="Cámara del teléfono"
EOF

# Si ya estaba cargado con otros parámetros, recargar solo si no está en uso.
if grep -q '^v4l2loopback ' /proc/modules 2>/dev/null; then
    modprobe -r v4l2loopback 2>/dev/null || true
fi

modprobe v4l2loopback exclusive_caps=1 card_label="Cámara del teléfono"
echo "Cámara virtual «Cámara del teléfono» lista."
