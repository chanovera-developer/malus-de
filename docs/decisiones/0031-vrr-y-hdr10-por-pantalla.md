# ADR 0031 — VRR y HDR10 por pantalla (M19)

## Estado

Decisión adoptada el 2027-01-02. La implementación está en `93be8165`. El hito sigue abierto hasta validar las salidas físicas.

## Decisión

Cada salida DRM conserva sus preferencias de VRR y HDR en `monitors.toml`. Ambas vienen desactivadas. Al conectar una pantalla, el compositor comprueba qué admite la combinación actual de monitor, conector y controlador. Los perfiles guardan la elección del usuario y descartan las capacidades detectadas, porque otra pantalla puede ocupar el mismo conector.

- [VRR](../../crates/compositor/src/backend/drm/vrr.rs) se aplica al presentar el siguiente fotograma. Si el controlador exige cambiar el modo de vídeo, Ajustes omite «Solo en pantalla completa» para evitar parpadeos. Las salidas duplicadas usan frecuencia fija.
- [HDR10](../../crates/compositor/src/backend/drm/hdr.rs) requiere PQ en el EDID, KMS atómico con metadatos HDR, RGB BT.2020, salida de 10 bits y composición en coma flotante. El compositor prueba el cambio con `TEST_ONLY` antes de aplicarlo. Ajustes da 15 segundos para confirmar HDR o VRR en «Siempre».
- [Wayland](../../crates/compositor/src/color_management.rs) admite descripciones paramétricas sRGB y BT.2020 PQ. La [escena](../../crates/compositor/src/output_view.rs) conserva las luces por encima del blanco SDR en RGBA16F. La salida PQ sitúa el blanco SDR en 203 cd/m². En HDR se mantienen brillo y Night Shift y se omite el perfil ICC de SDR. HLG y los metadatos dinámicos quedan fuera de esta versión.
- La [política de batería](0010-bateria-pendiente.md) puede forzar SDR temporalmente. Al volver a la corriente se recupera la elección por pantalla. Cada aplicación decide qué formato descarga.

## Evidencia y pruebas de cierre

Las pruebas del 2027-01-01 comprobaron los cambios de color con un cliente Wayland y midieron negro, blanco SDR y una luz PQ en una textura de 10 bits de la GPU. El panel eDP-1 no anuncia VRR ni expone las propiedades DRM necesarias para HDR10. La prueba de textura no verifica la señal que recibe un monitor.

Al probar, registrar monitor, conexión, GPU, controlador, modo, resultado y cualquier incidencia. Usar el indicador del propio monitor para confirmar la señal cuando esté disponible.

- [ ] **VRR.** Variar los FPS de una aplicación a pantalla completa. Comprobar que la frecuencia la sigue y vuelve a ser fija al salir. Probar «Siempre», la cancelación y la reconexión.
- [ ] **HDR10.** Confirmar que el monitor recibe HDR10, que se distinguen las luces intensas y que el escritorio SDR conserva un blanco legible. Dejar vencer la confirmación y comprobar la vuelta a SDR.
- [ ] **Dos pantallas.** Mover vídeo PQ entre pantallas HDR y SDR. Comprobar giro, duplicación, capturas, efectos, Night Shift y restauración del perfil ICC al volver a SDR.
- [ ] **Energía.** Probar desconexión y reconexión del cargador, suspensión y reanudación. Comprobar que se recuperan las preferencias de cada pantalla.
- [ ] **TV y sensores.** Probar la elección entre extender y duplicar al conectar una TV. Verificar el brillo automático y True Tone en un equipo con los sensores correspondientes.

Los problemas de escalado de M8 se siguen en el [ADR 0005](0005-escalado-pantallas-pendiente.md).
