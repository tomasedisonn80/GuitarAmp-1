#!/usr/bin/env bash
# Build AmpForge and assemble a loadable VST3 bundle under dist/.
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="${1:-release}"
case "$PROFILE" in
    release|debug) ;;
    *) echo "usage: $0 [release|debug]" >&2; exit 2 ;;
esac

if ! command -v cargo >/dev/null 2>&1; then
    echo "error: cargo not found; install Rust from https://rustup.rs" >&2
    exit 1
fi

if [ "$PROFILE" = "debug" ]; then
    cargo build -p amp-vst3
    LIB_DIR="target/debug"
else
    cargo build -p amp-vst3 --release
    LIB_DIR="target/release"
fi

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
[ -n "$VERSION" ] || { echo "error: cannot read workspace version" >&2; exit 1; }

OS="$(uname -s)"
ARCH="$(uname -m)"
BUNDLE="dist/AmpForge.vst3"
CONTENTS="$BUNDLE/Contents"

rm -rf "$BUNDLE"
mkdir -p "$CONTENTS"

case "$OS" in
    Linux)
        case "$ARCH" in
            x86_64)          BIN_DIR="$CONTENTS/x86_64-linux" ;;
            aarch64|arm64)   BIN_DIR="$CONTENTS/aarch64-linux" ;;
            *) echo "error: unsupported Linux architecture '$ARCH'" >&2; exit 1 ;;
        esac
        SRC="$LIB_DIR/libampforge.so"
        DEST="$BIN_DIR/AmpForge.so"
        ;;
    Darwin)
        BIN_DIR="$CONTENTS/MacOS"
        SRC="$LIB_DIR/libampforge.dylib"
        DEST="$BIN_DIR/AmpForge"
        ;;
    MINGW*|MSYS*|CYGWIN*)
        BIN_DIR="$CONTENTS/x86_64-win"
        SRC="$LIB_DIR/ampforge.dll"
        DEST="$BIN_DIR/AmpForge.vst3"
        ;;
    *)
        echo "error: unsupported operating system '$OS'" >&2
        exit 1
        ;;
esac

[ -f "$SRC" ] || { echo "error: expected library '$SRC' was not built" >&2; exit 1; }
mkdir -p "$BIN_DIR"
cp "$SRC" "$DEST"
chmod 755 "$DEST"
if command -v strip >/dev/null 2>&1 && [ "$PROFILE" = "release" ]; then
    strip "$DEST" 2>/dev/null || true
fi

# Metadata read by hosts before they load the module. The class ids are the
# 16-byte ASCII ids from factory.rs, hex encoded.
cat > "$CONTENTS/moduleinfo.json" <<JSON
{
  "Name": "AmpForge",
  "Version": "$VERSION",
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
      "Version": "$VERSION",
      "Sub Categories": ["Fx", "Distortion", "Guitar", "Amplifier"],
      "Class Flags": 2
    },
    {
      "CID": "416D70466F7267654374726C30303031",
      "Category": "Component Controller Class",
      "Name": "AmpForge",
      "Vendor": "AmpForge Audio",
      "Version": "$VERSION",
      "Class Flags": 2
    }
  ]
}
JSON

# The bundle is only useful if the host can resolve the module entry points.
if command -v nm >/dev/null 2>&1 && [[ "$OS" != MINGW* && "$OS" != MSYS* && "$OS" != CYGWIN* ]]; then
    SYMBOLS="$(nm -D --defined-only "$DEST" 2>/dev/null || nm -gU "$DEST" 2>/dev/null || true)"
    REQUIRED="GetPluginFactory ModuleEntry ModuleExit InitDll ExitDll"
    if [ "$OS" = Darwin ]; then
        # macOS hosts look for the bundle entry points instead of ModuleEntry.
        REQUIRED="$REQUIRED bundleEntry bundleExit"
    fi
    for sym in $REQUIRED; do
        if ! printf '%s\n' "$SYMBOLS" | grep -qE "[ _]$sym$"; then
            echo "error: '$DEST' does not export $sym" >&2
            exit 1
        fi
    done
fi

for doc in README.md LICENSE-MIT LICENSE-APACHE; do
    [ -f "$doc" ] && cp "$doc" "$CONTENTS/"
done

SIZE="$(du -h "$DEST" | cut -f1)"
echo "built $BUNDLE ($OS $ARCH, $PROFILE, $SIZE)"
case "$OS" in
    Darwin) echo "install: ./scripts/install_macos.sh" ;;
    *)      echo "install: ./scripts/install_linux.sh" ;;
esac
