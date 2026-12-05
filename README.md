# AmpForge

A complete guitar amplifier and effects plug-in for Linux, Windows and macOS:
a VST3 that runs a tube-amp engine with 21 amp models, 12 cabinets, 18 drive
pedals, 10 modulation units, 6 delays, 6 reverbs, dynamics, EQ, tape and a
mastering stage — **153 parameters, 100% Rust, zero dependencies**.

No C++ SDK, no bindings crate, no external DSP library. The VST3 binary
interface itself is written by hand from the public `pluginterfaces` headers,
and every DSP block — from the noise gate to the plate reverb — is implemented
in this repository.

```
amp-core   the engine: params, DSP primitives, amp/cab/FX modules, presets
amp-vst3   the VST3 module: hand-written COM ABI, factory, processor, controller
amp-cli    offline renderer, preset browser, parameter dump
```

## Build

```bash
cargo build --release          # workspace
./scripts/build_bundle.sh      # -> dist/AmpForge.vst3
cp -r dist/AmpForge.vst3 ~/.vst3/
```

There is nothing to install: the engine has no dependencies and builds with a
stock Rust toolchain (edition 2021, rustc 1.75+).

## Using it

The plug-in exposes every control as an automatable VST3 parameter, plus the
factory programs through the host's program list, so it works in any VST3 host
with no custom editor required. Parameter ids are stable and append-only.

Offline:

```bash
ampforge presets                                  # browse the library
ampforge info "Brown Sound"                       # inspect a preset
ampforge render --preset "Brown Sound" in.wav out.wav
ampforge tone out.wav --note 82 --preset "Doom Stack"   # synthesized pluck
```

## Signal path

```
 input trim / HPF / LPF / phase
   -> noise gate
   -> wah (pedal, auto or envelope)
   -> compressor (VCA / FET / opto / tube)
   -> === oversampled valve domain (1x..8x) ===
        drive A -> amp A -> cab A \
        drive B -> amp B -> cab B / blend, series or parallel
   -> modulation (chorus, flanger, phaser, tremolo, vibrato, rotary, ...)
   -> delay (digital, analog, tape, ping-pong, dual, filtered)
   -> reverb (plate, spring, hall, room, chamber, shimmer)
   -> EQ (4-band + presence/depth)
   -> tape / saturation
   -> master (stereo width, output, look-ahead limiter)
```

Latency is reported exactly (`IAudioProcessor::getLatencySamples`), test
signals come out sample-aligned, and every oversampling factor is
latency-matched so switching quality never shifts the track.

## Amp models

Twin, Deluxe, AC30, Plexi, JTM 45, JCM 800, Silver Jubilee, Dual Rectifier,
Mark V, 5150, Diezel VH4, Orange, Hiwatt, Matchless, Dumble, Bassman, Champ,
SLO, Bogner, Friedman, Fender clean — each with its own preamp voicing, tone
stack, sag and power-amp behaviour. Cabinets are synthesized from a parametric
model (speaker, mic, position, distance, room) instead of sampled IRs, so they
respond to every knob and cost no download.

## Tests

```bash
cargo test --release           # engine + ABI unit tests
tools/abi_harness.cpp          # optional: loads the .so like a real host
```

The ABI harness is the only non-Rust file in the tree; it is a validation tool,
not part of the plug-in, and is built against the official VST3 headers to
prove the hand-written vtables, struct layouts and interface ids are correct.

## Licence

MIT.
