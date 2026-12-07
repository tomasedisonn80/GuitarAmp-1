# Architecture

AmpForge is a VST3 plug-in written entirely in Rust with no third-party
crates. This document describes how the pieces fit together, the real-time
rules the code follows, and how to extend the engine.

## Workspace

```
amp-core/   the complete DSP engine (library, no host code)
amp-vst3/   the VST3 module (cdylib + rlib, depends on amp-core)
amp-cli/    the `ampforge` offline renderer (binary, depends on amp-core)
```

`amp-core` is host-agnostic: it renders into two `&mut [f32]` slices and knows
nothing about VST3, files or threads. The same `Engine` powers the plug-in and
the CLI, so an offline render follows exactly the same signal path as a DAW.

## Signal chain

The order below is the order in `amp_core::chain::Engine::process`.

```
in L/R
  │
  ├─ input trim (dB) → phase invert → input high-pass → input low-pass
  ├─ input mode: stereo / mono (L) / mono sum
  │
  ├─ noise gate        sidechain high-pass, threshold, range, attack,
  │                    hold, release
  ├─ wah               Cry Baby / Vox V847 / Fuzz Wah / Bass Wah;
  │                    pedal, auto or envelope mode
  ├─ compressor        VCA / FET / opto / tube; threshold, ratio, attack,
  │                    release, makeup, mix, detector high-pass
  │
  ├─ ══════════ oversampled valve domain (1× / 2× / 4× / 8×) ══════════
  │    one shared up-sampler per channel
  │        drive A → amp A  ─┐
  │        drive B → amp B  ─┤  routing: Single A | Single B |
  │                          │  Series A>B | Parallel A/B
  │    two latency-matched down-samplers
  │
  ├─ cab A / cab B     synthesised IR, mic model, position, distance,
  │                    room, low/high cut, level, pan, phase
  ├─ amp blend         equal-power, optional B phase invert
  │
  ├─ lo-fi             bit depth, sample-rate reduction, jitter, tone, mix
  ├─ modulation        chorus, flanger, phaser, tremolo, rotary, vibrato,
  │                    dimension, Uni-Vibe, ring mod, auto-pan
  ├─ delay             digital, analog, tape, ping-pong, dual, filtered
  ├─ reverb            plate, spring, hall, room, chamber, shimmer
  ├─ EQ                low shelf, mid peak, high shelf, high-pass, low-pass
  ├─ tape              drive, tone, mix
  └─ master            width, mono-below, dry/wet, DC block,
                       causal peak limiter, post-limiter output trim
```

A final pass replaces any non-finite sample with silence and records the block
peak. The engine never lets NaNs escape into the host.

## Module map

| Module | Responsibility |
| --- | --- |
| `amp-core/src/amp.rs` | Valve preamp (up to four cathode-biased stages), model-specific tone stack, phase inverter, push-pull power amp with sag, negative feedback and output transformer; 21 voicings |
| `amp-core/src/cab.rs` | Cabinet/mic/room model and runtime IR synthesis |
| `amp-core/src/drive.rs` | 18 pedal circuits with anti-aliased waveshaping |
| `amp-core/src/modfx.rs` | 10 modulation algorithms, LFO shapes, tempo sync |
| `amp-core/src/timefx.rs` | Six delay engines, feedback, wow/flutter, stereo spread |
| `amp-core/src/reverb.rs` | Plate, spring, hall, room, chamber and shimmer topologies |
| `amp-core/src/creativefx.rs` | Granular pitch shifter, lo-fi crusher and envelope auto-wah |
| `amp-core/src/dynfx.rs` | Gate, four compressor models, tape saturator |
| `amp-core/src/eqfx.rs` | Three-band EQ, HP/LP and four wah models |
| `amp-core/src/master.rs` | Stereo width, mono bass, look-ahead limiter, output trim |
| `amp-core/src/loudness.rs` | BS.1770-style K-weighted integrated loudness and true peak (offline meter) |
| `amp-core/src/preset_metrics.rs` | The single preset render primitive, fixed 512-sample contract measurement, and executable `ContractReport` used by the CLI and quality suite; the CLI and test harness no longer own engine render loops |
| `amp-core/src/dsp/` | Biquads, saturation, oversampling, convolution, WAV I/O, math |
| `amp-core/src/params.rs` | The 173-entry parameter table and conversions |
| `amp-core/src/preset/` | Eight preset banks, 155 factory sounds |
| `amp-vst3/src/abi.rs` | VST3 structs, interface ids, vtable layouts |
| `amp-vst3/src/factory.rs` | `IPluginFactory3`, class ids, module entry points |
| `amp-vst3/src/processor.rs` | `IComponent`, `IAudioProcessor`, unit info, MIDI mapping, connection point |
| `amp-vst3/src/controller.rs` | `IEditController`, program list, MIDI mapping, connection point |
| `amp-vst3/src/shared.rs` | Lock-free parameter block shared by both halves |
| `amp-vst3/src/stream.rs` | Versioned component/controller state |

## Parameter model

Parameters are defined once in a `params!` table in `amp-core/src/params.rs`.
Each entry has a stable id, an identifier, a human name, a plain range, a
default, a group, a curve and a display format. The id is the array index and
**ids are append-only**: new parameters go at the end, presets refer to names
rather than ids, and old sessions keep working.

- **Plain value** — the value the engine uses (`-60..0 dB`, `0..10`, an option
  index, …).
- **Normalized value** — the `0..1` value the host sees.
- **Curves** — linear, logarithmic, boolean (two-state switch) and choice
  (ordered list of names). Choice parameters also carry a step count so the
  host renders a dropdown or stepped control.
- **Formats** — integer, one/two decimals, dB, Hz (auto kHz), ms, percent and
  ratio. The same formatting drives the host's value strings and the CLI's
  `params` output.

`Params` is a fixed-size array of plain values. `set` clamps to the parameter
range; `get` is a plain copy. `to_normalized` / `from_normalized` implement the
inverse mappings, and `parse` accepts an option name or a number so presets stay
readable.

The VST3 controller answers `getParameterInfo` from this table (including unit
strings, default normalized values, step counts and `kCanAutomate` flags) and
answers value formatting through the same `format` function, so the DAW and the
CLI never disagree.

## Presets

A `Preset` is a name, a category, a one-line description and a **sparse** slice
of `(parameter name, value)` pairs. Applying a preset starts from the parameter
defaults and then sets the listed values. Because it is sparse, a preset cannot
silently depend on parameters it does not name, and a new parameter does not
break old presets.

Banks are plain `&[Preset]` arrays in `amp-core/src/preset/bank_*.rs`; the
library concatenates them in browser order. The VST3 program list exposes the
same array, with names and categories, through `IUnitInfo` and
`IProgramListData`.

## Amplifier model

Each amp slot is a complete head, not a waveshaper preset:

1. Input stage with optional bright cap.
2. Up to four gain stages using a triode stage with cathode-bias memory, so
   pick attack and blocking distortion depend on history.
3. A model-specific interactive tone stack.
4. Phase inverter and a push-pull power amp with negative feedback, sag and
   output-transformer bandwidth.
5. Per-model level matching, so switching amps does not jump the mix.

`Amp A` and `Amp B` are independent instances. Routing is applied after the
oversampled domain: Single A, Single B, Series A>B (A feeds B) or Parallel A/B
with an equal-power blend and a phase switch on B.

## Cabinet model

Cabinets are not sampled IR files. `dsp/ir_spec.rs` describes each cabinet as a
set of mechanical modes (box tuning, cone fundamental, surround, cone breakup,
dust cap), a noise excitation amount and on-axis/off-axis roll-off. The engine
renders a short impulse response from that model at run time, applies the
selected microphone's proximity/presence/off-axis response, adds room
reflections, then convolves with a zero-latency direct-form FIR (IRs are at
most 2048 taps). Mic position and distance interpolate continuously between
the modelled positions, which a fixed file-based IR cannot do.

## Effects

- **Drives** — 18 circuits, each with its own clipping topology, tone network
  and character control. The clip stages use first-order antiderivative
  anti-aliasing (ADAA) to keep aliasing down without oversampling the pedals
  separately.
- **Modulation** — chorus, flanger, phaser (2–12 all-pass stages), tremolo,
  rotary, vibrato, dimension, Uni-Vibe, ring modulator and auto-pan. One LFO
  implementation provides sine, triangle, square and random shapes, with
  optional tempo sync, feedback and stereo spread.
- **Delay** — digital, analog (filtered feedback with saturation), tape (wow,
  flutter and head bump), ping-pong, dual (two independent times) and filtered.
  Delay time can be free or synced to host tempo through note divisions.
- **Reverb** — plate, spring, hall, room, chamber and shimmer, each built from
  a different topology (all-pass/delay networks, dispersive spring chains and
  feedback-delay networks) with size, decay, damping, pre-delay, diffusion,
  modulation and width.
- **Dynamics** — a gate with hold and sidechain filtering, four compressor
  topologies (VCA, FET, opto, tube) with program-dependent release, and a tape
  saturator with drive, tone and mix.

## Oversampling

The non-linear valve domain runs at 2×, 4× or 8× the host rate (1× bypasses
it). The oversampler is a polyphase half-band FIR design: each stage keeps only
the branch it needs instead of zero-stuffing and filtering at the full rate.
One up-sampler feeds both amp paths and two down-samplers return them, so both
paths have identical latency. `Engine::latency()` exposes that latency and the
VST3 processor reports it through `getLatencySamples`.

## Master bus

The master path is width → dry/wet → DC blocker → limiter → output trim.

- Width is a mid/side scaling; mono-below removes low-frequency side content
  with a low-pass on the side signal.
- The limiter is strictly causal (zero latency): it estimates inter-sample
  peaks with a Catmull–Rom curve from the current and previous samples and
  applies instant attack with a slow release. Because no decision depends on a
  future sample, the envelope is identical at every host block size.
- The ceiling is a hard guarantee inside the limiter (`-1 dBFS` by default).
- `Output Level` is applied **after** the limiter, smoothed over a few
  milliseconds, so it always changes the delivered level instead of merely
  driving the limiter harder. A final clamp guarantees the output never exceeds
  0 dBFS.

`amp-core::loudness` is a separate offline analysis path, not part of real-time
processing. It implements the ITU-R BS.1770 K-weighting filters from their
analog prototypes at the render sample rate, 400 ms blocks with 100 ms hops,
absolute and relative gating, and a 4× oversampled true-peak estimate. The
factory preset contract, `ampforge check` and the quality suite all use this
meter; see [PRESETS.md](PRESETS.md) for the target and exceptions.

## The VST3 layer

The module implements the VST3 ABI by hand from the public `pluginterfaces`
headers. It does not link the C++ SDK and does not use a bindings crate.

### Entry points and factory

`ModuleEntry`, `ModuleExit`, `InitDll`, `ExitDll` and `GetPluginFactory` are
exported with the platform ABI. The factory implements `IPluginFactory3` and
reports two classes:

| Class | CID (ASCII) | Interfaces |
| --- | --- | --- |
| Audio module | `AmpForgeProc0001` | `IComponent`, `IAudioProcessor`, `IUnitInfo`, `IMidiMapping`, `IConnectionPoint`, `IProcessContextRequirements`, `IAudioPresentationLatency` |
| Controller | `AmpForgeCtrl0001` | `IEditController`, `IUnitInfo`, `IProgramListData`, `IMidiMapping`, `IConnectionPoint` |

Class ids are 16 raw bytes, stored as ASCII in the source and hex-encoded in
`moduleinfo.json`.

### Hand-written COM

Every interface has a `#[repr(C)]` vtable whose first three slots are
`queryInterface`, `addRef` and `release`. An object owns one vtable slot per
interface it implements; `queryInterface` returns the address of that slot, and
a thunk recovers the base object by comparing the incoming vtable pointer
against the known static vtables (`base_of`). This is the standard COM
multiple-inheritance layout without C++ or a macro-heavy bindings generator.

Struct layouts, field offsets and interface ids are asserted in `abi.rs` tests
against the values from the official headers, and the optional C++ harness
loads the real `.so` and exercises the whole host contract (157 checks).

### Processor/controller communication

The two halves may live on different threads and the host may not connect them.
`Shared` holds 173 atomic `f32` values plus a generation counter, the selected
program, tempo, sample rate and reported latency. The audio thread reads the
generation once per block and copies a snapshot only when it changed; there are
no locks and no allocations on the audio thread.

When the host connects the controller and processor through
`IConnectionPoint`, the controller adopts the processor's `Shared` block through
a private interface, so knob moves reach the audio thread directly. If the host
does not connect them, the controller still reports edits with `performEdit`,
and the host echoes them back as automation.

### Processing contract

- One audio input bus and one audio output bus, mono or stereo arrangement.
  No event buses; automation arrives through `ProcessData`.
- `setupProcessing` prepares the engine for the host rate and block size;
  `setActive`/`setProcessing` reset state when appropriate.
- `process` applies the **last point of every parameter queue** before
  rendering the block. This is block-rate automation: sample-accurate
  automation is not implemented, which keeps every DSP module free to update
  coefficients once per block.
- Tempo changes from `ProcessContext` are forwarded to the delay and
  modulation sync code.
- Latency is reported through `getLatencySamples`. When the user changes
  oversampling, the controller asks the host to restart with
  `kLatencyChanged`; a host that automates the oversampling parameter should
  re-query `getLatencySamples`. `IAudioPresentationLatency` is accepted but
  carries no audio-path delay (the value is informational).
- The engine rebuilds its oversampling scratch buffers in `prepare`, so host
  blocks up to 4096 samples are processed in full; the regression test compares
  1, 512, 1024 and 2048-sample renders.
- The tail is reported as infinite, because delay and reverb feedback can ring
  after the input stops.
- `getState`/`setState` stream a versioned chunk (magic `AFST`, version 2)
  containing every parameter and the selected program. Unknown versions are
  rejected safely.

### Editor

There is no custom editor. The controller is a full `IEditController`, so hosts
show their generic parameter UI, program list and automation lanes, and every
one of the 173 parameters is editable there. This is a deliberate choice: the
plug-in stays a small, dependency-free binary and works identically in every
VST3 host. The trade-off is that there is no branded panel, no level meters and
no spectrum display; all sound design happens through the host's parameter
list and the factory programs.

## Real-time rules

- `Engine::prepare` may allocate; call it only from the setup thread.
- `Engine::process` never allocates, locks or panics on valid input.
- `Engine::set_params` copies plain values and never allocates. When a cab's
  model, mic, position or distance changed, it rebuilds that cab's impulse
  response in place from buffers sized in `prepare`; that rebuild is
  allocation-free but heavier than a plain copy, so avoid sweeping cab/mic
  parameters at audio rate.
- The VST3 `process` path performs no allocation and no locking; parameter
  snapshots are copied from atomics.
- Scratch buffers, convolution histories and IR synthesis buffers are sized in
  `prepare` and reused. There are no per-block `Vec` allocations in the audio
  path. Regression tests assert that cab and convolver buffers keep their
  addresses across parameter changes.
- `getLatencySamples` is a pure read of an atomic; it never reconfigures the
  engine or changes parameter state.
- Denormals are flushed in the recursive filters and feedback paths.

## Extending the engine

**A new preset** — add a `preset!` entry to the appropriate bank. Use parameter
names exactly as they appear in `params::PARAM_INFO`; choice parameters take
their option name. Run `cargo test -p amp-core --release`; the preset tests
check that it applies, stays in range and has a unique name.

**A new parameter** — append it to the end of the `params!` table (never
renumber), give it a group and a format, then read it in the relevant module's
`update`. If it is a choice, add the option list to `lists`. Update any test
that asserts `PARAM_COUNT`, and add the control to presets that should use it.

**A new amp voicing** — add the name to `lists::AMP_MODELS`, extend the voicing
table in `amp.rs`, and keep the new entry last so existing option indices and
presets do not move.

**A new effect model** — add the name to the relevant `lists` array, implement
the model in its module, dispatch on the parameter index, and add a unit test
that proves the model is finite and audibly distinct from its neighbours.

## Validation

- `cargo test --release` — engine behaviour, preset integrity, parameter
  conversions, ABI layout and an end-to-end host load.
- `tools/abi_harness.cpp` — optional C++ conformance harness built against the
  official VST3 headers; loads the `.so`, creates the component, processes
  audio, edits parameters, reads/writes state and checks the live controller
  path. It is validation only and is not part of the plug-in binary.
