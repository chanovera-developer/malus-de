# Malus DE en NixOS

> Experimental. El paquete y el módulo se prueban en una máquina virtual, todavía no en un equipo real. El instalador de una línea aún no admite NixOS.

Malus se instala como cualquier otro escritorio de NixOS: se declara en la configuración y se aplica con `nixos-rebuild`. La primera vez se compila entero en tu equipo.

## Con flakes

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    malus-de.url = "github:chanovera-developer/malus-de";
    malus-de.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { nixpkgs, malus-de, ... }: {
    nixosConfigurations.mi-equipo = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        malus-de.nixosModules.default
        {
          services.desktopManager.malus.enable = true;
          services.displayManager.malus-greeter.enable = true;
        }
      ];
    };
  };
}
```

## Sin flakes

En `/etc/nixos/configuration.nix`:

```nix
{
  imports = [
    ./hardware-configuration.nix
    "${builtins.fetchTarball "https://github.com/chanovera-developer/malus-de/archive/main.tar.gz"}/nix/module.nix"
  ];

  services.desktopManager.malus.enable = true;
  services.displayManager.malus-greeter.enable = true;
}
```

Después, `sudo nixos-rebuild switch` y reinicia.

## Opciones

| Opción | Por defecto | Qué hace |
|---|---|---|
| `services.desktopManager.malus.enable` | `false` | El escritorio y los servicios que usa: NetworkManager, Bluetooth, PipeWire, Flatpak, polkit, llavero y portales |
| `services.desktopManager.malus.openFirewall` | `true` | Abre los puertos de Malus Link: 53317 y 1714–1764, TCP y UDP |
| `services.desktopManager.malus.package` | el de este repositorio | Cambiar el paquete. `package.override { withPhone = false; }` quita `scrcpy` y `adb` |
| `services.displayManager.malus-greeter.enable` | `false` | La pantalla de inicio de sesión de Malus. Sin ella, elige «Malus DE» en la que ya uses |

Los servicios se activan con `mkDefault`: tu configuración manda. Por ejemplo, `services.flatpak.enable = false;` los deja sin Flatpak.

## Versiones más nuevas

La versión de los programas la decide el canal, no Malus:

- **Todo el sistema:** cambia `nixos-26.11` por `nixos-unstable` en `nixpkgs.url`, o con `sudo nix-channel --add https://channels.nixos.org/nixos-unstable nixos` si no usas flakes.
- **Solo algunas apps:** añade `nixos-unstable` como segunda entrada y toma de ahí las que quieras.

Malus se compila con el `nixpkgs` que elijas. Se prueba con `nixos-26.11`.

## Lo que aún no funciona como en otras distribuciones

- **Tienda:** solo ofrece Flathub, no los paquetes de Nix.
- **Ajustes que cambian el sistema:** el inicio de sesión automático, las actualizaciones automáticas, compartir archivos y los usuarios se declaran en la configuración de NixOS. Lo que se cambie desde Ajustes puede fallar o perderse en el siguiente `nixos-rebuild`.
- **Máquinas virtuales sin aceleración 3D:** dibuja el procesador, así que va menos fluido. Las transparencias vienen desactivadas; se pueden activar en Ajustes.
- **Cámara del teléfono:** requiere `boot.extraModulePackages = [ config.boot.kernelPackages.v4l2loopback ];`.
- **VPN:** los complementos se añaden con `networking.networkmanager.plugins`.
- **Tras actualizar**, cierra la sesión y vuelve a entrar: el compositor en marcha solo reconoce a los componentes de su propia versión.

## Desarrollo

```sh
nix build .#malus-de                      # el paquete
nix build -L .#checks.x86_64-linux.session # la prueba en máquina virtual (KVM)
```

[`nix/package.nix`](../nix/package.nix) copia a mano lo que instala `scripts/install-session.sh`: **un archivo nuevo en uno debe añadirse al otro.** Los binarios no pueden envolverse con `wrapGAppsHook`, que los renombra: el compositor reconoce a los suyos por el nombre del ejecutable.
