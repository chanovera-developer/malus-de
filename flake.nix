{
  description = "Malus DE: entorno de escritorio Wayland inspirado en macOS";

  # Para compilar con el nixpkgs propio: inputs.malus-de.inputs.nixpkgs.follows = "nixpkgs";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: rec {
        malus-de = pkgs.callPackage ./nix/package.nix { };
        default = malus-de;
      });

      nixosModules = rec {
        malus-de = ./nix/module.nix;
        default = malus-de;
      };

      # nix build .#checks.x86_64-linux.session (arranca una máquina virtual; necesita KVM)
      checks = forAllSystems (pkgs: {
        session = pkgs.testers.runNixOSTest ./nix/test.nix;
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
