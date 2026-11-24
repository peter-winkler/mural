//! Audio capture and FFT analysis for Mural's audio reactivity system.
//!
//! Uses `cpal` for microphone/line-in input and `parec` (PulseAudio/PipeWire
//! compat) for monitor/loopback sources. `list_input_devices` returns both,
//! with monitor sources suffixed with " (monitor)" for clarity.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rustfft::{num_complex::Complex, FftPlanner};
use std::f32::consts::PI;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use super::AudioState;

/// Window size for FFT. 1024 samples @ 48 kHz = 21 ms — good frequency resolution.
const FFT_SIZE: usize = 1024;
/// Advance the window by HOP_SIZE each analysis step (overlapping windows).
/// 128 samples @ 48 kHz = 2.7 ms → up to ~370 FFTs/sec, analysis rate
/// limited only by how fast parec delivers audio.
const HOP_SIZE: usize = 128;
const N_BANDS: usize = 32;
const F_MIN: f32 = 20.0;
const F_MAX: f32 = 20000.0;

/// Gain applied to FFT magnitudes before clamping to [0, 1].
/// Kept at 1.5 so output stays proportional to actual audio level — high enough
/// that loud audio reaches ~1.0 while leaving room for the sensitivity slider
/// to do meaningful work without everything clipping at the same high level.
const ANALYSIS_GAIN: f32 = 1.5;

// ── Public API ────────────────────────────────────────────────────────────────

/// Enumerate all available input devices, including PulseAudio/PipeWire monitor
/// sources (system audio loopback). Monitor sources are listed first.
pub fn list_input_devices() -> Vec<String> {
    let mut devices: Vec<String> = Vec::new();

    // Monitor sources via pactl — these capture system audio output.
    for name in list_monitor_sources() {
        let label = friendly_monitor_name(&name);
        // Store as "label\0raw_name" so we can recover the pactl name later.
        devices.push(format!("{}\x00{}", label, name));
    }

    // cpal input devices (microphones, line-in, etc.)
    let host = cpal::default_host();
    if let Ok(devs) = host.input_devices() {
        for d in devs.filter_map(|d| d.name().ok()) {
            // Skip monitor sources that cpal may partially expose — already listed.
            if !d.to_lowercase().contains("monitor") {
                devices.push(d);
            }
        }
    }

    devices
}

/// Run the audio capture and analysis loop (blocking — call from a dedicated thread).
///
/// Stops when `stop_rx` receives a message or the sender is dropped.
pub fn run_capture_loop(
    state: Arc<Mutex<AudioState>>,
    stop_rx: std::sync::mpsc::Receiver<()>,
    device_name: Option<String>,
) {
    // Resolve whether this is a monitor source (→ parec) or a cpal device.
    let resolved = device_name.as_deref().map(resolve_device_name);

    match resolved {
        // Explicit monitor source selected.
        Some(DeviceKind::Monitor(source)) => {
            run_parec_capture(state, stop_rx, &source);
        }
        // Explicit cpal device selected.
        Some(DeviceKind::Cpal(name)) => {
            run_cpal_capture(state, stop_rx, Some(name));
        }
        // No device specified — prefer the monitor of the active output sink.
        None => {
            if let Some(monitor) = auto_select_monitor() {
                log::info!("[audio] Auto-selecting monitor source: {}", monitor);
                run_parec_capture(state, stop_rx, &monitor);
            } else {
                run_cpal_capture(state, stop_rx, None);
            }
        }
    }
}

// ── Device resolution ─────────────────────────────────────────────────────────

enum DeviceKind {
    Monitor(String), // pactl source name — capture via parec
    Cpal(String),    // cpal device name
}

/// Decode a device string from `list_input_devices`.
/// Encoded monitor entries look like "Friendly label\0raw_pactl_name".
fn resolve_device_name(name: &str) -> DeviceKind {
    if let Some(idx) = name.find('\x00') {
        // Encoded monitor entry — extract the raw pactl name after the NUL.
        DeviceKind::Monitor(name[idx + 1..].to_string())
    } else if name.ends_with(".monitor") || name.contains(".monitor") {
        DeviceKind::Monitor(name.to_string())
    } else {
        DeviceKind::Cpal(name.to_string())
    }
}

// ── Monitor source enumeration ────────────────────────────────────────────────

/// Pick `MURAL_AUDIO_SOURCE`, then the default sink's monitor, then the first monitor.
fn auto_select_monitor() -> Option<String> {
    if let Ok(source) = std::env::var("MURAL_AUDIO_SOURCE") {
        if !source.trim().is_empty() {
            return Some(source.trim().to_string());
        }
    }

    let monitors = list_monitor_sources();
    let default_monitor = Command::new("pactl")
        .arg("get-default-sink")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| format!("{}.monitor", String::from_utf8_lossy(&output.stdout).trim()));
    pick_monitor(&monitors, default_monitor.as_deref())
}

fn pick_monitor(monitors: &[String], default_monitor: Option<&str>) -> Option<String> {
    if let Some(default_monitor) = default_monitor {
        if monitors.iter().any(|monitor| monitor == default_monitor) {
            return Some(default_monitor.to_string());
        }
    }
    monitors.first().cloned()
}

/// List PulseAudio/PipeWire monitor source names via `pactl`.
fn list_monitor_sources() -> Vec<String> {
    let Ok(out) = Command::new("pactl")
        .args(["list", "sources", "short"])
        .output()
    else {
        return vec![];
    };

    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| {
            l.ends_with(".monitor")
                || l.split_whitespace()
                    .nth(1)
                    .is_some_and(|s| s.ends_with(".monitor"))
        })
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(|s| s.to_string())
        .collect()
}

/// Turn a raw pactl source name into something human-readable.
fn friendly_monitor_name(raw: &str) -> String {
    // "alsa_output.usb-Dell_DELL_Slim_Soundbar_SB521A_SB521-A-00.analog-stereo.monitor"
    // → "Dell DELL Slim Soundbar SB521A SB521-A-00 (monitor)"
    let trimmed = raw
        .strip_prefix("alsa_output.")
        .or_else(|| raw.strip_prefix("alsa_input."))
        .unwrap_or(raw);

    // Remove trailing ".monitor" and common suffix patterns.
    let base = trimmed
        .trim_end_matches(".monitor")
        .trim_end_matches(".analog-stereo")
        .trim_end_matches(".analog-surround-51");

    // "usb-Dell_DELL_Slim_Soundbar_SB521A_SB521-A-00" → "Dell DELL Slim Soundbar SB521A SB521-A-00"
    let readable = base
        .trim_start_matches("usb-")
        .trim_end_matches("-00")
        .replace('_', " ");

    format!("{} (monitor)", readable.trim())
}

// ── parec capture (monitor / system audio) ────────────────────────────────────

fn run_parec_capture(
    state: Arc<Mutex<AudioState>>,
    stop_rx: std::sync::mpsc::Receiver<()>,
    source_name: &str,
) {
    log::info!("[audio] Capturing system audio from: {}", source_name);

    let mut child = match Command::new("parec")
        .args([
            "--format=float32le",
            "--rate=48000",
            "--channels=1",
            "--latency-msec=20",
            "-d",
            source_name,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            log::error!("[audio] Failed to spawn parec: {}", e);
            state.lock().unwrap().enabled = false;
            return;
        }
    };

    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            log::error!("[audio] parec stdout not available");
            let _ = child.kill();
            state.lock().unwrap().enabled = false;
            return;
        }
    };

    let sample_buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity(FFT_SIZE * 4)));
    let buf_write = Arc::clone(&sample_buf);

    // Dedicated reader thread — reads raw F32LE PCM.
    // 512-byte chunks = 128 f32 samples = 2.7 ms @ 48 kHz.
    let reader_handle = std::thread::spawn(move || {
        const CHUNK: usize = 512; // bytes = 128 f32 samples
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
                    const MAX: usize = FFT_SIZE * 16;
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

        // Process all available overlapping windows before sleeping.
        // Drain only HOP_SIZE per iteration so the tail overlaps the next window.
        loop {
            let frame: Vec<f32> = {
                let mut buf = sample_buf.lock().unwrap();
                if buf.len() >= FFT_SIZE {
                    let frame = buf[..FFT_SIZE].to_vec();
                    buf.drain(..HOP_SIZE);
                    frame
                } else {
                    vec![]
                }
            };

            if frame.is_empty() {
                break;
            }

            let analysis = analyze_frame(&frame, &*fft, 48000.0);
            let mut s = state.lock().unwrap();
            // Write raw values — smoothing is applied in the shader harness.
            s.bass = analysis.bass;
            s.mid = analysis.mid;
            s.high = analysis.high;
            s.amplitude = analysis.amplitude;
            for i in 0..N_BANDS {
                s.bands[i] = analysis.bands[i];
            }
        }

        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let _ = child.kill();
    let _ = child.wait();
    drop(reader_handle);

    let mut s = state.lock().unwrap();
    *s = AudioState::default();
    log::info!("[audio] pw-cat/parec capture stopped");
}

// ── cpal capture (microphone / line-in) ───────────────────────────────────────

fn run_cpal_capture(
    state: Arc<Mutex<AudioState>>,
    stop_rx: std::sync::mpsc::Receiver<()>,
    device_name: Option<String>,
) {
    let host = cpal::default_host();

    let device = match find_cpal_device(&host, device_name.as_deref()) {
        Some(d) => d,
        None => {
            log::error!("[audio] No suitable input device found");
            return;
        }
    };

    let supported = match device.default_input_config() {
        Ok(c) => c,
        Err(e) => {
            log::error!("[audio] Failed to get input config: {}", e);
            return;
        }
    };

    let sample_rate = supported.sample_rate().0 as f32;
    let channels = supported.channels() as usize;
    log::info!(
        "[audio] Capturing from '{}' @ {} Hz, {} ch",
        device.name().unwrap_or_default(),
        sample_rate,
        channels
    );

    let sample_buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity(FFT_SIZE * 4)));

    let stream = build_stream(&device, &supported, Arc::clone(&sample_buf), channels);
    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            log::error!("[audio] Failed to build audio stream: {}", e);
            state.lock().unwrap().enabled = false;
            return;
        }
    };

    if let Err(e) = stream.play() {
        log::error!("[audio] Failed to start stream: {}", e);
        state.lock().unwrap().enabled = false;
        return;
    }

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);

    loop {
        if stop_rx.try_recv().is_ok() {
            break;
        }

        loop {
            let frame: Vec<f32> = {
                let mut buf = sample_buf.lock().unwrap();
                if buf.len() >= FFT_SIZE {
                    let frame = buf[..FFT_SIZE].to_vec();
                    buf.drain(..HOP_SIZE);
                    frame
                } else {
                    vec![]
                }
            };

            if frame.is_empty() {
                break;
            }

            let analysis = analyze_frame(&frame, &*fft, sample_rate);
            let mut s = state.lock().unwrap();
            s.bass = analysis.bass;
            s.mid = analysis.mid;
            s.high = analysis.high;
            s.amplitude = analysis.amplitude;
            for i in 0..N_BANDS {
                s.bands[i] = analysis.bands[i];
            }
        }

        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    drop(stream);
    let mut s = state.lock().unwrap();
    *s = AudioState::default();
    log::info!("[audio] cpal capture stopped");
}

fn find_cpal_device(host: &cpal::Host, name_hint: Option<&str>) -> Option<cpal::Device> {
    if let Some(hint) = name_hint {
        let mut devs = host.input_devices().ok()?;
        if let Some(d) = devs.find(|d| d.name().map_or(false, |n| n.contains(hint))) {
            return Some(d);
        }
        log::warn!(
            "[audio] cpal device '{}' not found, falling back to default",
            hint
        );
    }

    let default = host.default_input_device()?;
    log::info!(
        "[audio] Using default input: {}",
        default.name().unwrap_or_default()
    );
    Some(default)
}

// ── Stream construction ───────────────────────────────────────────────────────

fn build_stream(
    device: &cpal::Device,
    supported: &cpal::SupportedStreamConfig,
    buf: Arc<Mutex<Vec<f32>>>,
    channels: usize,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let config: cpal::StreamConfig = supported.clone().into();
    let err_fn = |e| log::warn!("[audio] Stream error: {}", e);

    match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _| push_mono_f32(data, channels, &buf),
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                let floats: Vec<f32> = data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                push_mono_f32(&floats, channels, &buf);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                let floats: Vec<f32> = data
                    .iter()
                    .map(|&s| s as f32 / u16::MAX as f32 * 2.0 - 1.0)
                    .collect();
                push_mono_f32(&floats, channels, &buf);
            },
            err_fn,
            None,
        ),
        fmt => {
            log::warn!("[audio] Unsupported sample format: {:?}", fmt);
            device.build_input_stream(&config, move |_: &[f32], _| {}, err_fn, None)
        }
    }
}

fn push_mono_f32(data: &[f32], channels: usize, buf: &Mutex<Vec<f32>>) {
    let channels = channels.max(1);
    let mut output = buf.lock().unwrap();
    for chunk in data.chunks(channels) {
        let mono = chunk.iter().sum::<f32>() / channels as f32;
        output.push(mono);
    }
    const MAX: usize = FFT_SIZE * 8;
    if output.len() > MAX {
        let excess = output.len() - MAX;
        output.drain(..excess);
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

fn analyze_frame(samples: &[f32], fft: &dyn rustfft::Fft<f32>, sample_rate: f32) -> FrameAnalysis {
    debug_assert_eq!(samples.len(), FFT_SIZE);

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

    let freq_resolution = sample_rate / FFT_SIZE as f32;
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
            let avg: f32 =
                magnitudes[bin_low..bin_high].iter().sum::<f32>() / (bin_high - bin_low) as f32;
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

    let bass = if bass_cnt > 0 {
        bass_acc / bass_cnt as f32
    } else {
        0.0
    };
    let mid = if mid_cnt > 0 {
        mid_acc / mid_cnt as f32
    } else {
        0.0
    };
    let high = if high_cnt > 0 {
        high_acc / high_cnt as f32
    } else {
        0.0
    };
    let amplitude = (amplitude * ANALYSIS_GAIN).min(1.0);

    FrameAnalysis {
        bass,
        mid,
        high,
        amplitude,
        bands,
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_analyze_silence() {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let silence = vec![0.0f32; FFT_SIZE];
        let result = analyze_frame(&silence, &*fft, 48000.0);
        assert_eq!(result.amplitude, 0.0);
        assert_eq!(result.bass, 0.0);
        assert!(result.bands.iter().all(|&b| b == 0.0));
    }

    #[test]
    fn test_analyze_pure_tone() {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let freq = 1000.0_f32;
        let sample_rate = 48000.0_f32;
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (2.0 * PI * freq * i as f32 / sample_rate).sin())
            .collect();
        let result = analyze_frame(&samples, &*fft, sample_rate);
        assert!(result.mid > 0.0, "1 kHz tone should produce mid energy");
        assert!(result.amplitude > 0.0, "sine wave should have amplitude");
    }

    #[test]
    fn test_list_devices_no_panic() {
        let devices = list_input_devices();
        let _ = devices;
    }

    #[test]
    fn test_pick_monitor_prefers_default_sink() {
        let monitors = vec![
            "gaming_media.monitor".to_string(),
            "speakers.monitor".to_string(),
        ];
        assert_eq!(
            pick_monitor(&monitors, Some("speakers.monitor")).as_deref(),
            Some("speakers.monitor")
        );
        assert_eq!(
            pick_monitor(&monitors, Some("missing.monitor")).as_deref(),
            Some("gaming_media.monitor")
        );
        assert_eq!(pick_monitor(&[], None), None);
    }

    #[test]
    fn test_friendly_monitor_name() {
        let raw = "alsa_output.usb-Dell_DELL_Slim_Soundbar_SB521A_SB521-A-00.analog-stereo.monitor";
        let friendly = friendly_monitor_name(raw);
        assert!(friendly.contains("(monitor)"));
        assert!(!friendly.contains("alsa_output"));
    }

    #[test]
    fn test_resolve_encoded_monitor() {
        let encoded = "Dell Soundbar (monitor)\x00alsa_output.foo.monitor";
        match resolve_device_name(encoded) {
            DeviceKind::Monitor(name) => assert_eq!(name, "alsa_output.foo.monitor"),
            DeviceKind::Cpal(_) => panic!("expected Monitor"),
        }
    }
}
