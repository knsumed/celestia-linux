#!/usr/bin/env bash
# Build the definition of an installed Celestia system exactly as the
# installer lays it out in /etc/celestia, against this checkout.
set -euo pipefail
repo=$(pwd)
dir=$(mktemp -d)
cp nix/system-flake.nix "$dir/flake.nix"
cp ci/hardware.nix "$dir/hardware.nix"
cat > "$dir/system.json" <<JSON
{ "hostname": "celestia-ci", "timezone": "Europe/Paris", "keymap": "${KEYMAP:-fr}",
  "locale": "fr_FR.UTF-8", "user": { "name": "luna", "description": "Luna" } }
JSON
echo '{ "packages": ["vlc", "kdePackages.kate"], "unfree": false }' > "$dir/packages.json"
nix eval --raw "$dir#nixosConfigurations.celestia.config.system.build.toplevel.drvPath" \
  --override-input celestia "path:$repo"
echo
echo "installed system evaluates (keymap ${KEYMAP:-fr})"
