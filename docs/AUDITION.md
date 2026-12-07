# Audition evidence

These six 48 kHz/24-bit stereo WAVs are rendered through the real AmpForge
engine (`ampforge tone`, which uses the same `Engine` as the plug-in and the
shared measurement path). Each is one second of the deterministic MIDI-52
diagnostic pluck, the same source and length used by the loudness contract.

**No one listened to these files for this report.** The evidence is measurement
plus an objective spectral snapshot; it does not replace a human listening
pass.

| Class | Preset | File |
| --- | --- | --- |
| Clean | Twin Clean | [01-clean.wav](auditions/01-clean.wav) |
| Crunch | AC30 Chime | [02-crunch.wav](auditions/02-crunch.wav) |
| High gain | Recto Modern | [03-high-gain.wav](auditions/03-high-gain.wav) |
| Fuzz | Stoner Fuzz | [04-fuzz.wav](auditions/04-fuzz.wav) |
| Ambient | Ambient Wash | [05-ambient.wav](auditions/05-ambient.wav) |
| Lo-fi | Lo-Fi Jazz | [06-lo-fi.wav](auditions/06-lo-fi.wav) |

## Contract measurements

`ampforge check --preset <name>` and `ampforge loudness --file <wav>` agree for
every file (the shared path is the only preset renderer). Limiter is the
deepest per-sample gain reduction across the render; 0.0 dB means the limiter
did not act.

| Class | LKFS | True peak | Sample peak | RMS | Crest | Limiter |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Clean | -14.9 | -10.4 dBTP | 0.299 | 0.1291 | 7.3 dB | -3.7 dB |
| Crunch | -14.8 | -11.8 dBTP | 0.254 | 0.1048 | 7.7 dB | -3.7 dB |
| High gain | -12.6 | -6.4 dBTP | 0.427 | 0.1806 | 7.5 dB | -3.4 dB |
| Fuzz | -13.0 | -9.5 dBTP | 0.299 | 0.1767 | 4.6 dB | -3.5 dB |
| Ambient | -15.1 | -8.2 dBTP | 0.389 | 0.1460 | 8.5 dB | -3.7 dB |
| Lo-fi | -14.2 | -9.7 dBTP | 0.324 | 0.1553 | 6.4 dB | -2.8 dB |

All six sit in the standard -15.5..-12.5 LUFS window (the standard window's
upper bound is -12.5; the high-gain patch reads -12.6, just inside it), peak
below 0.7005, and limiter reduction within the -4.0 dB guideline.

## Objective character snapshot

Definitions: **spectral centroid** is the energy-weighted mean frequency of
4096-point Hann-windowed FFT frames (2048-sample hop, mono sum) over the whole
one-second file. **Low-mid balance** is the energy ratio of 60–250 Hz to
250–2000 Hz in dB; positive values mean more low-mid weight.

| Class | Centroid | Low-mid balance | Character snapshot |
| --- | ---: | ---: | --- |
| Clean | 784 Hz | +1.6 dB | Bright, balanced top end with an open low-mid foundation |
| Crunch | 1612 Hz | +0.9 dB | The brightest centroid: AC30 upper-mid jangle and bite |
| High gain | 458 Hz | +6.0 dB | Dense low-mid body with the top end controlled by the cab/mic |
| Fuzz | 199 Hz | +9.9 dB | Dark, thick and fundamental-heavy; fuzz retains the low end |
| Ambient | 206 Hz | +15.1 dB | Very low-mid heavy, wide and diffuse rather than bright |
| Lo-fi | 179 Hz | +20.1 dB | Darkest and most low-mid dominant; rolled-off sampler tone |

## What changed versus pre-loudness calibration

The pre-calibration reference was re-rendered through the same engine with each
preset's original `Output Level` (-2.1 dB) and original `Cab A Level` restored;
only those gain-staging values differ from the committed presets. Comparing the
same spectral analysis:

| Class | Centroid before → after | Low-mid before → after |
| --- | ---: | ---: |
| Clean | 783 → 784 Hz | +1.6 → +1.6 dB |
| Crunch | 1634 → 1612 Hz | +1.0 → +0.9 dB |
| High gain | 458 → 458 Hz | +6.0 → +6.0 dB |
| Fuzz | 199 → 199 Hz | +9.9 → +9.9 dB |
| Ambient | 209 → 206 Hz | +14.8 → +15.1 dB |
| Lo-fi | 179 → 179 Hz | +20.1 → +20.1 dB |

The change is gain staging and limiter headroom, not a tonal redesign: no amp,
tone-stack, drive or effect model was changed for these six patches. The clean,
crunch, high-gain, fuzz and lo-fi snapshots are within 22 Hz and 0.1 dB; the
ambient patch's +0.3 dB low-mid difference is the nonlinear limiter reacting to
the new drive level. The pre-calibration files all peaked at 0.700 and read
-4.3 to -8.3 LUFS; the committed files read -15.1 to -12.6 LUFS, a 4.3–10.5 dB
level decrease toward the shared target. The character measurements confirm
the voicing stayed put.
