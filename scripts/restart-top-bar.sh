#!/usr/bin/env bash
# Recompila (release) y reinicia el shell unificado (malus-de-shell) sin cerrar la sesión.
# Uso:  scripts/restart-top-bar.sh          → compila y reinicia
#       scripts/restart-top-bar.sh --no-build → sólo reinicia
set -euo pipefail

cd "$(dirname "$0")/.."

if [[ "${1:-}" != "--no-build" ]]; then
    cargo build --release -p malus-de-shell
fi

pkill -f "malus-de-shell" 2>/dev/null || true
sleep 0.3

WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-1}" \
GDK_BACKEND=wayland \
    setsid -f ./target/release/malus-de-shell >/dev/null 2>&1

echo "malus-de-shell reiniciado."
