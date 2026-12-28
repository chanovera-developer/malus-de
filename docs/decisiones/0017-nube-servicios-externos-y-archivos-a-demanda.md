# ADR 0017 — Nube: servicios externos con archivos a demanda y carpetas de home sincronizadas

**Fecha:** 2026-12-19
**Estado:** Propuesto. Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:** `crates/cloud` (nuevo, `malus-de-cloud`); `crates/common/src/cloud.rs` (nuevo); `crates/settings` (cuentas y «Guardar en la nube» de Almacenamiento); `crates/branches` (barra lateral, iconos de estado, menú contextual); `crates/top-bar` (icono de estado); `scripts/malus-session`, `automate-install.sh`, `docs/PACKAGE_MANIFEST.md`

---

## Contexto
Malus DE no tiene un servicio de nube propio. Hasta tenerlo, la nube será la de servicios externos (Google Drive, OneDrive y otros). Lo que se busca es la experiencia de los clientes de OneDrive y Google Drive en Windows y macOS:

1. **Archivos a demanda:** se ve todo lo que hay en la nube sin ocupar espacio. Cada archivo se descarga al abrirlo, y lo que no se usa se puede liberar.
2. **Carpetas de home en la nube:** Documentos, Escritorio, Imágenes… se guardan también en la nube, como «Mover carpetas conocidas» de OneDrive o «Carpetas de este equipo» de Google Drive.
3. **Estado visible:** cada archivo muestra si está solo en la nube, descargado o subiéndose, y la barra de menús muestra el estado general.

Linux no tiene el mecanismo en que se apoyan esos clientes: las Cloud Files API de Windows y File Provider de macOS, con archivos «marcador» integrados en el sistema de archivos. Ni Google ni Microsoft publican cliente para Linux. Hay que construirlo con piezas de Linux.

## Decisión

### 1. Motor: rclone
`rclone` (MIT; en Fedora, Debian y Arch) habla con Google Drive, OneDrive, Dropbox, Nextcloud/WebDAV, S3 y unos 70 servicios más. Disponible en Fedora 45 como `rclone-1.76.1`; necesita `fuse3`.

### 2. Archivos a demanda: montaje FUSE con caché VFS
Cada cuenta se monta con `rclone mount` en `~/Nube/<Servicio>` (por ejemplo `~/Nube/Google Drive`), con:
- `--vfs-cache-mode full`: el árbol entero se ve sin descargar nada; un archivo se descarga al leerlo (por trozos) y queda en la caché local; lo que se guarda se sube en segundo plano.
- `--vfs-cache-max-size` y `--vfs-cache-max-age`: la caché libera sola lo que no se usa. El tamaño se elige en Ajustes.
- `--dir-cache-time` y `vfs/refresh`: listados de carpetas al día sin pedir la red en cada apertura.

### 3. Carpetas de home: sincronización bidireccional, no montaje
Las carpetas de home **siguen siendo carpetas locales reales**. Se sincronizan en las dos direcciones con `rclone bisync` contra `<Servicio>:Malus/<Equipo>/Documentos` (y las demás que se elijan). Se dispara al detectar cambios (inotify, con espera de unos segundos) y cada pocos minutos.
- Apuntar `~/Documentos` al montaje se descarta: sin red, las apps que guardan ahí fallarían, y FUSE es lento para apps que hacen muchas escrituras pequeñas.
- Funcionan sin conexión. Los cambios se suben al volver la red.
- Los conflictos se resuelven conservando las dos copias (`--conflict-resolve none`, con sufijo de conflicto) y avisando con una notificación.

### 4. Servicio de sesión `malus-de-cloud`
Un proceso nuevo (Rust, sin GTK) que es el único que habla con rclone:
- Arranca un `rclone rcd` y maneja montajes y sincronizaciones por su API de control (`mount/mount`, `vfs/*`, `sync/bisync`, `core/stats`, `job/*`), en un socket local solo accesible para el usuario.
- Guarda las cuentas en `~/.config/malus-de/cloud/rclone.conf` (permisos 600, configuración de rclone cifrada con una contraseña guardada en el llavero `libsecret`).
- Ofrece al resto una interfaz común por D-Bus (`dev.malus.Cloud`): cuentas, estado de cada una (sincronizado, subiendo N, sin conexión, error), carpetas sincronizadas, y acciones por archivo («Descargar ahora», «Liberar espacio»).
- Ajustes, Branches y la barra solo hablan con `dev.malus.Cloud`, nunca con rclone. Así el servicio propio futuro (punto 7) es otro proveedor detrás de la misma interfaz.

### 5. Integración en el escritorio
- **Ajustes:** sección de cuentas de Internet para añadir o quitar un servicio. El inicio de sesión OAuth abre el navegador (`rclone authorize`). La fila «Guardar en la nube» de Almacenamiento elige qué carpetas de home se sincronizan y el tamaño máximo de la caché.
- **Branches:** cada cuenta en la barra lateral, bajo «Nube». Iconos de estado por archivo, leyendo la caché VFS: el archivo y su metadato en `~/.cache/rclone/vfs*/<remoto>/…` dicen si está entero en local (los rangos descargados están en el metadato; un archivo leído a medias no cuenta como descargado). Menú contextual «Descargar ahora», «Liberar espacio» y «Ver en la web».
- **Barra de menús:** icono con el estado general y un menú con la actividad reciente, como el de OneDrive.

### 6. Credenciales OAuth (restricción principal)
- rclone trae identificaciones OAuth propias para Google y Microsoft, compartidas por todos sus usuarios y con límites de uso. Valen para el prototipo, no para el producto.
- **Microsoft (OneDrive):** registrar una app en Microsoft Entra con `Files.ReadWrite.All` y `offline_access`. Sin coste.
- **Google Drive:** el permiso de acceso completo (`drive`) está clasificado como **restringido**. Publicar una app con ese permiso exige la verificación de Google y una evaluación de seguridad anual (CASA) por un tercero, de pago. El permiso no restringido (`drive.file`) solo da acceso a los archivos que crea la propia app, así que no sirve para ver «toda la unidad». Hasta resolverlo, Google Drive usa la identificación de rclone o una que el usuario registre por su cuenta.

### 7. Servicio propio futuro
Será otro proveedor detrás de `dev.malus.Cloud`. Si el backend expone WebDAV o S3, rclone ya lo soporta y no hay que escribir un cliente. Si es un protocolo propio, se cambia rclone por un cliente nuestro para ese proveedor sin tocar Ajustes, Branches ni la barra.

## Alternativas descartadas
- **GNOME Online Accounts + gvfs** (para los archivos; Ajustes → Cuentas de Internet sí lo usa para correo, contactos y calendarios, y de paso da OneDrive y Nextcloud. Google Drive lo retiró GNOME 50)**:** acceso a demanda solo para Google (y OneDrive en versiones recientes), sin caché ni sincronización de carpetas, y poco fiable con muchos archivos.
- **onedriver:** archivos a demanda solo para OneDrive.
- **abraunegg/onedrive:** sincroniza OneDrive, pero sin archivos a demanda.
- **Cliente de Nextcloud con archivos virtuales:** solo Nextcloud, y en Linux los marcadores son archivos con sufijo, no transparentes para las apps.
- **Insync:** privativo y de pago.

## Limitaciones aceptadas
- **«Mantener siempre en este dispositivo»** por archivo: rclone no permite fijar archivos en la caché. Se imita descargando el archivo y ampliando su antigüedad máxima, pero si la caché se llena puede liberarlo. Lo que deba estar siempre disponible va en una carpeta sincronizada (punto 3).
- **Sin conexión, en el montaje:** solo se abre lo que está en caché, y los listados pueden no estar al día.
- **Exploradores ajenos:** los iconos de estado solo se ven en Branches. Otros exploradores ven carpetas normales.

## Riesgos
- Que el montaje FUSE se quede colgado si cae la red con una lectura en curso: usar plazos cortos en rclone y desmontar con `fusermount3 -uz` al cerrar sesión.
- Conflictos de `bisync` tras mucho tiempo sin conexión, o una primera sincronización que encuentra las dos carpetas con contenido distinto: la primera vez, `--resync` con confirmación explícita del usuario.
- Cuotas de las API (sobre todo con la identificación compartida de rclone).

---

## Fases

### Fase 0 — Prototipo manual ⬜
- [ ] Instalar `rclone` y `fuse3`. Configurar una cuenta de OneDrive y otra de Google Drive con `rclone config`.
- [ ] `rclone mount` con `--vfs-cache-mode full` en `~/Nube/…`: comprobar listados, apertura a demanda, subida al guardar y liberación de la caché.
- [ ] `rclone bisync` de una carpeta de prueba: cambios en los dos lados, conflictos y trabajo sin conexión.
- [ ] Medir el tiempo de apertura de carpetas grandes y el uso de la caché.

### Fase 1 — `malus-de-cloud` ⬜
- [ ] Crate nuevo: `rclone rcd` como proceso hijo, montajes por la API de control, reinicio si rclone muere.
- [ ] Interfaz D-Bus `dev.malus.Cloud` y tipos compartidos en `crates/common/src/cloud.rs`.
- [ ] Arranque desde `scripts/malus-session`; desmontaje limpio al cerrar sesión.

### Fase 2 — Cuentas en Ajustes ⬜
- [ ] Añadir y quitar cuentas con OAuth en el navegador.
- [ ] Contraseña de la configuración de rclone en `libsecret`.

### Fase 3 — Branches ⬜
- [ ] Sección «Nube» en la barra lateral.
- [ ] Iconos de estado por archivo y menú «Descargar ahora» / «Liberar espacio».

### Fase 4 — Carpetas de home ⬜
- [ ] «Guardar en la nube» en Ajustes > General > Almacenamiento: elegir carpetas y tamaño de caché.
- [ ] `bisync` con inotify y temporizador; avisos de conflicto por notificación.

### Fase 5 — Barra de menús ⬜
- [ ] Icono de estado y menú de actividad.

### Fase 6 — Producto ⬜
- [ ] App propia en Microsoft Entra.
- [ ] Decidir el camino de Google Drive (verificación CASA, `drive.file` o identificación del usuario).
- [ ] `rclone` y `fuse3` en las listas de paquetes del instalador y en `PACKAGE_MANIFEST.md`.
