//! Android releases only; checking never downloads or installs an APK.
use serde::{Deserialize, Serialize};
use std::time::Duration;
use crate::version_format::version_number;

const REPO: &str = "https://github.com/Leskior/UtaiSynthesizerMobile";
pub const ENDPOINT: &str = "https://api.github.com/repos/Leskior/UtaiSynthesizerMobile/releases?per_page=30";
const MAX_RESPONSE: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    release_url: String,
    download_url: String,
}

fn select_update(releases: &[Release], current: &str) -> Result<Option<UpdateInfo>, String> {
    let current = version_number(current).ok_or("invalid installed version")?;
    let mut best = current;
    let mut result = None;
    for release in releases {
        if release.draft || release.prerelease { continue; }
        let Some(version) = release.tag_name.strip_prefix("android-v") else { continue; };
        let Some(number) = version_number(version) else { continue; };
        if number <= best { continue; }
        let name = format!("UtaiSynthesizer-{version}-arm64-v8a-release.apk");
        let download_url = format!("{REPO}/releases/download/{}/{name}", release.tag_name);
        // Ignore releases whose ARM64 APK hasn't finished uploading, and unexpected links.
        if !release.assets.iter().any(|a| a.name == name && a.browser_download_url == download_url) {
            continue;
        }
        best = number;
        result = Some(UpdateInfo {
            version: version.into(),
            release_url: format!("{REPO}/releases/tag/{}", release.tag_name),
            download_url,
        });
    }
    Ok(result)
}

pub async fn check(current: &str, user_agent: &str, urls: Vec<reqwest::Url>) -> Result<Option<UpdateInfo>, String> {
    let client = reqwest::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .build().map_err(|e| format!("UPDATE_CHECK_FAILED: {e}"))?;
    let mut last_error = String::from("no update source");
    // Frontend supplies the selected proxy + direct, never unrelated public mirrors.
    for url in urls {
        tracing::info!("update check: requesting {url}");
        let attempt = async {
            let mut response = client.get(url.clone())
                .header("Accept", "application/vnd.github+json")
                .send().await.map_err(|e| e.to_string())?
                .error_for_status().map_err(|e| e.to_string())?;
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
                if body.len() + chunk.len() > MAX_RESPONSE { return Err("response too large".into()); }
                body.extend_from_slice(&chunk);
            }
            let releases: Vec<Release> = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
            select_update(&releases, current)
        }.await;
        match attempt {
            Ok(update) => {
                tracing::info!("update check complete: installed={}, available={:?}", current, update.as_ref().map(|u| &u.version));
                return Ok(update);
            }
            Err(e) => { tracing::warn!("update check failed ({url}): {e}"); last_error = e; }
        }
    }
    Err(format!("UPDATE_CHECK_FAILED: {last_error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn release(version: &str) -> Release {
        let tag = format!("android-v{version}");
        let name = format!("UtaiSynthesizer-{version}-arm64-v8a-release.apk");
        Release { tag_name: tag.clone(), draft: false, prerelease: false,
            assets: vec![Asset { browser_download_url: format!("{REPO}/releases/download/{tag}/{name}"), name }] }
    }
    #[test]
    fn numeric_versions_and_newest_eligible_apk() {
        let releases = vec![release("0.12.9"), release("0.12.10"), release("0.11.99")];
        assert_eq!(select_update(&releases, "0.12.8").unwrap().unwrap().version, "0.12.10");
        assert!(select_update(&releases, "0.12.10").unwrap().is_none());
        assert!(select_update(&releases, "0.13.0").unwrap().is_none());
    }
    #[test]
    fn fourth_component_updates_legacy_android_and_orders_revisions_numerically() {
        let releases = vec![release("0.12.4"), release("0.12.4.1"), release("0.12.4.9"), release("0.12.4.10")];
        assert_eq!(select_update(&releases, "0.12.4").unwrap().unwrap().version, "0.12.4.10");
        assert_eq!(select_update(&releases, "0.12.4.9").unwrap().unwrap().version, "0.12.4.10");
        assert!(select_update(&releases, "0.12.4.10").unwrap().is_none());
        assert!(select_update(&releases, "0.12.5.0").unwrap().is_none());
    }
    #[test]
    fn excludes_desktop_packs_prereleases_drafts_and_missing_or_foreign_apks() {
        let mut releases = vec![release("0.12.6"), release("0.12.7"), release("0.12.8"), release("0.12.9"), release("0.12.10"), release("0.12.11"), release("0.12.12-beta.1")];
        releases[0].tag_name = "v0.12.6".into();
        releases[1].tag_name = "packs-v1".into();
        releases[2].prerelease = true;
        releases[3].draft = true;
        releases[4].assets.clear();
        releases[5].assets[0].browser_download_url = "https://example.com/other.apk".into();
        assert!(select_update(&releases, "0.12.5").unwrap().is_none());
        assert!(version_number("0.12").is_none());
        assert!(version_number("0.12.6/../../bad").is_none());
    }
}
