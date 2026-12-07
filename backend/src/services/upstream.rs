// Client upstream — dispatch mode (Modul 3 muse2api + Modul 10 native).
// SATU-SATUNYA tempat MUSE2API_KEY dipakai (path muse2api). Key tidak
// pernah keluar dari server: request ini dibuat di backend, response-nya
// diteruskan ke client tanpa header upstream.
//
// Dispatch lewat enum UpstreamClient (§9.1 desain): routes memanggil
// enum yang sama tanpa peduli mode; mode dipilih dari UPSTREAM_MODE
// (default muse2api). Fase 1: NativeClient masih STUB — memanggilnya
// mengembalikan error "belum diimplementasikan" (implementasi penuh
// Fase 2: Chromium via CDP + alokasi cookie + fallback).

use reqwest::Client;
use serde_json::Value;

use crate::config::{Config, UpstreamMode};

/// Satu pesan chat gaya OpenAI (role + content) untuk upstream.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UpstreamMessage {
    pub role: String,
    pub content: String,
}

/// Error dari upstream: gagal transport, atau mode native yang
/// dipanggil sebelum diimplementasikan.
#[derive(Debug)]
pub enum UpstreamError {
    Transport(reqwest::Error),
    NotImplemented(String),
}

impl std::fmt::Display for UpstreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "{e}"),
            Self::NotImplemented(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for UpstreamError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(e) => Some(e),
            Self::NotImplemented(_) => None,
        }
    }
}

impl From<reqwest::Error> for UpstreamError {
    fn from(e: reqwest::Error) -> Self {
        Self::Transport(e)
    }
}

/// Client muse2api eksternal (path lama, Modul 3).
/// Perilaku TIDAK berubah dari sebelum refactor — hanya dibungkus struct.
#[derive(Debug, Clone)]
pub struct Muse2ApiClient {
    base_url: String,
    key: String,
}

impl Muse2ApiClient {
    pub fn new(cfg: &Config) -> Self {
        Self {
            base_url: cfg.muse2api_base_url.clone(),
            // Di mode muse2api, config menjamin key terisi (validasi
            // di Config::from_env). Default kosong hanya agar struct
            // ini tidak pernah bisa dibangun di mode native.
            key: cfg.muse2api_key.clone().unwrap_or_default(),
        }
    }

    /// Panggil POST {base}/v1/chat/completions dengan streaming SSE.
    /// Mengembalikan response reqwest mentah — handler yang membaca
    /// bytes-nya, meneruskan tiap baris SSE ke client, dan merangkai
    /// jawaban lengkap dari `choices[0].delta.content`.
    /// `timeout`: 55 detik — di bawah batas umum reverse proxy 60 detik.
    pub async fn chat_completions_stream(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
    ) -> Result<reqwest::Response, UpstreamError> {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(55))
            .build()?;
        let resp = client
            .post(format!("{}/v1/chat/completions", self.base_url))
            .bearer_auth(&self.key)
            .json(&serde_json::json!({
                "model": upstream_model,
                "messages": messages,
                "stream": true,
            }))
            .send()
            .await?;
        Ok(resp)
    }

    /// Panggil upstream tanpa streaming (stream=false). Dipakai handler
    /// saat client minta `stream: false`.
    pub async fn chat_completions_once(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
    ) -> Result<Value, UpstreamError> {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(55))
            .build()?;
        let resp = client
            .post(format!("{}/v1/chat/completions", self.base_url))
            .bearer_auth(&self.key)
            .json(&serde_json::json!({
                "model": upstream_model,
                "messages": messages,
                "stream": false,
            }))
            .send()
            .await?;
        let value = resp.error_for_status()?.json::<Value>().await?;
        Ok(value)
    }
}

/// Client native ke muse.ai (Modul 10, Fase 2).
/// FASE 1: STUB — semua pemanggilan mengembalikan error yang jelas.
/// Implementasi penuh (Chromium via CDP, alokasi cookie tetap,
/// fallback berurutan dalam set, antrean per cookie) dibangun di Fase 2.
#[derive(Debug, Clone)]
pub struct NativeClient;

impl NativeClient {
    pub async fn chat_completions_stream(
        &self,
        _upstream_model: &str,
        _messages: &[UpstreamMessage],
    ) -> Result<reqwest::Response, UpstreamError> {
        Err(UpstreamError::NotImplemented(
            "client native belum diimplementasikan (Modul 10 Fase 2) — \
             UPSTREAM_MODE masih muse2api sampai cutover"
                .to_string(),
        ))
    }

    pub async fn chat_completions_once(
        &self,
        _upstream_model: &str,
        _messages: &[UpstreamMessage],
    ) -> Result<Value, UpstreamError> {
        Err(UpstreamError::NotImplemented(
            "client native belum diimplementasikan (Modul 10 Fase 2) — \
             UPSTREAM_MODE masih muse2api sampai cutover"
                .to_string(),
        ))
    }
}

/// Dispatch upstream: routes memanggil enum ini tanpa peduli mode.
#[derive(Debug, Clone)]
pub enum UpstreamClient {
    Muse2Api(Muse2ApiClient),
    Native(NativeClient),
}

impl UpstreamClient {
    pub fn from_config(cfg: &Config) -> Self {
        match cfg.upstream_mode {
            UpstreamMode::Native => Self::Native(NativeClient),
            UpstreamMode::Muse2Api => Self::Muse2Api(Muse2ApiClient::new(cfg)),
        }
    }

    pub async fn chat_completions_stream(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
    ) -> Result<reqwest::Response, UpstreamError> {
        match self {
            Self::Muse2Api(c) => c.chat_completions_stream(upstream_model, messages).await,
            Self::Native(c) => c.chat_completions_stream(upstream_model, messages).await,
        }
    }

    pub async fn chat_completions_once(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
    ) -> Result<Value, UpstreamError> {
        match self {
            Self::Muse2Api(c) => c.chat_completions_once(upstream_model, messages).await,
            Self::Native(c) => c.chat_completions_once(upstream_model, messages).await,
        }
    }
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
