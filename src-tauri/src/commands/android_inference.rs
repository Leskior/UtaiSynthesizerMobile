use std::sync::Arc;
use tauri::State;
use crate::AppState;
use crate::inference::android_runtime::{self, AndroidInferenceConfig};

#[tauri::command]
pub fn get_android_inference_config() -> AndroidInferenceConfig { android_runtime::snapshot() }

#[tauri::command]
pub fn set_android_inference_config(state: State<'_, Arc<AppState>>, config: AndroidInferenceConfig) -> Result<(), String> {
    super::window::ensure_idle_for_package_delete(&state)?;
    android_runtime::validate(&config)?;
    let path = state.app_dir.join("android-inference.json");
    let tmp = state.app_dir.join("android-inference.json.tmp");
    let bytes = serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| format!("Save inference settings: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("Save inference settings: {e}"))?;
    tracing::info!("Android inference settings: mode={} threads={} local_static={} hot_int8={} score={:?} (0=automatic); sessions reset", config.mode, config.threads, config.rvc_local_static, config.rvc_hot_int8, config.rvc_score);
    android_runtime::apply(config);
    state.inference.engine.clear_sessions();
    Ok(())
}
