//! Self-contained audio capture and FFT analysis for mural-runtime.
//!
//! Uses `parec` (PulseAudio/PipeWire compat) to capture a monitor/loopback
//! source, performs overlapping FFT analysis, and stores the latest snapshot
//! in a shared `Arc<Mutex<AudioSnapshot>>` that the render loop reads at 60 Hz.
//!
//! No dependency on the Tauri frontend — audio runs entirely within the runtime.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use mural_audio::FFT_SIZE;
const SAMPLE_RATE: f32 = 48_000.0;

/// Latest audio analysis values — shared between the capture thread and the
/// GTK render loop. `normalized` is the auto-gain set, `raw` the fixed-gain set.
pub type AudioSnapshot = mural_audio::Analysis;

/// Requests from the runtime to the capture thread.
enum Control {
    Stop,
    Pause,
    Resume,
}

/// Controls the capture thread. Capture stops when `stop()` is called or every
/// handle is dropped.
#[derive(Clone)]
pub struct AudioHandle {
    control: std::sync::mpsc::Sender<Control>,
}

impl AudioHandle {
    pub fn stop(&self) {
        let _ = self.control.send(Control::Stop);
    }

    /// While paused, `parec` is ended and `pactl` is not polled; resuming
    /// starts capture again from a fresh source lookup.
    pub fn set_paused(&self, paused: bool) {
        let _ = self.control.send(match paused {
            true => Control::Pause,
            false => Control::Resume,
        });
    }
}

/// Start audio capture. Returns a shared snapshot (updated by the capture thread)
/// and a handle to stop it.
///
/// `device_name`: optional pactl source name; if `None`, the first monitor source
/// is auto-selected; if no monitor source is found, capture is skipped.
pub fn start(device_name: Option<String>) -> (Arc<Mutex<AudioSnapshot>>, AudioHandle) {
    let snapshot = Arc::new(Mutex::new(AudioSnapshot::default()));
    let (tx, rx) = std::sync::mpsc::channel::<Control>();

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
                CaptureExit::Paused => {
                    if !wait_for_resume(&rx) {
                        return;
                    }
                    backoff = std::time::Duration::from_secs(1);
                }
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

    (snapshot, AudioHandle { control: tx })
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

#[cfg(test)]
mod control_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn pause_holds_capture_until_resume_or_stop() {
        let (tx, rx) = std::sync::mpsc::channel();
        for c in [Control::Pause, Control::Pause, Control::Resume] {
            tx.send(c).unwrap();
        }
        assert!(!wait_or_stop(&rx, Duration::from_secs(5)), "resumed");
        tx.send(Control::Stop).unwrap();
        assert!(!wait_for_resume(&rx), "a stop ends the pause");
        drop(tx);
        assert!(wait_or_stop(&rx, Duration::from_secs(5)), "dropped = stop");
    }
}

// ── parec capture loop ────────────────────────────────────────────────────────

enum CaptureExit {
    Stopped,
    Paused,
    Died,
    SourceChanged,
}

/// Sleep up to `d`, returning true if a stop was requested meanwhile. A pause
/// that arrives first is held until resume or stop.
fn wait_or_stop(control: &std::sync::mpsc::Receiver<Control>, d: std::time::Duration) -> bool {
    match control.recv_timeout(d) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) | Ok(Control::Resume) => false,
        Ok(Control::Pause) => !wait_for_resume(control),
        Ok(Control::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => true,
    }
}

/// Block while paused: true once resumed, false if stopped instead.
fn wait_for_resume(control: &std::sync::mpsc::Receiver<Control>) -> bool {
    loop {
        match control.recv() {
            Ok(Control::Resume) => return true,
            Ok(Control::Pause) => {}
            Ok(Control::Stop) | Err(_) => return false,
        }
    }
}

fn run_parec_loop(
    snapshot: &Arc<Mutex<AudioSnapshot>>,
    control: &std::sync::mpsc::Receiver<Control>,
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

    let mut analyzer = mural_audio::Analyzer::new(SAMPLE_RATE);

    let mut last_source_check = std::time::Instant::now();
    let exit = loop {
        match control.try_recv() {
            Ok(Control::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                break CaptureExit::Stopped
            }
            Ok(Control::Pause) => break CaptureExit::Paused,
            Ok(Control::Resume) | Err(std::sync::mpsc::TryRecvError::Empty) => {}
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
            *snapshot.lock().unwrap() = analyzer.process(&frame);
        }

        std::thread::sleep(std::time::Duration::from_millis(16));
    };


    let _ = child.kill();
    let _ = child.wait(); // reap: never leave a zombie parec behind
    *snapshot.lock().unwrap() = AudioSnapshot::default();
    log::info!("[audio] Capture stopped");
    exit
}
