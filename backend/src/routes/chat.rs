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
use crate::services::media_intent::{self, MediaKind};
use crate::services::muse2api_media::{MediaProgress, Muse2ApiMedia};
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
    /// Locale client (id/en/ja/ko/zh/es) — dipakai teks balasan/error
    /// jalur media (v1). Kosong -> "id".
    #[serde(default)]
    pub locale: Option<String>,
    /// Sesi ephemeral tamu (migrasi 0006): id acak dari frontend, SATU
    /// sesi = SATU chat tamu. Server memakai ini untuk jatah: sesi
    /// yang sudah dikenal di jendela 30 menit tidak memakan jatah lagi
    /// walau chat berlanjut puluhan turn. Login: diabaikan.
    #[serde(default)]
    pub ephemeral_session_id: Option<String>,
    /// Id thread muse.ai yang dipegang CLIENT tamu (mode native) untuk
    /// melanjutkan thread dalam satu sesi. Server memakainya apa adanya
    /// dan TIDAK PERNAH menulisnya ke DB. Login: diabaikan.
    #[serde(default)]
    pub upstream_thread_id: Option<String>,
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

/// Data event SSE `meta` pertama: id conversation (login) atau
/// `{"conversation_id":null,"ephemeral":true}` (tamu ephemeral —
/// tidak ada conversation di DB; client tidak boleh memakai id ini
/// untuk resume).
fn meta_event_data(conversation_id: Option<Uuid>, ephemeral: bool) -> String {
    match conversation_id {
        Some(id) => format!("{{\"conversation_id\":\"{id}\"}}"),
        None => format!("{{\"conversation_id\":null,\"ephemeral\":{ephemeral}}}"),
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

    // 2. Validasi pesan masuk: tidak kosong, role system/user saja
    //    (tamu ephemeral BOLEH mengirim role "assistant" — itu riwayat
    //    chat yang dipegang client, karena server tidak menyimpan
    //    riwayat tamu sama sekali; login tetap system/user saja karena
    //    riwayatnya dibaca server dari DB).
    //    Pesan user TERAKHIR boleh kosong bila ada lampiran (kirim foto
    //    saja tanpa teks); pesan lain tetap wajib berisi teks. Tanpa
    //    pesan user sama sekali, lampiran tidak punya tempat dikaitkan.
    if req.messages.is_empty() && req.attachments.is_empty() {
        return Err(AppError::BadRequest(
            "messages tidak boleh kosong".to_string(),
        ));
    }
    let is_guest_caller = matches!(caller, Caller::Guest { .. });
    if is_guest_caller && !req.messages.iter().any(|m| m.role == "user") {
        return Err(AppError::BadRequest(
            "chat tamu butuh minimal satu pesan user".to_string(),
        ));
    }
    if !req.attachments.is_empty() && !req.messages.iter().any(|m| m.role == "user") {
        return Err(AppError::BadRequest(
            "lampiran butuh pesan user".to_string(),
        ));
    }
    for (i, m) in req.messages.iter().enumerate() {
        let role_ok = if is_guest_caller {
            m.role == "system" || m.role == "user" || m.role == "assistant"
        } else {
            m.role == "system" || m.role == "user"
        };
        if !role_ok {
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
    //     TAMU EPHEMERAL (migrasi 0006): lampiran DITOLAK — upload tamu
    //     adalah dua langkah (POST /api/uploads dulu, baru dikaitkan),
    //     jadi file tamu pasti menetap di disk/DB sebelum chat; satu-satunya
    //     jaminan "tamu tidak menyimpan apa pun" adalah menolaknya di
    //     depan, dengan error yang jelas.
    if is_guest_caller && !req.attachments.is_empty() {
        return Err(AppError::BadRequest(
            "lampiran tidak tersedia untuk tamu (mode ephemeral): chat tamu tidak menyimpan file — login untuk mengirim lampiran".to_string(),
        ));
    }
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
    //    TAMU EPHEMERAL (migrasi 0006): TIDAK ADA conversation di DB.
    //    `conversation_id` dari client DITOLAK dengan jelas (client lama
    //    yang masih mengirimnya akan 400, bukan diam-diam kehilangan
    //    riwayat). Jatah tamu (5/30 mnt) dimakan di sini: satu sesi
    //    ephemeral = satu chat baru; turn lanjutan dalam sesi yang sama
    //    tidak memakan jatah lagi (lihat services/guest.rs). Tanpa
    //    `ephemeral_session_id` yang valid, tiap request dianggap chat
    //    baru (jatah dimakan tiap turn — client baru selalu mengirimnya).
    let conversation: Option<models::Conversation>;
    let user_id: Option<Uuid>;
    match &caller {
        Caller::User { user, .. } => {
            user_id = Some(user.id);
            match req.conversation_id {
                Some(id) => {
                    conversation = Some(
                        models::find_conversation_for_user(&state.pool, id, user.id)
                            .await?
                            .ok_or_else(|| {
                                AppError::NotFound("conversation tidak ditemukan".to_string())
                            })?,
                    );
                }
                None => {
                    let title = default_title(&req.messages);
                    conversation = Some(
                        models::create_conversation(
                            &state.pool,
                            Some(user.id),
                            None,
                            None,
                            &title,
                            &req.model,
                        )
                        .await?,
                    );
                }
            }
        }
        Caller::Guest { device_id, ip_hash } => {
            user_id = None;
            conversation = None;
            if req.conversation_id.is_some() {
                return Err(AppError::BadRequest(
                    "chat tamu bersifat ephemeral: conversation_id tidak dipakai lagi — kirim seluruh riwayat di `messages`; login bila ingin riwayat tersimpan".to_string(),
                ));
            }
            let session = req
                .ephemeral_session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| guest_svc::valid_session_id(s));
            let mut tx = state.pool.begin().await?;
            match session {
                Some(s) => {
                    guest_svc::consume_guest_ephemeral_chat(&mut tx, ip_hash, device_id, s)
                        .await?;
                }
                None => {
                    guest_svc::consume_guest_chat(&mut tx, ip_hash, device_id).await?;
                }
            }
            tx.commit().await?;
        }
    }
    // Helper: id conversation login (None = tamu ephemeral).
    let conversation_id = conversation.as_ref().map(|c| c.id);

    // 5. Batas jumlah pesan per conversation (free: 50).
    //    Tamu ephemeral: tidak ada history di DB — batas dihitung dari
    //    `messages` yang dikirim client (seluruh riwayat sesi itu).
    let history: Vec<models::Message> = match conversation_id {
        Some(cid) => models::list_messages(&state.pool, cid).await?,
        None => Vec::new(),
    };
    if let Some(max) = max_msgs {
        let total = if is_guest_caller {
            req.messages.len() as i32
        } else {
            history.len() as i32 + req.messages.len() as i32
        };
        if total > max {
            return Err(AppError::BadRequest(format!(
                "conversation sudah mencapai batas {max} pesan untuk paket ini"
            )));
        }
    }

    // 6. Susun pesan untuk upstream (history + pesan baru) + estimasi token.
    //    Tamu ephemeral: upstream_messages = `messages` client apa adanya
    //    (riwayat dipegang client, BUKAN dibaca dari DB). Login: history
    //    DB + pesan baru, seperti sebelumnya.
    //    Lampiran TIDAK BISA dilihat AI (upstream text-only) — yang dikirim
    //    hanyalah baris deskriptor (nama + jenis + ukuran) yang ditempel ke
    //    isi pesan, supaya AI bisa mengakui file itu ada. Isi yang TERSIMPAN
    //    di DB tetap teks asli user (tanpa deskriptor); deskriptor dibangun
    //    ulang tiap kali dari lampiran pesan itu.
    let history_ids: Vec<Uuid> = history.iter().map(|m| m.id).collect();
    let history_atts = models::list_attachments_for_messages(&state.pool, &history_ids).await?;
    let mut upstream_messages: Vec<upstream::UpstreamMessage> = if is_guest_caller {
        req.messages
            .iter()
            .map(|m| upstream::UpstreamMessage {
                role: m.role.clone(),
                content: m.content.clone(),
            })
            .collect()
    } else {
        history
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
            .collect()
    };
    let last_user_idx = req.messages.iter().rposition(|m| m.role == "user");
    // Login saja: tempel pesan baru (dengan deskriptor lampiran) ke
    // history DB. Tamu: pesan baru SUDAH ada di upstream_messages di
    // atas (dari `messages` client) — jangan ditambah dua kali.
    if !is_guest_caller {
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
    //    ke pesan user TERAKHIR. LOGIN SAJA — tamu ephemeral tidak
    //    menyimpan apa pun (migrasi 0006): pesan user hanya diteruskan
    //    ke upstream dari `req.messages`.
    if !is_guest_caller {
        let mut tx = state.pool.begin().await?;
        let mut last_user_message_id: Option<Uuid> = None;
        for (i, m) in req.messages.iter().enumerate() {
            let est = tokens::estimate_tokens(&m.content);
            let mid = models::insert_message(
                &mut tx,
                conversation_id.expect("login selalu punya conversation"),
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
    // Path muse2api mengabaikannya. Tamu ephemeral: conversation_id
    // None (tidak ada baris DB), thread upstream dari client bila ada.
    let client_thread_id = if is_guest_caller {
        req.upstream_thread_id
            .as_deref()
            .map(str::trim)
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 128
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
            .map(|s| s.to_string())
    } else {
        None
    };
    let ctx = upstream::ChatContext {
        user_id,
        role: match &caller {
            Caller::User { user, .. } => user.role.clone(),
            Caller::Guest { .. } => "guest".to_string(),
        },
        conversation_id,
        // Id unik per request (kunci gambar balasan native, D14).
        attempt_id: Uuid::new_v4(),
        guest_device_id: match &caller {
            Caller::User { .. } => None,
            Caller::Guest { device_id, .. } => Some(device_id.clone()),
        },
        ephemeral: is_guest_caller,
        client_thread_id,
    };

    let save_ctx = Arc::new(SaveContext {
        pool: state.pool.clone(),
        conversation_id,
        ephemeral: is_guest_caller,
        user_id,
        model_slug: req.model.clone(),
        prompt_tokens: prompt_estimate,
        attempt_id: ctx.attempt_id,
        upstream: state.upstream.clone(),
    });

    // 8b. Niat media (v1): pesan user TERAKHIR meminta dibuatkan
    //     gambar/video (dan tanpa lampiran) -> alihkan ke task API media
    //     muse2api, JANGAN panggil chat teks. Semua pemeriksaan di atas
    //     (limit pesan, jatah tamu, kuota mingguan) sudah jalan sebelum
    //     generate. Mode native: media_client None -> jatuh ke chat teks
    //     biasa (task API media hanya ada di muse2api).
    //     TAMU EPHEMERAL: jalur media DILEWATI — hasil generate disimpan
    //     sebagai upload (file + baris DB), dan itu dilarang untuk tamu
    //     (migrasi 0006). Tamu yang minta gambar/video mendapat jawaban
    //     TEKS biasa (bukan gambar).
    let locale = req.locale.clone().unwrap_or_else(|| "id".to_string());
    let last_user_text = req
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.content.clone());
    let intent = last_user_text
        .as_deref()
        .and_then(|t| media_intent::detect_media_intent(t, !req.attachments.is_empty()))
        .filter(|_| !is_guest_caller);
    if let Some(intent) = intent {
        if let Some(media) = state.upstream.media_client(state.config.upload_dir.clone()) {
            return media_chat_response(&save_ctx, &ctx, &media, &intent, &locale, req.stream)
                .await
                .map(|r| r.into_response());
        }
    }

    // 9. Panggil upstream + teruskan jawaban ke client.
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
            // Tamu ephemeral: conversation_id null (tidak ada baris DB).
            // Thread upstream (mode native) dikembalikan supaya client
            // memegangnya untuk turn berikutnya — bukan dari DB.
            obj.insert(
                "conversation_id".to_string(),
                match conversation_id {
                    Some(id) => json!(id.to_string()),
                    None => serde_json::Value::Null,
                },
            );
            if is_guest_caller {
                if let Some(tid) = state.upstream.take_thread_id(ctx.attempt_id).await {
                    obj.insert("upstream_thread_id".to_string(), json!(tid));
                }
            }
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
    /// None = tamu ephemeral (tidak ada conversation di DB).
    conversation_id: Option<Uuid>,
    /// Tamu ephemeral: jawaban asisten TIDAK disimpan (migrasi 0006).
    ephemeral: bool,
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
    // Tamu ephemeral: jawaban HANYA di-stream ke client, tidak pernah
    // ditulis ke DB (migrasi 0006).
    if ctx.ephemeral {
        return Ok(None);
    }
    let conversation_id = ctx
        .conversation_id
        .expect("non-ephemeral selalu punya conversation");
    let mut tx = ctx.pool.begin().await?;
    let id = models::insert_message(
        &mut tx,
        conversation_id,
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

/// Kaitkan SATU hasil generate media (v1 muse2api) ke pesan asisten
/// yang baru disimpan. Pola sama seperti attach_assistant_images
/// (D14) — kegagalan kaitan hanya dicatat log (teks sudah tersimpan).
async fn attach_generated_media(ctx: &SaveContext, message_id: Uuid, upload_id: Uuid) {
    let row = match models::find_upload(&ctx.pool, upload_id).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            tracing::warn!("media generate: upload {upload_id} tidak ditemukan (di-skip)");
            return;
        }
        Err(e) => {
            tracing::warn!("media generate: gagal memuat upload {upload_id}: {e}");
            return;
        }
    };
    let mut tx = match ctx.pool.begin().await {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!("media generate: gagal membuka transaksi: {e}");
            return;
        }
    };
    if let Err(e) = models::link_attachments(&mut tx, message_id, &[row]).await {
        tracing::warn!("media generate: gagal mengaitkan {upload_id}: {e}");
        return;
    }
    if let Err(e) = tx.commit().await {
        tracing::warn!("media generate: gagal commit kaitan: {e}");
    }
}

/// Jalur media (v1): generate gambar/video lewat task API muse2api,
/// lalu simpan pesan asisten berisi teks balasan singkat + lampiran
/// media (web merender galeri dari GET conversation sesudah stream).
/// Stream: event `media_progress` tiap poll (~2 dtk, heartbeat) +
/// delta teks balasan/error + `[DONE]`. Teks balasan SELALU dikirim
/// sebagai delta — supaya web tidak menganggap stream kosong dan
/// menjalankan fallback non-stream (yang akan men-generate DUA KALI).
/// Gagal: pesan asisten berisi teks error lokal, tanpa lampiran —
/// chat tidak pernah gantung/crash karena media.
async fn media_chat_response(
    save_ctx: &Arc<SaveContext>,
    ctx: &upstream::ChatContext,
    media: &Muse2ApiMedia,
    intent: &media_intent::MediaIntent,
    locale: &str,
    stream: bool,
) -> AppResult<Response> {
    if !stream {
        return media_chat_once(save_ctx, ctx, media, intent, locale).await;
    }
    let (tx, rx) = mpsc::channel::<Event>(32);
    let save_ctx2 = Arc::clone(save_ctx);
    let media2 = media.clone();
    let intent2 = intent.clone();
    let locale2 = locale.to_string();
    let user_id = ctx.user_id;
    let guest_device = ctx.guest_device_id.clone();
    let attempt_id = ctx.attempt_id;
    tokio::spawn(async move {
        // Event pertama: id conversation (sama seperti stream teks).
        if tx
            .send(
                Event::default()
                    .event("meta")
                    .data(meta_event_data(save_ctx2.conversation_id, save_ctx2.ephemeral)),
            )
            .await
            .is_err()
        {
            return;
        }
        // Progres: kirim bila nilai berubah ATAU sudah 5 dtk sejak
        // kirim terakhir (heartbeat). Event pertama selalu terkirim.
        let mut last_sent = std::time::Instant::now() - std::time::Duration::from_secs(10);
        let mut last_pct: Option<u32> = None;
        let on_progress = |p: MediaProgress| {
            let now = std::time::Instant::now();
            if p.progress != last_pct
                || now.duration_since(last_sent) >= std::time::Duration::from_secs(5)
            {
                last_pct = p.progress;
                last_sent = now;
                let data = serde_json::json!({
                    "type": "media_progress",
                    "kind": p.kind.as_str(),
                    "progress": p.progress,
                });
                let _ = tx.try_send(
                    Event::default()
                        .event("media_progress")
                        .data(data.to_string()),
                );
            }
        };
        let kind = intent2.kind;
        let result = match kind {
            MediaKind::Image => {
                media2
                    .generate_image(
                        &save_ctx2.pool,
                        &intent2,
                        attempt_id,
                        user_id,
                        guest_device.as_deref(),
                        on_progress,
                    )
                    .await
            }
            MediaKind::Video => {
                media2
                    .generate_video(
                        &save_ctx2.pool,
                        &intent2,
                        attempt_id,
                        user_id,
                        guest_device.as_deref(),
                        on_progress,
                    )
                    .await
            }
        };
        // Simpan pesan asisten (sukses: teks balasan + kaitan media;
        // gagal: teks error lokal, tanpa lampiran), lalu kirim teksnya
        // sebagai delta supaya stream tidak dianggap kosong.
        let text: String = match &result {
            Ok(generated) => {
                tracing::info!(
                    "media generate selesai ({kind:?}): {} ({} byte, {})",
                    generated.filename,
                    generated.size,
                    generated.mime
                );
                let reply = media_intent::reply_text(&kind, &locale2);
                let est = tokens::estimate_tokens(reply);
                match save_assistant_message(&save_ctx2, reply, est).await {
                    Ok(Some(mid)) => {
                        attach_generated_media(&save_ctx2, mid, generated.upload_id).await;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::error!("media generate: gagal simpan balasan: {e:?}");
                    }
                }
                reply.to_string()
            }
            Err(e) => {
                tracing::warn!("media generate gagal ({kind:?}): {e}");
                let text = media_intent::failure_text(e.to_failure(), &kind, &locale2);
                let est = tokens::estimate_tokens(text);
                if let Err(e2) = save_assistant_message(&save_ctx2, text, est).await {
                    tracing::error!("media generate: gagal simpan pesan error: {e2:?}");
                }
                text.to_string()
            }
        };
        let delta = serde_json::json!({
            "choices": [{ "delta": { "content": text } }],
        });
        let _ = tx
            .send(Event::default().data(delta.to_string()))
            .await;
        let _ = tx.send(Event::default().data("[DONE]")).await;
    });
    let event_stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|item| (Ok::<Event, std::convert::Infallible>(item), rx))
    });
    Ok(Sse::new(event_stream).into_response())
}

/// Jalur media non-stream (stream=false): generate sinkron, simpan
/// pesan asisten + kaitan media, balas JSON (bentuk sama seperti
/// non-stream teks + `attachments` + `conversation_id`).
async fn media_chat_once(
    save_ctx: &Arc<SaveContext>,
    ctx: &upstream::ChatContext,
    media: &Muse2ApiMedia,
    intent: &media_intent::MediaIntent,
    locale: &str,
) -> AppResult<Response> {
    let kind = intent.kind;
    let result = match kind {
        MediaKind::Image => {
            media
                .generate_image(
                    &save_ctx.pool,
                    intent,
                    ctx.attempt_id,
                    ctx.user_id,
                    ctx.guest_device_id.as_deref(),
                    |_| {},
                )
                .await
        }
        MediaKind::Video => {
            media
                .generate_video(
                    &save_ctx.pool,
                    intent,
                    ctx.attempt_id,
                    ctx.user_id,
                    ctx.guest_device_id.as_deref(),
                    |_| {},
                )
                .await
        }
    };
    let (text, upload_id) = match result {
        Ok(generated) => (
            media_intent::reply_text(&kind, locale).to_string(),
            Some(generated.upload_id),
        ),
        Err(e) => {
            tracing::warn!("media generate gagal ({kind:?}): {e}");
            (
                media_intent::failure_text(e.to_failure(), &kind, locale).to_string(),
                None,
            )
        }
    };
    let est = tokens::estimate_tokens(&text);
    let saved_id = save_assistant_message(save_ctx, &text, est).await?;
    let mut attachments: Vec<models::AttachmentMeta> = Vec::new();
    if let (Some(mid), Some(uid)) = (saved_id, upload_id) {
        attach_generated_media(save_ctx, mid, uid).await;
        let atts =
            models::list_attachments_for_messages(&save_ctx.pool, std::slice::from_ref(&mid))
                .await?;
        attachments = atts.get(&mid).cloned().unwrap_or_default();
    }
    let usage = json!({
        "prompt_tokens": save_ctx.prompt_tokens,
        "completion_tokens": est,
        "total_tokens": save_ctx.prompt_tokens + est,
        "note": "Token adalah estimasi AiSenpai, bukan hitungan resmi upstream."
    });
    Ok(Json(json!({
        "choices": [{ "message": { "role": "assistant", "content": text } }],
        // Jalur media hanya untuk login (tamu ephemeral dilewati di
        // chat()) — conversation selalu Some di sini.
        "conversation_id": save_ctx.conversation_id.map(|id| id.to_string()),
        "attachments": attachments,
        "usage": usage,
    }))
    .into_response())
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
        // Tamu ephemeral: conversation_id null + flag ephemeral.
        if tx
            .send(
                Event::default()
                    .event("meta")
                    .data(meta_event_data(save_ctx2.conversation_id, save_ctx2.ephemeral)),
            )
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
    // Tamu ephemeral (migrasi 0006): tidak ada conversation yang
    // tersimpan — daftar selalu kosong (bukan error).
    let list = match caller {
        Caller::User { user, .. } => {
            models::list_conversations_for_user(&state.pool, user.id).await?
        }
        Caller::Guest { .. } => Vec::new(),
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
    // Tamu ephemeral (migrasi 0006): tidak ada conversation yang bisa
    // dimuat — selalu 404 (riwayat tamu hanya ada di client).
    if matches!(caller, Caller::Guest { .. }) {
        return Err(AppError::NotFound(
            "conversation tidak ditemukan (chat tamu bersifat ephemeral dan tidak tersimpan)".to_string(),
        ));
    }
    let conversation = match &caller {
        Caller::User { user, .. } => {
            models::find_conversation_for_user(&state.pool, id, user.id).await?
        }
        Caller::Guest { .. } => None,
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
    // Tamu ephemeral (migrasi 0006): tidak ada yang bisa dihapus.
    if matches!(caller, Caller::Guest { .. }) {
        return Err(AppError::NotFound(
            "conversation tidak ditemukan".to_string(),
        ));
    }
    let deleted = match &caller {
        Caller::User { user, .. } => {
            models::soft_delete_conversation(&state.pool, id, Some(user.id), None).await?
        }
        Caller::Guest { .. } => false,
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
    let limit = lim.weekly_token_limit;
    // Sisa = limit - terpakai (clamp 0, null bila tanpa limit); persen
    // dibulatkan ke bawah, 0 bila tanpa limit.
    let remaining = limit.map(|l| (l - total).max(0));
    let percent_used = match limit {
        Some(l) if l > 0 => ((total * 100) / l).clamp(0, 100) as i32,
        Some(_) => 100,
        None => 0,
    };
    Ok(Json(json!({
        "week_start": limits::current_week_start().to_string(),
        "total_tokens_estimated": total,
        "limit": limit,
        "remaining_tokens": remaining,
        "percent_used": percent_used,
        "reset_at": limits::next_week_start().to_string(),
        "role": lim.role,
        "note": "Token adalah estimasi, bukan hitungan resmi upstream."
    })))
}
