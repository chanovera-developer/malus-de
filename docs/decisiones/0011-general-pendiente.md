# ADR 0011 — Panel General y Subvistas: Funcionalidades Nativas vs Etiquetas «por implementar»

**Fecha:** 2026-11-20  
**Referencias visuales:** `assets/screenshots/General01.png`–`General12.png`  
**Módulo afectado:** `crates/settings/src/general_pane.rs`

---

## 1. Implementado directamente sobre Linux
- **Barra lateral y Hub `General` (`General01.png`)**:
  - Espaciado de separación de grupo (`14 px`) después de `Batería` seguido por `General`.
  - Tarjeta hero superior con insignia squircle y las 6 agrupaciones de subvistas con navegación completa en el historial `< | >`.
- **Información (`General02.png`)**:
  - Lectura real de modelo DMI (`/sys/devices/virtual/dmi/id/*`), hostname (`/etc/hostname`), CPU (`/proc/cpuinfo`), memoria RAM (`/proc/meminfo`), ID de máquina (`/etc/machine-id`), distribución (`/etc/os-release`), kernel, monitores (`DisplaysConfig`), almacenamiento raíz (`df -B1 /`), diálogo `"Reporte del sistema..."` y saltos directos a `Pantallas` y `Almacenamiento`.
- **Actualización de software (`General03.png`)**:
  - Consulta asíncrona de actualizaciones con `dnf check-update` y preferencia de actualizaciones automáticas.
- **Almacenamiento (`General04.png`)**:
  - Barra segmentada en Cairo con cálculo asíncrono real de `~/Documentos`, `~/Imágenes`, `~/Descargas`, `~/.local/share/Trash`, `~/.local/share/flatpak`, `~/.cache` y espacio disponible del volumen raíz.
- **Compartir (`General07.png`)**, rehecho el 2026-12-23 con el diseño de macOS Tahoe (`sharing_pane.rs`, `sharing_details.rs`, `sharing_sheets.rs`, `sharing.rs` y `scripts/malus-de-sharing.sh`):
  - **Archivos:** Samba, solo con las carpetas elegidas de dentro de la personal (de entrada, la Pública) y una contraseña propia. Van en `/etc/samba/malus-de-shares.conf`, que `smb.conf` incluye. El `[homes]` de fábrica, que comparte la carpeta personal entera, se desactiva si nadie usaba Samba antes.
  - **Sesión remota:** `sshd`, con la orden para entrar desde otro equipo.
  - **Impresoras:** `cupsctl --share-printers`. Al desactivarlo CUPS sigue en marcha.
  - **Internet:** punto de acceso Wi-Fi de NetworkManager. Necesita que Internet llegue por otra tarjeta (cable o teléfono por USB).
  - Un solo script con una sola autorización por cambio: instala el paquete que falte y abre el cortafuegos (firewalld o ufw). Al desactivar cierra solo lo que él abrió.
  - El interruptor muestra el estado real: si se cancela o falla, vuelve a su sitio y se explica el error.
  - **Nombre del host local:** `hostnamectl`, y Avahi anuncia `nombre.local` al momento. Se muestra la dirección anunciada de verdad.
- **Disco de arranque (`General08.png`)**:
  - Muestra el volumen raíz activo y permite reiniciar el sistema (`systemctl reboot`).
- **Elementos de inicio (`General09.png` / `General10.png`)**:
  - Elementos de inicio (`+` / `-`) y apps en segundo plano (interruptor) sobre entradas XDG Autostart, que el compositor abre al iniciar sesión ([`autostart.rs`](../../crates/common/src/autostart.rs)).
  - Extensiones: `por implementar`; la lista del panel sale vacía hasta que existan.
- **Fecha y hora (`General11.png`)**:
  - Sincronización NTP (`timedatectl set-ntp`), reloj de 24 horas (`org.gnome.desktop.interface` `clock-format`) y zona horaria activa (`/etc/localtime`).
- **Idioma y región (`General12.png`)**:
  - Lista de idiomas preferidos, vista previa interactiva en vivo de fecha/moneda/números/temperatura y selectores regionales persistidos en `~/.config/malus-de/general-settings.toml`.

---

## 2. Elementos marcados con etiqueta «por implementar»
1. **AppleCare y garantía (`general-warranty`)**: No existe equivalente en Linux; previsto integrar con metadatos OEM / `fwupd`.
2. **PollenDrop y continuidad (`General05.png`)**, antes «AirDrop y continuidad»:
   - **PollenDrop (antes AirDrop y Malus Link):** implementado. La visibilidad se lee y se cambia en el demonio por D-Bus. «Contactos de PollenDrop conocidos» sigue `por implementar`.
   - **Handoff → Graft:** implementado, con «Mis equipos» en Ajustes; falta probarlo entre dos equipos ([ADR 0018](0018-graft-continuidad-entre-equipos-sin-cuenta.md)).
   - **Duplicación del teléfono:** implementada con Android; falta probarla con teléfonos ([ADR 0019](0019-telefono-android-duplicacion-y-continuidad.md)). Los widgets del teléfono en el escritorio están descartados: Android no permite exportarlos.
   - **Receptor de AirPlay: descartado (2026-12-20).** Se quitó de Ajustes con sus preferencias. Enviar vídeo a una TV no irá por AirPlay: la Roku TV probada (Sharp, Roku OS 16) solo acepta vídeo por AirPlay duplicando la pantalla, y la duplicación queda fuera. Si se retoma, enviar vídeo a Roku irá por su protocolo propio (ECP).
3. **App integrada de Contraseñas y Autorrelleno del sistema (`General06.png`)**: El botón `"Abrir Contraseñas"` lanza la app propia `malus-de-passwords` ([ADR 0020](0020-app-contrasenas.md)); ya no lleva la etiqueta `por implementar`. El autorrelleno en navegadores y fuera de ellos sigue pendiente (fases 7 y 8 del ADR 0020).
4. **Servicios de Compartir adicionales (`General07.png`)**: contenido multimedia (DLNA), pantalla (depende de M20 del PRD), Bluetooth (OBEX), contenido en caché, administración remota y scripts de apps remotas. Tienen su hoja completa, con la etiqueta y los controles desactivados. Los tres últimos son servicios de Apple sin equivalente claro en Linux. En los servicios que sí funcionan también llevan la etiqueta el acceso completo al disco, la lista de usuarios con acceso, las opciones de Compartir archivos, compartir Internet por Ethernet y el nombre de host global dinámico.
5. **Extensiones del sistema (`General09.png` / `General10.png`)**: Catálogo visual implementado con pestañas `Por app` y `Por categoría`; el sistema de plugins de compartición/acciones entre apps de Malus DE está etiquetado `por implementar`.
6. **Tratamiento gramatical y Texto en vivo OCR (`General12.png`)**: Preferencias persistidas y etiquetadas `por implementar`.
7. **Time Machine (`general-timemachine`), Admón. de dispositivos MDM (`general-mdm`) y Asistente de Migración (`general-reset`)**: Subvistas con descripción técnica y etiqueta `por implementar`.

