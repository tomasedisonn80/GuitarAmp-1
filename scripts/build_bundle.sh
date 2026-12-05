#!/usr/bin/env bash
# Build AmpForge and assemble a loadable VST3 bundle under dist/.
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="${1:-release}"
OUT="dist/AmpForge.vst3/Contents/x86_64-linux"
ARCH="$(uname -m)"

if [ "$PROFILE" = "debug" ]; then
    cargo build -p amp-vst3
    SRC="target/debug/libampforge.so"
else
    cargo build -p amp-vst3 --release
    SRC="target/release/libampforge.so"
fi

mkdir -p "$OUT"
cp "$SRC" "$OUT/AmpForge.so"
strip "$OUT/AmpForge.so" 2>/dev/null || true

# Optional metadata some hosts read before dlopen. CIDs are the ASCII class ids
# of the processor and controller, hex encoded.
cat > "dist/AmpForge.vst3/Contents/moduleinfo.json" <<'JSON'
{
  "Name": "AmpForge",
  "Version": "1.0.0",
  "Factory Info": {
    "Vendor": "AmpForge Audio",
    "URL": "https://ampforge.audio",
    "E-Mail": "hello@ampforge.audio"
  },
  "Classes": [
    {
      "CID": "416D70466F72676550726F6330303031",
      "Category": "Audio Module Class",
      "Name": "AmpForge",
      "Vendor": "AmpForge Audio",
      "Version": "1.0.0",
      "Sub Categories": ["Fx", "Distortion", "Guitar", "Amplifier"],
      "Class Flags": 2
    },
    {
      "CID": "416D70466F7267654374726C30303031",
      "Category": "Component Controller Class",
      "Name": "AmpForge",
      "Vendor": "AmpForge Audio",
      "Version": "1.0.0",
      "Class Flags": 2
    }
  ]
}
JSON

SIZE="$(du -h "$OUT/AmpForge.so" | cut -f1)"
echo "built dist/AmpForge.vst3 ($ARCH, $PROFILE, $SIZE)"
echo "install: cp -r dist/AmpForge.vst3 ~/.vst3/"
