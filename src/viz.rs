//! Spectrum analysis helpers for the P1 real visualizer.
//!
//! - [`SpectrumAnalyzer`] turns mono PCM samples into N log-spaced, smoothed
//!   frequency bands using a Hann-windowed FFT (`rustfft`).
//! - [`FfmpegTap`] decodes the currently playing track with a separate ffmpeg
//!   process (`-re` for real time), runs the analyzer in a reader thread and
//!   exposes the latest bands. It can be paused/resumed with SIGSTOP/SIGCONT and
//!   restarted on seek so the spectrum follows mpv playback without coupling to
//!   mpv's audio output.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

pub const BAND_COUNT: usize = 24;
pub const TAP_SAMPLE_RATE: u32 = 11_025;

const FFT_SIZE: usize = 1024;
const HOP_SIZE: usize = 512;

pub struct SpectrumAnalyzer {
    sample_rate: f32,
    fft_size: usize,
    hop: usize,
    window: Vec<f32>,
    buffer: Vec<f32>,
    fft: Arc<dyn rustfft::Fft<f32>>,
    scratch: Vec<Complex<f32>>,
    fft_buf: Vec<Complex<f32>>,
    bands: Vec<f32>,
    started: bool,
    band_bins: Vec<(usize, usize)>,
}

impl SpectrumAnalyzer {
    pub fn new(bands: usize) -> Self {
        let bands = bands.max(2);
        let fft_size = FFT_SIZE;
        let sample_rate = TAP_SAMPLE_RATE as f32;
        let window: Vec<f32> = (0..fft_size)
            .map(|i| {
                let x = std::f32::consts::PI * 2.0 * i as f32 / (fft_size as f32 - 1.0);
                0.5 - 0.5 * x.cos() // Hann window
            })
            .collect();
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_size);
        let scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        // log-spaced band edges between 45 Hz and 5.2 kHz, mapped to FFT bins
        let fmin = 45.0f32;
        let fmax = (sample_rate / 2.0 - 150.0).min(5_200.0);
        let bin_hz = sample_rate / fft_size as f32;
        let mut band_bins = Vec::with_capacity(bands);
        for i in 0..bands {
            let lo_f = fmin * (fmax / fmin).powf(i as f32 / bands as f32);
            let hi_f = fmin * (fmax / fmin).powf((i + 1) as f32 / bands as f32);
            let lo = ((lo_f / bin_hz).floor() as usize).max(1);
            let hi = ((hi_f / bin_hz).ceil() as usize).min(fft_size / 2);
            band_bins.push((lo, hi.max(lo + 1)));
        }
        Self {
            sample_rate: sample_rate.max(1.0),
            fft_size,
            hop: HOP_SIZE,
            window,
            buffer: Vec::with_capacity(fft_size + 2048),
            fft,
            scratch,
            fft_buf: vec![Complex::new(0.0, 0.0); fft_size],
            bands: vec![0.0; bands],
            started: false,
            band_bins,
        }
    }

    /// Feed mono f32 samples in [-1, 1]; processes as many FFT frames as possible.
    pub fn push(&mut self, samples: &[f32]) {
        self.buffer.extend_from_slice(samples);
        while self.buffer.len() >= self.fft_size {
            self.process_frame();
            self.buffer.drain(..self.hop.min(self.buffer.len()));
        }
    }

    fn process_frame(&mut self) {
        for i in 0..self.fft_size {
            self.fft_buf[i] = Complex::new(self.buffer[i] * self.window[i], 0.0);
        }
        self.fft.process_with_scratch(&mut self.fft_buf, &mut self.scratch);
        let norm = 2.0 / (self.fft_size as f32 * 0.5); // amplitude-normalised magnitude
        for (bi, (lo, hi)) in self.band_bins.iter().enumerate() {
            let mut peak = 0.0f32;
            let hi = (*hi).min(self.fft_size / 2);
            for b in *lo..hi {
                let m = self.fft_buf[b].norm() * norm;
                if m > peak {
                    peak = m;
                }
            }
            // Map amplitude to dB and then to a 0..1 bar level (40 dB display range).
            let db = 20.0 * (peak + 1e-9).log10();
            let level = ((db + 48.0) / 40.0).clamp(0.0, 1.0);
            let level = level.powf(0.85);
            self.bands[bi] = if self.started {
                self.bands[bi] * 0.45 + level * 0.55
            } else {
                level
            };
        }
        self.started = true;
        let _ = self.sample_rate;
    }

    pub fn bands(&self) -> Vec<f32> {
        self.bands.clone()
    }
}

/// Real-time ffmpeg PCM tap with pause/resume and seek-restart support.
pub struct FfmpegTap {
    child: Child,
    shared: Arc<Mutex<Vec<f32>>>,
    paused: bool,
}

impl FfmpegTap {
    /// Start an ffmpeg decoder from `start_ms`, playing in real time. Returns
    /// `None` when ffmpeg is unavailable (the visualizer then degrades cleanly).
    pub fn spawn(source: &str, start_ms: u64, speed: f32) -> Option<Self> {
        let bin = std::env::var("KGM_FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string());
        Self::spawn_with_bin(source, start_ms, speed, &bin)
    }

    /// Like [`Self::spawn`] with an explicit ffmpeg binary path.
    pub fn spawn_with_bin(source: &str, start_ms: u64, speed: f32, bin: &str) -> Option<Self> {
        let mut cmd = Command::new(bin);
        cmd.arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-nostdin")
            .arg("-ss")
            .arg(format!("{:.3}", start_ms as f64 / 1000.0))
            .arg("-re")
            .arg("-i")
            .arg(source)
            .arg("-vn")
            .arg("-ac")
            .arg("1")
            .arg("-ar")
            .arg(TAP_SAMPLE_RATE.to_string());
        let speed = speed.clamp(0.5, 2.0);
        if (speed - 1.0).abs() > 0.01 {
            cmd.arg("-af").arg(format!("atempo={speed:.3}"));
        }
        cmd.arg("-f").arg("s16le").arg("-");
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().ok()?;
        let mut stdout = child.stdout.take()?;
        let shared = Arc::new(Mutex::new(vec![0.0f32; BAND_COUNT]));
        let shared_reader = shared.clone();
        let spawned = thread::Builder::new().name("kgm-viz-tap".into()).spawn(move || {
            let mut analyzer = SpectrumAnalyzer::new(BAND_COUNT);
            let mut raw = [0u8; 4096];
            let mut pending: Vec<u8> = Vec::with_capacity(4096);
            loop {
                match stdout.read(&mut raw) {
                    Ok(0) => break,
                    Ok(n) => {
                        pending.extend_from_slice(&raw[..n]);
                        let even = pending.len() / 2 * 2;
                        if even == 0 {
                            continue;
                        }
                        let mut samples = Vec::with_capacity(even / 2);
                        for pair in pending[..even].chunks_exact(2) {
                            samples.push(i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0);
                        }
                        analyzer.push(&samples);
                        if let Ok(mut guard) = shared_reader.lock() {
                            *guard = analyzer.bands();
                        }
                        pending.drain(..even);
                    }
                    Err(_) => break,
                }
            }
        });
        if spawned.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some(Self { child, shared, paused: false })
    }

    pub fn pause(&mut self) {
        if !self.paused {
            unsafe {
                libc::kill(self.child.id() as i32, libc::SIGSTOP);
            }
            self.paused = true;
        }
    }

    pub fn resume(&mut self) {
        if self.paused {
            unsafe {
                libc::kill(self.child.id() as i32, libc::SIGCONT);
            }
            self.paused = false;
        }
    }

    pub fn latest(&self) -> Option<Vec<f32>> {
        self.shared.lock().ok().map(|g| g.clone())
    }
}

impl Drop for FfmpegTap {
    fn drop(&mut self) {
        // SIGKILL also terminates a SIGSTOPped child.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, amp: f32, samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / TAP_SAMPLE_RATE as f32).sin())
            .collect()
    }

    #[test]
    fn analyzer_finds_peak_band_for_440hz_sine() {
        let mut a = SpectrumAnalyzer::new(BAND_COUNT);
        // feed enough frames for the smoother to settle
        for _ in 0..4 {
            a.push(&sine(440.0, 0.35, 4096));
        }
        let bands = a.bands();
        assert_eq!(bands.len(), BAND_COUNT);
        let peak = bands.iter().cloned().fold(0.0f32, f32::max);
        let peak_idx = bands.iter().position(|&v| v == peak).unwrap();
        // 440 Hz falls around band 11-12 with log-spaced edges 45..5200 Hz
        assert!((10..=13).contains(&peak_idx), "unexpected peak band {peak_idx}: {bands:?}");
        assert!(peak > 0.5, "peak too low: {peak}");
        assert!(bands[0] < 0.2, "low band should stay quiet: {bands:?}");
        assert!(bands[BAND_COUNT - 1] < 0.2, "high band should stay quiet: {bands:?}");
    }

    #[test]
    fn analyzer_handles_silence_and_short_chunks() {
        let mut a = SpectrumAnalyzer::new(BAND_COUNT);
        a.push(&[0.0; 300]); // shorter than FFT size
        assert!(a.bands().iter().all(|&v| v == 0.0));
        let mut b = SpectrumAnalyzer::new(BAND_COUNT);
        for _ in 0..4 {
            b.push(&vec![0.0; 2048]);
        }
        assert!(b.bands().iter().all(|&v| v < 0.01), "silence must stay flat: {:?}", b.bands());
    }

    #[test]
    fn analyzer_handles_multiple_frequencies_and_clamps() {
        let mut a = SpectrumAnalyzer::new(BAND_COUNT);
        let mix: Vec<f32> = sine(120.0, 0.3, 8192).iter().zip(sine(3000.0, 0.3, 8192)).map(|(x, y)| (x + y).clamp(-1.0, 1.0)).collect();
        a.push(&mix);
        let bands = a.bands();
        assert!(bands.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(bands.iter().filter(|&&v| v > 0.25).count() >= 1);
    }
}
