#!/usr/bin/env bash
# Install the built VST3 bundle into the current user's macOS VST3 folder.
set -euo pipefail
cd "$(dirname "$0")/.."

SRC="dist/AmpForge.vst3"
DEST="${VST3_DIR:-$HOME/Library/Audio/Plug-Ins/VST3}"

if [ ! -d "$SRC" ]; then
    echo "error: '$SRC' not found; on macOS run ./scripts/build_bundle.sh first" >&2
    exit 1
fi

mkdir -p "$DEST"
rm -rf "$DEST/AmpForge.vst3"
cp -R "$SRC" "$DEST/"
chmod -R a+rX "$DEST/AmpForge.vst3"

echo "installed $DEST/AmpForge.vst3"
echo "if the host still cannot load it, sign the bundle with codesign and try again."
