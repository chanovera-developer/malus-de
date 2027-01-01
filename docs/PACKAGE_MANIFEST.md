# Manifiesto de Dependencias y Paquetes de Malus DE

Este documento detalla la lista exacta de paquetes requeridos para construir una distribución independiente de Malus DE partiendo de una instalación mínima sin entorno gráfico (como *Fedora Everything/Minimal*, *Debian Minimal*, *Ubuntu Server/Core* o *Arch Linux*).

La sesión fuerza a GTK a usar xdg-desktop-portal y prefiere el selector de archivos del backend GNOME, con GTK como alternativa. Instala `xdg-desktop-portal`, `xdg-desktop-portal-gtk` y `xdg-desktop-portal-gnome`. El portapapeles y el copiado de capturas requieren también `wl-clipboard` (`wl-copy` y `wl-paste`).

Para que el gestor de archivos monte medios extraíbles, instala GVfs con su monitor UDisks y `udisks2`. Malus configura `org.gnome.desktop.media-handling.automount=true` en el perfil aislado de la sesión; GVfs activa sus monitores mediante systemd/D-Bus y UDisks proporciona el servicio del sistema. No hace falta iniciar manualmente el monitor desde el script de sesión.

---

## 1. Arquitectura de Paquetes

Malus DE divide sus requerimientos en cuatro niveles esenciales:

```mermaid
flowchart TD
    A["Hardware & Kernel Linux"] --> B["Nivel 1: Servicios del Sistema"]
    B --> C["Nivel 2: Bibliotecas Gráficas (Runtime)"]
    C --> D["Nivel 3: Malus DE (16 Crates Nativos en Rust)"]
    D --> E["Nivel 4: Apps Complementarias Opcionales"]

    subgraph "Nivel 1: Servicios del Sistema"
        B1["PipeWire + WirePlumber (Audio)"]
        B2["NetworkManager (Wi-Fi / Ethernet)"]
        B3["BlueZ (Bluetooth)"]
        B4["power-profiles-daemon (Energía)"]
        B5["Polkit + GDM / greetd (Login & Permisos)"]
        B6["Mesa / DRM / GBM (Aceleración GPU)"]
    end

    subgraph "Nivel 2: Runtime GUI"
        C1["GTK4 (v4.12+)"]
        C2["Libadwaita (v1.5+)"]
        C3["gtk4-layer-shell"]
        C4["xdg-desktop-portal"]
    end

    subgraph "Nivel 3: Apps y Shell Nativas en Rust"
        D1["Compositor, Top Bar, Dock, Canopy, Wallpaper"]
        D2["malus-de-branches (Explorador Finder nativo)"]
        D3["malus-de-settings (Preferencias nativas)"]
        D4["malus-de-terminal (Terminal nativa, ADR 0023)"]
    end

    subgraph "Nivel 4: Apps Complementarias Opcionales"
        E2["Firefox / Navegador Wayland"]
        E3["Nautilus / gnome-control-center (Compatibilidad opcional)"]
        E4["gnome-system-monitor / gnome-text-editor / Loupe"]
    end
```

---

## 2. Manifiesto para Fedora / Red Hat (`dnf`)

Para una imagen limpia construida sobre **Fedora Minimal / Everything**:

### A. Runtime para Usuario Final (Ejecutar Malus DE)
> **Nota:** `malus-de-branches` (explorador de archivos), `malus-de-settings` (configuración del sistema) y `malus-de-terminal` (terminal nativa) se compilan e instalan de forma nativa desde el workspace; `nautilus`, `gnome-control-center` y `ptyxis` ya no son requeridos como base del escritorio.

```bash
# Conserva el proveedor instalado, incluido tuned-ppd en Fedora Asahi Remix.
rpm -q --whatprovides ppd-service >/dev/null || sudo dnf install -y power-profiles-daemon
sudo dnf install -y \
    mesa-dri-drivers \
    mesa-vulkan-drivers \
    pipewire \
    pipewire-pulseaudio \
    wireplumber \
    NetworkManager \
    NetworkManager-wifi \
    bluez \
    bluez-tools \
    polkit \
    mate-polkit \
    gnome-keyring \
    gnome-keyring-pam \
    libsecret \
    gdm \
    gtk4 \
    libadwaita \
    gtk4-layer-shell \
    xdg-desktop-portal \
    xdg-desktop-portal-gtk \
    xdg-desktop-portal-gnome \
    wl-clipboard \
    openssl \
    libnotify \
    pipewire-utils \
    libcanberra-gtk3 \
    ffmpeg-free \
    poppler-utils \
    poppler-glib \
    libgexiv2 \
    lcms2 \
    speech-dispatcher-utils \
    tesseract \
    tesseract-langpack-spa \
    gvfs \
    udisks2 \
    gnome-system-monitor \
    gnome-text-editor \
    loupe \
    rsms-inter-fonts \
    rsms-inter-vf-fonts \
    qt5-qtwayland \
    qt6-qtwayland \
    xorg-x11-server-Xwayland \
    android-tools \
    scrcpy \
    dnf5-plugin-automatic \
    flatpak \
    cpio
```

> **Teléfono Android (`scrcpy` en Fedora):** `scrcpy` no está en los repositorios oficiales de Fedora; `automate-install.sh` habilita el COPR `zeno/scrcpy` (configurable con `MALUS_SCRCPY_COPR`) antes de instalarlo (`sudo dnf copr enable -y zeno/scrcpy`).

> **Vista Previa:** `poppler-glib` lee los PDF (sin él no se abren), `ffmpeg` los formatos de imagen menos comunes, `tesseract` reconoce el texto, `libgexiv2` los metadatos de las fotos, `lcms2` los perfiles de color y `speech-dispatcher` lee en voz alta. Opcionales: `libreoffice` para `.doc`, `.xls` y `.ppt`, `ghostscript` para PostScript y EPS, y `sane-backends` para escanear. Desde Debian 13 y Ubuntu 24.04, `libpoppler-glib8` se llama `libpoppler-glib8t64`.

> **Tienda:** `flatpak` es opcional: sin él la Tienda funciona con los paquetes de Fedora y ofrece instalarlo al pedir una app de Flathub. `cpio` extrae el catálogo de Fedora. No hacen falta `gnome-software` ni `PackageKit`.

> **Cuentas de Internet:** `gnome-online-accounts` es opcional: Ajustes ofrece instalarlo al agregar la primera cuenta, junto con `gvfs-goa` y `gvfs-fuse` (en Debian y Ubuntu, `gvfs-backends`; en Arch, `gvfs-onedrive`) para ver OneDrive y Nextcloud en Branches.

> **PollenDrop (LocalSend, Graft y KDE Connect):** `openssl` crea el certificado con el que se cifran las transferencias. Además hay que abrir los puertos `53317` (LocalSend/Graft) y `1714–1764` (KDE Connect) por TCP y UDP en el cortafuegos; [`scripts/install-session.sh`](../scripts/install-session.sh) lo hace con [`scripts/malus-de-link-firewall.sh --with-kdeconnect`](../scripts/malus-de-link-firewall.sh) en firewalld (zona predeterminada) y en ufw. Si al activar la recepción sigue cerrado, PollenDrop ofrece abrirlo.

> **Actualizaciones automáticas:** `automate-install.sh` las activa con [`scripts/malus-de-auto-updates.sh`](../scripts/malus-de-auto-updates.sh): buscar y descargar a diario, sin instalar. En Fedora usa `dnf5-automatic.timer`, en Debian `apt-daily.timer` y en Arch `checkupdates --download` (`pacman-contrib`). Ajustes > General > Actualización de software las activa o desactiva después.

### B. Dependencias de Compilación (`dnf` para desarrolladores)
```bash
sudo dnf install -y \
    gcc \
    clang \
    pkg-config \
    gtk4-devel \
    libadwaita-devel \
    gtk4-layer-shell-devel \
    mesa-libgbm-devel \
    libinput-devel \
    libseat-devel \
    libxkbcommon-devel \
    systemd-devel \
    dbus-devel \
    sqlite-devel
```

---

## 3. Manifiesto para Debian / Ubuntu (`apt`)

Para una imagen construida sobre **Debian Minimal / Ubuntu Server**:

### A. Runtime para Usuario Final
```bash
sudo apt install -y \
    mesa-va-drivers \
    mesa-vulkan-drivers \
    pipewire \
    pipewire-pulse \
    wireplumber \
    network-manager \
    bluez \
    bluez-tools \
    power-profiles-daemon \
    policykit-1 \
    mate-polkit \
    gnome-keyring \
    libpam-gnome-keyring \
    libsecret-1-0 \
    gdm3 \
    libgtk-4-1 \
    libadwaita-1-0 \
    libgtk4-layer-shell0 \
    xdg-desktop-portal \
    xdg-desktop-portal-gtk \
    xdg-desktop-portal-gnome \
    wl-clipboard \
    openssl \
    libnotify-bin \
    libcanberra-gtk3-module \
    ffmpeg \
    poppler-utils \
    libpoppler-glib8 \
    libgexiv2-2 \
    liblcms2-2 \
    speech-dispatcher \
    tesseract-ocr \
    tesseract-ocr-spa \
    gvfs \
    gvfs-backends \
    udisks2 \
    gnome-system-monitor \
    gnome-text-editor \
    loupe \
    fonts-inter \
    qtwayland5 \
    qt6-wayland \
    xwayland \
    adb \
    scrcpy
```

### B. Dependencias de Compilación (`apt` para desarrolladores)
```bash
sudo apt install -y \
    build-essential \
    clang \
    pkg-config \
    libgtk-4-dev \
    libadwaita-1-dev \
    libgtk4-layer-shell-dev \
    libgbm-dev \
    libinput-dev \
    libseat-dev \
    libxkbcommon-dev \
    libsystemd-dev \
    libdbus-1-dev \
    libsqlite3-dev
```

---

## 4. Manifiesto para Arch Linux (`pacman`)

### A. Runtime para Usuario Final
```bash
sudo pacman -S --needed \
    mesa \
    vulkan-radeon \
    pipewire \
    pipewire-pulse \
    wireplumber \
    networkmanager \
    bluez \
    bluez-utils \
    power-profiles-daemon \
    polkit \
    mate-polkit \
    gnome-keyring \
    libsecret \
    gdm \
    gtk4 \
    libadwaita \
    gtk4-layer-shell \
    xdg-desktop-portal \
    xdg-desktop-portal-gtk \
    xdg-desktop-portal-gnome \
    wl-clipboard \
    openssl \
    libnotify \
    libcanberra \
    ffmpeg \
    poppler \
    poppler-glib \
    libgexiv2 \
    lcms2 \
    speech-dispatcher \
    tesseract \
    tesseract-data-spa \
    tesseract-data-eng \
    gvfs \
    udisks2 \
    gnome-system-monitor \
    gnome-text-editor \
    loupe \
    inter-font \
    qt5-wayland \
    qt6-wayland \
    xorg-xwayland \
    android-tools \
    scrcpy \
    pacman-contrib
```

### B. Dependencias de Compilación (`pacman` para desarrolladores)
> **Nota:** En Arch Linux los archivos de cabecera (`-dev`/`-devel`) vienen incluidos en los paquetes principales. Si ya instalaste Rust mediante `rustup`, puedes omitir el paquete `rust`.

```bash
sudo pacman -S --needed \
    base-devel \
    clang \
    pkgconf \
    rust \
    gtk4 \
    libadwaita \
    gtk4-layer-shell \
    mesa \
    wayland \
    wayland-protocols \
    cairo \
    gdk-pixbuf2 \
    libinput \
    seatd \
    libxkbcommon \
    systemd-libs \
    dbus \
    sqlite
```

Luego compila respetando exactamente las versiones fijadas en `Cargo.lock`:

```bash
cargo build --release --locked
```

---

## 5. Servicios Systemd que deben habilitarse al instalar la Distro

En los scripts de instalación de la ISO (Kickstart, Calamares o script post-install):

```bash
sudo systemctl enable gdm.service
sudo systemctl enable NetworkManager.service
sudo systemctl enable bluetooth.service
if systemctl cat power-profiles-daemon.service >/dev/null 2>&1; then
    sudo systemctl enable power-profiles-daemon.service
fi
```
