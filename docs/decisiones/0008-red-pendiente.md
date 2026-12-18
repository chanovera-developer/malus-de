# ADR 0008 — Panel de Red y Firewall: estado final y diferencias con macOS en Linux

**Fecha:** 2026-11-19 (revisado el 2026-12-17, sección de Red concluida)  
**Referencias visuales:** `assets/screenshots/Red00.png` … `Red03.png` y capturas de macOS Tahoe de Wi-Fi, Bluetooth y Firewall  
**Módulos afectados:** `crates/settings/src/network_pane.rs`, `wifi_pane.rs`, `bluetooth_pane.rs`, `crates/polkit-agent`

---

## 1. Implementado sobre Linux

- **Vista principal `Red`:** tarjetas de Wi-Fi y Firewall con estado vivo; **Otros servicios** (ethernet, bridge, vlan, puente Thunderbolt, gsm) con detalles e interruptor (`nmcli connection up/down`); menú `••• ⌄` para crear servicios y ordenarlos (`ipv4.route-metric`).
- **Wi-Fi:** modal de Detalles completo (TCP/IP, DNS, WINS, 802.1X, Proxies, Hardware), «Otra…», Avanzado y autorización de administrador con polkit + SELinux (ver DEVLOG del 2026-12-17).
- **Firewall:**
  - **Estado sin contraseña:** `systemctl` para el servicio y D-Bus de firewalld para zona, servicios, puertos y modo encubierto. Las consultas en ejecución usan la acción `org.fedoraproject.FirewallD1.info`, que polkit permite sin autenticación también con la política de servidor de Fedora (`firewall-cmd`, en cambio, lee la configuración permanente y pide la contraseña). Si D-Bus falla, se vuelve a leer con `pkexec` al pulsar «Opciones…».
  - **Contraseña sólo al aplicar:** OK ejecuta un único `pkexec` con un script estático y argumentos validados (zona, puertos, servicios, ICMP) que termina con `firewall-cmd --reload`, así que lo que está en ejecución coincide con lo guardado.
  - **Interruptor principal:** `systemctl enable/disable --now firewalld` con `pkexec`.
  - **Modal Opciones como en macOS Tahoe:** «Bloquear todas las conexiones entrantes» (zona `block` frente a la zona anterior), lista de servicios y puertos con iconos, nombres cortos de firewalld y selector Permitir/Bloquear, barra `+ | −` (traduce demonios comunes: `cupsd` → `ipp`, `smbd` → `samba`, `sshd` → `ssh`) y «Activar modo encubierto» (`--add-icmp-block=echo-request` + `icmp_echo_ignore_all`).
  - **«Software integrado»:** mantiene abiertos los servicios y puertos que trae de serie la zona activa (su XML en `/usr/lib/firewalld/zones`) y los oculta de la lista; apagado, se controlan uno a uno.
- **Diálogo de autorización:** agente de polkit propio (`malus-de-polkit-agent`) con huella primero si hay una registrada, anclado a la app que pide la autorización; sustituye al de MATE.

---

## 2. Diferencias con macOS que no se adaptan (no aplica en Linux)

- **Filtrado por aplicación firmada:** el Application Firewall de macOS filtra por socket y firma de código. firewalld/nftables filtran por zona, servicio y puerto, no por ejecutable. Se eliminó «Permitir automáticamente que el software firmado descargado…»; «software integrado» se reinterpreta como los servicios de serie de la zona. Un filtrado real por ejecutable exigiría un servicio eBPF/LSM o integrar OpenSnitch, fuera del alcance del panel.

---

## 3. Mejoras futuras (no bloquean la sección)

1. **Ubicaciones (`Ubicaciones…`):** guarda la ubicación activa en `~/.config/malus-de/network-locations.toml`, pero al cambiar no aplica aún DNS, proxy ni rutas propias de cada ubicación. Siguiente paso: asociar cada ubicación a overlays de NetworkManager (`ipv4.dns`, `proxy.*`) o a un script del dispatcher.
2. **Orden de servicios:** sólo ajusta `ipv4.route-metric`. Con métricas de DHCPv6 o conexiones sin perfil persistente falta ajustar `ipv6.route-metric` y reactivar la interfaz para aplicarlo en vivo.
3. **Puente Thunderbolt automático:** aparece sólo si `thunderbolt_net` expone `thunderbolt*` o existe un perfil `bridge`. Siguiente paso: detectarlo en `/sys/bus/thunderbolt/devices` y crear el perfil P2P si no existe (necesita hardware para probarlo).
