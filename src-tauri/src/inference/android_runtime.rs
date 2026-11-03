use std::sync::OnceLock;
use parking_lot::RwLock;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AndroidInferenceConfig {
    pub mode: String,
    /// Zero picks up to four allowed CPUs. Explicit counts are useful for phone A/B tests.
    pub threads: usize,
}
impl Default for AndroidInferenceConfig {
    fn default() -> Self { Self { mode: "auto".into(), threads: 0 } }
}
fn config() -> &'static RwLock<AndroidInferenceConfig> {
    static CONFIG: OnceLock<RwLock<AndroidInferenceConfig>> = OnceLock::new();
    CONFIG.get_or_init(|| RwLock::new(AndroidInferenceConfig::default()))
}
pub fn validate(value: &AndroidInferenceConfig) -> Result<(), String> {
    if !["auto", "xnnpack", "cpu", "legacy"].contains(&value.mode.as_str()) || value.threads > 16 {
        return Err("Invalid Android inference settings".into());
    }
    Ok(())
}
pub fn snapshot() -> AndroidInferenceConfig { config().read().clone() }
pub fn apply(value: AndroidInferenceConfig) { *config().write() = value; }
pub fn initialize(app_dir: &std::path::Path) {
    match std::fs::read(app_dir.join("android-inference.json")) {
        Ok(bytes) => match serde_json::from_slice::<AndroidInferenceConfig>(&bytes) {
            Ok(value) if validate(&value).is_ok() => apply(value),
            _ => tracing::warn!("Invalid android-inference.json; using automatic settings"),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
        Err(e) => tracing::warn!("Cannot read Android inference settings: {e}"),
    }
}
pub fn thread_count() -> Option<usize> {
    let value = snapshot();
    if value.mode == "legacy" { return None; }
    let override_threads = std::env::var("UTAI_ORT_INTRA_THREADS").ok().and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0);
    Some(override_threads.unwrap_or_else(|| if value.threads == 0 {
        std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(4)
    } else { value.threads }))
}
