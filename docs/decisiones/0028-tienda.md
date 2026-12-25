# ADR 0028 — Tienda: app store propia

- **Estado:** Implementada el 2026-12-24. Instalar un paquete de Fedora, con su contraseña, está probado en una sesión real; faltan Flatpak, los orígenes del sistema y la actualización al reiniciar. En Debian, Ubuntu y Arch está probada en contenedores, no en una sesión.
- **Fecha:** 2026-12-24
- **Relacionados:** [ADR 0022](0022-framework-ui-malus.md) (controles), [ADR 0024](0024-auditoria-seguridad.md) (seguridad)

## Objetivo

Buscar, instalar, actualizar y quitar apps sin GNOME Software, con el diseño de Malus, y poder añadir repositorios propios o de Flatpak. La referencia visual es una grabación del App Store de macOS Tahoe.

## Decisión

`crates/store`: biblioteca `store_core` (sin interfaz, con pruebas) y app `malus-de-store`, con `app_id` `dev.malus.Store`.

### De dónde sale el contenido

Las mismas fuentes que usa GNOME Software, sin PackageKit ni `libappstream`:

| Qué | Fuente |
|---|---|
| Fichas, capturas y novedades | Catálogos AppStream de cada remoto de Flatpak y [de la distribución](#según-la-distribución) |
| Apps de repositorios sin catálogo (Brave, VS Code, COPR) | Lista de paquetes del repositorio, si no tiene más de 60. Con DNF, los que se declaran como apps |
| Calificaciones y reseñas | ODRS, para leerlas y para publicar |
| Lo popular, en tendencia, recién llegado, app del día y selección de la semana | API de Flathub |

Una app que está en varios orígenes sale una sola vez, y en su ficha se elige de cuál instalarla. El orden automático prefiere Flatpak si está instalado y, si no, el paquete de la distribución.

### Según la distribución

`system.rs` elige el gestor por la familia de `/etc/os-release` (así valen también las derivadas), y no por los programas que haya: en Fedora puede haber un `apt` que no gobierna el sistema. Con un gestor desconocido solo se enseña lo de Flatpak.

| | Fedora (`rpm.rs`) | Debian y Ubuntu (`apt.rs`) | Arch (`pacman.rs`) |
|---|---|---|---|
| Catálogo | `appstream-data`, con `dnf5 download` | DEP-11 (YAML, [`dep11.rs`](../../crates/store/src/dep11.rs)) y sus iconos, con `apt-get update` | `archlinux-appstream-data`, con `pacman -Sw` |
| Instalar | `dnf5 install` | `apt-get --update install` | `pacman -S` |
| Sistema | Se descarga y se instala al reiniciar | `apt-get upgrade`, en el momento | `pacman -Syu`, en el momento |
| Orígenes | Se añaden, apagan y quitan | Solo se ven | Solo se ven |

- **Las consultas no piden contraseña ni tocan el sistema.** APT y Pacman usan listas propias en `~/.cache/malus-de/store`, que descargan y verifican ellos mismos como usuario normal. Las de APT, con los iconos, ocupan entre 70 y 100 MB.
- **Arch no admite actualizar unos paquetes sí y otros no.** Todas las actualizaciones van en «Actualización del sistema», y nunca se ejecuta `-Sy` sin `-u`. Si el sistema está tan atrasado que una versión ya no está en el servidor, instalar falla y la Tienda pide que antes se actualice.
- **APT no puede preguntar:** `DEBIAN_FRONTEND=noninteractive`, y conserva los archivos de configuración que el usuario haya cambiado.
- **Quitar** se lleva lo que solo usaba esa app con DNF y Pacman. Con APT no: `--auto-remove` quitaría también lo que no tiene que ver con ella.

### Instalar

«Obtener» abre una hoja que dice qué se instala, de dónde, cuánto ocupa la descarga y para qué cuentas. Al aceptar espera a que la operación arranque y se cierra; el avance sigue en el botón. Actualizar no pregunta.

- **Flatpak**, para el usuario: no pide contraseña.
- **Paquetes de la distribución**, con `pkexec`: piden contraseña. «Actualizar todas» la pide una vez para todos los paquetes.
- **Sistema:** lo que no es una app se agrupa en «Actualización del sistema», y en Fedora se descarga y se instala al reiniciar (`dnf5 --offline`), para no cambiar bibliotecas en uso.
- Las órdenes se ejecutan de una en una en una terminal virtual, porque DNF, Pacman y Flatpak solo anuncian ahí su avance. APT lo cuenta con `APT::Status-Fd`. Detener equivale a `Ctrl+C`, y solo se ofrece mientras descarga: interrumpir la instalación de paquetes puede dejar el sistema a medias.
- El anillo lleva un cuadro de **detener** y no la pausa de macOS: ninguno de ellos sabe pausar.
- Si falta Flatpak, el catálogo de Flathub se ve igual, y la hoja de instalar avisa de que también se pondrá.
- Cerrar la ventana con algo a medias solo la esconde; el Dock enseña el avance.

### Orígenes

**Cuenta > Orígenes de apps** enumera los remotos de Flatpak y los repositorios de la distribución, y permite añadir, desactivar y quitar los de Flatpak y DNF. «Añadir» admite (lo de RPM, solo en Fedora):

- un `.flatpakrepo`, un `.flatpakref` o un `.repo`, como dirección o como archivo;
- la dirección de un repositorio de Flatpak o de RPM;
- un proyecto de COPR (`usuario/proyecto`).

Antes de añadir se enseña qué es, quién lo publica y si va firmado. Los repositorios de Fedora no se pueden quitar desde aquí.

### Seguridad

- Solo `https://`. Lo que viene de la red se pasa como argumento separado, nunca por una shell, y los nombres se validan antes.
- Las imágenes se decodifican con `image_decode` (ADR 0024).
- Los permisos de cada Flatpak salen de sus metadatos. **Si no se pueden leer, no se dice nada**: una respuesta vacía no es «aislada». Un RPM siempre avisa de que no está aislado.
- No hay cuenta ni registro, y a los servicios solo se les pide la ficha que se abre.
- **Escribir una reseña es lo único que envía algo del usuario**, y solo al pulsar «Publicar» en su ventana, que explica qué se manda: el texto, el nombre con el que firma (editable), la versión de la app, el idioma, la distribución y un resumen SHA-1 del usuario y el equipo, que ODRS exige para no repetir opiniones. Hay que tener la app instalada.

### Interfaz

Los controles nuevos están en `malus-de-ui`, para cualquier app: `Shelf` (estante con columnas que asoman), `ProgressRing`, `InstallButton` (la cápsula que se convierte en ese anillo), `app_icon` (la baldosa del Dock), `avatar`, los botones `Pill::Get` y `Pill::OnColor`, y en `SidebarWindow` la insignia de fila y el pie.

La ficha sigue el orden de la de macOS: cabecera, tira de datos, complementos, novedades, vista previa, descripción con los enlaces a la derecha, calificaciones, privacidad, ficha técnica, colecciones en las que sale («Parte de») y una franja final con otras apps. Al desplazarla, su nombre y su botón pasan a la barra de herramientas. Diferencias:

- «Lugar» es el puesto en su categoría por instalaciones del último mes en Flathub.
- «Privacidad» enseña los permisos, en una tarjeta por gravedad, y no lo que se hace con los datos: en Linux nadie lo declara.
- Sin «Accesibilidad»: los catálogos no traen esa información.

Al escribir en el buscador se proponen apps, desarrolladores y categorías; los resultados salen al pulsar Intro o elegir una propuesta.

Los menús de la barra son los del App Store. Lo que Malus no ofrece sale desactivado, y «Cerrar sesión» no está porque no hay cuenta. ⌘, abre la configuración y ⌘0 la cuenta.

No hay equivalente a Arcade. En su lugar está «Instaladas», que en macOS vive dentro de la cuenta.

## Fuera de alcance

- Votar, denunciar o borrar reseñas.
- Abrir un `.rpm`, `.deb` o `.flatpak` suelto.
- Apps de pago.
- AUR: no es un repositorio oficial, y sus recetas se ejecutan sin que nadie las revise.
- Snap. En Ubuntu, Firefox y Chromium son snaps, así que salen solo por Flathub.
- Añadir o quitar repositorios de APT y Pacman.

## Cómo se prueba

- `cargo test -p malus-de-store`. Con `-- --ignored`, también contra los catálogos y repositorios reales (necesita red).
- **Otra distribución**, en un contenedor: `MALUS_STORE_TRY=<paquete> … --ignored real_package_manager` baja el catálogo, actualiza, instala y quita. **Cambia el sistema en el que se ejecuta.** El binario de pruebas de `store_core` solo necesita GLib, y `pkexec` puede ser un guion que llame a `sudo` con el entorno limpio.
- `MALUS_STORE_FLATPAK=<ruta>` cambia el programa `flatpak`, para probar con una instalación aislada.
- `cargo run -p malus-de-store --features shots` recorre la app y guarda capturas sin tocar la sesión, sobre `gtk4-broadwayd` ([`shots.rs`](../../crates/store/src/app/shots.rs)).
- `MALUS_STORE_ODRS=<dirección>` cambia el servidor de reseñas, solo con `--features shots`. **Las pruebas no publican nunca en el de verdad.**
