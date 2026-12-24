//! Mobile RVC job state and native preprocessing command.
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use tauri::State;
use crate::AppState;
use crate::training::mobile_batch::MEL_TARGET_REVISION;

#[tauri::command]
pub async fn get_rvc_mobile_capabilities(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let mut result: serde_json::Value = crate::android_training::call(
            &app, "probeRuntime", serde_json::json!({}),
        ).await?;
        let aux = state.models.models_dir().join(crate::models::AUX_DIR_NAME);
        let preprocessing_ready = ["contentvec_768l12.onnx", "rmvpe_e2e.onnx", "rmvpe_mel_filters.npy"]
            .iter().all(|name| aux.join(name).is_file());
        let training_assets_ready = crate::commands::assets::verify_pack_sha256(
            &state.models.models_dir(), "rvc-mobile-training",
        )?;
        let ort_version = result["ortVersion"].as_str().unwrap_or("");
        let training_runtime_ready = result["runtimeTrainingEnabled"].as_bool().unwrap_or(false)
            && ort_version.starts_with("1.24.3");
        result["preprocessingAvailable"] = serde_json::Value::Bool(preprocessing_ready);
        result["trainingAssetsAvailable"] = serde_json::Value::Bool(training_assets_ready);
        result["profiles"] = if preprocessing_ready {
            serde_json::json!([{"id":"rvc-v2-40k-768","sampleRateHz":40000,"featureDim":768,"maxBatchSize":1}])
        } else { serde_json::json!([]) };
        result["canTrain"] = serde_json::Value::Bool(
            preprocessing_ready && training_assets_ready && training_runtime_ready,
        );
        result["reasonCode"] = serde_json::Value::String(if !preprocessing_ready {
            "rvc_preprocessing_assets_missing".into()
        } else if !training_assets_ready {
            "rvc_training_graphs_not_ready".into()
        } else if !training_runtime_ready {
            "rvc_training_runtime_unavailable".into()
        } else {
            "ready".into()
        });
        return Ok(result);
    }
    #[cfg(not(target_os = "android"))]
    { let _ = (app, state); Ok(serde_json::json!({"apiVersion":1,"ortVersion":null,"runtimeTrainingEnabled":false,"preprocessingAvailable":false,"profiles":[],"canTrain":false,"reasonCode":"android_only"})) }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileSource { pub path: String, pub name: String }

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileJobSnapshot {
    pub job_id: String,
    pub seq: u64,
    pub kind: String,
    pub state: String,
    pub stage: String,
    pub completed: usize,
    pub total: usize,
    pub dataset_id: Option<String>,
    pub run_id: Option<String>,
    pub error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub training_options: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileDatasetInfo {
    pub dataset_id: String,
    pub profile_id: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub created_at_ms: u128,
    pub ready: bool,
}

struct JobControl { paused: bool, cancelled: bool }
struct MobileJob {
    snapshot: Mutex<MobileJobSnapshot>,
    metrics: Mutex<std::collections::VecDeque<MobileTrainingStep>>,
    control: Mutex<JobControl>,
    wake: Condvar,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MobileTrainingStep {
    step: usize,
    generator_loss: f64,
    discriminator_loss: f64,
    batch_ms: f64,
    update_ms: f64,
}
impl MobileJob {
    fn update(&self, f: impl FnOnce(&mut MobileJobSnapshot)) {
        let mut s = self.snapshot.lock(); f(&mut s); s.seq = s.seq.saturating_add(1);
    }
    fn checkpoint(&self) -> bool {
        self.checkpoint_before(None)
    }

    fn checkpoint_before(&self, final_stage: Option<&str>) -> bool {
        let mut c = self.control.lock();
        while c.paused && !c.cancelled {
            self.update(|snapshot| { if snapshot.state != "paused" { snapshot.state="paused".into(); } });
            self.wake.wait(&mut c);
        }
        if let Some(stage) = final_stage.filter(|_| !c.cancelled) {
            self.update(|s| { s.state = "finishing".into(); s.stage = stage.into(); });
        }
        c.cancelled
    }
}
static MOBILE_JOB: OnceLock<Mutex<Option<Arc<MobileJob>>>> = OnceLock::new();
fn slot() -> &'static Mutex<Option<Arc<MobileJob>>> { MOBILE_JOB.get_or_init(|| Mutex::new(None)) }
fn terminal(s: &MobileJobSnapshot) -> bool { matches!(s.state.as_str(), "ready" | "failed" | "cancelled") }

fn product_keys(root: &Path, dir: &str, suffix: &str) -> Result<std::collections::BTreeSet<String>, String> {
    let path = root.join(dir);
    let mut keys = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(path).map_err(|e| format!("RVC_MOBILE_PRODUCT_DIR_FAILED: {e}"))? {
        let entry = entry.map_err(|e| format!("RVC_MOBILE_PRODUCT_LIST_FAILED: {e}"))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(key) = name.strip_suffix(suffix) { keys.insert(key.to_string()); }
    }
    Ok(keys)
}

fn validate_preprocessed_product_sets(root: &Path) -> Result<usize, String> {
    let gt = product_keys(root, "0_gt_wavs", ".wav")?;
    let wav16 = product_keys(root, "1_16k_wavs", ".wav")?;
    let coarse = product_keys(root, "2a_f0", ".wav.npy")?;
    let f0 = product_keys(root, "2b-f0nsf", ".wav.npy")?;
    let features = product_keys(root, "3_feature768", ".npy")?;
    if gt.is_empty() || gt != wav16 || gt != coarse || gt != f0 || gt != features {
        return Err(format!("RVC_MOBILE_PRODUCT_SET_MISMATCH: gt={} wav16={} coarse={} f0={} features={}",
            gt.len(), wav16.len(), coarse.len(), f0.len(), features.len()));
    }
    Ok(gt.len())
}

#[tauri::command]
pub async fn start_rvc_mobile_preprocessing(
    state: State<'_, Arc<AppState>>,
    sources: Vec<MobileSource>,
    profile_id: String,
) -> Result<MobileJobSnapshot, String> {
    #[cfg(not(target_os = "android"))] { let _ = (state, sources, profile_id); return Err("ANDROID_ONLY".into()); }
    #[cfg(target_os = "android")]
    {
        if profile_id != "rvc-v2-40k-768" { return Err("RVC_MOBILE_PROFILE_UNSUPPORTED".into()); }
        if sources.is_empty() || sources.len() > 512 { return Err("RVC_MOBILE_SOURCE_COUNT_INVALID".into()); }
        let mut total_source_bytes = 0u64;
        for source in &sources {
            let p = Path::new(&source.path);
            let canonical = p.canonicalize().map_err(|e| format!("RVC_MOBILE_SOURCE_INVALID: {e}"))?;
            if !canonical.is_file() { return Err("RVC_MOBILE_SOURCE_NOT_FILE".into()); }
            let extension = canonical.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if !["wav", "flac", "mp3", "m4a", "ogg", "aac", "opus"].contains(&extension.as_str()) {
                return Err("RVC_MOBILE_SOURCE_FORMAT_UNSUPPORTED".into());
            }
            let size = std::fs::metadata(&canonical).map_err(|e| format!("RVC_MOBILE_SOURCE_STAT_FAILED: {e}"))?.len();
            if size == 0 || size > 512 * 1024 * 1024 { return Err("RVC_MOBILE_SOURCE_SIZE_INVALID".into()); }
            total_source_bytes = total_source_bytes.saturating_add(size);
            if total_source_bytes > 2 * 1024 * 1024 * 1024 { return Err("RVC_MOBILE_DATASET_TOO_LARGE".into()); }
            // Only app-owned SAF materializations may be read by the worker. No arbitrary path IPC.
            let picked = state.cache_dir.join("picked").canonicalize().map_err(|_| "RVC_MOBILE_SOURCE_NOT_MATERIALIZED")?;
            if !canonical.starts_with(picked) { return Err("RVC_MOBILE_SOURCE_NOT_APP_OWNED".into()); }
        }
        let mut global = slot().lock();
        if let Some(existing) = global.as_ref() {
            let s = existing.snapshot.lock().clone();
            if !terminal(&s) { return Err("RVC_MOBILE_JOB_BUSY".into()); }
        }
        let id = uuid::Uuid::new_v4().to_string();
        let job = Arc::new(MobileJob {
            snapshot: Mutex::new(MobileJobSnapshot { job_id:id.clone(), seq:0, kind:"preprocessing".into(), state:"running".into(), stage:"decode-slice".into(), completed:0, total:sources.len(), dataset_id:None, run_id:None, error_code:None, training_options:None }),
            metrics: Mutex::new(std::collections::VecDeque::new()),
            control: Mutex::new(JobControl { paused:false, cancelled:false }), wake:Condvar::new(),
        });
        *global = Some(job.clone());
        drop(global);
        let app_state = Arc::clone(&state);
        let worker = job.clone();
        let task_guard = state.begin_task("training");
        std::thread::Builder::new().name("utai-rvc-mobile-prep".into()).spawn(move || {
            let _task_guard = task_guard;
            // Cache can be reclaimed by Android at any time; completed datasets and their
            // manifests belong under the durable user data root next to the model registry.
            let data_root = app_state.models.models_dir().parent().map(Path::to_path_buf)
                .unwrap_or_else(|| app_state.app_dir.clone());
            let root = data_root.join("training").join("mobile-rvc");
            let staging = root.join(format!("staging-{id}"));
            let dataset = root.join(format!("dataset-{id}"));
            let result = (|| -> Result<(), String> {
                std::fs::create_dir_all(&staging).map_err(|e| format!("RVC_MOBILE_MKDIR_FAILED: {e}"))?;
                // A process death may leave an uncommitted stage. Only reclaim our own
                // prefixed staging directories; complete dataset-* directories are immutable.
                for entry in std::fs::read_dir(&root).map_err(|e| format!("RVC_MOBILE_LIST_FAILED: {e}"))? {
                    let entry = entry.map_err(|e| format!("RVC_MOBILE_LIST_FAILED: {e}"))?;
                    if !entry.file_name().to_string_lossy().starts_with("staging-") || entry.path() == staging { continue; }
                    let meta = std::fs::symlink_metadata(entry.path()).map_err(|e| format!("RVC_MOBILE_STAGE_STAT_FAILED: {e}"))?;
                    if meta.is_dir() && !meta.file_type().is_symlink() {
                        std::fs::remove_dir_all(entry.path()).map_err(|e| format!("RVC_MOBILE_ORPHAN_STAGE_CLEANUP_FAILED: {e}"))?;
                    }
                }
                let models_dir = app_state.models.models_dir();
                let slice_started = std::time::Instant::now();
                for (index, source) in sources.iter().enumerate() {
                    if worker.checkpoint() { return Err("RVC_MOBILE_CANCELLED".into()); }
                    crate::training::mobile_preprocess::preprocess_source_file(Path::new(&source.path), &staging, index)
                        .map_err(|e| format!("RVC_MOBILE_PREPROCESS_FAILED: {e}"))?;
                    worker.update(|s| { s.completed=index+1; });
                }
                let keys = product_keys(&staging, "1_16k_wavs", ".wav")?;
                if keys.is_empty() { return Err("RVC_MOBILE_NO_USABLE_SLICES".into()); }
                tracing::info!(job = %id, slices = keys.len(), elapsed_ms = slice_started.elapsed().as_millis() as u64, "mobile RVC slicing finished");
                for (stage, pitch) in [("extracting-pitch", true), ("extracting-features", false)] {
                    worker.update(|s| { s.stage=stage.into(); s.completed=0; s.total=keys.len(); });
                    let started = std::time::Instant::now();
                    for (index, key) in keys.iter().enumerate() {
                        if worker.checkpoint() { return Err("RVC_MOBILE_CANCELLED".into()); }
                        let wav = staging.join("1_16k_wavs").join(format!("{key}.wav"));
                        if pitch {
                            crate::training::mobile_preprocess::extract_mobile_slice_pitch(&app_state.inference, &models_dir, &staging, &wav)?;
                        } else {
                            crate::training::mobile_preprocess::extract_mobile_slice_features(&app_state.inference, &models_dir, &staging, &wav)?;
                        }
                        worker.update(|s| { s.completed=index+1; });
                    }
                    tracing::info!(job = %id, stage, slices = keys.len(), elapsed_ms = started.elapsed().as_millis() as u64, "mobile RVC extraction pass finished");
                }
                let product_count = validate_preprocessed_product_sets(&staging)?;
                worker.update(|s| { s.stage="indexing-dataset".into(); s.completed=0; s.total=product_count; });
                let mut samples = Vec::with_capacity(product_count);
                let mut products = Vec::with_capacity(product_count.saturating_mul(5) + 1);
                for (index, key) in keys.iter().enumerate() {
                    if worker.checkpoint() { return Err("RVC_MOBILE_CANCELLED".into()); }
                    let paths = [format!("0_gt_wavs/{key}.wav"), format!("1_16k_wavs/{key}.wav"),
                        format!("2a_f0/{key}.wav.npy"), format!("2b-f0nsf/{key}.wav.npy"), format!("3_feature768/{key}.npy")];
                    samples.push(serde_json::json!({"key":key,"files":&paths}));
                    products.extend(paths);
                    worker.update(|s| { s.completed=index+1; });
                }
                let sample_index = serde_json::json!({"version":1,"samples":samples});
                std::fs::write(staging.join("sample-index.json"), serde_json::to_vec_pretty(&sample_index).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("RVC_MOBILE_MANIFEST_FAILED: {e}"))?;
                products.push("sample-index.json".into());
                worker.update(|s| { s.stage="validating-dataset".into(); s.completed=0; s.total=products.len(); });
                let mut entries = Vec::with_capacity(products.len());
                for (index, rel) in products.iter().enumerate() {
                        if worker.checkpoint() { return Err("RVC_MOBILE_CANCELLED".into()); }
                        let path = staging.join(rel);
                        let metadata = std::fs::metadata(&path).map_err(|e| format!("RVC_MOBILE_HASH_STAT_FAILED: {e}"))?;
                        use sha2::Digest;
                        let mut file = std::fs::File::open(&path).map_err(|e| format!("RVC_MOBILE_HASH_OPEN_FAILED: {e}"))?;
                        let mut hasher = sha2::Sha256::new();
                        std::io::copy(&mut file, &mut hasher).map_err(|e| format!("RVC_MOBILE_HASH_READ_FAILED: {e}"))?;
                        let hash = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
                        entries.push(serde_json::json!({"file":rel,"bytes":metadata.len(),"sha256":hash}));
                        worker.update(|s| { s.completed=index+1; });
                }
                if worker.checkpoint_before(Some("validating-dataset")) { return Err("RVC_MOBILE_CANCELLED".into()); }
                let created_at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis()).unwrap_or_default();
                let manifest = serde_json::json!({"version":1,"profileId":"rvc-v2-40k-768","sampleRateHz":40000,"featureDim":768,"datasetId":id,"sourceCount":sources.len(),"createdAtMs":created_at_ms,"files":entries});
                let manifest_part = staging.join("dataset.json.part");
                std::fs::write(&manifest_part, serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("RVC_MOBILE_MANIFEST_FAILED: {e}"))?;
                std::fs::rename(&manifest_part, staging.join("dataset.json"))
                    .map_err(|e| format!("RVC_MOBILE_MANIFEST_PUBLISH_FAILED: {e}"))?;
                std::fs::rename(&staging, &dataset).map_err(|e| format!("RVC_MOBILE_PUBLISH_FAILED: {e}"))?;
                worker.update(|s| { s.state="ready".into(); s.stage="ready".into(); s.completed=s.total; s.dataset_id=Some(format!("dataset-{id}")); });
                Ok(())
            })();
            if let Err(error) = result {
                let _ = std::fs::remove_dir_all(&staging);
                if error == "RVC_MOBILE_CANCELLED" {
                    worker.update(|s| { s.state="cancelled".into(); s.stage="cancelled".into(); });
                } else {
                    let code = error.split(':').next().unwrap_or("RVC_MOBILE_PREPROCESS_FAILED").to_string();
                    tracing::error!("mobile RVC preprocessing job {} failed: {}", id, error);
                    worker.update(|s| { s.state="failed".into(); s.stage="failed".into(); s.error_code=Some(code); });
                }
            }
        }).map_err(|e| { *slot().lock()=None; format!("RVC_MOBILE_WORKER_START_FAILED: {e}") })?;
        let snapshot = job.snapshot.lock().clone();
        Ok(snapshot)
    }
}

#[tauri::command]
pub async fn get_rvc_mobile_job(job_id: Option<String>) -> Result<Option<MobileJobSnapshot>, String> {
    let global = slot().lock();
    let Some(job) = global.as_ref() else { return Ok(None) };
    let snapshot = job.snapshot.lock().clone();
    if job_id.as_deref().is_some_and(|id| id != snapshot.job_id) { return Ok(None); }
    Ok(Some(snapshot))
}

#[tauri::command]
pub async fn get_rvc_mobile_training_details(job_id: String) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let job = slot().lock().clone().ok_or("RVC_MOBILE_JOB_NOT_FOUND")?;
        let snapshot = job.snapshot.lock().clone();
        if snapshot.job_id != job_id || snapshot.kind != "training" {
            return Err("RVC_MOBILE_JOB_NOT_FOUND".into());
        }
        let history: Vec<_> = job.metrics.lock().iter().filter(|point| point.step <= snapshot.completed).cloned().collect();
        Ok(serde_json::json!({ "job": snapshot, "history": history, "performance": crate::inference::android_cpu::training_performance() }))
    }
    #[cfg(not(target_os = "android"))]
    { let _ = job_id; Err("ANDROID_ONLY".into()) }
}

#[tauri::command]
pub async fn list_rvc_mobile_datasets(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<MobileDatasetInfo>, String> {
    let data_root = state.models.models_dir().parent().map(Path::to_path_buf)
        .unwrap_or_else(|| state.app_dir.clone());
    let root = data_root.join("training").join("mobile-rvc");
    let mut datasets = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else { return Ok(datasets) };
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if !path.is_dir() || !entry.file_name().to_string_lossy().starts_with("dataset-") { continue; }
        let manifest_path = path.join("dataset.json");
        let Ok(bytes) = std::fs::read(&manifest_path) else { continue };
        let Ok(manifest) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
        if manifest["version"] != 1 || manifest["profileId"] != "rvc-v2-40k-768" { continue; }
        let files = manifest["files"].as_array().cloned().unwrap_or_default();
        if files.is_empty() { continue; }
        let mut total_bytes = 0u64;
        let mut ready = true;
        for file in &files {
            let Some(rel) = file["file"].as_str() else { ready=false; break };
            let candidate = path.join(rel);
            let Ok(canonical) = candidate.canonicalize() else { ready=false; break };
            if !canonical.starts_with(&path) { ready=false; break; }
            let Ok(meta) = std::fs::metadata(&canonical) else { ready=false; break };
            if !meta.is_file() || meta.len() != file["bytes"].as_u64().unwrap_or(u64::MAX) { ready=false; break; }
            total_bytes = total_bytes.saturating_add(meta.len());
        }
        if !ready { continue; }
        let dataset_id = entry.file_name().to_string_lossy().to_string();
        datasets.push(MobileDatasetInfo { dataset_id, profile_id:"rvc-v2-40k-768".into(), file_count:files.len(), total_bytes, created_at_ms:manifest["createdAtMs"].as_u64().unwrap_or(0) as u128, ready });
    }
    datasets.sort_by(|a,b| b.created_at_ms.cmp(&a.created_at_ms));
    Ok(datasets)
}

#[derive(Serialize, Deserialize)]
pub struct MobileDatasetFile {
    file: String,
    bytes: u64,
}

fn selected_mobile_dataset(state: &AppState, dataset_id: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    let name = Path::new(dataset_id);
    if !dataset_id.starts_with("dataset-") || dataset_id.contains('\\')
        || !matches!(name.components().next(), Some(Component::Normal(_))) || name.components().count() != 1 {
        return Err("RVC_MOBILE_DATASET_ID_INVALID".into());
    }
    let models = state.models.models_dir();
    let root = models.parent().unwrap_or(&state.app_dir).join("training/mobile-rvc")
        .canonicalize().map_err(|_| "RVC_MOBILE_DATASET_NOT_FOUND")?;
    let dataset = root.join(name);
    if std::fs::symlink_metadata(&dataset).map(|metadata| metadata.is_dir()).unwrap_or(false) {
        Ok(dataset)
    } else {
        Err("RVC_MOBILE_DATASET_NOT_FOUND".into())
    }
}

fn mobile_dataset_files(dataset: &Path) -> Result<Vec<MobileDatasetFile>, String> {
    let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(dataset.join("dataset.json"))
        .map_err(|e| format!("RVC_MOBILE_DATASET_MANIFEST_READ_FAILED: {e}"))?)
        .map_err(|e| format!("RVC_MOBILE_DATASET_MANIFEST_INVALID: {e}"))?;
    if manifest["version"] != 1 || manifest["profileId"] != "rvc-v2-40k-768" {
        return Err("RVC_MOBILE_DATASET_PROFILE_INVALID".into());
    }
    let files: Vec<MobileDatasetFile> = serde_json::from_value(manifest["files"].clone())
        .map_err(|e| format!("RVC_MOBILE_DATASET_MANIFEST_INVALID: {e}"))?;
    let mut seen = std::collections::BTreeSet::new();
    for entry in &files {
        let file = &entry.file;
        if file.contains('\\') || !Path::new(file).components().all(|c| matches!(c, std::path::Component::Normal(_)))
            || !(file == "sample-index.json" || file.split_once('/').is_some_and(|(dir, name)| {
                !name.is_empty() && !name.contains('/') && matches!(dir, "0_gt_wavs" | "1_16k_wavs" | "2a_f0" | "2b-f0nsf" | "3_feature768")
            })) || !seen.insert(file) {
            return Err("RVC_MOBILE_DATASET_PATH_INVALID".into());
        }
    }
    if files.is_empty() { return Err("RVC_MOBILE_DATASET_EMPTY".into()); }
    Ok(files)
}

#[tauri::command]
pub async fn list_rvc_mobile_dataset_files(state: State<'_, Arc<AppState>>, dataset_id: String) -> Result<Vec<MobileDatasetFile>, String> {
    let dataset = selected_mobile_dataset(&state, &dataset_id)?;
    let mut files = mobile_dataset_files(&dataset)?;
    files.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(files)
}

#[tauri::command]
pub async fn export_rvc_mobile_dataset(
    state: State<'_, Arc<AppState>>, app: tauri::AppHandle, dataset_id: String, dest: String,
) -> Result<u64, String> {
    let dataset = selected_mobile_dataset(&state, &dataset_id)?;
    let cache = state.cache_dir.clone();
    let task = state.begin_task("export");
    tauri::async_runtime::spawn_blocking(move || {
        let _task = task;
        let files = mobile_dataset_files(&dataset)?;
        verify_mobile_dataset(&dataset)?;
        let scratch = crate::commands::files::ExportScratch::new(&cache)?;
        let archive = scratch.0.join("dataset.zip");
        let export_error = |error: &dyn std::fmt::Display| format!("EXPORT_WRITE_FAIL: {error}");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).map_err(|e| export_error(&e))?);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(1)).large_file(true);
        for rel in std::iter::once("dataset.json").chain(files.iter().map(|file| file.file.as_str())) {
            let path = dataset.join(rel).canonicalize().map_err(|e| export_error(&e))?;
            if !path.starts_with(&dataset) { return Err("RVC_MOBILE_DATASET_PATH_INVALID".into()); }
            let mut input = std::fs::File::open(path).map_err(|e| export_error(&e))?;
            zip.start_file(rel, options).map_err(|e| export_error(&e))?;
            std::io::copy(&mut input, &mut zip).map_err(|e| export_error(&e))?;
        }
        zip.finish().map_err(|e| export_error(&e))?;
        crate::util::copy_file_to_dest(&app, &archive, &dest)
    }).await.map_err(|e| format!("EXPORT_WRITE_FAIL: {e}"))?
}

#[tauri::command]
pub async fn control_rvc_mobile_job(job_id: String, action: String) -> Result<MobileJobSnapshot, String> {
    let job = slot().lock().clone().ok_or("RVC_MOBILE_JOB_NOT_FOUND")?;
    let mut control = job.control.lock();
    let mut snapshot = job.snapshot.lock();
    if snapshot.job_id != job_id { return Err("RVC_MOBILE_JOB_NOT_FOUND".into()); }
    if terminal(&snapshot) || snapshot.state == "finishing" || control.cancelled {
        return Ok(snapshot.clone());
    }
    match action.as_str() {
        "pause" if !control.paused => {
            control.paused = true;
            snapshot.state = "pausing".into();
        }
        "resume" if control.paused => {
            control.paused = false;
            snapshot.state = "running".into();
            job.wake.notify_all();
        }
        "cancel" => {
            control.cancelled = true;
            control.paused = false;
            snapshot.state = "cancelling".into();
            job.wake.notify_all();
        }
        "pause" | "resume" => return Ok(snapshot.clone()),
        _ => return Err("RVC_MOBILE_ACTION_INVALID".into()),
    }
    snapshot.seq = snapshot.seq.saturating_add(1);
    Ok(snapshot.clone())
}

#[tauri::command]
pub async fn start_rvc_mobile_training(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    dataset_id: String,
    profile_id: String,
    model_name: String,
    epochs: u32,
    batch_size: u32,
    learning_rate: f32,
) -> Result<MobileJobSnapshot, String> {
    #[cfg(not(target_os = "android"))]
    { let _ = (state, app, dataset_id, profile_id, model_name, epochs, batch_size, learning_rate); return Err("ANDROID_ONLY".into()); }
    #[cfg(target_os = "android")]
    {
        if profile_id != "rvc-v2-40k-768" { return Err("RVC_MOBILE_PROFILE_UNSUPPORTED".into()); }
        if model_name.trim().is_empty() || model_name.len() > 80
            || model_name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
            return Err("RVC_MOBILE_MODEL_NAME_INVALID".into());
        }
        if epochs == 0 || epochs > 20_000 || batch_size != 1
            || !learning_rate.is_finite() || learning_rate <= 0.0 || learning_rate > 0.01 {
            return Err("RVC_MOBILE_TRAINING_OPTIONS_INVALID".into());
        }
        if !crate::commands::assets::verify_pack_sha256(&state.models.models_dir(), "rvc-mobile-training")? {
            return Err("RVC_MOBILE_TRAINING_ASSETS_NOT_READY".into());
        }
        if state.models.get_by_type(&model_name, &crate::models::ModelType::Rvc).is_some() {
            return Err("RVC_MOBILE_MODEL_NAME_EXISTS".into());
        }
        let data_root = state.models.models_dir().parent().map(Path::to_path_buf)
            .unwrap_or_else(|| state.app_dir.clone());
        let dataset_root = data_root.join("training").join("mobile-rvc").join(&dataset_id);
        if !dataset_id.starts_with("dataset-") || dataset_id.contains('/') || dataset_id.contains('\\') {
            return Err("RVC_MOBILE_DATASET_ID_INVALID".into());
        }
        let sample_count = verify_mobile_dataset(&dataset_root)?;
        let steps = (epochs as usize).checked_mul(sample_count).ok_or("RVC_MOBILE_STEP_COUNT_INVALID")?;
        if steps == 0 || steps > 100_000 { return Err("RVC_MOBILE_STEP_COUNT_INVALID".into()); }

        let runs_root = data_root.join("training").join("mobile-rvc").join("runs");
        let resume = find_resumable_mobile_run(&runs_root, &dataset_id, &model_name);

        let mut global = slot().lock();
        if let Some(existing) = global.as_ref() {
            let s = existing.snapshot.lock().clone();
            if !terminal(&s) { return Err("RVC_MOBILE_JOB_BUSY".into()); }
        }
        let run_id = resume.as_ref().map(|(id, _)| id.clone()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let resume_step = resume.map(|(_, step)| step).unwrap_or(0).min(steps);
        let job = Arc::new(MobileJob {
            snapshot: Mutex::new(MobileJobSnapshot {
                job_id:uuid::Uuid::new_v4().to_string(), seq:0, kind:"training".into(), state:"running".into(),
                stage:"loading-graphs".into(), completed:resume_step, total:steps, dataset_id:Some(dataset_id.clone()),
                run_id:Some(run_id.clone()), error_code:None,
                training_options:Some(serde_json::json!({"name":model_name,"epochs":epochs,"batch":batch_size,"learningRate":learning_rate})),
            }),
            metrics: Mutex::new(std::collections::VecDeque::new()),
            control: Mutex::new(JobControl { paused:false, cancelled:false }), wake:Condvar::new(),
        });
        *global = Some(job.clone());
        drop(global);

        let app_state = Arc::clone(&state);
        let worker = job.clone();
        let app_handle = app.clone();
        let task_guard = state.begin_task("training");
        std::thread::Builder::new().name("utai-rvc-mobile-train".into()).spawn(move || {
            let _task_guard = task_guard;
            let root = data_root.join("training").join("mobile-rvc");
            let run_dir = root.join("runs").join(&run_id);
            let checkpoint_dir = run_dir.join("checkpoints");
            let batch_path = run_dir.join("batch.rvct");
            let models_dir = app_state.models.models_dir().to_path_buf();
            let g_dir = models_dir.join("training/mobile-rvc-v2/generator");
            let d_dir = models_dir.join("training/mobile-rvc-v2/discriminator");
            let mut training_closed = false;
            let result = (|| -> Result<(), String> {
                std::fs::create_dir_all(&checkpoint_dir).map_err(|e| format!("RVC_MOBILE_RUN_DIR_FAILED: {e}"))?;
                write_mobile_run_manifest(&run_dir, &serde_json::json!({
                    "version":1,"runId":run_id,"datasetId":dataset_id,"modelName":model_name,
                    "profileId":"rvc-v2-40k-768","melTargetRevision":MEL_TARGET_REVISION,"targetSteps":steps,"state":"running",
                }))?;
                 let loading_started = std::time::Instant::now();
                 let opened: serde_json::Value = tauri::async_runtime::block_on(crate::android_training::call_with_timeout(
                    &app_handle, "openRvcTraining", serde_json::json!({
                        "gArtifactDir":g_dir, "dArtifactDir":d_dir,
                        "checkpointDirectory":checkpoint_dir,
                        "learningRateG":learning_rate, "learningRateD":learning_rate,
                    }), std::time::Duration::from_secs(120),
                ))?;
                 let committed = opened["step"].as_u64().ok_or("RVC_MOBILE_CHECKPOINT_STEP_MISSING")? as usize;
                 if committed > steps { return Err("RVC_MOBILE_CHECKPOINT_STEP_INVALID".into()); }
                  tracing::info!(run = %run_id, committed, steps, mel_target_revision = MEL_TARGET_REVISION,
                      elapsed_ms = loading_started.elapsed().as_millis() as u64, "mobile RVC training graphs loaded");
                worker.update(|s| { s.completed=committed; });
                for step in committed..steps {
                    if worker.checkpoint() { return Err("RVC_MOBILE_CANCELLED".into()); }
                    worker.update(|s| { s.stage="building-batch".into(); s.completed=step; });
                    let batch_started = std::time::Instant::now();
                    let _ = std::fs::remove_file(&batch_path);
                    crate::training::mobile_batch::build_batch(&dataset_root, 0, &batch_path)?;
                    let batch_ms = batch_started.elapsed().as_secs_f64() * 1000.0;
                    if worker.checkpoint() { return Err("RVC_MOBILE_CANCELLED".into()); }
                    worker.update(|s| { s.stage="training-step".into(); });
                    let update_started = std::time::Instant::now();
                    let result: serde_json::Value = tauri::async_runtime::block_on(crate::android_training::call_with_timeout(
                        &app_handle, "trainRvcStep", serde_json::json!({"batchPath":batch_path}),
                        std::time::Duration::from_secs(300),
                    ))?;
                    let generator_loss = result["generatorLoss"].as_f64().filter(|loss| loss.is_finite()).ok_or("RVC_MOBILE_NONFINITE_LOSS")?;
                    let discriminator_loss = result["discriminatorLoss"].as_f64().filter(|loss| loss.is_finite()).ok_or("RVC_MOBILE_NONFINITE_LOSS")?;
                    let update_ms = update_started.elapsed().as_secs_f64() * 1000.0;
                    {
                        let mut history = worker.metrics.lock();
                        if history.len() >= 240 { history.pop_front(); }
                        history.push_back(MobileTrainingStep { step:step + 1, generator_loss, discriminator_loss, batch_ms, update_ms });
                    }
                    if step < committed + 3 || (step + 1) % 10 == 0 {
                        tracing::info!(run = %run_id, step = step + 1, steps, generator_loss, discriminator_loss, batch_ms, update_ms, "mobile RVC G/D step completed");
                    }
                    worker.update(|s| { s.completed=step+1; s.stage="training-step".into(); });
                }
                if worker.checkpoint_before(Some("exporting-model")) { return Err("RVC_MOBILE_CANCELLED".into()); }
                let export_dir = run_dir.join("export");
                std::fs::create_dir_all(&export_dir).map_err(|e| format!("RVC_MOBILE_EXPORT_DIR_FAILED: {e}"))?;
                let output = export_dir.join("model.onnx");
                let mut sidecar = serde_json::json!({
                    "name":model_name, "type":"rvc", "version":"v2", "sample_rate":40000,
                    "features_dim":768, "n_speakers":1, "speakers":{"default":0},
                    "hop_size":400, "hop_ms":10, "noise":{"rnd_input":[1,192,"T"],"default_scale":0.66666},
                    "inputs":["phone","phone_lengths","pitch","pitchf","sid","rnd"], "min_frames":12,
                });
                let _: serde_json::Value = tauri::async_runtime::block_on(crate::android_training::call_with_timeout(
                    &app_handle, "exportRvcGenerator", serde_json::json!({"outputPath":output,"sidecarJson":sidecar.to_string()}),
                    std::time::Duration::from_secs(300),
                ))?;
                // Export already flushed the paired checkpoint. Free G/D and optimizer
                // memory before the registry opens its inference preflight session.
                let _: serde_json::Value = tauri::async_runtime::block_on(crate::android_training::call_with_timeout(
                    &app_handle, "closeRvcTraining", serde_json::json!({"saveCheckpoint":false}),
                    std::time::Duration::from_secs(30),
                ))?;
                training_closed = true;
                sidecar["rvc_training_origin"] = crate::models::rvc_roundtrip::training_origin(&output)
                    .map_err(|e| format!("RVC_MOBILE_EXPORT_METADATA_FAILED: {e}"))?;
                std::fs::write(output.with_extension("json"), sidecar.to_string())
                    .map_err(|e| format!("RVC_MOBILE_EXPORT_METADATA_FAILED: {e}"))?;
                app_state.models.import_file(&model_name, &output, crate::models::ModelType::Rvc,
                    &app_state.app_dir, None, None, None, None, None)
                    .map_err(|e| format!("RVC_MOBILE_MODEL_IMPORT_FAILED: {e}"))?;
                write_mobile_run_manifest(&run_dir, &serde_json::json!({"version":1,"runId":run_id,
                    "datasetId":dataset_id,"modelName":model_name,"steps":steps,
                    "targetSteps":steps,"profileId":"rvc-v2-40k-768","melTargetRevision":MEL_TARGET_REVISION,"state":"ready"}))?;
                Ok(())
            })();
            let cancelled = result.as_ref().err().is_some_and(|error| error == "RVC_MOBILE_CANCELLED");
            let closed = if training_closed { Ok(serde_json::Value::Null) } else { tauri::async_runtime::block_on(crate::android_training::call_with_timeout::<serde_json::Value>(
                &app_handle, "closeRvcTraining", serde_json::json!({"saveCheckpoint":cancelled}),
                std::time::Duration::from_secs(if cancelled { 120 } else { 30 }),
            )) };
            let result = if cancelled { closed.and(result) } else { result };
            let _ = std::fs::remove_file(&batch_path);
            match result {
                Ok(()) => worker.update(|s| { s.state="ready".into(); s.stage="ready".into(); s.completed=s.total; }),
                Err(error) if error == "RVC_MOBILE_CANCELLED" => {
                    let _ = write_mobile_run_manifest(&run_dir, &serde_json::json!({"version":1,"runId":run_id,
                        "datasetId":dataset_id,"modelName":model_name,"targetSteps":steps,
                        "profileId":"rvc-v2-40k-768","melTargetRevision":MEL_TARGET_REVISION,"state":"paused"}));
                    worker.update(|s| { s.state="cancelled".into(); s.stage="cancelled".into(); });
                }
                Err(error) => {
                    let code = error.split(':').next().unwrap_or("RVC_MOBILE_TRAINING_FAILED").to_string();
                    tracing::error!("mobile RVC training job {} failed: {}", run_id, error);
                    let _ = write_mobile_run_manifest(&run_dir, &serde_json::json!({"version":1,"runId":run_id,
                        "datasetId":dataset_id,"modelName":model_name,"targetSteps":steps,
                        "profileId":"rvc-v2-40k-768","melTargetRevision":MEL_TARGET_REVISION,"state":"failed","errorCode":code}));
                    worker.update(|s| { s.state="failed".into(); s.stage="failed".into(); s.error_code=Some(code); });
                }
            }
        }).map_err(|e| { *slot().lock()=None; format!("RVC_MOBILE_WORKER_START_FAILED: {e}") })?;
        let snapshot = job.snapshot.lock().clone();
        Ok(snapshot)
    }
}

fn write_mobile_run_manifest(run_dir: &Path, manifest: &serde_json::Value) -> Result<(), String> {
    let temporary = run_dir.join("run.json.part");
    std::fs::write(&temporary, serde_json::to_vec_pretty(manifest).map_err(|e| e.to_string())?)
        .map_err(|e| format!("RVC_MOBILE_RUN_MANIFEST_FAILED: {e}"))?;
    std::fs::rename(&temporary, run_dir.join("run.json"))
        .map_err(|e| format!("RVC_MOBILE_RUN_MANIFEST_PUBLISH_FAILED: {e}"))
}

fn find_resumable_mobile_run(runs_root: &Path, dataset_id: &str, model_name: &str) -> Option<(String, usize)> {
    let entries = std::fs::read_dir(runs_root).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().ok()?.is_dir() { continue; }
        let run_id = entry.file_name().to_string_lossy().to_string();
        if run_id.contains('/') || run_id.contains('\\') { continue; }
        let Some(manifest) = std::fs::read(path.join("run.json")).ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok()) else { continue };
        // Keep old checkpoints on disk, but don't reuse weights or optimizer state
        // trained against a different target (including unversioned legacy runs).
        if manifest["version"] != 1 || manifest["datasetId"] != dataset_id
            || manifest["modelName"] != model_name || manifest["state"] == "ready"
            || manifest["melTargetRevision"] != MEL_TARGET_REVISION { continue; }
        let checkpoint_manifest = path.join("checkpoints/latest.properties");
        let Ok(text) = std::fs::read_to_string(&checkpoint_manifest) else { continue };
        let mut step = None;
        let mut has_g = false;
        let mut has_d = false;
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("step=") { step = value.parse::<usize>().ok(); }
            if let Some(value) = line.strip_prefix("G=") {
                let name = Path::new(value);
                has_g = name.components().count() == 1 && name.file_name().is_some()
                    && path.join("checkpoints").join(name).is_file();
            }
            if let Some(value) = line.strip_prefix("D=") {
                let name = Path::new(value);
                has_d = name.components().count() == 1 && name.file_name().is_some()
                    && path.join("checkpoints").join(name).is_file();
            }
        }
        if let Some(step) = step.filter(|_| has_g && has_d) {
            let modified = entry.metadata().and_then(|m| m.modified()).ok();
            candidates.push((modified, run_id, step));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, run_id, step)| (run_id, step))
}

fn verify_mobile_dataset(dataset: &Path) -> Result<usize, String> {
    let canonical_root = dataset.canonicalize().map_err(|_| "RVC_MOBILE_DATASET_NOT_FOUND")?;
    if !canonical_root.is_dir() { return Err("RVC_MOBILE_DATASET_NOT_DIRECTORY".into()); }
    let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(canonical_root.join("dataset.json"))
        .map_err(|e| format!("RVC_MOBILE_DATASET_MANIFEST_READ_FAILED: {e}"))?)
        .map_err(|e| format!("RVC_MOBILE_DATASET_MANIFEST_INVALID: {e}"))?;
    if manifest["version"] != 1 || manifest["profileId"] != "rvc-v2-40k-768" {
        return Err("RVC_MOBILE_DATASET_PROFILE_INVALID".into());
    }
    let files = manifest["files"].as_array().ok_or("RVC_MOBILE_DATASET_MANIFEST_INVALID")?;
    if files.is_empty() { return Err("RVC_MOBILE_DATASET_EMPTY".into()); }
    use sha2::Digest;
    for entry in files {
        let rel = entry["file"].as_str().ok_or("RVC_MOBILE_DATASET_PATH_INVALID")?;
        let rel_path = Path::new(rel);
        if rel_path.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err("RVC_MOBILE_DATASET_PATH_INVALID".into());
        }
        let path = canonical_root.join(rel_path).canonicalize()
            .map_err(|_| "RVC_MOBILE_DATASET_FILE_MISSING")?;
        if !path.starts_with(&canonical_root) { return Err("RVC_MOBILE_DATASET_PATH_INVALID".into()); }
        let meta = std::fs::metadata(&path).map_err(|e| format!("RVC_MOBILE_DATASET_STAT_FAILED: {e}"))?;
        if !meta.is_file() || meta.len() != entry["bytes"].as_u64().unwrap_or(u64::MAX) {
            return Err("RVC_MOBILE_DATASET_SIZE_MISMATCH".into());
        }
        let mut file = std::fs::File::open(path).map_err(|e| format!("RVC_MOBILE_DATASET_OPEN_FAILED: {e}"))?;
        let mut hasher = sha2::Sha256::new();
        std::io::copy(&mut file, &mut hasher).map_err(|e| format!("RVC_MOBILE_DATASET_HASH_FAILED: {e}"))?;
        let hash = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
        if entry["sha256"].as_str() != Some(hash.as_str()) { return Err("RVC_MOBILE_DATASET_HASH_MISMATCH".into()); }
    }
    validate_preprocessed_product_sets(&canonical_root)
}

#[cfg(test)]
mod checkpoint_tests {
    use super::{find_resumable_mobile_run, MEL_TARGET_REVISION};

    #[test]
    fn ignores_legacy_checkpoints_without_erasing_them() {
        let root = std::env::temp_dir().join(format!("utai-mel-resume-{}", uuid::Uuid::new_v4()));
        let write_run = |id: &str, revision: Option<&str>| {
            let dir = root.join(id);
            let checkpoints = dir.join("checkpoints");
            std::fs::create_dir_all(&checkpoints).unwrap();
            let mut run = serde_json::json!({"version":1,"datasetId":"dataset-1","modelName":"voice","state":"paused"});
            if let Some(revision) = revision { run["melTargetRevision"] = revision.into(); }
            std::fs::write(dir.join("run.json"), serde_json::to_vec(&run).unwrap()).unwrap();
            std::fs::write(checkpoints.join("latest.properties"), "step=8\nG=G.ckpt\nD=D.ckpt\n").unwrap();
            std::fs::write(checkpoints.join("G.ckpt"), b"G").unwrap();
            std::fs::write(checkpoints.join("D.ckpt"), b"D").unwrap();
        };
        write_run("legacy", None);
        write_run("other", Some("another-objective"));
        assert_eq!(find_resumable_mobile_run(&root, "dataset-1", "voice"), None);
        write_run("fixed", Some(MEL_TARGET_REVISION));
        assert_eq!(find_resumable_mobile_run(&root, "dataset-1", "voice"), Some(("fixed".into(), 8)));
        assert_eq!(std::fs::read(root.join("legacy/checkpoints/G.ckpt")).unwrap(), b"G");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
