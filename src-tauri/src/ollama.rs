//! Client for the optional local Ollama server: connection probe (status
//! bar badge), model list and the JSON document classification of Module D.
//! Only the extracted text snippet is sent, and only to the configured local
//! URL.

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

#[derive(Deserialize)]
struct TagsResponse {
    models: Vec<TagModel>,
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
}

/// Installed models (`GET /api/tags`), e.g. `llama3.2:latest`.
pub async fn list_models(client: &reqwest::Client, base_url: &str) -> Result<Vec<String>, String> {
    let url = format!("{}/api/tags", base_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .timeout(PROBE_TIMEOUT * 2)
        .send()
        .await
        .map_err(|_| format!("Ollama ist unter {base_url} nicht erreichbar."))?;
    let tags: TagsResponse = resp.json().await.map_err(|e| format!("Unerwartete Antwort von Ollama: {e}"))?;
    let mut names: Vec<String> = tags.models.into_iter().map(|m| m.name).collect();
    names.sort();
    Ok(names)
}

/// What the model answers (strict JSON, see [`classify_prompt`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmClassification {
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub suggested_filename: String,
}

pub fn classify_prompt(categories: &[(String, String)], filename: &str, text: &str) -> String {
    let list = categories
        .iter()
        .map(|(id, folder)| format!("- {id} ({folder})"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "Du ordnest Dokumente für ein privates Archiv. Antworte NUR mit JSON in genau dieser Form:\n\
         {{ \"category\": \"...\", \"sender\": \"...\", \"date\": \"YYYY-MM-DD\", \"suggested_filename\": \"...\" }}\n\
         Regeln: category ist genau eine dieser IDs:\n{list}\n\
         sender ist der Absender (Firma oder Person), leer wenn unbekannt. date ist das Dokumentdatum, leer wenn unbekannt. \
         suggested_filename ist ein kurzer, sprechender Dateiname ohne Endung, z. B. 2021-04-08_Telekom_Rechnung.\n\n\
         Dateiname: {filename}\nText (Anfang des Dokuments):\n{text}"
    )
}

#[derive(Serialize)]
struct GenerateRequest<'a> {
    model: &'a str,
    prompt: &'a str,
    stream: bool,
    format: &'a str,
    options: GenerateOptions,
}

#[derive(Serialize)]
struct GenerateOptions {
    temperature: f32,
}

#[derive(Deserialize)]
struct GenerateResponse {
    response: String,
}

/// Sends one document to `POST /api/generate` with `format: json`.
pub async fn classify(
    client: &reqwest::Client,
    base_url: &str,
    model: &str,
    prompt: &str,
    timeout: Duration,
) -> Result<LlmClassification, String> {
    let url = format!("{}/api/generate", base_url.trim_end_matches('/'));
    let body = GenerateRequest { model, prompt, stream: false, format: "json", options: GenerateOptions { temperature: 0.0 } };
    let resp = client
        .post(&url)
        .json(&body)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| if e.is_timeout() { "Ollama hat nicht rechtzeitig geantwortet.".to_string() } else { format!("Ollama nicht erreichbar: {e}") })?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("Ollama meldet {status}: {}", text.chars().take(200).collect::<String>()));
    }
    let gen: GenerateResponse = resp.json().await.map_err(|e| format!("Unerwartete Antwort von Ollama: {e}"))?;
    parse_llm_json(&gen.response)
}

/// Tolerates text around the JSON object, which small models sometimes add.
pub fn parse_llm_json(raw: &str) -> Result<LlmClassification, String> {
    let start = raw.find('{').ok_or("Ollama hat kein JSON geliefert.")?;
    let end = raw.rfind('}').ok_or("Ollama hat kein JSON geliefert.")?;
    serde_json::from_str(&raw[start..=end]).map_err(|e| format!("Ollama-JSON unlesbar: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_model_output() {
        let r = parse_llm_json("Hier: {\"category\":\"RECHNUNG\",\"sender\":\"Telekom\",\"date\":\"2021-04-08\",\"suggested_filename\":\"x\"} fertig").unwrap();
        assert_eq!(r.category, "RECHNUNG");
        assert_eq!(parse_llm_json("{\"category\":\"VERTRAG\"}").unwrap().sender, "");
        assert!(parse_llm_json("kein json").is_err());
        let p = classify_prompt(&[("RECHNUNG".into(), "Rechnungen".into())], "a.pdf", "Text");
        assert!(p.contains("- RECHNUNG (Rechnungen)") && p.contains("a.pdf"));
    }
}
