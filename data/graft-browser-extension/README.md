# Extensión de navegador para Graft (Malus DE)

Esta extensión mínima (Manifest V3) comparte únicamente la URL (`http://` o `https://`) y el título de la pestaña activa de ventanas **normales** con `malus-de-link` a través de `malus-de-ctl graft native-host`.

- Las ventanas privadas / de incógnito se ignoran por completo.
- Las pestañas internas (`about:`, `chrome://`, `file://`, `moz-extension://`) nunca se publican.
- No requiere cuentas ni permisos de lectura del contenido de las páginas.

## Instalación manual (Firefox / Chromium)

1. Crea el lanzador del host nativo (por ejemplo en `/usr/local/bin/malus-graft-native-host` con `chmod +x`):
   ```sh
   #!/bin/sh
   exec malus-de-ctl graft native-host
   ```
2. Copia `dev.malus.graft.json` en:
   - Firefox: `~/.mozilla/native-messaging-hosts/dev.malus.graft.json`
   - Chromium/Chrome: `~/.config/chromium/NativeMessagingHosts/dev.malus.graft.json` (añadiendo `"allowed_origins": ["chrome-extension://<ID>/"]`).
3. Carga `data/graft-browser-extension/` como extensión descomprimida en tu navegador.
