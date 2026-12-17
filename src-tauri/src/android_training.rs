//! Thin bridge to the Android ORT Training Java API.
//!
//! Do not probe during application setup: creating the Java ORT environment can block on
//! some Android runtimes. Callers must invoke this lazily and from a worker thread.
use serde::{de::DeserializeOwned, Serialize};
use tauri::{plugin::TauriPlugin, Manager, Runtime};

#[cfg(target_os = "android")]
struct AndroidTraining<R: Runtime>(tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("utai-training")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            app.manage(AndroidTraining(api.register_android_plugin(
                "com.utaisynthesizer.app",
                "TrainingPlugin",
            )?));
            #[cfg(not(target_os = "android"))]
            let _ = (app, api);
            Ok(())
        })
        .build()
}

pub async fn call<T: DeserializeOwned>(
    app: &tauri::AppHandle,
    command: &str,
    args: impl Serialize,
) -> Result<T, String> {
    call_with_timeout(app, command, args, std::time::Duration::from_secs(15)).await
}

pub async fn call_with_timeout<T: DeserializeOwned>(
    app: &tauri::AppHandle,
    command: &str,
    args: impl Serialize,
    timeout: std::time::Duration,
) -> Result<T, String> {
    #[cfg(target_os = "android")]
    {
        let plugin = app.state::<AndroidTraining<tauri::Wry>>();
        return tokio::time::timeout(
            timeout,
            plugin.0.run_mobile_plugin_async(command, args),
        )
        .await
        .map_err(|_| "ANDROID_TRAINING_TIMEOUT".to_string())?
        .map_err(|e| format!("ANDROID_TRAINING_ERROR: {e}"));
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, command, args, timeout);
        Err("ANDROID_ONLY".into())
    }
}
