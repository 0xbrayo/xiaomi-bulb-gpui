#!/usr/bin/env bash
# Builds target/LumenHome.app (release binary + Info.plist + icon).
# Regenerates macos/AppIcon.icns from macos/AppIcon.svg when the SVG is newer.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ ! -f macos/AppIcon.icns || macos/AppIcon.svg -nt macos/AppIcon.icns ]]; then
  iconset="$(mktemp -d)/AppIcon.iconset"
  swift scripts/render-icon.swift macos/AppIcon.svg "$iconset"
  iconutil -c icns "$iconset" -o macos/AppIcon.icns
fi

cargo build --release

app=target/LumenHome.app/Contents
rm -rf target/LumenHome.app
mkdir -p "$app/MacOS" "$app/Resources"
cp target/release/lumen-home "$app/MacOS/"
cp macos/Info.plist "$app/"
cp macos/AppIcon.icns "$app/Resources/"
echo "Built target/LumenHome.app — run: open target/LumenHome.app"
