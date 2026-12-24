//! 音の前処理(対数メル)。
//!
//! third-intelligence/haas-asr の `ondevice/common/runtime.py` の `MelFrontend`(Apache-2.0)を Rust に移したもの。

use std::path::Path;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

pub(crate) const N_FFT: usize = 512;
pub(crate) const HOP: usize = 160;
pub(crate) const MELS: usize = 128;
pub(crate) const PREEMPH: f64 = 0.97;
pub(crate) const STD_EPS: f64 = 1e-5;
const LOG_GUARD: f32 = 5.960_464_5e-8; // 2^-24
const BINS: usize = N_FFT / 2 + 1;

pub(crate) struct Mel {
    window: Vec<f32>,
    /// メルごとの重み。0 でない所の始まりと、その中身だけを持つ
    bank: Vec<(usize, Vec<f32>)>,
    fft: Arc<dyn Fft<f32>>,
}

fn floats(path: &Path) -> std::io::Result<Vec<f32>> {
    let bytes = std::fs::read(path)?;
    let (chunks, _) = bytes.as_chunks::<4>();
    Ok(chunks.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

impl Mel {
    pub(crate) fn load(dir: &Path) -> Result<Self, String> {
        let read = |name: &str| floats(&dir.join(name)).map_err(|e| format!("{name}: {e}"));
        Self::new(&read("mel_window.f32")?, &read("mel_filterbank.f32")?)
    }

    fn new(model_window: &[f32], bank: &[f32]) -> Result<Self, String> {
        if model_window.len() > N_FFT || bank.len() != MELS * BINS {
            return Err("前処理のファイルの大きさが違う".into());
        }
        let mut window = vec![0.0; N_FFT];
        let left = (N_FFT - model_window.len()) / 2;
        window[left..left + model_window.len()].copy_from_slice(model_window);
        let bank = bank
            .chunks(BINS)
            .map(|row| {
                let from = row.iter().position(|v| *v != 0.0).unwrap_or(0);
                let to = row.iter().rposition(|v| *v != 0.0).map_or(from, |i| i + 1);
                (from, row[from..to].to_vec())
            })
            .collect();
        Ok(Self {
            window,
            bank,
            fft: FftPlanner::new().plan_fft_forward(N_FFT),
        })
    }

    /// `[MELS, フレームの数]` を行の順に並べたものと、フレームの数。
    pub(crate) fn run(&self, audio: &[f32]) -> (Vec<f32>, usize) {
        let frames = audio.len() / HOP;
        if frames == 0 {
            return (Vec::new(), 0);
        }
        let half = N_FFT / 2;
        let mut signal = vec![0.0f32; audio.len() + N_FFT];
        signal[half] = audio[0];
        for i in 1..audio.len() {
            signal[half + i] = audio[i] - PREEMPH as f32 * audio[i - 1];
        }
        let mut out = vec![0.0f32; MELS * frames];
        let mut buffer = vec![Complex32::default(); N_FFT];
        let mut scratch = vec![Complex32::default(); self.fft.get_inplace_scratch_len()];
        for t in 0..frames {
            let frame = &signal[t * HOP..t * HOP + N_FFT];
            for (b, (s, w)) in buffer.iter_mut().zip(frame.iter().zip(&self.window)) {
                *b = Complex32::new(s * w, 0.0);
            }
            self.fft.process_with_scratch(&mut buffer, &mut scratch);
            for (m, (from, weights)) in self.bank.iter().enumerate() {
                let energy: f32 = weights
                    .iter()
                    .zip(&buffer[*from..])
                    .map(|(w, b)| w * b.norm_sqr())
                    .sum();
                out[m * frames + t] = (energy + LOG_GUARD).ln();
            }
        }
        for row in out.chunks_mut(frames) {
            let mean = row.iter().map(|v| f64::from(*v)).sum::<f64>() / frames as f64;
            let spread = row
                .iter()
                .map(|v| (f64::from(*v) - mean).powi(2))
                .sum::<f64>();
            let std = (spread / (frames.max(2) - 1) as f64).sqrt();
            for v in row {
                *v = ((f64::from(*v) - mean) / (std + STD_EPS)) as f32;
            }
        }
        (out, frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lands_in_its_band_and_rows_are_normalised() {
        // メル m が、周波数の番号 m だけを見る、簡単な重み
        let mut bank = vec![0.0; MELS * BINS];
        for m in 0..MELS {
            bank[m * BINS + m] = 1.0;
        }
        let mel = Mel::new(&[1.0; 400], &bank).unwrap();
        // 前半は無音、後半は 1000 Hz(番号 32)
        let audio: Vec<f32> = (0..16_000)
            .map(|i| {
                if i < 8_000 {
                    0.0
                } else {
                    (i as f32 * std::f32::consts::TAU / 16.0).sin()
                }
            })
            .collect();
        let (out, frames) = mel.run(&audio);
        assert_eq!((out.len(), frames), (MELS * 100, 100));
        let row = &out[32 * frames..33 * frames];
        assert!(row[90] > 0.9 && row[10] < -0.9, "{} {}", row[90], row[10]);
        let mean: f32 = row.iter().sum::<f32>() / frames as f32;
        assert!(mean.abs() < 1e-4);
        assert_eq!(mel.run(&audio[..HOP - 1]).1, 0);
    }

    #[test]
    fn wrong_sized_files_are_refused() {
        assert!(Mel::new(&[1.0; 400], &[0.0; 10]).is_err());
    }
}
