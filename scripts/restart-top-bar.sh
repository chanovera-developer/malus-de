#!/usr/bin/env bash
# Recompila (release) y reinicia la barra superior de Malus DE sin cerrar la sesión.
# Uso:  scripts/restart-top-bar.sh          → compila y reinicia
#       scripts/restart-top-bar.sh --no-build → sólo reinicia
set -euo pipefail

cd "$(dirname "$0")/.."

if [[ "${1:-}" != "--no-build" ]]; then
    cargo build --release -p malus-de-top-bar
fi

# pkill -x no sirve: el nombre supera los 15 caracteres que guarda el kernel.
pkill -f "target/release/malus-de-top-bar" 2>/dev/null || true
sleep 0.3

WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-1}" \
GDK_BACKEND=wayland \
GSK_RENDERER=cairo \
    setsid -f ./target/release/malus-de-top-bar >/dev/null 2>&1

echo "malus-de-top-bar reiniciada."
