use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ort::session::{Session, SessionInputValue};
use ort::value::Tensor;
use parking_lot::{Mutex, RwLock};

use crate::{Result, UtaiError};

/// Max number of ONNX sessions kept resident at once.
///
/// Sessions are cached by (path + device) and are NOT freed when a pipeline drops —
/// repeated runs of the same model reuse the loaded session (skips the multi-second
/// parse + graph optimization + EP init). To bound memory, the cache is an LRU capped
/// at this size; the least-recently-used session is evicted on overflow, and the whole
/// cache is cleared when the device changes. Keep this small-ish: each MSST/voice session
/// can be hundreds of MB. S36 raised 4 → 8: the SoVITS quality path holds SIX sessions at
/// once (voice + contentvec + rmvpe + diffusion encoder + denoiser + nsf-hifigan vocoder)
/// and round-robins them per piece — at 4 the LRU would evict/rebuild a session EVERY
/// piece (multi-second stalls that read as a hang). Aux/vocoder sessions are small and the
/// aux ones sit on CPU; MSST still bounds its own footprint via release_others().
const MAX_CACHED_SESSIONS: usize = 8;

pub struct OnnxEngine {
    sessions: RwLock<HashMap<String, LoadedSession>>,
    /// key → load spec (path, mem_pattern, device override), KEPT even after a session is
    /// LRU-evicted so `run()` can REBUILD a session a consumer still holds with the SAME options.
    /// The cache is shared by voices + the F0/aux models + MSST, so eviction of a key another layer
    /// still points at must NOT hard-fail with "Session not found".
    paths: RwLock<HashMap<String, LoadSpec>>,
    device: RwLock<DeviceConfig>,
    clock: AtomicU64,
    /// Wall-clock of the last inference, for idle-release: a background sweeper frees the cached sessions
    /// after a stretch of inactivity. A new run refreshes this and reloads
    /// on demand, so actively working never pays a reload.
    last_activity: Mutex<Instant>,
    /// `run()` calls currently executing. last_activity alone can't protect a single inference call
    /// that outlasts the idle window (it's only refreshed between calls) — the sweeper skips while
    /// this is non-zero.
    in_flight: AtomicUsize,
    #[cfg(target_os = "android")]
    rvc_acceleration: Mutex<super::rvc_accel::Cache>,
    #[cfg(target_os = "android")]
    validation_cpu_only: bool,
}

/// RAII guard for `in_flight` — decrements on drop so `run()`'s error paths count down too, and
/// refreshes last_activity on exit (the idle clock must restart from the END of a long call).
struct InFlightGuard<'a>(&'a OnnxEngine);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        *self.0.last_activity.lock() = Instant::now();
        self.0.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// How a session was loaded — enough to rebuild it identically after LRU eviction.
#[derive(Clone)]
struct LoadSpec {
    path: PathBuf,
    mem_pattern: bool,
    /// Fixed CPU-class auxiliary session, or None to follow the main model policy.
    device: Option<DeviceConfig>,
}

struct LoadedSession {
    session: Mutex<Session>,
    path: PathBuf,
    last_used: AtomicU64,
    /// CPU-class session label; the Android EP chain is reported separately.
    actual_device: String,
}

#[cfg(target_os = "android")]
fn process_rss_mb() -> u64 {
    super::android_cpu::memory_kb(&std::fs::read_to_string("/proc/self/status").unwrap_or_default(), "VmRSS:") / 1024
}

#[cfg(target_os = "android")]
pub(crate) fn system_memory_mb() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    (super::android_cpu::memory_kb(&text, "MemTotal:") / 1024, super::android_cpu::memory_kb(&text, "MemAvailable:") / 1024)
}

/// One-line process and system memory snapshot from Android procfs.
pub fn memory_stamp() -> String {
    #[cfg(target_os = "android")]
    {
        let (_, avail) = system_memory_mb();
        format!("rss={} MB, physical available={} MB", process_rss_mb(), avail)
    }
    #[cfg(not(target_os = "android"))]
    {
        "memory counters unavailable".to_string()
    }
}

/// Detect allocation failures so they retain a stable localized error code.
pub(crate) fn is_alloc_failure(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("bad_alloc")
        || m.contains("bad allocation")
        || m.contains("out of memory")
        || m.contains("outofmemory")
        || m.contains("not enough memory")
        || m.contains("allocation failed")
        || m.contains("failed to allocate")
}

fn error_code_for(msg: &str, stamp: &str) -> Option<String> {
    is_alloc_failure(msg).then(|| format!("INFERENCE_LOW_MEMORY: {msg} ({stamp})"))
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceConfig {
    Cpu,
    Auto,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Clone)]
pub enum InputTensor {
    F32 { data: Vec<f32>, shape: Vec<i64> },
    I64 { data: Vec<i64>, shape: Vec<i64> },
    /// Boolean tensor — the ScoreToCV `phone_mask` input (all-true at deploy, B=1). Added S48 Phase 1c.
    Bool { data: Vec<bool>, shape: Vec<i64> },
}

/// Typed output tensor with shape (S60). GAME's graphs return bool tensors (boundaries/
/// presence/masks) and the caller needs the dynamic dims (T frames / N notes) back.
pub enum OutputTensor {
    F32 { shape: Vec<i64>, data: Vec<f32> },
    Bool { shape: Vec<i64>, data: Vec<bool> },
    I64 { shape: Vec<i64>, data: Vec<i64> },
}

impl OnnxEngine {
    pub fn new() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            paths: RwLock::new(HashMap::new()),
            device: RwLock::new(DeviceConfig::default()),
            clock: AtomicU64::new(0),
            last_activity: Mutex::new(Instant::now()),
            in_flight: AtomicUsize::new(0),
            #[cfg(target_os = "android")]
            rvc_acceleration: Mutex::new(super::rvc_accel::Cache::default()),
            #[cfg(target_os = "android")]
            validation_cpu_only: false,
        }
    }

    /// Isolate RVC format validation from the user's Android EP policy.
    #[cfg(target_os = "android")]
    pub(crate) fn new_rvc_validation_cpu() -> Self {
        Self { validation_cpu_only: true, ..Self::new() }
    }

    fn build_for_engine(&self, path: &Path, device: &DeviceConfig, mem_pattern: bool) -> Result<(Session, String)> {
        #[cfg(target_os = "android")]
        if self.validation_cpu_only {
            let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4));
            let builder = Session::builder().map_err(|e| UtaiError::Inference(format!("RVC validation CPU EP: {e}")))?
                .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
                .and_then(|b| b.with_intra_threads(threads))
                .and_then(|b| b.with_intra_op_spinning(false))
                .and_then(|b| b.with_memory_pattern(mem_pattern))
                .and_then(|b| b.with_execution_providers([ort::ep::CPU::default().build().error_on_failure()]))
                .map_err(|e| UtaiError::Inference(format!("RVC validation CPU EP: {e}")))?;
            return commit(builder, path).map(|session| (session, "CPU (validation)".into()));
        }
        build_session(path, device, mem_pattern)
    }

    pub fn set_device(&self, config: DeviceConfig) {
        let changed = *self.device.read() != config;
        tracing::info!("Device preference set to: {:?}", config);
        *self.device.write() = config;
        // Cached sessions were built for the previous execution provider — drop them so
        // they rebuild for the new device on next load (and free the old EP's memory).
        if changed {
            // Tear down evicted sessions after releasing the global lock.
            let taken = std::mem::take(&mut *self.sessions.write());
            // `paths` is KEPT: keys embed the device, so old-device entries are unreachable by new
            // loads, and run() needs the surviving entry to report a mid-job device change clearly.
            if !taken.is_empty() {
                tracing::info!("Cleared {} cached ONNX session(s) after device change", taken.len());
            }
        }
    }

    pub fn device(&self) -> DeviceConfig {
        self.device.read().clone()
    }

    /// EP label actually backing a loaded session — for inference-time "what hardware ran" logging.
    pub fn resolved_device(&self, session_id: &str) -> Option<String> {
        self.sessions.read().get(session_id).map(|s| s.actual_device.clone())
    }

    fn make_key(path: &Path, device: &DeviceConfig) -> String {
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        format!("{}|{:?}", canon.display(), device)
    }

    /// Load (or reuse) a session for `path` under the current device.
    ///
    /// Returns a stable cache key (used as the session id by `run`). A second call for the
    /// same (path, device) returns the cached session with no reload.
    /// Load with memory-pattern ENABLED (default; correct for static-shape models — MSST chunks).
    pub fn load_model(&self, path: &PathBuf) -> Result<String> {
        self.load_model_opts(path, true, None)
    }

    /// Load with explicit memory-pattern control, following the global device. Dynamic-shape
    /// models (voice: per-chunk T varies) pass `mem_pattern=false`.
    pub fn load_model_with(&self, path: &PathBuf, mem_pattern: bool) -> Result<String> {
        self.load_model_opts(path, mem_pattern, None)
    }

    /// Use a fixed CPU-class cache key, or use `load_model_with` to follow the main policy.
    pub fn load_model_on(
        &self,
        path: &PathBuf,
        mem_pattern: bool,
        device_override: DeviceConfig,
    ) -> Result<String> {
        self.load_model_opts(path, mem_pattern, Some(device_override))
    }

    /// Register a real, reloadable handle without creating an ORT session. Score synthesis
    /// already supplies pitch/features, so its audio extractors are usually never called.
    /// If second encoding needs ContentVec, run() loads it with the normal device/cache rules.
    pub fn defer_model(&self, path: &Path, device_override: Option<DeviceConfig>) -> Result<String> {
        if !path.is_file() {
            return Err(UtaiError::Inference(format!("Model file not found: {}", path.display())));
        }
        let device = device_override.clone().unwrap_or_else(|| self.device());
        let key = Self::make_key(path, &device);
        self.paths.write().entry(key.clone()).or_insert_with(|| LoadSpec {
            path: path.to_path_buf(), mem_pattern: false, device: device_override,
        });
        tracing::debug!("Deferred audio extractor: {}", path.display());
        Ok(key)
    }

    fn load_model_opts(
        &self,
        path: &PathBuf,
        mem_pattern: bool,
        device_override: Option<DeviceConfig>,
    ) -> Result<String> {
        *self.last_activity.lock() = Instant::now(); // loading counts as activity (don't release mid-load)
        if !path.exists() {
            return Err(UtaiError::Inference(format!(
                "Model file not found: {}",
                path.display()
            )));
        }

        // Effective device = the per-session override, else the global preference.
        let device = device_override
            .clone()
            .unwrap_or_else(|| self.device.read().clone());
        let key = Self::make_key(path, &device);
        let tick = self.clock.fetch_add(1, Ordering::Relaxed);
        // Remember the full spec under this key so an evicted session rebuilds identically.
        self.paths.write().insert(
            key.clone(),
            LoadSpec {
                path: path.clone(),
                mem_pattern,
                device: device_override,
            },
        );

        // Cache hit → reuse, no reload.
        if let Some(loaded) = self.sessions.read().get(&key) {
            loaded.last_used.store(tick, Ordering::Relaxed);
            tracing::info!("Reusing cached ONNX session: {}", path.display());
            return Ok(key);
        }

        // Miss → build outside the write lock (commit_from_file is the slow part).
        tracing::info!("Building ONNX session: {} (device={:?})", path.display(), device);
        let (session, actual_device) = self.build_for_engine(path, &device, mem_pattern)?;

        // Declared before the guard so LRU-evicted sessions tear down AFTER the write lock
        // releases (drop order is reverse declaration order).
        let mut evicted: Vec<LoadedSession> = Vec::new();
        let mut sessions = self.sessions.write();
        // Another thread may have built the same model while we were compiling.
        if !sessions.contains_key(&key) {
            // Preserve separate LRU budgets for CPU-keyed auxiliaries and Auto sessions.
            // Both can use the configured Android provider chain.
            let new_is_cpu = actual_device == "CPU";
            let same_class = |v: &LoadedSession| (v.actual_device == "CPU") == new_is_cpu;
            while sessions.values().filter(|v| same_class(v)).count() >= MAX_CACHED_SESSIONS {
                let evict = sessions
                    .iter()
                    .filter(|(_, v)| same_class(v))
                    .min_by_key(|(_, v)| v.last_used.load(Ordering::Relaxed))
                    .map(|(k, _)| k.clone());
                match evict {
                    Some(k) => {
                        evicted.extend(sessions.remove(&k));
                        tracing::info!(
                            "Evicted least-recently-used ONNX session (per-class cache cap {})",
                            MAX_CACHED_SESSIONS
                        );
                    }
                    None => break,
                }
            }
            sessions.insert(
                key.clone(),
                LoadedSession {
                    session: Mutex::new(session),
                    path: path.clone(),
                    last_used: AtomicU64::new(tick),
                    actual_device,
                },
            );
            tracing::info!(
                "Loaded ONNX model: {} ({} session(s) cached)",
                path.display(),
                sessions.len()
            );
        }
        Ok(key)
    }

    pub fn unload_model(&self, id: &str) {
        // The write guard is a temporary — released at the end of this statement, so the
        // removed session (bound to a local) tears down AFTER the lock, like everywhere else.
        let removed = self.sessions.write().remove(id);
        if removed.is_some() {
            tracing::info!("Unloaded ONNX session");
        }
    }

    /// Move matching sessions out under lock; let their teardown run after unlocking.
    fn take_sessions_where(
        &self,
        mut evict: impl FnMut(&str, &LoadedSession) -> bool,
    ) -> Vec<LoadedSession> {
        let mut sessions = self.sessions.write();
        let keys: Vec<String> = sessions
            .iter()
            .filter(|(k, v)| evict(k, v))
            .map(|(k, _)| k.clone())
            .collect();
        keys.iter().filter_map(|k| sessions.remove(k)).collect()
    }

    /// Make room for a large separation model; evicted sessions reload on demand.
    pub fn release_others(&self, keep_path: &Path) -> usize {
        let removed = self.take_sessions_where(|_, s| s.path != keep_path);
        let n = removed.len();
        drop(removed);
        if n > 0 {
            tracing::info!("Released {n} cached ONNX session(s) before loading {}", keep_path.display());
        }
        n
    }

    /// Make room for a voice job. Keep CPU-keyed auxiliaries and sessions needed
    /// by this job (path-prefix match), and preserve all reload specs.
    pub fn release_working_sessions_except(&self, keep: &[PathBuf]) -> usize {
        let removed = {
            let paths = self.paths.read();
            self.take_sessions_where(|key, _| {
                let Some(spec) = paths.get(key) else { return false };
                if matches!(spec.device, Some(DeviceConfig::Cpu)) {
                    return false;
                }
                !keep.iter().any(|k| spec.path.starts_with(k))
            })
        };
        let n = removed.len();
        drop(removed);
        if n > 0 {
            tracing::info!("Released {n} cached ONNX session(s) not needed by this voice run");
        }
        n
    }

    /// Unload every session (AND its reload spec) whose file path equals `prefix` or lives
    /// under it. Used when a model's on-disk artifacts are replaced/deleted (re-import):
    /// the engine caches by path, so without this a re-imported `<stem>.f0.onnx` /
    /// `<stem>.diffusion/*.onnx` would keep serving the OLD graph. Removing from `paths`
    /// too is deliberate — reload-on-miss must not resurrect a stale spec for a replaced
    /// file. Prefix matching is on the raw stored path (same base the loaders passed in).
    pub fn unload_paths_with_prefix(&self, prefix: &Path) -> usize {
        let keys: Vec<String> = {
            let paths = self.paths.read();
            paths
                .iter()
                .filter(|(_, spec)| spec.path.starts_with(prefix))
                .map(|(k, _)| k.clone())
                .collect()
        };
        if keys.is_empty() {
            return 0;
        }
        let removed: Vec<LoadedSession> = {
            let mut sessions = self.sessions.write();
            keys.iter().filter_map(|k| sessions.remove(k)).collect()
        };
        {
            let mut paths = self.paths.write();
            for k in &keys {
                paths.remove(k);
            }
        }
        drop(removed); // teardown outside the sessions lock
        tracing::info!(
            "Unloaded {} session spec(s) under {} (files replaced)",
            keys.len(),
            prefix.display()
        );
        keys.len()
    }

    /// Drop all cached sessions (frees their memory). Safe to call between runs.
    pub fn clear_sessions(&self) {
        #[cfg(target_os = "android")]
        { *self.rvc_acceleration.lock() = Default::default(); }
        let taken = std::mem::take(&mut *self.sessions.write());
        let n = taken.len();
        drop(taken); // teardown outside the sessions lock
        if n > 0 {
            tracing::info!("Cleared {} cached ONNX session(s)", n);
        }
    }

    pub fn is_loaded(&self, id: &str) -> bool {
        self.sessions.read().contains_key(id)
    }

    /// Free all cached sessions IF there's been no inference for `idle`. Returns the count released.
    /// Reclaim resident memory after the user stops working. The next run reloads on demand
    /// (the `paths` map survives). `in_flight` protects calls that outlast `idle`,
    /// and activity is re-checked under the write lock against a run() that started while acquiring it.
    pub fn release_if_idle(&self, idle: Duration) -> usize {
        if self.in_flight.load(Ordering::Relaxed) > 0 || self.last_activity.lock().elapsed() < idle {
            return 0;
        }
        let taken = {
            let mut sessions = self.sessions.write();
            if self.in_flight.load(Ordering::Relaxed) > 0
                || self.last_activity.lock().elapsed() < idle
            {
                return 0;
            }
            std::mem::take(&mut *sessions) // keep `paths` so run() can reload-on-miss
        };
        #[cfg(target_os = "android")]
        if let Some(mut cache) = self.rvc_acceleration.try_lock() {
            if self.in_flight.load(Ordering::Relaxed) == 0 && self.last_activity.lock().elapsed() >= idle {
                *cache = Default::default();
            }
        }
        let n = taken.len();
        if n == 0 {
            return 0;
        }
        drop(taken); // teardown outside the sessions lock
        tracing::info!("Idle — released {} cached ONNX session(s) to free memory", n);
        n
    }

    #[cfg(target_os = "android")]
    pub(super) fn try_rvc_acceleration(
        &self,
        session_id: &str,
        frames: usize,
        score_tail: Option<usize>,
        inputs: &[(&str, InputTensor)],
    ) -> Option<Vec<f32>> {
        use super::rvc_accel::{Key, Mode};
        let prefs = super::android_runtime::snapshot();
        let mode = if score_tail.is_some() {
            if !prefs.rvc_score.enabled() {
                return None;
            }
            Mode::Score(prefs.rvc_score)
        } else {
            Mode::from_switches(prefs.rvc_local_static, prefs.rvc_hot_int8)?
        };
        let ep = android_ep_mode();
        if !(ep == "auto" || ep.contains("xnn")) {
            return None;
        }
        let path = self.paths.read().get(session_id)?.path.clone();
        let key = Key::new(&path, frames, super::android_runtime::thread_count()?, mode, score_tail)?;
        *self.last_activity.lock() = Instant::now();
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        let _in_flight = InFlightGuard(self);
        self.rvc_acceleration.lock().run(key, inputs, frames, score_tail)
    }

    /// f32-only convenience wrapper over `run_typed` — every voice/aux model returns f32
    /// tensors, so this stays the pipeline-facing signature. Non-f32 graphs (GAME's bool
    /// boundaries/presence) go through `run_typed` directly.
    pub fn run(
        &self,
        session_id: &str,
        inputs: Vec<(&str, InputTensor)>,
    ) -> Result<Vec<Vec<f32>>> {
        let outputs = self.run_typed(session_id, inputs)?;
        let mut result = Vec::with_capacity(outputs.len());
        for (i, out) in outputs.into_iter().enumerate() {
            match out {
                OutputTensor::F32 { data, .. } => result.push(data),
                _ => {
                    return Err(UtaiError::Inference(format!(
                        "Output {}: expected an f32 tensor",
                        i
                    )))
                }
            }
        }
        Ok(result)
    }

    /// Run returning TYPED outputs with shapes. Needed by graphs whose outputs are not all
    /// f32 and whose dynamic dims (T frames / N notes) the caller must recover from the
    /// shape (GAME midi_extract, S60). Same session/reload/in-flight semantics as `run`.
    pub fn run_typed(
        &self,
        session_id: &str,
        inputs: Vec<(&str, InputTensor)>,
    ) -> Result<Vec<OutputTensor>> {
        *self.last_activity.lock() = Instant::now();
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        let _in_flight = InFlightGuard(self); // declared before `sessions` so its Drop runs lock-free
        // Reload-on-miss: the shared LRU cache may have evicted a session a consumer still holds.
        // Rebuild it from the remembered path (same key, same device) instead of hard-failing.
        self.reload_if_missing(session_id)?;
        let mut sessions = self.sessions.read();
        if !sessions.contains_key(session_id) {
            // A concurrent cache eviction can race the first reload check.
            drop(sessions);
            self.reload_if_missing(session_id)?;
            sessions = self.sessions.read();
        }
        let loaded = sessions.get(session_id).ok_or_else(|| {
            UtaiError::Inference(format!("Session '{}' not found", session_id))
        })?;

        loaded
            .last_used
            .store(self.clock.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);

        let mut session = loaded.session.lock();
        let mut input_values: Vec<(Cow<str>, SessionInputValue)> = Vec::new();

        for (name, tensor) in inputs {
            let value: SessionInputValue = match tensor {
                InputTensor::F32 { data, shape } => {
                    Tensor::from_array((shape, data.into_boxed_slice()))
                        .map_err(|e| UtaiError::Inference(format!("Input '{}': {}", name, e)))?
                        .into()
                }
                InputTensor::I64 { data, shape } => {
                    Tensor::from_array((shape, data.into_boxed_slice()))
                        .map_err(|e| UtaiError::Inference(format!("Input '{}': {}", name, e)))?
                        .into()
                }
                InputTensor::Bool { data, shape } => {
                    Tensor::from_array((shape, data.into_boxed_slice()))
                        .map_err(|e| UtaiError::Inference(format!("Input '{}': {}", name, e)))?
                        .into()
                }
            };
            input_values.push((Cow::Borrowed(name), value));
        }

        #[cfg(target_os = "android")]
        let cpu_probe = super::android_cpu::CpuProbe::start();
        let run_outcome: Result<Vec<OutputTensor>> = (|| {
            let outputs = session
                .run(input_values)
                .map_err(|e| UtaiError::Inference(format!("Inference failed: {}", e)))?;
            let mut result = Vec::with_capacity(outputs.len());
            for i in 0..outputs.len() {
                let out = &outputs[i];
                let typed = if let Ok((shape, data)) = out.try_extract_tensor::<f32>() {
                    OutputTensor::F32 { shape: shape.to_vec(), data: data.to_vec() }
                } else if let Ok((shape, data)) = out.try_extract_tensor::<bool>() {
                    OutputTensor::Bool { shape: shape.to_vec(), data: data.to_vec() }
                } else if let Ok((shape, data)) = out.try_extract_tensor::<i64>() {
                    OutputTensor::I64 { shape: shape.to_vec(), data: data.to_vec() }
                } else {
                    return Err(UtaiError::Inference(format!(
                        "Output {}: unsupported tensor dtype (expected f32/bool/i64)",
                        i
                    )));
                };
                result.push(typed);
            }
            Ok(result)
        })();
        #[cfg(target_os = "android")]
        cpu_probe.finish(&loaded.path);

        run_outcome.map_err(|e| {
            let stamp = memory_stamp();
            let e = error_code_for(&e.to_string(), &stamp)
                .map(UtaiError::Inference)
                .unwrap_or(e);
            tracing::error!("Inference run failed ({session_id}): {e} [{stamp}]");
            e
        })
    }

    /// Reload-on-miss body shared by `run_typed`'s two lookup attempts: rebuild an evicted /
    /// recycled session from its remembered spec — or fail clearly when a mid-job device
    /// switch orphaned the key (load_model would rebuild under the CURRENT device's key,
    /// never this one; forced-device sessions — aux on CPU — are immune by construction).
    fn reload_if_missing(&self, session_id: &str) -> Result<()> {
        if self.sessions.read().contains_key(session_id) {
            return Ok(());
        }
        let spec = self.paths.read().get(session_id).cloned();
        if let Some(spec) = spec {
            let effective = spec.device.clone().unwrap_or_else(|| self.device.read().clone());
            if Self::make_key(&spec.path, &effective) != session_id {
                return Err(UtaiError::Inference(
                    "Device preference changed while a job was running — re-run the job".to_string(),
                ));
            }
            tracing::info!("ONNX session evicted — reloading: {}", spec.path.display());
            self.load_model_opts(&spec.path, spec.mem_pattern, spec.device)?;
        }
        Ok(())
    }
}

/// ⚙ 出厂默认 = **关**(逐位不变)。`UTAI_ORT_DETERMINISTIC=1` 打开 ORT 的确定性内核,
/// `UTAI_ORT_INTRA_THREADS=<n>` 固定 intra-op 线程数(`1` = 浮点求和顺序固定,最硬也最慢)。
///
/// ## ⛔ 它治的是什么(S162 实测)
/// **整曲渲染不是可复现的**:同一个二进制、同一条命令、**同一个批次**里跑两遍,
/// 拼接前 / 归一化前的台身 `base.f32` **哈希就不同**
/// (幅度谱 |Δ| 中位 **0.28-0.94 dB** / p90 1.9-6.8,波形残差 −7…−16 dB)。
/// 我们自己的 RNG 是种子化的(`chunk_rng(seed, chunk_idx)`,判据钉着)⇒ 动态来源只剩 ORT。
/// ⚠ 而 mg 台子四个 session **全是 `device=Cpu`** ⇒ 这是 **CPU EP** 的多线程归约顺序,
/// 不是 cuDNN 的算法搜索(那条假说当场被日志否掉了)。
///
/// ## ⛔⛔ 两个旋钮**都已实测无效** —— 留着只是为了别再试一遍
/// 同一批次、同一二进制、命令逐字相同,`base.f32` 的哈希:
/// * **阴性对照**(不开旋钮)`51cc6843…` ≠ `53e6054f…` ⇒ 确认当天确实不复现;
/// * `UTAI_ORT_DETERMINISTIC=1` ⇒ `038a9324…` ≠ `fed7c440…`,wall 也一模一样
///   (280.2 / 279.5 vs 279.8)⇒ **连代码路径都没换**;
/// * `UTAI_ORT_INTRA_THREADS=1` ⇒ `8d14a7f9…` ≠ `058e88ae…`,而且**慢 2.5 倍**
///   (714.0 / 708.8 s)。
/// ⇒ 根因**仍然开着**。下一个嫌疑:**`with_memory_pattern(false)`**(语音模型走这一支)——
///   关掉内存模式 ⇒ 每次分配地址不同 ⇒ SIMD 对齐不同 ⇒ 不同的向量化路径 ⇒ 不同舍入;
///   ⚠ 而那条 doc 说关它是为了 **VRAM**,mg 台子却全在 **CPU** 上,那个理由在这里不适用。
///
/// ## ⇒ 后果(这条已经有实用答案,不必等根因)
/// **整曲跨臂比较有一层噪声底**,而且⛔**噪声底不是一个数,是【每把尺子 × 每个测量层】
/// 各自一个数**:竖线盲搜计数在 `base`(纯解码)上是 ±1.5%,而在**成品**上是 **±10%**
/// (救援与拼接把它放大 6 倍);逐 bin 幅度差是 ~1 dB。
/// ⇒ 验收一律走**同一次 run 内的转储**或**同一份缓冲进出的探针**;整曲臂**只用来听**。
///
/// ⛔ S23 硬规矩:任何新 EP / session 选项必须**在真模型上 A/B 跑过**才许出厂。
fn ort_determinism(
    b: ort::session::builder::SessionBuilder,
) -> Result<ort::session::builder::SessionBuilder> {
    let mut b = b;
    if std::env::var("UTAI_ORT_DETERMINISTIC").map(|v| v.trim() == "1").unwrap_or(false) {
        b = b
            .with_deterministic_compute(true)
            .map_err(|e| UtaiError::Inference(format!("Deterministic compute: {}", e)))?;
    }
    if let Some(n) = std::env::var("UTAI_ORT_INTRA_THREADS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n >= 1)
    {
        b = b
            .with_intra_threads(n)
            .map_err(|e| UtaiError::Inference(format!("Intra threads: {}", e)))?;
    }
    Ok(b)
}

/// [utai-android-ep-chain] Android execution-provider chain.
///
/// The maven `onnxruntime-android` build we ship (1.24.3) contains exactly three
/// execution providers: CPU (MLAS), NNAPI, XNNPACK. Every session used to register
/// `[CPU]` alone, leaving both accelerators idle. XNNPACK in particular is a real
/// kernel library for Conv/Gemm/MatMul, and ORT's own guidance is to use it on ARM
/// and x86 Android; NNAPI reaches the device NPU/GPU through the platform driver.
///
/// Order matters: ORT asks each provider in turn whether it can take a node, so the
/// accelerators go first and MLAS catches everything they refuse (SoVITS is Conv1d
/// heavy, and XNNPACK's Conv support is Conv2D-shaped — a lot of the graph will fall
/// through to MLAS, which is fine and is exactly why CPU stays in the chain).
///
/// Registration is deliberately NOT `error_on_failure`: a device without an NNAPI
/// driver, or an API level below 29 where the NNAPI flags are unsupported, must
/// degrade to plain CPU rather than fail the render.
///
/// `UTAI_ANDROID_EP` switches the chain at runtime for A/B measurement:
///   unset / "auto" -> XNNPACK, NNAPI, CPU
///   "off" / "cpu"  -> CPU only (pre-patch behaviour)
///   "xnnpack"      -> XNNPACK, CPU
///   "nnapi"        -> NNAPI, CPU
// [utai-android-ep-mode] A/B switch + one-shot EP availability report.
/// Where the A/B switch lives.
///
/// Android apps get no environment variables from the outside, so a strict
/// same-binary A/B of the accelerator chain (`auto` vs `off`) used to require a
/// rebuild + reinstall per measurement. The host can instead drop a one-word
/// file into the 9p share (`D:\Program Files\Tencent\AndrowsData\app\utai-data\ep_mode.txt`,
/// seen inside the guest as `/data/share/utai-data/ep_mode.txt`) and relaunch:
/// the next start builds every session with that chain.
///
/// Precedence: `UTAI_ANDROID_EP` (if set) > the share file > `auto`.
fn android_ep_mode() -> String {
    static DEVICE_ABI: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let abi = DEVICE_ABI.get_or_init(|| {
        std::process::Command::new("/system/bin/getprop")
            .arg("ro.product.cpu.abi").output().ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .unwrap_or_default()
    });
    let requested = std::env::var("UTAI_ANDROID_EP").ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::fs::read_to_string("/data/share/utai-data/ep_mode.txt").ok())
        .unwrap_or_else(|| {
            let mode = super::android_runtime::snapshot().mode;
            if mode == "legacy" { "auto".into() } else { mode }
        }).trim().to_ascii_lowercase();
    let effective = super::android_policy::effective_mode(&requested, std::env::consts::ARCH, abi);
    if effective != requested {
        static LOGGED: std::sync::Once = std::sync::Once::new();
        LOGGED.call_once(|| tracing::warn!(
            "ARM native bridge on {abi}: automatic inference uses XNNPACK -> CPU; NNAPI disabled after translated-driver heap corruption"
        ));
    }
    effective.to_string()
}

/// Report, once per process, which accelerators this ORT build exposes.
///
/// `is_ep_available` asks ORT's `GetAvailableProviders`, so this distinguishes
/// "the EP registered but had nothing to do" from "the library never shipped it"
/// — without it, a chain that silently degraded to CPU is indistinguishable from
/// a chain that simply found no eligible nodes.
fn log_android_ep_availability() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    /// True iff ORT accepts this provider on a real session builder.
    fn probe(build: fn() -> ort::ep::ExecutionProviderDispatch) -> bool {
        match Session::builder() {
            Ok(builder) => builder
                .with_execution_providers([build().error_on_failure()])
                .is_ok(),
            Err(_) => false,
        }
    }
    let xnn = probe(|| ort::ep::XNNPACK::default().build());
    let nnapi = probe(|| ort::ep::NNAPI::default().with_disable_cpu(true).build());
    let cpu = probe(|| ort::ep::CPU::default().build());
    // eprintln, not tracing: see the doc comment on the module patch — logcat
    // truncates the tracing-prefixed lines before the interesting part.
    eprintln!(
        "[ep] available xnnpack={} nnapi={} cpu={} mode={}",
        xnn, nnapi, cpu, android_ep_mode()
    );
}

fn android_ep_chain() -> Vec<ort::ep::ExecutionProviderDispatch> {
    let mode = android_ep_mode();
    log_android_ep_availability();
    let cpu_only = mode == "off" || mode == "cpu" || mode == "none";
    let want_xnn = !cpu_only && (mode.is_empty() || mode == "auto" || mode.contains("xnn"));
    let want_nnapi = !cpu_only && (mode.is_empty() || mode == "auto" || mode.contains("nnapi"));

    let mut chain: Vec<ort::ep::ExecutionProviderDispatch> = Vec::new();
    if want_xnn {
        // ORT 1.24.3 defaults both option sizes to zero. XNNPACK copies that zero,
        // then only creates a pthread pool when size > 1: default is NOT one per core.
        let mut xnn = ort::ep::XNNPACK::default();
        if let Some(threads) = super::android_runtime::thread_count().and_then(std::num::NonZeroUsize::new) {
            xnn = xnn.with_intra_op_num_threads(threads);
        }
        chain.push(xnn.build());
    }
    if want_nnapi {
        // disable_cpu: NNAPI's own CPU fallback is slower than MLAS, so unsupported
        // nodes should come back to ORT instead of running in the NNAPI driver.
        chain.push(ort::ep::NNAPI::default().with_disable_cpu(true).build());
    }
    chain.push(ort::ep::CPU::default().build());
    chain
}

/// The provider chain for a CPU-class session. Android gets the accelerator chain
/// above; every other target keeps the exact single-CPU registration it shipped with.
fn cpu_ep_dispatch(_path: &Path) -> Vec<ort::ep::ExecutionProviderDispatch> {
    #[cfg(target_os = "android")]
    {
        if super::android_policy::requires_cpu_only(_path) {
            tracing::info!("[ep] autotune_a1: CPU only; bypassing XNNPACK dynamic Reshape incompatibility");
            return vec![ort::ep::CPU::default().build()];
        }
        android_ep_chain()
    }
    #[cfg(not(target_os = "android"))]
    {
        vec![ort::ep::CPU::default().build()]
    }
}

/// One-line description of the chain for the stage logs, so a community log shows
/// whether the accelerators were attempted at all.
fn ep_chain_label() -> String {
    #[cfg(target_os = "android")]
    {
        let mode = android_ep_mode();
        if mode == "off" || mode == "cpu" || mode == "none" {
            return "CPU only (UTAI_ANDROID_EP)".to_string();
        }
        if mode.is_empty() || mode == "auto" {
            return "XNNPACK -> NNAPI -> CPU".to_string();
        }
        return format!("{} (UTAI_ANDROID_EP) -> CPU", mode);
    }
    #[cfg(not(target_os = "android"))]
    {
        "CPU".to_string()
    }
}

fn base_builder(mem_pattern: bool) -> Result<ort::session::builder::SessionBuilder> {
    let builder = Session::builder()
        .map_err(|e| UtaiError::Inference(format!("Session builder: {}", e)))?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
        .map_err(|e| UtaiError::Inference(format!("Optimization: {}", e)))?;
    #[cfg(target_os = "android")]
    let builder = if let Some(threads) = super::android_runtime::thread_count() {
        // Keep CPU fallback parallel: much of SoVITS/RVC does not run on XNNPACK.
        // Disabling spin prevents idle ORT workers competing with XNNPACK's pool.
        tracing::info!("[cpu-config] ORT intra={} XNNPACK intra={} spinning=false allowed_parallelism={:?} chain={}", threads, threads, std::thread::available_parallelism(), ep_chain_label());
        builder.with_intra_threads(threads).and_then(|b| b.with_intra_op_spinning(false))
            .map_err(|e| UtaiError::Inference(format!("Android CPU threading: {e}")))?
    } else {
        tracing::info!("[cpu-config] legacy threading defaults; chain={}", ep_chain_label());
        builder
    };
    let builder = ort_determinism(builder)?;
    if !mem_pattern {
        // Dynamic-shape models (voice: T varies per chunk / per song) make ORT's memory-pattern
        // planner reserve for the largest-seen shape and HOLD it — the runtime log showed 249 MB
        // reserved for an 82 MB tensor ("block in memory pattern size … fall back to default"),
        // ×many tensors ×3 big sessions = the VRAM exhaustion the user hit. Disabling only changes
        // ALLOCATION strategy (never numerics; MSST md5 gate unaffected). MSST keeps it ON — fixed
        // chunk length = static shapes, exactly where the pattern helps.
        return builder
            .with_memory_pattern(false)
            .map_err(|e| UtaiError::Inference(format!("Disable mem pattern: {}", e)));
    }
    Ok(builder)
}

fn commit(mut builder: ort::session::builder::SessionBuilder, path: &Path) -> Result<Session> {
    // ORT's CreateSession squeezes the path through the process ACP on Windows — any character
    // outside the active codepage (e.g. 东雪莲 on a cp932 system) fails with "No mapping for the
    // Unicode character". Non-ASCII paths therefore load via memory; ASCII paths keep the
    // file route (mmap-friendly, and the entire MSST catalog is ASCII-named).
    let ascii_path = path.to_str().map(|s| s.is_ascii()).unwrap_or(false);
    if ascii_path {
        builder
            .commit_from_file(path)
            .map_err(|e| UtaiError::Inference(format!("Load model '{}': {}", path.display(), e)))
    } else {
        let bytes = std::fs::read(path)
            .map_err(|e| UtaiError::Inference(format!("Read model '{}': {}", path.display(), e)))?;
        builder
            .commit_from_memory(&bytes)
            .map_err(|e| UtaiError::Inference(format!("Load model '{}': {}", path.display(), e)))
    }
}

fn build_session(path: &Path, device: &DeviceConfig, mem_pattern: bool) -> Result<(Session, String)> {
    let builder = base_builder(mem_pattern)?
        .with_execution_providers(cpu_ep_dispatch(path))
        .map_err(|e| UtaiError::Inference(format!("CPU EP: {e}")))?;
    let session = commit(builder, path)?;
    let label = match device {
        DeviceConfig::Cpu => "CPU",
        DeviceConfig::Auto => "CPU (Auto)",
    };
    tracing::info!("ONNX device={label} (configured chain: {})", ep_chain_label());
    Ok((session, label.to_string()))
}

#[cfg(test)]
mod run_failure_taxonomy_tests {
    use super::*;

    #[test]
    fn allocation_errors_keep_the_localized_code() {
        let stamp = "rss=812 MB, physical available=56 MB";
        for raw in ["std::bad_alloc", "allocation failed", "out of memory"] {
            assert_eq!(error_code_for(raw, stamp), Some(format!("INFERENCE_LOW_MEMORY: {raw} ({stamp})")));
        }
        assert_eq!(error_code_for("Output 0: unsupported tensor dtype", stamp), None);
    }
}
