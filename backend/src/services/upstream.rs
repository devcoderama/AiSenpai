// Client upstream — dispatch mode (Modul 3 muse2api + Modul 10 native).
// SATU-SATUNYA tempat MUSE2API_KEY dipakai (path muse2api). Key tidak
// pernah keluar dari server: request ini dibuat di backend, response-nya
// diteruskan ke client tanpa header upstream.
//
// Dispatch lewat enum UpstreamClient (§9.1 desain): routes memanggil
// enum yang sama tanpa peduli mode; mode dipilih dari UPSTREAM_MODE
// (default muse2api). Fase 2: NativeClient memakai Chromium via CDP +
// alokasi cookie tetap + fallback berurutan dalam set.
//
// Kontrak stream: `chat_completions_stream` mengembalikan stream baris
// SSE mentah (`data: {...}` / `data: [DONE]`) sebagai Bytes — route
// meneruskannya apa adanya ke client sambil merangkai jawaban. Error
// SEBELUM stream dimulai (tidak ada cookie, upstream non-2xx) dikembalikan
// sebagai Err -> route membalas HTTP error. Error di TENGAH stream
// dikirim sebagai SSE {"error": ...} oleh client native (route hanya
// meneruskan).

use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::{Stream, StreamExt as _};
use reqwest::Client;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::config::{Config, UpstreamMode};
use crate::error::AppError;
use crate::services::muse2api_media::Muse2ApiMedia;
use crate::services::native::client::NativeClient;

/// Satu pesan chat gaya OpenAI (role + content) untuk upstream.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UpstreamMessage {
    pub role: String,
    pub content: String,
}

/// Konteks pemanggil chat — dipakai client native untuk alokasi cookie
/// tetap (§5 desain). Path muse2api mengabaikannya.
#[derive(Debug, Clone)]
pub struct ChatContext {
    /// None = tamu.
    pub user_id: Option<Uuid>,
    /// "admin" | "vip" | "free" | "guest".
    pub role: String,
    /// None = /v1 stateless (tanpa conversation yang di-pin).
    pub conversation_id: Option<Uuid>,
    /// Id unik per request chat (dibuat route). Client native memakai
    /// ini sebagai kunci gambar balasan yang ia simpan, supaya route
    /// bisa mengambil + mengaitkannya ke pesan asisten yang baru
    /// disimpan (D14 — tanpa ini gambar tidak punya jalan pulang ke
    /// route, karena stream SSE hanya membawa teks).
    pub attempt_id: Uuid,
    /// Device tamu (None = user login). Dipakai client native sebagai
    /// pemilik upload gambar balasan (tabel uploads wajib punya
    /// user_id ATAU guest_device_id).
    pub guest_device_id: Option<String>,
    /// Chat tamu EPHEMERAL (migrasi 0006): tidak ada conversation di
    /// DB — pin cookie + thread upstream TIDAK disimpan server.
    /// Client native memakai ini untuk melewati baca/tulis pin/thread.
    pub ephemeral: bool,
    /// Id thread muse.ai yang dipegang CLIENT (bukan server) untuk
    /// melanjutkan thread dalam satu sesi tamu. None = thread baru.
    /// Nilai ini TIDAK PERNAH ditulis ke DB.
    pub client_thread_id: Option<String>,
}

/// Stream baris SSE upstream (Bytes mentah, sudah berbentuk `data: ...`).
pub type UpstreamStream = Pin<Box<dyn Stream<Item = Result<Bytes, UpstreamError>> + Send>>;

/// Error dari upstream. Dipetakan ke HTTP oleh `to_app_error` (§9.4).
#[derive(Debug)]
pub enum UpstreamError {
    Transport(reqwest::Error),
    /// Upstream HTTP non-2xx (status, potongan body).
    Http(u16, String),
    /// Kuota akun upstream habis -> 429.
    QuotaExhausted(String),
    /// Sesi cookie mati -> 502.
    SessionDead(String),
    /// Tidak ada cookie sehat -> 503.
    NoCookie(String),
    /// Antre cookie penuh (>60 dtk) -> 503.
    Busy(String),
    /// Token pertama / chat timeout -> 504.
    Timeout(String),
    /// Error browser/CDP lain -> 502.
    Browser(String),
}

impl std::fmt::Display for UpstreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "{e}"),
            Self::Http(status, body) => write!(f, "upstream gagal (HTTP {status}): {body}"),
            Self::QuotaExhausted(msg)
            | Self::SessionDead(msg)
            | Self::NoCookie(msg)
            | Self::Busy(msg)
            | Self::Timeout(msg)
            | Self::Browser(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for UpstreamError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(e) => Some(e),
            _ => None,
        }
    }
}

impl From<reqwest::Error> for UpstreamError {
    fn from(e: reqwest::Error) -> Self {
        Self::Transport(e)
    }
}

impl UpstreamError {
    /// Petakan ke HTTP response (§9.4 desain). Pesan generik ke user
    /// akhir (tanpa detail cookie) — detail teknis tetap di log server.
    pub fn to_app_error(self) -> AppError {
        match self {
            Self::QuotaExhausted(_) => AppError::UpstreamQuota(
                "Kuota akun upstream habis, admin sedang memperbaikinya.".to_string(),
            ),
            Self::SessionDead(_) => AppError::BadGateway(
                "Sesi upstream bermasalah, admin sedang memperbaikinya.".to_string(),
            ),
            Self::NoCookie(_) => AppError::ServiceUnavailable(
                "Layanan AI belum tersedia, admin sedang menyiapkan sesi.".to_string(),
            ),
            Self::Busy(_) => {
                AppError::ServiceUnavailable("upstream sibuk, coba lagi.".to_string())
            }
            Self::Timeout(_) => AppError::GatewayTimeout(
                "Upstream tidak merespons dalam batas waktu.".to_string(),
            ),
            other => AppError::Internal(format!("upstream gagal: {other}")),
        }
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

    /// Client media muse2api (v1 — task API gambar/video).
    /// Key + base_url sama seperti chat; SATU-SATUNYA tempat lain
    /// MUSE2API_KEY dipakai selain chat.
    pub fn media_client(&self, upload_dir: std::path::PathBuf) -> Muse2ApiMedia {
        Muse2ApiMedia::new(self.base_url.clone(), self.key.clone(), upload_dir)
    }

    /// Panggil POST {base}/v1/chat/completions dengan streaming SSE.
    /// Status non-2xx dicek DI SINI (eager) supaya route bisa membalas
    /// HTTP error sebelum SSE dimulai — perilaku sama seperti sebelumnya.
    pub async fn chat_completions_stream(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
        _ctx: &ChatContext,
    ) -> Result<UpstreamStream, UpstreamError> {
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
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(UpstreamError::Http(
                status,
                body.chars().take(200).collect(),
            ));
        }
        let stream = resp
            .bytes_stream()
            .map(|item| item.map_err(UpstreamError::Transport));
        Ok(Box::pin(stream))
    }

    /// Panggil upstream tanpa streaming (stream=false). Dipakai handler
    /// saat client minta `stream: false`.
    pub async fn chat_completions_once(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
        _ctx: &ChatContext,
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

/// Dispatch upstream: routes memanggil enum ini tanpa peduli mode.
#[derive(Debug, Clone)]
pub enum UpstreamClient {
    Muse2Api(Muse2ApiClient),
    Native(NativeClient),
}

impl UpstreamClient {
    pub fn from_config(cfg: &Config, pool: PgPool) -> Self {
        match cfg.upstream_mode {
            UpstreamMode::Native => {
                Self::Native(NativeClient::new(pool, Arc::new(cfg.clone())))
            }
            UpstreamMode::Muse2Api => Self::Muse2Api(Muse2ApiClient::new(cfg)),
        }
    }

    pub async fn chat_completions_stream(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
        ctx: &ChatContext,
    ) -> Result<UpstreamStream, UpstreamError> {
        match self {
            Self::Muse2Api(c) => c.chat_completions_stream(upstream_model, messages, ctx).await,
            Self::Native(c) => c.chat_stream(messages, ctx).await,
        }
    }

    pub async fn chat_completions_once(
        &self,
        upstream_model: &str,
        messages: &[UpstreamMessage],
        ctx: &ChatContext,
    ) -> Result<Value, UpstreamError> {
        match self {
            Self::Muse2Api(c) => c.chat_completions_once(upstream_model, messages, ctx).await,
            Self::Native(c) => c.chat_once(messages, ctx).await,
        }
    }

    /// Client media muse2api (v1). Mode muse2api: Some. Mode native:
    /// None — task API media hanya ada di muse2api; niat media di mode
    /// native jatuh ke chat teks biasa (tanpa crash/gantung).
    pub fn media_client(&self, upload_dir: std::path::PathBuf) -> Option<Muse2ApiMedia> {
        match self {
            Self::Muse2Api(c) => Some(c.media_client(upload_dir)),
            Self::Native(_) => None,
        }
    }

    /// Ambil id upload gambar balasan asisten untuk satu attempt
    /// (D14). Dipanggil route SESUDAH menyimpan pesan asisten, lalu
    /// dikaitkan ke pesan itu. Mode muse2api: selalu kosong (text-only).
    /// Mode native: kosong bila tidak ada gambar / attempt belum selesai
    /// (menunggu maks ~2 dtk — menutup balapan saat client putus
    /// di tengah stream).
    pub async fn take_assistant_images(&self, attempt_id: Uuid) -> Vec<Uuid> {
        match self {
            Self::Muse2Api(_) => Vec::new(),
            Self::Native(c) => c.take_assistant_images(attempt_id).await,
        }
    }

    /// Ambil id thread muse.ai satu attempt (ephemeral, migrasi 0006).
    /// Mode muse2api: selalu None. Mode native: id thread attempt itu
    /// (None bila tidak ada thread). Dipanggil route non-stream untuk
    /// dikembalikan ke client tamu — thread dipegang client, bukan DB.
    pub async fn take_thread_id(&self, attempt_id: Uuid) -> Option<String> {
        match self {
            Self::Muse2Api(_) => None,
            Self::Native(c) => c.take_thread_id(attempt_id).await,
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
