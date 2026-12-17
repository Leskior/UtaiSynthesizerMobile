//! Android document access. The Kotlin implementation is included by the Android build script.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tauri::{plugin::TauriPlugin, Manager, Runtime};

#[cfg(target_os = "android")]
struct AndroidFiles<R: Runtime>(tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("utai-files")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            _app.manage(AndroidFiles(_api.register_android_plugin(
                "com.utaisynthesizer.app", "FilesPlugin",
            )?));
            Ok(())
        })
        .build()
}

pub async fn call<T: DeserializeOwned>(
    app: &tauri::AppHandle,
    command: &str,
    args: impl Serialize,
) -> Result<T, String> {
    #[cfg(target_os = "android")]
    return app.state::<AndroidFiles<tauri::Wry>>().0
        .run_mobile_plugin_async(command, args).await
        .map_err(|e| format!("ANDROID_DOCUMENT_ERROR: {e}"));
    #[cfg(not(target_os = "android"))]
    { let _ = (app, command, args); Err("ANDROID_ONLY".into()) }
}

/// The blocking render task owns this lease until it has handed off its result.
#[cfg(target_os = "android")]
pub(crate) struct VocalRenderService {
    app: tauri::AppHandle,
    token: String,
}

#[cfg(target_os = "android")]
impl VocalRenderService {
    pub(crate) async fn begin(app: &tauri::AppHandle) -> Option<Self> {
        let lease = Self { app: app.clone(), token: uuid::Uuid::new_v4().to_string() };
        let started = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            call::<serde_json::Value>(app, "beginVocalRender", serde_json::json!({ "token": &lease.token })),
        ).await;
        match started {
            Ok(Ok(_)) => {
                tracing::info!("Vocal render foreground service active");
                Some(lease)
            }
            Ok(Err(error)) => {
                tracing::warn!("Vocal render foreground service unavailable: {error}");
                None
            }
            Err(_) => {
                tracing::warn!("Vocal render foreground service did not start in time");
                None
            }
        }
    }
}

#[cfg(target_os = "android")]
impl Drop for VocalRenderService {
    fn drop(&mut self) {
        let app = self.app.clone();
        let token = self.token.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = call::<serde_json::Value>(
                &app, "endVocalRender", serde_json::json!({ "token": token }),
            ).await {
                tracing::warn!("Could not stop vocal render foreground service: {error}");
            } else {
                tracing::info!("Vocal render foreground service released");
            }
        });
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentInfo {
    pub exists: bool,
    pub name: String,
    pub writable: bool,
}

#[tauri::command]
pub async fn android_document_picker(
    app: tauri::AppHandle,
    mode: String,
    multiple: Option<bool>,
    name: Option<String>,
    extensions: Option<Vec<String>>,
) -> Result<serde_json::Value, String> {
    call(&app, "pick", serde_json::json!({
        "mode": mode, "multiple": multiple.unwrap_or(false),
        "name": name.unwrap_or_default(), "extensions": extensions.unwrap_or_default(),
    })).await
}

#[tauri::command]
pub async fn android_document_info(app: tauri::AppHandle, uri: String) -> Result<DocumentInfo, String> {
    call(&app, "info", serde_json::json!({ "uri": uri })).await
}

#[tauri::command]
pub async fn android_open_external_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let _: serde_json::Value = call(&app, "openExternalUrl", serde_json::json!({ "url": url })).await?;
    Ok(())
}

/// Publish a staged file set into a user-selected document tree, then remove owned staging.
pub async fn publish_tree(
    app: &tauri::AppHandle,
    tree: &str,
    files: Vec<String>,
) -> Result<Vec<String>, String> {
    let result: serde_json::Value = call(app, "writeFiles", serde_json::json!({
        "uri": tree, "files": files,
    })).await?;
    serde_json::from_value(result["files"].clone()).map_err(|e| e.to_string())
}
