use chrono::Utc;
use log::{Log, Metadata, Record};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Maximum number of log entries to keep in memory
const MAX_LOG_ENTRIES: usize = 1000;

/// A single log entry
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    /// Increases by one per entry logged this session; a stable key for the UI.
    pub seq: u64,
    pub timestamp: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

/// Thread-safe log buffer
#[derive(Clone)]
pub struct LogBuffer {
    entries: Arc<RwLock<VecDeque<LogEntry>>>,
}

impl LogBuffer {
    pub fn new() -> Self {
        Self {
            entries: Arc::new(RwLock::new(VecDeque::with_capacity(MAX_LOG_ENTRIES))),
        }
    }

    /// Add a log entry to the buffer
    pub fn push(&self, entry: LogEntry) {
        let mut entries = self.entries.write().unwrap();
        if entries.len() >= MAX_LOG_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(entry);
    }

    /// Get all log entries
    pub fn get_all(&self) -> Vec<LogEntry> {
        let entries = self.entries.read().unwrap();
        entries.iter().cloned().collect()
    }

    /// Get the last N entries
    pub fn get_recent(&self, count: usize) -> Vec<LogEntry> {
        let entries = self.entries.read().unwrap();
        entries
            .iter()
            .rev()
            .take(count)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    /// Get entries since a specific timestamp
    pub fn get_since(&self, since_timestamp: &str) -> Vec<LogEntry> {
        let entries = self.entries.read().unwrap();
        entries
            .iter()
            .filter(|e| e.timestamp.as_str() > since_timestamp)
            .cloned()
            .collect()
    }

    /// Clear all entries
    pub fn clear(&self) {
        let mut entries = self.entries.write().unwrap();
        entries.clear();
    }

    /// Get the count of entries
    pub fn len(&self) -> usize {
        let entries = self.entries.read().unwrap();
        entries.len()
    }
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// The next [`LogEntry::seq`].
static NEXT_SEQ: AtomicU64 = AtomicU64::new(0);

/// Global log buffer instance
static LOG_BUFFER: once_cell::sync::Lazy<LogBuffer> = once_cell::sync::Lazy::new(LogBuffer::new);

/// Get the global log buffer
pub fn get_log_buffer() -> LogBuffer {
    LOG_BUFFER.clone()
}

/// Custom logger that writes to both env_logger and our buffer
pub struct BufferedLogger {
    env_logger: env_logger::Logger,
}

impl BufferedLogger {
    pub fn new() -> Self {
        let env_logger = env_logger::Builder::from_default_env()
            .filter_level(log::LevelFilter::Info)
            .build();

        Self { env_logger }
    }

    pub fn init() {
        let logger = Self::new();
        let max_level = logger.env_logger.filter();

        log::set_boxed_logger(Box::new(logger)).unwrap();
        log::set_max_level(max_level);
    }
}

impl Log for BufferedLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        self.env_logger.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            // Log to env_logger (stdout/stderr)
            self.env_logger.log(record);

            // Also store in our buffer
            let entry = LogEntry {
                seq: NEXT_SEQ.fetch_add(1, Ordering::Relaxed),
                timestamp: Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
                level: record.level().to_string(),
                target: record.target().to_string(),
                message: format!("{}", record.args()),
            };
            LOG_BUFFER.push(entry);
        }
    }

    fn flush(&self) {
        self.env_logger.flush();
    }
}
