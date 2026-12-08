// Client native ke muse.ai (Modul 10 Fase 2, §9.2 desain).
// Mengorkestrasi: resolve pin/assignment (§5) -> kunci mutex cookie +
// semaphore -> session probe (bila basi) -> browser CDP -> SSE.
//
// Bentuk SSE yang dihasilkan SAMA seperti muse2api (§1.7): delta role
// dulu, lalu delta content, lalu finish_reason "stop", lalu [DONE];
// error di tengah stream menjadi SSE {"error": {...}}.
// Error SEBELUM stream dimulai (tidak ada cookie sehat sama sekali)
// dikembalikan sebagai Err -> route membalas HTTP error (429/502/503).
// Error sesudah stream dimulai (kuota di tengah jawaban, timeout)
// dikirim sebagai SSE error + stream ditutup — web client lalu fallback
// ke non-stream (perilaku streamChat yang sudah ada).
//
// KEAMANAN: header cookie didekripsi dari DB di memori saja (cookie_crypto
// + COOKIE_ENC_KEY); nilai cookie TIDAK PERNAH ditulis ke log, respons
// API, atau audit detail.

use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::Stream;
use futures_util::StreamExt as _;
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::config::Config;
use crate::models::cookies;
use crate::services::cookie_crypto;
use crate::services::guest as guest_svc;
use crate::services::upstream::{chunk_content, ChatContext, UpstreamError, UpstreamMessage};

use super::browser::{run_browser_chat, BrowserEvent, BrowserOutcome, DownloadedImage};
use super::pool::{self, NativePool};
use super::prompt::fold_prompt;
use super::session::probe_session;

/// Session probe dianggap basi bila terakhir dicek > 10 menit lalu
/// (§9.2 langkah 3 — meniru cache pembaruan muse2api).
const SESSION_PROBE_STALE_SECS: i64 = 600;

/// Hasil uji chat admin (POST /api/admin/cookies/{id}/test-chat).
#[derive(Debug, Clone)]
pub struct TestChatResult {
    pub ok: bool,
    pub first_token_ms: Option<u64>,
    pub snippet: String,
    pub detail: Option<String>,
}

/// Rencana chat: cookie awal + konteks pemanggil.
#[derive(Debug, Clone)]
struct ChatPlan {
    user_id: Option<Uuid>,
    role: String,
    conversation_id: Option<Uuid>,
    start_cookie: Uuid,
    /// Id thread muse.ai tersimpan conversation ini (D14). None =
    /// belum ada (thread baru) atau /v1 stateless.
    thread_id: Option<String>,
    /// Id unik per request (kunci gambar balasan, lihat upstream.rs).
    attempt_id: Uuid,
    /// Device tamu (pemilik upload gambar balasan bila tamu).
    guest_device_id: Option<String>,
}

/// Client native (satu instance per proses server).
#[derive(Debug, Clone)]
pub struct NativeClient {
    pool: PgPool,
    config: Arc<Config>,
    native_pool: Arc<NativePool>,
    /// Gambar balasan asisten yang sudah disimpan sebagai upload,
    /// per attempt (D14). Route mengambil + mengaitkannya ke pesan
    /// asisten sesudah menyimpan pesan. Entri ditulis drive_chat saat
    /// Done (atau penanda kosong saat attempt selesai tanpa gambar) —
    /// take_assistant_images menghapusnya saat diambil, jadi tidak
    /// menumpuk. Hanya attempt /api/chat (ada conversation) yang
    /// dilacak; /v1 tidak (tidak ada pesan untuk dikaitkan).
    image_uploads: Arc<tokio::sync::Mutex<std::collections::HashMap<Uuid, Vec<Uuid>>>>,
    /// Id thread muse.ai yang dipakai attempt ini (D14 + ephemeral):
    /// ditulis drive_chat saat Done (atau penanda None bila tidak ada
    /// thread). Route mengambilnya untuk dikembalikan ke CLIENT
    /// (tamu ephemeral memegang thread-nya sendiri) — TIDAK PERNAH
    /// ditulis ke DB untuk tamu. Pola sama seperti image_uploads.
    thread_ids: Arc<tokio::sync::Mutex<std::collections::HashMap<Uuid, Option<String>>>>,
}

impl NativeClient {
    pub fn new(pool: PgPool, config: Arc<Config>) -> Self {
        let native_pool = Arc::new(NativePool::new(config.native_concurrency));
        Self {
            pool,
            config,
            native_pool,
            image_uploads: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            thread_ids: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    /// Ambil id upload gambar balasan satu attempt (D14). Dipanggil
    /// route sesudah menyimpan pesan asisten. Menunggu maks ~2 dtk
    /// bila entri belum ada (menutup balapan saat client putus di
    /// tengah stream — drive_chat mungkin masih menyimpan gambar).
    /// Entri dihapus saat diambil (satu attempt = satu pesan).
    pub async fn take_assistant_images(&self, attempt_id: Uuid) -> Vec<Uuid> {
        for _ in 0..20 {
            {
                let mut map = self.image_uploads.lock().await;
                if let Some(ids) = map.remove(&attempt_id) {
                    return ids;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        Vec::new()
    }

    /// Ambil id thread muse.ai satu attempt (ephemeral). Dipanggil
    /// route sesudah chat selesai, untuk dikembalikan ke client tamu
    /// (client yang memegang thread-nya). None = attempt ini tidak
    /// memakai thread (mode muse2api / thread gagal terbentuk).
    /// Pola tunggu sama seperti take_assistant_images (maks ~2 dtk).
    pub async fn take_thread_id(&self, attempt_id: Uuid) -> Option<String> {
        for _ in 0..20 {
            {
                let mut map = self.thread_ids.lock().await;
                if let Some(tid) = map.remove(&attempt_id) {
                    return tid;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        None
    }

    /// Tentukan cookie awal untuk satu request chat (§5.2).
    /// - Conversation ada + pin tersimpan -> pin itu.
    /// - Conversation baru -> pilih pin + SIMPAN pin-nya.
    /// - /v1 (tanpa conversation) -> pilih cookie, tanpa menyimpan pin.
    /// Err(NoCookie) bila tidak ada cookie sehat sama sekali.
    async fn resolve_plan(&self, ctx: &ChatContext) -> Result<ChatPlan, UpstreamError> {
        let no_cookie = || {
            UpstreamError::NoCookie(
                "Layanan AI belum tersedia, admin sedang menyiapkan sesi".to_string(),
            )
        };
        match ctx.conversation_id {
            Some(cid) => {
                let pin = cookies::get_conversation_pin(&self.pool, cid)
                    .await
                    .map_err(|e| UpstreamError::Browser(format!("gagal membaca pin: {e}")))?;
                // Thread tersimpan (D14) — dibaca di sini supaya satu
                // tempat dengan pin; None = thread baru.
                let thread_id = crate::models::get_conversation_thread_id(&self.pool, cid)
                    .await
                    .map_err(|e| {
                        UpstreamError::Browser(format!("gagal membaca thread: {e}"))
                    })?;
                let start = match pin {
                    Some(p) => p,
                    None => {
                        let picked = pool::pick_pin_for_new_conversation(
                            &self.pool,
                            ctx.user_id,
                            &ctx.role,
                        )
                        .await
                        .map_err(|e| UpstreamError::Browser(format!("gagal memilih cookie: {e}")))?
                        .ok_or_else(no_cookie)?;
                        cookies::set_conversation_pin(&self.pool, cid, picked)
                            .await
                            .map_err(|e| UpstreamError::Browser(format!("gagal menyimpan pin: {e}")))?;
                        picked
                    }
                };
                Ok(ChatPlan {
                    user_id: ctx.user_id,
                    role: ctx.role.clone(),
                    conversation_id: Some(cid),
                    start_cookie: start,
                    thread_id,
                    attempt_id: ctx.attempt_id,
                    guest_device_id: ctx.guest_device_id.clone(),
                })
            }
            None => {
                // Tamu EPHEMERAL (migrasi 0006): tidak ada conversation
                // di DB — pin TIDAK dibaca/ditulis, thread TIDAK
                // dibaca/ditulis dari DB. Cookie dipilih seperti tamu
                // biasa (unassigned sehat dulu, lalu cookie is_guest),
                // thread awal dari CLIENT (bila ia memegangnya).
                if ctx.ephemeral {
                    let picked = pool::pick_pin_for_new_conversation(
                        &self.pool,
                        None,
                        "guest",
                    )
                    .await
                    .map_err(|e| UpstreamError::Browser(format!("gagal memilih cookie: {e}")))?
                    .ok_or_else(no_cookie)?;
                    return Ok(ChatPlan {
                        user_id: None,
                        role: ctx.role.clone(),
                        conversation_id: None,
                        start_cookie: picked,
                        thread_id: ctx.client_thread_id.clone(),
                        attempt_id: ctx.attempt_id,
                        guest_device_id: ctx.guest_device_id.clone(),
                    });
                }
                let picked = pool::pick_pin_for_new_conversation(&self.pool, ctx.user_id, &ctx.role)
                    .await
                    .map_err(|e| UpstreamError::Browser(format!("gagal memilih cookie: {e}")))?
                    .ok_or_else(no_cookie)?;
                Ok(ChatPlan {
                    user_id: ctx.user_id,
                    role: ctx.role.clone(),
                    conversation_id: None,
                    start_cookie: picked,
                    thread_id: None,
                    attempt_id: ctx.attempt_id,
                    guest_device_id: ctx.guest_device_id.clone(),
                })
            }
        }
    }

    /// Stream SSE (baris `data: ...`) untuk satu request chat.
    /// Setup murah (resolve pin) jalan sinkron di sini — gagal di sini
    /// berarti HTTP error langsung. Browser + polling jalan di task latar.
    pub async fn chat_stream(
        &self,
        messages: &[UpstreamMessage],
        ctx: &ChatContext,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Bytes, UpstreamError>> + Send>>, UpstreamError>
    {
        let plan = self.resolve_plan(ctx).await?;
        // Prompt (D14): thread tersimpan -> kirim HANYA turn user baru
        // verbatim (thread sudah menyimpan histori; melipat lagi =
        // histori terlihat dua kali, §1.5). Thread baru -> lipatan lama.
        let (prompt_new, prompt_continue) = match &plan.thread_id {
            Some(_) => {
                let last_user = messages
                    .iter()
                    .rev()
                    .find(|m| m.role == "user")
                    .map(|m| m.content.clone());
                (fold_prompt(messages), last_user)
            }
            None => (fold_prompt(messages), None),
        };
        let (tx, rx) = mpsc::channel::<String>(64);
        let this = self.clone();
        tokio::spawn(async move {
            this.drive_chat(plan, prompt_new, prompt_continue, tx).await;
        });
        let stream = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv()
                .await
                .map(|item| (Ok::<Bytes, UpstreamError>(Bytes::from(item)), rx))
        });
        Ok(Box::pin(stream))
    }

    /// Chat non-stream: jalankan stream yang sama, rangkai jawabannya,
    /// kembalikan JSON chat.completion ala OpenAI (usage 0 — estimasi
    /// dihitung route, sama seperti path muse2api).
    pub async fn chat_once(
        &self,
        messages: &[UpstreamMessage],
        ctx: &ChatContext,
    ) -> Result<Value, UpstreamError> {
        let mut stream = self.chat_stream(messages, ctx).await?;
        let mut full = String::new();
        let mut buffer = String::new();
        while let Some(item) = stream.next().await {
            let bytes = item?;
            let text = String::from_utf8_lossy(&bytes);
            buffer.push_str(&text);
            while let Some(pos) = buffer.find('\n') {
                let line: String = buffer.drain(..=pos).collect();
                let line = line.trim_end().to_string();
                if line.is_empty() {
                    continue;
                }
                let Some(payload) = line.strip_prefix("data:").map(|s| s.trim_start()) else {
                    continue;
                };
                if payload == "[DONE]" {
                    break;
                }
                if let Ok(value) = serde_json::from_str::<Value>(payload) {
                    if let Some(err) = value.get("error") {
                        let t = err
                            .get("type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("server_error");
                        let m = err
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("upstream gagal")
                            .to_string();
                        return Err(match t {
                            "quota_exceeded" => UpstreamError::QuotaExhausted(m),
                            "session_dead" => UpstreamError::SessionDead(m),
                            "timeout" => UpstreamError::Timeout(m),
                            _ => UpstreamError::Browser(m),
                        });
                    }
                }
                if let Some(content) = chunk_content(&line) {
                    full.push_str(&content);
                }
            }
        }
        Ok(serde_json::json!({
            "id": format!("chatcmpl-{}", Uuid::new_v4()),
            "object": "chat.completion",
            "created": chrono::Utc::now().timestamp(),
            "model": "muse-spark",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": full},
                "finish_reason": "stop",
            }],
            "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0},
        }))
    }

    /// Uji chat penuh untuk satu cookie (endpoint admin test-chat, §7):
    /// kirim prompt "ping", tunggu token pertama, maks 60 dtk.
    pub async fn test_chat(
        &self,
        cookie_id: Uuid,
        prompt: &str,
    ) -> Result<TestChatResult, UpstreamError> {
        let key = self.config.cookie_enc_key.ok_or_else(|| {
            UpstreamError::Browser(
                "COOKIE_ENC_KEY belum dikonfigurasi di server".to_string(),
            )
        })?;
        let Some((ciphertext, nonce)) = cookies::get_cookie_ciphertext(&self.pool, cookie_id).await
        else {
            return Err(UpstreamError::NoCookie(
                "cookie tidak ditemukan".to_string(),
            ));
        };
        let header = decrypt_header(&key, &ciphertext, &nonce)?;
        let _lock = self
            .native_pool
            .lock_cookie(cookie_id)
            .await
            .map_err(UpstreamError::Busy)?;
        let _permit = self
            .native_pool
            .semaphore()
            .acquire_owned()
            .await
            .map_err(|_| UpstreamError::Busy("semaphore native ditutup".to_string()))?;
        // Config uji: timeout absolut 60 dtk (bukan 300 dtk).
        let mut test_cfg = (*self.config).clone();
        test_cfg.native_chat_timeout_secs = 60;
        let (btx, mut brx) = mpsc::channel::<BrowserEvent>(64);
        let page_url = test_cfg.muse_chat_url.clone();
        let header_clone = header.clone();
        let prompt_owned = prompt.to_string();
        let handle = tokio::spawn(async move {
            let req = super::browser::BrowserChatRequest {
                prompt_new: &prompt_owned,
                prompt_continue: None,
                stored_thread_id: None,
                page_url: &page_url,
                // Uji chat tidak punya conversation untuk dikaitkan.
                capture_images: false,
            };
            run_browser_chat(&test_cfg, &header_clone, &req, btx).await
        });
        // Kuras channel (delta tidak dipakai di sini — snippet diambil
        // dari full_text hasil akhir).
        while let Some(_ev) = brx.recv().await {}
        let outcome = handle
            .await
            .map_err(|e| UpstreamError::Browser(format!("task browser gagal: {e}")))?;
        let result = outcome?;
        let snippet: String = result.full_text.chars().take(200).collect();
        Ok(TestChatResult {
            ok: result.first_token_ms.is_some() && result.outcome == BrowserOutcome::Done,
            first_token_ms: result.first_token_ms,
            snippet,
            detail: match result.outcome {
                BrowserOutcome::Done => None,
                BrowserOutcome::QuotaBeforeYield | BrowserOutcome::QuotaMidStream => {
                    Some("kuota akun upstream habis".to_string())
                }
                BrowserOutcome::SessionDead => Some("sesi mati (login gagal di browser)".to_string()),
                BrowserOutcome::PageNotReady => {
                    Some("halaman muse.ai belum siap (timeout hidrasi)".to_string())
                }
                BrowserOutcome::Onboarding => {
                    Some("akun upstream meminta nama panggilan (onboarding)".to_string())
                }
                BrowserOutcome::Timeout => {
                    Some("token pertama tidak datang dalam batas waktu".to_string())
                }
            },
        })
    }

    /// Mesin utama: kirim baris SSE ke `tx` (role delta -> delta content
    /// -> finish/[DONE], atau SSE error). Fallback berurutan di dalam set
    /// bila cookie pin habis/mati SEBELUM ada chunk yang di-yield (§5.2).
    /// Pembungkus ini menandai attempt selesai (penanda kosong bila
    /// inner tidak menyimpan gambar) supaya `take_assistant_images`
    /// tidak menunggu sia-sia — hanya untuk /api/chat (ada conversation).
    async fn drive_chat(
        &self,
        plan: ChatPlan,
        prompt_new: String,
        prompt_continue: Option<String>,
        tx: mpsc::Sender<String>,
    ) {
        let attempt_id = plan.attempt_id;
        let has_conversation = plan.conversation_id.is_some();
        // Hanya tamu ephemeral yang butuh thread-nya dikembalikan
        // (route non-stream mengambilnya lewat take_thread_id; stream
        // sudah dikirim sebagai event `thread` di dalam inner). Untuk
        // attempt lain entri thread dibersihkan supaya map tidak
        // menumpuk seumur proses.
        let needs_thread = plan.user_id.is_none() && !has_conversation;
        self.drive_chat_inner(plan, prompt_new, prompt_continue, tx)
            .await;
        if has_conversation {
            let mut map = self.image_uploads.lock().await;
            map.entry(attempt_id).or_insert_with(Vec::new);
        }
        // Penanda thread (bila inner tidak menulisnya — mis. gagal
        // sebelum Done): supaya take_thread_id tidak menunggu sia-sia.
        // Nilai None berarti "tidak ada thread".
        let mut tmap = self.thread_ids.lock().await;
        if needs_thread {
            tmap.entry(attempt_id).or_insert(None);
        } else {
            tmap.remove(&attempt_id);
        }
    }

    /// Tulis satu baris log upstream (migrasi 0010, best-effort):
    /// prompt yang benar-benar dikirim + respons + outcome attempt ini.
    /// Gagal tulis = warn saja, chat tetap jalan (log ini pelengkap
    /// diagnosis, bukan inti). Tamu ephemeral ikut tercatat (tanpa
    /// conversation_id) — ini log operasional admin, bukan penyimpanan
    /// konten tamu.
    #[allow(clippy::too_many_arguments)]
    async fn log_upstream_attempt(
        &self,
        plan: &ChatPlan,
        cookie_id: Uuid,
        thread_id: Option<&str>,
        prompt_sent: &str,
        response_text: &str,
        outcome: &str,
        first_token_ms: Option<i64>,
        duration_ms: i64,
    ) {
        if let Err(e) = crate::models::upstream_logs::insert_upstream_chat_log(
            &self.pool,
            plan.conversation_id,
            plan.user_id,
            Some(cookie_id),
            thread_id,
            prompt_sent,
            response_text,
            outcome,
            first_token_ms,
            Some(duration_ms),
        )
        .await
        {
            tracing::warn!("upstream log: gagal mencatat attempt {outcome}: {e}");
        }
    }

    /// Isi mesin utama (lihat drive_chat).
    async fn drive_chat_inner(
        &self,
        plan: ChatPlan,
        prompt_new: String,
        prompt_continue: Option<String>,
        tx: mpsc::Sender<String>,
    ) {
        let _ = tx.send(sse_role_line()).await;
        let mut current = plan.start_cookie;
        let mut tried: Vec<Uuid> = Vec::new();
        let mut last_failure: Option<UpstreamError> = None;
        // D3(b): probe pra-chat dipaksa jalan bila percobaan browser
        // sebelumnya berakhir SessionDead/Timeout/PageNotReady — bukan
        // hanya bila last_checked_at basi >10 mnt (health check tiap
        // 15 mnt sering membuat probe tidak jalan sebelum chat).
        let mut force_probe = false;
        // Id thread yang dipakai attempt ini (D14): mulai dari yang
        // tersimpan, diperbarui saat browser melaporkan id baru
        // (redirect / thread baru terbentuk) — attempt fallback
        // (cookie berikutnya) memakai id TERBARU, bukan yang lama.
        let mut live_thread_id = plan.thread_id.clone();
        // P3: id thread yang sudah ada di URL SEBELUM kirim (browser
        // mendarat di thread lama akun) — dicatat terpisah supaya
        // thread akhir tidak dikunci bila ia ternyata id pra-kirim
        // yang diabaikan (bukan thread baru yang terbentuk).
        let mut pre_send_thread_id: Option<String> = None;

        loop {
            // Cookie yang sudah ditandai tidak aktif (oleh health check /
            // percobaan sebelumnya) langsung dilewati — tanpa browser.
            let meta = pool::get_cookie_meta(&self.pool, current).await;
            let Some(meta) = meta else {
                last_failure = Some(UpstreamError::NoCookie(
                    "cookie tidak ditemukan".to_string(),
                ));
                match self.advance(&plan, current, &mut tried).await
                {
                    Some(next) => {
                        current = next;
                        continue;
                    }
                    None => break,
                }
            };
            if meta.status != "active" {
                last_failure = Some(UpstreamError::SessionDead(format!(
                    "cookie {} status {}",
                    meta.label, meta.status
                )));
                match self.advance(&plan, current, &mut tried).await
                {
                    Some(next) => {
                        current = next;
                        continue;
                    }
                    None => break,
                }
            }

            // Kunci mutex cookie (antre max 60 dtk) + semaphore global.
            let lock = match self.native_pool.lock_cookie(current).await {
                Ok(g) => g,
                Err(e) => {
                    let _ = tx
                        .send(sse_error_line("server_error", "upstream sibuk, coba lagi"))
                        .await;
                    tracing::warn!("native chat: {e}");
                    return;
                }
            };
            let permit = match self.native_pool.semaphore().acquire_owned().await {
                Ok(p) => p,
                Err(_) => {
                    let _ = tx
                        .send(sse_error_line("server_error", "upstream sibuk, coba lagi"))
                        .await;
                    return;
                }
            };

            // Dekripsi header (di memori saja).
            let key = match self.config.cookie_enc_key {
                Some(k) => k,
                None => {
                    let _ = tx
                        .send(sse_error_line(
                            "server_error",
                            "COOKIE_ENC_KEY belum dikonfigurasi di server",
                        ))
                        .await;
                    return;
                }
            };
            let header = match cookies::get_cookie_ciphertext(&self.pool, current).await {
                Some((ct, nonce)) => match decrypt_header(&key, &ct, &nonce) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = tx.send(sse_error_line("server_error", &e.to_string())).await;
                        return;
                    }
                },
                None => {
                    let _ = tx
                        .send(sse_error_line("server_error", "cookie tidak ditemukan"))
                        .await;
                    return;
                }
            };

            // Session probe bila basi (>10 menit sejak cek terakhir)
            // ATAU dipaksa (D3b — percobaan browser sebelumnya gagal).
            let stale = meta
                .last_checked_at
                .map(|t| chrono::Utc::now() - t > chrono::Duration::seconds(SESSION_PROBE_STALE_SECS))
                .unwrap_or(true)
                || force_probe;
            force_probe = false;
            if stale {
                let client = reqwest::Client::new();
                let probe = probe_session(
                    &client,
                    &self.config.muse_session_url,
                    &self.config.muse_wake_url,
                    &header,
                )
                .await;
                if probe.alive {
                    // D3(b): probe hidup ikut menyegarkan
                    // last_checked_at (dulu probe pra-chat yang hidup
                    // tidak menulis apa pun, jadi probe yang sama
                    // terulang di chat berikutnya) + menerapkan wake
                    // (D3a — probe_session sudah wake bila perlu).
                    let _ = cookies::update_cookie_health(
                        &self.pool,
                        current,
                        Some("active"),
                        None,
                        probe.rotation_noted,
                    )
                    .await;
                } else {
                    let (status, _) = if probe.http_status == Some(401) {
                        ("dead", "sesi mati (401 dari muse.ai)")
                    } else if probe.http_status == Some(403)
                        || (probe.http_status == Some(200) && probe.error.is_some())
                    {
                        ("blocked", "akses ditolak muse.ai")
                    } else {
                        ("", "")
                    };
                    if !status.is_empty() {
                        let _ = cookies::update_cookie_health(
                            &self.pool,
                            current,
                            Some(status),
                            probe.error.as_deref(),
                            probe.rotation_noted,
                        )
                        .await;
                        last_failure = Some(UpstreamError::SessionDead(
                            probe.error.unwrap_or_else(|| "sesi mati".to_string()),
                        ));
                    }
                    // Bila probe gagal karena jaringan (http_status None),
                    // JANGAN tandai mati — lanjut ke browser, login wall
                    // yang akan memutuskan.
                    if probe.http_status.is_some() {
                        drop(permit);
                        drop(lock);
                        match self.advance(&plan, current, &mut tried).await {
                            Some(next) => {
                                current = next;
                                continue;
                            }
                            None => break,
                        }
                    }
                }
            }

            // Q5: langkah penentu attempt ini untuk diagnosis.
            tracing::info!(
                "native chat: attempt conversation={:?} cookie={} thread={:?}",
                plan.conversation_id,
                meta.label,
                live_thread_id
            );

            // Jalankan browser (deltas mengalir lewat channel).
            let (btx, mut brx) = mpsc::channel::<BrowserEvent>(64);
            let cfg = Arc::clone(&self.config);
            // URL attempt ini (D14): thread tersimpan/lanjutan, atau
            // /thread/new bila belum ada.
            let page_url = match &live_thread_id {
                Some(tid) => super::browser::thread_url_for(&cfg.muse_chat_url, tid),
                None => cfg.muse_chat_url.clone(),
            };
            let header_clone = header.clone();
            let prompt_new_clone = prompt_new.clone();
            let prompt_continue_clone = prompt_continue.clone();
            let stored_thread_clone = live_thread_id.clone();
            let capture_images = plan.conversation_id.is_some();
            // Log upstream (migrasi 0010): jam mulai attempt + thread
            // yang dipakai saat kirim (untuk menentukan prompt yang
            // benar-benar dikirim: prompt_continue vs prompt_new).
            let attempt_started = std::time::Instant::now();
            let stored_at_send = live_thread_id.clone();
            let handle = tokio::spawn(async move {
                let req = super::browser::BrowserChatRequest {
                    prompt_new: &prompt_new_clone,
                    prompt_continue: prompt_continue_clone.as_deref(),
                    stored_thread_id: stored_thread_clone.as_deref(),
                    page_url: &page_url,
                    capture_images,
                };
                run_browser_chat(&cfg, &header_clone, &req, btx).await
            });
            let mut yielded_any = false;
            while let Some(ev) = brx.recv().await {
                match ev {
                    BrowserEvent::Delta(d) => {
                        yielded_any = true;
                        if tx.send(sse_content_line(&d)).await.is_err() {
                            break;
                        }
                    }
                    BrowserEvent::Error { error_type, message } => {
                        let _ = tx.send(sse_error_line(&error_type, &message)).await;
                    }
                    // Browser mendarat di thread (D14): kunci segera ke
                    // conversation + pakai untuk attempt berikutnya.
                    // P3: id pra-kirim (sudah ada di URL SEBELUM prompt
                    // dikirim) hanya boleh dikunci bila ia melanjutkan
                    // thread tersimpan conversation ini (continuing).
                    // Id pra-kirim lain = pendaratan salah (browser
                    // mendarat di thread lama akun) — JANGAN jadikan
                    // thread attempt ini dan JANGAN simpan ke DB; id
                    // yang muncul sesudah kirim (thread baru terbentuk)
                    // selalu boleh dipakai.
                    BrowserEvent::ThreadResolved { id: tid, pre_send } => {
                        if pre_send {
                            pre_send_thread_id = Some(tid.clone());
                        }
                        if should_save_thread(pre_send, plan.thread_id.as_deref() == Some(tid.as_str()))
                        {
                            if live_thread_id.as_deref() != Some(tid.as_str()) {
                                live_thread_id = Some(tid.clone());
                                if let Some(cid) = plan.conversation_id {
                                    let _ = crate::models::set_conversation_thread_id(
                                        &self.pool, cid, &tid,
                                    )
                                    .await;
                                }
                            }
                        } else {
                            tracing::warn!(
                                "native chat: browser mendarat di thread {tid} sebelum kirim (bukan thread tersimpan) — diabaikan, tidak dikunci ke conversation (P3)"
                            );
                        }
                    }
                }
            }
            let outcome = handle
                .await
                .map_err(|e| UpstreamError::Browser(format!("task browser gagal: {e}")));
            // Lepas kunci + semaphore SEBELUM lanjut (drop eksplisit).
            drop(permit);
            drop(lock);

            // Prompt yang BENAR-BENAR dikirim (log upstream, migrasi
            // 0010): browser memakai prompt_continue hanya bila ia
            // melanjutkan thread tersimpan (thread yang dikirim ==
            // thread yang dilaporkan pra-kirim); bila tidak, prompt_new.
            // Dihitung di sini supaya ketiga cabang hasil di bawah
            // (sukses + dua error) memakai nilai yang sama.
            let continuing = matches!(
                (&stored_at_send, &pre_send_thread_id),
                (Some(s), Some(p)) if s == p
            );
            let prompt_sent: &str = if continuing {
                prompt_continue.as_deref().unwrap_or(&prompt_new)
            } else {
                &prompt_new
            };
            let attempt_ms = attempt_started.elapsed().as_millis() as i64;

            let result = match outcome {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    // Attempt selesai sebagai error browser — tetap
                    // dicatat (outcome "error", respons = pesan error).
                    self.log_upstream_attempt(
                        &plan,
                        current,
                        live_thread_id.as_deref(),
                        prompt_sent,
                        &e.to_string(),
                        "error",
                        None,
                        attempt_ms,
                    )
                    .await;
                    let _ = tx
                        .send(sse_error_line("server_error", &e.to_string()))
                        .await;
                    return;
                }
                Err(e) => {
                    self.log_upstream_attempt(
                        &plan,
                        current,
                        live_thread_id.as_deref(),
                        prompt_sent,
                        &format!("task browser gagal: {e}"),
                        "error",
                        None,
                        attempt_ms,
                    )
                    .await;
                    let _ = tx.send(sse_error_line("server_error", &e.to_string())).await;
                    return;
                }
            };

            // Q5: hasil attempt untuk diagnosis (cookie + outcome).
            tracing::info!(
                "native chat: attempt cookie {} outcome {:?} thread={:?}",
                meta.label,
                result.outcome,
                result.thread_id
            );

            // Log upstream (migrasi 0010): satu baris per attempt yang
            // selesai — prompt yang dikirim + respons + outcome.
            // Best-effort (gagal tulis hanya warn, lihat helper).
            self.log_upstream_attempt(
                &plan,
                current,
                result.thread_id.as_deref(),
                prompt_sent,
                &result.full_text,
                outcome_as_str(&result.outcome),
                result.first_token_ms.map(|v| v as i64),
                attempt_ms,
            )
            .await;

            match result.outcome {
                BrowserOutcome::Done => {
                    let _ = cookies::touch_cookie_usage(&self.pool, current).await;
                    // Jejak pemakaian login (migrasi 0008): user LOGIN
                    // yang chat lewat cookie ini — untuk seksi "pernah
                    // terhubung" di admin. Tercakup: /api/chat (ada
                    // conversation) DAN /v1 tanpa conversation (API key
                    // — user_id pemilik key) DAN admin. Tamu TIDAK
                    // masuk sini (jejak tamu = record_guest_seen di
                    // bawah). Gagal catat = log saja, chat tetap
                    // berhasil. Mode muse2api tidak lewat sini sama
                    // sekali (tidak memakai cookie).
                    if let Some(uid) = plan.user_id {
                        if let Err(e) = cookies::record_cookie_user_usage(
                            &self.pool, current, uid,
                        )
                        .await
                        {
                            tracing::warn!(
                                "cookie user usage: gagal mencatat pemakaian cookie {current} oleh {uid}: {e}"
                            );
                        }
                    }
                    // Id thread akhir (D14): /thread/new baru mendapat
                    // id sesudah pesan terkirim — kunci sekarang bila
                    // belum tercatat lewat event (atau berbeda).
                    // (Tidak perlu memperbarui live_thread_id: Done
                    // langsung return, tidak ada attempt berikutnya.)
                    // Tamu EPHEMERAL: thread TIDAK ditulis ke DB —
                    // dicatat di memori (take_thread_id) + dikirim ke
                    // client lewat event SSE `thread`, supaya client
                    // yang memegangnya untuk turn berikutnya.
                    let final_thread_id = result
                        .thread_id
                        .clone()
                        .or_else(|| live_thread_id.clone());
                    if let Some(tid) = &final_thread_id {
                        // P3: thread akhir hanya dikunci bila ia
                        // melanjutkan thread tersimpan ATAU terbentuk
                        // sesudah kirim. Id pra-kirim yang diabaikan di
                        // atas (pendaratan salah) tidak boleh dikunci
                        // lewat jalur ini juga, tidak boleh diserahkan
                        // ke client tamu (take_thread_id / event
                        // `thread`), dan tidak boleh masuk tmap —
                        // wrapper drive_chat menandai attempt ini None.
                        let trusted = is_trusted_final_thread(
                            tid,
                            plan.thread_id.as_deref(),
                            pre_send_thread_id.as_deref(),
                        );
                        if !trusted {
                            tracing::warn!(
                                "native chat: thread akhir {tid} adalah id pra-kirim yang diabaikan — tidak dikunci ke conversation (P3)"
                            );
                        } else {
                            if live_thread_id.as_deref() != Some(tid.as_str()) {
                                if let Some(cid) = plan.conversation_id {
                                    let _ = crate::models::set_conversation_thread_id(
                                        &self.pool, cid, tid,
                                    )
                                    .await;
                                }
                            }
                            {
                                let mut tmap = self.thread_ids.lock().await;
                                tmap.insert(plan.attempt_id, Some(tid.clone()));
                            }
                            if plan.conversation_id.is_none() && plan.user_id.is_none() {
                                let _ = tx.send(sse_thread_line(tid)).await;
                            }
                        }
                    }
                    // Jejak anonim tamu (migrasi 0006): SATU baris
                    // cookie_guest_seen per (cookie, hash device) —
                    // tanpa isi. Gagal catat = log saja, chat tetap
                    // berhasil (jejak ini pelengkap, bukan inti).
                    if plan.user_id.is_none() {
                        if let Some(device) = &plan.guest_device_id {
                            let hash = guest_svc::hash_device(device);
                            if let Err(e) = cookies::record_guest_seen(
                                &self.pool, current, &hash,
                            )
                            .await
                            {
                                tracing::warn!(
                                    "guest seen: gagal mencatat pemakaian cookie {current}: {e}"
                                );
                            }
                        }
                    }
                    // Gambar balasan (D14): simpan sebagai upload milik
                    // pemanggil chat ini; route mengaitkannya ke pesan
                    // asisten sesudah pesan disimpan.
                    if plan.conversation_id.is_some() && !result.images.is_empty() {
                        let ids = self.save_result_images(&plan, &result.images).await;
                        if !ids.is_empty() {
                            let mut map = self.image_uploads.lock().await;
                            map.insert(plan.attempt_id, ids);
                        }
                    }
                    let _ = tx.send(sse_finish_line()).await;
                    let _ = tx.send(sse_done_line()).await;
                    return;
                }
                BrowserOutcome::QuotaBeforeYield => {
                    let _ = cookies::update_cookie_health(
                        &self.pool,
                        current,
                        Some("rate_limited"),
                        Some("kuota akun upstream habis"),
                        false,
                    )
                    .await;
                    last_failure = Some(UpstreamError::QuotaExhausted(
                        "Kuota akun upstream habis.".to_string(),
                    ));
                    match self.advance(&plan, current, &mut tried).await {
                        Some(next) => {
                            current = next;
                            continue;
                        }
                        None => break,
                    }
                }
                BrowserOutcome::QuotaMidStream => {
                    // Error SSE sudah dikirim browser; pin dimajukan untuk
                    // request BERIKUTNYA (§5.2 langkah 3).
                    let _ = cookies::update_cookie_health(
                        &self.pool,
                        current,
                        Some("rate_limited"),
                        Some("kuota akun upstream habis"),
                        false,
                    )
                    .await;
                    self.advance_pin_only(&plan, current).await;
                    return;
                }
                BrowserOutcome::SessionDead => {
                    let _ = cookies::update_cookie_health(
                        &self.pool,
                        current,
                        Some("dead"),
                        Some("sesi mati (login gagal di browser)"),
                        false,
                    )
                    .await;
                    last_failure = Some(UpstreamError::SessionDead(
                        "Sesi upstream mati.".to_string(),
                    ));
                    // D3(b): percobaan berikutnya dipaksa probe dulu.
                    force_probe = true;
                    if !yielded_any {
                        match self.advance(&plan, current, &mut tried).await {
                            Some(next) => {
                                current = next;
                                continue;
                            }
                            None => break,
                        }
                    }
                    let _ = tx
                        .send(sse_error_line("session_dead", "Sesi upstream mati."))
                        .await;
                    self.advance_pin_only(&plan, current).await;
                    return;
                }
                BrowserOutcome::PageNotReady => {
                    // D1: halaman belum siap — transien, BUKAN bukti
                    // sesi mati. JANGAN menulis status dead (inilah
                    // yang dulu membunuh cookie hidup); fallback ke
                    // cookie berikutnya seperti SessionDead, tapi
                    // tanpa update_cookie_health. Error akhir dipetakan
                    // ke "timeout" (seperti Timeout).
                    last_failure = Some(UpstreamError::Timeout(
                        "Halaman muse.ai belum siap (timeout hidrasi).".to_string(),
                    ));
                    // D3(b): percobaan berikutnya dipaksa probe dulu.
                    force_probe = true;
                    if !yielded_any {
                        match self.advance(&plan, current, &mut tried).await {
                            Some(next) => {
                                current = next;
                                continue;
                            }
                            None => break,
                        }
                    }
                    let _ = tx
                        .send(sse_error_line(
                            "timeout",
                            "Upstream tidak merespons dalam batas waktu.",
                        ))
                        .await;
                    return;
                }
                BrowserOutcome::Onboarding => {
                    // Q6: akun upstream dalam keadaan onboarding
                    // ("mau memanggilku apa") — cookie lain (akun lain)
                    // mungkin tidak, jadi perlakukan seperti PageNotReady
                    // (advance bila belum ada delta, tanpa menulis dead)
                    // tapi dengan pesan yang menyebut penyebabnya.
                    // D3(b): percobaan berikutnya dipaksa probe dulu.
                    last_failure = Some(UpstreamError::Timeout(
                        "Akun upstream meminta nama panggilan (onboarding) — selesaikan di browser."
                            .to_string(),
                    ));
                    force_probe = true;
                    if !yielded_any {
                        match self.advance(&plan, current, &mut tried).await {
                            Some(next) => {
                                current = next;
                                continue;
                            }
                            None => break,
                        }
                    }
                    let _ = tx
                        .send(sse_error_line(
                            "onboarding",
                            "Akun upstream meminta nama panggilan — selesaikan onboarding di browser.",
                        ))
                        .await;
                    return;
                }
                BrowserOutcome::Timeout => {
                    let _ = tx
                        .send(sse_error_line(
                            "timeout",
                            "Upstream tidak merespons dalam batas waktu.",
                        ))
                        .await;
                    return;
                }
            }
        }

        // Seluruh set habis — SSE error terakhir, tanpa [DONE].
        let (error_type, message) = match &last_failure {
            Some(UpstreamError::QuotaExhausted(m)) => ("quota_exceeded", m.clone()),
            Some(UpstreamError::SessionDead(m)) => ("session_dead", m.clone()),
            Some(UpstreamError::NoCookie(m)) => ("server_error", m.clone()),
            // Q6: hanya PageNotReady/Onboarding yang mengisi
            // last_failure dengan Timeout + pesan spesifik — pakai
            // pesannya (bukan generik) supaya penyebabnya kelihatan.
            Some(UpstreamError::Timeout(m)) => ("timeout", m.clone()),
            _ => (
                "server_error",
                "Sesi upstream habis, admin sedang memperbaikinya.".to_string(),
            ),
        };
        let _ = tx.send(sse_error_line(error_type, &message)).await;
    }

    /// Pindah ke slot berikutnya dalam set (§5.2): majukan pin
    /// conversation (bila ada) + kembalikan cookie berikutnya. None bila
    /// set habis. `tried` dicatat supaya cookie yang gagal tidak dicoba
    /// dua kali dalam request yang sama.
    async fn advance(
        &self,
        plan: &ChatPlan,
        current: Uuid,
        tried: &mut Vec<Uuid>,
    ) -> Option<Uuid> {
        if !tried.contains(&current) {
            tried.push(current);
        }
        let next = pool::next_fallback_cookie(
            &self.pool,
            plan.user_id,
            &plan.role,
            current,
            tried,
        )
        .await
        .ok()
        .flatten()?;
        if let Some(cid) = plan.conversation_id {
            let _ = cookies::set_conversation_pin(&self.pool, cid, next).await;
        }
        Some(next)
    }

    /// Majukan pin saja (untuk request berikutnya) tanpa mengembalikan
    /// cookie — dipakai saat error terjadi di tengah stream.
    async fn advance_pin_only(&self, plan: &ChatPlan, current: Uuid) {
        let tried = vec![current];
        if let Ok(Some(next)) = pool::next_fallback_cookie(
            &self.pool,
            plan.user_id,
            &plan.role,
            current,
            &tried,
        )
        .await
        {
            if let Some(cid) = plan.conversation_id {
                let _ = cookies::set_conversation_pin(&self.pool, cid, next).await;
            }
        }
    }

    /// Simpan gambar balasan asisten sebagai upload (D14): file di disk
    /// (UPLOAD_DIR, nama UUID — pola sama seperti POST /api/uploads)
    /// + baris `uploads` milik pemanggil chat ini. Kegagalan satu
    /// gambar (disk penuh, DB error) hanya me-skip gambar itu + log —
    /// teks jawaban tidak boleh gagal karena gambar.
    /// Mengembalikan id upload yang berhasil (untuk dikaitkan route).
    async fn save_result_images(
        &self,
        plan: &ChatPlan,
        images: &[DownloadedImage],
    ) -> Vec<Uuid> {
        let mut ids = Vec::new();
        for img in images {
            tracing::debug!(
                "gambar balasan disimpan: {} ({} byte) <- {}",
                img.filename,
                img.bytes.len(),
                img.src
            );
            let id = Uuid::new_v4();
            if let Err(e) =
                tokio::fs::create_dir_all(&self.config.upload_dir).await
            {
                tracing::warn!("gambar balasan: gagal membuat direktori upload: {e}");
                continue;
            }
            let path = self.config.upload_dir.join(id.to_string());
            if let Err(e) = tokio::fs::write(&path, &img.bytes).await {
                tracing::warn!("gambar balasan: gagal menyimpan file: {e}");
                continue;
            }
            let guest_device = plan.guest_device_id.as_deref();
            match crate::models::create_upload(
                &self.pool,
                id,
                plan.user_id,
                guest_device,
                &img.filename,
                &img.mime,
                img.bytes.len() as i64,
                "image",
            )
            .await
            {
                Ok(()) => ids.push(id),
                Err(e) => {
                    tracing::warn!("gambar balasan: gagal mencatat upload: {e}");
                    let _ = tokio::fs::remove_file(&path).await;
                }
            }
        }
        ids
    }
}

/// P3: bolehkah id thread dari event ThreadResolved dikunci ke
/// conversation? Hanya bila id muncul sesudah kirim (thread baru
/// terbentuk), atau id itu melanjutkan thread tersimpan conversation
/// ini. Id pra-kirim yang bukan lanjutan = pendaratan salah.
/// Outcome attempt native -> string kolom `outcome` log upstream
/// (migrasi 0010). Kuota sebelum/sesudah yield disatukan jadi "quota"
/// (bedanya sudah terlihat dari respons yang terekam).
fn outcome_as_str(outcome: &BrowserOutcome) -> &'static str {
    match outcome {
        BrowserOutcome::Done => "done",
        BrowserOutcome::Timeout => "timeout",
        BrowserOutcome::SessionDead => "session_dead",
        BrowserOutcome::PageNotReady => "page_not_ready",
        BrowserOutcome::Onboarding => "onboarding",
        BrowserOutcome::QuotaBeforeYield | BrowserOutcome::QuotaMidStream => "quota",
    }
}

fn should_save_thread(pre_send: bool, continuing: bool) -> bool {
    !pre_send || continuing
}

/// P3: bolehkah thread akhir (dari URL saat Done) dikunci / diserahkan
/// ke client? Sama dengan should_save_thread, dinyatakan lewat id
/// pra-kirim yang tercatat: thread akhir terpercaya bila ia melanjutkan
/// thread tersimpan, ATAU berbeda dari id yang sudah ada sebelum kirim
/// (berarti terbentuk sesudah kirim). Bila tidak ada id pra-kirim yang
/// tercatat, thread akhir pasti terbentuk sesudah kirim.
fn is_trusted_final_thread(
    final_id: &str,
    stored_thread_id: Option<&str>,
    pre_send_thread_id: Option<&str>,
) -> bool {
    stored_thread_id == Some(final_id) || pre_send_thread_id != Some(final_id)
}

/// Dekripsi header cookie (di memori). Pesan error tidak mengandung isi.
fn decrypt_header(
    key: &[u8; 32],
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<String, UpstreamError> {
    let bytes = cookie_crypto::decrypt(key, nonce, ciphertext)
        .map_err(UpstreamError::Browser)?;
    String::from_utf8(bytes)
        .map_err(|_| UpstreamError::Browser("header cookie tersimpan bukan UTF-8".to_string()))
}

fn sse_thread_line(thread_id: &str) -> String {
    let value = serde_json::json!({"upstream_thread_id": thread_id});
    format!("event: thread\ndata: {value}\n\n")
}

fn sse_role_line() -> String {
    "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n".to_string()
}

fn sse_content_line(content: &str) -> String {
    let value = serde_json::json!({"choices": [{"delta": {"content": content}}]});
    format!("data: {value}\n")
}

fn sse_finish_line() -> String {
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n".to_string()
}

fn sse_done_line() -> String {
    "data: [DONE]\n".to_string()
}

fn sse_error_line(error_type: &str, message: &str) -> String {
    let value = serde_json::json!({"error": {"type": error_type, "message": message}});
    format!("data: {value}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_resolve_prakirim_tanpa_thread_tersimpan_tidak_disimpan() {
        // (e) Id pra-kirim pada conversation tanpa thread tersimpan
        // (continuing=false) = pendaratan salah — JANGAN simpan.
        assert!(!should_save_thread(true, false));
        // Id pra-kirim yang melanjutkan thread tersimpan = boleh.
        assert!(should_save_thread(true, true));
        // Id sesudah kirim (thread baru terbentuk) = selalu boleh.
        assert!(should_save_thread(false, false));
        assert!(should_save_thread(false, true));
    }

    #[test]
    fn thread_akhir_hanya_yang_tepercaya() {
        // Melanjutkan thread tersimpan = tepercaya.
        assert!(is_trusted_final_thread("kopi-1", Some("kopi-1"), Some("kopi-1")));
        // Thread baru (tidak ada id pra-kirim tercatat) = tepercaya.
        assert!(is_trusted_final_thread("baru-1", None, None));
        // Id pra-kirim yang diabaikan, muncul lagi sebagai thread akhir
        // = TIDAK tepercaya (pendaratan salah).
        assert!(!is_trusted_final_thread("kopi-1", None, Some("kopi-1")));
        // Id pra-kirim dicatat, tapi thread akhir berbeda (terbentuk
        // sesudah kirim) = tepercaya.
        assert!(is_trusted_final_thread("baru-2", None, Some("kopi-1")));
        // Thread tersimpan dilanjutkan walau ada id pra-kirim lain yang
        // tercatat = tepercaya (stored yang menang).
        assert!(is_trusted_final_thread("lama-1", Some("lama-1"), Some("kopi-1")));
    }
}

