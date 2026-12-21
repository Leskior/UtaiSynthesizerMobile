use std::sync::Arc;
use tauri::State;

use crate::inference::engine::DeviceConfig;
use crate::AppState;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct AppConfig {
    #[serde(default, deserialize_with = "deserialize_device_preference")]
    pub device: DeviceConfig,
    /// User-set data root for the BIG growable files (models + cache). Empty/None → app_dir/data (next
    /// to the program, NOT C: AppData — those files reach tens of GB). See `resolve_data_dir`.
    #[serde(default)]
    pub data_dir: Option<String>,
    /// S68c: OLD data roots of completed (verified) migrations, awaiting reclaim at startup —
    /// deleting in-session would collide with live handles (ONNX session mmaps, asset-protocol
    /// avatar reads). A LIST (§user round 2): entries are independent — one old root on an
    /// unplugged removable drive stays queued (retried every boot) without blocking anything,
    /// and a later migration APPENDS instead of overwriting (no orphaned roots). Entries are
    /// removed one-by-one as their reclaim completes. Skipped when empty so users who never
    /// migrate keep byte-identical config.json.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_delete_dirs: Vec<String>,
    /// ★★S133 §F2⒝ ④e — DATA-ROOT-RELATIVE paths the user deliberately deleted **while an old
    /// root was still queued above**. The reclaim removes them from the old copy before syncing.
    ///
    /// ⛔ Without this the delta sync copies them straight back: every one of its refusals hangs
    /// on `to.exists()`, and a path the user just deleted does not exist on the destination ⇒ the
    /// whole subtree falls through to a plain per-file recursion, `needs_copy` answers true for
    /// every missing file, and the run/slot/project comes back — counted as `copied`, logged as
    /// 「freed X MB … stragglers synced first」. Zero warnings. (`delete_slot` / `delete_project`
    /// have had this hole since S68c; ④e's per-run delete would have made it frequent.)
    ///
    /// ⚠ It lives in `config.json` (the APP dir) on purpose — anything kept in the data root is
    /// itself a reclaim target, and `project.json` is demonstrably one (see `needs_copy`).
    /// ⚠ Recorded ONLY while `pending_delete_dirs` is non-empty, and dropped when that queue
    /// empties: with no old root there is nothing that could resurrect anything, so the list has
    /// no reason to grow on the machine of a user who never migrated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_since_migration: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            device: DeviceConfig::Auto,
            data_dir: None,
            pending_delete_dirs: Vec::new(),
            deleted_since_migration: Vec::new(),
        }
    }
}

/// Accept old desktop preferences without invalidating the rest of a valid
/// config, including pending data-root reclaim state.
fn deserialize_device_preference<'de, D>(decoder: D) -> Result<DeviceConfig, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    use serde_json::Value;
    let value = Value::deserialize(decoder)?;
    let is_retired = |name: &str| matches!(name, "cuda" | "directml");
    if value.as_str().is_some_and(is_retired)
        || value.as_object().is_some_and(|obj| {
            obj.len() == 1 && obj.keys().any(|name| is_retired(name))
        })
    {
        return Ok(DeviceConfig::Auto);
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

pub fn load_and_apply_config(state: &AppState) {
    if let Some(cfg) = load_config(&state.app_dir) {
        tracing::info!("device preference: {:?} (config.json); the selected EP is logged per run", cfg.device);
        state.inference.engine.set_device(cfg.device);
    } else if CONFIG_ISSUE.get().is_none() {
        tracing::info!("device preference: Auto (default); the selected EP is logged per run");
    }
}

fn config_path(app_dir: &std::path::Path) -> std::path::PathBuf {
    app_dir.join("config.json")
}

fn save_config(app_dir: &std::path::Path, cfg: &AppConfig) -> std::io::Result<()> {
    let path = config_path(app_dir);
    // ⛔★★S170 ⓐ — never write over bytes this build could not read. All 11 config writers funnel
    // through here, which makes this the one place where "never clobber" can be STRUCTURAL instead
    // of a comment on the rename below. Quarantine first; if even that is impossible, REFUSE the
    // write (the caller surfaces CONFIG_UNREADABLE_LOCKED) rather than destroy the original.
    //
    // Stateless on purpose — a re-read of a few hundred bytes, no process-global "config was bad"
    // latch. Such a latch would leak between callers and tests.
    if let ConfigRead::Unreadable(why) = read_config(app_dir) {
        quarantine_unreadable_config(app_dir, &why)?;
    }
    // S170: `unwrap_or_default()` turned a serialization failure into an EMPTY string, which the
    // atomic write below would then faithfully install as a 0-byte config.json — the one corruption
    // shape whose fingerprint we can already name ("EOF while parsing a value at line 1 column 0",
    // measured against a replica of load_config). Nothing downstream can do anything with "".
    let json = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    // Temp + rename so a crash mid-write can't truncate config.json (losing device pref + data_dir).
    //
    // ⚠ S170 ⓒ — rename is ATOMICITY, not DURABILITY. NTFS journals the metadata (the temp file's
    // new size) but not its data, so a power loss inside this window can publish a correctly-sized
    // config.json full of NULs — which parses as `expected value at line 1 column 1`. `sync_all`
    // (FlushFileBuffers) before the rename closes exactly that window.
    // ⚠ DEFENSIVE, and honestly so: this is a CANDIDATE mechanism with ZERO observations. The same
    // fingerprint is also what a UTF-8 BOM produces (see UTF8_BOM) and THAT one is observed. It
    // stays because the failure it prevents is unrecoverable and the cost is one flush.
    // ⚠ No directory fsync: std cannot open a directory on Windows, and a branch that never runs is
    // an empty predicate (this project's rule) — so there is nothing honest to write here.
    let tmp = path.with_extension("json.tmp");
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)
}

/// Classify config bytes for every reader, including data-root and reclaim setup.
enum ConfigRead {
    /// No file. The DEFAULT state, never an error: config.json is only written once a setting
    /// changes — which is exactly what `load_and_apply_config`'s wording promises the reader.
    Absent,
    Ok(AppConfig),
    /// The file exists and this build cannot turn it into an `AppConfig`. Carries the reason,
    /// already phrased to follow "config.json " in a log line.
    Unreadable(String),
}

/// UTF-8 byte-order mark. ⛔S170 ⓑ — PowerShell 5.1's `Out-File -Encoding utf8` and Notepad's
/// "UTF-8 with BOM" both prepend these three bytes, and serde_json rejects them outright with
/// `expected value at line 1 column 1` — the EXACT string the 2026-09-09 field log carries. So
/// anyone who ever opened config.json in either tool was judged corrupt from then on, forever.
/// RFC 8259 §8.1 says a parser MAY ignore it; on Windows ours MUST, because the OS's own text
/// tools emit it. (Stripping it is also the one repair that costs the user nothing: with the BOM
/// gone the file is already a valid config, `data_dir` included.)
const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

fn read_config(app_dir: &std::path::Path) -> ConfigRead {
    let bytes = match std::fs::read(config_path(app_dir)) {
        Ok(b) => b,
        // NotFound is the default state. Every OTHER io error (sharing violation, permissions, a
        // bad sector) is a real problem that `read_to_string(..).ok()?` used to render
        // indistinguishable from "the user never changed a setting".
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return ConfigRead::Absent,
        Err(e) => return ConfigRead::Unreadable(format!("could not be read: {e}")),
    };
    // ⚠ Only the BOM is forgiven. Anything else that is not UTF-8 (UTF-16, binary) still lands in
    // Unreadable below — this is not "turn the encoding check off".
    let body = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes.as_slice());
    let text = match std::str::from_utf8(body) {
        Ok(t) => t,
        Err(e) => return ConfigRead::Unreadable(format!("is not valid UTF-8: {e}")),
    };
    match serde_json::from_str(text) {
        Ok(cfg) => ConfigRead::Ok(cfg),
        Err(e) => ConfigRead::Unreadable(format!("failed to parse: {e}")),
    }
}

/// How many `config.json.corrupt-<n>` slots we are willing to mint. Deliberately small: after a
/// successful quarantine the next launch starts from a clean default, so needing even a second one
/// means something is damaging the file repeatedly and the user has to look at it. Exhausting them
/// is a REAL branch, not a theoretical one — it is the same branch a read-only directory or an AV
/// handle lock takes, and it is the one
/// `s170_a_config_that_cannot_be_moved_aside_refuses_the_write_instead_of_losing_it` triggers
/// (this project treats a never-executed error branch as an empty predicate).
const MAX_CONFIG_QUARANTINE_SLOTS: u32 = 20;

/// Move an unreadable `config.json` out of the way — so the defaults we are about to run on cannot
/// overwrite it — and say so ONCE. Returns the backup path.
///
/// ⚠ The name carries a COUNTER, not a timestamp: a bug report quotes `corrupt-1`, two machines'
/// reports stay comparable, and the name is reproducible from the directory listing alone.
fn quarantine_unreadable_config(
    app_dir: &std::path::Path,
    why: &str,
) -> std::io::Result<std::path::PathBuf> {
    let path = config_path(app_dir);
    let free = (1..=MAX_CONFIG_QUARANTINE_SLOTS)
        .map(|n| app_dir.join(format!("config.json.corrupt-{n}")))
        .find(|p| !p.exists());
    let moved = match free {
        Some(backup) => match std::fs::rename(&path, &backup) {
            Ok(()) => Ok(backup),
            // ⛔ S170 adversarial review — this function MUTATES the filesystem, and 4 of
            // `load_config`'s 10 call sites run outside CONFIG_LOCK (two of them on background
            // threads: the pending-delete and reclaim spawns). Two readers can pick the same free
            // slot; one renames, the other gets NotFound because the source is already gone. That
            // is SUCCESS — the bytes are safe — and reporting it as CONFIG_UNREADABLE_LOCKED would
            // abort a data-root migration with a CODE naming the wrong thing. "I could not move it"
            // and "someone moved it first" must not be one red (this repo's first iron rule).
            // ⛔ Do NOT "fix" this by taking CONFIG_LOCK here: migrate_data_dir already holds it
            // when it reaches save_config -> load_config, and parking_lot::Mutex is not reentrant.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.exists() => Ok((1
                ..=MAX_CONFIG_QUARANTINE_SLOTS)
                .map(|n| app_dir.join(format!("config.json.corrupt-{n}")))
                .filter(|p| p.exists())
                .next_back()
                .unwrap_or(backup)),
            Err(e) => Err(e),
        },
        None => Err(std::io::Error::other(format!(
            "all {MAX_CONFIG_QUARANTINE_SLOTS} backup slots are taken"
        ))),
    };
    match moved {
        Ok(backup) => {
            // ONCE per process, and `OnceLock::set` is what enforces it: five readers touch this
            // file at startup and the user needs one sentence, not five (S170 ⓓ).
            let first = CONFIG_ISSUE
                .set(ConfigIssue {
                    code: "CONFIG_UNREADABLE_QUARANTINED".into(),
                    backup: backup.to_string_lossy().into_owned(),
                    detail: why.to_string(),
                })
                .is_ok();
            if first {
                tracing::error!(
                    "CONFIG_UNREADABLE_QUARANTINED: config.json {why} — moved to {} and starting \
                     from defaults. That file also holds `data_dir`, so an install whose data root \
                     was moved will look EMPTY until it is restored.",
                    backup.display()
                );
            }
            Ok(backup)
        }
        Err(e) => {
            let e = std::io::Error::other(format!(
                "CONFIG_UNREADABLE_LOCKED: config.json {why} and could not be moved aside ({e})"
            ));
            if CONFIG_ISSUE
                .set(ConfigIssue {
                    code: "CONFIG_UNREADABLE_LOCKED".into(),
                    backup: String::new(),
                    detail: why.to_string(),
                })
                .is_ok()
            {
                tracing::error!("{e} — refusing to save settings this session rather than overwrite it");
            }
            Err(e)
        }
    }
}

/// S170 — the startup diagnosis, surfaced to the UI exactly like `DATA_DIR_ISSUE` and for the same
/// reason: a problem that only exists at boot must not live solely in a log file. Carries a stable
/// CODE, never a sentence — user-facing text is the frontend's job (i18n hard rule).
#[derive(serde::Serialize, Clone)]
pub struct ConfigIssue {
    /// Stable CODE (see `backendError.ts`).
    pub code: String,
    /// Where the unreadable bytes went; empty when they could not be moved at all.
    pub backup: String,
    /// serde's / the OS's own message. Technical on purpose: it is the one line a bug report needs
    /// (the 2026-09-09 field log's `expected value at line 1 column 1` is what named this defect).
    pub detail: String,
}

pub static CONFIG_ISSUE: std::sync::OnceLock<ConfigIssue> = std::sync::OnceLock::new();

/// Startup warning for the frontend (null = config.json was readable, or absent, which is normal).
#[tauri::command]
pub fn get_config_issue() -> Option<ConfigIssue> {
    CONFIG_ISSUE.get().cloned()
}

/// `pub(crate)` since S170: lib.rs's two pre-tauri readers call it instead of parsing the file
/// themselves (see `read_device_preference`).
pub(crate) fn load_config(app_dir: &std::path::Path) -> Option<AppConfig> {
    match read_config(app_dir) {
        ConfigRead::Ok(cfg) => Some(cfg),
        ConfigRead::Absent => None,
        ConfigRead::Unreadable(why) => {
            // ⛔★★S170 ⓐ — DO NOT just return None here. EVERY caller pairs this with
            // `unwrap_or_default()` and then calls `save_config` (settings.rs 989 / 1107 / 1132 /
            // 2097 / 2199), so before this the FIRST unreadable read overwrote the user's config
            // permanently — while `save_config`'s own comment claimed temp+rename meant it could
            // "never clobber". `data_dir` lives in that file: for anyone who moved their data root
            // off C:, losing it reads as "all my models are gone", not "my device pref reset".
            // Falling back to defaults is still right (the app has to start); RECOVERABILITY is
            // the requirement, and moving the bytes aside is what provides it.
            let _ = quarantine_unreadable_config(app_dir, &why);
            None
        }
    }
}

/// S64 portability: the data-dir override in config.json is an ABSOLUTE user-chosen path (the one
/// sanctioned absolute reference) — when its target vanishes (drive unplugged, dir deleted, install
/// copied to another machine) the old behavior was a SILENT empty library (models/dictionaries/
/// runtimes all "gone", zero warnings). This records what happened for the settings UI + a startup
/// toast; set at most once, at startup resolution.
#[derive(serde::Serialize, Clone)]
pub struct DataDirIssue {
    /// The configured (missing) override path.
    pub configured: String,
    /// The directory actually used this session.
    pub effective: String,
    /// true = override unusable (drive gone) → default next to the program; false = recreated empty.
    pub fell_back: bool,
}

pub static DATA_DIR_ISSUE: std::sync::OnceLock<DataDirIssue> = std::sync::OnceLock::new();

/// Startup warning for the frontend (null = the data dir resolved normally).
#[tauri::command]
pub fn get_data_dir_issue() -> Option<DataDirIssue> {
    DATA_DIR_ISSUE.get().cloned()
}

/// Data root for the big growable files (models + cache). User-set in config.json's `data_dir`; else
/// `app_dir/data` — NEXT TO THE PROGRAM, never C: AppData (those files reach tens of GB). Derived at
/// startup; changing it takes effect on restart. A configured-but-missing override is recreated on
/// its drive when possible (user intent wins), else falls back to the default — either way LOUDLY
/// (DATA_DIR_ISSUE), never a silent empty library.
pub fn resolve_data_dir(app_dir: &std::path::Path) -> std::path::PathBuf {
    if let Some(cfg) = load_config(app_dir) {
        if let Some(d) = cfg.data_dir {
            let d = d.trim();
            if !d.is_empty() {
                let p = std::path::PathBuf::from(d);
                if p.is_dir() {
                    return p;
                }
                if std::fs::create_dir_all(&p).is_ok() {
                    tracing::warn!("configured data_dir {} was missing — recreated (empty)", d);
                    let _ = DATA_DIR_ISSUE.set(DataDirIssue {
                        configured: d.to_string(),
                        effective: p.to_string_lossy().to_string(),
                        fell_back: false,
                    });
                    return p;
                }
                let fallback = app_dir.join("data");
                tracing::warn!(
                    "configured data_dir {} is unavailable — falling back to {}",
                    d,
                    fallback.display()
                );
                let _ = DATA_DIR_ISSUE.set(DataDirIssue {
                    configured: d.to_string(),
                    effective: fallback.to_string_lossy().to_string(),
                    fell_back: true,
                });
                return fallback;
            }
        }
    }
    app_dir.join("data")
}

/// The data root ACTUALLY in use this session — parent of cache_dir (cache_dir = data_root/cache,
/// models = data_root/models). May differ from `resolve_data_dir`: startup can pick the legacy
/// AppData fallback for upgraders (see lib.rs setup).
///
/// ⚠ That parenthesis is a claim about a layout built in ANOTHER file, and until S110 nothing
/// enforced it — while three consumers depend on it agreeing: this function (which
/// `dictionary_fingerprint` hashes), `models.models_dir().parent()` (which the three
/// `g2p::set_dict_dir` call sites read), and the `data_dir` local the bundled sync WRITES. A
/// disagreement stamps a bake with the fingerprint of a directory it did not sing from. Both halves
/// are now pinned: `data_root_derivations_agree` (this layout ⇒ both derivations return the root)
/// and `boot_steps_with_a_single_call_site_stay_wired_into_setup` (lib.rs still builds that layout
/// out of the same root the sync was handed).
fn effective_data_root(state: &AppState) -> &std::path::Path {
    state.cache_dir.parent().unwrap_or(state.cache_dir.as_path())
}

/// Current data dir (for the settings UI).
#[tauri::command]
pub fn get_data_dir(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    Ok(effective_data_root(&state).to_string_lossy().to_string())
}

/// The subtrees a data-dir migration moves — the single source of truth shared by the copy, the
/// post-copy verification, and the next-startup delta-sync + old-tree reclaim. `runtimes` skips
/// top-level dot-entries (`.staging` = torn/resumable installs, transient by design).
const MIGRATED_SUBTREES: [&str; 5] = ["models", "cache", "dictionaries", "runtimes", "training"];

fn skips_dot_top(subtree: &str) -> bool {
    subtree == "runtimes"
}

/// S168: top-level names a data-dir migration must NOT carry out of a subtree — the bundled
/// code dirs belong to the install, not to whichever data root they happen to sit inside
/// (the old-root reclaim skips them with the same list; two rules would drift).
fn migrate_skip_top(subtree: &str) -> &'static [&'static str] {
    if subtree == "training" {
        &crate::training::tproject::RESERVED_TRAINING_DIRS
    } else {
        &[]
    }
}

/// Recursively copy a directory's contents into `dst` (creating it). Cross-drive safe (copy, not rename).
/// pub(crate): also the S68e webview-profile migration's copier (lib.rs) — ONE walker.
pub(crate) fn copy_dir_all(
    src: &std::path::Path,
    dst: &std::path::Path,
    skip_dot_top: bool,
    skip_top_names: &[&str],
) -> std::io::Result<()> {
    if !src.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if skip_dot_top && name.starts_with('.') {
            continue;
        }
        if skip_top_names.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_all(&from, &to, false, &[])?;
        } else {
            // S68d: a mid-copy failure in a tens-of-GB migration must name the file —
            // io::Error's Display alone gives "os error 112" with no idea where.
            std::fs::copy(&from, &to).map_err(|e| {
                std::io::Error::new(e.kind(), format!("{} -> {}: {e}", from.display(), to.display()))
            })?;
        }
    }
    Ok(())
}

/// S68d disk-preflight walker: bytes the migration still NEEDS at the target for one
/// subtree — Σ over SOURCE files of (src len − existing same-relpath target len). The
/// traversal predicates MIRROR copy_dir_all exactly (`is_dir()` follows junctions and
/// `fs::metadata` follows file symlinks, so linked content is counted the way the copy
/// will actually copy it); crediting only the same-path target file keeps unrelated
/// pre-existing target content from shrinking the estimate (both review S68d).
/// pub(crate): also sizes the S68e webview-profile migration (lib.rs).
pub(crate) fn migrate_tree_needed(
    src: &std::path::Path,
    dst: &std::path::Path,
    skip_dot_top: bool,
    skip_top_names: &[&str],
) -> u64 {
    let mut needed = 0u64;
    let Ok(rd) = std::fs::read_dir(src) else { return 0 };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if skip_dot_top && name.starts_with('.') {
            continue;
        }
        if skip_top_names.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            needed = needed.saturating_add(migrate_tree_needed(&from, &to, false, &[]));
        } else {
            let src_len = std::fs::metadata(&from).map(|m| m.len()).unwrap_or(0);
            let dst_len = std::fs::metadata(&to).map(|m| m.len()).unwrap_or(0);
            needed = needed.saturating_add(src_len.saturating_sub(dst_len));
        }
    }
    needed
}

/// Post-copy integrity check: every file under `src` (same skip rules as the copy) must exist under
/// `dst` with the same byte length. Metadata-only (no re-read of tens of GB) — `fs::copy` already
/// fails loudly on content errors; this catches whole-file misses (skipped entries, torn traversal).
/// Returns the number of files checked.
fn verify_dir_copy(
    src: &std::path::Path,
    dst: &std::path::Path,
    skip_dot_top: bool,
    skip_top_names: &[&str],
) -> Result<u64, String> {
    if !src.exists() {
        return Ok(0);
    }
    let mut checked = 0u64;
    for entry in std::fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| format!("read {}: {e}", src.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if skip_dot_top && name.starts_with('.') {
            continue;
        }
        if skip_top_names.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            checked += verify_dir_copy(&from, &to, false, &[])?;
        } else {
            let src_len = entry.metadata().map_err(|e| format!("stat {}: {e}", from.display()))?.len();
            let dst_len = std::fs::metadata(&to)
                .map_err(|_| format!("missing after copy: {}", to.display()))?
                .len();
            if src_len != dst_len {
                return Err(format!("size mismatch after copy: {} ({} vs {} bytes)", to.display(), src_len, dst_len));
            }
            checked += 1;
        }
    }
    Ok(checked)
}

/// Startup delta-sync old→new before reclaiming the old tree: anything written to the OLD root
/// between the migration copy and the restart (model downloads, render cache, training artifacts)
/// would otherwise be deleted with it. `fs::copy` preserves mtimes on Windows, so "src newer than
/// dst" only matches genuinely newer writes. Copies via tmp+rename so concurrent readers of the
/// NEW tree (model scan, cache sweep) never observe a half-copied file. Returns (copied, failed);
/// the caller REFUSES to delete a subtree whose sync had failures — a straggler that could not be
/// carried over must never be deleted with the tree (S68c review major). An unreadable source
/// entry counts as failed for the same reason: we can't prove it's already in the new tree.
/// `layout_aware` (S76, used for the `training` subtree ONLY): refuse to MERGE two top-level
/// directories that are in different layouts.
///
/// `skip_top_names` (S109, used for the `dictionaries` subtree ONLY): TOP-LEVEL names this walk must
/// not carry over, because the destination already has a more authoritative source for them. The one
/// caller passes the bundled dictionary file names. Rationale — and why "old→new delta" is the wrong
/// rule for exactly these files:
///
///   * every other subtree here holds USER data, for which the old root is the only source and
///     "newer or different ⇒ carry it over" is right;
///   * `<data>/dictionaries/*.tsv` are BUNDLE resources whose single authority is
///     `<install>/data/dictionaries`, and a queued old root's copy is BY CONSTRUCTION that same
///     authority as of some EARLIER version — never newer.
///     ⚠ S110 correction: an earlier draft of this paragraph justified the rule with "the sync has
///     already written that authority into the active root earlier in the same boot". That is
///     FALSE and it contradicted the next paragraph of this very doc — `lib.rs` SPAWNS this thread
///     (line ~1037) and only THEN calls the sync (~1042), so at the moment this walk starts the
///     fresh bytes may not be on disk yet. The rule is safe for the version reason above, which
///     needs no ordering at all; the temporal claim was decoration that happened to be wrong.
///     (This is the same shape S109 was written up for: a comment whose invariant is broken by
///     code five lines away — here it was broken by the doc's own next paragraph.)
///
/// Without this the reclaim thread (spawned at lib.rs:1037, five lines before the sync) walks the
/// old root's `dictionaries` with the predicate below — `size differs || src newer` — and the SIZE
/// clause alone is enough: an old root left over from before an app update holds a different-sized
/// de/en/fr.tsv, so those three get written BACK over the freshly-synced ones while es/it/zh_* (same
/// sizes across those two generations) do not, leaving a MIXED dictionary set no build ever shipped.
/// The session then renders with the old phones; the next boot restores the new files, so nothing is
/// ever red. Worse, `DICT_FINGERPRINT` is a `OnceLock` read once per session, so a bake made in that
/// window can be stamped with the NEW fingerprint while carrying OLD phones — the precise hole the
/// fingerprint was introduced to close (see `dictionary_fingerprint_for`).
///
/// Skipped names are NOT counted as failures: they are reproducible from the bundle, so keeping the
/// old subtree undeleted on their account would only leak disk. Anything else the user parked in
/// that directory is still carried over, so the "never delete a straggler we could not carry" rule
/// below is untouched.
///
/// ⚠ S110 — THE SKIP LIST HAS TO NAME THE STAGING TWIN TOO, and S109's claim that it did not need
/// to was wrong. Both writers stage through the SAME temp path in the destination directory:
/// `sync_bundled_dictionaries` computes `fr.tsv`.with_extension("tsv.syncing") = `fr.tsv.syncing`,
/// and this walk, handed a source entry literally named `fr.tsv.syncing` (what a previous boot's
/// torn sync leaves behind — the cleanup at the end of that function is on the FAILURE branch only,
/// so a crash between copy and rename leaves one), renames onto that same `fr.tsv.syncing`. Skipping
/// `fr.tsv` does not skip `fr.tsv.syncing`: the predicate below is exact-match. A reclaim rename
/// landing between the sync's copy and its rename replaces the fresh bytes with the old root's
/// straggler, and the sync then logs "refreshed" over them. S109's doc said that collision was
/// "structurally impossible for the eight shipped files"; it was impossible only for the eight
/// NAMES, which is not the same set. The caller now passes both spellings.
///
/// Both roots can hold a `training/<id>/` — but one may be a pre-S76 workspace (checkpoints
/// at its root) while the other is a migrated PROJECT (checkpoints one level down, in a
/// family slot). Merging those per-file plants `G_*.pth` / `config.json` / `run_manifest.json`
/// back at the project root next to the slot that already holds them — precisely the
/// "checkpoints without a manifest" shape the resume guards treat as corruption, and
/// unrecoverable because the migration marker is long gone.
///
/// ⚠ Skipping such a directory counts as a FAILURE, not as "nothing to do". `reclaim_one_root`
/// deletes the old subtree exactly when nothing failed to sync, so a silent skip would delete
/// the old `training/` along with everything it still held that the new root does not — the
/// concrete loss being every checkpoint written between "migrated the data dir" and "actually
/// restarted", which lands in the OLD root. Same-layout pairs merge per file as before.
/// Where in the training tree a [`sync_dir_delta`] recursion currently is.
///
/// ★§F2⒝ — it was a `bool`, then an `Option<&str>` marker, and neither could express the level
/// this batch adds. The levels do NOT share one rule:
/// * a PROJECT and a SLOT each decide their layout with a marker file, and merging two different
///   layouts per-file re-seeds products at a level nothing reads them from any more;
/// * a POOL merges harmlessly, because a pool's content is a pure function of the identity its
///   directory is named after — two roots' `pools/<same id>/` hold the same recipe;
/// * ⛔ a RUN does NOT. Its content is not a function of its id, and the layout migration mints
///   the legacy run's id DETERMINISTICALLY per family, so two data roots each holding a migrated
///   `rvc` slot have a `runs/<same id>/` containing two DIFFERENT trainings. Merging those
///   file-by-file, newest-mtime-wins, interleaves two trainings' `G_*.pth` / `D_*.pth` /
///   `best_state.json` / `resume_best/` into one directory — the unrecoverable tree this whole
///   function exists to prevent, one level deeper than the guard used to reach.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncLevel {
    /// Below every layout decision (or outside the training tree): plain per-file delta.
    Plain,
    /// The training ROOT — children are projects.
    Projects,
    /// A PROJECT — children are family slots.
    Slots,
    /// A family SLOT — children are `pools/`, `runs/`, and whatever an unmigrated slot still has.
    Slot,
    /// The `runs/` container — every child is one training RUN.
    Runs,
}

impl SyncLevel {
    /// Are these two child directories in DIFFERENT layouts? Returns what to say if so.
    ///
    /// ⛔ For a slot this compares the layout NUMBER, not the marker's existence. Layout 2 and
    /// layout 3 advance the SAME `slot.json` (`trun::SLOT_LAYOUT_RUNS` is deliberately not a bump
    /// of `tpool::SLOT_LAYOUT` — see that constant), so an existence test cannot tell "pool folded"
    /// from "pool AND run folded": a layout-2 slot would merge file-by-file into a layout-3 one and
    /// re-seed `G_*.pth` / `run.json` / `weights/` at the slot root, beside a `runs/` that already
    /// holds them. Nothing would ever read that copy and nothing would ever delete it — S121's
    /// `dataset_44k` finding, one layout later, and the reason this is a number.
    fn layout_conflict(self, from: &std::path::Path, to: &std::path::Path) -> Option<String> {
        match self {
            SyncLevel::Projects => {
                let m = crate::training::tproject::PROJECT_META;
                (from.join(m).is_file() != to.join(m).is_file())
                    .then(|| format!("{m} on one side only"))
            }
            SyncLevel::Slots => {
                let layout = |d: &std::path::Path| {
                    crate::training::tpool::read_slot_meta(d).map(|m| m.layout).unwrap_or(0)
                };
                let (a, b) = (layout(from), layout(to));
                (a != b).then(|| format!("slot layout {a} vs {b}"))
            }
            _ => None,
        }
    }

    fn descend(self, child: &str) -> SyncLevel {
        match self {
            SyncLevel::Projects => SyncLevel::Slots,
            SyncLevel::Slots => SyncLevel::Slot,
            SyncLevel::Slot if child == crate::training::trun::RUNS_DIR => SyncLevel::Runs,
            _ => SyncLevel::Plain,
        }
    }
}

/// Would a per-file delta from `src` into `dst` write anything? Returns the first file that would.
///
/// Stat-only and recursive, and it MUST answer with the same rule the copier uses — hence
/// [`needs_copy`], shared by both. A second opinion here would let the two drift until the run-level
/// refusal fired on a tree the copier would have left alone (or, worse, the other way round).
fn delta_would_write(src: &std::path::Path, dst: &std::path::Path) -> Option<std::path::PathBuf> {
    let rd = std::fs::read_dir(src).ok()?;
    for entry in rd.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            if let Some(p) = delta_would_write(&from, &to) {
                return Some(p);
            }
            continue;
        }
        if needs_copy(&from, &to) {
            return Some(from);
        }
    }
    None
}

/// Is `from` newer than, or absent from, `to`? The one rule the delta sync runs on.
///
/// An unreadable SOURCE answers `true` on purpose: the caller then treats it as unsynced and keeps
/// the old subtree, which is the safe direction — the alternative would silently delete a file the
/// process could not read.
///
/// ⛔★★S133 §F2⒝ ④e — **a destination that has MOVED ON is never overwritten.** The rule used to be
/// 「different size OR source newer」, and the `size` half fires on its own: `project.json` is a
/// read-modify-write JSON that lives in the project directory like any other file, so the ordinary
/// script — migrate the data root, train on the NEW root, export a model (the ledger gains a row,
/// the file gains bytes) — makes the OLD root's shorter copy overwrite the live one at the next
/// reclaim. That is not 「history loses a line」: `meta.exported` is the sole source of
/// `KeptReason::Exported`, so the next 「清理未导入的快照」 deletes the checkpoint the user
/// exported. The same silent rollback would also undo ④e's own ledger retirement.
///
/// ⚠ The size clause is KEPT for the same-mtime case — that is the torn-copy shape it was there
/// for. Only 「destination strictly newer」 became decisive, which is also the answer
/// `delta_would_write` needs: an old copy with nothing newer to contribute has nothing to carry
/// over, which is exactly what its own doc says the run-level refusal hangs on.
fn needs_copy(from: &std::path::Path, to: &std::path::Path) -> bool {
    match (std::fs::metadata(from), std::fs::metadata(to)) {
        (Ok(s), Ok(d)) => match (s.modified(), d.modified()) {
            (Ok(sm), Ok(dm)) if dm > sm => false,
            (Ok(sm), Ok(dm)) if sm > dm => true,
            _ => s.len() != d.len(),
        },
        (Ok(_), Err(_)) => true,
        (Err(_), _) => true,
    }
}

/// Remember that `rel` (relative to the DATA root) was deleted on purpose, so a queued data-root
/// reclaim cannot copy it back. No-op when nothing is queued. See [`AppConfig::deleted_since_migration`].
///
/// Best-effort by design: the bytes are already gone by the time this runs, and refusing a
/// completed delete because a preference file could not be written would be the wrong trade.
pub fn record_deliberate_delete(app_dir: &std::path::Path, rel: &str) {
    let Some(mut cfg) = load_config(app_dir) else { return };
    if cfg.pending_delete_dirs.is_empty() {
        return; // no old copy exists ⇒ nothing can resurrect it ⇒ nothing to remember
    }
    let rel = rel.replace('\\', "/");
    // The paths are built by this app from ids it validated, but this list is later joined onto a
    // root and DELETED from — so it refuses anything that could climb out, rather than trusting
    // that no future caller ever passes something else.
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.split('/').any(|c| c == ".." || c.is_empty())
        || std::path::Path::new(&rel).is_absolute()
    {
        tracing::warn!("refusing to record a suspicious deliberate-delete path: {rel}");
        return;
    }
    if cfg.deleted_since_migration.iter().any(|r| *r == rel) {
        return;
    }
    cfg.deleted_since_migration.push(rel);
    if let Err(e) = save_config(app_dir, &cfg) {
        tracing::warn!("could not record a deliberate delete for the pending reclaim: {e}");
    }
}

fn sync_dir_delta(
    src: &std::path::Path,
    dst: &std::path::Path,
    skip_dot_top: bool,
    level: SyncLevel,
    skip_top_names: &[String],
) -> (u64, u64) {
    let mut copied = 0u64;
    let mut failed = 0u64;
    let Ok(rd) = std::fs::read_dir(src) else { return (0, 0) };
    for entry in rd.flatten() {
        if skip_dot_top && entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        // eq_ignore_ascii_case, like every other reserved-name guard in the batch: NTFS is
        // case-insensitive, so an exact match would let `Utai_Train` slip past a lowercase
        // skip list (reviewed S168). Harmless for the dictionary names, which never differ
        // by case on one machine.
        if skip_top_names
            .iter()
            .any(|n| entry.file_name().to_string_lossy().eq_ignore_ascii_case(n))
        {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            if to.exists() {
                if let Some(why) = level.layout_conflict(&from, &to) {
                    tracing::warn!(
                        "data-dir reclaim: {} and {} are in different training layouts ({why}) — \
                         keeping the old tree instead of merging (move it by hand once you have \
                         checked it)",
                        from.display(),
                        to.display()
                    );
                    failed += 1;
                    continue;
                }
            }
            // ⛔ A RUN is copied whole or not at all — see [`SyncLevel`]. Two runs that really are
            // different trainings must never be interleaved file by file, and only a human can say
            // which one is wanted.
            //
            // ⚠ But "same id" does not mean "same training" in this batch, and refusing on the NAME
            // alone would strand every reclaim there is: `trun::legacy_run_id` is a pure function of
            // the FAMILY, so both roots of the ordinary case — `migrate_data_dir` copies the tree,
            // the copy is queued for reclaim, and the new root has since been trained on — hold
            // `runs/<the same id>/` by construction. Every migrated slot would then contribute a
            // failure, the whole `training/` subtree would be kept forever, and the warning would
            // tell the user they are two different trainings, which in that case is false.
            //
            // So the refusal hangs on the POSITIVE fact that the old copy actually has something to
            // contribute. A delta that would write NOTHING is not a merge at all — it is the stale
            // copy of a run that has moved on, and keeping the subtree for it only costs disk.
            //
            // ⚠★S133 re-checked this whole argument (§F2⒝ ④e's handoff asked for it to be rewritten)
            // and it stands unchanged: `legacy_run_id` really is still a pure function of the family,
            // and the refusal really does still hang on the delta. What S133 added is a SEPARATE
            // mechanism one level up — `reclaim_one_root` now removes the paths the user deleted on
            // purpose from the old copy BEFORE this runs (see `AppConfig::deleted_since_migration`),
            // so a deliberately-deleted run never reaches this comparison at all. Do not merge the
            // two ideas: this one is about two real trainings colliding, that one is about a delete.
            if level == SyncLevel::Runs && to.exists() {
                if let Some(newer) = delta_would_write(&from, &to) {
                    tracing::warn!(
                        "data-dir reclaim: {} and {} are both training runs with the same id AND \
                         the old one holds newer or extra files (e.g. {}) — keeping the old tree \
                         instead of merging them (move the one you want by hand)",
                        from.display(),
                        to.display(),
                        newer.display()
                    );
                    failed += 1;
                }
                // …otherwise there is nothing to carry over: fall through WITHOUT recursing, so the
                // subtree stays deletable.
                continue;
            }
            // Nested levels are never bundle resources — the skip list is a TOP-LEVEL rule.
            let child = entry.file_name().to_string_lossy().into_owned();
            let (c, f) = sync_dir_delta(&from, &to, false, level.descend(&child), &[]);
            copied += c;
            failed += f;
            continue;
        }
        // An unreadable SOURCE is kept rather than skipped silently — same as before; everything
        // else goes through the one shared rule, so `delta_would_write` cannot drift from it.
        if entry.metadata().is_err() {
            tracing::warn!("data-dir reclaim: cannot stat {} — treating as unsynced", from.display());
            failed += 1;
            continue;
        }
        if !needs_copy(&from, &to) {
            continue;
        }
        let tmp = to.with_extension(format!(
            "{}.syncing",
            to.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default()
        ));
        let ok = std::fs::create_dir_all(to.parent().unwrap_or(dst)).is_ok()
            && std::fs::copy(&from, &tmp).is_ok()
            && std::fs::rename(&tmp, &to).is_ok();
        if ok {
            tracing::info!("data-dir reclaim: synced straggler {}", to.display());
            copied += 1;
        } else {
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!("data-dir reclaim: failed to sync {}", from.display());
            failed += 1;
        }
    }
    (copied, failed)
}

/// The bundled dictionary files, read out of tauri.conf.json's OWN `bundle.resources` map — the same
/// zero-drift trick `bundled_integrity_report` uses. Install-relative paths under data/dictionaries/.
fn bundled_dictionary_targets() -> Vec<String> {
    static CONF: &str = include_str!("../../tauri.conf.json");
    let Ok(v) = serde_json::from_str::<serde_json::Value>(CONF) else { return Vec::new() };
    let Some(res) = v.pointer("/bundle/resources").and_then(|r| r.as_object()) else {
        return Vec::new();
    };
    res.values()
        .filter_map(|t| t.as_str())
        .filter(|t| t.starts_with("data/dictionaries/") && !t.ends_with('/'))
        .map(str::to_string)
        .collect()
}

/// S101 — closes the S83 dictionary DISTRIBUTION fault (review S94-VB-1).
///
/// The stage1 dictionaries ship as NSIS bundle resources into `<install>\data\dictionaries`. On a
/// DEFAULT install that directory *is* inside the data root, so the read path and the bundle path
/// are the same files and every update refreshes them automatically. Two populations are not so
/// lucky, and both were permanently stuck:
///   · a user who moved the data dir — `migrate_data_dir` copies `dictionaries` ONCE, and the
///     next-boot delta-sync only runs while the old root is still queued for reclaim (a single
///     attempt, see `reclaim_one_root`). Every later app update rewrote the install copy and
///     nothing ever carried it across. They kept the dictionary they migrated with, forever.
///   · a legacy-AppData root — nothing has ever populated `<appdata>\dictionaries` at all.
///
/// Why it MUST be here and MUST be synchronous: `g2p::set_dict_dir` is a `OnceLock` and a loaded
/// dictionary is `Box::leak`ed for the process lifetime, lazily, on the first `validate_lyrics` or
/// render. A background thread would race that and could pin a stale dictionary for the whole
/// session with nothing able to invalidate it. Running here — before the main window exists — means
/// the first lookup of the session already sees the fresh file.
/// ⇒ S110: every clause of that sentence ("here", "synchronous", "before the main window") is now
/// asserted by `boot_steps_with_a_single_call_site_stay_wired_into_setup`. Until then the paragraph
/// was a promise with nothing behind it: `lib.rs:1042` is the ONLY production call site, and
/// deleting it or wrapping it in a `thread::spawn` left the entire suite green.
///
/// ⚠ The identity test is a CONTENT HASH, deliberately not size+mtime like `sync_dir_delta`. That
/// predicate is wrong for this job in both directions: S98 caught an upstream swap that changed
/// 3051 German primary pronunciations with the line count, word set and file size all identical,
/// and on this very machine the STALE `target/debug` copy carries the NEWER mtime. 8 files / ~18 MB
/// hashes in well under a second, once per boot, and only when the paths actually differ.
///
/// Never deletes and never fails the boot: a missing source (dev checkout — `data/` is gitignored
/// and the TSVs are generated by the MBS2H generator) is a no-op, and a copy that cannot be
/// made is logged at ERROR and left alone. It is not a repair path for a *corrupt* dictionary — only
/// for a stale or absent one.
///
/// ★ S110 — IT LOGS ON EVERY RETURN PATH, and that is the point rather than tidiness. Until now the
/// two early returns and the "everything already matches" tail were all silent, so an installed
/// build's log could not distinguish "the step ran and correctly did nothing" from "the step never
/// ran at all". That ambiguity is not hypothetical: S109 had to settle exactly this question about a
/// shipped exe and could only do it by searching the BINARY for the `dictionary sync:` format string
/// (the code predated the feature — but the same search on a build that HAS the code proves nothing
/// about whether the call still executes). It is also what release-checklist item #5 asks a tester to
/// read, and its old acceptance line — "confirm the `dictionary sync:` row" — was unsatisfiable on a
/// healthy machine, because a healthy machine printed nothing. One INFO row per boot.
pub fn sync_bundled_dictionaries(app_dir: &std::path::Path, data_dir: &std::path::Path) {
    let src_dir = app_dir.join("data").join("dictionaries");
    let dst_dir = data_dir.join("dictionaries");
    if !src_dir.is_dir() {
        // dev checkout / stripped install — never treat "no source" as "delete the copy"
        tracing::info!("dictionary sync: no bundled source at {} — nothing to do", src_dir.display());
        return;
    }
    // Default install and dev build both land here: the two paths are the SAME directory. Compare
    // canonicalized, so a hand-set data_dir pointing back at the install root is caught too — not
    // just the cfg!(debug_assertions) case.
    if let (Ok(a), Ok(b)) = (src_dir.canonicalize(), dst_dir.canonicalize()) {
        if a == b {
            // NOT an anomaly — this is the DEFAULT install and every dev build. Logged anyway so
            // "ran, correctly did nothing" is distinguishable from "never ran" (see the doc above).
            tracing::info!("dictionary sync: data root reads the bundled copy directly ({}) — no-op", a.display());
            return;
        }
    }
    let targets = bundled_dictionary_targets();
    if targets.is_empty() {
        tracing::warn!("dictionary sync: bundle.resources lists no dictionary files — skipping");
        return;
    }
    let (mut updated, mut failed) = (Vec::new(), Vec::new());
    for target in &targets {
        let name = std::path::Path::new(target).file_name().unwrap_or_default().to_owned();
        let from = src_dir.join(&name);
        let to = dst_dir.join(&name);
        if !from.is_file() {
            continue;
        }
        let same = match (crate::download::sha256_file(&from), crate::download::sha256_file(&to)) {
            (Ok(a), Ok(b)) => a == b,
            (Ok(_), Err(_)) => false, // destination absent or unreadable — refresh it
            (Err(e), _) => {
                tracing::warn!("dictionary sync: cannot hash {} ({e}) — leaving {} alone", from.display(), to.display());
                continue;
            }
        };
        if same {
            continue;
        }
        let tmp = to.with_extension("tsv.syncing");
        let ok = std::fs::create_dir_all(&dst_dir).is_ok()
            && std::fs::copy(&from, &tmp).is_ok()
            && crate::util::rename_with_retry(&tmp, &to, "dictionary").is_ok();
        if ok {
            updated.push(name.to_string_lossy().to_string());
        } else {
            let _ = std::fs::remove_file(&tmp);
            failed.push(name.to_string_lossy().to_string());
        }
    }
    if updated.is_empty() && failed.is_empty() {
        tracing::info!(
            "dictionary sync: all {} already match the bundled copy -> {}",
            targets.len(),
            dst_dir.display()
        );
    }
    if !updated.is_empty() {
        tracing::info!(
            "dictionary sync: refreshed {} of {} from the bundled copy ({}) -> {}",
            updated.len(),
            targets.len(),
            updated.join(", "),
            dst_dir.display()
        );
    }
    if !failed.is_empty() {
        // LOUD: this is the exact state the pairing with G2P_ALGO_VERSION exists to prevent —
        // a bumped stamp forcing a re-render against a dictionary that never arrived.
        tracing::error!(
            "dictionary sync: FAILED to refresh {} ({}) in {} — renders will use the OLD phones for \
             those languages until this succeeds (close anything holding the file, then restart)",
            failed.len(),
            failed.join(", "),
            dst_dir.display()
        );
    }
}

static DICT_FINGERPRINT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// S101 — THE signature carrier for dictionary CONTENT (review S94-VB-1: it never had one).
///
/// `G2P_ALGO_VERSION` versions the lyric→phone ALGORITHM, and until now it was also being asked to
/// stand in for the dictionary FILES. That substitution has a hole with teeth: if a bump lands but
/// the new dictionary does not (the S83 distribution fault, or `sync_bundled_dictionaries` above
/// losing to a locked file), the owner re-renders against the OLD phones and gets stamped with the
/// NEW version — after which nothing can ever invalidate that bake again. With a content hash in the
/// signature, the bake becomes dirty the moment the real file changes, whenever that finally happens.
///
/// Hashes the ACTIVE data root's copy — the files `set_dict_dir` will actually read — not the
/// bundled one. Content only (name + sha256, fixed order): identical dictionaries on two machines
/// give the identical fingerprint, so a project rendered on one and opened on the other is NOT
/// spuriously dirty; different content is what must move it. Absent files hash as "-", which is
/// itself a stable value (a JA/ZH-only project renders fine with no dictionaries on disk at all).
///
/// `OnceLock`: the dictionaries are `Box::leak`ed on first load and cannot change within a session,
/// and `sync_bundled_dictionaries` has already run by the time any frontend command is served.
/// The fingerprint of ONE dictionary directory. Split out of the command so it is reachable without
/// a running Tauri app — the S101 distribution test drives this exact function over a synthesized
/// install tree, which is the only way to prove the carrier actually MOVES when the sync fires.
pub fn dictionary_fingerprint_for(dir: &std::path::Path) -> String {
    let mut targets: Vec<String> = bundled_dictionary_targets()
        .iter()
        .filter_map(|t| std::path::Path::new(t).file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();
    targets.sort();
    let mut acc = String::new();
    for name in &targets {
        let h = crate::download::sha256_file(&dir.join(name)).unwrap_or_else(|_| "-".into());
        acc.push_str(name);
        acc.push(':');
        acc.push_str(&h);
        acc.push('\n');
    }
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(acc.as_bytes());
    format!("{:x}", hasher.finalize())[..12].to_string()
}

#[tauri::command]
pub fn dictionary_fingerprint(state: State<'_, Arc<AppState>>) -> String {
    if let Some(v) = DICT_FINGERPRINT.get() {
        return v.clone();
    }
    let dir = effective_data_root(&state).join("dictionaries");
    let short = dictionary_fingerprint_for(&dir);
    tracing::info!("dictionary fingerprint {} for {}", short, dir.display());
    DICT_FINGERPRINT.get_or_init(|| short).clone()
}

/// One-click migrate: copy the CURRENT data subtrees (MIGRATED_SUBTREES — models/cache/
/// dictionaries/runtimes/training; see each subtree's rationale below) into `new_dir`, VERIFY the
/// copy (every file present with the same size), then persist it as the data dir. Takes effect on
/// restart. S68c: the OLD tree is marked (`pending_delete_dir`) and reclaimed automatically on the
/// next startup — most users never found the old copy to delete it, leaving C: full. Nothing is
/// deleted before a verified replica exists AND the app actually boots on the new root
/// (spawn_pending_data_dir_delete); an unverified copy aborts here with config untouched.
///
/// Subtree notes (why each is in MIGRATED_SUBTREES):
/// - dictionaries (② S58): stage1 G2P dictionaries — leaving them behind would fake-OOV every
///   zh/en/de/fr/es/it lyric after a migration (audit MAJOR).
/// - runtimes (S42): lib.rs roots pyenv on the resolved data dir — leaving packs behind would make
///   every installed pack "vanish" after migration; `.staging` (torn/resumable installs) skipped.
/// - training (S61 recon gap): workspaces resolve off the SAME data dir — not copying them silently
///   stranded every checkpoint + dataset while 续训/共享池 resolved against the NEW (empty) tree.
#[tauri::command]
pub async fn migrate_data_dir(state: State<'_, Arc<AppState>>, new_dir: String) -> Result<(), String> {
    let new = std::path::PathBuf::from(new_dir.trim());
    if new.as_os_str().is_empty() {
        return Err("Empty target directory".into());
    }
    // S61: a live training run writes checkpoints/features mid-copy — the migrated tree would be
    // torn (and the workspace copy is exactly what a running trainer mutates).
    if state.task_active("training") {
        return Err("TRAINING_ACTIVE".into());
    }
    // §user S68c round 2: ONE migration per session, keyed on a PROCESS-LOCAL flag — not on the
    // pending-reclaim queue. Restarting genuinely unlocks it (new process), while an old root
    // stuck on an unplugged drive keeps its queue entry WITHOUT locking migration forever. The
    // Settings button disables itself via migrate_pending_restart; this is the backend backstop.
    if MIGRATED_THIS_SESSION.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("MIGRATE_RESTART_REQUIRED".into());
    }
    let data_root = effective_data_root(&state).to_path_buf();
    let target = new.clone();
    let src_root = data_root.clone();
    // The copy reaches tens of GB — run it off the event loop so the UI stays responsive.
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&target).map_err(|e| format!("Create target: {e}"))?;
        // Refuse a target nested inside the data root (or vice versa) — copying a tree into itself
        // recurses forever.
        let canon_target = std::fs::canonicalize(&target).map_err(|e| format!("Resolve target: {e}"))?;
        let canon_root = std::fs::canonicalize(&src_root).unwrap_or_else(|_| src_root.clone());
        if canon_target.starts_with(&canon_root) || canon_root.starts_with(&canon_target) {
            return Err("Target directory overlaps the current data directory".into());
        }
        // S68d disk preflight: refuse up front with real numbers instead of dying
        // mid-copy after half an hour. Per-file same-path credit (a retried migration
        // re-needs nothing for files already copied); probe failure = fail open.
        let mut needed: u64 = 0;
        for name in MIGRATED_SUBTREES {
            needed = needed.saturating_add(migrate_tree_needed(
                &src_root.join(name),
                &target.join(name),
                skips_dot_top(name),
                migrate_skip_top(name),
            ));
        }
        if let Some(free) = crate::util::free_bytes_at(&canon_target) {
            if free < needed {
                return Err(format!(
                    "MIGRATE_DISK_FULL: {} MB needed, {} MB free at {}",
                    needed / 1_000_000,
                    free / 1_000_000,
                    target.display()
                ));
            }
        }
        for name in MIGRATED_SUBTREES {
            copy_dir_all(&src_root.join(name), &target.join(name), skips_dot_top(name), migrate_skip_top(name))
                .map_err(|e| format!("Copy {name}: {e}"))?;
        }
        // S68c: the old tree gets auto-deleted after this — a silent copy gap must therefore fail
        // the migration LOUDLY here (config untouched, old root stays authoritative) instead of
        // surfacing later as lost data.
        let mut checked = 0u64;
        for name in MIGRATED_SUBTREES {
            checked += verify_dir_copy(&src_root.join(name), &target.join(name), skips_dot_top(name), migrate_skip_top(name))
                .map_err(|e| format!("MIGRATE_VERIFY_FAILED: {e}"))?;
        }
        tracing::info!("data-dir migration verified: {} files intact under {}", checked, target.display());
        Ok(())
    })
    .await
    .map_err(|e| format!("Copy task failed: {e}"))??;
    {
        let _g = CONFIG_LOCK.lock();
        let mut cfg = load_config(&state.app_dir).unwrap_or_default();
        cfg.data_dir = Some(new.to_string_lossy().to_string());
        let old_s = data_root.to_string_lossy().to_string();
        if !cfg.pending_delete_dirs.iter().any(|p| p == &old_s) {
            cfg.pending_delete_dirs.push(old_s);
        }
        save_config(&state.app_dir, &cfg).map_err(|e| format!("Save config: {e}"))?;
    }
    MIGRATED_THIS_SESSION.store(true, std::sync::atomic::Ordering::SeqCst);
    tracing::info!(
        "Migrated data dir → {} (restart to apply; old tree {} queued for reclaim at next startup)",
        new.display(),
        data_root.display()
    );
    Ok(())
}

/// §user S68c: has a migration completed in THIS process (⇒ button locks until the restart)?
/// Process-local on purpose — a queued-but-unreachable old root (unplugged drive) must NOT keep
/// migration locked across sessions.
static MIGRATED_THIS_SESSION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Serializes load-modify-save transactions on config.json between the migrate command (queue
/// APPEND) and the reclaim worker (queue REMOVE) — unsynchronized last-writer-wins would drop
/// whichever entry the other side just wrote.
static CONFIG_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

#[tauri::command]
pub fn migrate_pending_restart() -> bool {
    MIGRATED_THIS_SESSION.load(std::sync::atomic::Ordering::SeqCst)
}

/// S68c: finish data-dir migrations on the first startup that runs on the NEW root — for each
/// queued old root: delta-sync stragglers old→new (writes that landed old-side between the
/// migration copy and the restart), then reclaim it. Runs on a background thread: an old tree can
/// be tens of GB and NOTHING in the new session references it (deleting it in the migrating
/// session instead would collide with live handles — ONNX session mmaps, asset-protocol reads).
///
/// Deletion is scoped to MIGRATED_SUBTREES — NEVER the root itself unless it ends up empty: the
/// legacy-AppData root can also house `logs\` (dev builds always; release builds until the S68e
/// log migration has moved them — possibly THIS session's still-writing worker) and other
/// identifier-dir state. A subtree whose delta-sync had ANY failure is kept whole (data beats
/// disk space); bundled dictionaries under the default root are kept too. Per-entry single
/// attempt: a PROCESSED entry leaves the queue even if some subtrees were kept (WARNed with
/// paths) — retrying forever would re-run the delta-sync every boot and could resurrect files the
/// user deleted from the new tree since. An entry stays queued (retried next boot) only while it
/// is genuinely UNREACHABLE: its drive unmounted, or a global postpone (resolver fell back off
/// the target / autosave recovery pending / a sibling live instance exists).
pub fn spawn_pending_data_dir_delete(app_dir: std::path::PathBuf, active_data_dir: std::path::PathBuf) {
    let Some(cfg) = load_config(&app_dir) else { return };
    let entries = cfg.pending_delete_dirs.clone();
    if entries.is_empty() {
        return;
    }
    // A sibling live instance (no single-instance guard exists; double-launch is a supported
    // reality — see crashlog) may still be ROOTED ON an old tree: the classic shape is
    // "migrated, chose Restart Later, then launched a second copy". Deleting under its feet
    // would orphan everything it keeps writing old-side. Postpone; the queue survives.
    if crate::crashlog::other_instance_alive() {
        tracing::warn!("data-dir reclaim postponed: another live instance detected");
        return;
    }
    // Only reclaim when this session actually ROOTS on the configured migration target. If the
    // resolver fell back (new drive unplugged → default dir), deleting old trees would orphan
    // the user's data behind an empty fallback — keep the queue and retry on a later boot.
    let configured = cfg.data_dir.as_deref().map(std::path::PathBuf::from);
    let active_is_target = configured
        .map(|c| {
            let ca = std::fs::canonicalize(&active_data_dir).unwrap_or_else(|_| active_data_dir.clone());
            let cc = std::fs::canonicalize(&c).unwrap_or(c);
            ca == cc
        })
        .unwrap_or(false);
    if !active_is_target {
        tracing::warn!(
            "data-dir reclaim postponed: active root {} is not the configured migration target",
            active_data_dir.display()
        );
        return;
    }
    // Same philosophy as the usp_work startup sweep (lib.rs): a pending autosave recovery may
    // reference media by ABSOLUTE paths under an OLD root (project opened before the restart).
    // Reclaiming now would break the recovery — postpone to a boot with no recovery pending
    // (the queue survives; delta-sync will still carry stragglers over then).
    if app_dir.join("autosave.json").exists() {
        tracing::warn!("data-dir reclaim postponed: autosave recovery pending");
        return;
    }
    std::thread::spawn(move || {
        let mut done: Vec<String> = Vec::new();
        for old in &entries {
            if reclaim_one_root(&app_dir, &active_data_dir, old) {
                done.push(old.clone());
            }
        }
        if done.is_empty() {
            return;
        }
        // Remove ONLY the processed entries, under the config write lock — a migration running
        // concurrently in this session appends its own entry, and an unsynchronized
        // load-modify-save here would drop it.
        let _g = CONFIG_LOCK.lock();
        let mut cfg = load_config(&app_dir).unwrap_or_default();
        cfg.pending_delete_dirs.retain(|p| !done.contains(p));
        // ★S133 — the deliberate-delete list only exists to protect against a queued old root.
        // With the queue empty it can never do anything again, so it goes rather than growing
        // forever. (`record_deliberate_delete` is a no-op in that state for the same reason.)
        if cfg.pending_delete_dirs.is_empty() {
            cfg.deleted_since_migration.clear();
        }
        if let Err(e) = save_config(&app_dir, &cfg) {
            tracing::warn!("data-dir reclaim: failed to update queue: {e}");
        }
    });
}

/// Reclaim a single queued old root (sync stragglers → delete MIGRATED_SUBTREES → rmdir-if-empty).
/// Returns true when the entry is PROCESSED (drop from queue), false to keep it queued for a
/// later boot (drive unmounted).
///
/// ⛔ `pub` only so `tests/dictionary_two_writers.rs` can drive it (S141 §E2E-D3): the dangerous
/// half of S109 is the ORDER of the two dictionary writers, and pinning it at the loader needs its
/// own process — `set_dict_dir` is first-call-wins and the lib test binary already claimed it.
/// Production callers are all in this module; `sync_bundled_dictionaries` and
/// `dictionary_fingerprint_for` are `pub` for the same reason.
pub fn reclaim_one_root(app_dir: &std::path::Path, active_data_dir: &std::path::Path, old: &str) -> bool {
    let old_p = std::path::PathBuf::from(old);
    if !old_p.exists() {
        // "Already deleted" vs "its DRIVE isn't mounted": an old root on a removable/USB or
        // network drive reads as missing while unplugged — dropping the entry then would strand
        // its subtrees forever once the drive returns. Keep it queued while even the path's root
        // component is absent; only a present drive with a missing tree counts as gone.
        if let Some(drive) = old_p.ancestors().filter(|p| !p.as_os_str().is_empty()).last() {
            if !drive.exists() {
                tracing::warn!(
                    "data-dir reclaim postponed: drive {} of old tree {} is not mounted",
                    drive.display(),
                    old
                );
                return false;
            }
        }
        tracing::info!("data-dir reclaim: old tree {} already gone", old);
        return true;
    }
    // Self-protection: never touch a tree that IS (or contains / is contained by) the active
    // root — a hand-edited config could alias them.
    let canon_old = std::fs::canonicalize(&old_p).unwrap_or_else(|_| old_p.clone());
    let canon_active = std::fs::canonicalize(active_data_dir).unwrap_or_else(|_| active_data_dir.to_path_buf());
    if canon_old.starts_with(&canon_active) || canon_active.starts_with(&canon_old) {
        tracing::warn!("data-dir reclaim skipped: {} overlaps the active data dir", old);
        return true;
    }
    // The NSIS-bundled dictionaries live at <install>\data\dictionaries — INSIDE the default
    // data root. When migrating away from the default root, deleting that subtree would strip
    // a bundled resource and make bundled_integrity_report cry "installation incomplete" on
    // every launch (S68c review major). ~18 MB — keep it; every other subtree is user data.
    let old_is_default_root = canon_old
        == std::fs::canonicalize(app_dir.join("data")).unwrap_or_else(|_| app_dir.join("data"));
    // S168 (reviewed): the reserved-dir keep below must fire ONLY when the old root IS the
    // install root — pre-fix migrations seeded stale utai_train/assets copies into ordinary
    // data roots (the copier had no skip then), and keying the keep on mere presence would
    // strand those copies forever while logging a fully-successful reclaim.
    let old_is_install_root = canon_old
        == std::fs::canonicalize(app_dir).unwrap_or_else(|_| app_dir.to_path_buf());
    // Derived from tauri.conf.json (ONE authority, same as the sync and the fingerprint) — never a
    // hand-kept sixth copy of the file list.
    //
    // S110: each name goes in TWICE — `fr.tsv` and `fr.tsv.syncing`. The second spelling is the temp
    // path `sync_bundled_dictionaries` stages through in this very directory, so carrying a torn
    // straggler of that name out of the old root lets the two writers collide on one path (full
    // mechanism in `sync_dir_delta`'s doc). It is NOT a defence-in-depth extra: `fr.tsv.syncing` is
    // a real file a previous boot can leave behind, and the skip predicate is exact-match.
    let bundled_names: Vec<String> = bundled_dictionary_targets()
        .iter()
        .filter_map(|t| std::path::Path::new(t).file_name().map(|n| n.to_string_lossy().to_string()))
        .flat_map(|n| [format!("{n}.syncing"), n])
        .collect();
    // S168: the bundled code dirs belong to the INSTALL, not to the data root being
    // reclaimed — syncing them over would seed a stale trainer copy into the new root.
    let reserved_names: Vec<String> = crate::training::tproject::RESERVED_TRAINING_DIRS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut synced = 0u64;
    let mut freed = 0u64;
    let mut kept: Vec<String> = Vec::new();
    // The old root's training/ is in whatever layout it had when it was last active, while
    // the ACTIVE root has just been folded into the project layout — and per-file merging
    // across the two shapes is the one thing that produces an unrecoverable tree. Fold the old
    // root first (pure renames, idempotent, rolls itself back on failure): once both sides are
    // project-shaped, the ordinary per-file delta-sync is correct again and the subtree can be
    // reclaimed as it always was. Skipping it instead would leave the single biggest subtree
    // permanently un-merged AND un-deleted, with the queue entry consumed either way.
    // ★§F2⒝ ④d 笔 2 —— **整条链**,与开机走的是同一个函数。这里的每一步都要跑,理由是
    // `SyncLevel::Slots` 逐**数字**比较槽 layout:旧根比活根少折一档,就整槽拒绝合并,于是
    // 最大的那棵子树既不合并也不删除。以前这里是抄过来的三行,而「活根加了一档、这里忘了」
    // 长得跟一次遗忘一模一样 —— 现在漏不掉了。
    crate::training::migrate_layouts(&old_p);
    // ⛔★★S133 §F2⒝ ④e — BEFORE the delta sync: drop from the OLD copy everything the user
    // deleted on purpose since it was queued. Otherwise the sync below copies it straight back —
    // every refusal in `sync_dir_delta` hangs on `to.exists()`, and a just-deleted path does not
    // exist on the destination, so the whole subtree falls through to a per-file recursion that
    // recreates it and counts it as `copied`. The user then sees a run they explicitly deleted
    // reappear, with the log saying 「freed X MB」.
    //
    // ⚠ Removing it here rather than skipping it in the sync is deliberate: the old subtree is
    // going to be `remove_dir_all`'d at the end of this very function anyway, so this only makes
    // that happen a few lines earlier — and it keeps `sync_dir_delta`'s rule set (which
    // `delta_would_write` MUST mirror exactly) from growing a second opinion.
    let deliberate: Vec<String> = load_config(app_dir)
        .map(|c| c.deleted_since_migration)
        .unwrap_or_default();
    for rel in &deliberate {
        let victim = old_p.join(rel);
        if !victim.exists() {
            continue;
        }
        match crate::util::remove_dir_all_robust(&victim) {
            Ok(()) => tracing::info!(
                "data-dir reclaim: {} was deleted on purpose — dropping the old copy too",
                victim.display()
            ),
            // Loud: leaving it means the sync below resurrects it.
            Err(e) => tracing::warn!(
                "data-dir reclaim: could not drop the old copy of the deliberately deleted {} \
                 ({e}) — it may be copied back",
                victim.display()
            ),
        }
    }
    for name in MIGRATED_SUBTREES {
        let sub = old_p.join(name);
        if name == "training" {
            crate::training::tproject::RECLAIM_TOUCHING_TRAINING.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        // S109: the bundled TSVs are the ONE subtree whose authority is the install, not the old
        // root — carrying them over would undo the sync `lib.rs` performs five lines AFTER it
        // spawns this thread (S110 correction: the original wording had that order backwards, which
        // read as "the fresh bytes are already down" — they may not be. The rule does not depend on
        // it; see `sync_dir_delta`'s doc for why the version argument is the load-bearing one, and
        // for the full mechanism). Note this is about the COPY; the `old_is_default_root` branch
        // below only governs the DELETE.
        let skip_top: &[String] = match name {
            "dictionaries" => &bundled_names,
            // S168: never carry the bundled code dirs (utai_train/assets) out of an old root
            // that happened to be the install root.
            "training" => &reserved_names,
            _ => &[],
        };
        let (c, sync_failed) = sync_dir_delta(
            &sub,
            &active_data_dir.join(name),
            skips_dot_top(name),
            if name == "training" { SyncLevel::Projects } else { SyncLevel::Plain },
            skip_top,
        );
        if name == "training" {
            crate::training::tproject::RECLAIM_TOUCHING_TRAINING.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        synced += c;
        if !sub.exists() {
            continue;
        }
        if name == "dictionaries" && old_is_default_root {
            tracing::info!("data-dir reclaim: keeping {} (bundled install resource)", sub.display());
            continue;
        }
        // A straggler that could not be carried over must never be deleted with its tree —
        // keep the whole subtree and say so (space stays used; data survives).
        if sync_failed > 0 {
            kept.push(format!("{} ({sync_failed} unsynced file(s))", sub.display()));
            continue;
        }
        // S168: when the OLD root was the install root itself, training/ holds the bundled
        // trainer code (utai_train/assets) next to the projects — deleting the subtree
        // wholesale would take the trainer with it, and the app would keep running until the
        // next training/self-test failed far from the cause (ENVTEST_SCRIPT_MISSING). Delete
        // the children individually and leave the reserved dirs to the install they belong to.
        if name == "training"
            && old_is_install_root
            && crate::training::tproject::RESERVED_TRAINING_DIRS
                .iter()
                .any(|r| sub.join(r).is_dir())
        {
            if let Ok(rd) = std::fs::read_dir(&sub) {
                for child in rd.flatten() {
                    let cname = child.file_name().to_string_lossy().into_owned();
                    if crate::training::tproject::is_reserved_training_dir(&cname) {
                        tracing::info!(
                            "data-dir reclaim: keeping {} (bundled install resource)",
                            child.path().display()
                        );
                        continue;
                    }
                    let p = child.path();
                    let size = if p.is_dir() {
                        crate::commands::storage::dir_size(&p)
                    } else {
                        std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0)
                    };
                    let removed = if p.is_dir() {
                        std::fs::remove_dir_all(&p)
                    } else {
                        std::fs::remove_file(&p)
                    };
                    match removed {
                        Ok(()) => freed += size,
                        Err(e) => kept.push(format!("{} (locked: {e})", p.display())),
                    }
                }
            }
            continue;
        }
        let size = crate::commands::storage::dir_size(&sub);
        match std::fs::remove_dir_all(&sub) {
            Ok(()) => freed += size,
            Err(e) => {
                kept.push(format!("{} (locked: {e})", sub.display()));
            }
        }
    }
    // Remove the old root only when nothing else lives there (a plain data dir); the
    // legacy-AppData root keeps logs/window-state and stays.
    if std::fs::read_dir(&old_p).map(|mut d| d.next().is_none()).unwrap_or(false) {
        let _ = std::fs::remove_dir(&old_p);
    }
    if kept.is_empty() {
        tracing::info!(
            "data-dir reclaim: freed {} MB from {} ({} straggler file(s) synced first)",
            freed / (1024 * 1024),
            old,
            synced
        );
    } else {
        tracing::warn!(
            "data-dir reclaim: freed {} MB from {} ({} straggler(s) synced); KEPT (delete manually once confirmed): {}",
            freed / (1024 * 1024),
            old,
            synced,
            kept.join("; ")
        );
    }
    true
}

/// S68c (§user): install-completeness report for the NSIS-bundled files, run by the startup
/// component check (which already fires on the first launch after every update). The expected set
/// is parsed out of tauri.conf.json's OWN `bundle.resources` map (compiled in via include_str!) —
/// zero drift with what the installer actually ships. Repair path for these files is a reinstall
/// (they are not in any downloadable pack); the dialog says so instead of pretending to self-heal.
#[derive(serde::Serialize)]
pub struct BundledIntegrity {
    /// Install-relative resource paths that are absent or empty (files: len==0; dirs: no entries).
    pub missing: Vec<String>,
    /// Release build is not configured to load the Android-bundled ORT. False in debug builds.
    pub ort_fallback: bool,
}

#[tauri::command]
pub fn bundled_integrity_report(state: State<'_, Arc<AppState>>) -> BundledIntegrity {
    // Dev builds run from the repo, not an installed tree — the bundled layout doesn't exist.
    if cfg!(debug_assertions) {
        return BundledIntegrity { missing: Vec::new(), ort_fallback: false };
    }
    let mut missing = Vec::new();
    static CONF: &str = include_str!("../../tauri.conf.json");
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(CONF) {
        if let Some(res) = v.pointer("/bundle/resources").and_then(|r| r.as_object()) {
            for target in res.values().filter_map(|t| t.as_str()) {
                let p = state.app_dir.join(target.trim_end_matches('/'));
                let ok = if target.ends_with('/') {
                    std::fs::read_dir(&p).map(|mut d| d.next().is_some()).unwrap_or(false)
                } else {
                    std::fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)
                };
                if !ok {
                    missing.push(target.to_string());
                }
            }
        }
    }
    if !missing.is_empty() {
        tracing::warn!("bundled-file integrity: {} resource(s) missing/empty: {}", missing.len(), missing.join(", "));
    }
    let ort_fallback = crate::ORT_LOADED_BUILD.get().copied() != Some(crate::ANDROID_ORT_BUILD);
    if ort_fallback {
        tracing::warn!(
            "bundled-file integrity: ORT loaded from a fallback source ({:?}) — bundled runtime unusable?",
            crate::ORT_LOADED_BUILD.get()
        );
    }
    BundledIntegrity { missing, ort_fallback }
}

/// Remote mirror list (mirrors.json on the utai-runtimes HF dataset; hf-mirror twin).
/// Public GH proxies rot in 6-18 months — shipped builds refresh their preset list from
/// here (frontend caches it; builtin list is the offline fallback). Schema gate = `schema: 1`.
const MIRROR_LIST_URLS: [&str; 4] = [
    "https://huggingface.co/datasets/yasoukyoku/utai-runtimes/resolve/main/mirrors.json",
    "https://hf-mirror.com/datasets/yasoukyoku/utai-runtimes/resolve/main/mirrors.json",
    // S168: the two HF rows above are ONE network path in practice (hf-mirror 308s straight
    // back to huggingface.co for this dataset), and mirrors.json is the very file that
    // carries the gh proxy list — a copy on the GH packs release breaks that bootstrap
    // circle for a client that can reach a gh proxy but not HF. Proxy row first: the client
    // that needs this fallback is precisely the one that cannot reach github.com directly.
    "https://gh-proxy.com/https://github.com/yasoukyoku/UtaiSynthesizer/releases/download/packs-v1/mirrors.json",
    "https://github.com/yasoukyoku/UtaiSynthesizer/releases/download/packs-v1/mirrors.json",
];

#[tauri::command]
pub async fn fetch_mirror_list() -> Result<serde_json::Value, String> {
    let client = crate::download::client().map_err(|e| e.to_string())?;
    // S170: EVERY exit of this loop says something. Before, only the transport-error case did —
    // a timeout, a non-2xx, an unreadable body, a proxy interstitial that isn't JSON, and "all four
    // candidates failed" were all completely silent, so the product fell back to the built-in
    // mirror list with no trace of why. Per-route outcomes stay at debug (same level as the one
    // line that already existed, and community logs do carry DEBUG); the all-failed summary is a
    // WARN because it fires at most once per call and is the line a reader actually needs.
    for url in MIRROR_LIST_URLS {
        let fut = client.get(url).send();
        match tokio::time::timeout(std::time::Duration::from_secs(8), fut).await {
            Ok(Ok(resp)) => {
                let status = resp.status();
                if !status.is_success() {
                    tracing::debug!("mirrors.json from {url}: HTTP {status} — trying the next source");
                    continue;
                }
                match resp.bytes().await {
                    Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                        Ok(v) => {
                            if v.get("schema").and_then(|s| s.as_i64()) == Some(1) {
                                tracing::info!("mirrors.json: loaded from {url}");
                                return Ok(v);
                            }
                            tracing::warn!("mirrors.json from {url}: unexpected schema — ignored");
                        }
                        // A gh proxy answering 200 + its own HTML interstitial lands here — the same
                        // poisoned-proxy shape download.rs guards against (DOWNLOAD_HTML_RESPONSE).
                        Err(e) => tracing::debug!(
                            "mirrors.json from {url}: body is not JSON ({e}) — likely a proxy interstitial"
                        ),
                    },
                    Err(e) => tracing::debug!("mirrors.json from {url}: body read failed ({e})"),
                }
            }
            Ok(Err(e)) => tracing::debug!("mirrors.json fetch failed via {url}: {e}"),
            Err(_) => tracing::debug!("mirrors.json from {url}: no response within 8s"),
        }
    }
    tracing::warn!(
        "mirrors.json: all {} sources failed — using the built-in mirror list (presets may be stale)",
        MIRROR_LIST_URLS.len()
    );
    Err("MIRROR_LIST_UNAVAILABLE".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn retired_desktop_preferences_preserve_data_root_and_pending_migration() {
        use serde_json::json;
        let app = std::env::temp_dir().join(format!("utai_legacy_ep_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&app).unwrap();
        let path = config_path(&app);
        for device in [
            json!("cuda"),
            json!("directml"),
            json!({"cuda": {"device_id": 2}}),
            json!({"directml": {"device_id": 1}}),
            json!("cpu"),
        ] {
            let expected = if device == "cpu" { "cpu" } else { "auto" };
            let old = json!({
                "device": device,
                "data_dir": "/storage/utai",
                "auto_gpu": 2,
                "cuda_mem_limit_mb": 4096,
                "pending_delete_dirs": ["/storage/old"],
                "deleted_since_migration": ["training/old-run"],
            });
            std::fs::write(&path, old.to_string()).unwrap();
            let cfg = load_config(&app).expect("old config is valid, not corrupt");
            save_config(&app, &cfg).unwrap();
            let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(written["device"], expected);
            for key in ["data_dir", "pending_delete_dirs", "deleted_since_migration"] {
                assert_eq!(written[key], old[key], "preserve {key}");
            }
            assert!(written.get("auto_gpu").is_none());
            assert!(written.get("cuda_mem_limit_mb").is_none());
            assert_eq!(std::fs::read_dir(&app).unwrap().count(), 1, "no corrupt backup");
        }
        std::fs::remove_dir_all(app).unwrap();
    }

    /// ⛔★★S170 ⓐ —— 一次解析失败就把整份配置永久覆盖成默认值。
    ///
    /// 现场日志(2026-09-09,0.12.2,RTX 2060 + DirectML build)里 config.json 报
    /// `expected value at line 1 column 1`,而「`load_config` 失败 → `unwrap_or_default()` →
    /// `save_config`」这一串在五个调用点上一模一样(989 / 1107 / 1132 / 2097 / 2199)⇒ **第一次
    /// 读失败就把用户那份原件覆盖掉**,而 `save_config` 上那行注释还写着 temp+rename 能保证
    /// 「never clobber」。丢的不只是设备偏好:`data_dir` 也在这个文件里(settings.rs:113-116),
    /// 对搬过数据根的用户 = **模型整体消失**。
    ///
    /// ⚠ 这条钉的是**字节不许丢**,不是「不许回落到默认」—— 回落是必须的(总得启动),
    /// **可恢复性**才是要求。
    /// ⚠ 阴性对照在同一条测试里**先**跑:一份正常配置走同一条路径不许被搬走。没有它,下面
    ///    那条断言可能只是在测「隔离区无条件生效」(S92p 那条「夹具是空的」血训)。
    /// ⛔ 刻意不断言 `CONFIG_ISSUE` —— 它是进程级 OnceLock,谁先写谁赢,断言它等于往测试
    ///    二进制里种一个共享状态(本仓为此付过代价,见 s115 那条的末尾注释)。
    #[test]
    fn s170_an_unreadable_config_is_moved_aside_instead_of_being_overwritten() {
        let app = std::env::temp_dir().join(format!("utai_cfg_clobber_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&app).unwrap();

        // ── 阴性对照:正常配置走同一条路径,必须原样留在原地 ──────────────────────
        save_config(&app, &AppConfig { device: DeviceConfig::Cpu, ..Default::default() }).unwrap();
        let round = load_config(&app).expect("刚写出去的配置必须读得回来");
        assert!(matches!(round.device, DeviceConfig::Cpu));
        save_config(&app, &round).unwrap();
        assert!(
            !app.join("config.json.corrupt-1").exists(),
            "阴性对照失效:隔离区对【正常】配置也生效了 ⇒ 下面那条断言什么也证明不了"
        );

        // ── 真身:日志里那一族(NUL 填充 / 二进制垃圾,指纹都是 line 1 column 1)──────
        let wreck: Vec<u8> = vec![0u8; 64];
        std::fs::write(config_path(&app), &wreck).unwrap();
        // 启动时真正跑的就是这两行
        let cfg = load_config(&app).unwrap_or_default();
        // ⛔ 归因断言(S170 变异探针实测补上的):隔离必须**在读这一侧**就已经发生。
        //    `save_config` 自己也有一道(纵深防御),所以只断言最终结果的话,把 `load_config`
        //    里的隔离整个删掉这条测试**照样绿** —— 实测过,它当时确实没红。一条不能归因到
        //    某一条路径的闸,就是本仓第一条铁律点名的那种闸。
        assert!(
            app.join("config.json.corrupt-1").is_file(),
            "隔离没有发生在【读】这一侧 —— 那就只剩 save_config 一道,而 load_config 的\r
             调用点里有 4 个根本不会走到 save_config"
        );
        save_config(&app, &cfg).expect("回落到默认之后仍然必须能起来");

        let backup = app.join("config.json.corrupt-1");
        assert!(
            backup.is_file(),
            "用户那份 config.json 被默认值覆盖了,一份备份都没留 —— data_dir 跟着一起没了"
        );
        assert_eq!(
            std::fs::read(&backup).unwrap(),
            wreck,
            "备份里不是原件的字节 —— 搬运这一步自己把证据改了"
        );
        assert!(
            load_config(&app).is_some(),
            "隔离之后必须能正常起来(回落到默认是对的,不可恢复才是 bug)"
        );
        let _ = std::fs::remove_dir_all(&app);
    }

    /// ⛔★★S170 ⓐ 的**错误分支** —— 「搬不动」这一支必须被真正触发过一次。
    ///
    /// 本项目的规矩:**一条从没被执行过的错误分支就是一条空判据**。隔离区搬不动的真实成因是
    /// 只读目录 / 杀软句柄锁,两者都没法在测试里可靠造出来;**槽位耗尽走的是同一支**,而且是
    /// 确定性的、跨平台的(不依赖权限、不依赖文件锁、不依赖任何计时)。
    ///
    /// 它同时钉住那条更重要的话:搬不动时**宁可让写入失败,也不许覆盖**。
    /// ⚠ 这里刻意把 20 重写一遍而不是引用 `MAX_CONFIG_QUARANTINE_SLOTS`:引用它的话,
    ///    把常量改小仍然绿(还是耗尽),改**大**则会让隔离在第 21 槽成功 ⇒ 本测试当场红。
    ///    红是安全方向,而且报文会直接告诉你常量动过了。
    #[test]
    fn s170_a_config_that_cannot_be_moved_aside_refuses_the_write_instead_of_losing_it() {
        let app = std::env::temp_dir().join(format!("utai_cfg_locked_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&app).unwrap();
        for n in 1..=20u32 {
            std::fs::write(app.join(format!("config.json.corrupt-{n}")), b"taken").unwrap();
        }
        let wreck = b"\xff\xfe<not json>".to_vec();
        std::fs::write(config_path(&app), &wreck).unwrap();

        let err = save_config(&app, &AppConfig::default()).expect_err(
            "搬不动的时候写入必须失败 —— 成功就意味着它刚刚覆盖了用户唯一的那份原件",
        );
        assert!(
            err.to_string().contains("CONFIG_UNREADABLE_LOCKED"),
            "拒绝了,但没有给出可归因的 CODE(前端只会看到一句裸英文):{err}"
        );
        assert_eq!(
            std::fs::read(config_path(&app)).unwrap(),
            wreck,
            "拒绝写入之后原件必须一字节未动"
        );
        let _ = std::fs::remove_dir_all(&app);
    }

    /// ⛔S170 ⓑ —— UTF-8 BOM 不是损坏。
    ///
    /// PowerShell 5.1 的 `Out-File -Encoding utf8` 与记事本的「UTF-8 with BOM」都会在文件头写
    /// `EF BB BF`,serde_json 直接拒绝,报 `expected value at line 1 column 1` —— **正是现场
    /// 日志里的那一句**。⇒ 任何用这两个 Windows 自带工具碰过 config.json 的用户,从此每次启动
    /// 都被判死,而且(在 ⓐ 修好之前)当场被覆盖成默认值。
    /// RFC 8259 §8.1 说解析器【可以】忽略它;在 Windows 上我们必须忽略。
    ///
    /// ⚠ BOM 的三个字节在这里**刻意重写一遍**,而不是引用 `UTF8_BOM`:引用它的话,把常量打错
    ///    一位(比如 EF BB BE)会让生产代码什么都不剥,而这条测试照样绿 —— 一条自证的空闸。
    /// ⚠ 阴性对照在同一条测试里:BOM 之外真正的非 UTF-8 仍然必须判为不可读,否则这一刀就只是
    ///    把编码校验关掉了。
    #[test]
    fn s170_a_utf8_bom_is_not_corruption() {
        let app = std::env::temp_dir().join(format!("utai_cfg_bom_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&app).unwrap();

        let mut bytes = vec![0xEFu8, 0xBB, 0xBF];
        bytes.extend_from_slice(
            br#"{"device":"cpu","data_dir":"D:\\UtaiData","cuda_mem_limit_mb":0}"#,
        );
        std::fs::write(config_path(&app), &bytes).unwrap();

        let cfg = load_config(&app)
            .expect("带 BOM 的 config.json 仍然是一份合法配置(记事本 / PowerShell 5.1 就这么写)");
        assert_eq!(cfg.device, crate::inference::engine::DeviceConfig::Cpu);
        assert_eq!(
            cfg.data_dir.as_deref(),
            Some(r"D:\UtaiData"),
            "data_dir 才是这条的要害:丢了它 = 用户的模型整体消失"
        );
        assert!(
            !app.join("config.json.corrupt-1").exists(),
            "BOM 被当成损坏搬走了 ⇒ 一份本来完好的配置被隔离,用户的 data_dir 跟着没了"
        );

        // 阴性对照:BOM 之外真正的非 UTF-8 仍然必须判为不可读
        std::fs::write(config_path(&app), [0xFFu8, 0xFE, 0x7B, 0x00]).unwrap();
        assert!(
            load_config(&app).is_none(),
            "阴性对照失效:非 UTF-8 的字节也被当成了合法配置 —— 这一刀把编码校验关掉了"
        );
        let _ = std::fs::remove_dir_all(&app);
    }

    /// ⛔S170 ⓒ —— 配置落盘必须先持久化,再改名。
    ///
    /// temp+rename 保证的是**原子性**(不会写半截),不是**持久性**:NTFS 记录临时文件的新
    /// **长度**而不记录它的**数据**,所以掉电窗口内 rename 可以把一份长度正确、内容全 NUL 的
    /// 文件公布成正式 config.json —— 解析出来正是 `expected value at line 1 column 1`。
    /// ⚠ **如实登记:这条机理零观测**,同一个指纹也来自 BOM(那一条有观测)。它照样值得修,
    ///   因为代价是一次 flush,而它防的失败不可恢复。
    ///
    /// ⚠⚠ 这是一条**结构断言**,不是行为断言:fsync 在进程内没有任何可观测量,而本项目禁止用
    ///    毫秒级计时夹具论证(本批实测三把合成夹具测同一个量给出 4.4 / 11.4 / 17.9 ms = 4.2×)。
    ///    所以它钉的是「这一步还在,而且仍然排在 rename 之前」,形状照抄仓里既有的源文本闸
    ///    (`boot_steps_with_a_single_call_site_stay_wired_into_setup`),并且按本项目铁律把
    ///    **「闸找不到对象」与「对象丢了 sync」报成两种不同的红**。
    #[test]
    fn s170_the_config_write_is_durable_before_it_becomes_the_live_file() {
        static SRC: &str = include_str!("settings.rs");
        // ⛔ Walk LINES, never byte offsets into the raw text. This repo has no .gitattributes and
        // core.autocrlf is on, so settings.rs is 4996 CRLF / 0 bare LF and `include_str!` keeps
        // that verbatim — `SRC.find("\n}\n")` matches NOWHERE in this file. The first draft of
        // this gate did exactly that and would have died in its own `.expect` on every run, never
        // once reaching the assertions it advertises: a gate that never executes its own claim.
        // (`str::lines()` drops the trailing \r for us; the same two-step is already used by
        // `boot_steps_with_a_single_call_site_stay_wired_into_setup`, whose comment names the trap.)
        let lines: Vec<&str> = SRC.lines().map(str::trim_end).collect();
        let start = lines
            .iter()
            .position(|l| l.starts_with("fn save_config("))
            .expect(
                "闸瞎了:`save_config` 改名或消失了。重新指向它,别删这条闸 —— 它是仓里唯一会注意到\
                 『持久化那一步没了』的东西(rename 公布未落盘的数据 = 一份全 NUL 的 config.json)",
            );
        // 顶格的 `}` = 函数收尾(函数体内所有闭合花括号都是缩进的)。
        let end = start
            + lines[start..]
                .iter()
                .position(|l| *l == "}")
                .expect("闸瞎了:save_config 不再顶格收尾,扫描器读不懂它的边界了");
        let body: String = lines[start..=end]
            .iter()
            .filter(|l| !l.trim_start().starts_with("//"))
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        // 自检(S105):切出来的函数体必须像个函数体,否则下面的断言都是空的。
        assert!(
            body.contains("with_extension(\"json.tmp\")"),
            "闸瞎了:切出来的这段里没有临时文件那一步,说明切错了位置:\n{body}"
        );

        let sync = body.find("sync_all()").unwrap_or_else(|| {
            panic!(
                "save_config 不再在改名之前把临时文件刷到盘上。rename 只搬元数据:掉电窗口内\
                 公布出去的会是一份长度正确、内容全 NUL 的 config.json(指纹 `expected value \
                 at line 1 column 1`)。\n函数体:\n{body}"
            )
        });
        let rename = body.find("rename(").unwrap_or_else(|| {
            panic!(
                "save_config 不再用 rename 公布 —— 原子性本身没了(temp+rename 是它唯一的保证,\
                 那行注释就是这么写的)。\n函数体:\n{body}"
            )
        });
        assert!(
            sync < rename,
            "sync_all 排到了 rename 后面:先公布再持久化,窗口一点没关。\n函数体:\n{body}"
        );
    }

    use super::*;

    /// ⛔ §F2⒝ batch 2 — the data-root reclaim must never MERGE two training runs.
    ///
    /// The layout migration mints the legacy run's id deterministically per family, so two data
    /// roots that both went through it have `runs/<the same id>/` holding two DIFFERENT trainings.
    /// A per-file, newest-mtime-wins merge would interleave their `G_*.pth` / `D_*.pth` /
    /// `best_state.json` into one directory — the unrecoverable tree this function exists to
    /// prevent, one level below where the guard used to reach. A pool at the same depth DOES merge
    /// harmlessly, and that contrast is asserted here too: a rule that refused everything below a
    /// slot would be indistinguishable from this one on the run alone.
    #[test]
    fn a_reclaim_merges_pools_but_never_two_runs_with_the_same_id() {
        let base = std::env::temp_dir().join(format!("utai_sync_runs_{}", uuid::Uuid::new_v4()));
        let (old, new) = (base.join("old"), base.join("new"));
        let w = |p: std::path::PathBuf, body: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        // Both roots: the same project, the same family slot, both migrated (slot.json present),
        // both holding a run with the SAME id — but different weights.
        for (root, tag) in [(&old, "old"), (&new, "new")] {
            w(root.join("p1_aaaabbbb").join("project.json"), r#"{"id":"p1_aaaabbbb"}"#);
            w(root.join("p1_aaaabbbb").join("rvc").join("slot.json"), r#"{"layout":3}"#);
            w(root.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_1400.pth"), tag);
            w(root.join("p1_aaaabbbb/rvc/pools/pdeadbeef0000/dataset.fingerprint"), "same");
        }
        // …and one artifact that exists only in the OLD root, on each side of the rule
        w(old.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/D_1400.pth"), "old");
        w(old.join("p1_aaaabbbb/rvc/pools/pdeadbeef0000/0_gt_wavs/0.wav"), "old");

        let (_copied, failed) = sync_dir_delta(&old, &new, false, SyncLevel::Projects, &[]);

        assert!(failed > 0, "a colliding run must be REPORTED, not silently skipped — the caller \
                             deletes the old tree exactly when nothing failed");
        assert_eq!(
            std::fs::read_to_string(new.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_1400.pth"))
                .unwrap(),
            "new",
            "the destination run must be left exactly as it was"
        );
        assert!(
            !new.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/D_1400.pth").exists(),
            "…and nothing from the other training may leak into it: a G from one run beside a D \
             from another is a pair that resumes into garbage"
        );
        // the POOL at the same depth still merges — its content IS a function of its identity
        assert!(
            new.join("p1_aaaabbbb/rvc/pools/pdeadbeef0000/0_gt_wavs/0.wav").is_file(),
            "pools carry over as before; refusing them too would cost hours of preprocessing"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// ⛔ §F2⒝ batch 3 — the SAME id is not the same evidence any more, and reading it as such
    /// would strand every reclaim there is.
    ///
    /// `trun::legacy_run_id` is a pure function of the FAMILY while a slot holds one run, so the
    /// ordinary reclaim — `migrate_data_dir` copies the tree, queues the copy, and the new root is
    /// trained on afterwards — puts `runs/<the same id>/` on both sides BY CONSTRUCTION. Refusing on
    /// the name alone therefore makes every migrated slot report a failure, and one failure keeps
    /// the whole `training/` subtree: gigabytes that can never be freed again, under a warning that
    /// says they are two different trainings.
    ///
    /// So the refusal hangs on whether the old copy has anything to contribute. Both halves are
    /// asserted, because only the pair distinguishes the rule from "always allow" and from
    /// "always refuse" — the sibling test above is the other half.
    #[test]
    fn a_reclaim_frees_a_stale_copy_of_the_same_run() {
        let base = std::env::temp_dir().join(format!("utai_sync_same_{}", uuid::Uuid::new_v4()));
        let (old, new) = (base.join("old"), base.join("new"));
        let w = |p: std::path::PathBuf, body: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        for root in [&old, &new] {
            w(root.join("p1_aaaabbbb").join("project.json"), r#"{"id":"p1_aaaabbbb"}"#);
            w(root.join("p1_aaaabbbb").join("rvc").join("slot.json"), r#"{"layout":3}"#);
            w(root.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_1400.pth"), "same");
        }
        // the new root trained on: a checkpoint the old copy never saw. The old copy has NOTHING
        // the new one lacks, which is the whole point.
        w(new.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_2800.pth"), "newer");

        let (copied, failed) = sync_dir_delta(&old, &new, false, SyncLevel::Projects, &[]);

        assert_eq!(
            failed, 0,
            "a stale copy of the same run has nothing to carry over — reporting it keeps the whole \
             training subtree forever, and the id it collides on is a constant"
        );
        assert_eq!(copied, 0, "…and nothing may be written into the destination run either");
        assert!(
            !new.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_1400.pth.syncing").exists(),
            "no staging file may be left behind"
        );
        assert_eq!(
            std::fs::read_to_string(new.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_2800.pth"))
                .unwrap(),
            "newer"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// ⛔★★S133 §F2⒝ ④e —— **一份活根上已经改过的文件,不许被旧根那份盖回去。**
    ///
    /// 规则原本是「大小不同 **或** 源更新」,而 `size` 那一半会单独触发。走一遍最普通的剧本:
    /// 迁数据根 → 在**新根**上训练并导出一次(`project.json` 多了一行 `exported`、字节数变了)
    /// → 下次开机回收 ⇒ **旧根那份短的把活的盖掉**。
    /// 后果不是「历史少一行」:`meta.exported` 是 `KeptReason::Exported` 的唯一来源 ⇒
    /// 下一次「清理未导入的快照」把用户导出过的那个存档真删掉。④e 自己的账本退役也会被同一条
    /// 路静默回滚。
    ///
    /// ⚠ 三条 sync 测试此前两边的 `project.json` 都写成同一个字面量(同长同新)⇒ 这条分支
    /// **一次都没被执行过**。
    #[test]
    fn a_reclaim_never_overwrites_a_file_the_active_root_has_moved_on_from() {
        let base = std::env::temp_dir().join(format!("utai_sync_newer_{}", uuid::Uuid::new_v4()));
        let (old, new) = (base.join("old"), base.join("new"));
        let w = |p: std::path::PathBuf, body: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        let mtime = |p: &std::path::Path| std::fs::metadata(p).unwrap().modified().unwrap();
        // 旧根:迁移那一刻的快照
        let op = old.join("p1_aaaabbbb").join("project.json");
        w(op.clone(), r#"{"id":"p1_aaaabbbb","exported":[]}"#);
        // 活根:之后导出过一次 —— 更长、而且**更新**。
        // ⚠ 「更新」要等时钟真的走一格:Windows 的文件时间戳按 ~15.6 ms 跳,同一个 tick 里的两次
        //   写会读成一样新,而那时判据落回 size 那一条(它是为**撕裂的拷贝**准备的:`std::fs::copy`
        //   保留源的时间戳,所以半截文件就是「同样新、更短」)。真实剧本里这两次相差几分钟到
        //   几小时。⛔ 用 sleep 凑一个固定毫秒数才是会闪的那种写法。
        let np = new.join("p1_aaaabbbb").join("project.json");
        let body = r#"{"id":"p1_aaaabbbb","exported":[{"name":"m","model_type":"rvc","from_ckpt_rel":"rvc/w.pth","at_ms":9}]}"#;
        loop {
            w(np.clone(), body);
            if mtime(&np) > mtime(&op) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        let (copied, failed) = sync_dir_delta(&old, &new, false, SyncLevel::Projects, &[]);
        assert_eq!((copied, failed), (0, 0), "旧根那份没有任何东西可贡献");
        assert!(
            std::fs::read_to_string(new.join("p1_aaaabbbb").join("project.json"))
                .unwrap()
                .contains("from_ckpt_rel"),
            "活根上更新的那份被旧根盖掉了 —— 导出账本被静默回滚,而它是删除保护的唯一来源"
        );

        // ⚠ 阴性对照:方向反过来时**必须**照拷 —— 否则这条修复等于把 straggler 同步整个关掉,
        //    而那正是这个函数存在的理由(「迁移完还在旧根上跑了一会」)。
        let straggler = old.join("p1_aaaabbbb").join("late.txt");
        w(straggler.clone(), "written on the old root after the copy");
        let (copied2, failed2) = sync_dir_delta(&old, &new, false, SyncLevel::Projects, &[]);
        assert_eq!((copied2, failed2), (1, 0));
        assert!(new.join("p1_aaaabbbb").join("late.txt").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// ⛔★★S133 §F2⒝ ④e —— **用户主动删掉的东西,回收不许把它拷回来。**
    ///
    /// 这个洞今天就在(`delete_slot` / `delete_project` 一样中招),而 ④e 的 per-run 删除会把它
    /// 从「几乎不发生」推成常态。机理:`sync_dir_delta` 的每一道拒绝都挂在 `to.exists()` 上,
    /// 而一个刚被删掉的路径在目标侧**不存在** ⇒ 整棵子树落到逐文件递归 ⇒ 每个文件都 `needs_copy`
    /// ⇒ 原样复活,计成 `copied`,收尾日志写「freed X MB(N straggler synced first)」。
    #[test]
    fn a_reclaim_never_resurrects_something_the_user_deleted_on_purpose() {
        let base = std::env::temp_dir().join(format!("utai_sync_tomb_{}", uuid::Uuid::new_v4()));
        let (app, old, new) = (base.join("app"), base.join("old"), base.join("new"));
        let w = |p: std::path::PathBuf, body: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        let seed = |root: &std::path::Path| {
            // a project both roots share, plus ONE run that only the old copy still has
            w(root.join("training/p1_aaaabbbb/project.json"), r#"{"id":"p1_aaaabbbb"}"#);
            w(root.join("training/p1_aaaabbbb/rvc/slot.json"), r#"{"layout":4}"#);
        };
        let run_rel = "training/p1_aaaabbbb/rvc/runs/rfeedfacefeed";
        let mk = || {
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(&app).unwrap();
            for r in [&old, &new] {
                seed(r);
            }
            w(old.join(run_rel).join("G_1400.pth"), "weights");
            save_config(
                &app,
                &AppConfig {
                    pending_delete_dirs: vec![old.to_string_lossy().into_owned()],
                    ..Default::default()
                },
            )
            .unwrap();
        };

        // ⚠ 阴性对照先跑:**不记账**时它真的会复活。没有这一半,下面那条断言可能只是在测
        //    「回收本来就不拷这个目录」。
        mk();
        reclaim_one_root(&app, &new, &old.to_string_lossy());
        assert!(
            new.join(run_rel).join("G_1400.pth").is_file(),
            "阴性对照失效:回收本来就没打算拷它 —— 那么下面那条断言什么也证明不了"
        );

        // …记了账之后就不会
        mk();
        record_deliberate_delete(&app, run_rel);
        reclaim_one_root(&app, &new, &old.to_string_lossy());
        assert!(
            !new.join(run_rel).exists(),
            "用户明确删掉的 run 被回收原样拷了回来(而日志会说 freed)"
        );
        // 兄弟内容照样搬得动 —— 这不是把 straggler 同步关掉
        assert!(new.join("training/p1_aaaabbbb/rvc/slot.json").is_file());

        // 队列空时不记账(没有旧根就没有东西能复活,清单没有理由生长)
        save_config(&app, &AppConfig::default()).unwrap();
        record_deliberate_delete(&app, run_rel);
        assert!(load_config(&app).unwrap().deleted_since_migration.is_empty());

        // 会爬出根的路径一律拒绝 —— 这份清单后面会被 join 到一个根上并**删除**
        save_config(
            &app,
            &AppConfig { pending_delete_dirs: vec!["x".into()], ..Default::default() },
        )
        .unwrap();
        for bad in ["../escape", "training/../../etc", "/abs", "C:/abs", ""] {
            record_deliberate_delete(&app, bad);
        }
        assert!(load_config(&app).unwrap().deleted_since_migration.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    /// ⛔ §F2⒝ batch 2 — layout 2 and layout 3 write the SAME `slot.json`, so "the marker exists on
    /// both sides" cannot tell them apart. The guard has to read the NUMBER.
    ///
    /// Without this a slot whose run products are still at its root merges into one that has
    /// folded them into `runs/<id>/`, planting `G_*.pth` / `run.json` / `weights/` back at the slot
    /// root beside the container that already holds them — a copy nothing reads and nothing
    /// deletes. It is S121's `dataset_44k` finding one layout later, and it is invisible: the merge
    /// reports success and the reclaim then deletes the old root.
    #[test]
    fn a_reclaim_will_not_merge_a_layout_2_slot_into_a_layout_3_one() {
        let base = std::env::temp_dir().join(format!("utai_sync_lay_{}", uuid::Uuid::new_v4()));
        let (old, new) = (base.join("old"), base.join("new"));
        let w = |p: std::path::PathBuf, body: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        for root in [&old, &new] {
            w(root.join("p1_aaaabbbb").join("project.json"), r#"{"id":"p1_aaaabbbb"}"#);
        }
        // OLD: pools folded, run products still at the slot root
        w(old.join("p1_aaaabbbb/rvc/slot.json"), r#"{"layout":2}"#);
        w(old.join("p1_aaaabbbb/rvc/G_1400.pth"), "old");
        w(old.join("p1_aaaabbbb/rvc/run.json"), "{}");
        // NEW: the same slot, already folded into runs/
        w(new.join("p1_aaaabbbb/rvc/slot.json"), r#"{"layout":3}"#);
        w(new.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_1400.pth"), "new");

        let (_copied, failed) = sync_dir_delta(&old, &new, false, SyncLevel::Projects, &[]);

        assert!(failed > 0, "a layout mismatch must be reported, or the old root gets deleted");
        assert!(
            !new.join("p1_aaaabbbb/rvc/G_1400.pth").exists(),
            "a layout-2 run product must never be planted at a layout-3 slot root"
        );
        assert!(!new.join("p1_aaaabbbb/rvc/run.json").exists());
        assert_eq!(
            std::fs::read_to_string(new.join("p1_aaaabbbb/rvc/runs/rfeedfacefeed/G_1400.pth"))
                .unwrap(),
            "new"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// S101: `bundled_dictionary_targets` is the source list for BOTH the startup freshness sync and
    /// the fingerprint that carries dictionary content into the bake signature. Its failure mode is
    /// silent and total: an empty list makes the sync a no-op AND makes the fingerprint the hash of
    /// an empty string — a constant, i.e. a carrier that looks wired and can never fire again. It is
    /// derived by string-matching inside tauri.conf.json, so a re-key of `bundle.resources` (or a
    /// move of the dictionaries out of `data/dictionaries/`) breaks it with everything still green.
    /// Hermetic — the config is compiled in with `include_str!`, no files needed.
    #[test]
    fn bundled_dictionary_targets_are_actually_found() {
        let t = super::bundled_dictionary_targets();
        assert!(
            t.len() >= 8,
            "bundle.resources yielded {} dictionary targets ({t:?}) — the startup sync would be a \
             no-op and the fingerprint a constant. Did the resource map get re-keyed?",
            t.len()
        );
        for want in ["en.tsv", "de.tsv", "fr.tsv", "es.tsv", "it.tsv",
                     "zh_chars.tsv", "zh_phrases.tsv", "zh_syllables.tsv"] {
            assert!(t.iter().any(|x| x.ends_with(want)), "{want} not among the bundled targets: {t:?}");
        }
        // File paths only — a trailing-slash directory entry would make `file_name()` useless.
        assert!(t.iter().all(|x| x.starts_with("data/dictionaries/") && !x.ends_with('/')), "{t:?}");
    }

    /// S101: actually RUN `sync_bundled_dictionaries` over temp trees. It is dead code on this
    /// machine otherwise — a dev build resolves src and dst to the same repo directory, so the whole
    /// function no-ops and the first execution of the real path would be on a user's install
    /// (S85 rule: the user is never the first tester). Covers all four behaviours that matter,
    /// including the two "do nothing" ones, because those are where a sync goes from useless to
    /// destructive.
    #[test]
    fn dictionary_sync_refreshes_stale_and_never_destroys() {
        let base = std::env::temp_dir().join(format!("utai_dictsync_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (app, data) = (base.join("install"), base.join("data"));
        let (src, dst) = (app.join("data").join("dictionaries"), data.join("dictionaries"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("fr.tsv"), "abstenir\ta p s t ə n i ʁ\n").unwrap();
        std::fs::write(src.join("en.tsv"), "even\tIY1 V AH0 N\n").unwrap();
        std::fs::write(dst.join("fr.tsv"), "abstenir\ta p s t ə ɲ i ʁ\n").unwrap(); // STALE
        std::fs::write(dst.join("en.tsv"), "even\tIY1 V AH0 N\n").unwrap(); // already current
        std::fs::write(dst.join("keepme.txt"), "not ours").unwrap();

        super::sync_bundled_dictionaries(&app, &data);
        // 1. the stale one is refreshed …
        assert_eq!(std::fs::read_to_string(dst.join("fr.tsv")).unwrap(), "abstenir\ta p s t ə n i ʁ\n");
        // 2. … a file that already matches is left alone, and nothing foreign is touched or removed.
        assert_eq!(std::fs::read_to_string(dst.join("en.tsv")).unwrap(), "even\tIY1 V AH0 N\n");
        assert_eq!(std::fs::read_to_string(dst.join("keepme.txt")).unwrap(), "not ours");
        // 3. no `.syncing` temp survives a successful run.
        let leftovers: Vec<_> = std::fs::read_dir(&dst).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("syncing")).collect();
        assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");

        // 4. a MISSING source is a silent no-op, never "the destination is now wrong/empty".
        let empty_app = base.join("no_install");
        super::sync_bundled_dictionaries(&empty_app, &data);
        assert_eq!(std::fs::read_to_string(dst.join("fr.tsv")).unwrap(), "abstenir\ta p s t ə n i ʁ\n");

        // 5. src == dst (the DEFAULT install, and the dev build) must not walk a tree onto itself.
        super::sync_bundled_dictionaries(&app, &app.join("data"));
        assert_eq!(std::fs::read_to_string(src.join("fr.tsv")).unwrap(), "abstenir\ta p s t ə n i ʁ\n");
        let self_leftovers: Vec<_> = std::fs::read_dir(&src).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("syncing")).collect();
        assert!(self_leftovers.is_empty(), "self-sync left temp files: {self_leftovers:?}");

        let _ = std::fs::remove_dir_all(&base);
    }

    /// S109 — the OTHER writer into `<data-root>/dictionaries`, and the one that could undo the
    /// sync above. `lib.rs` setup() spawns the reclaim thread (line ~1037) and THEN calls
    /// `sync_bundled_dictionaries` (line ~1042), whose doc justifies being synchronous by saying a
    /// background sync "could pin a stale dictionary for the whole session with nothing able to
    /// invalidate it" — while `reclaim_one_root` walks the old root's `dictionaries` subtree with a
    /// `size differs || src newer` predicate and copies old→new. Before the skip list this test
    /// pins, a queued old root left over from before an app update wrote its de/en/fr.tsv back over
    /// the freshly synced ones (es/it/zh_* have equal sizes across the two real generations, so they
    /// did not move — the result was a MIXED set no build ever shipped), the session rendered with
    /// the old phones, and the next boot put the new files back so nothing was ever red.
    ///
    /// WHY THIS IS A UNIT TEST AND NOT PART OF `tests/dictionary_distribution.rs`: the production
    /// entry point `spawn_pending_data_dir_delete` is guarded by three checks that depend on the
    /// MACHINE, not on the fixture — `crashlog::other_instance_alive()` reads the real
    /// `%LOCALAPPDATA%\UtaiSynthesizer\logs`, so a gate driving that entry point would postpone (and
    /// pass while asserting nothing) whenever the maintainer happens to have the app open. Driving
    /// `reclaim_one_root` directly is the deterministic half; the environment-dependent half is
    /// written up as a real-window item rather than faked here.
    ///
    /// ★ MUTATION-PROBED, twice, and the two probes go red on DIFFERENT assertions — which is the
    /// point, because it is what separates "the fix" from "the lazy fix":
    ///   · M1 — pass `&[]` as `skip_top_names` at the call site (i.e. no fix at all)
    ///     ⇒ red on assertion 1, "the reclaim wrote the old root's stale fr.tsv over the freshly
    ///     synced one".
    ///   · M2 — skip the whole `dictionaries` subtree in the reclaim instead of just the bundled
    ///     names (the tempting one-liner) ⇒ red on assertion 2, the user file that was parked in
    ///     that directory never arrives.
    /// (A single probe would not have shown this: assertion 1 aborts the test, so M1 alone says
    /// nothing about whether assertions 2-3 can still fire. Logs: TESTING\s109_c16_dict_distribution
    /// \mut_M1_no_skiplist.log and \mut_M2_whole_subtree_skipped.log.)
    #[test]
    fn reclaim_never_carries_a_stale_bundled_dictionary_into_the_active_root() {
        let base = std::env::temp_dir().join(format!("utai_reclaimdict_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let app = base.join("install");
        let active = base.join("active");
        let old = base.join("oldroot"); // deliberately NOT app/data — that population is safe already
        let install_dicts = app.join("data").join("dictionaries");
        for d in [&install_dicts, &active.join("dictionaries"), &old.join("dictionaries"), &old.join("cache")] {
            std::fs::create_dir_all(d).unwrap();
        }

        const FRESH: &str = "abstenir\ta p s t ə n i ʁ\n"; // post-D6, what the install ships
        const STALE: &str = "abstenir\ta p s t ə ɲ i ʁ\n"; // pre-D6, what an old root still holds
        // ⛔⛔ S141 CORRECTION — this fixture used to write the old root FIRST, with the comment
        // "so the active copy ends up with the newer mtime: that removes the `src newer` clause
        // from play and leaves the SIZE clause". **That reads `needs_copy` backwards.** Its FIRST
        // arm is `dm > sm => false` — a newer destination returns immediately and the size clause
        // is never reached. So in that shape the copy was blocked by `needs_copy`, NOT by the skip
        // list, and assertion 1 below was protected by the wrong thing.
        //
        // Measured: the same M1 mutation (`skip_top_names = &[]`) run twice went red on DIFFERENT
        // assertions — once on 1, once on 5 — because whether the two `fs::write` calls land in the
        // same clock tick decides whether `needs_copy` falls through to the size clause at all.
        // A judgement that is only sometimes reachable is worse than one that is never reachable:
        // it looks like coverage.
        //
        // ⇒ The old root is now written LAST and forced strictly newer, so `needs_copy` returns
        // true and **the skip list is the only thing standing between the stale bytes and the
        // active root**. (The `.syncing` straggler in assertion 5 was always deterministic — it
        // does not exist in the active root at all, so `(Ok, Err) => true`.)
        std::fs::write(install_dicts.join("fr.tsv"), FRESH).unwrap();
        std::fs::write(active.join("dictionaries").join("fr.tsv"), FRESH).unwrap();
        std::fs::write(old.join("dictionaries").join("fr.tsv"), STALE).unwrap();
        std::fs::write(old.join("dictionaries").join("notes.txt"), "user parked this here").unwrap();
        // S110 (assertion 5): what a previous boot's TORN dictionary sync leaves in a root — the
        // cleanup in `sync_bundled_dictionaries` runs on the failure branch only, so a crash between
        // `fs::copy` and the rename strands exactly this file. It is not covered by skipping
        // "fr.tsv": the skip predicate is exact-match, and carrying it over lands it on the very
        // path the sync stages through in the ACTIVE root.
        std::fs::write(old.join("dictionaries").join("fr.tsv.syncing"), b"torn temp from a previous boot").unwrap();
        std::fs::write(old.join("cache").join("straggler.bin"), b"written after the migration").unwrap();
        // The two arms must actually differ, or every assertion below is vacuous (S92p).
        assert_ne!(STALE.len(), FRESH.len(), "fixture is vacuous: the two arms are indistinguishable");
        // …and the SOURCE must be strictly newer, or `needs_copy`'s first arm blocks the copy and
        // assertion 1 stops testing the skip list. The clock granularity can put two writes in one
        // tick, so this is forced rather than assumed, and then ASSERTED — a fixture precondition
        // that is only usually true is how a judgement goes quietly vacuous.
        let stale_fr = old.join("dictionaries").join("fr.tsv");
        let fresh_fr = active.join("dictionaries").join("fr.tsv");
        let mtime = |p: &std::path::Path| std::fs::metadata(p).unwrap().modified().unwrap();
        for _ in 0..200 {
            if mtime(&stale_fr) > mtime(&fresh_fr) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            std::fs::write(&stale_fr, STALE).unwrap();
        }
        assert!(
            mtime(&stale_fr) > mtime(&fresh_fr),
            "fixture is vacuous: `needs_copy` returns false for a newer destination BEFORE it ever \
             looks at the size, so the skip list would not be the thing under test here"
        );

        let processed = super::reclaim_one_root(&app, &active, old.to_str().unwrap());

        // 1. THE POINT: the authoritative copy survived the reclaim untouched.
        assert_eq!(
            std::fs::read_to_string(active.join("dictionaries").join("fr.tsv")).unwrap(),
            FRESH,
            "the reclaim wrote the old root's stale fr.tsv over the freshly synced one"
        );
        // 2. … and it did not buy that by refusing to carry NON-bundled files out of the same
        //    directory. That rule exists so a straggler is never deleted with its tree.
        //    Read with a message rather than `unwrap`: the failure mode here is an ABSENT file, and
        //    a bare unwrap would report only "called `Result::unwrap()` on an `Err`" (the probe M2
        //    made exactly that unreadable panic — see this repo's rule about reporting layers).
        assert_eq!(
            std::fs::read_to_string(active.join("dictionaries").join("notes.txt")).ok().as_deref(),
            Some("user parked this here"),
            "a user file in the old dictionaries dir was dropped instead of carried over — the skip \
             list must name the bundled TSVs only, never the whole subtree"
        );
        // 3. … nor by disabling the delta-sync for unrelated subtrees.
        assert_eq!(
            std::fs::read_to_string(active.join("cache").join("straggler.bin")).ok().as_deref(),
            Some("written after the migration"),
            "the cache straggler was not carried over — the delta-sync itself is broken"
        );
        // 4. The entry is PROCESSED and the old tree is gone — skipping must not leak disk forever.
        assert!(processed, "the queue entry was not processed");
        assert!(!old.join("dictionaries").exists(), "old dictionaries subtree kept: {}", old.display());
        assert!(!old.join("cache").exists(), "old cache subtree kept");
        // 5. S110 — and the old root's TORN STAGING FILE was not carried over either. This is a
        //    separate failure from 1: `fr.tsv` itself is skipped by name, so 1-3 stay green while
        //    `fr.tsv.syncing` still arrives — landing on the exact path `sync_bundled_dictionaries`
        //    stages through (`fr.tsv`.with_extension("tsv.syncing")), i.e. a rename from this thread
        //    can replace the fresh bytes between that function's copy and its own rename, after
        //    which it logs "refreshed" over the old content.
        assert!(
            !active.join("dictionaries").join("fr.tsv.syncing").exists(),
            "the old root's torn `fr.tsv.syncing` was carried into the active root — that is the \
             temp path the bundled sync stages through, so the two writers can collide on one file. \
             The skip list must name the `.syncing` twin of every bundled TSV, not just the TSV."
        );

        // ⚠ S141 §E2E-D3 的口径更正,写在这里免得下一个人重走一遍:
        //    D-3 那一格写「判据要落在唱出来的音素而不是盘上的文件」,S134 的侦察据此判定这条
        //    测试「差正好一跳」。**那一跳不该补在这里**:上面第 1 条钉的是 `fr.tsv` 的**逐字节
        //    全等**,而且是在 reclaim 返回的**那一刻**取的 —— 字节全等就蕴含了音素相同,再补
        //    一条「喂进解析层唱一遍」是**被它蕴含的装饰性判据**(实测:任何能让音素变的坏法,
        //    第 1 条都会先红,那条新断言一个字也说不上)。
        //    「唱出来」真正不可替代的地方是**载入器的缓存**能与盘不一致(`set_dict_dir` 是
        //    first-call-wins、词典 `Box::leak` 到进程生命周期)。那一层
        //    `tests/dictionary_distribution.rs` 步骤 4+5 早就有了(还带 `UTAI_MUTANT_STALE_INSTALL`
        //    这个「文件都拷对了、程序仍唱旧的」变异钩)。
        //    ⇒ 真正没人测的是**两个写者的先后顺序**:`lib.rs` 先 spawn 回收线程、再同步调 sync,
        //    所以回收可能落在 sync **之后**。那条腿在 `tests/dictionary_two_writers.rs`。

        let _ = std::fs::remove_dir_all(&base);
    }

    /// S110 (queue §G14-②) — the BOOT-STEP CONTRACT: steps whose only production call site is
    /// `lib.rs` setup(), where deleting or backgrounding the call leaves the whole suite green.
    ///
    /// ★ WHY A TEXT GATE, stated as a negative result rather than a preference. Three other shapes
    /// were evaluated first and each one is structurally unable to catch the mutation:
    ///  · a UNIT TEST of the callee — that is what already exists
    ///    (`dictionary_sync_refreshes_stale_and_never_destroys`). It proves the function works; the
    ///    defect is that nothing calls it.
    ///  · the INTEGRATION chain (`tests/dictionary_distribution.rs`) — it calls
    ///    `sync_bundled_dictionaries` itself, with literal paths, so it passes with `lib.rs`'s call
    ///    deleted. Its own header says it drives "the exact call `lib.rs` setup() makes"; it drives
    ///    an identical call, which is not the same claim.
    ///  · a RUNTIME "did it run" flag (`OnceLock`) —
    ///    it cannot go red anywhere: in the lib binary the sibling unit test at
    ///    `dictionary_sync_refreshes_stale_and_never_destroys` sets it for the whole process, in the
    ///    integration binary the test sets it itself, and the real consumers are `#[tauri::command]`
    ///    fns needing `State<'_, Arc<AppState>>`, which no test target can build (`tauri` is not
    ///    compiled with its `test` feature here and there are no dev-dependencies). Such a flag is
    ///    production OBSERVABILITY, not a tripwire — worth having, but it must not be recorded as
    ///    closing this item. (The cheap half of it did land: `sync_bundled_dictionaries` now logs on
    ///    every return path, so an installed build's log distinguishes "ran, no-op" from "never ran".)
    ///
    /// ⚠ So this reads `src/lib.rs` AS TEXT, the same zero-drift trick as
    /// `phoneme_input_bound_is_unreachable_from_the_editor` (`commands/inference.rs`, S109) and
    /// `bundled_dictionary_targets` (tauri.conf.json). Text pins have a real cost — an honest
    /// refactor can turn them red — so every message below says how to RE-POINT it and why it is not
    /// safe to simply delete.
    ///
    /// The contract, per step, and each clause is a claim `lib.rs` makes about itself somewhere:
    ///  1. the call EXISTS and is UNIQUE (a second call site would mean two authorities);
    ///  2. it is a STATEMENT, not an argument or a closure body — catches the brace-less
    ///     `spawn_blocking(move || sync(..))` shape that keeps brace depth at 1;
    ///  3. it sits at brace depth 1 inside the setup closure — catches `thread::spawn(move || {…})`,
    ///     `async_runtime::spawn`, and being buried in a new `if`/`match` arm;
    ///  4. it carries no `#[cfg(…)]` attribute — otherwise a build profile can silently drop it;
    ///  5. it runs AFTER the last write to `data_dir` — `lib.rs:1011` resolves the root and the
    ///     legacy-AppData block can REASSIGN it, so hoisting the call above that block keeps this
    ///     line byte-identical while the sync starts refreshing a directory nobody reads. That
    ///     population — an upgrader whose models still live under AppData — is exactly one of the
    ///     two the sync was written for;
    ///  6. (dictionary sync only) it runs BEFORE the main window is built: `g2p::set_dict_dir` is a
    ///     first-call-wins `OnceLock` reached from three `#[tauri::command]`s, and commands cannot be
    ///     invoked until the window exists;
    ///  7. its ARGUMENTS still name the same two roots. Deliberately LAST: it is the broadest clause,
    ///     so putting it earlier would let it swallow failures that belong to 2/3/5 (S108's rule —
    ///     specific groups first, catch-all last, or the specific ones are never exercised).
    ///
    /// ★ THE SCANNER IS SELF-CHECKED BEFORE IT IS TRUSTED (S89: feed a checker a known-correct
    /// sample first). It asserts the `.setup(` opener line has depth 1 on its own, then walks forward
    /// to the line where depth returns to 0 and requires that closer to lie beyond every anchor —
    /// which is also what proves the calls are inside the closure rather than merely after it.
    ///
    #[test]
    fn boot_steps_with_a_single_call_site_stay_wired_into_setup() {
        // Compile-time coupling: a rename or a signature change fails HERE, as a build error, rather
        // than as a baffling text mismatch below.
        let _: fn(&std::path::Path, &std::path::Path) = super::sync_bundled_dictionaries;

        static LIB_RS: &str = include_str!("../lib.rs");
        // `trim_end` everywhere: this repo has no .gitattributes and core.autocrlf is on, so a fresh
        // clone can carry CRLF even though the working tree today is pure LF.
        let lines: Vec<&str> = LIB_RS.lines().map(str::trim_end).collect();
        let is_comment = |l: &str| l.trim_start().starts_with("//");

        // Exactly-one-match lookup. A 0-match is the dangerous direction: it would leave this gate
        // blind rather than satisfied, so it panics with instructions instead of quietly passing.
        let only = |needle: &str, what: &str| -> usize {
            let hits: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| !is_comment(l) && l.contains(needle))
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                hits.len(),
                1,
                "BOOT CONTRACT — anchor {what} ({needle:?}) matched {} non-comment lines in \
                 src/lib.rs (1-based: {:?}), expected exactly 1.\n\
                 0 matches means this gate can no longer SEE its subject, which is worse than no \
                 gate (S108). Re-point it, do NOT delete it — it is the only thing in the repo that \
                 notices when one of these boot steps stops being called.\n\
                 >1 match means there are now two authorities for the same step; decide which one \
                 owns it before touching this test.",
                hits.len(),
                hits.iter().map(|i| i + 1).collect::<Vec<_>>()
            );
            hits[0]
        };

        // Brace depth over [from..=to], skipping string literals and trailing line comments.
        // (Verified by hand: the span this walks contains no char literals and no raw strings, which
        // is why a scanner this small is enough. If either appears, this must grow — the self-check
        // below is what will tell you.)
        let depth = |from: usize, to: usize| -> i32 {
            let mut d = 0i32;
            for l in &lines[from..=to] {
                let b: Vec<char> = l.chars().collect();
                let (mut in_s, mut esc) = (false, false);
                let mut i = 0usize;
                while i < b.len() {
                    let c = b[i];
                    if in_s {
                        if esc {
                            esc = false;
                        } else if c == '\\' {
                            esc = true;
                        } else if c == '"' {
                            in_s = false;
                        }
                    } else if c == '"' {
                        in_s = true;
                    } else if c == '/' && b.get(i + 1) == Some(&'/') {
                        break;
                    } else if c == '{' {
                        d += 1;
                    } else if c == '}' {
                        d -= 1;
                    }
                    i += 1;
                }
            }
            d
        };

        let i_setup = only(".setup(", "the setup() opener");
        let i_win = only("WebviewWindowBuilder::new", "the main-window builder");

        // ── SELF-CHECK the scanner on answers that are known independently ──────────────────────
        assert_eq!(
            depth(i_setup, i_setup),
            1,
            "BOOT CONTRACT — scanner self-check failed: the `.setup(` line (src/lib.rs:{}) should \
             open exactly one block on its own. The brace scanner is reading something it was not \
             built for (a char literal, a raw string, a macro body). Fix the scanner before \
             believing anything else this test says.",
            i_setup + 1
        );
        let i_close = (i_setup..lines.len())
            .find(|&j| depth(i_setup, j) == 0)
            .unwrap_or_else(|| panic!(
                "BOOT CONTRACT — the setup() closure opened at src/lib.rs:{} never closes according \
                 to the brace scanner. Same conclusion as the self-check above: distrust the scanner.",
                i_setup + 1
            ));
        assert!(
            i_close > i_win,
            "BOOT CONTRACT — the main-window builder (src/lib.rs:{}) is OUTSIDE the setup() closure \
             (which closes at src/lib.rs:{}). Clause 6 below compares against it as a landmark \
             INSIDE setup; that comparison is meaningless now. Re-point the landmark.",
            i_win + 1,
            i_close + 1
        );

        // The last write to `data_dir` — matched by ASSIGNMENT SHAPE, not by what the assigned
        // expression happens to be, so restructuring the legacy-AppData fallback does not false-red.
        let i_data_dir_last = lines
            .iter()
            .enumerate()
            .filter(|(i, l)| {
                let t = l.trim_start();
                *i > i_setup
                    && *i < i_close
                    && !is_comment(l)
                    && (t.starts_with("data_dir = ") || t.starts_with("let mut data_dir = ") || t.starts_with("let data_dir = "))
            })
            .map(|(i, _)| i)
            .next_back()
            .expect(
                "BOOT CONTRACT — no `data_dir` assignment found inside setup() in src/lib.rs. \
                 Clause 5 (\"the boot steps run after the data root is final\") cannot be evaluated, \
                 so this gate is blind. Re-point it at whatever now decides the data root.",
            );

        struct Step {
            callee: &'static str,
            what: &'static str,
            args: &'static [&'static str],
            before_window: bool,
            why: &'static str,
        }
        let steps = [
            Step {
                callee: "commands::settings::sync_bundled_dictionaries(",
                what: "the bundled-dictionary refresh",
                args: &["&app_dir_early", "&data_dir"],
                before_window: true,
                why: "every machine that migrated its data root stops receiving new dictionaries \
                      forever, silently — the S83 distribution fault this call was written to close",
            },
        ];

        for s in &steps {
            let i = only(s.callee, s.what);
            let line = lines[i];
            let t = line.trim_start();

            // (2) STATEMENT, not an argument / closure body.
            assert!(
                t.starts_with(s.callee),
                "BOOT CONTRACT — {} (src/lib.rs:{}) is no longer a statement of its own; the line \
                 reads `{}`.\nA brace-less closure body such as \
                 `spawn_blocking(move || {}…))` keeps the brace depth at 1 and would slip past \
                 clause 3, so this clause is the one that catches it. If the call was merely \
                 reflowed, keep the callee at the START of its own line.\nWhat breaks if it really \
                 was backgrounded: {}",
                s.what, i + 1, t, s.callee, s.why
            );

            // (3) depth 1 inside setup.
            let d = depth(i_setup, i);
            assert_eq!(
                d, 1,
                "BOOT CONTRACT — {} (src/lib.rs:{}) sits {d} block(s) deep inside setup(), not 1: \
                 it was moved into a thread / async block / conditional. It MUST stay a plain \
                 statement in the setup() body.\nFor the dictionary sync specifically, \
                 `g2p::set_dict_dir` is a first-call-wins OnceLock and the loaded dictionary is \
                 `Box::leak`ed for the process lifetime, so a backgrounded refresh races the \
                 session's first render and can pin a STALE dictionary for the whole session with \
                 nothing able to invalidate it.\nWhat breaks: {}",
                s.what, i + 1, s.why
            );

            // (4) no cfg attribute smuggling it out of a build profile.
            let prev = lines[..i].iter().rev().find(|l| !l.trim().is_empty() && !is_comment(l));
            assert!(
                !prev.map(|l| l.trim_start().starts_with("#[cfg")).unwrap_or(false),
                "BOOT CONTRACT — {} (src/lib.rs:{}) now carries a `#[cfg(…)]` attribute. Depth and \
                 order still look right, so nothing else here can see it, yet a build profile can \
                 drop the step entirely. What breaks in that profile: {}",
                s.what, i + 1, s.why
            );

            // (5) after the data root is final.
            assert!(
                i > i_data_dir_last,
                "BOOT CONTRACT — {} (src/lib.rs:{}) runs BEFORE the last write to `data_dir` \
                 (src/lib.rs:{}). The call text is unchanged, which is exactly why this needs its \
                 own clause: the step would operate on the pre-fallback root while every later \
                 consumer reads the one that line selects. The population this silently strands is \
                 the upgrader whose data still lives under AppData.",
                s.what, i + 1, i_data_dir_last + 1
            );

            // (6) before the window can serve commands (dictionary sync only).
            if s.before_window {
                assert!(
                    i < i_win,
                    "BOOT CONTRACT — {} (src/lib.rs:{}) now runs AFTER the main window is built \
                     (src/lib.rs:{}). Once the window exists the frontend can invoke \
                     validate_lyrics / preview_vocal_phonemes / render_vocal_segment, each of which \
                     calls `g2p::set_dict_dir` — first-call-wins. Whoever wins pins the dictionary \
                     for the whole session, so the refresh has to be finished before the window is \
                     constructed.",
                    s.what, i + 1, i_win + 1
                );
            }

            // (7) arguments — LAST, because it is the broadest clause.
            let joined: String = lines[i..(i + 4).min(lines.len())].join(" ");
            for a in s.args {
                assert!(
                    joined.contains(a),
                    "BOOT CONTRACT — {} (src/lib.rs:{}) no longer passes `{a}`; the call reads \
                     `{}`.\nIf it was only reflowed across more than 4 lines, widen the join window \
                     here. If an argument was CLONED, the call was probably moved into a thread — \
                     see clause 3. If a different root is passed, the step now targets a directory \
                     the readers do not read.",
                    s.what, i + 1, t
                );
            }
        }

        // ── ONE DATA ROOT, THREE READERS (the invariant the call-site clauses do not cover) ─────
        // `sync_bundled_dictionaries` writes into `data_dir`; the render reads
        // `state.models.models_dir().parent()`; `dictionary_fingerprint` hashes
        // `effective_data_root` = `state.cache_dir.parent()`. Those three coincide ONLY because
        // setup() derives both dirs from the same local — an unenforced claim that the doc on
        // `effective_data_root` states as fact. `data_root_derivations_agree` pins the reader side;
        // this pins that lib.rs still feeds it from the root the sync just wrote.
        for (needle, what) in [
            ("let cache_dir = data_dir.join(\"cache\");", "the cache dir"),
            ("let models_dir = data_dir.join(\"models\");", "the models dir"),
        ] {
            let i = only(needle, what);
            assert!(
                i > i_data_dir_last && i < i_close,
                "BOOT CONTRACT — {what} (src/lib.rs:{}) is no longer derived from the FINAL \
                 `data_dir` inside setup(). If it is derived from anything else, the dictionary \
                 sync writes one root while the render and the bake fingerprint read another, and \
                 the bake gets stamped with the hash of a directory it did not sing from — the very \
                 hole `dictionary_fingerprint_for` exists to close.",
                i + 1
            );
        }
    }

    /// S110 (queue §G14-②) — the READER half of "one data root, three consumers".
    ///
    /// `AppState` has no `data_dir` field, so two consumers each re-derive the root by walking UP
    /// from a dir they were handed: `effective_data_root` takes `cache_dir.parent()`, and the three
    /// `g2p::set_dict_dir` call sites take `models.models_dir().parent()`. Nothing asserted they
    /// agree before this test. If they ever disagree the
    /// render leaks one dictionary directory while the bake signature carries the hash of another —
    /// silent, and permanent for the session because `set_dict_dir` is first-call-wins.
    ///
    /// Kept deliberately small: it does not test `lib.rs` (the text gate above does that), only that
    /// GIVEN the layout lib.rs builds, the two derivations land on the same directory.
    ///
    /// ⚠ S141 correction: this doc used to say "nothing constructs `AppState` anywhere in the test
    /// suite" — a sentence its own body refutes nine lines below. It was read as a constraint and
    /// cost a round: the §E2E-M2 survey concluded `check_in_training_root` could not be driven and
    /// downgraded that gate to a source-text check. `AppState::new` is a plain `pub fn` whose four
    /// members are pure in-memory constructors, so ANY test can build one against a temp dir.
    #[test]
    fn data_root_derivations_agree() {
        let root = std::env::temp_dir().join(format!("utai_dataroot_{}", std::process::id()));
        let state = crate::AppState::new(
            root.join("app"),
            root.join("cache"),
            root.join("models"),
            std::sync::Arc::new(crate::logging::LogBuffer::new(8)),
        );
        // The two arms must be able to disagree, or this asserts nothing (S92p).
        assert_ne!(state.cache_dir, *state.models.models_dir(), "fixture is vacuous");
        assert_eq!(
            super::effective_data_root(&state),
            root.as_path(),
            "`effective_data_root` (cache_dir.parent) no longer returns the data root — \
             `dictionary_fingerprint` would hash the wrong directory"
        );
        assert_eq!(
            state.models.models_dir().parent(),
            Some(root.as_path()),
            "`models_dir().parent()` no longer returns the data root — the three `set_dict_dir` \
             call sites in commands/inference.rs would point g2p at the wrong directory"
        );
    }

    /// S109 (queue §H7, first baseline) — the IDENTITY of the dictionaries this build ships.
    ///
    /// Nothing in this repo pinned their bytes before: they are gitignored generated assets, so git
    /// does not carry them; `release.ps1` checked only `Test-Path`; and the ~15 dictionary gates in
    /// `g2p.rs` pin PROPERTIES (a knife survived, a cluster count held), not identity. An installer
    /// could therefore carry a dictionary generation nobody chose with every gate green — the S98
    /// shape exactly, where the wrong upstream file had the same line count, word set and size while
    /// 3051 German primary pronunciations differed.
    ///
    /// Two halves, and they fail for different reasons ON PURPOSE:
    ///   (1) MANIFEST vs bundle.resources — pure data, no files needed, so this half can NEVER skip.
    ///       It is also the missing direction of `bundled_dictionary_targets_are_actually_found`,
    ///       which only checks that the eight known names are PRESENT (`>= 8`): a ninth dictionary
    ///       added to the bundle without a manifest entry goes red here.
    ///   (2) MANIFEST vs the bytes on disk — skips when the assets are absent, same contract as the
    ///       `g2p.rs` gates, so a bare checkout stays green. The skip is printed as a single
    ///       grep-able `SKIPPED-ASSET` line (queue §G12 wants these countable rather than silent;
    ///       making the release script assert zero of them is §G12's own item, not this one).
    ///
    /// FAIL-CLOSED BY DESIGN: regenerating a dictionary turns this red. That is the same rule S105
    /// chose for the curated onset tables — a dictionary change is a decision that has to be
    /// announced, not something that slips through. Fix: rerun `verify_dictionaries.py` (MBS2H
    /// `_onnx_derisk/`, proves the files are what the generator produces from the upstream sources),
    /// then `py -3.10 scripts/dict_manifest.py --write`, and name the change in the commit.
    ///
    /// ★ MUTATION-PROBED, one per half, and they land on different assertions:
    ///   · M3 — flip one hex character of de.tsv's digest ⇒ red on half (2), naming the file and
    ///     both digests. ⚠ The FIRST version of this probe used a PowerShell `-replace '^4c0d545e'`,
    ///     where `^` anchors to the start of the whole STRING, not the line — the manifest was never
    ///     modified and the all-green result said nothing. Re-run with an asserted-applied mutation.
    ///   · M4 — drop one entry from the manifest ⇒ red on half (1), printing both sets.
    ///   Logs: TESTING\s109_c16_dict_distribution\mut_M3_digest_flipped.log / mut_M4_*.log.
    #[test]
    fn shipped_dictionaries_match_the_committed_manifest() {
        static MANIFEST: &str = include_str!("../../dictionaries.sha256");
        let want: std::collections::BTreeMap<&str, &str> = MANIFEST
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let (digest, name) = l.split_once("  ").unwrap_or_else(|| {
                    panic!("malformed manifest line (expected '<sha256>  <name>'): {l:?}")
                });
                (name.trim(), digest.trim())
            })
            .collect();

        // (1) the manifest and the bundle must describe the SAME set of files.
        let bundled: std::collections::BTreeSet<String> = super::bundled_dictionary_targets()
            .iter()
            .filter_map(|t| std::path::Path::new(t).file_name().map(|n| n.to_string_lossy().to_string()))
            .collect();
        let listed: std::collections::BTreeSet<String> = want.keys().map(|k| k.to_string()).collect();
        assert_eq!(
            listed, bundled,
            "src-tauri/dictionaries.sha256 and tauri.conf.json bundle.resources disagree about which \
             dictionaries ship — run `py -3.10 scripts/dict_manifest.py --write`"
        );

        // (2) … and the bytes on disk must be the ones the manifest names.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/dictionaries");
        let mut absent: Vec<&str> = Vec::new();
        let mut wrong: Vec<String> = Vec::new();
        for (name, digest) in &want {
            let p = dir.join(name);
            if !p.is_file() {
                absent.push(name);
                continue;
            }
            match crate::download::sha256_file(&p) {
                Ok(live) if live.eq_ignore_ascii_case(digest) => {}
                Ok(live) => wrong.push(format!("{name}: on disk {}…, manifest {}…", &live[..16], &digest[..16])),
                Err(e) => wrong.push(format!("{name}: cannot hash ({e})")),
            }
        }
        if !absent.is_empty() {
            eprintln!(
                "SKIPPED-ASSET: data/dictionaries — {} of {} shipped dictionaries absent ({}); \
                 gitignored generated assets, run MBS2H build_dictionaries.py",
                absent.len(),
                want.len(),
                absent.join(", ")
            );
            // Partial presence still gets checked: `wrong` below covers whatever WAS readable.
        }
        assert!(
            wrong.is_empty(),
            "shipped dictionaries do not match src-tauri/dictionaries.sha256:\n  {}\n\
             If this was an intentional regeneration: rerun verify_dictionaries.py, then \
             `py -3.10 scripts/dict_manifest.py --write`, and say so in the commit.",
            wrong.join("\n  ")
        );
    }

    /// Workspace-level testing must still reach both shared Android DSP crates.
    #[test]
    fn android_dsp_crates_are_workspace_members() {
        static CARGO_TOML: &str = include_str!("../../Cargo.toml");

        let members = CARGO_TOML
            .lines()
            .find(|l| l.trim_start().starts_with("members"))
            .expect("src-tauri/Cargo.toml lost its [workspace] members line");
        for krate in ["crates/utai-dsp", "crates/utai-stretch"] {
            assert!(
                members.contains(krate),
                "{krate} is no longer a workspace member ({members}) — if it really is gone, retire \
                 it from this test too; if it merely moved, --workspace must still reach it"
            );
            assert!(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(krate).is_dir(),
                "{krate} is listed as a workspace member but its directory is missing"
            );
        }
    }
}
