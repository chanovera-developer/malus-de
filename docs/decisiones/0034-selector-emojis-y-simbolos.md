# 0034. Selector de emojis y símbolos junto al cursor de texto

**2027-01-02 · M21 · Implementado, pendiente de validación en varias pantallas**

## Decisión

El selector toma el foco al abrirse. Para conservar la posición del campo anterior, [el compositor](../../crates/compositor/src/state.rs) guarda la esquina superior izquierda del rectángulo que la aplicación comunica por `text-input-v3`. El cambio entra en vigor con el `commit` del campo. Al pedir el selector, Malus convierte esa posición a coordenadas del escritorio y comprueba que pertenezca a una pantalla.

La posición se reserva durante cinco segundos para la ventana `dev.malus.Emoji` del componente verificado `malus-de-clipboard-ui`. Si falta la posición o ha caducado, se usa el puntero. La ventana se ajusta al área útil, queda fuera del mosaico automático y no restaura la geometría de una apertura anterior.

El [selector GTK](../../crates/clipboard-ui/src/emoji.rs) conserva los emojis de GTK y añade 40 símbolos matemáticos, flechas y divisas, además de 12 kaomojis. La búsqueda acepta nombres y categorías en español e inglés. Cuando hay kaomojis en los resultados o en los recientes, la cuadrícula pasa a dos columnas para mostrar las expresiones completas.

Al perder el foco se espera a que GTK termine el ciclo de eventos antes de cerrar la ventana. Así, volver a pulsar `Ctrl + Super + Espacio` evita un segundo cierre durante la retirada de la ventana.

## Verificación y alcance

Las pruebas cubren la identificación de la ventana, la exclusión de la geometría guardada y la búsqueda. La doble activación se comprobó con GTK Broadway. Queda verificar la posición real junto al campo en pantallas con escalas distintas, cerca de sus bordes y en aplicaciones que omiten el rectángulo.

La integración de IBus y Fcitx5 sigue pendiente. El soporte actual de `text-input-v3` permite leer el rectángulo del cursor, mientras que `input-method-v2` y `virtual-keyboard-v1` aún no están implementados.
