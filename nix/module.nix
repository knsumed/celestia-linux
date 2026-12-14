# The Celestia Linux system: everything that works out of the box.
# Settings come from /etc/celestia/system.json (written by the installer)
# and /etc/celestia/packages.json (written by the `flake` command).
{ config, lib, pkgs, ... }:

let
  cfg = config.celestia;
  sys = cfg.system;

  # "us-intl" -> layout "us", variant "intl"
  keymapParts = lib.splitString "-" (sys.keymap or "us");
  xkbLayout = builtins.head keymapParts;
  xkbVariant = lib.concatStringsSep "-" (builtins.tail keymapParts);

  # Optional images provided by the owner of the machine or of the
  # distribution, in /etc/celestia/branding/. Celestia ships none.
  brandingFile = names:
    if cfg.brandingDir == null then null
    else lib.findFirst builtins.pathExists null (map (n: cfg.brandingDir + "/${n}") names);
  wallpaper = brandingFile [ "wallpaper.png" "wallpaper.jpg" ];
  bootImage = brandingFile [ "grub.png" "grub.jpg" ];
  # The picture shown by fastfetch: the owner's own ASCII art when
  # branding/fastfetch.txt exists, the Celestia shooting star otherwise.
  fastfetchLogo =
    let custom = brandingFile [ "fastfetch.txt" ];
    in if custom != null then custom else ./fastfetch-logo.txt;
  pastel = {
    gold = "38;2;247;217;136";
    pink = "38;2;242;186;253";
    blue = "38;2;124;189;236";
    teal = "38;2;99;191;219";
    mint = "38;2;138;224;181";
    # the shooting-star logo
    star = "38;2;250;236;160";
    lavender = "38;2;196;190;245";
    sky = "38;2;170;222;250";
    rose = "38;2;250;190;235";
  };

  applyWallpaper = pkgs.writeShellScript "celestia-apply-wallpaper" ''
    marker="$HOME/.config/celestia-wallpaper-applied"
    [ -e "$marker" ] && exit 0
    ${pkgs.kdePackages.plasma-workspace}/bin/plasma-apply-wallpaperimage ${toString wallpaper} && touch "$marker"
  '';
in
{
  options.celestia = {
    system = lib.mkOption {
      type = lib.types.attrs;
      description = "Choices made in the installer (hostname, timezone, keymap, user).";
    };
    packages = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Packages installed with the flake command, as nixpkgs attribute names.";
    };
    unfree = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Allow unfree packages (flake unfree enable).";
    };
    brandingDir = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "Folder with optional wallpaper.(png|jpg) and grub.(png|jpg).";
    };
  };

  config = {
    system.stateVersion = "26.11";
    # Name shown in the boot menu and in /etc/os-release.
    system.nixos.distroName = "Celestia Linux";
    system.nixos.distroId = "celestia";
    nix.settings.experimental-features = [ "nix-command" "flakes" ];
    nixpkgs.config.allowUnfree = cfg.unfree;

    # Boot: UEFI only, GRUB so a boot background can be shown.
    boot.loader.efi.canTouchEfiVariables = true;
    boot.loader.grub = {
      enable = true;
      efiSupport = true;
      device = "nodev";
      splashImage = bootImage;
    };

    networking.hostName = sys.hostname or "celestia";
    networking.networkmanager.enable = true;
    time.timeZone = sys.timezone or "UTC";
    i18n.defaultLocale = sys.locale or "en_US.UTF-8";
    services.xserver.xkb.layout = xkbLayout;
    services.xserver.xkb.variant = xkbVariant;
    console.useXkbConfig = true;

    users.users.${sys.user.name} = {
      isNormalUser = true;
      description = sys.user.description or "";
      extraGroups = [ "wheel" "networkmanager" ];
    };

    # Desktop
    services.desktopManager.plasma6.enable = true;
    services.displayManager.sddm.enable = true;
    services.displayManager.sddm.wayland.enable = true;
    programs.firefox.enable = true;

    # Sound, hardware, printing
    security.rtkit.enable = true;
    services.pipewire = {
      enable = true;
      alsa.enable = true;
      pulse.enable = true;
    };
    hardware.enableRedistributableFirmware = true;
    hardware.bluetooth.enable = true;
    services.printing.enable = true;
    services.avahi = {
      enable = true;
      nssmdns4 = true;
      openFirewall = true;
    };
    zramSwap.enable = true;

    # Apps from Flathub in Discover
    services.flatpak.enable = true;
    systemd.services.celestia-flathub = {
      description = "Add the Flathub repository";
      wantedBy = [ "multi-user.target" ];
      after = [ "network-online.target" ];
      wants = [ "network-online.target" ];
      path = [ pkgs.flatpak ];
      # The network may answer a little after it is "online": retry.
      startLimitIntervalSec = 0;
      serviceConfig = {
        Type = "oneshot";
        Restart = "on-failure";
        RestartSec = 30;
      };
      script = "flatpak remote-add --system --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo";
    };

    # Programs downloaded from the web run without tweaks
    programs.nix-ld.enable = true;

    # A command that is not installed points to the flake command.
    programs.command-not-found.enable = false;
    programs.bash.interactiveShellInit = ''
      command_not_found_handle() {
        echo "$1: command not found. Look for it with: flake search $1" >&2
        return 127
      }
    '';

    fonts.packages = with pkgs; [ noto-fonts noto-fonts-cjk-sans noto-fonts-color-emoji ];

    environment.systemPackages =
      [ pkgs.haruna pkgs.git pkgs.fastfetch ]
      ++ map (name: lib.getAttrFromPath (lib.splitString "." name) pkgs) cfg.packages;

    # fastfetch: Celestia logo and pastel colours for every user.
    environment.etc."xdg/fastfetch/config.jsonc".text = builtins.toJSON {
      logo = {
        type = "file";
        source = "${fastfetchLogo}";
        color = { "1" = pastel.star; "2" = pastel.lavender; "3" = pastel.sky; "4" = pastel.rose; };
        padding.right = 3;
      };
      display.color = { keys = pastel.pink; title = pastel.gold; };
      modules = [
        "title" "separator" "os" "host" "kernel" "uptime" "packages" "shell"
        "de" "wm" "terminal" "cpu" "gpu" "memory" "disk" "locale" "break" "colors"
      ];
    };

    # Wallpaper, when one is provided: applied once at first login.
    environment.etc."xdg/autostart/celestia-wallpaper.desktop" = lib.mkIf (wallpaper != null) {
      text = ''
        [Desktop Entry]
        Type=Application
        Name=Celestia wallpaper
        Exec=${applyWallpaper}
        OnlyShowIn=KDE;
      '';
    };

    # Old generations are cleaned up weekly so the disk does not fill up.
    nix.gc = {
      automatic = true;
      dates = "weekly";
      options = "--delete-older-than 30d";
    };
    nix.settings.auto-optimise-store = true;
  };
}
