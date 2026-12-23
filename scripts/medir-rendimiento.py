#!/usr/bin/env python3
"""Mide la fluidez y el consumo de la sesión de Malus DE (ADR 0027).

Uso: python3 scripts/medir-rendimiento.py [--segundos 20] [--espera 5] [--nota "mover el ratón"]

No necesita root ni dependencias. El informe no incluye nombres de otras aplicaciones, ventanas
ni archivos: todo lo que no es de Malus DE se suma en una sola fila.
"""
import argparse
import datetime
import glob
import json
import os
import platform
import re
import subprocess
import sys
import time

INFORME = os.path.join(
    os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"),
    "malus-de/rendimiento.txt",
)
OTRAS = "otras apps"


def leer(ruta):
    try:
        with open(ruta, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


def procesos():
    """`pid -> nombre` de los procesos del usuario; los ajenos a Malus DE, sin identificar."""
    propios = {}
    for ruta in glob.glob("/proc/[0-9]*"):
        pid = int(ruta[6:])
        try:
            if os.stat(ruta).st_uid != os.getuid() or pid == os.getpid():
                continue
            exe = os.path.basename(os.readlink(f"{ruta}/exe").removesuffix(" (deleted)"))
        except OSError:
            continue
        propios[pid] = exe if exe.startswith("malus-de-") or exe == "Xwayland" else OTRAS
    return propios


def uso_cpu(pid):
    """Nanosegundos de CPU y despertares por hilo."""
    hilos = {}
    for tarea in glob.glob(f"/proc/{pid}/task/[0-9]*"):
        cpu = leer(f"{tarea}/schedstat").split()
        saltos = re.search(r"^voluntary_ctxt_switches:\s+(\d+)", leer(f"{tarea}/status"), re.M)
        if cpu and saltos:
            hilos[tarea] = (int(cpu[0]), int(saltos[1]))
    return hilos


def uso_gpu(pid):
    """Nanosegundos de GPU por motor y MB de memoria de vídeo del proceso (Intel y AMD)."""
    tiempo, memoria, vistos = 0, 0.0, set()
    for ruta in glob.glob(f"/proc/{pid}/fdinfo/*"):
        texto = leer(ruta)
        cliente = re.search(r"^drm-client-id:\s*(\d+)", texto, re.M)
        if not cliente or cliente[1] in vistos:
            continue
        vistos.add(cliente[1])
        for motor in re.finditer(r"^drm-engine-(?:gfx|render):\s*(\d+) ns", texto, re.M):
            tiempo += int(motor[1])
        for zona in re.finditer(r"^drm-resident-\S+:\s*(\d+)\s*(KiB|MiB)?", texto, re.M):
            memoria += int(zona[1]) / {"KiB": 1024, "MiB": 1, None: 1048576}[zona[2]]
    return tiempo, memoria


def pss_mb(pid):
    pss = re.search(r"^Pss:\s+(\d+)", leer(f"/proc/{pid}/smaps_rollup"), re.M)
    return int(pss[1]) / 1024 if pss else 0.0


def fotogramas(compositor):
    """Contadores del compositor desde la consulta anterior, o `None` si no los tiene."""
    if compositor is None:
        return None
    carpeta = os.path.dirname(os.readlink(f"/proc/{compositor}/exe").removesuffix(" (deleted)"))
    ctl = os.path.join(carpeta, "malus-de-ctl")
    try:
        salida = subprocess.run(
            [ctl if os.path.exists(ctl) else "malus-de-ctl", "frame-stats"],
            capture_output=True, text=True, timeout=5,
        ).stdout
    except (OSError, subprocess.TimeoutExpired):
        return None
    lineas = [linea for linea in salida.splitlines() if linea.startswith("{")]
    return json.loads(lineas[-1]) if lineas else None


def equipo():
    cpu = re.search(r"model name\s*:\s*(.+)", leer("/proc/cpuinfo"))
    ram = re.search(r"MemTotal:\s+(\d+)", leer("/proc/meminfo"))
    distro = re.search(r'^PRETTY_NAME="?([^"\n]+)', leer("/etc/os-release"), re.M)
    pantallas = []
    for estado in sorted(glob.glob("/sys/class/drm/card*-*/status")):
        if leer(estado).strip() == "connected":
            modo = leer(os.path.join(os.path.dirname(estado), "modes")).split("\n")[0]
            pantallas.append(modo or "?")
    drivers = {
        os.path.basename(os.path.realpath(ruta))
        for ruta in glob.glob("/sys/class/drm/card[0-9]/device/driver")
    }
    regulador = leer("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor").strip()
    return (
        f"CPU: {cpu[1] if cpu else '?'} ({os.cpu_count()} hilos, {regulador or '?'})\n"
        f"RAM: {int(ram[1]) / 1048576:.1f} GB   GPU: {', '.join(sorted(drivers)) or '?'}   "
        f"Mejor modo de cada pantalla: {', '.join(pantallas) or '?'}\n"
        f"Sistema: {distro[1] if distro else '?'}, kernel {platform.release()}"
    )


def ram_usada_mb():
    datos = dict(re.findall(r"^(\w+):\s+(\d+)", leer("/proc/meminfo"), re.M))
    return (int(datos["MemTotal"]) - int(datos["MemAvailable"])) / 1024


def medir(segundos):
    pids = procesos()
    compositor = next((p for p, n in pids.items() if n == "malus-de-compositor"), None)
    antes = {p: (uso_cpu(p), uso_gpu(p)[0]) for p in pids}
    con_contadores = fotogramas(compositor) is not None
    inicio = time.monotonic()
    time.sleep(segundos)
    duracion = time.monotonic() - inicio
    cuadros = fotogramas(compositor) if con_contadores else None

    filas = {}
    for pid, (cpu_antes, gpu_antes) in antes.items():
        if not os.path.exists(f"/proc/{pid}"):
            continue
        cpu_ns = saltos = 0
        for hilo, (cpu, n) in uso_cpu(pid).items():
            cpu0, n0 = cpu_antes.get(hilo, (0, 0))
            cpu_ns += cpu - cpu0
            saltos += n - n0
        gpu_ns, video = uso_gpu(pid)
        fila = filas.setdefault(pids[pid], [0, 0.0, 0.0, 0.0, 0.0, 0.0])
        for i, valor in enumerate((
            1, cpu_ns / 1e7 / duracion, saltos / duracion, pss_mb(pid),
            max(gpu_ns - gpu_antes, 0) / 1e7 / duracion, video,
        )):
            fila[i] += valor
    return filas, cuadros, duracion


def informe(filas, cuadros, duracion, nota):
    lineas = [
        "=" * 78,
        f"{datetime.datetime.now():%Y-%m-%d %H:%M} — {nota or 'sin nota'} ({duracion:.0f} s)",
        equipo(),
        f"RAM usada en total: {ram_usada_mb():.0f} MB",
        "",
        f"{'Proceso':<28}{'n':>3}{'CPU %':>8}{'desp/s':>9}{'PSS MB':>9}{'GPU %':>8}{'vídeo MB':>10}",
    ]
    orden = sorted(filas.items(), key=lambda f: (f[0] == OTRAS, -f[1][3]))
    for nombre, (n, cpu, saltos, pss, gpu, video) in orden:
        lineas.append(
            f"{nombre:<28}{n:>3}{cpu:>8.1f}{saltos:>9.1f}{pss:>9.1f}{gpu:>8.1f}{video:>10.0f}"
        )
    lineas += ["", "CPU %: de un núcleo. En gráficas integradas, la memoria de vídeo sale de la RAM."]
    if cuadros is None:
        lineas.append("Fotogramas: este compositor aún no los cuenta (ADR 0027, fase 0).")
    elif cuadros["frames"] == 0:
        lineas.append(
            f"Fotogramas: ninguno. Bloqueo más largo: {cuadros['longest_block_ms']:.1f} ms"
        )
    else:
        n = cuadros["frames"]
        gpu = filas.get("malus-de-compositor", [0] * 6)[4]
        lineas += [
            f"Fotogramas: {n * 1000 / max(cuadros['interval_ms'], 1):.1f} por segundo; "
            f"{cuadros['late_frames']} tarde ({cuadros['late_frames'] * 100 / n:.0f} %)",
            f"CPU por fotograma: mediana {cuadros['cpu_p50_ms']:.1f} ms, "
            f"p95 {cuadros['cpu_p95_ms']:.1f}, máximo {cuadros['cpu_max_ms']:.1f}",
            f"GPU por fotograma: {gpu * 10 * duracion / n:.1f} ms de media",
            f"Bloqueo más largo del compositor: {cuadros['longest_block_ms']:.1f} ms",
        ]
        copiados, dibujados = cuadros.get("glass_reused", 0), cuadros.get("glass_drawn", 0)
        if copiados + dibujados:
            lineas.append(
                f"Cristal de ventanas y Dock: {copiados} copiados, {dibujados} dibujados"
            )
    return "\n".join(lineas) + "\n"


def main():
    args = argparse.ArgumentParser(description="Mide la fluidez y el consumo de Malus DE.")
    args.add_argument("--segundos", type=int, default=20, help="duración de la medida")
    args.add_argument("--espera", type=int, default=5, help="segundos antes de empezar")
    args.add_argument("--nota", default="", help="qué se está haciendo mientras se mide")
    args = args.parse_args()
    if args.segundos < 1 or args.espera < 0:
        sys.exit("La duración debe ser de 1 s o más, y la espera no puede ser negativa.")

    for restan in range(args.espera, 0, -1):
        print(f"\rEmpieza en {restan} s…  ", end="", flush=True)
        time.sleep(1)
    print(f"\rMidiendo {args.segundos} s…   ", flush=True)
    texto = informe(*medir(args.segundos), args.nota)
    print(texto)
    os.makedirs(os.path.dirname(INFORME), exist_ok=True)
    with open(INFORME, "a", encoding="utf-8") as f:
        f.write(texto + "\n")
    print(f"Guardado en {INFORME}")


if __name__ == "__main__":
    main()
