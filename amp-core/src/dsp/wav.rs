//! Dependency-free WAV I/O (PCM 8/16/24/32-bit and IEEE float 32/64).
//!
//! Used by the offline renderer and by impulse-response import.

use std::fs;
use std::path::Path;

/// An interleaved audio file.
#[derive(Clone, Debug, Default)]
pub struct AudioFile {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Interleaved samples in `-1..1`.
    pub samples: Vec<f32>,
}

impl AudioFile {
    /// Number of frames (samples per channel).
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    /// Duration in seconds.
    pub fn duration(&self) -> f32 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames() as f32 / self.sample_rate as f32
        }
    }

    /// Peak absolute value.
    pub fn peak(&self) -> f32 {
        self.samples.iter().fold(0.0f32, |a, b| a.max(b.abs()))
    }

    /// Root-mean-square level.
    pub fn rms(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        (self.samples.iter().map(|v| v * v).sum::<f32>() / self.samples.len() as f32).sqrt()
    }

    /// Scale so the peak equals `target`.
    pub fn normalize(&mut self, target: f32) {
        let p = self.peak();
        if p > 1e-9 {
            let g = target / p;
            self.samples.iter_mut().for_each(|v| *v *= g);
        }
    }
}

/// Output sample format.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WavFormat {
    /// 16-bit signed PCM.
    Pcm16,
    /// 24-bit signed PCM.
    Pcm24,
    /// 32-bit IEEE float.
    Float32,
}

fn rd_u16(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}

fn rd_u32(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

/// Parse a RIFF/WAVE byte slice.
pub fn read_wav(data: &[u8]) -> Result<AudioFile, String> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None; // format, channels, rate, bits
    let mut pcm: Option<&[u8]> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = rd_u32(data, pos + 4) as usize;
        let body_start = pos + 8;
        let body_end = (body_start + size).min(data.len());
        match id {
            b"fmt " if size >= 16 => {
                let format = rd_u16(data, body_start);
                let channels = rd_u16(data, body_start + 2);
                let rate = rd_u32(data, body_start + 4);
                let bits = rd_u16(data, body_start + 14);
                fmt = Some((format, channels, rate, bits));
            }
            b"data" => pcm = Some(&data[body_start..body_end]),
            _ => {}
        }
        pos = body_start + size + (size & 1);
    }
    let (format, channels, sample_rate, bits) =
        fmt.ok_or_else(|| "missing fmt chunk".to_string())?;
    let raw = pcm.ok_or_else(|| "missing data chunk".to_string())?;
    if channels == 0 || channels > 8 {
        return Err(format!("unsupported channel count {channels}"));
    }
    let bytes_per = (bits as usize + 7) / 8;
    if bytes_per == 0 {
        return Err("zero bit depth".into());
    }
    let count = raw.len() / bytes_per;
    let mut samples = Vec::with_capacity(count);
    match (format, bits) {
        (1, 8) => samples.extend(raw.iter().map(|b| (*b as f32 - 128.0) / 128.0)),
        (1, 16) => samples.extend(raw.chunks_exact(2).map(|c| {
            i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0
        })),
        (1, 24) => samples.extend(raw.chunks_exact(3).map(|c| {
            let v = ((c[2] as i32) << 16) | ((c[1] as i32) << 8) | c[0] as i32;
            let v = if v & 0x80_0000 != 0 { v - 0x100_0000 } else { v };
            v as f32 / 8_388_608.0
        })),
        (1, 32) => samples.extend(raw.chunks_exact(4).map(|c| {
            i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0
        })),
        (3, 32) => samples.extend(raw.chunks_exact(4).map(|c| {
            f32::from_le_bytes([c[0], c[1], c[2], c[3]])
        })),
        (3, 64) => samples.extend(raw.chunks_exact(8).map(|c| {
            f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]) as f32
        })),
        _ => return Err(format!("unsupported WAV format {format} / {bits} bit")),
    }
    Ok(AudioFile {
        sample_rate,
        channels,
        samples,
    })
}

/// Serialise an [`AudioFile`] to bytes.
pub fn write_wav(file: &AudioFile, format: WavFormat) -> Vec<u8> {
    let bits: u16 = match format {
        WavFormat::Pcm16 => 16,
        WavFormat::Pcm24 => 24,
        WavFormat::Float32 => 32,
    };
    let tag: u16 = if format == WavFormat::Float32 { 3 } else { 1 };
    let channels = file.channels.max(1);
    let bytes_per = (bits / 8) as usize;
    let data_len = file.samples.len() * bytes_per;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&file.sample_rate.to_le_bytes());
    let block_align = channels as u32 * bytes_per as u32;
    out.extend_from_slice(&(file.sample_rate * block_align).to_le_bytes());
    out.extend_from_slice(&(block_align as u16).to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    match format {
        WavFormat::Pcm16 => {
            for s in &file.samples {
                let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        WavFormat::Pcm24 => {
            for s in &file.samples {
                let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                let b = v.to_le_bytes();
                out.extend_from_slice(&b[0..3]);
            }
        }
        WavFormat::Float32 => {
            for s in &file.samples {
                out.extend_from_slice(&s.to_le_bytes());
            }
        }
    }
    out
}

/// Read a WAV file from disk.
pub fn read_file(path: impl AsRef<Path>) -> Result<AudioFile, String> {
    let data = fs::read(path.as_ref()).map_err(|e| e.to_string())?;
    read_wav(&data)
}

/// Write a WAV file to disk.
pub fn write_file(
    path: impl AsRef<Path>,
    file: &AudioFile,
    format: WavFormat,
) -> Result<(), String> {
    fs::write(path.as_ref(), write_wav(file, format)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_float() {
        let f = AudioFile {
            sample_rate: 48_000,
            channels: 2,
            samples: vec![0.0, 0.5, -0.5, 1.0, -1.0, 0.25],
        };
        let bytes = write_wav(&f, WavFormat::Float32);
        let g = read_wav(&bytes).unwrap();
        assert_eq!(g.sample_rate, 48_000);
        assert_eq!(g.channels, 2);
        assert_eq!(g.samples, f.samples);
    }

    #[test]
    fn round_trip_pcm16_is_close() {
        let f = AudioFile {
            sample_rate: 44_100,
            channels: 1,
            samples: (0..1000).map(|i| (i as f32 * 0.01).sin() * 0.8).collect(),
        };
        let bytes = write_wav(&f, WavFormat::Pcm16);
        let g = read_wav(&bytes).unwrap();
        assert_eq!(g.samples.len(), f.samples.len());
        for (a, b) in g.samples.iter().zip(f.samples.iter()) {
            assert!((a - b).abs() < 1e-3);
        }
    }

    #[test]
    fn round_trip_pcm24() {
        let f = AudioFile {
            sample_rate: 96_000,
            channels: 1,
            samples: vec![-0.75, -0.1, 0.0, 0.1, 0.75],
        };
        let bytes = write_wav(&f, WavFormat::Pcm24);
        let g = read_wav(&bytes).unwrap();
        for (a, b) in g.samples.iter().zip(f.samples.iter()) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(read_wav(b"hello world, not a wave file at all").is_err());
    }
}
