pub mod capture;

use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// Instantaneous audio analysis state.
/// Updated at up to ~375 Hz using 1024-sample FFT windows with 128-sample hops.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioState {
    /// True while the capture thread is running.
    pub enabled: bool,
    /// 20–250 Hz energy, 0.0–1.0.
    pub bass: f32,
    /// 250–4000 Hz energy, 0.0–1.0.
    pub mid: f32,
    /// 4000–20000 Hz energy, 0.0–1.0.
    pub high: f32,
    /// Overall RMS amplitude, 0.0–1.0.
    pub amplitude: f32,
    /// 32 logarithmic frequency bands (20 Hz – 20 kHz), each 0.0–1.0.
    pub bands: Vec<f32>,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            enabled: false,
            bass: 0.0,
            mid: 0.0,
            high: 0.0,
            amplitude: 0.0,
            bands: vec![0.0; 32],
        }
    }
}

/// Manages the audio capture thread and exposes its analysis output.
pub struct AudioManager {
    pub state: Arc<Mutex<AudioState>>,
    stop_tx: Mutex<Option<std::sync::mpsc::SyncSender<()>>>,
}

impl AudioManager {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(AudioState::default())),
            stop_tx: Mutex::new(None),
        }
    }

    /// Start audio capture on an optional named device.
    ///
    /// If `device_name` is `None`, the system tries monitor sources first,
    /// then falls back to the default input device.
    pub fn start(&self, device_name: Option<String>) -> anyhow::Result<()> {
        if self.is_running() {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        *self.stop_tx.lock().unwrap() = Some(tx);

        // Mark as enabled immediately so is_running() returns true before the
        // capture thread has a chance to run (avoids a race with the frontend
        // polling isAudioCapturing() right after app startup).
        self.state.lock().unwrap().enabled = true;

        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            capture::run_capture_loop(state, rx, device_name);
        });

        Ok(())
    }

    /// Stop audio capture and reset state to zero.
    pub fn stop(&self) {
        if let Some(tx) = self.stop_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }

    /// Returns true if capture is currently active.
    pub fn is_running(&self) -> bool {
        self.state.lock().unwrap().enabled
    }

    /// Snapshot of current audio analysis data.
    pub fn get_state(&self) -> AudioState {
        self.state.lock().unwrap().clone()
    }

    /// Names of all available input devices (including monitor sources).
    pub fn list_devices() -> Vec<String> {
        capture::list_input_devices()
    }
}
