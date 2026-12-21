//! Android startup crash detection and a panic hook that writes through to the log file.

use std::path::{Path, PathBuf};

/// Retain the background log worker for the lifetime of the process.
pub static LOG_GUARD: parking_lot::Mutex<Option<tracing_appender::non_blocking::WorkerGuard>> =
    parking_lot::Mutex::new(None);

fn sentinel_path(log_dir: &Path, pid: u32) -> PathBuf {
    log_dir.join(format!("session.{pid}.alive"))
}

fn now_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Is the pid a live process? OpenProcess + STILL_ACTIVE — a reused pid can read as
/// "alive" (skips one autopsy, rare and harmless); a dead pid never reads alive.
#[cfg(windows)]
/// pub(crate): S68e's legacy-log migration defers while a foreign session's sentinel
/// pid is alive (logging.rs) — same liveness question as the sentinel rotation here.
pub(crate) fn pid_alive(pid: u32) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn GetExitCodeProcess(h: isize, code: *mut u32) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE
    }
}

#[cfg(not(windows))]
pub(crate) fn pid_alive(_pid: u32) -> bool {
    false
}

/// Collect sentinels from DEAD previous sessions (deleting their files), leave live
/// siblings' sentinels alone, then stamp our own. Call once at startup, after tracing
/// init. Returns whether a previous session did not remove its sentinel.
fn rotate_session_sentinel(log_dir: &Path) -> bool {
    let mut unclean = false;
    if let Ok(rd) = std::fs::read_dir(log_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(pid) = name
                .strip_prefix("session.")
                .and_then(|s| s.strip_suffix(".alive"))
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            if pid == std::process::id() || pid_alive(pid) {
                continue; // ourselves / a live concurrent instance — not ours to touch
            }
            let _ = std::fs::remove_file(entry.path());
            unclean = true;
        }
    }
    let pid = std::process::id();
    let _ = std::fs::write(sentinel_path(log_dir, pid), format!("{} {}", pid, now_epoch()));
    unclean
}

/// Is another live instance of this app running? (Any `session.<pid>.alive` sentinel whose pid
/// is alive and isn't us — same per-pid machinery as the autopsy.) The data-dir reclaim consults
/// this so it never deletes a tree a sibling instance may still be rooted on (S68c review major).
pub fn other_instance_alive() -> bool {
    let log_dir = crate::logging::get_log_dir();
    let me = std::process::id();
    if let Ok(rd) = std::fs::read_dir(&log_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(pid) = name
                .strip_prefix("session.")
                .and_then(|s| s.strip_suffix(".alive"))
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            if pid != me && pid_alive(pid) {
                return true;
            }
        }
    }
    false
}

/// Panic hook: raw-append the panic to today's log file FIRST (pure std — with
/// panic=abort the lossy tracing channel may never flush), then mirror into tracing
/// for the dev console / panel, then chain to the previous hook (stderr). The line is
/// assembled whole and written with ONE write_all so a concurrently-flushing logging
/// worker cannot interleave mid-line, and it carries the same timestamp format as
/// every tracing line (shared logging::LINE_TIME_FORMAT).
pub fn install_panic_hook(log_dir: PathBuf, offset: time::UtcOffset) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let now = time::OffsetDateTime::now_utc().to_offset(offset);
        let stamp = now.format(crate::logging::LINE_TIME_FORMAT).unwrap_or_default();
        let name = crate::logging::log_file_name(crate::logging::LOG_PREFIX, now.date());
        let line = format!("{stamp} PANIC utai_lib::crashlog: {info}\n");
        if let Ok(mut f) =
            std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join(name))
        {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
        }
        tracing::error!("PANIC: {info}");
        prev(info);
    }));
}

/// Warn about a previous unclean exit and keep the Android diagnostic flow unchanged.
pub fn report_previous_session(log_dir: &Path) {
    if rotate_session_sentinel(log_dir) {
        tracing::warn!("Previous Android session ended without a clean shutdown (crash, force-stop or OS reclamation). Export logs to include Android 11+ process-exit reasons and available traces.");
    }
}
