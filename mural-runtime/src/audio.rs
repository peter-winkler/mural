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
        // Supervisor: (re)start capture until asked to stop. parec can die (PipeWire
        // restart, device unplugged) and the default sink can change (headphones
        // plugged in); either way capture is restarted against a fresh source
        // instead of leaving the wallpaper deaf until the next launch.
        let follow_default = device_name.is_none();
        let mut backoff = std::time::Duration::from_secs(1);
        loop {
            let source = match device_name.clone().or_else(auto_select_monitor) {
                Some(s) => s,
                None => {
                    log::warn!("[audio] No monitor source found — retrying");
                    if wait_or_stop(&rx, std::time::Duration::from_secs(5)) {
                        return;
                    }
                    continue;
                }
            };
            match run_parec_loop(&snap_clone, &rx, &source, follow_default) {
                CaptureExit::Stopped => return,
                CaptureExit::SourceChanged => backoff = std::time::Duration::from_secs(1),
                CaptureExit::Died => {
                    log::warn!("[audio] parec exited; restarting in {:?}", backoff);
                    if wait_or_stop(&rx, backoff) {
                        return;
                    }
                    backoff = (backoff * 2).min(std::time::Duration::from_secs(30));
                }
            }
        }
    });

    (snapshot, AudioHandle { stop_tx: tx })
}

// ── Monitor source detection ──────────────────────────────────────────────────

/// Pick the capture source: `MURAL_AUDIO_SOURCE` if set, else the monitor of the
/// default sink (what the user actually hears), else the first monitor source.
/// Taking the first monitor blindly picks virtual buses (mic mixes, taps) that
/// carry no music, which silently kills audio reactivity.
fn auto_select_monitor() -> Option<String> {
    if let Ok(s) = std::env::var("MURAL_AUDIO_SOURCE") {
        if !s.trim().is_empty() {
            return Some(s.trim().to_string());
        }
    }
    let out = Command::new("pactl")
        .args(["list", "sources", "short"])
        .output()
        .ok()?;
    let listing = String::from_utf8_lossy(&out.stdout);
    let monitors: Vec<String> = listing
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .filter(|n| n.ends_with(".monitor"))
        .map(|s| s.to_string())
        .collect();
    let default_monitor = Command::new("pactl")
        .arg("get-default-sink")
        .output()
        .ok()
        .map(|o| format!("{}.monitor", String::from_utf8_lossy(&o.stdout).trim()));
    pick_monitor(&monitors, default_monitor.as_deref())
}

fn pick_monitor(monitors: &[String], default_monitor: Option<&str>) -> Option<String> {
    if let Some(d) = default_monitor {
        if monitors.iter().any(|m| m == d) {
            return Some(d.to_string());
        }
    }
    monitors.first().cloned()
}

#[cfg(test)]
mod pick_tests {
    use super::pick_monitor;

    #[test]
    fn prefers_default_sink_monitor_over_first() {
        let m = vec!["gaming_media.monitor".to_string(), "speakers.monitor".to_string()];
        assert_eq!(pick_monitor(&m, Some("speakers.monitor")).as_deref(), Some("speakers.monitor"));
    }

    #[test]
    fn falls_back_to_first_when_default_missing() {
        let m = vec!["a.monitor".to_string()];
        assert_eq!(pick_monitor(&m, Some("gone.monitor")).as_deref(), Some("a.monitor"));
        assert_eq!(pick_monitor(&[], None), None);
    }
}

// ── parec capture loop ────────────────────────────────────────────────────────

enum CaptureExit {
    Stopped,
    Died,
    SourceChanged,
}

/// Sleep up to `d`, returning true if a stop was requested meanwhile.
fn wait_or_stop(stop_rx: &std::sync::mpsc::Receiver<()>, d: std::time::Duration) -> bool {
    !matches!(
        stop_rx.recv_timeout(d),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    )
}

fn run_parec_loop(
    snapshot: &Arc<Mutex<AudioSnapshot>>,
    stop_rx: &std::sync::mpsc::Receiver<()>,
    source: &str,
    follow_default: bool,
) -> CaptureExit {
    use std::os::unix::process::CommandExt;
    log::info!("[audio] Capturing from: {}", source);

    let mut cmd = Command::new("parec");
    // If the runtime is SIGKILLed, the kernel takes parec down with it instead of
    // leaving an orphan capturing audio forever.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let mut child = match cmd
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
            return CaptureExit::Died;
        }
    };

    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            log::error!("[audio] parec stdout unavailable");
            let _ = child.kill();
            let _ = child.wait();
            return CaptureExit::Died;
        }
    };

    log::info!("[audio] Capture started");

    let sample_buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity(FFT_SIZE * 4)));
    let buf_write = Arc::clone(&sample_buf);
    let eof = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let eof_w = Arc::clone(&eof);

    // Dedicated reader thread pushes PCM samples into the ring buffer.
    std::thread::spawn(move || {
        const CHUNK: usize = 512; // 128 f32 samples = ~2.7 ms @ 48 kHz
        let mut raw = [0u8; CHUNK];
        loop {
            match stdout.read(&mut raw) {
                Ok(0) | Err(_) => {
                    eof_w.store(true, std::sync::atomic::Ordering::Relaxed);
                    break;
                }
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

    let mut last_source_check = std::time::Instant::now();
    let mut last_frame = std::time::Instant::now();
    let (mut agc_bass, mut agc_mid, mut agc_high, mut agc_amp, mut agc_bands) = (
        AutoGain::new(0.0001),
        AutoGain::new(0.00005),
        AutoGain::new(0.00003),
        AutoGain::new(0.0002),
        AutoGain::new(0.0001),
    );
    let exit = loop {
        if stop_rx.try_recv().is_ok() {
            break CaptureExit::Stopped;
        }
        if eof.load(std::sync::atomic::Ordering::Relaxed) {
            break CaptureExit::Died;
        }
        if follow_default && last_source_check.elapsed() >= std::time::Duration::from_secs(3) {
            last_source_check = std::time::Instant::now();
            if let Some(now) = auto_select_monitor() {
                if now != source {
                    log::info!("[audio] Default output changed: {} -> {}", source, now);
                    break CaptureExit::SourceChanged;
                }
            }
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
            let dt = last_frame.elapsed().as_secs_f32();
            last_frame = std::time::Instant::now();
            let mut snap = snapshot.lock().unwrap();
            snap.bass = agc_bass.apply(analysis.bass, dt);
            snap.mid = agc_mid.apply(analysis.mid, dt);
            snap.high = agc_high.apply(analysis.high, dt);
            snap.amplitude = agc_amp.apply(analysis.amplitude, dt);
            let band_gain = agc_bands.gain(analysis.bands.iter().cloned().fold(0.0, f32::max), dt);
            for (o, b) in snap.bands.iter_mut().zip(analysis.bands) {
                *o = (b * band_gain).min(1.0);
            }
        }

        std::thread::sleep(std::time::Duration::from_millis(16));
    };


    let _ = child.kill();
    let _ = child.wait(); // reap: never leave a zombie parec behind
    *snapshot.lock().unwrap() = AudioSnapshot::default();
    log::info!("[audio] Capture stopped");
    exit
}

// ── Automatic gain ───────────────────────────────────────────────────────────

/// Normalises a level against its own recent peak, so the output reflects the
/// music's dynamics rather than the system volume. Capture reads the sink
/// monitor at the digital (software-volume) level, which is often ~10% of full
/// scale when the user turns an amplifier up instead; with a fixed gain the
/// bass then stayed around 0.02 and visualizers looked dead.
///
/// The tracked peak rises instantly and decays with a few-second half-life.
/// `floor` is the quietest raw level treated as signal: it caps the gain (at
/// 0.9 / (20 * floor), ~450x for bass) so digital silence stays near zero
/// instead of being amplified to full scale. Quiet passages measured on a
/// real monitor sit around 0.0003 raw bass, so the cap must be this high.
struct AutoGain {
    peak: f32,
    floor: f32,
}

/// Output level the tracked peak maps to (headroom so peaks don't pin at 1.0).
const AGC_TARGET: f32 = 0.9;
const AGC_HALF_LIFE_S: f32 = 4.0;

impl AutoGain {
    fn new(floor: f32) -> Self {
        Self { peak: 0.0, floor }
    }

    fn gain(&mut self, raw: f32, dt: f32) -> f32 {
        let decay = 0.5f32.powf(dt.clamp(0.0, 1.0) / AGC_HALF_LIFE_S);
        self.peak = (self.peak * decay).max(raw);
        AGC_TARGET / self.peak.max(self.floor * 20.0)
    }

    fn apply(&mut self, raw: f32, dt: f32) -> f32 {
        (raw * self.gain(raw, dt)).min(1.0)
    }
}

#[cfg(test)]
mod agc_tests {
    use super::AutoGain;

    #[test]
    fn quiet_music_reaches_full_range() {
        let mut g = AutoGain::new(0.002);
        // Quiet beat: peaks at 0.05 with a 0.01 floor between hits.
        let mut out = Vec::new();
        for i in 0..600 {
            let raw = if i % 30 == 0 { 0.05 } else { 0.01 };
            out.push(g.apply(raw, 1.0 / 60.0));
        }
        let tail = &out[300..];
        let max = tail.iter().cloned().fold(0.0, f32::max);
        let min = tail.iter().cloned().fold(1.0, f32::min);
        assert!(max > 0.8, "beat should reach near full scale, got {max}");
        assert!(min < 0.3, "between beats should drop well down, got {min}");
    }

    #[test]
    fn silence_is_not_amplified() {
        let mut g = AutoGain::new(0.0001);
        for _ in 0..1000 {
            assert!(g.apply(0.00001, 1.0 / 60.0) < 0.01);
        }
    }

    #[test]
    fn loud_input_does_not_exceed_one() {
        let mut g = AutoGain::new(0.002);
        assert!(g.apply(0.9, 0.016) <= 1.0);
        assert!(g.apply(0.2, 0.016) < 0.3);
    }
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
