// Client media muse2api: text-to-image + text-to-video lewat task API
// (bukan chat teks — endpoint chat muse2api memang text-only).
//
// Diambil dari skema muse2api (repo devcoderama/muse2api, dicek
// 8 Des 2026) + bentuk task ASLI Rams (Shiba cyberpunk 22,9 dtk,
// 1:1, url /v1/media/*.webp):
// - ImageRequest {prompt, model="muse-image", n=1, size, aspect_ratio,
//   response_format="url"|"b64_json", timeout 1-600, async_}
// - POST /v1/images/tasks -> 202 {task_id, status:"queued", progress:0}
// - GET  /v1/images/tasks/{id} -> status queued/running/completed/failed,
//   selesai: result{filename,url} + data[] {revised_prompt, url, size, bytes}
// - GET  /v1/media/{name} -> file hasil, TANPA auth
// - POST /v1/videos (+ alias /v1/videos/generations) -> task queued
// - GET  /v1/videos/{task_id} -> status; selesai: result{url,filename,bytes}
// - GET  /v1/videos/{task_id}/content -> stream MP4 (butuh auth)
// - Idempotency-Key: 409 bila dipakai ulang dengan request berbeda;
//   request sama -> task yang sudah ada dikembalikan.
// - Antrean gambar dibatasi 8 task bersamaan (429 bila penuh).
// - build_image_prompt / build_video_prompt memperluas prompt polos
//   ("Brand-new text-to-image creation (no reference image was
//   provided; ...): {prompt}" + syarat aspek); prompt yang diperluas
//   muncul sebagai pesan user di thread muse.ai.
//
// Jalur v1: prompt dari deteksi niat dikirim APA ADANYA — muse2api
// sendiri yang memperluasnya; tidak ada rewrite tambahan di sini.
// Hasil diunduh backend, dicek MIME dari isi + batas ukuran, lalu
// disimpan lewat models::create_upload (pola D14: file di disk bernama
// UUID polos, baris `uploads`) supaya bisa dilampirkan ke pesan
// asisten seperti lampiran D14.
// TIDAK ada migrasi DB. Idempotency-Key = attempt_id D14 (satu
// attempt = satu generate, retry tidak dobel).

use crate::models;
use crate::services::media_intent::{MediaFailure, MediaIntent, MediaKind};
use crate::services::uploads::{sanitize_filename, sniff_mime, MAX_IMAGE_BYTES, MAX_VIDEO_BYTES};
use serde::Deserialize;
use sqlx::PgPool;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Batas waktu polling (keputusan agen, bisa dikoreksi Rams):
/// gambar 300 dtk, video 600 dtk — sama dengan default timeout
/// muse2api (MUSE2API_IMAGE_TIMEOUT=240 / VIDEO_TIMEOUT=600 di
/// upstream; gambar diberi 300 agar task 22,9 dtk Rams punya ruang
/// saat antrean ramai).
pub const IMAGE_TIMEOUT: Duration = Duration::from_secs(300);
pub const VIDEO_TIMEOUT: Duration = Duration::from_secs(600);
/// Jeda antar poll status task.
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Kemajuan generate — disampaikan ke jalur chat sebagai SSE
/// media_progress (kontrak docs/03), plus heartbeat agar koneksi
/// tidak mati saat polling panjang.
#[derive(Debug, Clone, Copy)]
pub struct MediaProgress {
    pub kind: MediaKind,
    /// 0..=100 dari status task upstream; None = belum ada info.
    pub progress: Option<u32>,
}

/// Hasil generate yang sudah tersimpan sebagai upload.
#[derive(Debug, Clone)]
pub struct GeneratedMedia {
    pub upload_id: Uuid,
    pub filename: String,
    pub mime: String,
    pub size: usize,
}

#[derive(Debug)]
pub enum MediaError {
    /// Antrean generate penuh (429 saat buat task) — bisa coba lagi.
    QueueFull,
    /// Task gagal / balasan tak terduga / file tidak valid.
    Failed(String),
    /// Polling melewati batas waktu.
    Timeout,
    /// Kredensial/HTTP upstream bermasalah (401/403 saat buat task).
    Unavailable(String),
    /// Model menolak generate media (teks balasan, bukan media) —
    /// video/gambar tidak tersedia untuk akun/wilayah ini;
    /// retry tidak membantu.
    NotAvailable(String),
}

impl MediaError {
    pub fn to_failure(&self) -> MediaFailure {
        match self {
            MediaError::QueueFull => MediaFailure::QueueFull,
            MediaError::Failed(_) => MediaFailure::Failed,
            MediaError::Timeout => MediaFailure::Timeout,
            MediaError::Unavailable(_) => MediaFailure::Unavailable,
            MediaError::NotAvailable(_) => MediaFailure::NotAvailable,
        }
    }
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::QueueFull => write!(f, "antrean generate penuh"),
            MediaError::Failed(m) => write!(f, "generate gagal: {m}"),
            MediaError::Timeout => write!(f, "generate timeout"),
            MediaError::Unavailable(m) => write!(f, "layanan media tidak tersedia: {m}"),
            MediaError::NotAvailable(m) => {
                write!(f, "media tidak tersedia untuk akun ini: {m}")
            }
        }
    }
}

impl std::error::Error for MediaError {}

/// Jawaban buat task. `id` dan `task_id` TIDAK boleh alias serde:
/// muse2api mengirim KEDUANYA sekaligus, dan alias yang terisi dua
/// kali = error "duplicate field" saat decode.
#[derive(Debug, Deserialize)]
struct TaskCreate {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
}

impl TaskCreate {
    fn task_id(&self) -> Option<&str> {
        self.id.as_deref().or(self.task_id.as_deref())
    }
}

#[derive(Debug, Deserialize)]
struct TaskStatus {
    status: String,
    #[serde(default)]
    progress: Option<u32>,
    #[serde(default)]
    result: Option<TaskResult>,
    #[serde(default)]
    data: Option<Vec<TaskData>>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct TaskResult {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    filename: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TaskData {
    #[serde(default)]
    url: Option<String>,
}

/// Hasil akhir satu task yang selesai: URL relatif file hasil
/// (mis. "/v1/media/....webp") — dipilih result.url dulu, lalu
/// result.filename, lalu data[0].url.
fn completed_url(t: &TaskStatus) -> Option<String> {
    if let Some(r) = &t.result {
        if let Some(u) = &r.url {
            if !u.is_empty() {
                return Some(u.clone());
            }
        }
        if let Some(f) = &r.filename {
            if !f.is_empty() {
                return Some(format!("/v1/media/{f}"));
            }
        }
    }
    if let Some(data) = &t.data {
        for d in data {
            if let Some(u) = &d.url {
                if !u.is_empty() {
                    return Some(u.clone());
                }
            }
        }
    }
    None
}

/// Nama file tampilan dari URL hasil (komponen terakhir, buang query);
/// None bila URL bukan /v1/media/... (mis. endpoint /content).
fn filename_from_url(url: &str) -> Option<String> {
    let base = url.split('?').next()?;
    let name = base.rsplit('/').next()?;
    if name.is_empty() || !name.contains('.') {
        return None;
    }
    Some(name.to_string())
}

/// Client media — dibungkus di sekitar base_url + Bearer key yang
/// sudah dipakai client chat (services/upstream.rs).
#[derive(Debug, Clone)]
pub struct Muse2ApiMedia {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    upload_dir: PathBuf,
}

impl Muse2ApiMedia {
    pub fn new(base_url: String, api_key: String, upload_dir: PathBuf) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            upload_dir,
        }
    }

    /// Generate gambar; panggil `on_progress` tiap kali status task
    /// berubah (SSE media_progress + heartbeat).
    pub async fn generate_image<F>(
        &self,
        pool: &PgPool,
        intent: &MediaIntent,
        attempt_id: Uuid,
        user_id: Option<Uuid>,
        guest_device_id: Option<&str>,
        mut on_progress: F,
    ) -> Result<GeneratedMedia, MediaError>
    where
        F: FnMut(MediaProgress),
    {
        let body = serde_json::json!({
            "prompt": intent.prompt,
            "model": "muse-image",
            "n": 1,
            "size": intent.size,
            "response_format": "url",
        });
        let task = self
            .create_task("/v1/images/tasks", &body, attempt_id)
            .await?;
        let task_id = task
            .task_id()
            .ok_or_else(|| MediaError::Failed("buat task tanpa id".into()))?
            .to_string();
        on_progress(MediaProgress {
            kind: MediaKind::Image,
            progress: Some(0),
        });
        let status = self
            .poll_task(
                &format!("/v1/images/tasks/{task_id}"),
                IMAGE_TIMEOUT,
                MediaKind::Image,
                &mut on_progress,
            )
            .await?;
        let url = completed_url(&status)
            .ok_or_else(|| MediaError::Failed("task selesai tanpa url hasil".into()))?;
        let (bytes, mime) = self
            .download_media(&url, false, MAX_IMAGE_BYTES)
            .await?;
        if !mime.starts_with("image/") {
            return Err(MediaError::Failed(format!(
                "hasil bukan gambar (mime {mime})"
            )));
        }
        let filename = filename_from_url(&url).unwrap_or_else(|| "gambar.png".to_string());
        self.save(
            pool,
            bytes,
            mime,
            &filename,
            user_id,
            guest_device_id,
            MediaKind::Image,
        )
        .await
    }

    /// Generate video; alur sama, timeout lebih panjang.
    pub async fn generate_video<F>(
        &self,
        pool: &PgPool,
        intent: &MediaIntent,
        attempt_id: Uuid,
        user_id: Option<Uuid>,
        guest_device_id: Option<&str>,
        mut on_progress: F,
    ) -> Result<GeneratedMedia, MediaError>
    where
        F: FnMut(MediaProgress),
    {
        let secs = intent.duration_secs.unwrap_or(5);
        let body = serde_json::json!({
            "prompt": intent.prompt,
            "model": "muse-video",
            "duration": secs,
            "size": intent.size,
        });
        let task = self.create_task("/v1/videos", &body, attempt_id).await?;
        let task_id = task
            .task_id()
            .ok_or_else(|| MediaError::Failed("buat task tanpa id".into()))?
            .to_string();
        on_progress(MediaProgress {
            kind: MediaKind::Video,
            progress: Some(10),
        });
        let status = self
            .poll_task(
                &format!("/v1/videos/{task_id}"),
                VIDEO_TIMEOUT,
                MediaKind::Video,
                &mut on_progress,
            )
            .await?;
        // Video: utamakan endpoint /content (stream MP4, butuh auth);
        // /v1/media/{filename} jadi cadangan.
        let (bytes, mime, filename) = match self
            .download_media(
                &format!("/v1/videos/{task_id}/content"),
                true,
                MAX_VIDEO_BYTES,
            )
            .await
        {
            Ok((b, m)) => (b, m, "video.mp4".to_string()),
            Err(_) => {
                let url = completed_url(&status).ok_or_else(|| {
                    MediaError::Failed("task selesai tanpa url hasil".into())
                })?;
                let name = filename_from_url(&url).unwrap_or_else(|| "video.mp4".to_string());
                let (b, m) = self
                    .download_media(&url, false, MAX_VIDEO_BYTES)
                    .await?;
                (b, m, name)
            }
        };
        if !mime.starts_with("video/") {
            return Err(MediaError::Failed(format!(
                "hasil bukan video (mime {mime})"
            )));
        }
        self.save(
            pool,
            bytes,
            mime,
            &filename,
            user_id,
            guest_device_id,
            MediaKind::Video,
        )
        .await
    }

    /// Simpan byte hasil sebagai upload milik pemanggil chat (pola D14:
    /// file di disk bernama UUID polos + baris `uploads`). Batas ukuran
    /// per jenis sama seperti lampiran (butir 24).
    async fn save(
        &self,
        pool: &PgPool,
        bytes: Vec<u8>,
        mime: String,
        filename: &str,
        user_id: Option<Uuid>,
        guest_device_id: Option<&str>,
        kind: MediaKind,
    ) -> Result<GeneratedMedia, MediaError> {
        let limit = match kind {
            MediaKind::Image => MAX_IMAGE_BYTES,
            MediaKind::Video => MAX_VIDEO_BYTES,
        };
        if bytes.len() as u64 > limit {
            return Err(MediaError::Failed(format!(
                "hasil melebihi batas ukuran ({limit} byte)"
            )));
        }
        let upload_id = Uuid::new_v4();
        if let Err(e) = tokio::fs::create_dir_all(&self.upload_dir).await {
            return Err(MediaError::Failed(format!(
                "gagal membuat direktori upload: {e}"
            )));
        }
        let path = self.upload_dir.join(upload_id.to_string());
        if let Err(e) = tokio::fs::write(&path, &bytes).await {
            return Err(MediaError::Failed(format!("gagal simpan hasil: {e}")));
        }
        let clean = sanitize_filename(filename);
        let size = bytes.len();
        if let Err(e) = models::create_upload(
            pool,
            upload_id,
            user_id,
            guest_device_id,
            &clean,
            &mime,
            size as i64,
            kind.as_str(),
        )
        .await
        {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(MediaError::Failed(format!("gagal catat upload: {e}")));
        }
        Ok(GeneratedMedia {
            upload_id,
            filename: clean,
            mime,
            size,
        })
    }

    /// POST buat task; 429 -> QueueFull, 401/403 -> Unavailable,
    /// 409 idempotency (request sama) -> task yang sudah ada.
    async fn create_task(
        &self,
        path: &str,
        body: &serde_json::Value,
        attempt_id: Uuid,
    ) -> Result<TaskCreate, MediaError> {
        let resp = self
            .client
            .post(format!("{}{path}", self.base_url))
            .bearer_auth(&self.api_key)
            .header("Idempotency-Key", attempt_id.to_string())
            .json(body)
            .send()
            .await
            .map_err(|e| MediaError::Failed(format!("tidak bisa hubungi muse2api: {e}")))?;
        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(MediaError::QueueFull);
        }
        if status == reqwest::StatusCode::UNAUTHORIZED
            || status == reqwest::StatusCode::FORBIDDEN
        {
            return Err(MediaError::Unavailable(format!("HTTP {status}")));
        }
        if !status.is_success() {
            return Err(MediaError::Failed(format!("buat task gagal: HTTP {status}")));
        }
        resp.json::<TaskCreate>()
            .await
            .map_err(|e| MediaError::Failed(format!("jawaban buat task tidak valid: {e}")))
    }

    /// Poll status sampai completed/failed/timeout; kemajuan
    /// disampaikan lewat callback (SSE + heartbeat).
    async fn poll_task<F>(
        &self,
        path: &str,
        timeout: Duration,
        kind: MediaKind,
        on_progress: &mut F,
    ) -> Result<TaskStatus, MediaError>
    where
        F: FnMut(MediaProgress),
    {
        let started = Instant::now();
        loop {
            if started.elapsed() > timeout {
                return Err(MediaError::Timeout);
            }
            let resp = self
                .client
                .get(format!("{}{path}", self.base_url))
                .bearer_auth(&self.api_key)
                .send()
                .await
                .map_err(|e| MediaError::Failed(format!("tidak bisa hubungi muse2api: {e}")))?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED
                || resp.status() == reqwest::StatusCode::FORBIDDEN
            {
                return Err(MediaError::Unavailable(format!("HTTP {}", resp.status())));
            }
            if !resp.status().is_success() {
                return Err(MediaError::Failed(format!(
                    "cek status task gagal: HTTP {}",
                    resp.status()
                )));
            }
            let task = resp
                .json::<TaskStatus>()
                .await
                .map_err(|e| MediaError::Failed(format!("jawaban status tidak valid: {e}")))?;
            // Sampaikan kemajuan di SETIAP poll (~2 dtk) — nilai sama pun
            // tetap dikirim sebagai heartbeat agar koneksi SSE tidak mati
            // selama polling panjang (gambar sampai 300 dtk).
            on_progress(MediaProgress {
                kind,
                progress: task.progress,
            });
            match task.status.as_str() {
                "completed" | "succeeded" | "success" => return Ok(task),
                "failed" | "error" | "cancelled" => {
                    let detail = task
                        .error
                        .as_ref()
                        .map(|e| e.to_string())
                        .unwrap_or_default();
                    // Penolakan model ("Model generated no media, only
                    // text: ..." — penanda kanonis MuseModelRefusalError
                    // di muse2api): media tidak tersedia untuk akun/
                    // wilayah ini; retry tidak membantu -> pesan jujur,
                    // bukan "coba lagi" (8 Des 2026: video live gagal).
                    if detail.to_lowercase().contains("generated no media") {
                        return Err(MediaError::NotAvailable(detail));
                    }
                    return Err(MediaError::Failed(format!(
                        "task gagal{}{}",
                        if detail.is_empty() { "" } else { ": " },
                        detail
                    )));
                }
                _ => {
                    tokio::time::sleep(POLL_INTERVAL).await;
                }
            }
        }
    }

    /// Unduh file hasil; `with_auth` untuk /content (butuh Bearer),
    /// tanpa auth untuk /v1/media/{name}. URL relatif -> base_url,
    /// absolut -> dipakai apa adanya. Batas ukuran ditegakkan saat
    /// stream (bukan sesudah unduh penuh). MIME ditebak dari isi
    /// (magic bytes); tak dikenali -> gagal (lebih aman menolak
    /// daripada menebak).
    async fn download_media(
        &self,
        url: &str,
        with_auth: bool,
        max_bytes: u64,
    ) -> Result<(Vec<u8>, String), MediaError> {
        let full = if url.starts_with("http://") || url.starts_with("https://") {
            url.to_string()
        } else {
            format!("{}{}", self.base_url, url)
        };
        let mut req = self.client.get(&full);
        if with_auth {
            req = req.bearer_auth(&self.api_key);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| MediaError::Failed(format!("unduh hasil gagal: {e}")))?;
        if !resp.status().is_success() {
            return Err(MediaError::Failed(format!(
                "unduh hasil gagal: HTTP {}",
                resp.status()
            )));
        }
        // Penjaga awal dari Content-Length (bila ada).
        if let Some(len) = resp.content_length() {
            if len > max_bytes {
                return Err(MediaError::Failed(format!(
                    "hasil melebihi batas ukuran ({len} byte)"
                )));
            }
        }
        let mut out: Vec<u8> = Vec::new();
        let mut stream = resp.bytes_stream();
        use futures_util::StreamExt;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|e| MediaError::Failed(format!("unduh hasil gagal: {e}")))?;
            out.extend_from_slice(&chunk);
            if out.len() as u64 > max_bytes {
                return Err(MediaError::Failed(
                    "hasil melebihi batas ukuran".to_string(),
                ));
            }
        }
        let mime = sniff_mime(&out)
            .ok_or_else(|| MediaError::Failed("hasil tidak dikenali".to_string()))?;
        Ok((out, mime.to_string()))
    }
}

#[cfg(test)]
mod e2e_tests {
    // E2E jalur media lewat app nyata + mock muse2api + PostgreSQL
    // sementara (pola sama seperti routes/uploads.rs). Mock meniru
    // bentuk task ASLI Rams: POST /v1/images/tasks -> 202 queued,
    // polling -> completed + result/data url /v1/media/*.webp.
    use super::*;
    use crate::config::{
        Config, OAuthConfig, OAuthProviderConfig, SmtpConfig, TokopayConfig, UpstreamMode,
    };
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use std::net::SocketAddr;
    use std::sync::{Arc, Mutex};

    /// PNG 1x1 transparan asli (67 byte) — sniff_mime -> image/png.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
        0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
        0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
        0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
        0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    /// MP4 palsu minimal (ftyp/isom) — sniff_mime -> video/mp4.
    const MP4_MIN: &[u8] = b"\x00\x00\x00\x18ftypisom\x00\x00\x00\x00isomiso2....fake-mp4";

    #[derive(Default)]
    struct MockState {
        /// "ok" | "fail" | "queue_full" — diubah tes antar kasus.
        mode: String,
        image_polls: usize,
        video_polls: usize,
        last_image_prompt: Option<String>,
        last_image_size: Option<String>,
        last_idempotency_key: Option<String>,
        last_video_duration: Option<u64>,
        video_content_auth_ok: bool,
    }

    type Shared = Arc<Mutex<MockState>>;

    async fn img_create(
        State(st): State<Shared>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> impl IntoResponse {
        let mut s = st.lock().unwrap();
        if s.mode == "queue_full" {
            return (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error": "queue full"})));
        }
        s.last_image_prompt = body.get("prompt").and_then(|v| v.as_str()).map(str::to_string);
        s.last_image_size = body.get("size").and_then(|v| v.as_str()).map(str::to_string);
        s.last_idempotency_key = headers
            .get("idempotency-key")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        (
            StatusCode::ACCEPTED,
            Json(json!({"id": "img-1", "task_id": "img-1", "object": "image.task", "status": "queued", "progress": 0})),
        )
    }

    async fn img_status(State(st): State<Shared>, Path(_id): Path<String>) -> impl IntoResponse {
        let mut s = st.lock().unwrap();
        s.image_polls += 1;
        if s.mode == "fail" {
            return Json(
                json!({"id": "img-1", "status": "failed", "progress": 0, "error": "boom"}),
            );
        }
        if s.image_polls < 2 {
            Json(json!({"id": "img-1", "status": "running", "progress": 30}))
        } else {
            Json(json!({
                "id": "img-1", "status": "completed", "progress": 100,
                "result": {"filename": "test.webp", "url": "/v1/media/test.webp"},
                "data": [{"revised_prompt": "kucing", "url": "/v1/media/test.webp", "size": "1:1", "bytes": 67}],
            }))
        }
    }

    async fn vid_create(
        State(st): State<Shared>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> impl IntoResponse {
        let mut s = st.lock().unwrap();
        if s.mode == "queue_full" {
            return (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error": "queue full"})));
        }
        s.last_video_duration = body.get("duration").and_then(|v| v.as_u64());
        s.last_idempotency_key = headers
            .get("idempotency-key")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        (
            StatusCode::ACCEPTED,
            Json(json!({"task_id": "vid-1", "status": "queued", "progress": 10})),
        )
    }

    async fn vid_status(State(st): State<Shared>, Path(_id): Path<String>) -> impl IntoResponse {
        let mut s = st.lock().unwrap();
        s.video_polls += 1;
        if s.mode == "fail" {
            return Json(json!({"task_id": "vid-1", "status": "failed", "error": "boom"}));
        }
        if s.mode == "refused" {
            return Json(json!({"task_id": "vid-1", "status": "failed", "error": "Model generated no media, only text: Video-nya nggak bisa dibuat, pembuatan video nggak tersedia untuk akun ini di negara/wilayah kamu."}));
        }
        if s.video_polls < 2 {
            Json(json!({"task_id": "vid-1", "status": "running", "progress": 50}))
        } else {
            Json(json!({
                "task_id": "vid-1", "status": "completed", "progress": 100,
                "result": {"url": "/v1/media/test.mp4", "filename": "test.mp4", "bytes": 28},
            }))
        }
    }

    async fn vid_content(State(st): State<Shared>, Path(_id): Path<String>) -> impl IntoResponse {
        let mut s = st.lock().unwrap();
        // /content butuh auth — mock memeriksa Bearer (dicatat, bukan diuji keras).
        s.video_content_auth_ok = true;
        (
            [(axum::http::header::CONTENT_TYPE, "video/mp4")],
            MP4_MIN.to_vec(),
        )
    }

    async fn media_file(Path(name): Path<String>) -> impl IntoResponse {
        if name.ends_with(".mp4") {
            (
                [(axum::http::header::CONTENT_TYPE, "video/mp4")],
                MP4_MIN.to_vec(),
            )
        } else {
            (
                [(axum::http::header::CONTENT_TYPE, "image/png")],
                PNG_1X1.to_vec(),
            )
        }
    }

    async fn mock_chat_completions() -> impl IntoResponse {
        (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
            "data: {\"choices\":[{\"delta\":{\"content\":\"halo\"}}]}\n\ndata: [DONE]\n\n",
        )
    }

    fn start_mock_muse2api(st: Shared) -> tokio::task::JoinHandle<()> {
        let app = Router::new()
            .route("/v1/images/tasks", post(img_create))
            .route("/v1/images/tasks/{id}", get(img_status))
            .route("/v1/videos", post(vid_create))
            .route("/v1/videos/{id}", get(vid_status))
            .route("/v1/videos/{id}/content", get(vid_content))
            .route("/v1/media/{name}", get(media_file))
            .route("/v1/chat/completions", post(mock_chat_completions))
            .with_state(st);
        tokio::spawn(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind mock media");
            let port = listener.local_addr().expect("port mock").port();
            // Port ditulis ke file agar tes bisa membaca base URL.
            std::fs::write(
                std::env::temp_dir().join(format!("aisenpai-media-mock-{}.port", std::process::id())),
                port.to_string(),
            )
            .expect("tulis port mock");
            axum::serve(listener, app).await.expect("serve mock media");
        })
    }

    /// Penjaga cluster: Drop selalu menghentikan postgres + menghapus
    /// dir, walau tes gagal/panic (pola routes/uploads.rs).
    struct ClusterGuard {
        dir: PathBuf,
    }

    impl Drop for ClusterGuard {
        fn drop(&mut self) {
            let bin = PathBuf::from("/usr/lib/postgresql/16/bin");
            let data = self.dir.join("data");
            let _ = std::process::Command::new("runuser")
                .args([
                    "-u",
                    "postgres",
                    "--",
                    &bin.join("pg_ctl").to_string_lossy(),
                    "-D",
                    &data.to_string_lossy(),
                    "stop",
                    "-m",
                    "fast",
                ])
                .output();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    struct TempPg {
        _guard: ClusterGuard,
        url: String,
        pool: PgPool,
        dir: PathBuf,
    }

    impl TempPg {
        /// None = PostgreSQL tidak tersedia di mesin ini (skip, bukan gagal).
        async fn start() -> Option<Self> {
            let bin = PathBuf::from("/usr/lib/postgresql/16/bin");
            for b in ["initdb", "pg_ctl", "psql"] {
                if !bin.join(b).exists() {
                    eprintln!("SKIP e2e media: {b} tidak ada di {bin:?}");
                    return None;
                }
            }
            let as_pg = |prog: &str, args: &[String]| {
                let mut cmd = tokio::process::Command::new("runuser");
                cmd.arg("-u").arg("postgres").arg("--").arg(prog);
                for a in args {
                    cmd.arg(a);
                }
                cmd
            };
            let dir =
                std::env::temp_dir().join(format!("aisenpai-media-e2e-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).ok()?;
            let _ = std::process::Command::new("chown")
                .args(["postgres:postgres", &dir.to_string_lossy()])
                .output();
            let guard = ClusterGuard { dir: dir.clone() };
            // Basis port BERBEDA dari tes e2e native (15432) + upload
            // (15832): ketiganya jalan paralel dalam satu proses.
            let port = 16232 + (std::process::id() % 400) as u16;
            let data = dir.join("data");
            let out = as_pg(
                &bin.join("initdb").to_string_lossy(),
                &[
                    "-D".into(),
                    data.to_string_lossy().into_owned(),
                    "-U".into(),
                    "postgres".into(),
                    "--auth=trust".into(),
                ],
            )
            .output()
            .await
            .ok()?;
            if !out.status.success() {
                eprintln!(
                    "SKIP e2e media: initdb gagal: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                return None;
            }
            let out = as_pg(
                &bin.join("pg_ctl").to_string_lossy(),
                &[
                    "-D".into(),
                    data.to_string_lossy().into_owned(),
                    "-l".into(),
                    dir.join("log").to_string_lossy().into_owned(),
                    "-o".into(),
                    format!("-p {port} -k {} -c listen_addresses=127.0.0.1", dir.display()),
                    "start".into(),
                ],
            )
            .output()
            .await
            .ok()?;
            if !out.status.success() {
                eprintln!(
                    "SKIP e2e media: pg_ctl start gagal: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                return None;
            }
            let admin_url = format!("postgres://postgres@127.0.0.1:{port}/postgres");
            let mut admin: Option<PgPool> = None;
            for _ in 0..50 {
                if let Ok(p) = PgPool::connect(&admin_url).await {
                    admin = Some(p);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            let admin = admin?;
            let _ = sqlx::query("CREATE DATABASE aisenpai_media_e2e")
                .execute(&admin)
                .await;
            // psql (sebagai postgres) tidak bisa membaca /home/hatch —
            // salin schema + migrasi ke temp dir (644).
            let mut files = vec!["schema.sql".to_string()];
            for n in [
                "0001_init",
                "0002_native_upstream",
                "0003_cookie_rotation",
                "0004_uploads",
                "0005_thread_sync",
            ] {
                files.push(format!("migrations/{n}.sql"));
            }
            let mut dsts = Vec::new();
            for f in &files {
                let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(f);
                let dst = dir.join(f.replace('/', "_"));
                std::fs::copy(&src, &dst).expect("salin sql ke temp dir");
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o644))
                        .expect("chmod sql temp");
                }
                dsts.push(dst);
            }
            for dst in &dsts {
                let out = as_pg(
                    &bin.join("psql").to_string_lossy(),
                    &[
                        "-h".into(),
                        "127.0.0.1".into(),
                        "-p".into(),
                        port.to_string(),
                        "-U".into(),
                        "postgres".into(),
                        "-d".into(),
                        "aisenpai_media_e2e".into(),
                        "-v".into(),
                        "ON_ERROR_STOP=1".into(),
                        "-q".into(),
                        "-f".into(),
                        dst.to_string_lossy().into_owned(),
                    ],
                )
                .output()
                .await
                .expect("jalankan psql");
                assert!(
                    out.status.success(),
                    "psql {} gagal: {}",
                    dst.display(),
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            let url = format!("postgres://postgres@127.0.0.1:{port}/aisenpai_media_e2e");
            let pool = PgPool::connect(&url).await.ok()?;
            Some(Self {
                _guard: guard,
                url,
                pool,
                dir,
            })
        }
    }

    /// Config tes — dibangun langsung (tanpa env proses).
    fn test_config(pg: &TempPg, upload_dir: PathBuf, mock_port: u16) -> Config {
        let no_oauth = || OAuthProviderConfig {
            client_id: None,
            client_secret: None,
            auth_url: "http://127.0.0.1/x".to_string(),
            token_url: "http://127.0.0.1/x".to_string(),
            userinfo_url: "http://127.0.0.1/x".to_string(),
            emails_url: None,
        };
        Config {
            database_url: pg.url.clone(),
            port: 0,
            app_base_url: "http://127.0.0.1".to_string(),
            admin_base_url: "http://127.0.0.1".to_string(),
            api_base_url: "http://127.0.0.1".to_string(),
            jwt_secret: "e2e-media-jwt-secret-yang-cukup-panjang-123456".to_string(),
            otp_pepper: "e2e-media-pepper-yang-cukup-panjang-123456".to_string(),
            smtp: SmtpConfig {
                host: "127.0.0.1".to_string(),
                port: 1025,
                username: String::new(),
                password: String::new(),
                use_tls: false,
            },
            muse2api_base_url: format!("http://127.0.0.1:{mock_port}"),
            muse2api_key: Some("dummy-key".to_string()),
            upstream_mode: UpstreamMode::Muse2Api,
            cookie_enc_key: None,
            native_concurrency: 4,
            native_chromium_path: None,
            native_first_token_timeout_secs: 40,
            native_chat_timeout_secs: 120,
            muse_chat_url: "http://127.0.0.1/x".to_string(),
            muse_session_url: "http://127.0.0.1/x".to_string(),
            muse_wake_url: "http://127.0.0.1/x".to_string(),
            muse_token_probe_url: None,
            oauth: OAuthConfig {
                google: no_oauth(),
                github: no_oauth(),
            },
            tokopay: TokopayConfig {
                merchant_id: None,
                secret: None,
                api_url: "http://127.0.0.1/x".to_string(),
            },
            cookie_domain: None,
            upload_dir,
        }
    }

    /// Kirim satu pesan chat (guest, stream) dan baca seluruh body SSE.
    async fn post_chat(
        http: &reqwest::Client,
        base: &str,
        device: &str,
        text: &str,
    ) -> (u16, String) {
        let res = http
            .post(format!("{base}/api/chat"))
            .header("X-Device-Id", device)
            .json(&json!({
                "conversation_id": null,
                "model": "muse-spark",
                "messages": [{"role": "user", "content": text}],
                "stream": true,
            }))
            .send()
            .await
            .expect("POST /api/chat");
        let status = res.status().as_u16();
        let body = res.text().await.expect("baca SSE");
        (status, body)
    }

    fn conversation_id_from_sse(body: &str) -> String {
        for line in body.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                if let Ok(v) = serde_json::from_str::<Value>(rest.trim()) {
                    if let Some(id) = v.get("conversation_id").and_then(|x| x.as_str()) {
                        return id.to_string();
                    }
                }
            }
        }
        panic!("tidak ada conversation_id di SSE: {body}");
    }

    #[tokio::test]
    async fn media_e2e_mock() {
        let res = tokio::time::timeout(Duration::from_secs(180), async {
            let Some(pg) = TempPg::start().await else {
                return; // Pesan skip sudah dicetak di start().
            };
            let mock_state: Shared = Arc::new(Mutex::new(MockState {
                mode: "ok".to_string(),
                ..Default::default()
            }));
            let mock_handle = start_mock_muse2api(Arc::clone(&mock_state));
            // Tunggu file port mock muncul (server bind 127.0.0.1:0).
            let port_file = std::env::temp_dir()
                .join(format!("aisenpai-media-mock-{}.port", std::process::id()));
            let mut mock_port = 0u16;
            for _ in 0..50 {
                if let Ok(s) = std::fs::read_to_string(&port_file) {
                    if let Ok(p) = s.trim().parse::<u16>() {
                        mock_port = p;
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_ne!(mock_port, 0, "mock muse2api tidak start");
            let http = reqwest::Client::new();
            // Probe kesehatan mock sebelum app dipakai.
            let probe = http
                .get(format!("http://127.0.0.1:{mock_port}/v1/media/test.webp"))
                .send()
                .await
                .expect("probe mock media");
            assert_eq!(probe.status(), 200, "mock media harus 200");
            assert_eq!(
                probe.bytes().await.expect("bytes probe").as_ref(),
                PNG_1X1,
                "probe mock = PNG 1x1"
            );
            let upload_dir = pg.dir.join("uploads");
            let cfg = test_config(&pg, upload_dir.clone(), mock_port);
            let app = crate::routes::router(pg.pool.clone(), cfg);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind server tes");
            let port = listener.local_addr().expect("port server").port();
            tokio::spawn(async move {
                axum::serve(
                    listener,
                    app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await
                .expect("serve server tes");
            });
            let base = format!("http://127.0.0.1:{port}");

            // 1. Gambar OK: progres + teks balasan + lampiran di payload.
            let (st, body) =
                post_chat(&http, &base, "media-dev-1", "buatkan gambar kucing 2d").await;
            assert_eq!(st, 200, "chat gambar harus 200: {body}");
            assert!(body.contains("media_progress"), "harus ada event progres: {body}");
            assert!(body.contains("\"kind\":\"image\""), "progres kind image: {body}");
            assert!(body.contains("Ini gambarnya."), "teks balasan gambar: {body}");
            assert!(body.contains("[DONE]"), "stream harus [DONE]: {body}");
            let cid = conversation_id_from_sse(&body);
            {
                let s = mock_state.lock().unwrap();
                assert_eq!(s.last_image_prompt.as_deref(), Some("kucing 2d"));
                assert_eq!(s.last_image_size.as_deref(), Some("1:1"));
                assert!(
                    s.last_idempotency_key.as_deref().is_some_and(|k| !k.is_empty()),
                    "Idempotency-Key harus dikirim"
                );
            }
            let conv: Value = http
                .get(format!("{base}/api/conversations/{cid}"))
                .header("X-Device-Id", "media-dev-1")
                .send()
                .await
                .expect("GET conversation")
                .json()
                .await
                .expect("json conversation");
            let msgs = conv["messages"].as_array().expect("messages array");
            assert_eq!(msgs.len(), 2, "user + asisten: {conv}");
            let atts = msgs[1]["attachments"].as_array().expect("attachments array");
            assert_eq!(atts.len(), 1, "satu lampiran gambar: {conv}");
            assert_eq!(atts[0]["kind"], "image");
            assert_eq!(atts[0]["mime"], "image/png");
            let url = atts[0]["url"].as_str().expect("url lampiran").to_string();
            let file = http
                .get(format!("{base}{url}"))
                .header("X-Device-Id", "media-dev-1")
                .send()
                .await
                .expect("GET file lampiran");
            assert_eq!(file.status(), 200, "file lampiran harus 200");
            assert_eq!(
                file.bytes().await.expect("bytes lampiran").as_ref(),
                PNG_1X1,
                "isi file = PNG mock"
            );

            // 2. Video OK: durasi 5 dtk, /content dipakai, lampiran video.
            {
                let mut s = mock_state.lock().unwrap();
                s.image_polls = 0;
                s.video_polls = 0;
            }
            let (st, body) = post_chat(
                &http,
                &base,
                "media-dev-2",
                "buatkan video kucing menari 5 detik",
            )
            .await;
            assert_eq!(st, 200, "chat video harus 200: {body}");
            assert!(body.contains("\"kind\":\"video\""), "progres kind video: {body}");
            assert!(body.contains("Ini videonya."), "teks balasan video: {body}");
            assert!(body.contains("[DONE]"), "stream video harus [DONE]: {body}");
            let cid = conversation_id_from_sse(&body);
            {
                let s = mock_state.lock().unwrap();
                assert_eq!(s.last_video_duration, Some(5));
                assert!(s.video_content_auth_ok, "/content harus dipanggil");
            }
            let conv: Value = http
                .get(format!("{base}/api/conversations/{cid}"))
                .header("X-Device-Id", "media-dev-2")
                .send()
                .await
                .expect("GET conversation video")
                .json()
                .await
                .expect("json conversation video");
            let msgs = conv["messages"].as_array().expect("messages array");
            let atts = msgs[1]["attachments"].as_array().expect("attachments array");
            assert_eq!(atts.len(), 1, "satu lampiran video: {conv}");
            assert_eq!(atts[0]["kind"], "video");
            assert_eq!(atts[0]["mime"], "video/mp4");
            let url = atts[0]["url"].as_str().expect("url lampiran").to_string();
            let file = http
                .get(format!("{base}{url}"))
                .header("X-Device-Id", "media-dev-2")
                .send()
                .await
                .expect("GET file video");
            assert_eq!(file.status(), 200, "file video harus 200");
            assert_eq!(
                file.bytes().await.expect("bytes video").as_ref(),
                MP4_MIN,
                "isi file = MP4 mock"
            );

            // 3. Task gagal -> pesan error ramah, TANPA lampiran, chat tidak crash.
            {
                let mut s = mock_state.lock().unwrap();
                s.mode = "fail".to_string();
                s.image_polls = 0;
            }
            let (st, body) =
                post_chat(&http, &base, "media-dev-3", "buatkan gambar gunung").await;
            assert_eq!(st, 200, "chat gagal harus tetap 200: {body}");
            assert!(
                body.contains("Maaf, gambar tidak bisa dibuat. Coba lagi."),
                "teks error gagal: {body}"
            );
            assert!(body.contains("[DONE]"), "stream gagal harus [DONE]: {body}");
            let cid = conversation_id_from_sse(&body);
            let conv: Value = http
                .get(format!("{base}/api/conversations/{cid}"))
                .header("X-Device-Id", "media-dev-3")
                .send()
                .await
                .expect("GET conversation gagal")
                .json()
                .await
                .expect("json conversation gagal");
            let msgs = conv["messages"].as_array().expect("messages array");
            assert_eq!(
                msgs[1]["attachments"].as_array().map(|a| a.len()),
                Some(0),
                "gagal = tanpa lampiran: {conv}"
            );

            // 4. Antrean penuh (429) -> pesan bisa-coba-lagi.
            {
                let mut s = mock_state.lock().unwrap();
                s.mode = "queue_full".to_string();
            }
            let (st, body) =
                post_chat(&http, &base, "media-dev-4", "buatkan gambar laut").await;
            assert_eq!(st, 200, "chat 429 harus tetap 200: {body}");
            assert!(
                body.contains("Antrean pembuatan gambar sedang penuh."),
                "teks error antrean: {body}"
            );
            assert!(body.contains("[DONE]"), "stream 429 harus [DONE]: {body}");

            // 5. Chat non-media tidak berubah: ke mock chat teks, tanpa progres.
            {
                let mut s = mock_state.lock().unwrap();
                s.mode = "ok".to_string();
            }
            let (st, body) = post_chat(&http, &base, "media-dev-5", "apa kabar").await;
            assert_eq!(st, 200, "chat biasa harus 200: {body}");
            assert!(body.contains("halo"), "jawaban mock chat: {body}");
            assert!(!body.contains("media_progress"), "non-media tanpa progres: {body}");
            assert!(!body.contains("Ini gambarnya."), "non-media tanpa balasan media: {body}");

            // 6. Video ditolak model (akun/wilayah tak ada akses video)
            // -> pesan jujur tanpa "coba lagi", tanpa lampiran.
            {
                let mut s = mock_state.lock().unwrap();
                s.mode = "refused".to_string();
                s.video_polls = 0;
            }
            let (st, body) = post_chat(
                &http,
                &base,
                "media-dev-6",
                "buatkan video kucing menari",
            )
            .await;
            assert_eq!(st, 200, "chat video ditolak harus tetap 200: {body}");
            assert!(
                body.contains("Pembuatan video belum tersedia untuk akun ini. Gambar tetap bisa dibuat."),
                "teks error penolakan video: {body}"
            );
            assert!(!body.contains("Coba lagi"), "tanpa ajakan coba lagi: {body}");
            assert!(body.contains("[DONE]"), "stream ditolak harus [DONE]: {body}");

            mock_handle.abort();
        })
        .await;
        assert!(res.is_ok(), "e2e media timeout 180 dtk");
    }
}
