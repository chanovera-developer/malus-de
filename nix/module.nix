# Módulo de NixOS para Malus DE.
#
#   services.desktopManager.malus.enable = true;         # el escritorio
#   services.displayManager.malus-greeter.enable = true; # su pantalla de inicio de sesión
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.desktopManager.malus;
  greeter = config.services.displayManager.malus-greeter;
  inherit (lib)
    mkDefault
    mkIf
    mkOption
    types
    ;
in
{
  options.services = {
    desktopManager.malus = {
      enable = lib.mkEnableOption "el escritorio Malus DE";

      package = mkOption {
        type = types.package;
        default = pkgs.callPackage ./package.nix { };
        defaultText = lib.literalExpression "pkgs.callPackage ./package.nix { }";
        description = "Paquete de Malus DE. Se compila con el nixpkgs de este sistema.";
      };

      openFirewall = mkOption {
        type = types.bool;
        default = true;
        description = ''
          Abrir los puertos de PollenDrop: 53317 (envío de archivos entre equipos) y 1714-1764
          (teléfono), TCP y UDP.
        '';
      };
    };

    displayManager.malus-greeter.enable = lib.mkEnableOption ''
      la pantalla de inicio de sesión de Malus DE, sobre greetd. Sustituye a GDM, SDDM u otro
      gestor
    '';
  };

  config = lib.mkMerge [
    (mkIf cfg.enable {
      environment.systemPackages = [
        cfg.package
        pkgs.adwaita-icon-theme
        pkgs.hicolor-icon-theme
        pkgs.sound-theme-freedesktop
        # Apps de Qt 5 y 6 en Wayland.
        pkgs.libsForQt5.qtwayland
        pkgs.kdePackages.qtwayland
      ];
      environment.pathsToLink = [ "/share/wayland-sessions" ];
      fonts.packages = [ pkgs.inter pkgs.noto-fonts-color-emoji ];

      services.displayManager.sessionPackages = [ cfg.package ];
      services.dbus.packages = [ cfg.package ];
      systemd.packages = [ cfg.package ];

      xdg.portal = {
        enable = true;
        extraPortals = [
          cfg.package
          pkgs.xdg-desktop-portal-gtk
        ];
        configPackages = [ cfg.package ];
      };
      xdg.mime.defaultApplications = {
        "inode/directory" = mkDefault "dev.malus.Branches.desktop";
        "x-scheme-handler/trash" = mkDefault "dev.malus.Branches.desktop";
      };

      # Bloqueo de pantalla, Contraseñas y diálogo de administrador.
      security.pam.services.malus-de = { };
      security.polkit.enable = true;
      # Ajustes y la Tienda piden permiso de administrador con pkexec, que NixOS no activa solo.
      security.polkit.enablePkexecWrapper = mkDefault true;
      services.gnome.gnome-keyring.enable = mkDefault true;
      services.gnome.gnome-online-accounts.enable = mkDefault true;
      # Ajustes > Wi-Fi > Avanzado guarda aquí sus marcas (solo puede escribir root).
      systemd.tmpfiles.rules = [
        "d /var/lib/malus-de 0755 root root -"
        "d /var/lib/malus-de/wifi-admin 0755 root root -"
      ];

      hardware.graphics.enable = mkDefault true;
      hardware.bluetooth.enable = mkDefault true;
      networking.networkmanager.enable = mkDefault true;
      programs.dconf.enable = mkDefault true;
      security.rtkit.enable = mkDefault true;
      services.accounts-daemon.enable = mkDefault true;
      # Ajustes > Cuentas de Internet.
      services.gnome.gnome-online-accounts.enable = mkDefault true;
      # La Tienda instala desde Flathub.
      services.flatpak.enable = mkDefault true;
      services.gvfs.enable = mkDefault true;
      services.pipewire = {
        enable = mkDefault true;
        alsa.enable = mkDefault true;
        pulse.enable = mkDefault true;
        wireplumber.enable = mkDefault true;
      };
      services.power-profiles-daemon.enable = mkDefault true;
      services.udisks2.enable = mkDefault true;
      services.upower.enable = mkDefault true;

      # Botones de ventana y selector de archivos de Malus. Solo se aplica con programs.firefox.
      programs.firefox.policies.Preferences = {
        "toolkit.legacyUserProfileCustomizations.stylesheets" = mkDefault {
          Value = true;
          Status = "default";
        };
        "widget.use-xdg-desktop-portal.file-picker" = mkDefault {
          Value = 1;
          Status = "default";
        };
      };

      networking.firewall = mkIf cfg.openFirewall {
        allowedTCPPorts = [ 53317 ];
        allowedUDPPorts = [ 53317 ];
        allowedTCPPortRanges = [
          {
            from = 1714;
            to = 1764;
          }
        ];
        allowedUDPPortRanges = [
          {
            from = 1714;
            to = 1764;
          }
        ];
      };
    })

    (mkIf greeter.enable {
      assertions = [
        {
          assertion = cfg.enable;
          message = "services.displayManager.malus-greeter necesita services.desktopManager.malus.enable = true.";
        }
      ];

      services.greetd = {
        enable = true;
        settings.default_session.command = toString (
          pkgs.writeShellScript "malus-greeter-start" ''
            # Las sesiones que se pueden elegir, también las de otros escritorios.
            export XDG_DATA_DIRS="${config.services.displayManager.sessionData.desktops}/share''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
            exec ${lib.getExe' cfg.package "malus-greeter"}
          ''
        );
      };
      users.users.greeter.extraGroups = [
        "input"
        "video"
      ];
      # Registro, último usuario y fondos.
      systemd.tmpfiles.rules = [ "d /var/cache/malus-de/greeter 0755 greeter greeter -" ];
    })
  ];
}
