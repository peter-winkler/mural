//! Development logging commands.

use crate::logging::{self, LogEntry};

#[tauri::command]
pub async fn get_logs(count: Option<usize>) -> Result<Vec<LogEntry>, String> {
    let buffer = logging::get_log_buffer();
    let total = buffer.len();
    log::info!(
        "get_logs called: count={:?}, buffer has {} entries",
        count,
        total
    );
    let logs = match count {
        Some(n) => buffer.get_recent(n),
        None => buffer.get_all(),
    };
    log::info!("get_logs returning {} entries", logs.len());
    Ok(logs)
}

#[tauri::command]
pub async fn get_logs_since(since_timestamp: String) -> Result<Vec<LogEntry>, String> {
    let buffer = logging::get_log_buffer();
    Ok(buffer.get_since(&since_timestamp))
}

#[tauri::command]
pub async fn clear_logs() -> Result<(), String> {
    log::info!("clear_logs called");
    let buffer = logging::get_log_buffer();
    buffer.clear();
    Ok(())
}

#[tauri::command]
pub async fn get_log_count() -> Result<usize, String> {
    let buffer = logging::get_log_buffer();
    Ok(buffer.len())
}
