# 0032. Compartir una fuente por el portal ScreenCast

**2027-01-02 · M20 · Implementado, pendiente de validación en una sesión DRM**

## Decisión

El backend D-Bus de Malus ofrece `org.freedesktop.impl.portal.ScreenCast` versión 3 junto a FileChooser. El portal de escritorio gestiona la conexión PipeWire de la aplicación. Malus valida al propietario de `org.freedesktop.portal.Desktop`, vincula la sesión a su aplicación y pide consentimiento cada vez que se inicia la transmisión. El selector GTK permite elegir un monitor, un área de ese monitor o una ventana, según los tipos solicitados.

El compositor DRM conserva los objetos de la lista ofrecida al usuario. El índice de selección pertenece a esa lista. El socket está en el directorio privado de ejecución y el compositor comprueba el UID y la ruta de ejecución del portal instalado en `/usr/local/bin/malus-de-portal`. Sólo hay una transmisión simultánea. El bloqueo, la desaparición de la fuente, el cierre de la sesión y el botón de la barra terminan el flujo.

## Captura

- El monitor se lee del fotograma completo. El recorte se valida en píxeles físicos y se cancela si cambia la resolución. El cursor se dibuja después de la lectura cuando se compone por software.
- La ventana se renderiza por separado con la misma ruta que Continuidad Espacial. Si cambia de tamaño, la imagen se adapta al tamaño negociado con bandas negras.
- Un canal acotado descarta fotogramas si el consumidor se retrasa. GStreamer recibe RGBA por un socket, convierte a BGRx y publica con `pipewiresink`. El portal busca el nodo con `pw-dump` y devuelve su identificador. No se escriben capturas en disco.
- El coste incluye lectura de GPU y copias por CPU. El objetivo es de hasta 30 fotogramas por segundo. Quedan fuera de esta versión el cursor integrado, varias fuentes simultáneas, los permisos persistentes y la captura directa de Wayland para `grim`.

## Verificación

La prueba `pipewire_roundtrip` de `malus-de-portal` requiere un servidor PipeWire aislado sin gestor de sesión. Enlaza un consumidor con `pw-link` y comprueba tres fotogramas sintéticos. Las pruebas unitarias cubren filtros de fuentes, límites de área, bandas negras y la firma de la respuesta.

En una sesión nueva de Malus, probar en Firefox, Chromium y OBS. Comprobar la orientación con un recorte asimétrico, superponer una segunda ventana a la elegida, redimensionar y verificar el indicador en cada monitor. Detener desde la barra y desde la aplicación, bloquear y desconectar el monitor. En cada caso comprobar que el nodo desaparece y que la siguiente solicitud vuelve a pedir permiso.
