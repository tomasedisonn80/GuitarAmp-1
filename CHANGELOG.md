# Changelog

All notable changes to AmpForge are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- BS.1770-style integrated-loudness meter in `amp-core`: K-weighting derived
  from the analog prototypes, 400 ms blocks with 100 ms hops, absolute and
  relative gating, and 4× oversampled true peak. Pure Rust, no new crates.
- `ampforge loudness` measures any factory preset or PCM WAV file; `ampforge
  check` now prints per-preset LKFS and true peak plus the library spread.
- `amp-core::preset_metrics` owns the one engine render primitive and the
  single preset measurement for contract checks, at a documented 512-sample
  block size. `ampforge check`, `ampforge loudness --preset`, `ampforge tone`
  and the quality harness all use it; the old command/test render loops are
  gone.
- Contract failures are tested at both boundaries: the shared `ContractReport`
  rejects out-of-window, over-peak and over-limited fixtures, and the real
  `ampforge check` binary is tested for a non-zero exit and a named value.
- The quiet-exception table in `docs/PRESETS.md` is parsed by a test that
  compares names, declared ranges and fresh measurements with the preset data.
- Six audition WAVs and `docs/AUDITION.md` document clean, crunch, high-gain,
  fuzz, ambient and lo-fi measurements and objective character snapshots.

### Changed

- The 155 factory presets are loudness-calibrated to a −14 LUFS target with a
  ±1.5 LU standard window instead of a peak-only match. The standard bank spans
  2.9 LU; twelve naturally dynamic acoustic and bass patches are declared quiet
  exceptions next to their preset data, with the reasons documented.
- Bass Synth Lead now uses a 50% tape stage to round its filter transients and
  returns to the standard window at −15.3 LUFS, 0.700 peak and −1.1 dB limiter
  reduction.
- `ampforge check` fails on an out-of-window preset, a peak above 0.70, or
  more than −4 dB of limiter gain reduction (0.05 dB measurement tolerance).
  The limiter reading is the deepest gain reduction across every rendered
  sample, not a block-boundary sample, so it cannot hide behind a larger host
  buffer. The quality suite enforces the same contract, including relative
  level between high-gain and clean patches.
- Preset gain staging was corrected where pre-limiter levels were leaning on
  the limiter (Matchless Halo, Surf 1962, Static Prayer, Scratching Post and
  others); amp drive was not changed.
- Documentation now describes the loudness contract, the measurement and the
  exceptions instead of the old peak-only claim; test counts are current.

## [1.0.0] - 2026-12-05

First public release. AmpForge is a complete guitar amplifier and effects
VST3 written from scratch in pure Rust, with no external crates and no C++
SDK linked into the plug-in.

### Fixed

- The edit controller now takes a strong reference to the processor's shared
  parameter block, so hosts that release the processor first cannot leave the
  controller with a dangling pointer.
- `getLatencySamples` is a pure atomic read; it no longer applies parameter
  state or rebuilds cabs while the host queries latency.
- Cab and microphone changes rebuild the impulse response in preallocated
  buffers. Convolution histories and IR synthesis no longer allocate on the
  audio thread.
- Both Expression and Wah CC assignments now drive live parameters (Output
  Level and Wah Position) and are readable by the controller, instead of
  pointing at a dead mapping.
- The declared MSRV is 1.77, matching the language features in use; the
  parameter count is a literal so the crate builds there, and CI tests the
  toolchain.
- The macOS bundle check now recognises Mach-O symbol spellings.
- macOS builds export the required `bundleEntry`/`bundleExit` entry points;
  CI and the release workflow verify them instead of publishing a bundle that
  only exists on disk.
- Session state loaded before `setupProcessing` now reaches the engine, so
  hosts that restore a session before preparing audio keep the saved sound.
- The process context tempo is only used when the host marks it valid.
- `moduleinfo.json` now advertises the same simple-mode class flags and
  sub-categories as the runtime factory.
- Connected controllers keep their parameter mirror and program index in sync
  with the processor's shared block.
- Blocks larger than 512 samples are no longer truncated: `prepare` rebuilds
  every oversampler for the host's real block size. Regression tests compare
  1, 512, 1024 and 2048-sample renders, and the VST3 processor is tested with
  a 2048-sample block.
- Controller `setState`/`setComponentState` now apply values, program and
  tempo to both the live processor block and the local mirror, and `getState`
  reads the live block. Program-data selection updates both indices.
- A disconnect can no longer free the shared block under a concurrent reader;
  adopted blocks are retained for the controller's lifetime.

### Added

- **Signature preset bank**: 12 new factory sounds in the thin categories — five
  funk presets (envelope wah, octave funk, phaser rhythm), three country
  presets (Bakersfield slap, Nashville Klon, pedal-steel vibrato) and four
  lead presets (arena JVM, class-A glass, Mark V fusion, Rockerverb slow burn).
  The library now has 155 presets across 11 categories.
- **"Wah Machine" and friends**: the new presets exercise the envelope wah,
  octave-up pitch voice, dual delay, tape echo and spring/plate reverbs in
  musical combinations rather than as isolated effects.

- **Amplifier engine**: 21 amp voicings (Twin Reverb, Deluxe Reverb, Tweed
  Bassman, Plexi 100, JCM 800, JVM 410, AC30 Top Boost, AC15, Dual Rectifier,
  Mark V, 5150, Rockerverb, Soldano SLO, Dumble ODS, Hiwatt DR103, Bogner XTC,
  Diezel VH4, Friedman BE, Matchless DC30, Jazz Chorus, JTM 45) with four
  channels, five valve families, sag, bias, tightness, bright and boost
  controls, and two independently routable amp slots.
- **Cabinets and microphones**: 12 procedurally synthesised cabinet impulse
  responses and 8 microphone models, with continuous mic position, distance,
  room amount, low/high cut, level, pan and phase. No IR files are needed.
- **Pedals**: 18 drive models with anti-aliased clipping, four wah voicings,
  a noise gate with sidechain high-pass, and a four-model compressor.
- **Modulation, delay and reverb**: 10 modulation units with four LFO shapes
  and tempo sync; 6 delay engines (digital, analog, tape, ping-pong, dual,
  filtered) with ducking, glide and modulation; 6 reverbs (plate, spring,
  hall, room, chamber, shimmer) built on FDN, plate and spring topologies.
- **Tone and mastering**: 3-band EQ with high-pass and low-pass filters, tape
  saturation, stereo width, mono-below filter, dry/wet, a peak limiter with
  inter-sample detection, and a post-limiter output trim.
- **Presets**: 143 factory presets across clean, crunch, rock, metal, funk,
  funk, country, ambient, bass, lead, acoustic and experimental categories,
  all level-matched and auditioned through the offline renderer.
- **Automation**: a fully automatable parameter set covering the whole signal
  chain, grouped as Input, Gate, Wah, Comp, Drive, Amp, Cab, Modulation, Delay,
  Reverb, EQ, Output, Engine and MIDI.
- **VST3 integration**: a hand-written VST3 COM ABI (factory, processor,
  controller, program list, state streams, MIDI mapping) with no `vst3-sys`
  crate and no C++ SDK linked into the binary.
- **Offline tooling**: `ampforge` with preset browsing, parameter inspection,
  WAV rendering, a synthesized test-pluck generator, per-parameter overrides
  and a `check` command that renders the whole preset library and fails on
  clipping, silence or runaway output.
- **Documentation**: architecture, building, preset reference and validation
  notes, plus Linux/macOS installers and a cross-platform bundle builder.
- **Quality gates**: 170+ unit and integration tests, a C++ VST3 host harness
  used for development validation, and CI that tests, builds and verifies the
  bundle's exported entry points on every push.

### Notes

- The plug-in is an insert effect, not an instrument; audio-rate MIDI notes are
  not processed. MIDI CC mapping is provided for host automation.
- Only the Linux x86_64 bundle is exercised in the development environment;
  macOS and Windows layouts are built by the same script and CI matrix.
- The VST3 interface descriptions are used for interoperability only. AmpForge
  is not affiliated with, or endorsed by, any amplifier manufacturer; product
  names in the amp model list are tonal references.

[1.0.0]: https://github.com/tomasedisonn80/GuitarAmp-1/releases/tag/v1.0.0
