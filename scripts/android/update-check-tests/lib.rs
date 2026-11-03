// Test the production network/selection module without linking the entire DAW.
#[path = "../../../src-tauri/src/version_format.rs"]
mod version_format;
#[path = "../../../src-tauri/src/app_update.rs"]
mod app_update;
#[path = "../../../src-tauri/src/asset_file_state.rs"]
mod asset_file_state;
#[path = "../../../src-tauri/src/inference/android_cpu.rs"]
mod android_cpu;
#[path = "../../../src-tauri/src/inference/android_policy.rs"]
mod android_policy;
#[path = "../../../src-tauri/src/inference/render_progress.rs"]
mod render_progress;

#[cfg(test)]
mod tests {
    use super::app_update;
    use std::io::{Read, Write};

    fn server(body: &str, status: &str) -> reqwest::Url {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/releases", listener.local_addr().unwrap());
        let response = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            stream.write_all(response.as_bytes()).unwrap();
        });
        reqwest::Url::parse(&url).unwrap()
    }

    fn releases() -> String {
        serde_json::json!([{
            "tag_name":"android-v0.12.4.2", "draft":false, "prerelease":false,
            "assets":[{"name":"UtaiSynthesizer-0.12.4.2-arm64-v8a-release.apk",
              "browser_download_url":"https://github.com/Leskior/UtaiSynthesizerMobile/releases/download/android-v0.12.4.2/UtaiSynthesizer-0.12.4.2-arm64-v8a-release.apk"}]
        }]).to_string()
    }

    #[tokio::test]
    async fn proxy_html_or_error_falls_back_to_direct_json() {
        for status in ["200 OK", "403 Forbidden"] {
            let urls = vec![server("<html>mirror unsupported</html>", status), server(&releases(), "200 OK")];
            let info = app_update::check("0.12.4.1", "UtaiUpdateTest", urls).await.unwrap().unwrap();
            assert_eq!(serde_json::to_value(info).unwrap()["version"], "0.12.4.2");
        }
    }

    #[tokio::test]
    async fn equal_and_older_releases_are_not_updates() {
        for installed in ["0.12.4.2", "0.12.5.0"] {
            assert!(app_update::check(installed, "UtaiUpdateTest", vec![server(&releases(), "200 OK")]).await.unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn rate_limit_and_invalid_json_are_errors_not_up_to_date() {
        let urls = vec![server("{}", "429 Too Many Requests"), server("<html>proxy error</html>", "200 OK")];
        assert!(app_update::check("0.12.4.1", "UtaiUpdateTest", urls).await.unwrap_err().starts_with("UPDATE_CHECK_FAILED:"));
    }
}
