{
  description = "Celestia Linux: a NixOS-based distribution that works like Fedora";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      lib = nixpkgs.lib;

      rustTool = crate: bin: pkgs.rustPlatform.buildRustPackage {
        pname = bin;
        version = "0.1.0";
        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./installer ./flake-cli ./nix/system-flake.nix ];
        };
        cargoLock.lockFile = ./Cargo.lock;
        cargoBuildFlags = [ "-p" crate ];
        cargoTestFlags = [ "-p" crate ];
        # The build sandbox has no time zone database; the tests need one.
        preCheck = "export TZDIR=${pkgs.tzdata}/share/zoneinfo";
        meta.mainProgram = bin;
      };
    in {
      packages.${system} = {
        # The `flake` command: sudo flake install / remove / update …
        flake = rustTool "celestia-flake" "flake";
        # The TTY installer.
        celestia-install = rustTool "celestia-install" "celestia-install";
        # The installation image: nix build .#iso
        iso = self.nixosConfigurations.iso.config.system.build.isoImage;
        default = self.packages.${system}.flake;
      };

      # The system itself. Used by /etc/celestia/flake.nix on installed machines.
      nixosModules.default = { ... }: {
        imports = [ ./nix/module.nix ];
        environment.systemPackages = [ self.packages.${system}.flake ];
      };

      nixosConfigurations.iso = lib.nixosSystem {
        modules = [
          "${nixpkgs}/nixos/modules/installer/cd-dvd/installation-cd-minimal.nix"
          ./nix/iso.nix
          {
            nixpkgs.hostPlatform = system;
            environment.systemPackages = [ self.packages.${system}.celestia-install ];
          }
        ];
      };
    };
}
