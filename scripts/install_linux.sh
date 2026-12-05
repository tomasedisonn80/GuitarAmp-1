#!/usr/bin/env bash
# Install the built VST3 bundle into the current user's VST3 folder.
set -euo pipefail
cd "$(dirname "$0")/.."

SRC="dist/AmpForge.vst3"
DEST="${VST3_DIR:-$HOME/.vst3}"

if [ ! -d "$SRC" ]; then
    echo "error: '$SRC' not found; run ./scripts/build_bundle.sh first" >&2
    exit 1
fi

mkdir -p "$DEST"
rm -rf "$DEST/AmpForge.vst3"
cp -R "$SRC" "$DEST/"
chmod -R a+rX "$DEST/AmpForge.vst3"

echo "installed $DEST/AmpForge.vst3"
echo "rescan plug-ins in your host if it does not appear immediately."
