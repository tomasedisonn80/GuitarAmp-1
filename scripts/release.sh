#!/usr/bin/env bash
# Build a distributable AmpForge release archive for the current platform.
#
#   ./scripts/release.sh              run the test suite, build, package
#   ./scripts/release.sh --skip-tests build and package without running tests
#
# Output (under dist/):
#   AmpForge-<version>-<platform>.zip
#   AmpForge-<version>-<platform>.zip.sha256
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd)"

SKIP_TESTS=0
for arg in "$@"; do
    case "$arg" in
        --skip-tests) SKIP_TESTS=1 ;;
        -h|--help)
            sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "error: unknown option '$arg' (try --help)" >&2
            exit 2
            ;;
    esac
done

if ! command -v cargo >/dev/null 2>&1; then
    echo "error: cargo not found; install Rust from https://rustup.rs" >&2
    exit 1
fi

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
[ -n "$VERSION" ] || { echo "error: cannot read workspace version from Cargo.toml" >&2; exit 1; }

OS="$(uname -s)"
ARCH="$(uname -m)"
case "$OS" in
    Linux)
        case "$ARCH" in
            x86_64)        PLATFORM="linux-x86_64" ;;
            aarch64|arm64) PLATFORM="linux-aarch64" ;;
            *) echo "error: unsupported Linux architecture '$ARCH'" >&2; exit 1 ;;
        esac
        ;;
    Darwin)
        case "$ARCH" in
            arm64|aarch64) PLATFORM="macos-arm64" ;;
            x86_64)        PLATFORM="macos-x86_64" ;;
            *) echo "error: unsupported macOS architecture '$ARCH'" >&2; exit 1 ;;
        esac
        ;;
    MINGW*|MSYS*|CYGWIN*)
        PLATFORM="windows-x86_64"
        ;;
    *)
        echo "error: unsupported operating system '$OS'" >&2
        exit 1
        ;;
esac

if [ -d .git ] && [ -n "$(git status --porcelain 2>/dev/null || true)" ]; then
    echo "warning: working tree is dirty; the archive will contain uncommitted changes" >&2
fi

echo "==> AmpForge $VERSION ($PLATFORM)"

if [ "$SKIP_TESTS" -eq 1 ]; then
    echo "==> skipping tests (--skip-tests)"
else
    echo "==> running the release test suite"
    cargo test --release --workspace
fi

echo "==> building the VST3 bundle"
./scripts/build_bundle.sh release

BUNDLE="dist/AmpForge.vst3"
STAGE="dist/AmpForge-${VERSION}-${PLATFORM}"
ZIP="dist/AmpForge-${VERSION}-${PLATFORM}.zip"
SUMS="dist/AmpForge-${VERSION}-${PLATFORM}.zip.sha256"

[ -d "$BUNDLE" ] || { echo "error: '$BUNDLE' was not produced" >&2; exit 1; }

echo "==> staging package contents"
rm -rf "$STAGE" "$ZIP" "$SUMS"
mkdir -p "$STAGE"
cp -R "$BUNDLE" "$STAGE/"
for doc in README.md LICENSE-MIT LICENSE-APACHE; do
    [ -f "$doc" ] && cp "$doc" "$STAGE/"
done

if ! command -v zip >/dev/null 2>&1; then
    echo "error: 'zip' is required to build the release archive" >&2
    exit 1
fi

echo "==> writing $ZIP"
( cd "$STAGE" && zip -qr "$ROOT/$ZIP" . )

echo "==> writing $SUMS"
if command -v sha256sum >/dev/null 2>&1; then
    ( cd dist && sha256sum "$(basename "$ZIP")" > "$(basename "$SUMS")" )
else
    ( cd dist && shasum -a 256 "$(basename "$ZIP")" > "$(basename "$SUMS")" )
fi
( cd dist && cat "$(basename "$SUMS")" )

echo
echo "release ready:"
echo "  $ZIP  ($(du -h "$ZIP" | cut -f1))"
echo "  $SUMS"
echo
echo "next steps:"
echo "  1. verify: (cd dist && sha256sum -c \"$(basename "$SUMS")\")"
echo "  2. tag:    git tag v$VERSION && git push origin v$VERSION"
echo "  3. publish the two files above on the GitHub release page,"
echo "     or let .github/workflows/release.yml do it from the tag."
