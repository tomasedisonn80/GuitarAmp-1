//! `ampforge` — offline renderer and preset inspector for the AmpForge engine.
//!
//! Useful for auditioning presets without a DAW, for regression renders in CI
//! and for measuring the engine (peak, RMS, clipping, render time).
//!
//! ```text
//! ampforge presets [--category X] [--json]  list the factory presets
//! ampforge params                        list every parameter with range/default
//! ampforge info "British Crunch" [--json] show one preset's values
//! ampforge render --preset X in.wav out.wav [--param "Drive A Amount=5"]
//! ampforge tone out.wav --note 82        render a synthesized test pluck
//! ampforge check                         render every preset and report levels
//! ampforge loudness --preset X            measure integrated loudness and true peak
//! ```

use std::env;
use std::process::ExitCode;
use std::time::Instant;

use amp_core::chain::{Engine, PrepareCtx};
use amp_core::dsp::wav::{self, AudioFile, WavFormat};
use amp_core::loudness;
use amp_core::params::{self, ParamId};
use amp_core::preset::{self, Preset, PresetCategory};
use amp_core::preset_metrics::{self, ContractReport};

const BLOCK: usize = preset_metrics::CONTRACT_BLOCK;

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
        "loudness" => cmd_loudness(&args[1..]),
        "check" => cmd_check(&args[1..]),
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
         ampforge presets [--category <name>] [--json]   list factory presets\n  \
         ampforge params                          list parameters\n  \
         ampforge info <preset> [--json]          show a preset's settings\n  \
         ampforge render --preset <name> <in.wav> <out.wav> [--gain <db>] [--param <name=value>]\n  \
         ampforge tone <out.wav> [--note 82] [--seconds 4] [--preset <name>] [--param <name=value>]\n  \
         ampforge loudness --preset <name> [--param <name=value>]  measure the reference render\n  \
         ampforge loudness --file <in.wav>        measure an existing WAV\n  \
         ampforge check [--preset <name>] [--param <name=value>]  render and check the contract\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn cmd_presets(args: &[String]) -> Result<(), String> {
    let mut filter = None;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--category" | "-c" => {
                let name = args.get(i + 1).ok_or("--category needs a value")?;
                filter = Some(
                    PresetCategory::all()
                        .iter()
                        .copied()
                        .find(|c| c.name().eq_ignore_ascii_case(name))
                        .ok_or_else(|| format!("unknown category '{name}'"))?,
                );
                i += 2;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            other => return Err(format!("unknown presets option '{other}'")),
        }
    }
    let shown: Vec<&Preset> = preset::presets()
        .iter()
        .filter(|p| filter.map_or(true, |f| p.category == f))
        .collect();
    if json {
        let mut out = String::from("[");
        for (i, p) in shown.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "{{\"name\":\"{}\",\"category\":\"{}\",\"description\":\"{}\"}}",
                json_escape(p.name),
                json_escape(p.category.name()),
                json_escape(p.description)
            ));
        }
        out.push(']');
        println!("{out}");
        return Ok(());
    }
    let width = shown
        .iter()
        .map(|p| p.name.chars().count())
        .max()
        .unwrap_or(0)
        .clamp(20, 34);
    let mut current = None;
    for p in &shown {
        if current != Some(p.category) {
            current = Some(p.category);
            println!("\n{}", p.category.name());
            println!("{}", "-".repeat(p.category.name().len()));
        }
        println!("  {:<width$} {}", p.name, p.description, width = width);
    }
    println!("\n{} presets", shown.len());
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
    let mut json = false;
    let mut name: Option<&str> = None;
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            other if name.is_none() => name = Some(other),
            other => return Err(format!("unexpected argument '{other}'")),
        }
    }
    let name = name.ok_or("usage: ampforge info <preset> [--json]")?;
    let preset = preset::find(name).ok_or_else(|| format!("no preset named '{name}'"))?;
    let p = preset.params();
    if json {
        let mut values = String::new();
        for (i, (key, _)) in preset.values.iter().enumerate() {
            let id = params::by_name(key)
                .ok_or_else(|| format!("unknown parameter '{key}' in {}", preset.name))?;
            if i > 0 {
                values.push(',');
            }
            values.push_str(&format!(
                "{{\"parameter\":\"{}\",\"value\":{},\"display\":\"{}\",\"group\":\"{}\"}}",
                json_escape(key),
                p.get(id),
                json_escape(&params::format(id, p.get(id))),
                json_escape(params::info(id).group)
            ));
        }
        println!(
            "{{\"name\":\"{}\",\"category\":\"{}\",\"description\":\"{}\",\"values\":[{}]}}",
            json_escape(preset.name),
            json_escape(preset.category.name()),
            json_escape(preset.description),
            values
        );
        return Ok(());
    }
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
        println!("  {:<22} {}", info.name, params::format(info.id, v));
    }
    Ok(())
}

fn cmd_render(args: &[String]) -> Result<(), String> {
    let mut preset_name: Option<String> = None;
    let mut gain_db = 0.0f32;
    let mut overrides = Vec::new();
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
            "--param" => {
                overrides.push(parse_override(
                    args.get(i + 1).ok_or("--param needs Name=Value")?,
                )?);
                i += 2;
            }
            "--" => {
                positional.extend(args[i + 1..].iter().cloned());
                break;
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
    let (out_l, out_r, ms) = render(preset, input.sample_rate, l, r, &overrides)?;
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
    let mut overrides = Vec::new();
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
            "--param" => {
                overrides.push(parse_override(
                    args.get(i + 1).ok_or("--param needs Name=Value")?,
                )?);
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
    let (l, r) = preset_metrics::diagnostic_pluck(note, seconds, sr);
    let (out_l, out_r, ms) = render(preset, sr, l, r, &overrides)?;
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

/// Parse a `Name=Value` parameter override.
fn parse_override(spec: &str) -> Result<(ParamId, f32), String> {
    let (name, value) = spec
        .split_once('=')
        .ok_or_else(|| format!("--param needs Name=Value, got '{spec}'"))?;
    let name = name.trim();
    let id = params::by_name(name).ok_or_else(|| format!("unknown parameter '{name}'"))?;
    let v = params::parse(id, value.trim())
        .ok_or_else(|| format!("cannot parse '{}' for parameter '{}'", value.trim(), name))?;
    Ok((id, v))
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Measure integrated loudness (BS.1770-style) and true peak of a preset or a
/// WAV file. Presets use the same diagnostic pluck as `check`.
fn cmd_loudness(args: &[String]) -> Result<(), String> {
    let mut preset_name: Option<String> = None;
    let mut file: Option<String> = None;
    let mut overrides = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--preset" | "-p" => {
                preset_name = Some(args.get(i + 1).ok_or("--preset needs a name")?.clone());
                i += 2;
            }
            "--file" | "-f" => {
                file = Some(args.get(i + 1).ok_or("--file needs a path")?.clone());
                i += 2;
            }
            "--param" => {
                overrides.push(parse_override(
                    args.get(i + 1).ok_or("--param needs Name=Value")?,
                )?);
                i += 2;
            }
            other => return Err(format!("unknown loudness option '{other}'")),
        }
    }

    if let Some(path) = file {
        let input = wav::read_file(&path).map_err(|e| format!("reading input: {e}"))?;
        let (l, r) = to_stereo(&input);
        let m = loudness::measure(&l, &r, input.sample_rate as f32);
        println!(
            "{}: {:.1} LUFS integrated, {:.1} dBTP true peak, {:.3} sample peak",
            path, m.integrated_lufs, m.true_peak_db, m.sample_peak
        );
        return Ok(());
    }

    let name = preset_name.ok_or("usage: ampforge loudness --preset <name> [--file <in.wav>]")?;
    let preset = preset::find(&name).ok_or_else(|| format!("no preset named '{name}'"))?;
    let m = preset_metrics::measure_preset(preset, &overrides)?;
    println!(
        "{}  [{}]\n  integrated {:.1} LUFS, true peak {:.1} dBTP, sample peak {:.3}, crest {:.1} dB, limiter {:.1} dB, rendered in {:.1} ms",
        preset.name,
        preset.category.name(),
        m.integrated_lufs,
        m.true_peak_db,
        m.sample_peak,
        m.crest_db(),
        m.limiter_min_db,
        m.render_ms
    );
    Ok(())
}

/// Render every preset through a synthetic DI signal and report integrated
/// loudness, levels, limiter work and speed. Non-zero exit if a preset breaks
/// its loudness contract, exceeds the peak ceiling, clips or is unusably quiet.
fn cmd_check(args: &[String]) -> Result<(), String> {
    let mut only: Option<String> = None;
    let mut overrides = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--preset" | "-p" => {
                only = Some(args.get(i + 1).ok_or("--preset needs a name")?.clone());
                i += 2;
            }
            "--param" => {
                overrides.push(parse_override(
                    args.get(i + 1).ok_or("--param needs Name=Value")?,
                )?);
                i += 2;
            }
            other => return Err(format!("unknown check option '{other}'")),
        }
    }
    let list: Vec<&Preset> = match &only {
        Some(n) => vec![preset::find(n).ok_or_else(|| format!("no preset named '{n}'"))?],
        None => preset::presets().iter().collect(),
    };
    println!(
        "{:<26} {:<12} {:>7} {:>6} {:>7} {:>7} {:>6} {:>6} {:>8}",
        "Preset", "Category", "LKFS", "TP", "Peak", "RMS", "Crest", "GR", "Speed"
    );
    println!("{}", "-".repeat(98));
    let mut failures: Vec<String> = Vec::new();
    let mut worst_peak = 0.0f32;
    let mut slowest = (f64::INFINITY, "");
    let mut quietest = (f32::INFINITY, "");
    let mut loudest_lufs = f32::NEG_INFINITY;
    let mut quietest_lufs = f32::INFINITY;
    let mut std_loudest = f32::NEG_INFINITY;
    let mut std_quietest = f32::INFINITY;
    let mut exceptions = 0usize;
    let seconds = preset_metrics::CONTRACT_SECONDS as f64;
    for p in &list {
        let m = match preset_metrics::measure_preset(p, &overrides) {
            Ok(m) => m,
            Err(e) => {
                failures.push(format!("{}: {e}", p.name));
                continue;
            }
        };
        let report = ContractReport::evaluate(p, m);
        failures.extend(report.diagnostics());
        let speed = if m.render_ms > 0.0 {
            seconds / (m.render_ms / 1000.0)
        } else {
            f64::INFINITY
        };
        let crest = m.crest_db();
        println!(
            "{:<26} {:<12} {:>6.1}L {:>5.1}dB {:>7.3} {:>7.4} {:>5.1}dB {:>5.1}dB {:>7.1}x",
            p.name,
            p.category.name(),
            m.integrated_lufs,
            m.true_peak_db,
            m.sample_peak,
            m.rms,
            crest.min(99.9),
            m.limiter_min_db,
            speed
        );
        worst_peak = worst_peak.max(m.sample_peak);
        loudest_lufs = loudest_lufs.max(m.integrated_lufs);
        quietest_lufs = quietest_lufs.min(m.integrated_lufs);
        if p.is_loudness_exception() {
            exceptions += 1;
        } else {
            std_loudest = std_loudest.max(m.integrated_lufs);
            std_quietest = std_quietest.min(m.integrated_lufs);
        }
        if speed < slowest.0 {
            slowest = (speed, p.name);
        }
        if m.rms < quietest.0 {
            quietest = (m.rms, p.name);
        }
        if speed < 1.0 {
            failures.push(format!("{}: slower than realtime ({speed:.2}x)", p.name));
        }
    }
    let standard_spread = if std_loudest.is_finite() && std_quietest.is_finite() {
        format!(
            "standard spread {:.1} LU ({:.1}..{:.1})",
            std_loudest - std_quietest,
            std_quietest,
            std_loudest
        )
    } else {
        "standard spread n/a (only exceptions selected)".to_string()
    };
    let preset_word = if list.len() == 1 { "preset" } else { "presets" };
    let exception_word = if exceptions == 1 {
        "exception"
    } else {
        "exceptions"
    };
    println!(
        "\n{} {preset_word} checked: worst peak {worst_peak:.3}, LKFS spread {:.1} LU ({:.1}..{:.1}), {standard_spread}, {exceptions} documented quiet {exception_word}, quietest {} (rms {rms:.4}), slowest {} ({speed:.1}x)",
        list.len(),
        loudest_lufs - quietest_lufs,
        quietest_lufs,
        loudest_lufs,
        quietest.1,
        slowest.1,
        rms = quietest.0,
        speed = slowest.0
    );
    if failures.is_empty() {
        println!("all presets passed");
        Ok(())
    } else {
        for f in &failures {
            println!("  ! {f}");
        }
        Err(format!("{} preset check(s) failed", failures.len()))
    }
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
    preset: Option<&Preset>,
    sr: u32,
    l: Vec<f32>,
    r: Vec<f32>,
    overrides: &[(ParamId, f32)],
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
    if !overrides.is_empty() {
        let mut p = *engine.params();
        for &(id, v) in overrides {
            p.set(id, v);
        }
        engine.set_params(&p);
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
    let x = if secs > 0.0 {
        secs as f64 / (ms / 1000.0)
    } else {
        0.0
    };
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

