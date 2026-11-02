//! Android picked-file materialization and legacy VM diagnostics.
//! System document URIs retain metadata and are cached in selection groups for path-based readers.
//! Tree exports use android_files; VM exchange helpers are diagnostics only.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

use crate::AppState;

/// An owned staging directory. Never point this at user files or a document tree.
pub struct ExportScratch(pub PathBuf);
impl ExportScratch {
    pub fn new(cache: &Path) -> Result<Self, String> {
        let dir = cache.join("exports").join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?;
        Ok(Self(dir))
    }
}
impl Drop for ExportScratch {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// One row of the exchange directory listing.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExchangeEntry {
    /// File name only (no directories) 鈥?that is what the caller hands back as a selection.
    pub name: String,
    /// Absolute path, so a caller can pass it straight to `std::fs` consumers.
    pub path: String,
    pub bytes: u64,
    /// Unix seconds; 0 when the platform could not stat it.
    pub modified: u64,
}

/// Resolve one of the two exchange roots. `kind` is "in" (host 鈫?app) or "out" (app 鈫?host).
///
/// The directory is CREATED on demand: a fresh install has no `utai-data/in` yet, and a missing
/// drop box would otherwise look like an empty listing the user cannot populate from the host
/// side either (the host sees the same 9p tree).
fn exchange_root(state: &AppState, kind: &str) -> Result<PathBuf, String> {
    let leaf = match kind {
        "in" => "in",
        "out" => "out",
        other => return Err(format!("UNKNOWN_EXCHANGE_KIND:{other}")),
    };
    #[cfg(target_os = "android")]
    let base = PathBuf::from("/data/share/utai-data");
    #[cfg(not(target_os = "android"))]
    let base = state.app_dir.join("exchange");
    let dir = base.join(leaf);
    std::fs::create_dir_all(&dir).map_err(|e| format!("EXCHANGE_MKDIR_FAILED:{e}"))?;
    Ok(dir)
}

fn modified_secs(p: &Path) -> u64 {
    p.metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Absolute path of an exchange root (the frontend shows it so the user knows where to look on
/// the host).
#[tauri::command]
pub fn exchange_dir(state: State<'_, Arc<AppState>>, kind: String) -> Result<String, String> {
    Ok(exchange_root(&state, &kind)?.to_string_lossy().to_string())
}

/// List the FILES in one exchange root, newest first. Sub-directories are skipped: the exchange
/// roots are drop boxes for single files, and a recursive picker would be a different feature.
#[tauri::command]
pub fn exchange_list(state: State<'_, Arc<AppState>>, kind: String) -> Result<Vec<ExchangeEntry>, String> {
    let dir = exchange_root(&state, &kind)?;
    let rd = std::fs::read_dir(&dir).map_err(|e| format!("EXCHANGE_READ_FAILED:{e}"))?;
    let mut out: Vec<ExchangeEntry> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| {
            let path = e.path();
            ExchangeEntry {
                name: e.file_name().to_string_lossy().to_string(),
                path: path.to_string_lossy().to_string(),
                bytes: e.metadata().map(|m| m.len()).unwrap_or(0),
                modified: modified_secs(&path),
            }
        })
        .collect();
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}


// ─────────────────────────────────────────────────────────────────────────────────────────────
// [utai-android-saf] content:// → real path, ONCE, at the entry point.
//
// Android's system file manager (ACTION_GET_CONTENT / ACTION_CREATE_DOCUMENT) hands back a
// `content://` URI, not a path. Every downstream consumer in this app speaks std::fs paths —
// audio decode, xxh3 content hashing, fs::copy, the zip writers, ffmpeg, hound. Teaching all of
// them a second address space would be a permanent tax on every future change, so instead we
// convert exactly once, here, and hand every caller a real file it already knows how to use.
//
// CONTENT-ADDRESSED NAME: `{stem}-{xxh3_8}{ext}`. Re-picking the same file resolves to the same
// path and returns without copying (no cache growth from repeated picks), while a different file
// can never collide. `stem` is the URI's own display name when it carries one, so the track list
// still shows something the user recognises instead of a hash.
//
// STREAMED, NEVER BUFFERED: the hash is computed while the bytes are copied, in 1 MiB windows —
// a 100 MB audio file must not become a 100 MB allocation just to be named. The copy lands on a
// unique temp and is published by rename, so a crash mid-copy leaves no half file under the
// final name (same publish discipline as load_audio_file).
//
// EXTENSION: many media-provider URIs carry no filename at all (`content://media/external/audio/
// media/123`). The extension is load-bearing downstream (import_score_file dispatches on it,
// load_audio_file branches on `ext == "wav"`), so when the URI does not yield one we sniff the
// first bytes instead of guessing.
// ─────────────────────────────────────────────────────────────────────────────────────────────

use std::io::{Read, Write};

/// Best-effort extension from the leading bytes, for URIs that carry no filename.
///
/// Only formats this app actually accepts are recognised; an unknown head returns None and the
/// caller gets a name with no extension rather than a wrong one (a wrong extension would silently
/// route the file down the wrong parser, which is worse than an explicit error).
fn sniff_extension(head: &[u8]) -> Option<&'static str> {
    if head.len() >= 4 {
        match &head[0..4] {
            b"MThd" => return Some("mid"),
            b"fLaC" => return Some("flac"),
            b"OggS" => return Some("ogg"),
            _ => {}
        }
        if &head[0..3] == b"ID3" {
            return Some("mp3");
        }
        if &head[0..4] == b"RIFF" && head.len() >= 12 && &head[8..12] == b"WAVE" {
            return Some("wav");
        }
        if head.len() >= 12 && &head[4..8] == b"ftyp" {
            // ISO-BMFF: m4a/aac live here; the app treats them as one "m4a" export family.
            return Some("m4a");
        }
    }
    // Raw MPEG audio frame sync (no ID3 tag).
    if head.len() >= 2 && head[0] == 0xFF && (head[1] & 0xE0) == 0xE0 {
        return Some("mp3");
    }
    // Text formats: ustx is YAML, ust is INI-like. Both are UTF-8 with an optional BOM.
    if head.iter().take(512).all(|b| *b == 0 || *b >= 0x09) {
        let text = String::from_utf8_lossy(head);
        if text.contains("ustx_version") || text.contains("ustx_") {
            return Some("ustx");
        }
        if text.contains("[#SETTING]") || text.contains("[#TRACK]") {
            return Some("ust");
        }
    }
    None
}

/// Make `name` safe as a single path component and strip its extension.
fn split_name(name: &str) -> (String, String) {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (stem, ext) = match base.rfind('.') {
        Some(i) if i > 0 => (&base[..i], &base[i + 1..]),
        _ => (base, ""),
    };
    let stem: String = stem
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let stem = stem.trim().trim_matches('_').to_string();
    let stem = if stem.is_empty() { "picked".to_string() } else { stem.chars().take(48).collect() };
    let ext: String = ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    (stem, ext.chars().take(8).collect())
}

/// The filename a content:// URI itself suggests, if any.
///
/// DocumentProvider URIs encode a document id after the last '/', percent-escaped, e.g.
/// `…/document/primary%3AMusic%2Fsong.mp3` → `primary:Music/song.mp3` → `song.mp3`. Media-provider
/// URIs (`…/audio/media/123`) encode nothing useful and yield None.
fn name_from_uri(uri: &str) -> Option<String> {
    let raw = uri.rsplit('/').next()?;
    let decoded = percent_decode(raw);
    let base = decoded.rsplit(['/', '\\']).next()?.trim().to_string();
    if base.is_empty() {
        return None;
    }
    // A bare numeric id (`123`) is not a name; a real name has a dot and non-digits.
    if base.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(base)
}

/// Minimal %XX decoding — enough for document ids; avoids pulling a percent-encoding crate in.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Resolve a picked `content://` URI into a real file inside the app's cache, returning its path.
///
/// Non-URI inputs are returned untouched, so this is safe to call unconditionally from callers
/// that do not know which platform they are on.
#[tauri::command]
pub async fn materialize_uri(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    uri: String,
    suggested_name: Option<String>,
    group: Option<String>,
) -> Result<String, String> {
    if !crate::util::is_content_uri(&uri) {
        return Ok(uri);
    }
    let mut dir = state.cache_dir.join("picked");
    if let Some(ref group) = group {
        if group.len() > 100 || group.is_empty() || !group.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err("PICK_INVALID_GROUP".into());
        }
        dir.push(group);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("PICK_MATERIALIZE_FAIL: mkdir — {e}"))?;

    let mut hint = suggested_name.or_else(|| name_from_uri(&uri));
    #[cfg(target_os = "android")]
    {
        let info: crate::android_files::DocumentInfo = crate::android_files::call(
            &app, "info", serde_json::json!({ "uri": uri }),
        ).await?;
        if !info.name.is_empty() { hint = Some(info.name); }
    }
    if group.is_some() {
        let name = hint.as_deref().ok_or("PICK_NAME_REQUIRED")?;
        if name.is_empty() || name == "." || name == ".." || name.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
            return Err("PICK_INVALID_NAME".into());
        }
    }
    let (stem, hint_ext) = match &hint {
        Some(n) => split_name(n),
        None => ("picked".to_string(), String::new()),
    };

    // Stream the bytes out of the SAF file descriptor: hash + copy in one pass, 1 MiB windows.
    let mut src = crate::util::open_dest_for_read(&app, &uri)
        .map_err(|e| format!("PICK_MATERIALIZE_FAIL: open — {e}"))?;
    let tmp = dir.join(format!(
        "{}.{}.part",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
    ));
    let mut hasher = xxhash_rust::xxh3::Xxh3Default::new();
    let mut head = Vec::<u8>::with_capacity(4096);
    let written = (|| -> std::io::Result<u64> {
        let mut out = std::fs::File::create(&tmp)?;
        let mut buf = vec![0u8; 1 << 20];
        let mut total = 0u64;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if head.len() < 4096 {
                let take = (4096 - head.len()).min(n);
                head.extend_from_slice(&buf[..take]);
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            total += n as u64;
        }
        out.flush()?;
        Ok(total)
    })();
    let written = match written {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("PICK_MATERIALIZE_FAIL: copy — {e}"));
        }
    };
    if written == 0 {
        let _ = std::fs::remove_file(&tmp);
        return Err("PICK_MATERIALIZE_FAIL: empty file".to_string());
    }
    drop(src);

    let hash = format!("{:016x}", hasher.digest());
    let short = &hash;
    let ext = if hint_ext.is_empty() {
        sniff_extension(&head).unwrap_or("").to_string()
    } else {
        hint_ext
    };
    let leaf = if group.is_some() {
        let name = hint.as_deref().ok_or("PICK_NAME_REQUIRED")?;
        if name.is_empty() || name == "." || name == ".." || name.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
            let _ = std::fs::remove_file(&tmp);
            return Err("PICK_INVALID_NAME".into());
        }
        name.to_string()
    } else if ext.is_empty() {
        format!("{stem}-{short}")
    } else {
        format!("{stem}-{short}.{ext}")
    };
    let dest = dir.join(leaf);

    // Already materialised (same content picked twice) → drop the temp copy, reuse the existing
    // file. This is what keeps repeated picks from growing the cache.
    if dest.is_file() {
        let _ = std::fs::remove_file(&tmp);
        if group.is_some() { return Err("PICK_DUPLICATE_NAME".into()); }
        return Ok(dest.to_string_lossy().to_string());
    }
    if let Err(e) = crate::util::rename_with_retry(&tmp, &dest, "picked file") {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("PICK_MATERIALIZE_FAIL: publish — {e}"));
    }
    tracing::debug!("[utai-android-saf] materialized {} bytes from {} -> {}", written, uri, dest.display());
    Ok(dest.to_string_lossy().to_string())
}
