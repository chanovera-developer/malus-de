# ADR 0020 — App Contraseñas

**Fecha:** 2026-12-20
**Estado:** En curso. La aplicación funciona; faltan importar y exportar, la ventana de configuración y todo lo del navegador. Este documento es el plan de trabajo: cada fase se marca al terminarla para que otra sesión pueda retomarla.
**Módulos afectados:**
- `crates/passwords` (nuevo): biblioteca `passwords-core`, app `malus-de-passwords` y host de mensajería nativa para navegadores.
- `crates/settings`: Autorrelleno y contraseñas.
- `crates/top-bar`: menú global y Contraseñas en la barra de menús.
- `crates/clipboard`: elementos sensibles.
- `crates/polkit-agent`: desbloqueo.
- `scripts/malus-session`, `automate-install.sh`, `docs/PACKAGE_MANIFEST.md`.

---

## Contexto
En Ajustes > General > Autorrelleno y contraseñas, el botón «Abrir Contraseñas» lanza `seahorse` o `keepassxc` si están instalados. Malus DE no tiene app propia. El modelo es la app Contraseñas de macOS (Sequoia / Tahoe).

**Ventana principal:**
- **Barra lateral:** seis mosaicos con contador: Todo, Llaves de acceso, Códigos, Wi-Fi, Seguridad y Eliminado. Debajo, «Grupos compartidos».
- **Lista** de elementos con icono, título y usuario, más ordenar y «+».
- **Detalle a la derecha**, con un estado vacío («Sin elementos seleccionados»).
- **Bloqueo:** «Contraseñas está bloqueada · Usa Touch ID o ingresa tu contraseña para continuar».

**Menús:**
- **Contraseñas:** Acerca de, Bloquear (⌘L), Obtener extensión del navegador…, Configuración… (⌘,), Servicios, Ocultar y Salir.
- **Archivo:** Nueva contraseña… (⌘N), Nueva ventana (⇧⌘N), Nuevo grupo para compartir…, Importar contraseñas desde un archivo…, Exportar todos los elementos a una app…, Exportar todas las contraseñas a un archivo…, Cerrar (⌘W).
- **Edición:**
  - Los habituales.
  - Copiar nombre de usuario (⇧⌘C), Copiar contraseña (⌥⌘C), Copiar código (⌃⌘C) y Copiar sitio web (⌥⇧⌘C).
  - Editar elemento actual (⇧⌘E), Ocultar recomendación (⇧⌘H), Buscar (⌘F).
  - Herramientas de escritura, Autorrelleno (Contactos…, Contraseñas…, Tarjetas de crédito…), Dictado y Emojis.
- **Visualización:** Todo…Eliminado (⌘1–⌘6), Contraseñas generadas, Ocultar barra lateral (⌃⌘S) y Ver en pantalla completa.
- **Ventana:** el menú estándar de ventanas.
- **Ayuda.**

**Configuración:**
- **Mostrar cuentas como:** Títulos o Sitios.
- **Guardar contraseñas:** Preguntar o No preguntar al iniciar sesión, con «Mostrar sitios excluidos…».
- **Interruptores:**
  - Mostrar Contraseñas en la barra de menús.
  - Detectar contraseñas vulneradas.
  - Sugerir contraseñas seguras.
  - Actualizar a llaves de acceso automáticamente.
  - Permitir contacto con sitios web.

### Piezas que ya existen en Malus
- **Secret Service** (`org.freedesktop.secrets`, gnome-keyring en Fedora). Ajustes ya lo presenta como «el llavero del sistema» y se desbloquea al iniciar sesión.
- **Huella:** `fprintd`, configurada en Ajustes > Biometría y contraseña (`biometrics_pane.rs`), y agente de polkit propio (`crates/polkit-agent`).
- **Menú global** en la barra (`global_menu.rs`, dbusmenu).
- **Gestor de portapapeles** (`crates/clipboard`) con historial. Hay que evitar que guarde contraseñas.
- **IPC del compositor** con `PasteIntoFocusedWindow`, útil para el autorrelleno fuera del navegador (fase 8).
- **Capturas** (`crates/screenshot`), útiles para leer códigos QR de la pantalla.

## Decisión

### 1. Almacenamiento: Secret Service, con un esquema propio
- **Cada elemento es un secreto** del llavero del usuario con el esquema `org.malus_de.Passwords`.
  - **Atributos:** `kind` (password, totp, note), `title`, `username`, `urls`, `created`, `modified`, `deleted_at`, `hidden_warnings` y `group`.
  - **Secreto:** un JSON con contraseña, semilla TOTP, notas e historial de contraseñas.
- **Cliente:** llamadas D-Bus directas con gio (`secret_service.rs`), sesión `plain`. Se descartó `oo7` porque no está disponible sin red en el entorno de compilación y añade un árbol de dependencias async. Sin respaldo en archivo: si no hay llavero, la app lo dice y ofrece reintentar.
- **Valor del secreto:** el elemento entero en JSON. Los atributos (`id`, `kind`, `title`, `username`, `url`, `deleted`) solo sirven para buscar.
- **Por qué no un archivo cifrado propio:** el llavero ya se desbloquea con la sesión, lo gestiona el sistema y otras herramientas lo respetan. Un almacén propio exigiría otra contraseña maestra o guardar su clave… en el mismo llavero.
- **Eliminado:** borrar marca `deleted_at`. El elemento se recupera durante 30 días y después se borra de verdad.
- **No se importan los secretos de otras apps** del llavero (navegadores, clientes de correo). No son contraseñas de sitios con formato común. Sí se ofrece importarlas desde archivo (punto 7).

### 2. Bloqueo de la app
- **Al abrirla, tras unos minutos sin usarla, al bloquear la pantalla y con «Bloquear Contraseñas»,** la app muestra la pantalla de bloqueo, como la de macOS.
- **Desbloqueo:** con la contraseña del usuario (PAM) o con la huella, si hay un lector y está activado en Ajustes. La huella se comprueba con `fprintd` por D-Bus (`crates/biometrics`) en la propia pantalla de bloqueo. Se descartó pasar por polkit: abriría un cuadro aparte y dependería de que PAM tuviera `pam_fprintd`.
- **Lo que este bloqueo es y no es:** protege la *app* (que nadie abra tus contraseñas en tu sesión abierta). El llavero sigue desbloqueado para la sesión, igual que en macOS. Se dice tal cual en la ayuda.

### 3. Categorías de la barra lateral
- **Todo:** todos los elementos menos los eliminados. Se ordenan por título, sitio, fecha de creación o de modificación.
- **Códigos (TOTP):**
  - Códigos de verificación de 6 u 8 dígitos (RFC 6238) con cuenta atrás.
  - Se añaden con un enlace `otpauth://`, con la clave escrita a mano, leyendo un QR de una imagen o **leyendo un QR de la pantalla** (`crates/screenshot` y decodificación con `rqrr`).
  - Un código puede vivir dentro de un elemento de contraseña o solo.
- **Wi-Fi:**
  - Las redes guardadas en NetworkManager, leídas por D-Bus (`Settings.ListConnections` y `GetSecrets`, que NetworkManager autoriza por polkit).
  - Se muestran la contraseña y un **código QR para compartir la red** con un teléfono.
  - No se editan aquí (eso es Ajustes > Wi-Fi), pero se pueden **olvidar** (`Connection.Delete`, con confirmación).
- **Seguridad:**
  - **Contraseñas débiles,** con una estimación propia de entropía (`strength.rs`): clases de caracteres, secuencias, repeticiones y una lista de contraseñas comunes. `zxcvbn` no está disponible sin red; se puede cambiar más adelante.
  - **Reutilizadas:** la misma contraseña en varios sitios.
  - **Vulneradas,** si está activada «Detectar contraseñas vulneradas» (punto 5).
  - Cada recomendación se puede ocultar («Ocultar recomendación»). Si el sitio publica `/.well-known/change-password`, hay un botón «Cambiar contraseña en el sitio web».
- **Eliminado:** recuperar o borrar para siempre; se vacía solo a los 30 días.
- **Llaves de acceso y Grupos compartidos:** pendientes (punto 9). La primera versión muestra el mosaico de llaves de acceso con 0 y una explicación, y oculta «Grupos compartidos».

### 4. Elemento de contraseña
- **Campos:** título, uno o varios sitios web, usuario, contraseña (oculta, con mostrar y copiar), código de verificación, notas, fechas de creación y modificación, e historial de contraseñas anteriores.
- **Icono:** el del sitio si «Permitir contacto con sitios web» está activo; si no, la inicial sobre fondo gris, como en las capturas.
- **Generador** («Sugerir contraseñas seguras»):
  - Por defecto, 20 caracteres en tres bloques separados por guiones, con mayúsculas, minúsculas y números.
  - Opciones: más largas, solo letras y números, o frase de palabras.
  - Las generadas aparecen en «Visualización > Contraseñas generadas» aunque no se hayan guardado en un elemento.
- **Copiar:**
  - Lo copiado se marca como sensible: el gestor de portapapeles no lo guarda en el historial (MIME `x-kde-passwordManagerHint: secret`, la convención que ya respetan los gestores de portapapeles de KDE y otros).
  - El portapapeles se vacía a los 90 segundos si sigue teniendo lo copiado.

### 5. Privacidad: comprobar contraseñas vulneradas y contactar con sitios web
- **Detectar contraseñas vulneradas:**
  - Usa la API de rangos de Have I Been Pwned (`api.pwnedpasswords.com/range/<5 primeros caracteres del SHA-1>`) con relleno (`Add-Padding: true`).
  - Solo salen del equipo 5 caracteres hexadecimales del hash: el servicio no sabe qué contraseña se comprueba (k-anonimato). La comparación se hace en el equipo.
  - Se comprueba al guardar y una vez al día.
- **Permitir contacto con sitios web:**
  - Descarga el icono del sitio y consulta `/.well-known/change-password`.
  - Los sitios ven la IP del equipo, nunca usuario ni contraseña.
- **Modal «Acerca de Contraseñas y la privacidad…»,** con el mismo diseño que el de PollenDrop, y una fila nueva en «Datos y la privacidad».

### 6. Ventana de Configuración
Igual que la de macOS:
- **Mostrar cuentas como:** Títulos o Sitios.
- **Guardar contraseñas** y «Mostrar sitios excluidos…». Solo tiene efecto con la extensión del navegador (punto 8); hasta entonces se muestra con una nota.
- **Mostrar Contraseñas en la barra de menús:** un icono en la barra (`crates/top-bar`) con buscador. Al elegir un elemento se copia su usuario, contraseña o código. Pide desbloqueo igual que la app.
- **Detectar contraseñas vulneradas** (punto 5).
- **Sugerir contraseñas seguras.**
- **Permitir contacto con sitios web** (punto 5).
- **Actualizar a llaves de acceso automáticamente:** pendiente (punto 9).

### 7. Importar y exportar
- **Importar desde archivo:**
  - CSV de Chrome, Brave, Edge, Firefox, Safari, Bitwarden, 1Password, Proton Pass y KeePassXC. Se detectan las columnas por su nombre y se muestra una vista previa con los duplicados.
  - Base de datos KeePass (`.kdbx`) con el crate `keepass`.
- **Exportar todas las contraseñas a un archivo:** CSV, con un aviso de que queda sin cifrar y confirmación con desbloqueo.
- **Exportar todos los elementos a una app:** el estándar de la FIDO Alliance para pasar credenciales entre gestores (CXF/CXP), que incluye llaves de acceso. Pendiente hasta que haya apps de Linux que lo admitan.

### 8. Autorrelleno en el navegador: extensión con mensajería nativa
- **«Obtener extensión del navegador…»** abre la tienda correspondiente.
- **Extensión propia** para Firefox y navegadores Chromium (Chrome, Brave, Edge), con mensajería nativa: el navegador lanza `malus-passwords-host`, que habla con `passwords-core`.
- **Qué hace:**
  - Ofrece las cuentas del sitio al enfocar un campo de usuario o contraseña y las rellena.
  - Propone guardar al iniciar sesión, según «Guardar contraseñas» y los sitios excluidos.
  - Propone una contraseña segura al crear una cuenta.
  - Rellena códigos de verificación.
- **Seguridad:**
  - El host solo atiende al ID de la extensión firmada (`allowed_origins` / `allowed_extensions`).
  - Cada relleno exige que la app esté desbloqueada.
  - Las URL se comparan por dominio registrable (lista de sufijos públicos), para no rellenar en sitios parecidos.
- **Con el navegador propio de Malus,** la extensión se sustituye por integración directa.

### 9. Pendiente de otras piezas
- **Llaves de acceso:** Linux no tiene un proveedor de llaves de acceso del sistema; cada navegador usa las suyas o llaves físicas.
  - Se implementarán con el navegador propio (proveedor WebAuthn integrado) o, antes, desde la extensión, si la API de los navegadores lo permite.
  - Lo mismo para «Actualizar a llaves de acceso automáticamente».
- **Grupos compartidos y sincronización entre tus equipos:** dependen de Graft (ADR 0018), en concreto de «Mis equipos» y del grupo de equipos con su clave.
  - Compartir con otras personas exigirá además un canal entre usuarios (PollenDrop con contactos o una cuenta futura).
  - «Nuevo grupo para compartir…» queda desactivado hasta entonces.
- **Autorrelleno fuera del navegador** (Edición > Autorrelleno > Contraseñas… en cualquier app):
  - Un selector en el menú global que escribe el usuario o la contraseña en el campo enfocado (`PasteIntoFocusedWindow` del compositor), sin dejarlo en el historial del portapapeles.
  - Se hará después de la extensión, con cuidado de no escribir en la ventana equivocada. Contactos… y Tarjetas de crédito… quedan fuera hasta tener esas apps.
- **Herramientas de escritura y dictado:** son de Apple Intelligence y quedan fuera de este ADR.

### 10. Arquitectura
- **`crates/passwords`:**
  - **`passwords-core` (biblioteca):** almacén sobre Secret Service, modelo, TOTP, generador, análisis de seguridad, importación y exportación. Sin GTK, con pruebas.
  - **`malus-de-passwords` (GTK4):** la app. Expone `org.malus_de.Passwords` por D-Bus para la barra de menús y el host. Una sola instancia, `app_id` `dev.malus.Passwords` (como las demás apps de Malus).
  - **`malus-passwords-host`:** el host de mensajería nativa. Habla con la app por D-Bus y la abre si no está abierta.
- **Ajustes:** «Abrir Contraseñas» lanza `malus-de-passwords` (y deja de buscar seahorse o keepassxc). «Autorrellenar con: Contraseñas» pasa a referirse a ella.
- **Menús:** los de las capturas, por el menú global, con los atajos equivalentes de Malus.
- **Icono:** propio de Malus, no las llaves de Apple.

## Alternativas descartadas
- **Envolver KeePassXC:** es un gestor completo, pero con su propia interfaz Qt, su base de datos y su contraseña maestra. No encaja con «un solo lugar» ni con el diseño de Malus. Se ofrece importar desde él.
- **Seahorse como app:** es un visor del llavero (claves GPG, SSH y secretos crudos), no un gestor de contraseñas de sitios.
- **Bitwarden o Proton Pass integrados:** exigen cuenta y servidor externo.
- **Archivo cifrado propio con contraseña maestra:** una contraseña más que recordar, y si se olvida no hay recuperación. El llavero del sistema ya resuelve el cifrado en reposo.

## Limitaciones aceptadas
- **Sin llaves de acceso,** grupos compartidos ni sincronización en la primera versión.
- **Autorrelleno solo en navegadores con la extensión** hasta la fase 8.
- **El bloqueo protege la app, no el llavero:** otro programa de la sesión con acceso a Secret Service podría leer los secretos. Es el modelo de seguridad de Secret Service en Linux.
- **Wi-Fi sin edición:** solo ver, compartir y olvidar.

## Riesgos
- **Publicar la extensión** en la Chrome Web Store y en addons.mozilla.org exige cuentas de desarrollador, revisión y mantenimiento. Mientras tanto, instalación manual en modo desarrollador.
- **Escribir en el campo equivocado** en el autorrelleno fuera del navegador: exige confirmar la ventana destino.
- **Coincidencia de dominios en el autorrelleno:** un error rellenaría en sitios de phishing. Se usa la lista de sufijos públicos y se prueba a fondo.
- **Llaveros distintos:** en sistemas con KWallet en lugar de gnome-keyring, Secret Service puede comportarse distinto. Hay que probarlo con KWallet y KeePassXC.
- **Gestores de portapapeles ajenos** pueden ignorar la marca de secreto.

---

## Fases

### Fase 0 — `passwords-core` ✅ (2026-12-20)
- [x] Esquema `org.malus_de.Passwords` sobre Secret Service (gio): crear, leer, editar, borrar, Eliminado de 30 días.
- [x] TOTP (RFC 6238, SHA-1/256/512, `otpauth://`), generador al estilo de Apple, fortaleza propia y detección de reutilizadas.
- [x] Pruebas con un backend en memoria (14). El backend de Secret Service no tiene prueba automática: el sistema no trae `dbus-run-session` para levantar un llavero aislado.

### Fase 1 — App: ventana, bloqueo y menús 🟡
- [x] Ventana de tres columnas como la de macOS: barra lateral de cristal con mosaicos (se oculta con su botón o ⌃⌘S, y se recuerda), lista con título, contador y ↑↓/+, y detalle con el buscador «Buscar en {categoría}». Seguridad con aviso y recomendaciones en rojo/gris. Estados vacíos con glifo. Avisos breves («Copiado») sobre el contenido.
- [x] Pantalla de bloqueo con la contraseña del usuario (PAM, `malus_de_common::pam_auth`); bloqueo tras 5 min en segundo plano, al bloquear la pantalla o suspender (logind) y con «Bloquear Contraseñas».
- [x] Huella con `fprintd` (2026-12-28). Falta probarla con un lector de verdad.
- [x] Menús Contraseñas, Archivo, Edición, Visualización, Ventana y Ayuda por dbusmenu, con atajos. El primero lleva `x-malus-app-menu` y la barra lo pone en el menú con el nombre de la app. Edición reenvía deshacer/cortar/copiar/pegar/emojis al campo de texto con el foco. Lo que Malus aún no ofrece (importar, exportar, extensión, configuración, grupos compartidos, mosaicos de ventana) sale desactivado.
- [x] Ajustes: «Abrir Contraseñas» lanza la app.
- [x] Ajustes de la interfaz (2026-12-20): cabeceras de 53 px con 8 px de margen en los cuatro lados; buscador de 37 px, el alto de la cápsula del botón de la barra lateral; glifo propio de barra lateral; ordenar (solo con dos elementos o más) y «+» en una cápsula de cristal; mosaicos y tarjeta con radio de 32 px; llave del tema de iconos en el detalle vacío; semáforos de la pantalla de bloqueo en el mismo sitio que con la app desbloqueada.
- [x] Ventana «Acerca de Contraseñas» (`about.rs`), como la de macOS: icono, nombre, versión y copyright de Malus DE; minimizar y zoom apagados.
- `MALUS_PASSWORDS_MEMORY=1` abre la app con un llavero en memoria y elementos de ejemplo, sin bloqueo (pruebas y capturas).

### Fase 2 — Elementos y códigos ✅
- [x] Nueva contraseña y edición, con historial y generador.
- [x] «Contraseñas generadas» (Visualización ▸ Contraseñas generadas): el editor apunta la última contraseña que propuso el generador al cerrar la hoja, se guarde o no (`ItemKind::Generated`, sin duplicados). Quedan fuera de las categorías y de Seguridad; la ventana permite revelar, copiar y eliminar.
- [x] Códigos: `otpauth://` y clave manual.
- [x] QR de imagen y de la pantalla (`passwords_core::qr`, con `rqrr`): botón junto al campo del código. La pantalla se captura por IPC al compositor (como Capturas) con la hoja del editor oculta, y el PNG se borra tras leerlo. Si hay varios QR, se toma el primero que sea un `otpauth://totp` válido.
- [x] Copiar con marca de secreto (`x-kde-passwordManagerHint`) y vaciado a los 90 s; `crates/clipboard` ya respetaba la marca.

### Fase 3 — Wi-Fi ✅
- [x] Redes de NetworkManager con su contraseña y QR para compartir (`passwords_core::wifi`, por gio en el bus del sistema).
  - El hilo del llavero las lee en cada carga y al abrir el mosaico, y las añade a la biblioteca como `ItemKind::WiFi` (`id` `wifi:<uuid>`). Nunca se guardan en el llavero y se olvidan al bloquear.
  - Solo salen en su mosaico: ni en Todo ni en Seguridad. La conectada va primera, con el icono azul y «(conectada)»; las demás, en gris.
  - Detalle con el diseño de macOS: tarjeta con icono y nombre, filas Nombre, Contraseña (se ve al pasar el ratón, se copia con un clic), Tipo y Código QR. En la cabecera, Compartir (copiar o ver el QR) y Olvidar.
  - Solo se listan las redes que usan contraseña (WEP, WPA, WPA3). Las abiertas y las empresariales (802.1X, van con una cuenta) se quedan en Ajustes > Wi-Fi; no se borran del sistema.
  - Si polkit no deja leer la contraseña, la red sale igual, sin ella.
  - El QR (`WIFI:T:WPA;S:…;P:…;;`, crate `qrcode`) solo se muestra en su modal, al pedirlo, porque lleva la contraseña.

### Fase 4 — Seguridad y privacidad 🟡
- [x] Débiles, reutilizadas y ocultar recomendación.
- [x] Vulneradas (`passwords_core::breach`): HIBP con k-anonimato y `Add-Padding`, una petición por prefijo y la comparación en el equipo.
  - La petición la hace `curl`, como el informe de fallos: no hay otro cliente HTTP en el proyecto y solo lleva el prefijo.
  - Se comprueba al cargar y al guardar, y cada hora se revisa lo que lleve más de un día. El resultado va en el elemento (`BreachStatus`, en el llavero) con el hash comprobado, y deja de valer al cambiar la contraseña.
  - **Apagado por defecto**, porque contacta con un servicio externo. Se enciende desde el aviso de Seguridad o en el menú de la app («Detectar contraseñas vulneradas») hasta que exista la ventana de Configuración (fase 6).
- [ ] «Cambiar contraseña en el sitio web» con `/.well-known/change-password`. Hoy el enlace abre el sitio.
- [ ] Iconos de sitios.
- [ ] Modal «Acerca de Contraseñas y la privacidad…» y fila en «Datos y la privacidad».

### Fase 5 — Importar y exportar ⬜
- [ ] CSV de los gestores y navegadores habituales, con vista previa y duplicados; `.kdbx`.
- [ ] Exportar a CSV con aviso y desbloqueo.

### Fase 6 — Configuración y barra de menús ⬜
- [ ] Ventana de Configuración.
- [ ] Contraseñas en la barra de menús (`crates/top-bar`) por D-Bus.

### Fase 7 — Extensión del navegador ⬜
- [ ] `malus-passwords-host` y manifiestos de mensajería nativa para Firefox y Chromium (Chrome, Brave, Edge).
- [ ] Extensión: rellenar, guardar, proponer contraseña segura, códigos; sitios excluidos.
- [ ] Publicación en las tiendas.

### Fase 8 — Autorrelleno fuera del navegador ⬜
- [ ] Edición > Autorrelleno > Contraseñas… en el menú global, escribiendo en el campo enfocado sin pasar por el historial del portapapeles.

### Pendientes de otras piezas
- [ ] Llaves de acceso y «Actualizar a llaves de acceso» (navegador propio o API de extensiones).
- [ ] Grupos compartidos y sincronización (Graft, ADR 0018).
- [ ] Exportar a una app (CXF/CXP).
