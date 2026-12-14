{
  description = "Celestia Linux: a NixOS-based distribution that works like Fedora";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      # The system itself. Used by /etc/celestia/flake.nix on installed machines.
      nixosModules.default = import ./nix/module.nix;

      # The TTY installer.
      packages.${system} = {
        celestia-install = pkgs.rustPlatform.buildRustPackage {
          pname = "celestia-install";
          version = "0.1.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [ "-p" "celestia-install" ];
          cargoTestFlags = [ "-p" "celestia-install" ];
        };
        default = self.packages.${system}.celestia-install;
      };
    };
}
