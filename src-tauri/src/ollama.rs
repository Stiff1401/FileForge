//! Connection probe for the optional local Ollama server (status bar badge).
//! Classification itself arrives in Phase 4.

use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaStatus {
    pub connected: bool,
    pub url: String,
    pub version: Option<String>,
}

#[derive(Deserialize)]
struct VersionResponse {
    version: String,
}

/// Calls `GET /api/version`. Any failure (not installed, not running,
/// timeout) simply reports `connected: false`.
pub async fn probe(client: &reqwest::Client, base_url: &str) -> OllamaStatus {
    let url = format!("{}/api/version", base_url.trim_end_matches('/'));
    let result = client.get(&url).timeout(PROBE_TIMEOUT).send().await;
    let version = match result {
        Ok(resp) if resp.status().is_success() => resp.json::<VersionResponse>().await.ok().map(|v| v.version),
        _ => None,
    };
    OllamaStatus {
        connected: version.is_some(),
        url: base_url.to_string(),
        version,
    }
}
