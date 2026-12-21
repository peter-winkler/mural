//! Audio capture and FFT analysis for Mural's audio reactivity system.
//!
//! Uses `cpal` for microphone/line-in input and `parec` (PulseAudio/PipeWire
//! compat) for monitor/loopback sources. `list_input_devices` returns both,
//! with monitor sources suffixed with " (monitor)" for clarity.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use super::AudioState;

use mural_audio::FFT_SIZE;
/// Advance the window by HOP_SIZE each analysis step (overlapping windows).
/// 128 samples @ 48 kHz = 2.7 ms → up to ~370 FFTs/sec, analysis rate
/// limited only by how fast parec delivers audio.
const HOP_SIZE: usize = 128;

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

    // The reader thread analyses as it reads; this thread only waits for the
    // stop request (or for the sender to be dropped), then ends parec, which
    // ends the reader's blocking read.
    let reader = {
        let state = Arc::clone(&state);
        std::thread::spawn(move || analyse_parec_output(&mut stdout, &state))
    };

    let _ = stop_rx.recv();

    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();

    let mut s = state.lock().unwrap();
    *s = AudioState::default();
    log::info!("[audio] pw-cat/parec capture stopped");
}

/// Bytes per read from parec: 1024 F32LE samples, about 21 ms at 48 kHz, so one
/// read takes one parec period (`--latency-msec=20`) instead of a few hundred
/// bytes at a time.
const PAREC_READ_BYTES: usize = FFT_SIZE * 4;

/// Read parec's F32LE mono stream until it ends, analysing every hop and
/// publishing the latest analysis once per read. Buffers are reused, so the
/// loop does not allocate.
fn analyse_parec_output(stdout: &mut impl Read, state: &Mutex<AudioState>) {
    let mut analyzer = mural_audio::Analyzer::new(48000.0);
    let mut windows = HopWindows::default();
    let mut raw = [0u8; PAREC_READ_BYTES];
    // Bytes of a sample split across two reads.
    let mut carry = 0;
    loop {
        let n = match stdout.read(&mut raw[carry..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let filled = carry + n;
        let whole = filled - filled % 4;
        windows.extend_f32le(&raw[..whole]);
        raw.copy_within(whole..filled, 0);
        carry = filled - whole;

        let mut latest = None;
        windows.for_each_window(|frame| latest = Some(analyzer.process(frame)));
        if let Some(analysis) = latest {
            state.lock().unwrap().set_analysis(&analysis);
        }
    }
}

/// Overlapping analysis windows over a mono sample stream: each window is
/// [`FFT_SIZE`] samples and starts [`HOP_SIZE`] samples after the previous one.
#[derive(Default)]
struct HopWindows {
    /// Samples not yet passed by a hop; the next window starts at index 0.
    pending: Vec<f32>,
}

impl HopWindows {
    fn extend_f32le(&mut self, bytes: &[u8]) {
        self.pending.extend(
            bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        );
    }

    /// Call `analyse` on every complete window, oldest first, then drop the
    /// samples all of them have hopped past.
    fn for_each_window(&mut self, mut analyse: impl FnMut(&[f32])) {
        let mut start = 0;
        while self.pending.len() - start >= FFT_SIZE {
            analyse(&self.pending[start..start + FFT_SIZE]);
            start += HOP_SIZE;
        }
        self.pending.drain(..start);
    }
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

    let mut analyzer = mural_audio::Analyzer::new(sample_rate);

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

            let analysis = analyzer.process(&frame);
            state.lock().unwrap().set_analysis(&analysis);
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

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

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
    fn hop_windows_match_the_fixed_hop_sequence_for_any_read_sizes() {
        let total = FFT_SIZE * 3 + 77;
        let bytes: Vec<u8> = (0..total).flat_map(|i| (i as f32).to_le_bytes()).collect();

        let mut windows = HopWindows::default();
        let mut starts = Vec::new();
        let mut carry: Vec<u8> = Vec::new();
        // Uneven reads, splitting samples across reads like a pipe can.
        for chunk in bytes.chunks(1001) {
            carry.extend_from_slice(chunk);
            let whole = carry.len() - carry.len() % 4;
            windows.extend_f32le(&carry[..whole]);
            carry.drain(..whole);
            windows.for_each_window(|frame| {
                assert_eq!(frame.len(), FFT_SIZE);
                assert_eq!(frame[FFT_SIZE - 1], frame[0] + (FFT_SIZE - 1) as f32);
                starts.push(frame[0] as usize);
            });
        }
        let expected: Vec<usize> = (0..)
            .map(|k| k * HOP_SIZE)
            .take_while(|s| s + FFT_SIZE <= total)
            .collect();
        assert_eq!(starts, expected);
        assert!(windows.pending.len() < FFT_SIZE);
    }

    #[test]
    fn parec_output_is_analysed_until_it_ends() {
        let samples: Vec<u8> = (0..FFT_SIZE * 2)
            .flat_map(|i| ((i as f32 * 0.05).sin() * 0.5).to_le_bytes())
            .collect();
        let state = Mutex::new(AudioState::default());
        analyse_parec_output(&mut std::io::Cursor::new(samples), &state);
        let state = state.lock().unwrap();
        assert!(state.raw.amplitude > 0.0, "an analysis was published");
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
