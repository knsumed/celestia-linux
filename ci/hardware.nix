# Stand-in for the hardware.nix the installer generates. Used only by CI
# to check that the installed system evaluates.
{ lib, ... }:
{
  fileSystems."/" = { device = "/dev/disk/by-label/celestia"; fsType = "ext4"; };
  fileSystems."/boot" = { device = "/dev/disk/by-label/ESP"; fsType = "vfat"; };
  nixpkgs.hostPlatform = lib.mkDefault "x86_64-linux";
}
