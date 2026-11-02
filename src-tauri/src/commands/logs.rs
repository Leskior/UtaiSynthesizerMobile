use std::sync::Arc;
use tauri::State;

use crate::logging::LogEntry;
use crate::AppState;

#[tauri::command]
pub fn get_recent_logs(
    state: State<'_, Arc<AppState>>,
    count: Option<usize>,
) -> Vec<LogEntry> {
    state.log_buffer.recent(count.unwrap_or(200))
}

#[tauri::command]
pub fn get_logs_since(
    state: State<'_, Arc<AppState>>,
    after: Option<String>,
    after_seq: Option<u64>,
) -> Vec<LogEntry> {
    if let Some(seq) = after_seq { state.log_buffer.after_seq(seq) }
    else { state.log_buffer.since(after.as_deref().unwrap_or("")) }
}

#[tauri::command]
pub fn get_log_file_path() -> String {
    let dir = crate::logging::get_log_dir();
    dir.to_string_lossy().to_string()
}

/// Export private log files through the system document picker.
#[tauri::command]
pub async fn export_logs(
    state: State<'_, Arc<AppState>>, app: tauri::AppHandle, dest: String,
) -> Result<(), String> {
    let cache = state.cache_dir.clone();
    tracing::info!("Support log export: start");
    #[cfg(target_os = "android")]
    let mut platform: serde_json::Value = match tokio::time::timeout(
        std::time::Duration::from_secs(3),
        crate::android_files::call(&app, "diagnostics", serde_json::json!({})),
    ).await {
        Ok(Ok(info)) => info,
        Ok(Err(error)) => serde_json::json!({ "diagnosticsError": error }),
        Err(_) => serde_json::json!({ "diagnosticsError": "timeout" }),
    };
    #[cfg(not(target_os = "android"))]
    let mut platform = serde_json::json!({});
    // The async file writer may still hold its last batch: always include the current ring snapshot.
    let recent = state.log_buffer.recent(2000);
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let scratch = crate::commands::files::ExportScratch::new(&cache)?;
        let archive = scratch.0.join("utai-logs.zip");
        let file = std::fs::File::create(&archive).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        use std::io::Write;
        if let Some(exits) = platform.get_mut("exits").and_then(|v| v.as_array_mut()) {
            use base64::Engine as _;
            for (index, exit) in exits.iter_mut().enumerate() {
                if let Some(trace) = exit.as_object_mut().and_then(|v| v.remove("traceBase64")) {
                    if let Some(trace) = trace.as_str().and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok()) {
                        let name = format!("android-exits/exit-{index}.trace");
                        zip.start_file(&name, options).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
                        zip.write_all(&trace).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
                        exit["traceFile"] = serde_json::json!(name);
                    }
                }
            }
        }
        zip.start_file("recent-session.json", options).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        serde_json::to_writer_pretty(&mut zip, &recent).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        zip.start_file("support-info.json", options).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        let info = serde_json::json!({
            "app": "UtaiSynthesizer", "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "pid": std::process::id(),
            "exportedAtUnixMs": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis(),
            "recentEntries": recent.len(), "formatVersion": 1,
            "platform": platform,
        });
        zip.write_all(serde_json::to_string_pretty(&info).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?.as_bytes())
            .map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        for entry in std::fs::read_dir(crate::logging::get_log_dir()).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))? {
            let entry = entry.map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
            if !entry.file_type().map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?.is_file() { continue; }
            zip.start_file(entry.file_name().to_string_lossy(), options).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
            let source = std::fs::File::open(entry.path()).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
            let len = source.metadata().map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?.len();
            // Snapshot the length; a noisy active log must not make export read forever.
            std::io::copy(&mut std::io::Read::take(source, len), &mut zip).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        }
        zip.finish().map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        crate::util::copy_file_to_dest(&app, &archive, &dest)?;
        tracing::info!("Support log export: complete");
        Ok(())
    }).await.map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?
}

/// Bridge FRONTEND logs into the same tracing pipeline (panel buffer + file + stdout). Without this
/// the frontend's console.error is invisible to the log panel/file, so workflow/UI failures (e.g. an
/// MSST timeout) were silent. Captured by BufferLayer because this is a `utai` module.
#[tauri::command]
pub fn log_message(level: String, message: String) {
    let message: String = message.chars().take(8000).collect();
    match level.as_str() {
        "error" => tracing::error!("[UI] {}", message),
        "warn" => tracing::warn!("[UI] {}", message),
        "debug" => tracing::debug!("[UI] {}", message),
        _ => tracing::info!("[UI] {}", message),
    }
}

#[derive(serde::Deserialize)]
pub struct FrontendLog { level: String, message: String }

#[tauri::command]
pub fn log_frontend_events(entries: Vec<FrontendLog>) {
    for entry in entries.into_iter().take(100) { log_message(entry.level, entry.message); }
}
