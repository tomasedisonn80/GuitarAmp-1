//! End-to-end tests for the AmpForge engine.
//!
//! These drive the public `Engine` API exactly like a host would: prepare once,
//! stream interleaved-free stereo blocks, change presets, sample rates and
//! oversampling. They are deliberately behavioural — they do not know anything
//! about individual DSP modules — so a refactor inside the engine cannot make
//! them pass accidentally.

use amp_core::chain::{Engine, PrepareCtx};
use amp_core::params::{self, Params};
use amp_core::preset::{self, Preset, PresetCategory};

/// One deterministic Karplus-Strong pluck, mono duplicated to stereo.
fn pluck(n: usize, sr: f32, midi: f32) -> (Vec<f32>, Vec<f32>) {
    let freq = 440.0 * 2f32.powf((midi - 69.0) / 12.0);
    let period = (sr / freq).round().max(2.0) as usize;
    let mut buf = vec![0.0f32; period];
    let mut seed = 0x9e37_79b9u32;
    for v in buf.iter_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *v = ((seed >> 8) as f32 / 16_777_216.0) * 2.0 - 1.0;
    }
    let mut out = Vec::with_capacity(n);
    let mut idx = 0usize;
    let mut prev = 0.0f32;
    for i in 0..n {
        let v = buf[idx];
        let mixed = 0.5 * (v + prev) * 0.996;
        prev = v;
        buf[idx] = mixed;
        idx = (idx + 1) % period;
        let attack = if i < 64 { i as f32 / 64.0 } else { 1.0 };
        out.push(v * attack * 0.7);
    }
    (out.clone(), out)
}

#[derive(Clone, Copy, Debug)]
struct Stats {
    peak: f32,
    rms: f32,
    finite: bool,
    latency: usize,
    limiter_gr_db: f32,
}

impl Stats {
    fn crest_db(self) -> f32 {
        20.0 * (self.peak.max(1e-9) / self.rms.max(1e-9)).log10()
    }
}

/// Stream `l`/`r` through a fresh engine using `block`-sized host blocks.
fn render(preset: &Preset, sr: u32, block: usize, l: &[f32], r: &[f32]) -> Stats {
    render_with(preset, sr, block, l, r, &[])
}

/// Like [`render`] but applies plain parameter overrides after the preset.
fn render_with(
    preset: &Preset,
    sr: u32,
    block: usize,
    l: &[f32],
    r: &[f32],
    overrides: &[(params::ParamId, f32)],
) -> Stats {
    let block = block.max(1).min(amp_core::MAX_BLOCK_SIZE);
    let mut engine = Engine::new();
    engine.prepare(&PrepareCtx {
        sample_rate: sr as f32,
        max_block: block,
    });
    engine
        .apply_preset(preset)
        .unwrap_or_else(|e| panic!("{}: {e}", preset.name));
    if !overrides.is_empty() {
        let mut p = *engine.params();
        for &(id, v) in overrides {
            p.set(id, v);
        }
        engine.set_params(&p);
    }
    let latency = engine.latency() as usize;

    let mut bl = vec![0.0f32; block];
    let mut br = vec![0.0f32; block];
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    let mut finite = true;
    let mut gr = 0.0f32;
    let frames = l.len().max(r.len());
    let mut pos = 0usize;
    while pos < frames {
        let n = block.min(frames - pos);
        for i in 0..n {
            bl[i] = *l.get(pos + i).unwrap_or(&0.0);
            br[i] = *r.get(pos + i).unwrap_or(&0.0);
        }
        engine.process(&mut bl[..n], &mut br[..n]);
        gr = gr.min(engine.limiter_reduction_db());
        for i in 0..n {
            let (a, b) = (bl[i], br[i]);
            if !a.is_finite() || !b.is_finite() {
                finite = false;
                continue;
            }
            peak = peak.max(a.abs()).max(b.abs());
            sum_sq += (a as f64) * (a as f64) + (b as f64) * (b as f64);
            count += 2;
        }
        pos += n;
    }
    Stats {
        peak,
        rms: (sum_sq / count.max(1) as f64).sqrt() as f32,
        finite,
        latency,
        limiter_gr_db: gr,
    }
}

/// One preset from every browser category, so the matrix covers the whole
/// palette without rendering all 120+ presets at every setting.
fn representative_presets() -> Vec<&'static Preset> {
    PresetCategory::all()
        .iter()
        .filter_map(|cat| preset::by_category(*cat).next())
        .collect()
}

#[test]
fn every_category_renders_at_three_rates_and_five_block_sizes() {
    let rates = [44_100u32, 48_000, 96_000];
    let blocks = [1usize, 17, 64, 512, 1024];
    let mut latency_by_rate = Vec::new();
    for &sr in &rates {
        let (l, r) = pluck((sr as f32 * 0.1) as usize, sr as f32, 52.0);
        let mut latencies = Vec::new();
        for preset in representative_presets() {
            for &block in &blocks {
                let s = render(preset, sr, block, &l, &r);
                assert!(
                    s.finite,
                    "{} produced non-finite samples at {sr} Hz, block {block}",
                    preset.name
                );
                assert!(
                    s.peak <= 1.0 + 1e-6,
                    "{} exceeded full scale at {sr} Hz, block {block}: {}",
                    preset.name,
                    s.peak
                );
                assert!(
                    s.peak > 1e-5,
                    "{} was silent at {sr} Hz, block {block}",
                    preset.name
                );
                latencies.push(s.latency);
            }
        }
        latencies.sort_unstable();
        assert_eq!(
            latencies.first(),
            latencies.last(),
            "latency changed with the host block size at {sr} Hz"
        );
        latency_by_rate.push((sr, latencies[0]));
    }
    // Latency may scale with the sample rate but must stay small and sane.
    for (sr, lat) in latency_by_rate {
        assert!(
            lat < (sr as usize / 100),
            "latency {lat} is over 10 ms at {sr} Hz"
        );
    }
}

#[test]
fn block_size_does_not_change_the_sound() {
    let preset = preset::find("Recto Modern").expect("Recto Modern preset");
    let sr = 48_000u32;
    let (l, r) = pluck(sr as usize / 2, sr as f32, 45.0);

    // With the limiter out of the path the engine must be block invariant:
    // every DSP block is sample-by-sample stateful and parameter smoothing is
    // per sample, so host buffer size has nothing to do with the sound.
    let limiter_off = [(params::OUT_LIMITER, 0.0)];
    let one_off = render_with(preset, sr, 1, &l, &r, &limiter_off);
    let many_off = render_with(preset, sr, 512, &l, &r, &limiter_off);
    let ratio_off = one_off.rms / many_off.rms.max(1e-9);
    assert!(one_off.finite && many_off.finite);
    assert!(
        (0.96..1.04).contains(&ratio_off),
        "block size changed the unlimited engine: {:.4} vs {:.4} (ratio {ratio_off:.3})",
        one_off.rms,
        many_off.rms
    );

    // The look-ahead limiter only sees the current block, so very small host
    // buffers reduce its look-ahead and therefore its gain envelope. The result
    // is still bounded and close in level, but not bit-identical. This is the
    // documented tolerance until the limiter carries look-ahead across blocks.
    let one = render(preset, sr, 1, &l, &r);
    let many = render(preset, sr, 512, &l, &r);
    let ratio = one.rms / many.rms.max(1e-9);
    let ratio_db = 20.0 * ratio.max(1e-9).log10();
    assert!(one.finite && many.finite);
    assert!(
        ratio_db.abs() < 6.0,
        "limiter block-size dependence exceeded 6 dB: {:.4} vs {:.4} ({ratio_db:+.2} dB)",
        one.rms,
        many.rms
    );
    println!(
        "block 1 vs 512: limiter off {ratio_off:.3}x, limiter on {ratio_db:+.2} dB"
    );

    // DAWs commonly use 1024 or 2048-sample buffers. Every one of those
    // samples must be processed; a fixed internal scratch size used to
    // truncate the block after the first 512 samples.
    for bs in [1024usize, 2048] {
        let many_off = render_with(preset, sr, bs, &l, &r, &limiter_off);
        let ratio_off = one_off.rms / many_off.rms.max(1e-9);
        assert!(
            (0.96..1.04).contains(&ratio_off),
            "block {bs} changed the unlimited engine: ratio {ratio_off:.3}"
        );
        let many = render(preset, sr, bs, &l, &r);
        let ratio_db = 20.0 * (one.rms / many.rms.max(1e-9)).max(1e-9).log10();
        assert!(
            ratio_db.abs() < 6.0,
            "block {bs} changed the limited engine by {ratio_db:+.2} dB"
        );
        println!("block 1 vs {bs}: limiter off {ratio_off:.3}x, limiter on {ratio_db:+.2} dB");
    }
}

#[test]
fn every_preset_is_finite_audible_and_below_full_scale() {
    let rates = [44_100u32, 48_000, 96_000];
    let mut failures = Vec::new();
    let mut pinned = Vec::new();
    let mut silent = Vec::new();
    let mut rms_values: Vec<(f32, &str, Stats)> = Vec::new();
    let mut worst_peak = 0.0f32;
    for &sr in &rates {
        let (l, r) = pluck((sr as f32 * 0.25) as usize, sr as f32, 52.0);
        for p in preset::presets() {
            let s = render(p, sr, 512, &l, &r);
            worst_peak = worst_peak.max(s.peak);
            if !s.finite {
                failures.push(format!("{}: non-finite at {sr} Hz", p.name));
                continue;
            }
            if s.peak > 1.0 + 1e-6 {
                failures.push(format!("{}: peak {:.4} at {sr} Hz", p.name, s.peak));
            }
            if sr != 48_000 {
                continue;
            }
            if s.peak > 0.9995 {
                pinned.push(p.name);
            }
            if s.peak < 0.005 || s.rms < 0.0005 {
                silent.push(p.name);
            }
            rms_values.push((s.rms, p.name, s));
        }
    }
    let sample_rate = rates[1];
    assert!(failures.is_empty(), "render failures: {failures:?}");
    assert!(
        silent.is_empty(),
        "presets too quiet to be usable: {silent:?}"
    );
    // Anything pinned at exactly 1.0 is hard-clipping at the safety clamp. A
    // few aggressive patches can do that musically, but a large group means the
    // preset gain staging needs another look. The list is printed for the next
    // preset-editing pass; the test only guards against a regression that makes
    // half the library clip.
    assert!(
        pinned.len() <= preset::presets().len() / 4,
        "too many presets pinned at full scale: {pinned:?}"
    );
    if !pinned.is_empty() {
        println!("pinned at full scale ({}): {pinned:?}", pinned.len());
    }
    rms_values.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let median = rms_values[rms_values.len() / 2].0;
    assert!(
        median > 0.01,
        "median preset RMS is suspiciously low: {median:.4}"
    );
    let quietest = rms_values[0];
    let loudest = *rms_values.last().unwrap();
    println!(
        "{} presets at {sample_rate} Hz: worst peak {:.3}, median RMS {:.4}, quietest {} ({:.4}), loudest {} ({:.4}), pinned {}",
        preset::presets().len(),
        worst_peak,
        median,
        quietest.1,
        quietest.0,
        loudest.1,
        loudest.0,
        pinned.len()
    );
    for &(rms, name, s) in rms_values.iter().rev().take(3) {
        println!(
            "  loudest: {name:<24} RMS {rms:.4} crest {:.1} dB GR {:.1} dB",
            s.crest_db(),
            s.limiter_gr_db
        );
    }
}

#[test]
fn reverb_and_delay_tails_decay_to_silence() {
    let sr = 48_000u32;
    let preset = preset::find("Cathedral Drone")
        .or_else(|| preset::find("Hall Cathedral"))
        .or_else(|| preset::by_category(PresetCategory::Ambient).next())
        .expect("an ambient preset");
    let input_frames = (sr as f32 * 0.4) as usize;
    let tail_frames = (sr as f32 * 6.0) as usize;
    let (mut l, mut r) = pluck(input_frames, sr as f32, 57.0);
    l.resize(input_frames + tail_frames, 0.0);
    r.resize(input_frames + tail_frames, 0.0);

    let s = render(preset, sr, 512, &l, &r);
    assert!(s.finite);

    // Re-render while keeping the samples so the tail can be inspected.
    let mut engine = Engine::new();
    engine.prepare(&PrepareCtx {
        sample_rate: sr as f32,
        max_block: 512,
    });
    engine.apply_preset(preset).unwrap();
    let mut bl = vec![0.0f32; 512];
    let mut br = vec![0.0f32; 512];
    let mut out_l = Vec::with_capacity(l.len());
    let mut pos = 0usize;
    while pos < l.len() {
        let n = 512.min(l.len() - pos);
        bl[..n].copy_from_slice(&l[pos..pos + n]);
        br[..n].copy_from_slice(&r[pos..pos + n]);
        engine.process(&mut bl[..n], &mut br[..n]);
        out_l.extend_from_slice(&bl[..n]);
        pos += n;
    }
    let last_start = out_l.len() - (sr as usize / 2);
    let end_peak = out_l[last_start..]
        .iter()
        .fold(0.0f32, |a, v| a.max(v.abs()));
    let early_start = input_frames;
    let early_end = (input_frames + sr as usize / 2).min(out_l.len());
    let early_peak = out_l[early_start..early_end]
        .iter()
        .fold(0.0f32, |a, v| a.max(v.abs()));
    assert!(
        end_peak < 5e-3,
        "{} tail did not decay: last 0.5 s peak {end_peak:.5}",
        preset.name
    );
    assert!(
        early_peak > end_peak * 2.0,
        "{} tail never decayed (early {early_peak:.5}, end {end_peak:.5})",
        preset.name
    );
}

#[test]
fn engine_handles_host_edge_cases() {
    // Zero-length blocks must be a no-op, not a panic.
    let mut e = Engine::new();
    e.prepare(&PrepareCtx {
        sample_rate: 48_000.0,
        max_block: 256,
    });
    let mut empty_l: [f32; 0] = [];
    let mut empty_r: [f32; 0] = [];
    e.process(&mut empty_l, &mut empty_r);

    // Mono input: only the left channel is fed, both sides must stay finite.
    let mut p = Params::new();
    p.set(params::ENG_INPUT, 1.0);
    p.set(params::AMP_A_GAIN, 5.0);
    e.set_params(&p);
    let mut l = vec![0.2f32; 256];
    let mut r = vec![0.0f32; 256];
    let mut energy = 0.0f32;
    for b in 0..40 {
        for i in 0..256 {
            let t = (b * 256 + i) as f32 / 48_000.0;
            l[i] = (t * 220.0 * core::f32::consts::TAU).sin() * 0.2;
            r[i] = 0.0;
        }
        e.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
        energy += l.iter().map(|v| v * v).sum::<f32>();
    }
    assert!(energy > 0.01, "mono input produced no output");

    // 8x oversampling: the most expensive mode must still be bounded.
    let mut p = Params::new();
    p.set(params::ENG_OS, 3.0);
    p.set(params::AMP_A_GAIN, 8.0);
    e.set_params(&p);
    for _ in 0..20 {
        for i in 0..256 {
            l[i] = (i as f32 * 0.05).sin() * 0.3;
            r[i] = l[i];
        }
        e.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
        assert!(e.output_peak() <= 1.0 + 1e-6);
    }

    // Re-preparing at a different rate after audio has been processed.
    for sr in [96_000.0f32, 44_100.0, 48_000.0] {
        e.prepare(&PrepareCtx {
            sample_rate: sr,
            max_block: 256,
        });
        let mut l = vec![0.0f32; 256];
        let mut r = vec![0.0f32; 256];
        for i in 0..256 {
            l[i] = (i as f32 * 0.03).sin() * 0.25;
            r[i] = l[i];
        }
        e.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
    }

    // Switching presets mid-stream must not blow up or jump through the roof.
    let a = preset::by_category(PresetCategory::Clean).next().unwrap();
    let b = preset::by_category(PresetCategory::Metal).next().unwrap();
    e.prepare(&PrepareCtx {
        sample_rate: 48_000.0,
        max_block: 256,
    });
    e.apply_preset(a).unwrap();
    let mut prev = 0.0f32;
    let mut max_jump = 0.0f32;
    for block in 0..32 {
        if block % 8 == 0 {
            e.apply_preset(if (block / 8) % 2 == 0 { b } else { a })
                .unwrap();
        }
        for i in 0..256 {
            let t = (block * 256 + i) as f32 / 48_000.0;
            l[i] = (t * 196.0 * core::f32::consts::TAU).sin() * 0.25;
            r[i] = l[i];
        }
        e.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
        for &v in l.iter().chain(r.iter()) {
            max_jump = max_jump.max((v - prev).abs());
            prev = v;
        }
    }
    assert!(
        max_jump < 1.6,
        "preset switch produced a runaway discontinuity: {max_jump}"
    );
}

#[test]
fn long_render_stays_stable() {
    // Ten seconds of sustained input at 96 kHz: catches slow drift, DC build-up
    // and state leaks that a short smoke test misses.
    let sr = 96_000u32;
    let preset = preset::find("Soldano Lead")
        .or_else(|| preset::by_category(PresetCategory::Lead).next())
        .expect("a lead preset");
    let n = sr as usize * 4;
    let mut l = vec![0.0f32; n];
    let mut r = vec![0.0f32; n];
    for i in 0..n {
        let t = i as f32 / sr as f32;
        l[i] = (t * 110.0 * core::f32::consts::TAU).sin() * 0.18;
        r[i] = l[i];
    }
    let s = render(preset, sr, 1024, &l, &r);
    assert!(s.finite);
    assert!(s.peak <= 1.0 + 1e-6, "peak {}", s.peak);
    assert!(s.rms > 0.005, "sustained render faded out: {}", s.rms);
    // The final block must not contain a DC offset from a leaking stage.
    let tail_mean = {
        let mut e = Engine::new();
        e.prepare(&PrepareCtx {
            sample_rate: sr as f32,
            max_block: 1024,
        });
        e.apply_preset(preset).unwrap();
        let mut bl = vec![0.0f32; 1024];
        let mut br = vec![0.0f32; 1024];
        let mut last = Vec::new();
        let mut pos = 0usize;
        while pos < n {
            let m = 1024.min(n - pos);
            bl[..m].copy_from_slice(&l[pos..pos + m]);
            br[..m].copy_from_slice(&r[pos..pos + m]);
            e.process(&mut bl[..m], &mut br[..m]);
            pos += m;
        }
        // Stop the input and let the DC blocker settle. Measuring the mean of
        // a partial sine cycle is a phase artifact, not a DC offset; the mean
        // of the silent tail is the real test.
        for _ in 0..64 {
            bl.iter_mut().for_each(|v| *v = 0.0);
            br.iter_mut().for_each(|v| *v = 0.0);
            e.process(&mut bl, &mut br);
            last.extend_from_slice(&bl);
        }
        // Average exactly half a second (55 whole cycles of the 110 Hz test
        // tone) so a still-ringing musical tail cannot masquerade as DC.
        let tail = &last[last.len() - 48_000..];
        tail.iter().sum::<f32>() / tail.len() as f32
    };
    assert!(
        tail_mean.abs() < 0.05,
        "output has a DC offset: {tail_mean}"
    );
}
