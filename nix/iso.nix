# The Celestia Linux installation image: a minimal NixOS live system that
# opens the installer on the first console.
{ lib, pkgs, ... }:
{
  networking.hostName = "celestia-live";
  networking.networkmanager.enable = true;
  networking.wireless.enable = lib.mkForce false;

  nix.settings.experimental-features = [ "nix-command" "flakes" ];
  environment.systemPackages = [ pkgs.disko pkgs.git ];

  services.getty.helpLine = lib.mkForce ''

    Celestia Linux installer. If it is not on screen, run: sudo celestia-install
  '';

  # Start the installer once, on the first console only. Leaving it gives a shell.
  programs.bash.loginShellInit = ''
    if [ "$(tty)" = /dev/tty1 ] && [ -z "$CELESTIA_INSTALLER_SHOWN" ]; then
      export CELESTIA_INSTALLER_SHOWN=1
      sudo celestia-install
    fi
  '';
}
