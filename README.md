# AmpForge

A complete, from-scratch guitar amplifier and effects plug-in for Linux, macOS
and Windows. AmpForge is a VST3 that runs a valve-amp engine with **21 amp
voicings, 12 cabinets, 18 drive pedals, 10 modulation units, 6 delays, 6
reverbs, a creative rack (pitch, lo-fi, auto-wah), dynamics, EQ, tape and a
mastering stage** — **173 automatable parameters and 155 factory presets**,
all in **pure Rust with zero dependencies**.

No C++ SDK, no bindings crate, no external DSP library, no sampled impulse
responses. The VST3 binary interface is written by hand from the public
`pluginterfaces` headers, and every DSP block — from the noise gate to the
shimmer reverb — is implemented in this repository.

```
amp-core   the engine: parameters, DSP primitives, amp/cab/FX modules, presets
amp-vst3   the VST3 module: hand-written COM ABI, factory, processor, controller
amp-cli    offline renderer, preset browser, parameter dump
```

## What's inside

### Amplifiers

- **21 voicings** with their own preamp gain structure, tone stack, power-amp
  behaviour and level matching: Twin Reverb, Deluxe Reverb, Tweed Bassman,
  Plexi 100, JCM 800, JVM 410, AC30 Top Boost, AC15, Dual Rectifier, Mark V,
  5150, Rockerverb, Soldano SLO, Dumble ODS, Hiwatt DR103, Bogner XTC,
  Diezel VH4, Friedman BE, Matchless DC30, Jazz Chorus and JTM 45.
- **4 channels** (Clean, Crunch, Lead, Ultra), **5 valve families** (6L6, EL34,
  EL84, KT88, 6V6), gain/bass/middle/treble/presence/depth/master, bright
  switch, sag, bias, tightness and input boost.
- **Two independent amp slots** with four routing modes: Single A, Single B,
  Series A>B and Parallel A/B, with blend and phase control.

### Cabinets and microphones

- **12 cabinet models** and **8 microphone models**, two cab slots, continuous
  mic position and distance, room amount, low/high cut, level, pan and phase.
- Impulse responses are **synthesised at run time** from a modal model of the
  speaker, box and cone, then shaped by the microphone transfer function. There
  are no IR files to download, and mic position stays continuously variable.

### Pedals and effects

- **18 drive pedals**: Tube Screamer, SD-1, Klon Centaur, RAT, DS-1, OCD, Tube
  Driver, Fuzz Face, Big Muff, Tone Bender, Super Fuzz, Octavia, HM-2, Metal
  Zone, Treble Booster, Clean Boost, Germanium Fuzz and Timmy — each with
  amount, tone, level, mix and character controls and anti-aliased clipping.
- **10 modulation units**: chorus, flanger, phaser, tremolo, rotary, vibrato,
  dimension, Uni-Vibe, ring modulator and auto-pan, with four LFO shapes,
  tempo sync, feedback and stereo spread.
- **Creative rack**: a granular pitch shifter (semitones, octave up/down,
  detune, grain size), a lo-fi bitcrusher (bit depth, sample-rate reduction,
  jitter, tone) and an envelope-driven auto-wah with low-pass, band-pass and
  high-pass modes.
- **6 delays** (digital, analog, tape, ping-pong, dual and filtered) with tempo
  sync, modulation, tone and stereo width.
- **6 reverbs** (plate, spring, hall, room, chamber and shimmer) with size,
  decay, damping, pre-delay, diffusion, modulation and width.
- Noise gate with sidechain high-pass, four-model compressor (VCA, FET, opto,
  tube), four wah models with pedal/auto/envelope modes, 3-band EQ plus
  high-pass and low-pass, and a tape saturator.
- Master section with stereo width, mono-below filter, dry/wet, a causal peak
  limiter with inter-sample detection, and a post-limiter output trim.

## Requirements

- Rust **1.77 or newer**, edition 2021.
- A VST3 host (any DAW or a VST3 host such as REAPER, Bitwig, Cubase, Studio
  One, Ardour, Carla…).
- Linux x86_64 is the tested build target. The engine, ABI and build script are
  platform-neutral; macOS and Windows bundle layouts are documented in
  [docs/BUILDING.md](docs/BUILDING.md).

## Build and install

```bash
cargo test --release            # engine and ABI tests
./scripts/build_bundle.sh       # -> dist/AmpForge.vst3
./scripts/install_linux.sh      # -> ~/.vst3/AmpForge.vst3
```

Manual install is a copy:

```bash
cp -r dist/AmpForge.vst3 ~/.vst3/
```

On macOS the VST3 folder is `~/Library/Audio/Plug-Ins/VST3/`; on Windows it is
`C:\Program Files\Common Files\VST3\`. The plug-in has no installer, no
background service and no network access.

## Using it in a DAW

Insert AmpForge on a mono or stereo track. It exposes every control as a
standard VST3 parameter, so any host can edit it through its generic panel.
There is no custom GUI: all 173 controls are available, but the look comes
from the host. Parameters are arranged in signal-flow order, with utility
groups last:

`Input → Gate → Wah → Comp → Drive A → Drive B → Amp A → Amp B → Routing →
Cab A → Cab B → Modulation → Delay → Reverb → EQ → Tape → Output → Engine →
MIDI`

The **155 factory presets** are available through the host's program list.
Preset names are unique, and every preset is a sparse set of parameter values,
so loading one never changes anything the host does not know about.

Other host-facing behaviour:

- **Automation** is supported for all 173 parameters. Parameter changes are
  applied at block boundaries (the last point of each host queue). This is
  block-rate automation, not sample-accurate; cab/mic changes rebuild that
  cabinet's convolution state, so avoid automating those at audio rate.
- **Latency** is reported through `IAudioProcessor::getLatencySamples` and
  matches the oversampler exactly. A UI change of oversampling asks the host
  to restart with `kLatencyChanged`; hosts that automate that parameter should
  re-query the latency.
- **Tails** are reported as infinite: delay and reverb feedback can ring after
  the input stops.
- **MIDI mapping** is exposed through `IMidiMapping`: Expression CC (default
  11) controls Output Level, Wah Pedal CC (default 4) controls Wah Position,
  CC7 controls Amp A Gain and CC74 controls Amp A Treble. Both CC assignments
  are editable parameters. Audio-rate MIDI notes are not processed — AmpForge
  is an insert effect, not an instrument.
- **Oversampling** runs the non-linear valve domain at 1×, 2×, 4× or 8× the
  host rate (default 4×). Drop to 2× for lighter CPU use; the latency-matched
  filters keep the track aligned when you switch.

On the 2-core Linux VM used for development the offline renderer processes
48 kHz audio at roughly **4–5× real time** with the default 4× oversampling. A
modern desktop is considerably faster; use the 2× setting on constrained
machines.

## Signal path

```
input trim → phase → input HP/LP
  → pitch (granular shifter, octaves, detune)
  → noise gate (sidechain HP)
  → wah (pedal / auto / envelope) → auto-wah
  → compressor (VCA / FET / opto / tube)
  → ╔══════════ oversampled valve domain (1×..8×) ══════════╗
     drive A → amp A ─┐                    drive B → amp B ─┤
                       └──────── routing / blend ───────────┘
  → ╚══════════════════ down-sample (latency matched) ══════╝
  → cab A / cab B (synthesised IR, mic, room)
  → lo-fi (bits, sample-rate reduction, jitter)
  → modulation → delay → reverb
  → EQ (low shelf, mid peak, high shelf, HP/LP)
  → tape saturator
  → master (width, mono bass, causal peak limiter, output trim)
```

## Command-line tool

`ampforge` renders and inspects the same engine without a DAW:

```bash
cargo run --release -p amp-cli -- presets
cargo run --release -p amp-cli -- presets --category Metal
cargo run --release -p amp-cli -- info "Recto Modern"
cargo run --release -p amp-cli -- tone out.wav --note 82 --seconds 4 --preset "Recto Modern"
cargo run --release -p amp-cli -- render --preset "Recto Modern" in.wav out.wav --gain -3
cargo run --release -p amp-cli -- loudness --preset "Recto Modern"
cargo run --release -p amp-cli -- check
```

`tone` synthesises a Karplus–Strong pluck so you can audition presets with no
input file. `render` reads a PCM WAV and writes 24-bit PCM WAV. Both print the
peak, RMS and real-time factor. `loudness` reports BS.1770-style integrated
LUFS and true peak for any preset or WAV file, and `check` renders the whole
factory bank, prints every preset's LKFS, peak and limiter gain reduction, and
fails if a preset leaves its declared loudness window.

## Project layout

```
amp-core/
  src/amp.rs          valve preamp, tone stack, power amp, 21 voicings
  src/cab.rs          cabinet/mic/room model, runtime IR synthesis
  src/drive.rs        18 pedal circuits with anti-aliased clipping
  src/modfx.rs        chorus, flanger, phaser, tremolo, rotary, …
  src/timefx.rs       six delay engines with tempo sync
  src/reverb.rs       plate, spring, hall, room, chamber, shimmer
  src/creativefx.rs   pitch shifter, lo-fi, auto-wah
  src/dynfx.rs        gate, four compressors, tape saturator
  src/eqfx.rs         3-band EQ plus HP/LP, four wah models
  src/master.rs       width, mono bass, causal peak limiter, output trim
  src/loudness.rs     BS.1770 K-weighted integrated loudness and true peak
  src/dsp/            filters, saturation, oversampling, convolution, WAV
  src/preset/         eight preset banks, 155 sounds
amp-vst3/
  src/abi.rs          hand-written VST3 structs, IIDs and vtables
  src/processor.rs    IComponent + IAudioProcessor + unit info + MIDI mapping
  src/controller.rs   IEditController + program list + connection point
  src/factory.rs      IPluginFactory3, class ids, module entry points
  src/stream.rs       versioned component/controller state
amp-cli/src/main.rs   offline renderer and preset browser
tools/abi_harness.cpp  optional ABI conformance harness (validation only)
scripts/              bundle builder and installers
docs/                 architecture, preset catalogue, build guide
```

## Tests and validation

```bash
cargo test --release
```

The workspace suite currently runs **250 tests** — 188 engine unit tests, 11
engine integration tests, 9 audio-quality measurements, 3 CLI contract tests
and 39 VST3/ABI tests — covering DSP behaviour, the full chain at several
sample rates and block sizes, aliasing and harmonic integrity, the shared
preset loudness contract, executable failure diagnostics, parameter
automation, bus layouts, state round-trips, live controller→processor edits
and a complete host load.

The additional C++ harness loads the built `.so` exactly as a host does and
checks the ABI against the official VST3 headers. It is a development
validation tool, **not part of the plug-in** (the plug-in itself contains no
C++). With the VST3 SDK headers available:

```bash
g++ -std=c++17 -O2 -I"$VST3_SDK" tools/abi_harness.cpp -o /tmp/abi_harness -ldl
/tmp/abi_harness dist/AmpForge.vst3/Contents/x86_64-linux/AmpForge.so
# 157 passed, 0 failed
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design,
[docs/PRESETS.md](docs/PRESETS.md) for the full preset catalogue and
[docs/BUILDING.md](docs/BUILDING.md) for packaging and release steps.

## Design principles

- **From scratch.** Every filter, oscillator, valve stage, delay line and
  reverb topology is implemented here. No copied DSP, no generated wavetables,
  no sampled content.
- **No dependencies.** The workspace has no third-party crates at all. The
  VST3 ABI is transcribed by hand and verified against the real headers, not
  linked through a binding.
- **Real-time first.** `prepare` may allocate; `process` never allocates,
  locks or panics. Parameters travel through a lock-free shared block and the
  audio thread reads one coherent snapshot per block.
- **One engine, two front ends.** The VST3 and the CLI drive the same
  `amp-core::Engine`, so an offline render is the same signal path the DAW
  hears.
- **Level-consistent factory bank.** All 155 presets are measured with a
  BS.1770-style K-weighted loudness meter. 142 sit inside a 3 LU window around
  a −14 LUFS target; 12 naturally dynamic acoustic and bass patches are
  documented exceptions rather than accidental level mismatches.

## Limitations

- No custom graphical editor: the plug-in relies on the host's generic
  parameter panel.
- VST3 only. There is no AU, AAX, CLAP or standalone application.
- Cabinets are synthesised; loading external IR files is not implemented.
- The build script assembles Linux, macOS and Windows bundle layouts, but only
  the Linux build is exercised in this repository's test environment.
- Preset loudness is normalised to a −14 LUFS integrated target with a
  ±1.5 LU window and a 0.70 sample-peak ceiling. Twelve acoustic and bass
  patches are deliberately quieter exceptions, documented in
  [docs/PRESETS.md](docs/PRESETS.md); clean/ambient sounds sit toward the lower
  edge of the window while high-gain and lead sounds sit toward the upper edge.
- Presets are local factory programs; there is no cloud sync or preset store.

## Licence

Dual-licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

VST3 is a trademark of Steinberg Media Technologies GmbH. This project
implements the public VST3 interface for compatibility and is not affiliated
with, endorsed by or sponsored by Steinberg. Amplifier and pedal names are used
only to describe modelled voicings; all product names remain the property of
their respective owners.
