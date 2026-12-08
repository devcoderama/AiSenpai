// Endpoint gaya OpenAI — dipakai agent lain (Hermes, dll) maupun web kita.
//   GET  /v1/models           (Modul 1, publik)
//   GET  /v1/models/{id}      (Docs API, 8 Des 2026 — probe satu model)
//   POST /v1/chat/completions (Modul 5, auth API key sk-aisenpai-...)
// Perbedaan dengan POST /api/chat:
// - /v1/* STATELESS: tidak ada conversation_id, tidak ada history yang
//   disimpan — client mengirim seluruh messages[] setiap request.
// - Auth HANYA API key. JWT login TIDAK berlaku di sini, dan API key
//   TIDAK berlaku di /api/* — sengaja dipisah.
// - Limit token tetap mengikuti role PEMILIK key.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::header::HeaderMap;
use axum::response::sse::Event;
use axum::response::{IntoResponse, Response, Sse};
use axum::Json;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::AppState;
use crate::auth;
use crate::error::{AppError, AppResult};
use crate::models;
use crate::services::{limits, upstream};
use crate::tokens;

/// GET /v1/models dan GET /api/models.
/// Balas format OpenAI: {"object": "list", "data": [...]}, tiap item:
/// {"id": "muse-spark", "object": "model", "owned_by": "muse",
///  "display_name": "Muse Spark", "status": "available"}.
/// Yang `coming_soon` ikut terdaftar (dengan statusnya) — client tidak
/// boleh mengirimnya ke /v1/chat/completions.
pub async fn list_models(State(state): State<AppState>) -> AppResult<Json<serde_json::Value>> {
    let rows = models::list_models(&state.pool).await?;
    let data: Vec<serde_json::Value> = rows
        .iter()
        .map(|m| {
            json!({
                "id": m.slug,
                "object": "model",
                "owned_by": m.provider,
                "display_name": m.display_name,
                "status": m.status,
            })
        })
        .collect();
    Ok(Json(json!({ "object": "list", "data": data })))
}

/// GET /v1/models/{id} — satu model, bentuk sama seperti item list.
/// Dipakai router/client yang mem-probe satu model sebelum chat
/// (mis. 9Router saat import provider). Model `coming_soon` tetap
/// dikembalikan (dengan statusnya); client tidak boleh mengirimnya
/// ke /v1/chat/completions.
pub async fn get_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let m = models::find_model_full(&state.pool, &id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("model {id} tidak ditemukan")))?;
    Ok(Json(json!({
        "id": m.slug,
        "object": "model",
        "owned_by": m.provider,
        "display_name": m.display_name,
        "status": m.status,
    })))
}

// ---------------------------------------------------------------------------
// POST /v1/chat/completions
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct ChatCompletionMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Deserialize)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatCompletionMessage>,
    /// Default true — mengikuti perilaku umum client OpenAI.
    #[serde(default = "default_true")]
    pub stream: bool,
    /// Diterima supaya client OpenAI tidak error, tapi TIDAK diteruskan
    /// ke upstream (muse2api tidak menjamin parameter ini).
    #[serde(default)]
    #[allow(dead_code)]
    pub temperature: Option<f64>,
    #[serde(default)]
    #[allow(dead_code)]
    pub max_tokens: Option<i64>,
}

fn default_true() -> bool {
    true
}

/// Pemilik key yang sudah diautentikasi + batasnya.
struct ApiKeyCaller {
    user: models::User,
    limits: limits::EffectiveLimits,
    key_id: uuid::Uuid,
}

async fn resolve_api_key(state: &AppState, headers: &HeaderMap) -> AppResult<ApiKeyCaller> {
    let header = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or(AppError::Unauthorized)?;
    let key = header
        .strip_prefix("Bearer ")
        .ok_or(AppError::Unauthorized)?;
    if !key.starts_with("sk-aisenpai-") {
        // JWT login atau key lain TIDAK berlaku di /v1/*.
        return Err(AppError::Unauthorized);
    }
    let key_hash = auth::sha256_hex(key);
    let owner = models::find_active_api_key(&state.pool, &key_hash)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let user = models::find_user_by_id(&state.pool, owner.user_id)
        .await?
        .ok_or(AppError::Unauthorized)?;
    if user.is_banned {
        return Err(AppError::Unauthorized);
    }
    let lim = limits::effective_limits(&state.pool, user.id).await?;
    Ok(ApiKeyCaller {
        user,
        limits: lim,
        key_id: owner.key_id,
    })
}

/// Catat pemakaian token + waktu pemakaian key terakhir sesudah jawaban
/// lengkap. Dipanggil sekali per request /v1/chat/completions.
async fn record_v1_usage(
    pool: &sqlx::PgPool,
    user_id: uuid::Uuid,
    key_id: uuid::Uuid,
    total_tokens: i64,
) {
    if total_tokens > 0 {
        let mut tx = match pool.begin().await {
            Ok(tx) => tx,
            Err(e) => {
                tracing::error!("gagal mulai transaksi catat usage /v1: {e}");
                return;
            }
        };
        if let Err(e) = limits::add_usage(&mut tx, user_id, total_tokens).await {
            tracing::error!("gagal catat usage /v1: {e:?}");
            return;
        }
        if let Err(e) = tx.commit().await {
            tracing::error!("gagal commit usage /v1: {e}");
            return;
        }
    }
    if let Err(e) = models::touch_api_key(pool, key_id).await {
        tracing::error!("gagal catat last_used_at key: {e}");
    }
}

pub async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ChatCompletionRequest>,
) -> AppResult<Response> {
    let caller = resolve_api_key(&state, &headers).await?;

    // 1. Validasi model — hanya yang status='available'.
    let model = models::find_model(&state.pool, &req.model)
        .await?
        .ok_or_else(|| AppError::BadRequest(format!("model {} tidak ditemukan", req.model)))?;
    if model.status != "available" {
        return Err(AppError::BadRequest(format!(
            "model {} belum tersedia (coming soon)",
            req.model
        )));
    }

    // 2. Validasi pesan: tidak kosong, role OpenAI saja.
    if req.messages.is_empty() {
        return Err(AppError::BadRequest(
            "messages tidak boleh kosong".to_string(),
        ));
    }
    for m in &req.messages {
        if m.role != "system" && m.role != "user" && m.role != "assistant" {
            return Err(AppError::BadRequest(format!(
                "role {} tidak dikenal",
                m.role
            )));
        }
        if m.content.trim().is_empty() {
            return Err(AppError::BadRequest(
                "content pesan tidak boleh kosong".to_string(),
            ));
        }
    }

    // 3. Batas panjang pesan mengikuti paket pemilik key.
    if let Some(max) = caller.limits.max_message_chars {
        for m in &req.messages {
            if m.content.chars().count() as i32 > max {
                return Err(AppError::BadRequest(format!(
                    "pesan terlalu panjang (max {max} karakter untuk paket ini)"
                )));
            }
        }
    }

    // 4. Estimasi token prompt + cek kuota mingguan pemilik key.
    let upstream_messages: Vec<upstream::UpstreamMessage> = req
        .messages
        .iter()
        .map(|m| upstream::UpstreamMessage {
            role: m.role.clone(),
            content: m.content.clone(),
        })
        .collect();
    let prompt_estimate: i64 = upstream_messages
        .iter()
        .map(|m| tokens::estimate_tokens(&m.content))
        .sum();
    limits::check_quota(&state.pool, caller.user.id, prompt_estimate).await?;

    let usage_ctx = Arc::new((
        state.pool.clone(),
        caller.user.id,
        caller.key_id,
        prompt_estimate,
    ));
    // Konteks pemanggil untuk client native (alokasi cookie, §5 desain).
    // /v1 stateless: tanpa conversation, pin tidak disimpan.
    let ctx = upstream::ChatContext {
        user_id: Some(caller.user.id),
        role: caller.limits.role.clone(),
        conversation_id: None,
        // /v1 tidak punya pesan untuk dikaitkan gambar — attempt tetap
        // diberi id (dipakai native sebagai kunci internal saja).
        attempt_id: Uuid::new_v4(),
        guest_device_id: None,
    };
    if req.stream {
        let stream = state
            .upstream
            .chat_completions_stream(&model.upstream_model, &upstream_messages, &ctx)
            .await
            .map_err(|e| e.to_app_error())?;
        // Pola yang sama dengan /api/chat (routes/chat.rs): teruskan tiap
        // baris SSE upstream ke client, rangkai jawaban, catat usage
        // sesudah stream selesai. Bedanya: tidak ada conversation yang
        // disimpan — /v1/* stateless.
        let (tx, rx) = mpsc::channel::<Event>(32);
        let ctx2 = Arc::clone(&usage_ctx);
        tokio::spawn(async move {
            let mut stream = stream;
            let mut buffer = String::new();
            let mut full_answer = String::new();
            while let Some(item) = stream.next().await {
                let Ok(bytes) = item else { break };
                let Ok(text) = std::str::from_utf8(&bytes).map(|s| s.to_string()) else {
                    continue;
                };
                buffer.push_str(&text);
                while let Some(pos) = buffer.find('\n') {
                    let line: String = buffer.drain(..=pos).collect();
                    let line = line.trim_end().to_string();
                    if line.is_empty() {
                        continue;
                    }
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
                        break;
                    }
                    if is_done {
                        break;
                    }
                }
            }
            let completion_estimate = tokens::estimate_tokens(&full_answer);
            record_v1_usage(&ctx2.0, ctx2.1, ctx2.2, ctx2.3 + completion_estimate).await;
        });
        let event_stream = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv()
                .await
                .map(|item| (Ok::<Event, std::convert::Infallible>(item), rx))
        });
        Ok(Sse::new(event_stream).into_response())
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
        record_v1_usage(
            &state.pool,
            caller.user.id,
            caller.key_id,
            prompt_estimate + completion_estimate,
        )
        .await;
        let usage = json!({
            "prompt_tokens": prompt_estimate,
            "completion_tokens": completion_estimate,
            "total_tokens": prompt_estimate + completion_estimate,
            "note": "Token adalah estimasi AiSenpai, bukan hitungan resmi upstream."
        });
        let mut out = value.clone();
        if let Some(obj) = out.as_object_mut() {
            obj.insert("usage".to_string(), usage);
        }
        Ok(Json(out).into_response())
    }
}
