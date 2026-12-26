//! Optional, read-only directory sync. The webview cannot select the server.
use std::time::Duration;
use tauri::Manager;

fn endpoint(origin: &str) -> Option<url::Url> {
    let url = url::Url::parse(origin.trim()).ok()?;
    if url.scheme() != "https"
        || !url.host_str()?.ends_with(".ts.net")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    url.join("/api/cache/communities").ok()
}

#[derive(serde::Deserialize)]
struct Directory {
    names: Vec<String>,
}

#[tauri::command]
pub async fn community_directory(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let config = app.path().app_data_dir().map_err(|e| e.to_string())?.join("community-origin.txt");
    let origin = match std::fs::read_to_string(config) {
        Ok(value) => value,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("Cannot read directory settings.".into()),
    };
    let url = endpoint(&origin).ok_or("Invalid directory origin.")?;
    const FAILED: &str = "Community directory unavailable.";
    let mut response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build().map_err(|_| FAILED)?
        .get(url).send().await.map_err(|_| FAILED)?
        .error_for_status().map_err(|_| FAILED)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
        if bytes.len() + chunk.len() > 2_000_000 {
            return Err(FAILED.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let directory: Directory = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
    Ok(directory.names.into_iter().filter(|name| {
        (2..=21).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    }).take(50_000).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_configured_tailnet_origin() {
        assert_eq!(endpoint("https://reader.example.ts.net:8443/\n").unwrap().as_str(),
                   "https://reader.example.ts.net:8443/api/cache/communities");
        for bad in ["http://reader.example.ts.net", "https://reader.example.ts.net.example.org",
                    "https://reader.example.ts.net/other", "https://user@reader.example.ts.net",
                    "https://localhost", "https://reader.example.ts.net/?q=query"] {
            assert!(endpoint(bad).is_none());
        }
    }
}
