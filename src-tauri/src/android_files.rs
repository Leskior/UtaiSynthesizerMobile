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
