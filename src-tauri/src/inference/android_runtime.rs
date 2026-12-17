use parking_lot::RwLock;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScoreShape {
    #[default]
    Dynamic,
    FixedMiddle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScoreOptions {
    pub shape: ScoreShape,
    pub hot_int8: bool,
    pub extra_int8: bool,
    pub channels_last: bool,
    pub reuse_sessions: bool,
    pub trim_silence: bool,
    pub tile_tail: bool,
}

impl ScoreOptions {
    pub(crate) fn fast() -> Self {
        Self {
            shape: ScoreShape::Dynamic,
            hot_int8: true,
            extra_int8: true,
            channels_last: true,
            reuse_sessions: true,
            trim_silence: true,
            tile_tail: true,
        }
    }

    pub(crate) fn enabled(self) -> bool {
        self.shape == ScoreShape::FixedMiddle || self.hot_int8 || self.extra_int8
            || self.reuse_sessions || self.trim_silence || self.tile_tail
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AndroidInferenceConfig {
    pub mode: String,
    /// Zero picks up to four allowed CPUs. Explicit counts are useful for phone A/B tests.
    pub threads: usize,
    // The original controls apply to conversion of existing audio.
    pub rvc_local_static: bool,
    pub rvc_hot_int8: bool,
    pub rvc_score: ScoreOptions,
}

impl Default for AndroidInferenceConfig {
    fn default() -> Self {
        Self {
            mode: "auto".into(), threads: 0, rvc_local_static: true,
            rvc_hot_int8: true, rvc_score: ScoreOptions::fast(),
        }
    }
}

fn from_saved(bytes: &[u8]) -> Result<AndroidInferenceConfig, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    let migrate = value.get("rvcScore").is_none();
    let mut config: AndroidInferenceConfig = serde_json::from_value(value)?;
    if migrate {
        config.rvc_score = match (config.rvc_local_static, config.rvc_hot_int8) {
            (true, true) => ScoreOptions::fast(),
            (local, hot) => ScoreOptions {
                shape: if local { ScoreShape::FixedMiddle } else { ScoreShape::Dynamic },
                hot_int8: hot,
                reuse_sessions: local || hot,
                ..ScoreOptions::default()
            },
        };
    }
    Ok(config)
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
        Ok(bytes) => match from_saved(&bytes) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_old_settings_and_respects_explicit_off() {
        for local in [false, true] {
            for hot in [false, true] {
                let json = format!(r#"{{"rvcLocalStatic":{local},"rvcHotInt8":{hot}}}"#);
                let config = from_saved(json.as_bytes()).unwrap();
                assert_eq!(config.rvc_local_static, local);
                assert_eq!(config.rvc_hot_int8, hot);
                assert_eq!(config.rvc_score.enabled(), local || hot);
                if local && hot {
                    assert_eq!(config.rvc_score, ScoreOptions::fast());
                } else {
                    assert_eq!(config.rvc_score.hot_int8, hot);
                    assert!(!config.rvc_score.extra_int8);
                }
                let written = serde_json::to_vec(&config).unwrap();
                assert_eq!(from_saved(&written).unwrap().rvc_score, config.rvc_score);
            }
        }
        assert!(!from_saved(br#"{"rvcScore":{}}"#).unwrap().rvc_score.enabled());
    }
}
