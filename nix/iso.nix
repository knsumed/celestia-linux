# The Celestia Linux installation image: a minimal NixOS live system that
# opens the installer on the first console.
{ config, lib, pkgs, ... }:
{
  image.baseName = lib.mkForce "celestia-linux-${config.system.nixos.label}-x86_64";
  isoImage.volumeID = lib.mkForce "CELESTIA_LIVE";

  # A shell on the first serial port too (used by the automated install
  # test). The live system already logs in automatically on every console.
  # The last console= is where boot messages go: keep it on the screen.
  boot.kernelParams = [ "console=ttyS0,115200" "console=tty0" ];
  # Keep kernel messages from drawing over the installer.
  boot.consoleLogLevel = 3;
  systemd.services."serial-getty@ttyS0" = {
    enable = true;
    wantedBy = [ "getty.target" ];
  };

  networking.hostName = "celestia-live";
  networking.networkmanager.enable = true;
  networking.wireless.enable = lib.mkForce false;
  # Same firmware as the installed system, so Wi-Fi cards work here too.
  hardware.enableRedistributableFirmware = true;

  nix.settings.experimental-features = [ "nix-command" "flakes" ];
  environment.systemPackages = [ pkgs.disko pkgs.git ];

  services.getty.helpLine = lib.mkForce ''

    Celestia Linux installer. If it is not on screen, run: sudo celestia-install
    Installation log: /tmp/celestia-install.log
  '';

  # Start the installer once, on the first console only. Leaving it gives a shell.
  programs.bash.loginShellInit = ''
    if [ "$(tty)" = /dev/tty1 ] && [ -z "$CELESTIA_INSTALLER_SHOWN" ]; then
      export CELESTIA_INSTALLER_SHOWN=1
      sudo celestia-install
    fi
  '';
}
