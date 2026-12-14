{
  # Celestia Linux system definition.
  # Managed by Celestia: do not edit. Your own NixOS options go in
  # custom.nix, next to this file; packages are handled by the
  # `flake` command.
  description = "Celestia Linux system";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    celestia.url = "github:knsumed/celestia-linux";
    celestia.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { nixpkgs, celestia, ... }:
    let
      lib = nixpkgs.lib;
      packages = builtins.fromJSON (builtins.readFile ./packages.json);
    in {
      nixosConfigurations.celestia = lib.nixosSystem {
        modules = [
          celestia.nixosModules.default
          ./hardware.nix
          {
            celestia.system = builtins.fromJSON (builtins.readFile ./system.json);
            celestia.packages = packages.packages or [ ];
            celestia.unfree = packages.unfree or false;
            celestia.brandingDir = if builtins.pathExists ./branding then ./branding else null;
          }
          # Each system keeps a copy of the package list and lock file it
          # was built from, so `flake rollback` can restore them.
          {
            environment.etc."celestia-state/packages.json".source = ./packages.json;
          }
          (lib.mkIf (builtins.pathExists ./flake.lock) {
            environment.etc."celestia-state/flake.lock".source = ./flake.lock;
          })
        ] ++ lib.optional (builtins.pathExists ./custom.nix) ./custom.nix;
      };
    };
}
