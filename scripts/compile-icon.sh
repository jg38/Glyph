#!/usr/bin/env bash
# Compiles Atlas.icon and exports the app's macOS icon assets.
# Requires Xcode to be installed (actool depends on it)

set -euo pipefail

export DEVELOPER_DIR="/Applications/Xcode.app/Contents/Developer"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

ICON_PATH="$ROOT_DIR/Atlas.icon"
OUTPUT_PATH="$ROOT_DIR/src-tauri/icons"
PLIST_PATH="$OUTPUT_PATH/assetcatalog_generated_info.plist"
TEMP_PATH="$(mktemp -d)"
trap 'rm -rf "$TEMP_PATH"; rm -f "$PLIST_PATH"' EXIT

actool "$ICON_PATH" --compile "$OUTPUT_PATH" \
  --output-format human-readable-text --notices --warnings --errors \
  --output-partial-info-plist "$PLIST_PATH" \
  --app-icon Atlas --include-all-app-icons \
  --enable-on-demand-resources NO \
  --development-region en \
  --target-device mac \
  --minimum-deployment-target 26.0 \
  --platform macosx

ICONSET_PATH="$TEMP_PATH/Atlas.iconset"
iconutil -c iconset "$OUTPUT_PATH/Atlas.icns" -o "$ICONSET_PATH"
mv "$OUTPUT_PATH/Atlas.icns" "$OUTPUT_PATH/icon.icns"

# Use Apple's rendered margins consistently in the Dock and in-app previews.
cp "$ICONSET_PATH/icon_128x128@2x.png" "$OUTPUT_PATH/icon.png"
cp "$ICONSET_PATH/icon_128x128@2x.png" "$ROOT_DIR/public/upstream-app-icon.png"

# Settings display these at 40 points; keep previews separate from Dock artwork.
for icon in blue-star blue-atlas confetti-star; do
  sips -z 128 128 "$OUTPUT_PATH/alternates/$icon.png" \
    --out "$ROOT_DIR/public/app-icons/$icon.png" >/dev/null
done

echo "Exported Assets.car, ICNS, PNG, and the in-app icon preview."
