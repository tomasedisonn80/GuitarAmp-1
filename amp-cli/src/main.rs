//! `ampforge` — offline renderer and preset inspector for the AmpForge engine.
//!
//! Useful for auditioning presets without a DAW, for regression renders in CI
//! and for measuring the engine (peak, RMS, clipping, render time).
//!
//! ```text
//! ampforge presets                       list the factory presets
//! ampforge params                        list every parameter with range/default
//! ampforge info "British Crunch"         show one preset's values
//! ampforge render --preset X in.wav out.wav
//! ampforge tone out.wav --note 82        render a synthesized test pluck
//! ```

use std::env;
use std::process::ExitCode;
use std::time::Instant;

use amp_core::chain::{Engine, PrepareCtx};
use amp_core::dsp::wav::{self, AudioFile, WavFormat};
use amp_core::params;
use amp_core::preset::{self, PresetCategory};

const BLOCK: usize = 512;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        usage();
        return ExitCode::from(2);
    }
    let r = match args[0].as_str() {
        "presets" => cmd_presets(&args[1..]),
        "params" => cmd_params(),
        "info" => cmd_info(&args[1..]),
        "render" => cmd_render(&args[1..]),
        "tone" => cmd_tone(&args[1..]),
        "help" | "--help" | "-h" => {
            usage();
            Ok(())
        }
        other => Err(format!("unknown command '{other}'")),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage() {
    println!(
        "ampforge {} — offline renderer for the AmpForge guitar engine\n\n\
         USAGE:\n  \
         ampforge presets [--category <name>]     list factory presets\n  \
         ampforge params                          list parameters\n  \
         ampforge info <preset>                   show a preset's settings\n  \
         ampforge render --preset <name> <in.wav> <out.wav> [--gain <db>]\n  \
         ampforge tone <out.wav> [--note 82] [--seconds 4] [--preset <name>]\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn cmd_presets(args: &[String]) -> Result<(), String> {
    let filter = match args.iter().position(|a| a == "--category") {
        Some(i) => {
            let name = args.get(i + 1).ok_or("--category needs a value")?;
            Some(
                PresetCategory::all()
                    .iter()
                    .copied()
                    .find(|c| c.name().eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("unknown category '{name}'"))?,
            )
        }
        None => None,
    };
    let mut current = None;
    for p in preset::presets() {
        if let Some(f) = filter {
            if p.category != f {
                continue;
            }
        }
        if current != Some(p.category) {
            current = Some(p.category);
            println!("\n{}", p.category.name());
            println!("{}", "-".repeat(p.category.name().len()));
        }
        println!("  {:<26} {}", p.name, p.description);
    }
    println!("\n{} presets", preset::presets().len());
    Ok(())
}

fn cmd_params() -> Result<(), String> {
    let mut group = "";
    for info in params::PARAM_INFO.iter() {
        if info.group != group {
            group = info.group;
            println!("\n[{group}]");
        }
        println!(
            "  {:3} {:<22} {:>8}..{:<8} default {:<8} {}",
            info.id,
            info.name,
            info.min,
            info.max,
            info.default,
            params::unit(info.id)
        );
    }
    Ok(())
}

fn cmd_info(args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: ampforge info <preset>")?;
    let preset = preset::find(name).ok_or_else(|| format!("no preset named '{name}'"))?;
    let p = preset.params();
    println!("{}  [{}]", preset.name, preset.category.name());
    println!("{}", preset.description);
    println!("{} set values:", preset.values.len());
    let mut group = "";
    for info in params::PARAM_INFO.iter() {
        let v = p.get(info.id);
        if (v - info.default).abs() < 1e-9 {
            continue;
        }
        if info.group != group {
            group = info.group;
            println!("\n[{group}]");
        }
        println!(
            "  {:<22} {}",
            info.name,
            params::format(info.id, v)
        );
    }
    Ok(())
}

fn cmd_render(args: &[String]) -> Result<(), String> {
    let mut preset_name: Option<String> = None;
    let mut gain_db = 0.0f32;
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--preset" | "-p" => {
                preset_name = Some(args.get(i + 1).ok_or("--preset needs a name")?.clone());
                i += 2;
            }
            "--gain" | "-g" => {
                gain_db = args
                    .get(i + 1)
                    .ok_or("--gain needs a value")?
                    .parse()
                    .map_err(|_| "--gain must be a number")?;
                i += 2;
            }
            other => {
                positional.push(other.to_string());
                i += 1;
            }
        }
    }
    if positional.len() != 2 {
        return Err("usage: ampforge render --preset <name> <in.wav> <out.wav>".into());
    }
    let preset = match &preset_name {
        Some(n) => Some(preset::find(n).ok_or_else(|| format!("no preset named '{n}'"))?),
        None => None,
    };
    let mut input = wav::read_file(&positional[0]).map_err(|e| format!("reading input: {e}"))?;
    if gain_db != 0.0 {
        let g = 10f32.powf(gain_db / 20.0);
        input.samples.iter_mut().for_each(|v| *v *= g);
    }
    let (l, r) = to_stereo(&input);
    let (out_l, out_r, ms) = render(preset, input.sample_rate, l, r)?;
    let frames = out_l.len();
    let mut file = AudioFile {
        sample_rate: input.sample_rate,
        channels: 2,
        samples: Vec::with_capacity(frames * 2),
    };
    for i in 0..frames {
        file.samples.push(out_l[i]);
        file.samples.push(out_r[i]);
    }
    wav::write_file(&positional[1], &file, WavFormat::Pcm24)
        .map_err(|e| format!("writing output: {e}"))?;
    report(&file, ms);
    Ok(())
}

fn cmd_tone(args: &[String]) -> Result<(), String> {
    let mut out = None;
    let mut note = 82.0f32;
    let mut seconds = 4.0f32;
    let mut preset_name: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--note" | "-n" => {
                note = args
                    .get(i + 1)
                    .ok_or("--note needs a MIDI note")?
                    .parse()
                    .map_err(|_| "--note must be a number")?;
                i += 2;
            }
            "--seconds" | "-s" => {
                seconds = args
                    .get(i + 1)
                    .ok_or("--seconds needs a value")?
                    .parse()
                    .map_err(|_| "--seconds must be a number")?;
                i += 2;
            }
            "--preset" | "-p" => {
                preset_name = Some(args.get(i + 1).ok_or("--preset needs a name")?.clone());
                i += 2;
            }
            other => {
                out = Some(other.to_string());
                i += 1;
            }
        }
    }
    let out = out.ok_or("usage: ampforge tone <out.wav> [--note 82] [--seconds 4]")?;
    let preset = match &preset_name {
        Some(n) => Some(preset::find(n).ok_or_else(|| format!("no preset named '{n}'"))?),
        None => None,
    };
    let sr = 48_000u32;
    let (l, r) = pluck(note, seconds, sr);
    let (out_l, out_r, ms) = render(preset, sr, l, r)?;
    let mut file = AudioFile {
        sample_rate: sr,
        channels: 2,
        samples: Vec::with_capacity(out_l.len() * 2),
    };
    for i in 0..out_l.len() {
        file.samples.push(out_l[i]);
        file.samples.push(out_r[i]);
    }
    wav::write_file(&out, &file, WavFormat::Pcm24).map_err(|e| format!("writing output: {e}"))?;
    report(&file, ms);
    Ok(())
}

fn to_stereo(f: &AudioFile) -> (Vec<f32>, Vec<f32>) {
    let n = f.frames();
    let mut l = Vec::with_capacity(n);
    let mut r = Vec::with_capacity(n);
    match f.channels {
        0 => {}
        1 => {
            for i in 0..n {
                let v = f.samples[i];
                l.push(v);
                r.push(v);
            }
        }
        _ => {
            let ch = f.channels as usize;
            for i in 0..n {
                l.push(f.samples[i * ch]);
                r.push(f.samples[i * ch + 1]);
            }
        }
    }
    (l, r)
}

/// Run the engine over a whole buffer, trimming the reported latency so the
/// file lines up sample-accurately with the input.
fn render(
    preset: Option<&amp_core::preset::Preset>,
    sr: u32,
    l: Vec<f32>,
    r: Vec<f32>,
) -> Result<(Vec<f32>, Vec<f32>, f64), String> {
    let frames = l.len().max(r.len());
    let mut engine = Engine::new();
    engine.prepare(&PrepareCtx {
        sample_rate: sr as f32,
        max_block: BLOCK,
    });
    if let Some(p) = preset {
        engine.apply_preset(p)?;
    }
    let latency = engine.latency() as usize;
    let mut out_l = Vec::with_capacity(frames);
    let mut out_r = Vec::with_capacity(frames);
    let mut bl = vec![0.0f32; BLOCK];
    let mut br = vec![0.0f32; BLOCK];
    let start = Instant::now();
    let mut pos = 0usize;
    while pos < frames {
        let n = BLOCK.min(frames - pos);
        for i in 0..n {
            bl[i] = *l.get(pos + i).unwrap_or(&0.0);
            br[i] = *r.get(pos + i).unwrap_or(&0.0);
        }
        engine.process(&mut bl[..n], &mut br[..n]);
        out_l.extend_from_slice(&bl[..n]);
        out_r.extend_from_slice(&br[..n]);
        pos += n;
    }
    // Drop the latency from the head and pad the tail so lengths match.
    let trimmed_l = out_l.split_off(latency.min(out_l.len()));
    let trimmed_r = out_r.split_off(latency.min(out_r.len()));
    let mut final_l = trimmed_l;
    let mut final_r = trimmed_r;
    final_l.resize(frames, 0.0);
    final_r.resize(frames, 0.0);
    Ok((final_l, final_r, start.elapsed().as_secs_f64() * 1000.0))
}

fn report(f: &AudioFile, ms: f64) {
    let secs = f.duration();
    let x = if secs > 0.0 { secs as f64 / (ms / 1000.0) } else { 0.0 };
    println!(
        "{} frames @ {} Hz ({:.2}s)  peak {:.3}  rms {:.4}  rendered in {:.1} ms ({:.0}x realtime)",
        f.frames(),
        f.sample_rate,
        secs,
        f.peak(),
        f.rms(),
        ms,
        x
    );
}

/// A Karplus-Strong plucked string — a quick guitar-ish test signal.
fn pluck(midi_note: f32, seconds: f32, sr: u32) -> (Vec<f32>, Vec<f32>) {
    let freq = 440.0 * 2f32.powf((midi_note - 69.0) / 12.0);
    let n = (seconds * sr as f32) as usize;
    let period = (sr as f32 / freq).round().max(2.0) as usize;
    let mut buf = vec![0.0f32; period];
    let mut seed = 0x1234_5678u32;
    for v in buf.iter_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *v = (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0;
    }
    let mut out = Vec::with_capacity(n);
    let mut idx = 0usize;
    let mut prev = 0.0f32;
    let damp = 0.996f32;
    for i in 0..n {
        let v = buf[idx];
        let mixed = 0.5 * (v + prev) * damp;
        prev = v;
        buf[idx] = mixed;
        idx = (idx + 1) % period;
        // Soft attack envelope and a gentle body resonance.
        let env = if i < 64 { i as f32 / 64.0 } else { 1.0 };
        let body = (i as f32 * 0.0009).sin() * 0.03;
        out.push((v + body) * env * 0.7);
    }
    (out.clone(), out)
}
