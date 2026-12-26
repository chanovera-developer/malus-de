/* Ventana animada de Branches (sección «Tus archivos. Mejor que en Finder.»).
   Es una sola ventana con las medidas, los iconos y los textos de la aplicación. Se dibuja a su tamaño
   lógico y se escala al hueco disponible. Cada pestaña es una escena de SCENES: monta su contenido y
   lo anima en bucle, solo mientras se ve. Con movimiento reducido se queda en la pose principal. */
(function () {
  "use strict";
  var root = document.querySelector("[data-branches-showcase]");
  var stage = root && root.querySelector(".branches-stage");
  if (!stage) { return; }
  var ASSETS = new URL("assets/br/", document.currentScript.src).href;
  var reduce = !!window.matchMedia && matchMedia("(prefers-reduced-motion: reduce)").matches;
  var EASE = "cubic-bezier(.32,.72,0,1)";

  // Iconos de assets/icons/Malus (viewBox de 256) y glifos de las carpetas (viewBox de 64)
  var ICONS = {
    "document-open-recent": '<path d="M128,20A108,108,0,1,0,236,128,108.12,108.12,0,0,0,128,20Zm0,192a84,84,0,1,1,84-84A84.09,84.09,0,0,1,128,212Zm68-84a12,12,0,0,1-12,12H128a12,12,0,0,1-12-12V72a12,12,0,0,1,24,0v44h44A12,12,0,0,1,196,128Z"/>',
    "folder-publicshare": '<path d="M176,156a43.78,43.78,0,0,0-29.09,11L106.1,140.8a44.07,44.07,0,0,0,0-25.6L146.91,89a43.83,43.83,0,1,0-13-20.17L93.09,95a44,44,0,1,0,0,65.94L133.9,187.2A44,44,0,1,0,176,156Zm0-120a20,20,0,1,1-20,20A20,20,0,0,1,176,36ZM64,148a20,20,0,1,1,20-20A20,20,0,0,1,64,148Zm112,72a20,20,0,1,1,20-20A20,20,0,0,1,176,220Z"/>',
    "system-software-install": '<path d="M244,160a12,12,0,0,1-12,12H200.67l17.66,29.89a12,12,0,1,1-20.66,12.21L140.9,118a12,12,0,0,1,20.66-12.2L186.48,148H232A12,12,0,0,1,244,160ZM133.15,148H97.39L162.33,38.11A12,12,0,1,0,141.67,25.9L128,49,114.33,25.9A12,12,0,1,0,93.67,38.11l20.39,34.51L69.52,148H24a12,12,0,0,0,0,24H133.15a12,12,0,0,0,0-24ZM58.83,189.67a12,12,0,0,0-16.43,4.22l-4.73,8A12,12,0,1,0,58.33,214.1l4.73-8A12,12,0,0,0,58.83,189.67Z"/>',
    "user-desktop": '<path d="M208,36H48A28,28,0,0,0,20,64V172a28,28,0,0,0,28,28h68v12H96a12,12,0,0,0,0,24h64a12,12,0,0,0,0-24H140V200h68a28,28,0,0,0,28-28V64A28,28,0,0,0,208,36ZM48,60H208a4,4,0,0,1,4,4v72H44V64A4,4,0,0,1,48,60ZM208,176H48a4,4,0,0,1-4-4V160H212v12A4,4,0,0,1,208,176Z"/>',
    "folder-documents": '<path d="M216.49,79.52l-56-56A12,12,0,0,0,152,20H56A20,20,0,0,0,36,40V216a20,20,0,0,0,20,20H200a20,20,0,0,0,20-20V88A12,12,0,0,0,216.49,79.52ZM160,57l23,23H160ZM60,212V44h76V92a12,12,0,0,0,12,12h48V212Zm112-80a12,12,0,0,1-12,12H96a12,12,0,0,1,0-24h64A12,12,0,0,1,172,132Zm0,40a12,12,0,0,1-12,12H96a12,12,0,0,1,0-24h64A12,12,0,0,1,172,172Z"/>',
    "folder-download": '<path d="M228,144v64a12,12,0,0,1-12,12H40a12,12,0,0,1-12-12V144a12,12,0,0,1,24,0v52H204V144a12,12,0,0,1,24,0Zm-108.49,8.49a12,12,0,0,0,17,0l40-40a12,12,0,0,0-17-17L140,115V32a12,12,0,0,0-24,0v83L96.49,95.51a12,12,0,0,0-17,17Z"/>',
    "folder-pictures": '<path d="M144,96a16,16,0,1,1,16,16A16,16,0,0,1,144,96Zm92-40V200a20,20,0,0,1-20,20H40a20,20,0,0,1-20-20V56A20,20,0,0,1,40,36H216A20,20,0,0,1,236,56ZM44,60v79.72l33.86-33.86a20,20,0,0,1,28.28,0L147.31,147l17.18-17.17a20,20,0,0,1,28.28,0L212,149.09V60Zm0,136H162.34L92,125.66l-48,48Zm168,0V183l-33.37-33.37L164.28,164l32,32Z"/>',
    "folder-projects": '<path d="M100,100a12,12,0,0,1,12-12h32a12,12,0,0,1,0,24H112A12,12,0,0,1,100,100ZM236,68V196a20,20,0,0,1-20,20H40a20,20,0,0,1-20-20V68A20,20,0,0,1,40,48H76V40a28,28,0,0,1,28-28h48a28,28,0,0,1,28,28v8h36A20,20,0,0,1,236,68ZM100,48h56V40a4,4,0,0,0-4-4H104a4,4,0,0,0-4,4ZM44,72v35.23A180.06,180.06,0,0,0,128,128a180,180,0,0,0,84-20.78V72ZM212,192V133.94A204.27,204.27,0,0,1,128,152a204.21,204.21,0,0,1-84-18.06V192Z"/>',
    "user-home": '<path d="M222.14,105.85l-80-80a20,20,0,0,0-28.28,0l-80,80A19.86,19.86,0,0,0,28,120v96a12,12,0,0,0,12,12h64a12,12,0,0,0,12-12V164h24v52a12,12,0,0,0,12,12h64a12,12,0,0,0,12-12V120A19.86,19.86,0,0,0,222.14,105.85ZM204,204H164V152a12,12,0,0,0-12-12H104a12,12,0,0,0-12,12v52H52V121.65l76-76,76,76Z"/>',
    "drive-harddisk": '<path d="M224,60H32A20,20,0,0,0,12,80v96a20,20,0,0,0,20,20H224a20,20,0,0,0,20-20V80A20,20,0,0,0,224,60Zm-4,112H36V84H220Zm-56-44a16,16,0,1,1,16,16A16,16,0,0,1,164,128Z"/>',
    "network-wireless": '<path d="M144,204a16,16,0,1,1-16-16A16,16,0,0,1,144,204ZM239.61,83.91a176,176,0,0,0-223.22,0,12,12,0,1,0,15.23,18.55,152,152,0,0,1,192.76,0,12,12,0,1,0,15.23-18.55Zm-32.16,35.73a128,128,0,0,0-158.9,0,12,12,0,0,0,14.9,18.81,104,104,0,0,1,129.1,0,12,12,0,0,0,14.9-18.81ZM175.07,155.3a80.05,80.05,0,0,0-94.14,0,12,12,0,0,0,14.14,19.4,56,56,0,0,1,65.86,0,12,12,0,1,0,14.14-19.4Z"/>',
    "network-workgroup": '<path d="M128,20A108,108,0,1,0,236,128,108.12,108.12,0,0,0,128,20Zm0,187a113.4,113.4,0,0,1-20.39-35h40.82a116.94,116.94,0,0,1-10,20.77A108.61,108.61,0,0,1,128,207Zm-26.49-59a135.42,135.42,0,0,1,0-40h53a135.42,135.42,0,0,1,0,40ZM44,128a83.49,83.49,0,0,1,2.43-20H77.25a160.63,160.63,0,0,0,0,40H46.43A83.49,83.49,0,0,1,44,128Zm84-79a113.4,113.4,0,0,1,20.39,35H107.59a116.94,116.94,0,0,1,10-20.77A108.61,108.61,0,0,1,128,49Zm50.73,59h30.82a83.52,83.52,0,0,1,0,40H178.75a160.63,160.63,0,0,0,0-40Zm20.77-24H173.71a140.82,140.82,0,0,0-15.5-34.36A84.51,84.51,0,0,1,199.52,84ZM97.79,49.64A140.82,140.82,0,0,0,82.29,84H56.48A84.51,84.51,0,0,1,97.79,49.64ZM56.48,172H82.29a140.82,140.82,0,0,0,15.5,34.36A84.51,84.51,0,0,1,56.48,172Zm101.73,34.36A140.82,140.82,0,0,0,173.71,172h25.81A84.51,84.51,0,0,1,158.21,206.36Z"/>',
    "user-trash": '<path d="M216,48H180V36A28,28,0,0,0,152,8H104A28,28,0,0,0,76,36V48H40a12,12,0,0,0,0,24h4V208a20,20,0,0,0,20,20H192a20,20,0,0,0,20-20V72h4a12,12,0,0,0,0-24ZM100,36a4,4,0,0,1,4-4h48a4,4,0,0,1,4,4V48H100Zm88,168H68V72H188ZM116,104v64a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Zm48,0v64a12,12,0,0,1-24,0V104a12,12,0,0,1,24,0Z"/>',
    "go-previous": '<path d="M168.49,199.51a12,12,0,0,1-17,17l-80-80a12,12,0,0,1,0-17l80-80a12,12,0,0,1,17,17L97,128Z"/>',
    "go-next": '<path d="M184.49,136.49l-80,80a12,12,0,0,1-17-17L159,128,87.51,56.49a12,12,0,1,1,17-17l80,80A12,12,0,0,1,184.49,136.49Z"/>',
    "view-grid": '<path d="M100,36H56A20,20,0,0,0,36,56v44a20,20,0,0,0,20,20h44a20,20,0,0,0,20-20V56A20,20,0,0,0,100,36ZM96,96H60V60H96ZM200,36H156a20,20,0,0,0-20,20v44a20,20,0,0,0,20,20h44a20,20,0,0,0,20-20V56A20,20,0,0,0,200,36Zm-4,60H160V60h36Zm-96,40H56a20,20,0,0,0-20,20v44a20,20,0,0,0,20,20h44a20,20,0,0,0,20-20V156A20,20,0,0,0,100,136Zm-4,60H60V160H96Zm104-60H156a20,20,0,0,0-20,20v44a20,20,0,0,0,20,20h44a20,20,0,0,0,20-20V156A20,20,0,0,0,200,136Zm-4,60H160V160h36Z"/>',
    "view-list": '<path d="M76,64A12,12,0,0,1,88,52H216a12,12,0,0,1,0,24H88A12,12,0,0,1,76,64Zm140,52H88a12,12,0,0,0,0,24H216a12,12,0,0,0,0-24Zm0,64H88a12,12,0,0,0,0,24H216a12,12,0,0,0,0-24ZM44,112a16,16,0,1,0,16,16A16,16,0,0,0,44,112Zm0-64A16,16,0,1,0,60,64,16,16,0,0,0,44,48Zm0,128a16,16,0,1,0,16,16A16,16,0,0,0,44,176Z"/>',
    "view-column": '<path d="M200,36H56A20,20,0,0,0,36,56V200a20,20,0,0,0,20,20H200a20,20,0,0,0,20-20V56A20,20,0,0,0,200,36ZM60,60h56V196H60ZM196,196H140V60h56Z"/>',
    "view-gallery": '<path d="M184,44H72A20,20,0,0,0,52,64V192a20,20,0,0,0,20,20H184a20,20,0,0,0,20-20V64A20,20,0,0,0,184,44Zm-4,144H76V68H180ZM244,56V200a12,12,0,0,1-24,0V56a12,12,0,0,1,24,0ZM36,56V200a12,12,0,0,1-24,0V56a12,12,0,0,1,24,0Z"/>',
    "utilities-terminal": '<path d="M72.5,150.63,100.79,128,72.5,105.37a12,12,0,1,1,15-18.74l40,32a12,12,0,0,1,0,18.74l-40,32a12,12,0,0,1-15-18.74ZM144,172h32a12,12,0,0,0,0-24H144a12,12,0,0,0,0,24ZM236,56V200a20,20,0,0,1-20,20H40a20,20,0,0,1-20-20V56A20,20,0,0,1,40,36H216A20,20,0,0,1,236,56Zm-24,4H44V196H212Z"/>',
    "view-sort-ascending": '<path d="M128,128a12,12,0,0,1-12,12H48a12,12,0,0,1,0-24h68A12,12,0,0,1,128,128ZM48,76H180a12,12,0,0,0,0-24H48a12,12,0,0,0,0,24Zm52,104H48a12,12,0,0,0,0,24h52a12,12,0,0,0,0-24Zm132.49-20.49a12,12,0,0,0-17,0L196,179V112a12,12,0,0,0-24,0v67l-19.51-19.52a12,12,0,0,0-17,17l40,40a12,12,0,0,0,17,0l40-40A12,12,0,0,0,232.49,159.51Z"/>',
    "pan-down": '<path d="M216.49,104.49l-80,80a12,12,0,0,1-17,0l-80-80a12,12,0,0,1,17-17L128,159l71.51-71.52a12,12,0,0,1,17,17Z"/>',
    "document-send": '<path d="M220,112v96a20,20,0,0,1-20,20H56a20,20,0,0,1-20-20V112A20,20,0,0,1,56,92H76a12,12,0,0,1,0,24H60v88H196V116H180a12,12,0,0,1,0-24h20A20,20,0,0,1,220,112ZM96.49,72.49,116,53v83a12,12,0,0,0,24,0V53l19.51,19.52a12,12,0,1,0,17-17l-40-40a12,12,0,0,0-17,0l-40,40a12,12,0,1,0,17,17Z"/>',
    "tag": '<path d="M246.15,133.18,146.83,33.86A19.85,19.85,0,0,0,132.69,28H40A12,12,0,0,0,28,40v92.69a19.85,19.85,0,0,0,5.86,14.14l99.32,99.32a20,20,0,0,0,28.28,0l84.69-84.69A20,20,0,0,0,246.15,133.18Zm-98.83,93.17L52,131V52h79l95.32,95.32ZM104,88A16,16,0,1,1,88,72,16,16,0,0,1,104,88Z"/>',
    "view-more": '<path d="M144,128a16,16,0,1,1-16-16A16,16,0,0,1,144,128ZM60,112a16,16,0,1,0,16,16A16,16,0,0,0,60,112Zm136,0a16,16,0,1,0,16,16A16,16,0,0,0,196,112Z"/>',
    "system-search": '<path d="M232.49,215.51,185,168a92.12,92.12,0,1,0-17,17l47.53,47.54a12,12,0,0,0,17-17ZM44,112a68,68,0,1,1,68,68A68.07,68.07,0,0,1,44,112Z"/>',
    "folder": '<path d="M216,68H133.39l-26-29.29a20,20,0,0,0-15-6.71H40A20,20,0,0,0,20,52V200.62A19.41,19.41,0,0,0,39.38,220H216.89A19.13,19.13,0,0,0,236,200.89V88A20,20,0,0,0,216,68ZM44,56H90.61l10.67,12H44ZM212,196H44V92H212Z"/>',
    "pan-end": '<path d="M184.49,136.49l-80,80a12,12,0,0,1-17-17L159,128,87.51,56.49a12,12,0,1,1,17-17l80,80A12,12,0,0,1,184.49,136.49Z"/>',
    "window-close": '<path d="M208.49,191.51a12,12,0,0,1-17,17L128,145,64.49,208.49a12,12,0,0,1-17-17L111,128,47.51,64.49a12,12,0,0,1,17-17L128,111l63.51-63.52a12,12,0,0,1,17,17L145,128Z"/>',
    "edit-clear": '<path d="M216,36H68.53a20.09,20.09,0,0,0-17.15,9.71L5.71,121.83a12,12,0,0,0,0,12.34l45.67,76.12A20.09,20.09,0,0,0,68.53,220H216a20,20,0,0,0,20-20V56A20,20,0,0,0,216,36Zm-4,160H70.8L30,128,70.8,60H212ZM103.51,143.51,119,128l-15.52-15.51a12,12,0,0,1,17-17L136,111l15.51-15.52a12,12,0,0,1,17,17L153,128l15.52,15.51a12,12,0,0,1-17,17L136,145l-15.51,15.52a12,12,0,0,1-17-17Z"/>',
    "window-new": '<path d="M216,36H40A20,20,0,0,0,20,56V200a20,20,0,0,0,20,20H216a20,20,0,0,0,20-20V56A20,20,0,0,0,216,36Zm-4,160H44V60H212ZM60,92a16,16,0,1,1,16,16A16,16,0,0,1,60,92Zm48,0a16,16,0,1,1,16,16A16,16,0,0,1,108,92Z"/>',
    "object-rotate-left": '<path d="M228,128a100,100,0,0,1-98.66,100H128a99.39,99.39,0,0,1-68.62-27.29,12,12,0,0,1,16.48-17.45,76,76,0,1,0-1.57-109c-.13.13-.25.25-.39.37L54.89,92H72a12,12,0,0,1,0,24H24a12,12,0,0,1-12-12V56a12,12,0,0,1,24,0V76.72L57.48,57.06A100,100,0,0,1,228,128Z"/>',
    "document-edit": '<path d="M230.14,70.54,185.46,25.85a20,20,0,0,0-28.29,0L33.86,149.17A19.85,19.85,0,0,0,28,163.31V208a20,20,0,0,0,20,20H92.69a19.86,19.86,0,0,0,14.14-5.86L230.14,98.82a20,20,0,0,0,0-28.28ZM91,204H52V165l84-84,39,39ZM192,103,153,64l18.34-18.34,39,39Z"/>',
    "view-fullscreen": '<path d="M220,48V88a12,12,0,0,1-24,0V60H168a12,12,0,0,1,0-24h40A12,12,0,0,1,220,48ZM88,196H60V168a12,12,0,0,0-24,0v40a12,12,0,0,0,12,12H88a12,12,0,0,0,0-24Zm120-40a12,12,0,0,0-12,12v28H168a12,12,0,0,0,0,24h40a12,12,0,0,0,12-12V168A12,12,0,0,0,208,156ZM88,36H48A12,12,0,0,0,36,48V88a12,12,0,0,0,24,0V60H88a12,12,0,0,0,0-24Z"/>',
    "object-select": '<path d="M232.49,80.49l-128,128a12,12,0,0,1-17,0l-56-56a12,12,0,1,1,17-17L96,183,215.51,63.51a12,12,0,0,1,17,17Z"/>'
  };
  var GLYPHS = {
    "downloads": '<path d="m31.998 24.972a10.999 10.999 0 0 0-10.999 10.999 10.999 10.999 0 0 0 10.999 10.999 10.999 10.999 0 0 0 10.999-10.999 10.999 10.999 0 0 0-10.999-10.999zm0 5.0004c0.5556 0 1.0016 0.44599 1.0016 0.99782v7.5819l1.8293-1.8255a0.99955 0.99955 0 1 1 1.4136 1.4136l-3.5339 3.5377a1.0129 1.0129 0 0 1-1.0847 0.21922h-0.0038c-0.08693-0.0378-0.15874-0.09827-0.22678-0.15118l-0.0378-0.02646c-0.0189-0.01512-0.04536-0.02268-0.06425-0.04158l-3.5339-3.5377a0.99955 0.99955 0 1 1 1.4136-1.4136l1.8293 1.8293v-7.5857c0-0.5556 0.44599-1.0016 0.99782-1.0016z" opacity=".15"/>',
    "documents": '<path d="m24.666 23.169a3.6587 3.6587 0 0 0-3.6662 3.6662v18.331c0 2.0296 1.6366 3.6662 3.6662 3.6662h14.665c2.0334 0 3.67-1.6328 3.67-3.6662v-12.832l-9.1655-9.1693zm0 1.8293h7.3324v5.5031c0 2.0296 1.6366 3.6662 3.6662 3.6662h5.5031v10.999a1.8293 1.8293 0 0 1-1.8331 1.8331h-14.665a1.8293 1.8293 0 0 1-1.8369-1.8331v-18.331c0-1.0205 0.81639-1.8331 1.8331-1.8331zm9.1693 0.7597 6.5727 6.5765h-4.7396a1.8293 1.8293 0 0 1-1.8331-1.8331z" opacity=".15"/>',
    "pictures": '<path d="m21.846 24.998c-1.8747 0-3.3827 1.5118-3.3827 3.3865v15.232c0 1.8747 1.5081 3.3827 3.3827 3.3827h20.308c1.8747 0 3.3865-1.5118 3.3865-3.3827v-15.232c0-1.8747-1.5118-3.3865-3.3865-3.3865zm0 1.6933h20.308c0.93734 0 1.6933 0.75592 1.6933 1.6933v15.232l-8.4625-8.4663-5.8886 6.7693-4.2634-3.3827-5.0798 5.076v-15.228c0-0.93734 0.75592-1.6933 1.6933-1.6933zm4.2332 3.3865a2.5399 2.5399 0 1 0 0 5.076 2.5399 2.5399 0 0 0 0-5.076z" opacity=".15"/>',
    "music": '<path d="m40.54 23.422h-0.10205l-13.059 2.2337c-0.27969 0.04913-0.51025 0.22678-0.51025 0.51025v15.081c-0.20788 1.2095-2.2678 0.72568-3.6965 0.83151-1.7159 0.22678-2.5323 2.1997-2.1166 3.6511 0.3326 1.0772 1.3644 1.8898 2.8612 2.0372 1.5685 0.1663 4.2332-0.25701 4.5355-3.6511l0.01134 0.01134v-13.266l10.866-1.8596v9.997c-0.24567 1.1566-2.2753 0.68411-3.6851 0.78994-1.7197 0.22678-2.5361 2.1997-2.1204 3.6511 0.33638 1.0772 1.3682 1.8898 2.8649 2.0372 1.5421 0.16252 4.1349-0.24567 4.5091-3.4772l0.03024-0.02646v-1.1603l0.0189-16.872c0-0.24945-0.17764-0.49135-0.4082-0.51403z" opacity=".15"/>',
    "videos": '<path d="m21.846 24c-1.8747 0-3.3827 1.5118-3.3827 3.3827v15.232c0 1.8747 1.5081 3.3865 3.3827 3.3865h20.308c1.8747 0 3.3865-1.5118 3.3865-3.3865v-15.232c0-1.8747-1.5118-3.3827-3.3865-3.3827zm0 1.6933h1.6933v1.6895h-3.3865c0-0.93734 0.75592-1.6895 1.6933-1.6895zm3.3827 0h13.539v8.4588h-13.539zm15.232 0h1.6933c0.93734 0 1.6933 0.75592 1.6933 1.6895h-3.3865zm-20.308 3.3827h3.3865v1.6933h-3.3865zm20.308 0h3.3865v1.6933h-3.3865zm-20.308 3.3865h3.3865v1.6895h-3.3865zm20.308 0h3.3865v1.6895h-3.3865zm-20.308 3.3827h3.3865v1.6933h-3.3865zm5.076 0h13.539v8.4625h-13.539zm15.232 0h3.3865v1.6933h-3.3865zm-20.308 3.3865h3.3865v1.6895h-3.3865zm20.308 0h3.3865v1.6895h-3.3865zm-20.308 3.3827h3.3865v1.6933h-1.6933a1.6895 1.6895 0 0 1-1.6933-1.6933zm20.308 0h3.3865c0 0.93734-0.75592 1.6933-1.6933 1.6933h-1.6933z" opacity=".15"/>',
    "public": '<path d="m31.923 25.97a2.5361 2.5361 0 0 0-1.1188 4.7585l-3.2429 2.8914-0.24945 0.21166-0.25323-0.21166-3.2467-2.8914a2.5361 2.5361 0 0 0-1.1339-4.7585h-0.14362a2.5361 2.5361 0 0 0-1.1225 4.7585l-3.2429 2.8914-0.15118 2.0712 2.5739-1.9163-0.27213 3.1144-2.6571 9.0786h1.9692l2.9745-7.6348h0.01134l2.9745 7.6348h3.4281l2.9708-7.6348h0.01512l2.9745 7.6348h3.4281l2.9708-7.6348h0.01512l2.9708 7.6348h1.9692l-2.6533-9.0748-0.27213-3.1144 2.5739 1.9125-0.15118-2.0712-3.2429-2.8876a2.5361 2.5361 0 0 0-1.1339-4.7585h-0.14363a2.5361 2.5361 0 0 0-1.1225 4.7585l-3.2429 2.8876-0.24945 0.21544-0.25323-0.21544-3.2429-2.8876a2.5361 2.5361 0 0 0-1.1339-4.7585zm-1.9427 7.8049-0.27213 3.1144-2.4038 8.2131-2.3963-8.2131-0.27213-3.1144 2.5739 1.9163 0.10205 0.06047 0.09827-0.06047zm4.0404 0 2.5739 1.9163 0.09827 0.06047 0.10205-0.06425 2.5739-1.9125-0.27213 3.1144-2.4038 8.2131-2.4-8.2131z" opacity=".15"/>',
    "desktop": '<path d="m21.846 24c-1.8747 0-3.3827 1.5118-3.3827 3.3827v15.232c0 1.8747 1.5081 3.3865 3.3827 3.3865h20.308c1.8747 0 3.3827-1.5118 3.3827-3.3865v-15.232c0-1.8747-1.5081-3.3827-3.3827-3.3827zm0 1.6933h20.308c0.93734 0 1.6933 0.75592 1.6933 1.6895v15.232c0 0.93734-0.75592 1.6933-1.6933 1.6933h-20.308a1.6895 1.6895 0 0 1-1.6933-1.6933v-15.232c0-0.93734 0.75592-1.6895 1.6933-1.6895zm1.6933 13.539a1.6914 1.6914 0 1 0 0 3.3827h16.921a1.6914 1.6914 0 1 0 0-3.3827z" opacity=".15"/>',
    "projects": '<path d="m41.795 37.872 0.71812 0.71812c0.18898 0.18898 0.18898 0.49135 0 0.68033l-0.58584 0.58206c0.15118 0.30237 0.28347 0.62364 0.35906 0.9638h0.75592c0.26457 0 0.49135 0.22678 0.49135 0.49135v1.0205c0 0.26457-0.22678 0.49135-0.49135 0.49135h-0.81262c-0.09449 0.31749-0.24567 0.63875-0.41576 0.92222l0.52914 0.52914c0.18898 0.18898 0.18898 0.49135 0 0.68033l-0.71812 0.71812c-0.18898 0.18898-0.49135 0.18898-0.68033 0l-0.58206-0.58962c-0.30237 0.15118-0.62364 0.28347-0.9638 0.35906v0.75592c0 0.26457-0.22678 0.49135-0.49135 0.49135h-1.0205c-0.26457 0-0.49135-0.22678-0.49135-0.49135v-0.83151a4.082 4.082 0 0 1-0.92222-0.41576l-0.52914 0.52914c-0.18898 0.18898-0.49135 0.18898-0.68033 0l-0.71812-0.71812a0.48001 0.48001 0 0 1 0-0.68033l0.58584-0.58206a4.2067 4.2067 0 0 1-0.35906-0.9638h-0.75592c-0.26457 0-0.49135-0.22678-0.49135-0.49135v-1.0205c0-0.26457 0.22678-0.49135 0.49135-0.49135h0.81261a4.082 4.082 0 0 1 0.41576-0.92222l-0.51025-0.51025a0.48001 0.48001 0 0 1 0-0.68033l0.71812-0.71812c0.18898-0.18898 0.49135-0.18898 0.68033 0l0.58584 0.58962c0.30237-0.15118 0.62364-0.28347 0.96002-0.35906v-0.75592c0-0.26457 0.22678-0.49135 0.49135-0.49135h1.0205c0.26457 0 0.49135 0.22678 0.49135 0.49135v0.81261c0.32127 0.09449 0.64253 0.24567 0.926 0.41576l0.52914-0.52914c0.15118-0.18898 0.46867-0.18898 0.65765 0zm-12.08 1.1112c-0.26457 0-0.47245-0.26457-0.47245-0.56694 0-0.31749 0.20788-0.56694 0.47245-0.56694h2.3434c0.26457 0 0.46867 0.26457 0.46867 0.56694 0 0.32127-0.20788 0.56694-0.47245 0.56694zm0.69923 5.6807a0.56694 0.56694 0 0 1 0 1.1339h-7.1737a1.3455 1.3455 0 0 1-1.338-1.338v-19.654c0-0.37796 0.15118-0.69545 0.39308-0.94112 0.2419-0.24567 0.56694-0.39686 0.9449-0.39686h16.366a1.3455 1.3455 0 0 1 1.3418 1.3418v9.1164a0.56694 0.56694 0 0 1-0.56694 0.56694 0.56694 0.56694 0 0 1-0.56694-0.56694v-9.1164a0.17008 0.17008 0 0 0-0.05669-0.13229 0.17008 0.17008 0 0 0-0.13229-0.05669h-16.385a0.17008 0.17008 0 0 0-0.13229 0.05669c-0.0378 0.0189-0.05669 0.07559-0.05669 0.13229v19.688c0 0.05669 0.0189 0.09449 0.05669 0.13229 0.0378 0.0378 0.07559 0.05669 0.13229 0.05669h7.1737zm-4.9664-7.2077h2.0221c0.11339 0 0.18898 0.07559 0.18898 0.18898v1.7386c0 0.11339-0.07559 0.18898-0.18898 0.18898h-2.0221c-0.11339 0-0.18898-0.07559-0.18898-0.18898v-1.7386c0-0.11339 0.07559-0.18898 0.18898-0.18898zm0-9.9857h2.0221c0.11339 0 0.18898 0.07559 0.18898 0.18898v1.7386c0 0.11339-0.07559 0.18898-0.18898 0.18898h-2.0221c-0.11339 0-0.18898-0.07559-0.18898-0.18898v-1.7386c0-0.11339 0.07559-0.18898 0.18898-0.18898zm4.2672 1.527c-0.26457 0-0.47245-0.26457-0.47245-0.56694 0-0.31749 0.20788-0.56694 0.47245-0.56694h6.55c0.26457 0 0.47245 0.26457 0.47245 0.56694 0 0.32505-0.20788 0.56694-0.47245 0.56694zm-3.6813 5.3066c-0.13229 0.09449-0.30237 0.07559-0.43466-0.05669l-0.0378-0.0378-0.60474-0.62364c-0.12851-0.13229-0.09071-0.34016 0.06047-0.49135 0.1663-0.13229 0.39308-0.15118 0.52914-0.0189l0.31749 0.34016 1.0583-0.85041c0.13229-0.11339 0.35906-0.05669 0.47245 0.11339 0.13229 0.17008 0.11339 0.41576-0.0378 0.52914zm3.3638-0.49135c-0.26457 0-0.47623-0.26457-0.47623-0.56694 0-0.32127 0.20788-0.56694 0.47245-0.56694h6.55c0.26457 0 0.47245 0.26457 0.47245 0.56694 0 0.32127-0.20788 0.56694-0.47245 0.56694zm9.1315 5.8697a2.0032 2.0032 0 1 1 0 4.0064 2.0032 2.0032 0 0 1 0-4.0064z" fill-rule="evenodd" opacity=".15"/>'
  };

  var WORDS = {
    es: {
      recents: "Recientes", shared: "Compartidos", favorites: "Favoritos", apps: "Aplicaciones", desktop: "Escritorio",
      documents: "Documentos", downloads: "Descargas", pictures: "Imágenes", projects: "Proyectos", places: "Ubicaciones",
      computer: "Este Equipo", network: "Red", trash: "Basurero", tags: "Etiquetas", red: "Rojo", orange: "Naranja",
      yellow: "Amarillo", green: "Verde", blue: "Azul", purple: "Morado", gray: "Gris", music: "Música", videos: "Vídeos",
      public: "Público", home: "Inicio", trips: "Viajes", trip: "Viaje", invoices: "Facturas", contracts: "Contratos",
      recipes: "Recetas", sunset: "Atardecer", forest: "Bosque", coast: "Costa", lake: "Lago", mountain: "Montaña",
      poster: "Cartel", january: "Enero", february: "Febrero", notes: "Notas", none: "Ningún elemento", one: "1 elemento",
      many: "{n} elementos", picked: "{s} de {n} seleccionado", free: "214 GB disponible(s)", name: "Nombre",
      date: "Fecha de modificación", size: "Tamaño", kind: "Clase", folder: "Carpeta", image: "Imagen PNG", sheet: "Hoja de cálculo",
      text: "Documento de texto", today: "Hoy a las {t}", yesterday: "Ayer a las {t}", info: "Información", more: "Mostrar más",
      created: "Creación", modified: "Modificación", opened: "Última apertura", dims: "Dimensiones", addTags: "Agregar etiquetas…",
      rotate: "Girar a la izquierda", markup: "Marcado", others: "Más…", assign: "Asignar etiquetas a “{n}”",
      openWith: "Abrir con GIMP", copy: "Copiar", copied: "Texto copiado", play: "Reanudar la animación", pause: "Pausar la animación",
      p1: "Mercado", p2: "de otoño", p3: "Sábado 14, de 10:00 a 18:00", p4: "Plaza del Olmo"
    },
    en: {
      recents: "Recents", shared: "Shared", favorites: "Favorites", apps: "Applications", desktop: "Desktop",
      documents: "Documents", downloads: "Downloads", pictures: "Pictures", projects: "Projects", places: "Locations",
      computer: "This Computer", network: "Network", trash: "Trash", tags: "Tags", red: "Red", orange: "Orange",
      yellow: "Yellow", green: "Green", blue: "Blue", purple: "Purple", gray: "Gray", music: "Music", videos: "Videos",
      public: "Public", home: "Home", trips: "Trips", trip: "Trip", invoices: "Invoices", contracts: "Contracts",
      recipes: "Recipes", sunset: "Sunset", forest: "Forest", coast: "Coast", lake: "Lake", mountain: "Mountain",
      poster: "Poster", january: "January", february: "February", notes: "Notes", none: "No items", one: "1 item",
      many: "{n} items", picked: "{s} of {n} selected", free: "214 GB available", name: "Name",
      date: "Date Modified", size: "Size", kind: "Kind", folder: "Folder", image: "PNG image", sheet: "Spreadsheet",
      text: "Text document", today: "Today at {t}", yesterday: "Yesterday at {t}", info: "Information", more: "Show More",
      created: "Created", modified: "Modified", opened: "Last opened", dims: "Dimensions", addTags: "Add tags…",
      rotate: "Rotate Left", markup: "Markup", others: "More…", assign: "Add tags to “{n}”",
      openWith: "Open with GIMP", copy: "Copy", copied: "Text copied", play: "Resume the animation", pause: "Pause the animation",
      p1: "Autumn", p2: "market", p3: "Saturday 14, 10:00 to 18:00", p4: "Elm Square"
    }
  };
  var W = WORDS.es;
  function fill(text, values) {
    return text.replace(/\{(\w)\}/g, function (_, key) { return values[key]; });
  }
  function count(n) { return n === 0 ? W.none : n === 1 ? W.one : fill(W.many, { n: n }); }

  var TAGS = [["red", "#ff3b30"], ["orange", "#ff9500"], ["yellow", "#ffcc00"], ["green", "#34c759"], ["blue", "#007aff"],
    ["purple", "#af52de"], ["gray", "#8e8e93"]];
  var PHOTOS = {
    sunset: ["atardecer", "50.1 KB"], forest: ["bosque", "116 KB"], coast: ["costa", "2.7 MB"], lake: ["lago", "38.4 KB"],
    mountain: ["montana", "49.7 KB"]
  };

  /* ---------- Piezas ---------- */
  function make(html) {
    var t = document.createElement("template");
    t.innerHTML = html.trim();
    return t.content.firstElementChild;
  }
  function icon(name, cls) {
    return '<svg class="bf-i ' + (cls || "") + '" viewBox="0 0 256 256"><use href="#bf-i-' + name + '"/></svg>';
  }
  function folder(glyph) {
    return '<svg class="bf-folder" viewBox="0 0 64 64"><use href="#bf-folder"/>' +
      (GLYPHS[glyph] ? '<use href="#bf-g-' + glyph + '"/>' : "") + "</svg>";
  }
  function photo(id, mini) {
    if (id === "poster") { return poster(); }
    return '<img src="' + ASSETS + PHOTOS[id][0] + (mini ? "-mini" : "") + '.webp" alt="" draggable="false">';
  }
  function poster() {
    return '<svg class="bf-poster" viewBox="0 0 1600 1000"><path fill="#f3e6d3" d="M0 0h1600v1000H0z"/>' +
      '<circle cx="1210" cy="430" r="230" fill="#e8825a"/>' +
      '<path fill="#3f6b5c" d="M900 1000C980 760 1120 640 1290 600c130-30 230 0 310 60v340z"/>' +
      '<path fill="#294c42" d="M700 1000c160-150 380-210 590-200 140 6 240 50 310 100v100z"/>' +
      '<g fill="#2b2320"><text x="120" y="330" font-size="128" font-weight="800" letter-spacing="-4">' + W.p1 + "</text>" +
      '<text x="120" y="460" font-size="128" font-weight="800" letter-spacing="-4">' + W.p2 + "</text>" +
      '<text x="124" y="590" font-size="46" font-weight="500">' + W.p3 + "</text>" +
      '<text x="124" y="660" font-size="46" font-weight="500">' + W.p4 + "</text></g></svg>";
  }
  function isPhoto(id) { return id === "poster" || !!PHOTOS[id]; }
  function doc(kind) { return '<img src="' + ASSETS + kind + '.svg" alt="" draggable="false">'; }
  // Elemento de carpeta: id, nombre, glifo de carpeta o tipo de archivo, y cuántos elementos tiene
  function dir(id, n, name) { return { id: id, name: name || W[id] || id, dir: true, n: n }; }
  function pic(id) { return { id: id, name: W[id], pic: true }; }
  function file(id, kind, name) { return { id: id, name: name || W[id] || id, kind: kind }; }
  function art(item) {
    return item.dir ? folder(item.id) : item.pic ? photo(item.id, true) : doc(item.kind);
  }

  function cell(item) {
    return make('<div class="bf-cell" data-id="' + item.id + '"><span class="bf-art' + (item.dir ? "" : " is-file") + '">' + art(item) +
      '</span><b>' + item.name + "</b><i>" + (item.dir ? count(item.n) : "1,600 × 1,000") + "</i></div>");
  }
  function grid(items) {
    var el = make('<div class="bf-grid"></div>');
    items.forEach(function (item) { el.appendChild(cell(item)); });
    return el;
  }
  function pick(scope, id) {
    scope.querySelectorAll(".is-on").forEach(function (n) { n.classList.remove("is-on"); });
    var target = id && scope.querySelector('[data-id="' + id + '"]');
    if (target) { target.classList.add("is-on"); }
    return target;
  }
  function homeItems() {
    return [dir("downloads", 2), dir("documents", 4), dir("desktop", 0), dir("pictures", 5), dir("music", 0), dir("projects", 2),
      dir("public", 0), dir("videos", 0)];
  }

  /* ---------- Ventana ---------- */
  function row(id, ico, label) {
    return '<div class="bf-side-row" data-side="' + id + '">' + icon(ico) + "<span>" + label + "</span></div>";
  }
  function buildWindow() {
    var defs = Object.keys(ICONS).map(function (k) { return '<g id="bf-i-' + k + '">' + ICONS[k] + "</g>"; }).join("") +
      Object.keys(GLYPHS).map(function (k) { return '<g id="bf-g-' + k + '">' + GLYPHS[k] + "</g>"; }).join("");
    return make('<div class="bf-win"><svg class="bf-defs" width="0" height="0"><defs>' + defs +
      '<linearGradient id="bf-shine" x1="0" x2="0" y1="0" y2="1"><stop stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff"/></linearGradient>' +
      '<g id="bf-folder"><ellipse cx="32" cy="55.4" rx="27" ry="1.6" opacity=".12"/>' +
      '<path fill="currentColor" d="M8.35 9h10.19c2.83 0 2.96.11 5.83 2.38 2.63 1.99 3.58 1.63 7.04 1.63h24.24a4.33 4.33 0 0 1 4.35 4.35v26.29A4.33 4.33 0 0 1 55.65 48H8.35A4.33 4.33 0 0 1 4 43.65v-30.3A4.33 4.33 0 0 1 8.35 9z"/>' +
      '<path opacity=".2" d="M8.35 9h10.19c2.83 0 2.96.11 5.83 2.38 2.63 1.99 3.58 1.63 7.04 1.63h24.24a4.33 4.33 0 0 1 4.35 4.35v26.29A4.33 4.33 0 0 1 55.65 48H8.35A4.33 4.33 0 0 1 4 43.65v-30.3A4.33 4.33 0 0 1 8.35 9z"/>' +
      '<rect x="4" y="17" width="56" height="38" rx="4.35" fill="currentColor"/><rect x="4" y="17" width="56" height="38" rx="4.35" fill="url(#bf-shine)" opacity=".2"/>' +
      '<path opacity=".15" d="M4 49.74v1A4.3 4.3 0 0 0 8.35 55h47.3A4.3 4.3 0 0 0 60 50.74v-1A4.3 4.3 0 0 1 55.65 54H8.35A4.3 4.3 0 0 1 4 49.74z"/></g></defs></svg>' +
      '<aside class="bf-side"><div class="bf-side-list">' +
      row("recents", "document-open-recent", W.recents) + row("shared", "folder-publicshare", W.shared) + "<h6>" + W.favorites + "</h6>" +
      row("apps", "system-software-install", W.apps) + row("desktop", "user-desktop", W.desktop) + row("documents", "folder-documents", W.documents) +
      row("downloads", "folder-download", W.downloads) + row("pictures", "folder-pictures", W.pictures) + row("projects", "folder-projects", W.projects) +
      "<h6>" + W.places + '</h6><div class="bf-side-gray">' + row("home", "user-home", "malus") + row("computer", "drive-harddisk", W.computer) +
      row("link", "network-wireless", "Malus Link") + row("network", "network-workgroup", W.network) + row("trash", "user-trash", W.trash) +
      "</div><h6>" + W.tags + "</h6>" + TAGS.slice(0, 2).map(function (t) {
        return '<div class="bf-side-row bf-side-tag"><s style="background:' + t[1] + '"></s><span>' + W[t[0]] + "</span></div>";
      }).join("") + "</div></aside>" +
      '<span class="bf-lights"><s></s><s></s><s></s></span>' +
      '<div class="bf-main"><header class="bf-bar"><span class="bf-pill bf-nav">' + icon("go-previous") + "<u></u>" + icon("go-next") + "</span>" +
      '<strong class="bf-title"></strong><span class="bf-pill bf-seg"><em></em><u></u><u></u><u></u>' + icon("view-grid") + icon("view-list") + icon("view-column") + icon("view-gallery") + "</span>" +
      '<span class="bf-pill bf-term-btn">' + icon("utilities-terminal") + "</span>" +
      '<span class="bf-pill bf-sort">' + icon("view-sort-ascending") + icon("pan-down", "is-tiny") + "</span>" +
      '<span class="bf-pill bf-acts">' + icon("document-send") + icon("tag") + icon("view-more") + "</span>" +
      '<span class="bf-pill bf-find">' + icon("system-search") + "</span></header>" +
      '<div class="bf-view"></div><footer class="bf-path"></footer><footer class="bf-status"><span></span><i class="bf-zoom"></i></footer></div>' +
      '<div class="bf-over"></div></div>');
  }

  var win, view, over, layer, scale = 1, size = "";
  function q(sel) { return win.querySelector(sel); }
  // Rectángulo de un elemento en puntos de la ventana, relativo a otro
  function rect(el, base) {
    var a = el.getBoundingClientRect(), b = (base || win).getBoundingClientRect();
    return { x: (a.left - b.left) / scale, y: (a.top - b.top) / scale, w: a.width / scale, h: a.height / scale };
  }
  function chrome(o) {
    if (o.title !== undefined) { q(".bf-title").textContent = o.title; }
    if (o.side !== undefined) {
      win.querySelectorAll("[data-side]").forEach(function (n) { n.classList.toggle("is-on", n.dataset.side === o.side); });
    }
    if (o.mode !== undefined) { q(".bf-seg").dataset.on = o.mode; }
    if (o.back !== undefined) { q(".bf-nav").classList.toggle("can-back", o.back); }
    if (o.acts !== undefined) { q(".bf-acts").classList.toggle("is-ready", o.acts); }
    if (o.path) {
      q(".bf-path").innerHTML = icon("drive-harddisk") + "<b>Malus SSD</b>" + ["home", W.home].concat(o.path).map(function (p, i, all) {
        return icon("pan-end", "is-tiny") + (i === all.length - 1 ? icon("folder") : "") + "<b>" + p + "</b>";
      }).join("");
    }
    if (o.n !== undefined) {
      q(".bf-status span").textContent = (o.sel ? fill(W.picked, { s: o.sel, n: o.n }) : count(o.n)) + ", " + W.free;
    }
  }
  function mount(el, o) {
    var old = layer;
    chrome(o);
    layer = make('<div class="bf-layer"></div>');
    layer.appendChild(el);
    view.appendChild(layer);
    if (old) {
      old.classList.add("is-out");
      setTimeout(function () { old.remove(); }, 260);
    }
  }

  /* ---------- Reloj: se detiene fuera de la vista o en pausa ---------- */
  var frozen = false;
  function Run(still) { this.still = still; this.dead = false; this.jobs = []; }
  Run.prototype.wait = function (ms) {
    var run = this;
    if (run.dead) { return new Promise(function () {}); }
    if (run.still) { return Promise.resolve(); }
    return new Promise(function (done) {
      var job = { left: ms, done: function () { run.jobs.splice(run.jobs.indexOf(job), 1); if (!run.dead) { done(); } } };
      run.jobs.push(job);
      if (!frozen) { run.arm(job); }
    });
  };
  // Pose principal de la escena: ahí se queda con movimiento reducido
  Run.prototype.pose = function (ms) { return this.still ? new Promise(function () {}) : this.wait(ms); };
  Run.prototype.arm = function (job) { job.from = performance.now(); job.id = setTimeout(job.done, job.left); };
  Run.prototype.freeze = function (on) {
    var run = this;
    run.jobs.forEach(function (job) {
      if (on) { clearTimeout(job.id); job.left = Math.max(0, job.left - (performance.now() - job.from)); } else { run.arm(job); }
    });
  };
  Run.prototype.stop = function () { this.dead = true; this.jobs.forEach(function (job) { clearTimeout(job.id); }); this.jobs = []; };
  Run.prototype.type = async function (el, text) {
    if (this.still) { el.textContent += text; return; }
    for (var i = 0; i < text.length; i++) { el.textContent += text[i]; await this.wait(34 + (i * 37) % 46); }
  };
  function animate(run, el, frames, ms) {
    if (!run.still) { el.animate(frames, { duration: ms, easing: EASE, fill: "backwards" }); }
  }
  // Mueve con suavidad los elementos que cambian de sitio al ejecutar `change`
  function flip(run, scope, change) {
    var items = Array.prototype.slice.call(scope.children), before = items.map(function (n) { return rect(n); });
    change();
    items.forEach(function (n, i) {
      if (!n.isConnected) { return; }
      var now = rect(n), dx = before[i].x - now.x, dy = before[i].y - now.y;
      if (dx || dy) { animate(run, n, [{ transform: "translate(" + dx + "px," + dy + "px)" }, { transform: "none" }], 380); }
    });
  }

  /* ---------- Escenas ---------- */
  async function split(run) {
    var left = [pic("sunset"), pic("lake"), pic("mountain"), pic("forest")], right = [pic("coast")];
    var el = make('<div class="bf-panes"><section class="is-active"><h5>' + icon("folder") + W.pictures + "</h5></section><section><h5>" +
      icon("window-close", "is-tiny") + icon("folder") + W.trips + "</h5></section></div>");
    var a = el.children[0], b = el.children[1], ga = a.appendChild(grid(left)), gb = b.appendChild(grid(right));
    function focus(second) {
      a.classList.toggle("is-active", !second);
      b.classList.toggle("is-active", second);
      chrome(second ? { title: W.trips, side: "", path: [W.pictures, W.trips], n: gb.children.length, sel: 0, acts: false } :
        { title: W.pictures, side: "pictures", path: [W.pictures], n: ga.children.length, sel: 0, acts: false });
    }
    mount(el, { mode: 0, back: true });
    focus(false);
    async function move(id) {
      var from = pick(ga, id);
      chrome({ n: ga.children.length, sel: 1, acts: true });
      await run.wait(620);
      var to = cell(pic(id));
      to.style.visibility = "hidden";
      gb.appendChild(to);
      if (!run.still) {
        var r = rect(from.firstElementChild, el), t = rect(to.firstElementChild, el);
        var ghost = make('<span class="bf-art is-file bf-ghost" style="left:' + r.x + "px;top:" + r.y + 'px">' + photo(id, true) + "</span>");
        el.appendChild(ghost);
        from.classList.add("is-dragged");
        b.classList.add("is-drop");
        ghost.animate([{ transform: "none", opacity: .9 }, { transform: "translate(" + (t.x - r.x) * .45 + "px," + ((t.y - r.y) * .45 - 26) + "px) scale(1.06)", opacity: .95, offset: .45 },
          { transform: "translate(" + (t.x - r.x) + "px," + (t.y - r.y) + "px)", opacity: 1 }], { duration: 920, easing: "cubic-bezier(.45,.05,.25,1)", fill: "forwards" });
        await run.wait(930);
        ghost.remove();
      }
      b.classList.remove("is-drop");
      to.style.visibility = "";
      flip(run, ga, function () { from.remove(); });
      chrome({ n: ga.children.length, sel: 0, acts: false });
    }
    await run.wait(1100);
    await move("lake");
    await run.wait(700);
    await move("mountain");
    await run.wait(500);
    focus(true);
    await run.pose(2600);
  }

  async function list(run) {
    var home = homeItems(), tree = {
      documents: [dir("contracts", 0), dir("invoices", 2), file("notes", "text-x-generic"), file("budget", "text-csv", W === WORDS.es ? "Presupuesto" : "Budget")],
      invoices: [file("january", "text-csv"), file("february", "text-csv")], pictures: ["sunset", "forest", "coast", "lake", "mountain"].map(pic)
    };
    var el = make('<div class="bf-list"><header><span>' + W.name + "</span><span>" + W.date + "</span><span>" + W.size + "</span><span>" + W.kind +
      '</span></header><div class="bf-rows">' + new Array(12).join('<s class="bf-band"></s>') + "</div></div>");
    var rows = el.lastElementChild, known = {}, open = {}, sel = "";
    function time(item, i) {
      return item.pic || item.dir ? fill(W.today, { t: "1" + (i % 8) + ":" + (10 + i * 7 % 50) }) : fill(W.yesterday, { t: "1" + (i % 9) + ":" + (12 + i * 11 % 48) });
    }
    function draw() {
      var order = [], seen = {};
      (function walk(items, depth, from) {
        items.forEach(function (item, i) {
          order.push([item, depth, from, i]);
          if (open[item.id]) { walk(tree[item.id], depth + 1, order.length - 1); }
        });
      })(home, 0, 0);
      order.forEach(function (entry, i) {
        var item = entry[0], node = known[item.id];
        seen[item.id] = true;
        if (!node) {
          node = known[item.id] = make('<div class="bf-row"><span style="padding-left:' + entry[1] * 18 + 'px">' + icon("pan-end", item.dir ? "bf-arrow" : "bf-arrow is-none") +
            '<span class="bf-mini">' + art(item) + "</span>" + item.name + "</span><span>" + time(item, entry[3] + entry[1] * 3) + "</span><span>" +
            (item.dir ? "--" : item.pic ? PHOTOS[item.id][1] : (3 + entry[3]) + ".2 KB") + "</span><span>" +
            (item.dir ? W.folder : item.pic ? W.image : item.kind === "text-csv" ? W.sheet : W.text) + "</span></div>");
          rows.appendChild(node);
          node.style.transform = "translateY(" + entry[2] * 26 + "px)";
          if (entry[1]) { node.classList.add("is-new"); void node.offsetWidth; node.classList.remove("is-new"); }
        }
        node.style.transform = "translateY(" + i * 26 + "px)";
        node.classList.toggle("is-on", item.id === sel);
        node.classList.toggle("is-open", !!open[item.id]);
      });
      Object.keys(known).forEach(function (id) {
        if (!seen[id]) {
          var gone = known[id];
          delete known[id];
          gone.classList.add("is-new");
          setTimeout(function () { gone.remove(); }, 260);
        }
      });
      chrome({ n: order.length, sel: sel ? 1 : 0, acts: !!sel });
    }
    function select(id) { sel = id; draw(); }
    function toggle(id) { open[id] = !open[id]; draw(); }
    mount(el, { title: "malus", side: "home", mode: 1, back: false, path: [], n: 8 });
    draw();
    await run.wait(1000);
    select("documents");
    await run.wait(450);
    toggle("documents");
    await run.wait(1000);
    select("invoices");
    await run.wait(400);
    toggle("invoices");
    await run.wait(900);
    select("january");
    await run.pose(1700);
    select("documents");
    await run.wait(400);
    toggle("documents");
    open.invoices = false;
    await run.wait(700);
    select("pictures");
    await run.wait(400);
    toggle("pictures");
    await run.wait(900);
    select("lake");
    await run.wait(2100);
  }

  function facts(id) {
    return [[W.created, fill(W.yesterday, { t: "18:32" })], [W.modified, fill(W.yesterday, { t: "18:40" })], [W.opened, fill(W.today, { t: "10:15" })],
      [W.dims, "1600 × 1000"]].map(function (f) { return "<p><span>" + f[0] + "</span><b>" + f[1] + "</b></p>"; }).join("");
  }

  async function columns(run) {
    var tree = {
      home: homeItems(), pictures: [dir("trips", 2), pic("sunset"), pic("forest"), pic("coast")],
      trips: [pic("lake"), pic("mountain")], projects: [dir("malus-web", 5), dir("recipes", 0)],
      "malus-web": [dir("assets", 0), dir("css", 0), dir("js", 0), file("index", "text-html"), file("README", "text-markdown")]
    };
    var el = make('<div class="bf-cols"><div class="bf-track"></div></div>'), track = el.firstElementChild, crumbs = [];
    function shift() {
      var total = Array.prototype.reduce.call(track.children, function (sum, n) { return sum + n.offsetWidth; }, 0);
      track.style.transform = "translateX(" + -Math.max(0, total - el.clientWidth) + "px)";
    }
    function add(node) {
      track.appendChild(node);
      animate(run, node, [{ opacity: 0, transform: "translateX(-24px)" }, { opacity: 1, transform: "none" }], 320);
      shift();
    }
    function column(id) {
      var node = make('<div class="bf-col"></div>');
      tree[id].forEach(function (item) {
        node.appendChild(make('<div class="bf-crow" data-id="' + item.id + '"><span class="bf-mini">' + art(item) + "</span><span>" + item.name + "</span>" +
          (item.dir ? icon("pan-end", "is-tiny") : "") + "</div>"));
      });
      add(node);
    }
    function choose(level, id) {
      while (track.children.length > level + 1) { track.lastElementChild.remove(); }
      crumbs = crumbs.slice(0, level);
      pick(track.children[level], id);
      if (tree[id]) {
        crumbs.push(W[id] || id);
        column(id);
        chrome({ title: crumbs[crumbs.length - 1], path: crumbs, n: tree[id].length, sel: 0, acts: false, back: true, side: level === 0 ? id : "" });
      } else {
        add(make('<div class="bf-peek"><div class="bf-peek-pic">' + photo(id) + "</div><h4>" + W[id] + ".png</h4><small>" + W.image + " - " + PHOTOS[id][1] +
          "</small><h5>" + W.info + "<a>" + W.more + "</a></h5>" + facts(id) + "</div>"));
        chrome({ n: track.children[level].children.length, sel: 1, acts: true });
      }
    }
    mount(el, { title: "malus", side: "home", mode: 2, back: false, path: [], n: 8 });
    column("home");
    await run.wait(900);
    choose(0, "projects");
    await run.wait(900);
    choose(1, "malus-web");
    await run.wait(1300);
    choose(0, "pictures");
    await run.wait(900);
    choose(1, "trips");
    await run.wait(900);
    choose(2, "lake");
    await run.pose(1900);
    choose(2, "mountain");
    await run.wait(2300);
  }

  async function gallery(run) {
    var ids = ["sunset", "forest", "coast", "lake", "mountain"];
    var el = make('<div class="bf-gal"><div class="bf-flow">' + ids.map(function (id) {
      return '<figure class="bf-card">' + photo(id) + "<span>" + photo(id) + "</span></figure>";
    }).join("") + '</div><div class="bf-strip"><em></em>' + ids.map(function (id) { return "<span>" + photo(id, true) + "</span>"; }).join("") +
      '</div><aside class="bf-info"><div class="bf-info-head"><span></span><h4></h4><small></small></div><h5>' + W.info + "<a>" + W.more + "</a></h5>" + facts() +
      "<h5>" + W.tags + '</h5><div class="bf-tagbox">' + W.addTags + '</div><footer><span>' + icon("object-rotate-left") + W.rotate + "</span><span>" +
      icon("document-edit") + W.markup + "</span><span>" + icon("view-more") + W.others + "</span></footer></aside></div>");
    var cards = el.querySelectorAll(".bf-card");
    function show(at) {
      cards.forEach(function (card, i) {
        var d = i - at, s = Math.sign(d);
        card.style.zIndex = 9 - Math.abs(d);
        card.style.transform = d ? "translateX(" + (s * 186 + d * 26) + "px) translateZ(-120px) rotateY(" + -s * 38 + "deg)" : "none";
        card.style.opacity = Math.abs(d) > 1 ? 0 : 1;
      });
      el.querySelector(".bf-strip em").style.transform = "translateX(" + at * 72 + "px)";
      el.querySelector(".bf-info-head span").innerHTML = photo(ids[at], true);
      el.querySelector(".bf-info-head h4").textContent = W[ids[at]] + ".png";
      el.querySelector(".bf-info-head small").textContent = W.image + " - " + PHOTOS[ids[at]][1];
    }
    mount(el, { title: W.pictures, side: "pictures", mode: 3, back: true, path: [W.pictures], n: 5, sel: 1, acts: true });
    show(run.still ? 3 : 0);
    await run.pose(1300);
    for (var i = 1; i < 5; i++) { show(i); await run.wait(1500); }
    for (i = 3; i > 0; i--) { show(i); await run.wait(480); }
  }

  async function tags(run) {
    var el = grid(homeItems()), pop;
    mount(el, { title: "malus", side: "home", mode: 0, back: false, path: [], n: 8, sel: 0, acts: false });
    async function tag(id, color) {
      var hex = TAGS.filter(function (t) { return t[0] === color; })[0][1], target = pick(el, id), button = q(".bf-acts svg:nth-child(2)");
      chrome({ n: 8, sel: 1, acts: true });
      await run.wait(520);
      var r = rect(button), x = r.x + r.w / 2, left = Math.min(x, win.offsetWidth - 121);
      button.classList.add("is-pressed");
      pop = make('<div class="bf-pop" style="--arrow:' + (x - left) + "px;left:" + left + "px;top:" + (r.y + r.h + 12) + 'px"><small>' + fill(W.assign, { n: W[id] }) + "</small><u></u>" +
        TAGS.map(function (t) { return '<p data-id="' + t[0] + '"><s style="background:' + t[1] + '"></s>' + W[t[0]] + icon("object-select", "is-tiny") + "</p>"; }).join("") + "</div>");
      over.appendChild(pop);
      await run.wait(560);
      pick(pop, color);
      await run.wait(420);
      pop.querySelector(".is-on").classList.add("is-set");
      target.style.color = hex;
      target.classList.add("is-tinted");
      target.appendChild(make('<s class="bf-dot" style="background:' + hex + '"></s>'));
      await run.wait(620);
      pop.classList.add("is-out");
      button.classList.remove("is-pressed");
      await run.wait(240);
      pop.remove();
    }
    await run.wait(800);
    await tag("downloads", "red");
    await run.wait(250);
    await tag("projects", "yellow");
    await run.wait(250);
    await tag("public", "green");
    pick(el, "");
    chrome({ n: 8, sel: 0, acts: false });
    await run.pose(2600);
  }

  // Transformación que lleva la ventana de Quick Look al sitio y tamaño de la miniatura
  function onto(ql, thumb) {
    var a = rect(thumb), b = rect(ql);
    return "translate(" + (a.x + a.w / 2 - b.x - b.w / 2) + "px," + (a.y + a.h / 2 - b.y - b.h / 2) + "px) scale(" + a.w / b.w + ")";
  }
  async function unquick(run, ql, thumb) {
    ql.animate([{ transform: "none", opacity: 1 }, { opacity: 1, offset: .6 }, { transform: onto(ql, thumb), opacity: 0 }],
      { duration: 320, easing: "cubic-bezier(.4,0,.7,.2)", fill: "forwards" });
    await run.wait(330);
    ql.remove();
  }
  function quick(run, id, from) {
    var el = make('<div class="bf-ql"><header><s>' + icon("window-close", "is-tiny") + "</s><s>" + icon("view-fullscreen", "is-tiny") + "</s><b>" + W[id] + ".png</b>" +
      icon("object-rotate-left") + icon("document-send") + "<span>" + W.openWith + '</span></header><div class="bf-ql-pic">' + photo(id) + "</div></div>");
    over.appendChild(el);
    animate(run, el, [{ transform: onto(el, from), opacity: 0 }, { opacity: 1, offset: .35 }, { transform: "none", opacity: 1 }], 420);
    return el;
  }

  async function quicklook(run) {
    var ids = ["sunset", "forest", "coast", "lake", "mountain"], el = grid(ids.map(pic));
    mount(el, { title: W.pictures, side: "pictures", mode: 0, back: true, path: [W.pictures], n: 5, sel: 0, acts: false });
    await run.wait(800);
    var at = pick(el, "sunset");
    chrome({ n: 5, sel: 1, acts: true });
    await run.wait(560);
    var ql = quick(run, "sunset", at.firstElementChild);
    await run.pose(1700);
    for (var i = 1; i < 4; i++) {
      at = pick(el, ids[i]);
      var next = make(photo(ids[i])), box = ql.querySelector(".bf-ql-pic");
      ql.querySelector("b").textContent = W[ids[i]] + ".png";
      box.appendChild(next);
      animate(run, next, [{ opacity: 0 }, { opacity: 1 }], 260);
      await run.wait(280);
      box.firstElementChild.remove();
      await run.wait(1250);
    }
    await unquick(run, ql, at.firstElementChild);
    await run.wait(700);
  }

  async function livetext(run) {
    var el = grid([pic("poster"), pic("lake")]);
    mount(el, { title: W.downloads, side: "downloads", mode: 0, back: true, path: [W.downloads], n: 2, sel: 1, acts: true });
    var at = pick(el, "poster");
    await run.wait(700);
    var ql = quick(run, "poster", at.firstElementChild), art = ql.querySelector(".bf-poster");
    ql.lastElementChild.appendChild(make('<div class="bf-lt"><span class="bf-lt-copy">' + W.copy + '</span><span><svg viewBox="0 0 16 16"><path d="M1.5 4.5v-3h3M11.500 1.500h3v3M14.500 11.500v3h-3M4.500 14.500h-3v-3M4.500 5.500h7M4.500 8h7M4.500 10.500h4"/></svg></span></div>'));
    await run.wait(1100);
    var boxes = Array.prototype.map.call(art.querySelectorAll("text"), function (t) {
      var fs = +t.getAttribute("font-size"), box = t.getBBox(), n = document.createElementNS("http://www.w3.org/2000/svg", "rect");
      [["x", box.x - 6], ["y", +t.getAttribute("y") - fs * .8], ["width", box.width + 12], ["height", fs * 1.02], ["rx", 10], ["class", "bf-sel"]]
        .forEach(function (a) { n.setAttribute(a[0], a[1]); });
      return n;
    });
    for (var i = 0; i < boxes.length; i++) {
      art.appendChild(boxes[i]);
      animate(run, boxes[i], [{ transform: "scaleX(0)" }, { transform: "none" }], 300);
      await run.wait(260);
    }
    ql.querySelector(".bf-lt").classList.add("has-text");
    await run.wait(900);
    var copy = ql.querySelector(".bf-lt-copy");
    copy.classList.add("is-pressed");
    await run.wait(180);
    copy.classList.remove("is-pressed");
    var toast = make('<div class="bf-toast">' + W.copied + "</div>");
    ql.lastElementChild.appendChild(toast);
    await run.pose(1900);
    toast.classList.add("is-out");
    await run.wait(500);
    await unquick(run, ql, at.firstElementChild);
    await run.wait(500);
  }

  async function terminal(run) {
    var el = make('<div class="bf-with-term"><div class="bf-files"></div><section class="bf-term"><header>' + icon("utilities-terminal") +
      "<b></b><span>bash</span>" + icon("edit-clear") + icon("window-new") + icon("window-close") + '</header><pre></pre></section></div>');
    var files = el.firstElementChild, term = el.lastElementChild, out = term.querySelector("pre"), where = term.querySelector("b"), line;
    var web = [dir("malus-web", 5), dir("recipes", 0)], g = files.appendChild(grid(web));
    var folderPath = "~/" + W.projects;
    where.textContent = folderPath;
    function prompt() { line = make("<div><b>$</b> <span></span><i></i></div>"); out.querySelectorAll("i").forEach(function (n) { n.remove(); }); out.appendChild(line); }
    function say(html) { out.appendChild(make("<div>" + html + "</div>")); }
    function appear(item) {
      var n = g.appendChild(cell(item));
      animate(run, n, [{ opacity: 0, transform: "scale(.7)" }, { opacity: 1, transform: "none" }], 320);
      return n;
    }
    mount(el, { title: W.projects, side: "projects", mode: 0, back: true, path: [W.projects], n: 2, sel: 0, acts: false });
    prompt();
    await run.wait(700);
    q(".bf-term-btn").classList.add("is-pressed");
    el.classList.add("is-open");
    await run.wait(260);
    q(".bf-term-btn").classList.remove("is-pressed");
    await run.wait(700);
    await run.type(line.querySelector("span"), "mkdir " + W.trip);
    await run.wait(300);
    prompt();
    appear(dir("trip", 0));
    chrome({ n: 3 });
    await run.wait(900);
    // La terminal sigue a la carpeta abierta
    pick(g, "trip");
    chrome({ n: 3, sel: 1, acts: true });
    await run.wait(560);
    g.remove();
    g = files.appendChild(grid([]));
    where.textContent = folderPath + "/" + W.trip;
    where.classList.add("is-fresh");
    chrome({ title: W.trip, side: "", path: [W.projects, W.trip], n: 0, sel: 0, acts: false });
    await run.wait(1000);
    where.classList.remove("is-fresh");
    await run.type(line.querySelector("span"), "cp ~/" + W.pictures + "/*.png .");
    await run.wait(300);
    prompt();
    Object.keys(PHOTOS).forEach(function (id) { appear(pic(id)); });
    chrome({ n: 5 });
    await run.wait(900);
    await run.type(line.querySelector("span"), "ls");
    await run.wait(220);
    say(Object.keys(PHOTOS).map(function (id) { return W[id] + ".png"; }).join("  "));
    prompt();
    await run.pose(2800);
  }

  var SCENES = [["split", split], ["list", list], ["columns", columns], ["gallery", gallery], ["tags", tags], ["quicklook", quicklook],
    ["livetext", livetext], ["terminal", terminal]];

  /* ---------- Reproducción ---------- */
  var current = 0, run = null, paused = false, visible = false, button = root.querySelector("[data-br-pause]");
  function play() {
    if (run) { run.stop(); }
    var mine = run = new Run(reduce || paused || !visible);
    win.classList.toggle("is-still", mine.still);
    win.dataset.scene = SCENES[current][0];
    (async function () {
      do {
        over.textContent = "";
        win.querySelectorAll(".is-pressed").forEach(function (n) { n.classList.remove("is-pressed"); });
        await SCENES[current][1](mine);
      } while (!mine.dead);
    })();
  }
  function freeze() {
    var now = paused || !visible || document.hidden;
    if (now === frozen) { return; }
    frozen = now;
    if (!now && run.still && !reduce) { play(); return; }
    run.freeze(now);
  }
  function label() {
    if (!button) { return; }
    button.hidden = reduce;
    button.classList.toggle("is-paused", paused);
    button.setAttribute("aria-label", paused ? W.play : W.pause);
  }
  function fit() {
    var width = stage.clientWidth, next = width > 780 ? "l" : width > 520 ? "m" : "s", logical = { l: 1024, m: 800, s: 440 }[next];
    scale = width / logical;
    win.style.transform = "scale(" + scale + ")";
    stage.style.setProperty("--bf-scale", scale);
    if (next !== size) {
      size = win.dataset.size = next;
      return true;
    }
    return false;
  }
  function build() {
    W = WORDS[document.documentElement.lang === "en" ? "en" : "es"];
    if (win) { win.remove(); }
    win = buildWindow();
    layer = null;
    size = "";
    view = win.querySelector(".bf-view");
    over = win.querySelector(".bf-over");
    stage.insertBefore(win, stage.firstChild);
    fit();
    label();
    play();
  }

  frozen = true;
  build();
  root.addEventListener("branches-tab", function (event) {
    current = event.detail;
    play();
  });
  if (button) {
    button.addEventListener("click", function () { paused = !paused; label(); freeze(); });
  }
  if ("ResizeObserver" in window) {
    new ResizeObserver(function () { if (fit()) { play(); } }).observe(stage);
  }
  if ("IntersectionObserver" in window) {
    new IntersectionObserver(function (entries) { visible = entries[entries.length - 1].isIntersecting; freeze(); }, { threshold: .25 }).observe(stage);
  } else {
    visible = true;
    freeze();
  }
  document.addEventListener("visibilitychange", freeze);
  new MutationObserver(function () {
    if (WORDS[document.documentElement.lang] !== W) { build(); }
  }).observe(document.documentElement, { attributes: true, attributeFilter: ["lang"] });
})();
