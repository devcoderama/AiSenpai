// Client upstream muse2api (Modul 3) — SATU-SATUNYA tempat MUSE2API_KEY
// dipakai. Key tidak pernah keluar dari server: request ini dibuat di
// backend, response-nya diteruskan ke client tanpa header upstream.

use reqwest::Client;
use serde_json::Value;

use crate::config::Config;

/// Satu pesan chat gaya OpenAI (role + content) untuk upstream.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UpstreamMessage {
    pub role: String,
    pub content: String,
}

/// Panggil POST {base}/v1/chat/completions dengan streaming SSE.
/// Mengembalikan response reqwest mentah — handler yang membaca
/// bytes-nya, meneruskan tiap baris SSE ke client, dan merangkai
/// jawaban lengkap dari `choices[0].delta.content`.
/// `timeout_secs`: batas tunggu upstream (55 detik — di bawah
/// batas umum reverse proxy 60 detik).
pub async fn chat_completions_stream(
    cfg: &Config,
    upstream_model: &str,
    messages: &[UpstreamMessage],
) -> Result<reqwest::Response, reqwest::Error> {
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(55))
        .build()?;
    client
        .post(format!("{}/v1/chat/completions", cfg.muse2api_base_url))
        .bearer_auth(&cfg.muse2api_key)
        .json(&serde_json::json!({
            "model": upstream_model,
            "messages": messages,
            "stream": true,
        }))
        .send()
        .await
}

/// Panggil upstream tanpa streaming (stream=false). Dipakai handler
/// saat client minta `stream: false`.
pub async fn chat_completions_once(
    cfg: &Config,
    upstream_model: &str,
    messages: &[UpstreamMessage],
) -> Result<Value, reqwest::Error> {
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(55))
        .build()?;
    let resp = client
        .post(format!("{}/v1/chat/completions", cfg.muse2api_base_url))
        .bearer_auth(&cfg.muse2api_key)
        .json(&serde_json::json!({
            "model": upstream_model,
            "messages": messages,
            "stream": false,
        }))
        .send()
        .await?;
    resp.error_for_status()?.json::<Value>().await
}

/// Ambil teks jawaban dari satu chunk SSE upstream.
/// Chunk berbentuk `data: {"choices":[{"delta":{"content":"..."}}]}`.
/// Mengembalikan None untuk baris bukan-data / `[DONE]` / tanpa content.
pub fn chunk_content(line: &str) -> Option<String> {
    let data = line.strip_prefix("data:")?.trim();
    if data == "[DONE]" || data.is_empty() {
        return None;
    }
    let value: Value = serde_json::from_str(data).ok()?;
    value
        .get("choices")?
        .get(0)?
        .get("delta")?
        .get("content")?
        .as_str()
        .map(|s| s.to_string())
}
