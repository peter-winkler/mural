//! Self-contained audio capture and FFT analysis for mural-runtime.
//!
//! Uses `parec` (PulseAudio/PipeWire compat) to capture a monitor/loopback
//! source, performs overlapping FFT analysis, and stores the latest snapshot
//! in a shared `Arc<Mutex<AudioSnapshot>>` that the render loop reads at 60 Hz.
//!
//! No dependency on the Tauri frontend — audio runs entirely within the runtime.

use rustfft::{num_complex::Complex, FftPlanner};
use std::f32::consts::PI;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const FFT_SIZE: usize = 1024;
const N_BANDS: usize = 32;
const F_MIN: f32 = 20.0;
const F_MAX: f32 = 20_000.0;
// At 6.0, signals at ~1/3 amplitude already clip to 1.0 — effective auto-gain that
// makes the output insensitive to actual volume. 1.5 keeps the scale proportional:
// loud audio approaches 1.0, normal/quiet audio stays well below it, giving the
// per-wallpaper sensitivity slider meaningful range.
const ANALYSIS_GAIN: f32 = 1.5;
const SAMPLE_RATE: f32 = 48_000.0;

/// Latest audio analysis values — shared between the capture thread and the GTK render loop.
#[derive(Debug, Clone, Default)]
pub struct AudioSnapshot {
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub amplitude: f32,
    pub bands: [f32; N_BANDS],
}

/// Handle that stops audio capture when dropped or when `stop()` is called.
pub struct AudioHandle {
    stop_tx: std::sync::mpsc::SyncSender<()>,
}

impl AudioHandle {
    pub fn stop(self) {
        let _ = self.stop_tx.send(());
    }
}

/// Start audio capture. Returns a shared snapshot (updated by the capture thread)
/// and a handle to stop it.
///
/// `device_name`: optional pactl source name; if `None`, the first monitor source
/// is auto-selected; if no monitor source is found, capture is skipped.
pub fn start(device_name: Option<String>) -> (Arc<Mutex<AudioSnapshot>>, AudioHandle) {
    let snapshot = Arc::new(Mutex::new(AudioSnapshot::default()));
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);

    let snap_clone = Arc::clone(&snapshot);
    std::thread::spawn(move || {
        let source = match device_name.or_else(auto_select_monitor) {
            Some(s) => s,
            None => {
                log::warn!("[audio] No monitor source found — audio reactivity disabled");
                return;
            }
        };
        run_parec_loop(snap_clone, rx, &source);
    });

    (snapshot, AudioHandle { stop_tx: tx })
}

// ── Monitor source detection ──────────────────────────────────────────────────

fn auto_select_monitor() -> Option<String> {
    let out = Command::new("pactl")
        .args(["list", "sources", "short"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(".monitor"))
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(|s| s.to_string())
        .next()
}

// ── parec capture loop ────────────────────────────────────────────────────────

fn run_parec_loop(
    snapshot: Arc<Mutex<AudioSnapshot>>,
    stop_rx: std::sync::mpsc::Receiver<()>,
    source: &str,
) {
    log::info!("[audio] Capturing from: {}", source);

    let mut child = match Command::new("parec")
        .args([
            "--format=float32le",
            "--rate=48000",
            "--channels=1",
            "--latency-msec=20",
            "-d",
            source,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            log::error!("[audio] Failed to spawn parec: {}", e);
            return;
        }
    };

    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            log::error!("[audio] parec stdout unavailable");
            let _ = child.kill();
            return;
        }
    };

    log::info!("[audio] Capture started");

    let sample_buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity(FFT_SIZE * 4)));
    let buf_write = Arc::clone(&sample_buf);

    // Dedicated reader thread pushes PCM samples into the ring buffer.
    std::thread::spawn(move || {
        const CHUNK: usize = 512; // 128 f32 samples = ~2.7 ms @ 48 kHz
        let mut raw = [0u8; CHUNK];
        loop {
            match stdout.read(&mut raw) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let samples: Vec<f32> = raw[..n]
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                        .collect();
                    let mut buf = buf_write.lock().unwrap();
                    buf.extend_from_slice(&samples);
                    const MAX: usize = FFT_SIZE * 8;
                    if buf.len() > MAX {
                        let excess = buf.len() - MAX;
                        buf.drain(..excess);
                    }
                }
            }
        }
    });

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);

    loop {
        if stop_rx.try_recv().is_ok() {
            break;
        }

        // Analyse only the most recent window each tick. The previous code
        // drained EVERY buffered window in an inner loop, which becomes an
        // unbounded busy-loop (100% CPU, starving the renderer) whenever `parec`
        // delivers samples faster than real time. A visualizer only needs the
        // latest frame, so take the newest FFT_SIZE samples and drop the rest.
        let frame: Vec<f32> = {
            let mut buf = sample_buf.lock().unwrap();
            if buf.len() >= FFT_SIZE {
                let frame = buf[buf.len() - FFT_SIZE..].to_vec();
                buf.clear();
                frame
            } else {
                Vec::new()
            }
        };
        if !frame.is_empty() {
            let analysis = analyze_frame(&frame, &*fft);
            let mut snap = snapshot.lock().unwrap();
            snap.bass = analysis.bass;
            snap.mid = analysis.mid;
            snap.high = analysis.high;
            snap.amplitude = analysis.amplitude;
            snap.bands = analysis.bands;
        }

        std::thread::sleep(std::time::Duration::from_millis(16));
    }

    let _ = child.kill();
    *snapshot.lock().unwrap() = AudioSnapshot::default();
    log::info!("[audio] Capture stopped");
}

// ── FFT analysis ─────────────────────────────────────────────────────────────

struct FrameAnalysis {
    bass: f32,
    mid: f32,
    high: f32,
    amplitude: f32,
    bands: [f32; N_BANDS],
}

fn analyze_frame(samples: &[f32], fft: &dyn rustfft::Fft<f32>) -> FrameAnalysis {
    let amplitude = {
        let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
        (sum_sq / samples.len() as f32).sqrt()
    };

    let mut buffer: Vec<Complex<f32>> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let w = 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos());
            Complex { re: s * w, im: 0.0 }
        })
        .collect();

    fft.process(&mut buffer);

    let scale = ANALYSIS_GAIN * 2.0 / FFT_SIZE as f32;
    let magnitudes: Vec<f32> = buffer[..FFT_SIZE / 2]
        .iter()
        .map(|c| (c.norm() * scale).min(1.0))
        .collect();

    let freq_resolution = SAMPLE_RATE / FFT_SIZE as f32;
    let mut bands = [0.0f32; N_BANDS];
    let mut bass_acc = 0.0f32;
    let mut bass_cnt = 0u32;
    let mut mid_acc = 0.0f32;
    let mut mid_cnt = 0u32;
    let mut high_acc = 0.0f32;
    let mut high_cnt = 0u32;

    for i in 0..N_BANDS {
        let f_low = F_MIN * (F_MAX / F_MIN).powf(i as f32 / N_BANDS as f32);
        let f_high = F_MIN * (F_MAX / F_MIN).powf((i + 1) as f32 / N_BANDS as f32);
        let bin_low = (f_low / freq_resolution) as usize;
        let bin_high = ((f_high / freq_resolution) as usize + 1).min(FFT_SIZE / 2);
        if bin_low < bin_high {
            let avg: f32 = magnitudes[bin_low..bin_high].iter().sum::<f32>()
                / (bin_high - bin_low) as f32;
            bands[i] = avg;
        }
        if f_high <= 250.0 {
            bass_acc += bands[i];
            bass_cnt += 1;
        } else if f_high <= 4000.0 {
            mid_acc += bands[i];
            mid_cnt += 1;
        } else {
            high_acc += bands[i];
            high_cnt += 1;
        }
    }

    let bass = if bass_cnt > 0 { bass_acc / bass_cnt as f32 } else { 0.0 };
    let mid = if mid_cnt > 0 { mid_acc / mid_cnt as f32 } else { 0.0 };
    let high = if high_cnt > 0 { high_acc / high_cnt as f32 } else { 0.0 };
    let amplitude = (amplitude * ANALYSIS_GAIN).min(1.0);

    FrameAnalysis { bass, mid, high, amplitude, bands }
}
