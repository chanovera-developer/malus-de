# Paquete de Malus DE para Nix. Normalmente se usa a través de ./module.nix, que además
# prepara los servicios del sistema (greetd, polkit, portales, PAM…).
{
  lib,
  stdenvNoCC,
  rustPlatform,
  pkg-config,
  makeWrapper,
  gtk4,
  libadwaita,
  gtk4-layer-shell,
  gdk-pixbuf,
  glib,
  libdrm,
  libgbm,
  libglvnd,
  libinput,
  libxkbcommon,
  linux-pam,
  seatd,
  sqlite,
  systemdLibs,
  wayland,
  gexiv2_0_16,
  gnome-online-accounts,
  lcms2,
  poppler,
  gnome,
  librsvg,
  webp-pixbuf-loader,
  gsettings-desktop-schemas,
  gtk3,
  coreutils,
  python3,
  # Programas que Malus ejecuta
  android-tools,
  bluez,
  brightnessctl,
  bubblewrap,
  cpio,
  curl,
  dbus,
  ffmpeg,
  findutils,
  gawk,
  gnugrep,
  gnused,
  gnutar,
  gzip,
  iproute2,
  libcanberra-gtk3,
  libnotify,
  libsecret,
  networkmanager,
  openssl,
  p7zip,
  pipewire,
  playerctl,
  poppler-utils,
  power-profiles-daemon,
  procps,
  psmisc,
  pulseaudio,
  rpm,
  scrcpy,
  tesseract,
  unzip,
  upower,
  util-linux,
  wireplumber,
  wl-clipboard,
  xdg-user-dirs,
  xdg-utils,
  xwayland,
  xz,
  zip,
  # Duplicar la pantalla del teléfono y usarlo de cámara (scrcpy y adb).
  withPhone ? true,
}:

let
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  runtimePrograms = [
    bluez
    brightnessctl
    bubblewrap
    coreutils
    cpio
    curl
    dbus
    ffmpeg
    findutils
    gawk
    glib
    gnugrep
    gnused
    gnutar
    gtk4 # gtk4-update-icon-cache
    gtk3 # gtk-update-icon-cache
    gzip
    iproute2
    libcanberra-gtk3
    libnotify
    libsecret
    networkmanager
    openssl
    p7zip
    pipewire
    playerctl
    poppler-utils
    power-profiles-daemon
    procps
    psmisc
    pulseaudio # pactl, paplay
    python3
    rpm # rpm2cpio
    (tesseract.override {
      enableLanguages = [
        "eng"
        "spa"
      ];
    })
    unzip
    upower
    util-linux
    wireplumber
    wl-clipboard
    xdg-user-dirs
    xdg-utils
    xwayland
    xz
    zip
  ]
  ++ lib.optionals withPhone [
    android-tools
    scrcpy
  ];

  # Bibliotecas que se cargan con dlopen(): el enlazador no las ve. Sin `linux-pam` no se
  # podría desbloquear la pantalla.
  dlopenLibraries = [
    gexiv2_0_16 # Vista Previa: metadatos de las fotos
    gnome-online-accounts # Ajustes: libgoa-backend-1.0, para entrar en Google y Microsoft
    lcms2 # Vista Previa: perfiles de color
    libglvnd
    libxkbcommon
    linux-pam
    poppler # Vista Previa: libpoppler-glib
    wayland
  ];

  schemas = lib.concatMapStringsSep ":" (p: "${p}/share/gsettings-schemas/${p.name}") [
    gsettings-desktop-schemas
    gtk4
    gtk3
  ];

  pixbufLoaders = gnome._gdkPixbufCacheBuilder_DO_NOT_USE {
    extraLoaders = [
      librsvg
      webp-pixbuf-loader
    ];
  };

  binaries = rustPlatform.buildRustPackage {
    pname = "malus-de-binaries";
    inherit version;

    src = lib.fileset.toSource {
      root = ../.;
      # Solo lo que se compila: el código y los archivos que incluye con `include_str!` y
      # `include_bytes!`. Lo demás no obliga a recompilar al cambiar.
      fileset = lib.fileset.unions [
        ../Cargo.toml
        ../Cargo.lock
        ../assets/cursors/macOS
        ../assets/screenshots
        ../crates
        ../data/icons
        ../data/polkit
        ../scripts/malus-de-auto-updates.sh
        ../scripts/malus-de-link-firewall.sh
        ../scripts/malus-de-login-window.sh
        ../scripts/malus-de-privacy.sh
        ../scripts/malus-de-sharing.sh
        ../scripts/malus-de-users.sh
        ../scripts/malus-de-web-filter.sh
        ../shaders
      ];
    };

    cargoLock.lockFile = ../Cargo.lock;

    strictDeps = true;
    dontCargoUseSystemLibs = true;
    nativeBuildInputs = [
      glib # glib-compile-resources
      pkg-config
    ];

    buildInputs = [
      gdk-pixbuf
      glib
      gtk4
      gtk4-layer-shell
      libadwaita
      libdrm
      libgbm
      libglvnd
      libinput
      libxkbcommon
      seatd
      sqlite
      systemdLibs
      wayland
    ];

    # Las pruebas necesitan bwrap, D-Bus y pantalla. Se ejecutan con `cargo test`; aquí, la
    # prueba en máquina virtual (./test.nix).
    doCheck = false;

    postFixup = ''
      for bin in $out/bin/malus-de-*; do
        patchelf --add-rpath ${lib.makeLibraryPath dlopenLibraries} $bin
      done
    '';
  };
in
stdenvNoCC.mkDerivation {
  pname = "malus-de";
  inherit version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../assets
      ../data
      ../scripts
    ];
  };

  strictDeps = true;
  nativeBuildInputs = [
    gtk4 # gtk4-update-icon-cache
    makeWrapper
  ];
  # Para los `#!` de los scripts.
  buildInputs = [ python3 ];

  dontConfigure = true;
  dontBuild = true;
  # Los binarios ya vienen listos. Recortar aquí otra vez su RUNPATH les quitaría las
  # bibliotecas de `dlopenLibraries`.
  dontPatchELF = true;
  dontStrip = true;

  installPhase = ''
    runHook preInstall

    # Copiados y no enlazados: el compositor y `malus_de_common::paths` miran en qué carpeta
    # está cada ejecutable. `ui-gallery` solo sirve para desarrollar.
    mkdir -p $out/bin
    cp ${binaries}/bin/malus-de-* $out/bin/
    rm $out/bin/malus-de-ui-gallery

    install -Dm755 scripts/malus-session $out/bin/malus-session
    install -Dm755 scripts/malus-greeter $out/bin/malus-greeter
    install -Dm755 scripts/update_user_dirs.py $out/bin/malus-user-dirs
    install -Dm755 scripts/malus-ide-wrapper $out/bin/malus-ide-wrapper
    ln -s malus-ide-wrapper $out/bin/antigravity-ide-wrapper
    ln -s malus-ide-wrapper $out/bin/code-wrapper

    # Datos propios: $out/share/malus-de, que es donde los busca `malus_de_common::paths`.
    data=$out/share/malus-de
    mkdir -p $data $out/share/icons
    cp -r assets/icons assets/cursors assets/themes assets/wallpapers assets/account-pictures assets/dock $data/
    # Colloid trae algún enlace roto, y Nix no los admite.
    find $data/icons -xtype l -delete
    for theme in Colloid-Light Colloid-Dark Malus Malus-Dark; do
      gtk4-update-icon-cache -q -f -t $data/icons/$theme
      ln -s ../malus-de/icons/$theme $out/share/icons/$theme
    done
    for theme in macOS macOS-White; do
      ln -s ../malus-de/cursors/$theme $out/share/icons/$theme
    done

    for app in Apps Branches Clipboard Notes Passwords Preview Settings Store Terminal; do
      install -Dm644 data/dev.malus.$app.desktop -t $out/share/applications
      install -Dm644 data/icons/''${app,,}-logo.svg \
        $out/share/icons/hicolor/scalable/apps/dev.malus.$app.svg
    done

    install -Dm644 data/mime/dev.malus.Preview.xml -t $out/share/mime/packages
    install -Dm644 scripts/malus.desktop -t $out/share/wayland-sessions
    install -Dm644 data/org.freedesktop.FileManager1.service \
      data/org.freedesktop.impl.portal.desktop.malus.service \
      -t $out/share/dbus-1/services
    install -Dm644 data/malus.portal -t $out/share/xdg-desktop-portal/portals
    install -Dm644 data/malus-portals.conf -t $out/share/xdg-desktop-portal
    substituteInPlace $out/share/wayland-sessions/malus.desktop $out/share/dbus-1/services/* \
      --replace-fail /usr/local/bin $out/bin

    install -Dm644 data/polkit/49-malus-de-wifi.rules -t $out/share/polkit-1/rules.d
    substituteInPlace $out/share/polkit-1/rules.d/49-malus-de-wifi.rules \
      --replace-fail /usr/bin/test ${lib.getExe' coreutils "test"}

    mkdir -p $out/lib/systemd/user
    cat > $out/lib/systemd/user/malus-session.target <<'UNIT'
    [Unit]
    Description=Malus DE Session
    BindsTo=graphical-session.target
    Wants=graphical-session.target
    After=graphical-session-pre.target
    UNIT

    runHook postInstall
  '';

  # Los binarios NO se envuelven: el envoltorio de GTK los renombra a `.malus-de-…-wrapped`, y
  # el compositor y el agente de polkit reconocen a los suyos por el nombre del ejecutable. El
  # entorno lo ponen los dos lanzadores, y `MALUS_DE_IMPORT_ENV` lo lleva a lo que abre D-Bus.
  postFixup = ''
    for launcher in malus-session malus-greeter; do
      wrapProgram $out/bin/$launcher \
        --suffix PATH : ${lib.makeBinPath runtimePrograms} \
        --suffix XDG_DATA_DIRS : ${schemas}:$out/share \
        --set-default GDK_PIXBUF_MODULE_FILE ${pixbufLoaders} \
        --set MALUS_DE_IMPORT_ENV "PATH XDG_DATA_DIRS GDK_PIXBUF_MODULE_FILE"
    done
  '';

  passthru = {
    inherit binaries;
    providedSessions = [ "malus" ];
  };

  meta = {
    description = "Entorno de escritorio Wayland inspirado en macOS";
    homepage = "https://malus-de.site";
    license = lib.licenses.gpl3Plus;
    mainProgram = "malus-session";
    platforms = lib.platforms.linux;
  };
}
