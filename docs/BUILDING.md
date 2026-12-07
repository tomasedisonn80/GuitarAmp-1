# Building and packaging AmpForge

## Prerequisites

- Rust 1.77 or newer (edition 2021). Install from <https://rustup.rs>.
- Linux: a normal build toolchain (`cc`, `binutils` for `strip`/`nm`).
- macOS: Xcode command-line tools.
- Windows: the MSVC Rust toolchain and Visual Studio Build Tools.
- Optional: the official VST3 SDK headers (`pluginterfaces/`) if you want to
  run the C++ ABI harness. They are **not** needed to build the plug-in.

The workspace has no third-party crates, so `cargo build` needs no network
access once the toolchain is installed.

## Build

```bash
cargo build --release
cargo test --release
```

The release profile uses thin LTO, four codegen units, `panic = "abort"` and
stripped debug info. The VST3 library is `target/release/libampforge.so` on
Linux, `libampforge.dylib` on macOS and `ampforge.dll` on Windows.

## Assemble the VST3 bundle

```bash
./scripts/build_bundle.sh          # release (default)
./scripts/build_bundle.sh debug    # debug build, for ABI debugging
```

The script:

1. builds `amp-vst3` in the requested profile;
2. creates the platform bundle layout under `dist/AmpForge.vst3`;
3. writes `Contents/moduleinfo.json` (factory info, both class ids, categories);
4. verifies the exported entry points with `nm -D`;
5. copies `README.md` and the licence files into the bundle;
6. prints the install command.

Result on Linux:

```
dist/AmpForge.vst3/
  Contents/
    moduleinfo.json
    x86_64-linux/
      AmpForge.so
    README.md
    LICENSE-MIT
    LICENSE-APACHE
```

The script also assembles the standard macOS (`Contents/MacOS/AmpForge`) and
Windows (`Contents/x86_64-win/AmpForge.vst3`) layouts when run on those
platforms. Only the Linux layout is exercised in this repository's test
environment.

### Manual assembly

If you prefer to do it by hand on Linux:

```bash
cargo build --release -p amp-vst3
mkdir -p dist/AmpForge.vst3/Contents/x86_64-linux
cp target/release/libampforge.so dist/AmpForge.vst3/Contents/x86_64-linux/AmpForge.so
# moduleinfo.json goes in Contents/
```

On macOS the binary is `Contents/MacOS/AmpForge` (no extension). On Windows it
is `Contents/x86_64-win/AmpForge.vst3` (keep the `.vst3` extension on the DLL).

## Install

### Linux

```bash
./scripts/install_linux.sh
# or: cp -r dist/AmpForge.vst3 ~/.vst3/
```

The default user VST3 folder is `~/.vst3`. To install for every user, copy the
bundle to `/usr/local/lib/vst3` (or your distribution's VST3 path). The folder
must be readable by the host; the `.so` must be executable.

### macOS

```bash
./scripts/install_macos.sh
# or: cp -r dist/AmpForge.vst3 ~/Library/Audio/Plug-Ins/VST3/
```

The bundle binary must be executable. If you distribute the plug-in, sign it
with your Developer ID and notarise it; Gatekeeper refuses unsigned plug-ins on
recent macOS versions. AmpForge does not ship signing identities.

### Windows

Copy `AmpForge.vst3` (the bundle directory) to:

```
C:\Program Files\Common Files\VST3\
```

Most hosts scan that folder automatically. A per-user install is also possible
if the host supports it. There is no installer or registry entry.

## Validating the ABI with a real host contract

The optional C++ harness is a development tool; the plug-in itself is 100%
Rust. It needs the official VST3 headers. With `VST3_SDK` pointing at a
directory containing `pluginterfaces/`:

```bash
mkdir -p /tmp/abi
g++ -std=c++17 -O2 -I"$VST3_SDK" tools/abi_harness.cpp -o /tmp/abi/abi_harness -ldl
/tmp/abi/abi_harness dist/AmpForge.vst3/Contents/x86_64-linux/AmpForge.so
```

Expected output ends with:

```
157 passed, 0 failed
```

The harness checks the factory, class ids, interface queries, bus layouts,
setup/activate lifecycle, audio processing, parameter info and automation,
programs, state round-trip and live controller→processor edits.

## Tests

```bash
cargo test --release
```

- `amp-core`: 189 unit tests, 10 integration tests and 9 audio-quality
  measurements covering oscillators, filters, amplifiers, cabinets, drives,
  modulation, delays, reverbs, creative effects, EQ, dynamics, master bus,
  parameters, presets, WAV I/O, the whole chain at several sample rates and
  block sizes, aliasing, harmonic integrity, automation clicks, BS.1770
  loudness metering, the shared preset render/measure owner, block-size
  invariance and the documented exception table.
- `amp-cli`: 3 contract tests that run the real binary and prove a non-zero
  exit plus a diagnostic naming the measured value for out-of-window,
  over-peak and over-limited fixtures.
- `amp-vst3`: 39 tests covering ABI sizes and offsets, interface ids, factory
  creation, bus/arrangement queries, parameter strings, processing, state and
  a complete host load.

## CPU and latency

- Default oversampling is 4× (`Engine` → `Oversampling`), which is where the
  valve domain sounds best. 2× roughly halves the valve-domain cost; 8× is for
  offline or very fast machines.
- The cabinet convolver is a zero-latency direct-form FIR with at most 2048
  taps (high sample rates use up to 2044), so cabinets add no delay.
- The limiter looks ahead inside the current block, so it adds no latency.
- The only reported latency is the oversampler's, which the host compensates
  automatically. `ampforge tone` prints the render time; on the development VM
  it runs at about 4–5× real time at 48 kHz with 4× oversampling.

## Troubleshooting

**Host does not see the plug-in**

- Confirm the bundle directory ends in `.vst3` and contains
  `Contents/x86_64-linux/AmpForge.so` (Linux) or the macOS/Windows equivalent.
- Check the architecture matches the host (x86_64 vs arm64).
- Ensure the `.so` is executable and not blocked by SELinux/AppArmor.
- Rescan the plug-in folder; some hosts cache failed scans until restarted.
- Run the ABI harness; if it fails, the bundle is malformed.

**No sound**

- Check `Input Mode` (mono L vs stereo), the gate threshold, and `Output
  Level`. The master limiter is on by default with a −1 dBFS ceiling.
- Confirm the host is sending audio to the insert, not to a sidechain.
- A preset with `Amp A` off and a low `Cab A Level` can be nearly silent by
  design; load a factory preset to reset the whole state.

**Sound is distorted or too loud**

- Lower `Amp A Gain` and `Drive A Amount`, then raise `Amp A Master`.
- `Output Level` is post-limiter; it always changes the delivered level.
- Check `Input Trim`; hot pickups into a boosted amp can pin the limiter.

**Clicks when changing presets or oversampling**

- Presets are applied atomically between blocks; hosts that send a full
  parameter sweep instead of a program change can still zipper. Automate
  `Output Level` rather than loading presets mid-note.
- Changing oversampling changes reported latency; the host must re-compensate.

**Denormals / CPU spikes**

- Recursive filters flush denormals; if a host reports spikes, check for a
  very high `Reverb Decay` with the limiter off and `8×` oversampling.

## Release checklist

1. `cargo test --release` — 249 tests pass and one model-level tuning report is intentionally ignored.
2. `./scripts/build_bundle.sh` — bundle builds, exports verified.
3. `/tmp/abi/abi_harness dist/.../AmpForge.so` — 157 checks pass.
4. `cargo run --release -p amp-cli -- tone /tmp/check.wav --preset "Recto Modern"`
   — finite output, peak below 0 dBFS.
5. Check `dist/AmpForge.vst3/Contents/moduleinfo.json` version and class ids.
6. Load the bundle in at least one real host: scan, insert, play, automate a
   parameter, save and reopen the session, switch programs.
7. Update the workspace version in `Cargo.toml` and `VERSION` in
   `amp-vst3/src/factory.rs` together; the bundle script reads the version from
   `Cargo.toml` when it writes `moduleinfo.json`.
