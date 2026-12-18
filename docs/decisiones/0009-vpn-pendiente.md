# ADR 0009 — Panel de VPN: Compatibilidad de Protocolos y Adaptaciones Linux

**Fecha:** 2026-11-19  
**Referencia visual:** `assets/screenshots/VPN.png`  
**Módulos afectados:** `crates/settings/src/vpn_pane.rs`, `vpn_l2tp.rs`, `vpn_cisco.rs`; `crates/common/src/vpn_prefs.rs`, `system_proxy.rs`; `crates/top-bar/src/services/vpn_proxy.rs`; `crates/ctl`

---

## 1. Implementado directamente sobre Linux (`NetworkManager`)
- **Vista `VPN` (`VPN.png`)**:
  - Tarjeta superior squircle con estado vacío `"Sin configuraciones de VPN"` o lista de perfiles `vpn` / `wireguard` de NetworkManager (`nmcli connection show`) con interruptor `.macos-switch` para conectar/desconectar y botón `(i)` de detalles/eliminación.
  - Botón inferior izquierdo **"Acerca de las redes VPN y la privacidad..."** con diálogo modal informativo.
  - Menú inferior derecho **`+ ⌄`** transparente (estilo unificado del compositor) con las 3 entradas de referencia (`L2TP sobre IPSec...`, `Cisco IPSec...`, `IKEv2...`) además de importación directa de archivos `.ovpn` (OpenVPN) y `.conf` (WireGuard) vía `nmcli connection import`.
  - Botón **`?`** circular centrado con popover de ayuda.

- **Modal «L2TP sobre IPSec» (plugin `NetworkManager-l2tp`)**, como en macOS Tahoe:
  - Configuración: nombre mostrado, selector de configuraciones (Agregar, Renombrar, Eliminar; las inactivas en las preferencias y sus secretos en el llavero), servidor, cuenta, autenticación del usuario (Contraseña, RSA SecurID, Certificado, Kerberos o CryptoCard; las tres de token se piden al conectar), del equipo (secreto compartido o certificado) y nombre del grupo. «Crear» se activa con servidor, cuenta y la credencial del equipo.
  - Pestañas **Opciones** (desconectarse al cambiar de cuenta o al cerrar la sesión, enviar todo el tráfico por la VPN = `never-default`, registro detallado = `debug`), **TCP/IP** («Usar PPP» o manual en IPv4; automático, sólo enlace local o desactivado en IPv6), **DNS** y **Proxies**.
  - Se guarda por D-Bus (`AddConnection` / `Update`) con los secretos en `vpn.secrets`; las claves de `vpn.data` que no gestiona el modal (IKE, ESP, MTU…) se conservan.
- **Modal «Cisco IPSec» (plugin `NetworkManager-vpnc`)**, como en macOS Tahoe: nombre, servidor, cuenta y contraseña (Xauth); Autenticación con secreto compartido o certificado y nombre del grupo; pestañas **DNS** y **Proxies**.
  - «Certificado» usa el modo híbrido de vpnc (`IKE Authmode = hybrid` y `CA-File`): vpnc no admite certificado del usuario, así que se elige el certificado de la CA del servidor.
- **Lo que NetworkManager no guarda** va a `~/.config/malus-de/vpn-settings.toml` (`vpn_prefs`, permisos `0600`), por UUID:
  - **Proxies de la VPN**: la barra superior vigila `ActiveConnections` de NetworkManager y el archivo de preferencias; al conectar aplica los proxies de la VPN a `org.gnome.system.proxy` (credenciales en el llavero) tras guardar los anteriores en `vpn-proxy-backup.toml`, y los restaura al desconectar.
  - **Desconectar al salir**: el script de sesión ejecuta `malus-de-ctl vpn session-end` al cerrar la sesión. «Cambiar de cuenta de usuario» equivale por ahora a cerrar la sesión.
- **Modal «IKEv2» (plugin `NetworkManager-strongswan`)**, como en macOS Tahoe: servidor, ID remoto e ID local; autenticación del usuario (Certificado, Nombre de usuario o Ninguno) y del equipo (Secreto compartido o Certificado); pestañas **DNS** y **Proxies**.
  - Se elige strongSwan y no libreswan porque libreswan no tiene cliente EAP (nombre de usuario) y exige importar los certificados a su base NSS como root.
  - strongSwan autentica de una sola forma: Ninguno + secreto compartido → `psk` (≥ 20 caracteres); Ninguno + certificado → `key`; Nombre de usuario → `eap`; Certificado → `eap-tls` (el servidor, con el certificado elegido o los del sistema). Secreto compartido con autenticación del usuario no es posible y el modal lo indica.
- Las piezas comunes (ventana, barra lateral, DNS, Proxies, pie y guardado) se comparten entre ambos modales; Proxies reutiliza la página de Wi-Fi.

## 2. Dependencias de plugins
- `automate-install.sh` instala `NetworkManager-l2tp`, `go-l2tp` (Fedora 45 ya no trae `xl2tpd`), `libreswan`, `kernel-modules-extra` `NetworkManager-vpnc` y `NetworkManager-strongswan` en Fedora, y sus equivalentes en Arch y Debian. Además quita el bloqueo de los módulos `l2tp_netlink` y `l2tp_ppp` y activa `ikev1-policy=accept` en `/etc/ipsec.conf` (libreswan ≥ 5).
- Si falta un plugin, el modal muestra qué paquete se necesita y «Crear» queda desactivado.

## 3. Mejoras futuras
1. **Agente de secretos de NetworkManager**: una hoja propia que pida la contraseña al conectar (RSA SecurID, Kerberos, CryptoCard en L2TP usan `password-flags = 2`).
2. **Multiusuario**: «Desconectarse al cambiar de cuenta de usuario» debe responder al cambio rápido de usuario cuando exista.
3. **VPN bajo demanda / apps VPN de terceros (Apple NEVPNManager)**: macOS permite extensiones de proveedor con reglas `OnDemand`. En Linux el equivalente queda mapeado a `connection.autoconnect` y a los plugins `NetworkManager-*`.
