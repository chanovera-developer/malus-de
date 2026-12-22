#!/usr/bin/env bash
# Llena el Centro de Notificaciones con avisos falsos, uno de cada tipo, para revisar su aspecto.
# Se quedan en la lista hasta que se borran o se cierra sesión. Los botones no hacen nada real.
#
#   scripts/test-notifications.sh            uno de cada tipo
#   scripts/test-notifications.sh llegada    espera 6 s y manda tres, para verlos entrar con el
#                                            centro abierto
#   scripts/test-notifications.sh muchas     20 avisos sueltos, para probar el desplazamiento
#   scripts/test-notifications.sh pregunta   «¿Seguir recibiendo…?», como si «Prueba Reporte» llevara
#                                            cinco días avisando sin que nadie abra nada. Contestar
#                                            cambia de verdad la regla de esa app falsa en Ajustes
set -euo pipefail

LAST_ID=0
# enviar APP ICONO TÍTULO TEXTO [ACCIONES] [PISTAS] [ID A SUSTITUIR]
enviar() {
    local out
    out="$(gdbus call --session --dest org.freedesktop.Notifications \
        --object-path /org/freedesktop/Notifications \
        --method org.freedesktop.Notifications.Notify \
        "$1" "${7:-0}" "$2" "$3" "$4" "${5:-[]}" "${6:-"{'suppress-sound': <true>}"}" 2500)"
    LAST_ID="$(sed -E 's/.*uint32 ([0-9]+).*/\1/' <<<"$out")"
    echo "  $LAST_ID · $1: $3"
    sleep "${PAUSA:-0.5}"
}

case "${1:-todas}" in
todas)
    enviar "Prueba Mínima" dialog-information "Solo un título" ""
    enviar "Prueba Navegador" web-browser "Aviso de una web" $'ejemplo.com\n\nLa primera línea es el sitio y va en negrita, como un subtítulo.'
    enviar "Prueba Texto" accessories-text-editor "Un título muy largo que no cabe en una sola línea de la tarjeta" \
        "Un texto largo para ver dónde se corta: la tarjeta crece hasta cuatro líneas y lo que sobra acaba en puntos suspensivos. Al pasar el ratón, el botón tapa el final de la última línea sin partir ninguna palabra por la mitad ni dejar restos."
    enviar "Prueba Acción" camera-photo "Una sola acción" "Al pasar el ratón sale «Ver» abajo a la derecha." "['ver','Ver']"
    enviar "Prueba Opciones" system-software-update "Varias acciones" "La flecha abre el cajón con las tres." \
        "['ahora','Instalar','luego','Más tarde','nunca','Omitir']"
    enviar "Prueba Mensajes" avatar-default "Contacto de prueba" "¿Me lees? Respóndeme desde aquí." \
        "['default','Abrir','inline-reply','Responder']" \
        "{'x-kde-reply-placeholder-text': <'Mensaje'>, 'suppress-sound': <true>}"
    enviar "Prueba Urgente" dialog-warning "Aviso urgente" "Prioridad crítica." "[]" "{'urgency': <byte 2>, 'suppress-sound': <true>}"
    enviar "Prueba Descarga" folder-download "Descargando… 10 %" "Este aviso se actualiza en su sitio."
    id="$LAST_ID"
    enviar "Prueba Descarga" folder-download "Descargando… 60 %" "Este aviso se actualiza en su sitio." "[]" "" "$id"
    enviar "Prueba Descarga" folder-download "Descarga completa" "Sigue siendo el mismo aviso, no tres." "['abrir','Abrir']" "" "$id"
    for n in 1 2; do
        enviar "Prueba Calendario" x-office-calendar "Cita $n de 2" "Grupo pequeño."
    done
    for n in 1 2 3 4 5; do
        enviar "Prueba Correo" mail-unread "Correo $n de 5" "Grupo grande: púlsalo para desplegarlo." "['leer','Leer']"
    done
    ;;
llegada)
    echo "Abre el Centro de Notificaciones: llegan en 6 segundos…"
    sleep 6
    PAUSA=2
    enviar "Prueba Llegada" dialog-information "Recién llegada" "Empuja a las demás hacia abajo."
    enviar "Prueba Llegada" dialog-information "Segunda del mismo grupo" "Se apila sobre la anterior."
    enviar "Prueba Mensajes" avatar-default "Contacto de prueba" "Otro mensaje." "['inline-reply','Responder']"
    ;;
muchas)
    for n in $(seq 1 20); do
        PAUSA=0.15 enviar "Prueba Lista $n" dialog-information "Aviso $n de 20" "Para desplazar la lista."
    done
    ;;
pregunta)
    # Solo se toca la entrada de la app falsa.
    python3 - "$(date -d '5 days ago' +%s)" <<'PY'
import os, pathlib, re, sys
base = pathlib.Path(os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"))
if base.name != "malus-de":  # dentro de la sesión de Malus ya apunta ahí
    base /= "malus-de"
path = base / "notification-habits.toml"
text = path.read_text() if path.exists() else ""
text = re.sub(r'\[apps\."prueba reporte"\]\n(?:[^\[\n].*\n|\n)*', "", text)
path.parent.mkdir(parents=True, exist_ok=True)
path.write_text(f'{text.rstrip()}\n\n[apps."prueba reporte"]\nunopened = 12\nsince = {sys.argv[1]}\nkept = false\n'.lstrip())
PY
    enviar "Prueba Reporte" preferences-system-time "Reporte semanal disponible" \
        "La semana pasada, tu tiempo en pantalla bajó un 67 % en este dispositivo."
    echo "Si no llega, «Prueba Reporte» está desactivada: actívala en Ajustes › Notificaciones."
    ;;
*)
    echo "Uso: $0 [todas|llegada|muchas|pregunta]" >&2
    exit 1
    ;;
esac
