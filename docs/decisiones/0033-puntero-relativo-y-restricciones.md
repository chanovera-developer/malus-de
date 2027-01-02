# 0033. Movimiento relativo y captura del puntero

**2027-01-02 · M21 · Implementado, pendiente de validación en aplicaciones**

## Decisión

Un juego que gira la cámara necesita recibir el desplazamiento del ratón incluso cuando el cursor permanece inmóvil. El compositor anuncia `relative-pointer-v1` y `pointer-constraints-v1` mediante Smithay. La [política de captura](../../crates/compositor/src/pointer_capture.rs) se comparte entre DRM, Winit y la entrada remota de [Continuidad espacial](0025-continuidad-espacial-control-pantalla-ventana.md).

- En DRM, los eventos relativos conservan los desplazamientos con y sin aceleración y la marca de tiempo de libinput en microsegundos. Para los dispositivos absolutos se calcula la diferencia entre muestras y se usa el mismo valor en ambos campos.
- El bloqueo mantiene la posición del cursor. El confinamiento limita su posición a la superficie y a la región solicitada, y permite deslizarlo por un borde. En ambos casos se envía el movimiento relativo completo.
- Malus comprueba el foco del puntero y del teclado, incluidas las subsuperficies. La sesión bloqueada, las vistas del compositor como Exposé y el control de otro equipo impiden activar la captura.
- `Super + Esc` libera el puntero. La misma superficie no puede volver a capturarlo de inmediato aunque su restricción sea persistente. Al desbloquear se conserva la posición en lugar de aplicar la sugerencia del cliente.

La búsqueda de la superficie bajo el cursor se hace fuera de `with_pointer_constraint`. Smithay mantiene el cerrojo de la superficie durante esa llamada y la búsqueda necesita acceder a ella de nuevo.

## Verificación

Las pruebas cubren regiones locales con exclusiones, bordes y esquinas. Un cliente Wayland aislado comprueba el bloqueo, los dos desplazamientos, la marca de tiempo y la liberación de una restricción de un solo uso.

Queda probar un juego nativo y otro bajo XWayland, cambiar de ventana con el puntero bloqueado, liberar con `Super + Esc` y comprobar que un cliente remoto respeta el confinamiento al llegar al borde de una pantalla.
