// Chat (Modul 3) — inti produk.
//   POST /api/chat                 -> kirim pesan, jawaban streaming SSE
//   GET  /api/conversations       -> daftar chat
//   GET  /api/conversations/:id   -> satu chat + pesannya
//   DELETE /api/conversations/:id -> soft delete
//   GET  /api/usage               -> pemakaian token minggu ini (login)
// Aturan penting:
// - Kuota dicek SEBELUM upstream dipanggil; penambahan kuota terjadi
//   dalam transaksi yang sama dengan penyimpanan jawaban.
// - Lock kuota TIDAK dipegang selama streaming (bisa 55 detik) — cek
//   kuota dan simpan jawaban adalah dua transaksi pendek yang terpisah.
// - Jatah tamu (5/30 mnt) dihitung per CONVERSATION BARU, bukan per pesan.
// - Jawaban streaming diteruskan mentah ke client sambil dirangkai;
//   penyimpanan jawaban dilakukan task latar sesudah stream selesai.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::HeaderMap;
use axum::response::sse::Event;
use axum::response::{IntoResponse, Response, Sse};
use axum::Json;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::AppState;
use crate::error::{AppError, AppResult};
use crate::middleware::guest as guest_mw;
use crate::models;
use crate::services::{guest as guest_svc, limits, upstream};
use crate::services::uploads as up;
use crate::tokens;

// ---------------------------------------------------------------------------
// Request / response
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct IncomingMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Deserialize)]
pub struct ChatRequest {
    pub conversation_id: Option<Uuid>,
    pub model: String,
    #[serde(default)]
    pub messages: Vec<IncomingMessage>,
    /// ID upload dari POST /api/uploads (maks 5) — dikaitkan ke pesan
    /// user TERAKHIR di `messages`. Pesan itu boleh kosong (kirim
    /// lampiran saja) asal ada lampiran.
    #[serde(default)]
    pub attachments: Vec<Uuid>,
    #[serde(default = "default_true")]
    pub stream: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize)]
struct ConversationResponse {
    id: Uuid,
    title: Option<String>,
    model_slug: String,
    created_at: String,
    updated_at: String,
}

fn conversation_response(c: &models::Conversation) -> ConversationResponse {
    ConversationResponse {
        id: c.id,
        title: c.title.clone(),
        model_slug: c.model_slug.clone(),
        created_at: c.created_at.to_rfc3339(),
        updated_at: c.updated_at.to_rfc3339(),
    }
}

// ---------------------------------------------------------------------------
// Caller: user login atau tamu
// ---------------------------------------------------------------------------

pub(crate) enum Caller {
    User {
        user: models::User,
        limits: limits::EffectiveLimits,
    },
    Guest {
        device_id: String,
        ip_hash: String,
    },
}

/// Tentukan siapa yang memanggil: user login atau tamu.
/// `csrf_check` = true hanya untuk endpoint MUTASI (POST /api/chat,
/// DELETE conversation, POST /api/uploads): request via cookie di sana
/// wajib lolos cek Origin/Referer. Endpoint GET (read-only) memanggil
/// dengan false — cookie di sana tidak perlu cek CSRF (sesuai aturan
/// docs/03 §0). Dipakai juga handler upload (pub(crate)).
pub(crate) async fn resolve_caller(
    state: &AppState,
    headers: &HeaderMap,
    connect_ip: Option<String>,
    csrf_check: bool,
) -> AppResult<Caller> {
    if let Some((token, source)) = crate::middleware::cookies::extract_access_token(headers) {
        // Kredensial login ada (Bearer ATAU cookie) -> HARUS JWT valid.
        // Token salah tidak boleh diam-diam jadi tamu.
        let user = crate::middleware::auth::resolve_user(state, &token).await?;
        if csrf_check && source == crate::middleware::cookies::AuthSource::Cookie {
            // Mutasi via cookie -> cek CSRF.
            crate::middleware::cookies::check_csrf(headers)?;
        }
        let lim = limits::effective_limits(&state.pool, user.id).await?;
        return Ok(Caller::User { user, limits: lim });
    }
    let device_id = guest_mw::device_id(headers)
        .ok_or_else(|| AppError::BadRequest("X-Device-Id wajib diisi untuk tamu".to_string()))?;
    let ip = guest_mw::client_ip(headers, connect_ip).unwrap_or_else(|| "unknown".to_string());
    Ok(Caller::Guest {
        device_id,
        ip_hash: guest_mw::hash_ip(&ip),
    })
}

/// Batas panjang pesan free (dipakai tamu + user free bila limits NULL
/// tidak mungkin — user selalu punya limits; tamu pakai paket free).
async fn free_plan_limits(state: &AppState) -> AppResult<(Option<i32>, Option<i32>)> {
    let row: Option<(Option<i32>, Option<i32>)> = sqlx::query_as(
        "SELECT max_message_chars, max_messages_per_conversation FROM plans WHERE slug = 'free'",
    )
    .fetch_optional(&state.pool)
    .await?;
    Ok(row.unwrap_or((Some(4000), Some(50))))
}

// ---------------------------------------------------------------------------
// POST /api/chat
// ---------------------------------------------------------------------------

pub async fn chat(
    State(state): State<AppState>,
    connect_info: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<ChatRequest>,
) -> AppResult<Response> {
    let connect_ip = Some(connect_info.0.ip().to_string());
    let caller = resolve_caller(&state, &headers, connect_ip, true).await?;

    // 1. Validasi model — hanya yang status='available' boleh dipilih.
    let model = models::find_model(&state.pool, &req.model)
        .await?
        .ok_or_else(|| AppError::BadRequest(format!("model {} tidak ditemukan", req.model)))?;
    if model.status != "available" {
        return Err(AppError::BadRequest(format!(
            "model {} belum tersedia (coming soon)",
            req.model
        )));
    }

    // 2. Validasi pesan masuk: tidak kosong, role system/user saja.
    //    Pesan user TERAKHIR boleh kosong bila ada lampiran (kirim foto
    //    saja tanpa teks); pesan lain tetap wajib berisi teks. Tanpa
    //    pesan user sama sekali, lampiran tidak punya tempat dikaitkan.
    if req.messages.is_empty() && req.attachments.is_empty() {
        return Err(AppError::BadRequest(
            "messages tidak boleh kosong".to_string(),
        ));
    }
    if !req.attachments.is_empty() && !req.messages.iter().any(|m| m.role == "user") {
        return Err(AppError::BadRequest(
            "lampiran butuh pesan user".to_string(),
        ));
    }
    for (i, m) in req.messages.iter().enumerate() {
        if m.role != "system" && m.role != "user" {
            return Err(AppError::BadRequest(format!(
                "role {} tidak boleh dikirim client",
                m.role
            )));
        }
        let is_last_user =
            m.role == "user" && req.messages[i + 1..].iter().all(|x| x.role != "user");
        if m.content.trim().is_empty() && !(is_last_user && !req.attachments.is_empty()) {
            return Err(AppError::BadRequest(
                "content pesan tidak boleh kosong".to_string(),
            ));
        }
    }

    // 2b. Lampiran (bila ada): maks 5, harus milik pemanggil + belum
    //     dipakai di pesan lain. Validasi DI SINI (sebelum conversation
    //     dibuat) supaya id tidak valid tidak membuat conversation kosong.
    let mut attachment_rows: Vec<models::UploadRow> = Vec::new();
    if !req.attachments.is_empty() {
        if req.attachments.len() > up::MAX_ATTACHMENTS_PER_MESSAGE {
            return Err(AppError::BadRequest(format!(
                "maksimal {} lampiran per pesan",
                up::MAX_ATTACHMENTS_PER_MESSAGE
            )));
        }
        let (uid, did) = match &caller {
            Caller::User { user, .. } => (Some(user.id), None),
            Caller::Guest { device_id, .. } => (None, Some(device_id.as_str())),
        };
        let rows = models::load_uploads_for_chat(&state.pool, &req.attachments, uid, did)
            .await
            .map_err(AppError::BadRequest)?;
        // Urutan hasil query tidak dijamin — kembalikan ke urutan request.
        for id in &req.attachments {
            if let Some(r) = rows.iter().find(|r| &r.id == id) {
                attachment_rows.push(r.clone());
            }
        }
    }

    // 3. Batas panjang pesan (free: 4000 karakter; vip/admin: tanpa batas).
    let (max_chars, max_msgs) = match &caller {
        Caller::User { limits: lim, .. } => {
            (lim.max_message_chars, lim.max_messages_per_conversation)
        }
        Caller::Guest { .. } => free_plan_limits(&state).await?,
    };
    if let Some(max) = max_chars {
        for m in &req.messages {
            if m.content.chars().count() as i32 > max {
                return Err(AppError::BadRequest(format!(
                    "pesan terlalu panjang (max {max} karakter untuk paket ini)"
                )));
            }
        }
    }

    // 4. Conversation: lanjutkan yang ada (cek kepemilikan) atau buat baru.
    //    Tamu: pembuatan conversation baru memakan 1 jatah (5/30 mnt).
    let conversation: models::Conversation;
    let user_id: Option<Uuid>;
    match &caller {
        Caller::User { user, .. } => {
            user_id = Some(user.id);
            match req.conversation_id {
                Some(id) => {
                    conversation = models::find_conversation_for_user(&state.pool, id, user.id)
                        .await?
                        .ok_or_else(|| {
                            AppError::NotFound("conversation tidak ditemukan".to_string())
                        })?;
                }
                None => {
                    let title = default_title(&req.messages);
                    conversation = models::create_conversation(
                        &state.pool,
                        Some(user.id),
                        None,
                        None,
                        &title,
                        &req.model,
                    )
                    .await?;
                }
            }
        }
        Caller::Guest { device_id, ip_hash } => {
            user_id = None;
            match req.conversation_id {
                Some(id) => {
                    conversation = models::find_conversation_for_guest(&state.pool, id, device_id)
                        .await?
                        .ok_or_else(|| {
                            AppError::NotFound("conversation tidak ditemukan".to_string())
                        })?;
                }
                None => {
                    let title = default_title(&req.messages);
                    let mut tx = state.pool.begin().await?;
                    guest_svc::consume_guest_chat(&mut tx, ip_hash, device_id).await?;
                    let created = sqlx::query_as::<_, models::Conversation>(
                        "INSERT INTO conversations (user_id, guest_device_id, guest_ip_hash, title, model_slug) \
                         VALUES (NULL, $1, $2, $3, $4) \
                         RETURNING id, user_id, title, model_slug, created_at, updated_at",
                    )
                    .bind(device_id)
                    .bind(ip_hash)
                    .bind(&title)
                    .bind(&req.model)
                    .fetch_one(&mut *tx)
                    .await?;
                    tx.commit().await?;
                    conversation = created;
                }
            }
        }
    }

    // 5. Batas jumlah pesan per conversation (free: 50).
    let history = models::list_messages(&state.pool, conversation.id).await?;
    if let Some(max) = max_msgs {
        if history.len() as i32 + req.messages.len() as i32 > max {
            return Err(AppError::BadRequest(format!(
                "conversation sudah mencapai batas {max} pesan untuk paket ini"
            )));
        }
    }

    // 6. Susun pesan untuk upstream (history + pesan baru) + estimasi token.
    //    Lampiran TIDAK BISA dilihat AI (upstream text-only) — yang dikirim
    //    hanyalah baris deskriptor (nama + jenis + ukuran) yang ditempel ke
    //    isi pesan, supaya AI bisa mengakui file itu ada. Isi yang TERSIMPAN
    //    di DB tetap teks asli user (tanpa deskriptor); deskriptor dibangun
    //    ulang tiap kali dari lampiran pesan itu.
    let history_ids: Vec<Uuid> = history.iter().map(|m| m.id).collect();
    let history_atts = models::list_attachments_for_messages(&state.pool, &history_ids).await?;
    let mut upstream_messages: Vec<upstream::UpstreamMessage> = history
        .iter()
        .map(|m| upstream::UpstreamMessage {
            role: m.role.clone(),
            content: match history_atts.get(&m.id) {
                Some(list) if !list.is_empty() => {
                    up::with_descriptors(&m.content, &triples_from_metas(list))
                }
                _ => m.content.clone(),
            },
        })
        .collect();
    let last_user_idx = req.messages.iter().rposition(|m| m.role == "user");
    for (i, m) in req.messages.iter().enumerate() {
        let content = if Some(i) == last_user_idx && !attachment_rows.is_empty() {
            up::with_descriptors(&m.content, &triples_from_rows(&attachment_rows))
        } else {
            m.content.clone()
        };
        upstream_messages.push(upstream::UpstreamMessage {
            role: m.role.clone(),
            content,
        });
    }
    let prompt_estimate: i64 = upstream_messages
        .iter()
        .map(|m| tokens::estimate_tokens(&m.content))
        .sum();

    // 7. Cek kuota mingguan (login saja) SEBELUM upstream dipanggil.
    if let Caller::User { user, .. } = &caller {
        limits::check_quota(&state.pool, user.id, prompt_estimate).await?;
    }

    // 8. Simpan pesan user ke DB (dalam satu transaksi) + kaitkan lampiran
    //    ke pesan user TERAKHIR.
    {
        let mut tx = state.pool.begin().await?;
        let mut last_user_message_id: Option<Uuid> = None;
        for (i, m) in req.messages.iter().enumerate() {
            let est = tokens::estimate_tokens(&m.content);
            let mid = models::insert_message(
                &mut tx,
                conversation.id,
                &m.role,
                &m.content,
                &req.model,
                est,
                0,
            )
            .await?;
            if Some(i) == last_user_idx {
                last_user_message_id = Some(mid);
            }
        }
        if let (Some(mid), false) = (last_user_message_id, attachment_rows.is_empty()) {
            models::link_attachments(&mut tx, mid, &attachment_rows).await?;
        }
        tx.commit().await?;
    }

    // Konteks pemanggil untuk client native (alokasi cookie, §5 desain).
    // Path muse2api mengabaikannya.
    let ctx = upstream::ChatContext {
        user_id,
        role: match &caller {
            Caller::User { user, .. } => user.role.clone(),
            Caller::Guest { .. } => "guest".to_string(),
        },
        conversation_id: Some(conversation.id),
        // Id unik per request (kunci gambar balasan native, D14).
        attempt_id: Uuid::new_v4(),
        guest_device_id: match &caller {
            Caller::User { .. } => None,
            Caller::Guest { device_id, .. } => Some(device_id.clone()),
        },
    };

    // 9. Panggil upstream + teruskan jawaban ke client.
    let save_ctx = Arc::new(SaveContext {
        pool: state.pool.clone(),
        conversation_id: conversation.id,
        user_id,
        model_slug: req.model.clone(),
        prompt_tokens: prompt_estimate,
        attempt_id: ctx.attempt_id,
        upstream: state.upstream.clone(),
    });
    if req.stream {
        Ok(
            stream_chat_response(
                &state,
                &upstream_messages,
                &model.upstream_model,
                save_ctx,
                &ctx,
            )
            .await?
            .into_response(),
        )
    } else {
        let value = state
            .upstream
            .chat_completions_once(&model.upstream_model, &upstream_messages, &ctx)
            .await
            .map_err(|e| e.to_app_error())?;
        let content = value
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string();
        let completion_estimate = tokens::estimate_tokens(&content);
        let saved_id = save_assistant_message(&save_ctx, &content, completion_estimate).await?;
        // Gambar balasan native (D14): kaitkan ke pesan asisten yang
        // baru disimpan (bila ada — mode muse2api selalu kosong).
        if let Some(mid) = saved_id {
            attach_assistant_images(&save_ctx, mid).await;
        }
        let usage = json!({
            "prompt_tokens": prompt_estimate,
            "completion_tokens": completion_estimate,
            "total_tokens": prompt_estimate + completion_estimate,
            "note": "Token adalah estimasi AiSenpai, bukan hitungan resmi upstream."
        });
        let mut out = value.clone();
        if let Some(obj) = out.as_object_mut() {
            obj.insert("usage".to_string(), usage);
            obj.insert(
                "conversation_id".to_string(),
                json!(conversation.id.to_string()),
            );
        }
        Ok(Json(out).into_response())
    }
}

/// Tiga serangkai (nama file, jenis, ukuran) untuk baris deskriptor
/// prompt upstream — dari lampiran yang sudah tersimpan.
fn triples_from_metas(metas: &[models::AttachmentMeta]) -> Vec<(String, up::AttachmentKind, u64)> {
    metas
        .iter()
        .map(|a| {
            (
                a.filename.clone(),
                match a.kind.as_str() {
                    "image" => up::AttachmentKind::Image,
                    "video" => up::AttachmentKind::Video,
                    _ => up::AttachmentKind::File,
                },
                a.size as u64,
            )
        })
        .collect()
}

/// Sama, dari baris uploads (lampiran baru yang belum dikaitkan).
fn triples_from_rows(rows: &[models::UploadRow]) -> Vec<(String, up::AttachmentKind, u64)> {
    rows.iter()
        .map(|r| (r.filename.clone(), up::kind_for_mime(&r.mime), r.size as u64))
        .collect()
}

/// Judul default conversation: 50 karakter pertama pesan user pertama.
/// Pesan lampiran-saja (teks kosong) -> "Lampiran".
fn default_title(messages: &[IncomingMessage]) -> String {
    let first = messages
        .iter()
        .find(|m| m.role == "user")
        .map(|m| m.content.trim())
        .unwrap_or("Chat baru");
    if first.is_empty() {
        return "Lampiran".to_string();
    }
    first.chars().take(50).collect()
}

// ---------------------------------------------------------------------------
// Penyimpanan jawaban assistant + penambahan kuota (sesudah stream selesai)
// ---------------------------------------------------------------------------

struct SaveContext {
    pool: sqlx::PgPool,
    conversation_id: Uuid,
    user_id: Option<Uuid>,
    model_slug: String,
    prompt_tokens: i64,
    /// Id unik request chat ini (kunci gambar balasan native, D14).
    attempt_id: Uuid,
    /// Client upstream (untuk mengambil gambar balasan native).
    upstream: upstream::UpstreamClient,
}

async fn save_assistant_message(
    ctx: &SaveContext,
    content: &str,
    completion_estimate: i64,
) -> AppResult<Option<Uuid>> {
    if content.is_empty() {
        return Ok(None); // tidak ada jawaban -> tidak ada yang disimpan
    }
    let mut tx = ctx.pool.begin().await?;
    let id = models::insert_message(
        &mut tx,
        ctx.conversation_id,
        "assistant",
        content,
        &ctx.model_slug,
        ctx.prompt_tokens,
        completion_estimate,
    )
    .await?;
    if let Some(uid) = ctx.user_id {
        limits::add_usage(&mut tx, uid, ctx.prompt_tokens + completion_estimate).await?;
    }
    tx.commit().await?;
    Ok(Some(id))
}

/// Kaitkan gambar balasan asisten (native, D14) ke pesan yang baru
/// disimpan. Gambar sudah disimpan client native sebagai upload saat
/// stream selesai; di sini hanya mengaitkan id-nya. Kegagalan
/// pengaitan tidak boleh menggagalkan chat (teks sudah tersimpan) —
/// dicatat log saja.
async fn attach_assistant_images(ctx: &SaveContext, message_id: Uuid) {
    let ids = ctx.upstream.take_assistant_images(ctx.attempt_id).await;
    if ids.is_empty() {
        return;
    }
    let mut tx = match ctx.pool.begin().await {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!("gambar balasan: gagal membuka transaksi: {e}");
            return;
        }
    };
    for id in &ids {
        match models::find_upload(&ctx.pool, *id).await {
            Ok(Some(row)) => {
                if let Err(e) = models::link_attachments(&mut tx, message_id, &[row]).await {
                    tracing::warn!("gambar balasan: gagal mengaitkan {id}: {e}");
                }
            }
            Ok(None) => {
                tracing::warn!("gambar balasan: upload {id} tidak ditemukan (di-skip)");
            }
            Err(e) => {
                tracing::warn!("gambar balasan: gagal memuat upload {id}: {e}");
            }
        }
    }
    if let Err(e) = tx.commit().await {
        tracing::warn!("gambar balasan: gagal commit kaitan: {e}");
    }
}

/// Streaming: teruskan tiap baris SSE upstream ke client lewat channel,
/// rangkai jawaban lengkap, lalu simpan di task latar sesudah selesai.
async fn stream_chat_response(
    state: &AppState,
    messages: &[upstream::UpstreamMessage],
    upstream_model: &str,
    save_ctx: Arc<SaveContext>,
    ctx: &upstream::ChatContext,
) -> AppResult<Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>>> {
    let stream = state
        .upstream
        .chat_completions_stream(upstream_model, messages, ctx)
        .await
        .map_err(|e| e.to_app_error())?;
    let (tx, rx) = mpsc::channel::<Event>(32);
    let save_ctx2 = Arc::clone(&save_ctx);
    tokio::spawn(async move {
        // Event pertama: id conversation — client butuh ini untuk chat
        // lanjutan, karena SSE tidak punya body JSON seperti non-stream.
        if tx
            .send(Event::default().event("meta").data(format!(
                "{{\"conversation_id\":\"{}\"}}",
                save_ctx2.conversation_id
            )))
            .await
            .is_err()
        {
            return;
        }
        let mut stream = stream;
        let mut buffer = String::new();
        let mut full_answer = String::new();
        while let Some(item) = stream.next().await {
            let Ok(bytes) = item else { break };
            let Ok(text) = std::str::from_utf8(&bytes).map(|s| s.to_string()) else {
                continue;
            };
            buffer.push_str(&text);
            // Proses baris lengkap; sisa potongan disimpan untuk chunk berikut.
            while let Some(pos) = buffer.find('\n') {
                let line: String = buffer.drain(..=pos).collect();
                let line = line.trim_end().to_string();
                if line.is_empty() {
                    continue;
                }
                // Upstream mengirim baris "data: {...}" — Event::data()
                // menambah prefix "data: " sendiri, jadi prefix upstream
                // HARUS dilepas dulu, kalau tidak client menerima
                // "data: data: {...}" yang rusak.
                let Some(payload) = line
                    .strip_prefix("data:")
                    .map(|s| s.trim_start().to_string())
                else {
                    continue;
                };
                if let Some(content) = upstream::chunk_content(&line) {
                    full_answer.push_str(&content);
                }
                let is_done = payload == "[DONE]";
                if tx.send(Event::default().data(payload)).await.is_err() {
                    // Client sudah menutup koneksi — berhenti meneruskan,
                    // tapi tetap simpan jawaban yang sudah terkumpul.
                    break;
                }
                if is_done {
                    break;
                }
            }
        }
        // Stream upstream selesai (atau client putus): simpan jawaban.
        let completion_estimate = tokens::estimate_tokens(&full_answer);
        match save_assistant_message(&save_ctx2, &full_answer, completion_estimate).await {
            Ok(Some(mid)) => {
                // Gambar balasan native (D14) — kaitkan ke pesan ini.
                attach_assistant_images(&save_ctx2, mid).await;
            }
            Ok(None) => {}
            Err(e) => {
                tracing::error!("gagal menyimpan jawaban assistant: {e:?}");
            }
        }
    });
    let event_stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|item| (Ok::<Event, std::convert::Infallible>(item), rx))
    });
    Ok(Sse::new(event_stream))
}

// ---------------------------------------------------------------------------
// GET /api/conversations, GET /api/conversations/:id, DELETE, GET /api/usage
// ---------------------------------------------------------------------------

pub async fn list_conversations(
    State(state): State<AppState>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> AppResult<Json<serde_json::Value>> {
    let connect_ip = Some(connect_info.0.ip().to_string());
    let caller = resolve_caller(&state, &headers, connect_ip, false).await?;
    let list = match caller {
        Caller::User { user, .. } => {
            models::list_conversations_for_user(&state.pool, user.id).await?
        }
        Caller::Guest { device_id, .. } => {
            models::list_conversations_for_guest(&state.pool, &device_id).await?
        }
    };
    let data: Vec<ConversationResponse> = list.iter().map(conversation_response).collect();
    Ok(Json(json!({ "data": data })))
}

pub async fn get_conversation(
    State(state): State<AppState>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let connect_ip = Some(connect_info.0.ip().to_string());
    let caller = resolve_caller(&state, &headers, connect_ip, false).await?;
    let conversation = match &caller {
        Caller::User { user, .. } => {
            models::find_conversation_for_user(&state.pool, id, user.id).await?
        }
        Caller::Guest { device_id, .. } => {
            models::find_conversation_for_guest(&state.pool, id, device_id).await?
        }
    }
    .ok_or_else(|| AppError::NotFound("conversation tidak ditemukan".to_string()))?;
    let messages = models::list_messages(&state.pool, id).await?;
    let ids: Vec<Uuid> = messages.iter().map(|m| m.id).collect();
    let atts = models::list_attachments_for_messages(&state.pool, &ids).await?;
    let views: Vec<MessageView> = messages
        .iter()
        .map(|m| MessageView {
            id: m.id,
            conversation_id: m.conversation_id,
            role: m.role.clone(),
            content: m.content.clone(),
            created_at: m.created_at.to_rfc3339(),
            attachments: atts.get(&m.id).cloned().unwrap_or_default(),
        })
        .collect();
    Ok(Json(json!({
        "conversation": conversation_response(&conversation),
        "messages": views,
    })))
}

/// Satu pesan + lampirannya (GET /api/conversations/:id).
#[derive(Debug, Serialize)]
struct MessageView {
    id: Uuid,
    conversation_id: Uuid,
    role: String,
    content: String,
    created_at: String,
    attachments: Vec<models::AttachmentMeta>,
}

pub async fn delete_conversation(
    State(state): State<AppState>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let connect_ip = Some(connect_info.0.ip().to_string());
    let caller = resolve_caller(&state, &headers, connect_ip, true).await?;
    let deleted = match &caller {
        Caller::User { user, .. } => {
            models::soft_delete_conversation(&state.pool, id, Some(user.id), None).await?
        }
        Caller::Guest { device_id, .. } => {
            models::soft_delete_conversation(&state.pool, id, None, Some(device_id)).await?
        }
    };
    if !deleted {
        return Err(AppError::NotFound(
            "conversation tidak ditemukan".to_string(),
        ));
    }
    Ok(Json(json!({ "message": "conversation dihapus" })))
}

/// GET /api/usage — login saja. Tamu tidak punya kuota mingguan.
pub async fn usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> AppResult<Json<serde_json::Value>> {
    let connect_ip = Some(connect_info.0.ip().to_string());
    let caller = resolve_caller(&state, &headers, connect_ip, false).await?;
    let Caller::User { user, limits: lim } = caller else {
        return Err(AppError::Unauthorized);
    };
    let total = limits::weekly_total(&state.pool, user.id).await?;
    Ok(Json(json!({
        "week_start": limits::current_week_start().to_string(),
        "total_tokens_estimated": total,
        "limit": lim.weekly_token_limit,
        "role": lim.role,
        "note": "Token adalah estimasi, bukan hitungan resmi upstream."
    })))
}
