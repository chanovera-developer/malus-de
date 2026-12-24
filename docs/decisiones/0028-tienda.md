# ADR 0028 — Tienda: app store propia

- **Estado:** Implementada el 2026-12-24. Instalar un paquete de Fedora, con su contraseña, está probado en una sesión real; faltan Flatpak, los orígenes del sistema y la actualización al reiniciar.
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
| Fichas, capturas y novedades | Catálogos AppStream de cada remoto de Flatpak y de Fedora (`appstream-data`, que se baja con `dnf5 download` y se extrae en la caché, sin instalarlo) |
| Apps de repositorios sin catálogo (Brave, VS Code, COPR) | Lista de paquetes de DNF, solo las que traen un `.desktop` |
| Calificaciones y reseñas | ODRS, para leerlas y para publicar |
| Lo popular, en tendencia, recién llegado, app del día y selección de la semana | API de Flathub |

Una app que está en varios orígenes sale una sola vez, y en su ficha se elige de cuál instalarla. El orden automático prefiere Flatpak si está instalado y, si no, RPM.

### Instalar

«Obtener» abre una hoja que dice qué se instala, de dónde, cuánto ocupa la descarga y para qué cuentas. Al aceptar espera a que la operación arranque y se cierra; el avance sigue en el botón. Actualizar no pregunta.

- **Flatpak**, para el usuario: no pide contraseña.
- **RPM**, con `pkexec dnf5`: pide contraseña. «Actualizar todas» la pide una vez para todos los paquetes.
- **Sistema:** lo que no es una app se agrupa en «Actualización del sistema», se descarga y se instala al reiniciar (`dnf5 --offline`), para no cambiar bibliotecas en uso.
- Las órdenes se ejecutan de una en una en una terminal virtual, porque DNF y Flatpak solo anuncian ahí su avance (secuencia `OSC 9;4`). Detener equivale a `Ctrl+C`, y solo se ofrece mientras descarga: interrumpir la instalación de paquetes puede dejar el sistema a medias.
- El anillo lleva un cuadro de **detener** y no la pausa de macOS: ni DNF ni Flatpak saben pausar.
- Si falta Flatpak, el catálogo de Flathub se ve igual, y la hoja de instalar avisa de que también se pondrá.
- Cerrar la ventana con algo a medias solo la esconde; el Dock enseña el avance.

### Orígenes

**Cuenta > Orígenes de apps** enumera los remotos de Flatpak y los repositorios de DNF, y permite añadir, desactivar y quitar. «Añadir» admite:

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
- Distribuciones sin DNF 5: funciona la parte de Flatpak, pero no los paquetes del sistema ni la instalación de Flatpak desde la propia app.

## Cómo se prueba

- `cargo test -p malus-de-store`. Con `-- --ignored`, también contra los catálogos y repositorios reales (necesita red).
- `MALUS_STORE_FLATPAK=<ruta>` cambia el programa `flatpak`, para probar con una instalación aislada.
- `cargo run -p malus-de-store --features shots` recorre la app y guarda capturas sin tocar la sesión, sobre `gtk4-broadwayd` ([`shots.rs`](../../crates/store/src/app/shots.rs)).
- `MALUS_STORE_ODRS=<dirección>` cambia el servidor de reseñas, solo con `--features shots`. **Las pruebas no publican nunca en el de verdad.**
