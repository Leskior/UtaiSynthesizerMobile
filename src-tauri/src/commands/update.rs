#[tauri::command]
pub async fn check_android_update(gh_routes: Option<Vec<String>>) -> Result<Option<crate::app_update::UpdateInfo>, String> {
    crate::app_update::check(
        crate::APP_VERSION,
        crate::download::APP_USER_AGENT,
        crate::download::expand_routes(&gh_routes, crate::app_update::ENDPOINT),
    ).await
}
