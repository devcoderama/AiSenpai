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
// - Tool calling (8 Des 2026, emulasi — services/tool_emulation.rs):
//   upstream text-only, jadi `tools` diterjemahkan jadi instruksi
//   prompt + balasan JSON model di-parse kembali jadi `tool_calls`
//   OpenAI-compatible. Backend TIDAK mengeksekusi tool apa pun;
//   eksekusi tetap di client agen.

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
use crate::services::tool_emulation;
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

/// Satu tool call yang masuk dari client (di pesan assistant).
/// `arguments` diterima sebagai Value (string JSON maupun objek)
/// lalu di-stringify saat diterjemahkan ke history upstream.
#[derive(Debug, Deserialize)]
pub struct IncomingToolCall {
    #[serde(default)]
    pub id: Option<String>,
    pub function: IncomingToolCallFunction,
}

#[derive(Debug, Deserialize)]
pub struct IncomingToolCallFunction {
    pub name: String,
    #[serde(default)]
    pub arguments: serde_json::Value,
}

#[derive(Debug, Deserialize)]
pub struct ChatCompletionMessage {
    pub role: String,
    /// None = tidak ada teks (boleh untuk assistant yang berisi
    /// tool_calls; system/user/tool wajib berisi teks).
    #[serde(default)]
    pub content: Option<String>,
    /// Hanya di pesan assistant (request lanjutan sesudah tool call).
    #[serde(default)]
    pub tool_calls: Option<Vec<IncomingToolCall>>,
    /// Hanya di pesan role "tool" (hasil eksekusi dari client).
    #[serde(default)]
    pub tool_call_id: Option<String>,
}

/// Satu definisi tool gaya OpenAI.
#[derive(Debug, Deserialize)]
pub struct ToolDefRequest {
    #[serde(rename = "type", default)]
    pub tool_type: Option<String>,
    pub function: ToolFunctionRequest,
}

#[derive(Debug, Deserialize)]
pub struct ToolFunctionRequest {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub parameters: Option<serde_json::Value>,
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
    /// Definisi tool (emulasi, lihat tool_emulation.rs). Kosong /
    /// tidak ada = mode chat biasa seperti sebelumnya.
    #[serde(default)]
    pub tools: Option<Vec<ToolDefRequest>>,
    /// "auto" | "none" | "required" | {"type":"function",
    /// "function":{"name": "..."}}. Default "auto" bila tools ada.
    #[serde(default)]
    pub tool_choice: Option<serde_json::Value>,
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

/// Petakan pesan request ke bentuk penerjemah history
/// (tool_emulation::translate_history).
fn to_incoming(messages: &[ChatCompletionMessage]) -> Vec<tool_emulation::IncomingMessage> {
    messages
        .iter()
        .map(|m| tool_emulation::IncomingMessage {
            role: m.role.clone(),
            content: m.content.clone(),
            tool_calls: m
                .tool_calls
                .as_ref()
                .map(|cs| {
                    cs.iter()
                        .map(|c| tool_emulation::IncomingCall {
                            id: c.id.clone(),
                            name: c.function.name.clone(),
                            arguments_json: match &c.function.arguments {
                                serde_json::Value::String(s) => s.clone(),
                                v => serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string()),
                            },
                        })
                        .collect()
                })
                .unwrap_or_default(),
            tool_call_id: m.tool_call_id.clone(),
        })
        .collect()
}

/// SSE dari daftar payload JSON yang sudah jadi (jalur tools aktif):
/// tiap payload satu `data: ...`, ditutup `data: [DONE]`.
fn synthetic_sse(
    chunks: Vec<serde_json::Value>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let mut events: Vec<Result<Event, std::convert::Infallible>> = chunks
        .into_iter()
        .map(|c| Ok(Event::default().data(c.to_string())))
        .collect();
    events.push(Ok(Event::default().data("[DONE]")));
    Sse::new(futures_util::stream::iter(events))
}

/// Ambil teks jawaban dari respons chat.completion upstream
/// (muse2api maupun native mengembalikan bentuk yang sama).
fn extract_message_content(value: &serde_json::Value) -> String {
    value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string()
}

/// Id + created respons: pakai dari upstream bila ada, kalau tidak
/// buat baru (dipakai respons tool call sintetis).
fn resp_id_and_created(value: &serde_json::Value) -> (String, i64) {
    let id = value
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("chatcmpl-{}", Uuid::new_v4()));
    let created = value
        .get("created")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    (id, created)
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
    //    Assistant boleh tanpa teks bila membawa tool_calls; pesan
    //    role "tool" (hasil eksekusi dari client) wajib berisi teks.
    if req.messages.is_empty() {
        return Err(AppError::BadRequest(
            "messages tidak boleh kosong".to_string(),
        ));
    }
    for m in &req.messages {
        if m.role != "system"
            && m.role != "user"
            && m.role != "assistant"
            && m.role != "tool"
        {
            return Err(AppError::BadRequest(format!(
                "role {} tidak dikenal",
                m.role
            )));
        }
        let text = m.content.as_deref().unwrap_or("").trim();
        let has_calls = m.tool_calls.as_ref().is_some_and(|c| !c.is_empty());
        match m.role.as_str() {
            "assistant" => {
                if text.is_empty() && !has_calls {
                    return Err(AppError::BadRequest(
                        "content pesan assistant tidak boleh kosong tanpa tool_calls".to_string(),
                    ));
                }
            }
            _ => {
                if text.is_empty() {
                    return Err(AppError::BadRequest(
                        "content pesan tidak boleh kosong".to_string(),
                    ));
                }
            }
        }
    }

    // 2b. Validasi tools + tool_choice (emulasi, tool_emulation.rs).
    //     tools kosong/tidak ada = mode chat biasa seperti sebelumnya.
    let tool_defs: Vec<tool_emulation::ToolDef> = req
        .tools
        .as_ref()
        .map(|ts| {
            ts.iter()
                .map(|t| tool_emulation::ToolDef {
                    name: t.function.name.clone(),
                    description: t.function.description.clone(),
                    parameters: t.function.parameters.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(ts) = &req.tools {
        for t in ts {
            if let Some(ty) = &t.tool_type {
                if ty != "function" {
                    return Err(AppError::BadRequest(format!(
                        "type tool '{ty}' tidak didukung (hanya \"function\")"
                    )));
                }
            }
        }
    }
    if let Err(e) = tool_emulation::validate_tools(&tool_defs) {
        return Err(AppError::BadRequest(e));
    }
    let tool_choice = match &req.tool_choice {
        Some(v) => tool_emulation::parse_tool_choice(v, &tool_defs)
            .map_err(AppError::BadRequest)?,
        None => tool_emulation::ToolChoice::Auto,
    };
    // tools dideklarasi tapi tool_choice "none" = abaikan tools.
    let tools_active = !tool_defs.is_empty()
        && !matches!(tool_choice, tool_emulation::ToolChoice::None);
    if tool_defs.is_empty()
        && matches!(
            tool_choice,
            tool_emulation::ToolChoice::Required
                | tool_emulation::ToolChoice::Function(_)
        )
    {
        return Err(AppError::BadRequest(
            "tool_choice meminta tool tapi tidak ada tools yang dideklarasi".to_string(),
        ));
    }

    // 3. /v1 TIDAK punya batas panjang per pesan (keputusan Rams 8 Des
    //    sore): agen seperti Hermes mengirim system prompt ribuan
    //    karakter, dan itu wajar. Pembatasnya adalah kuota token
    //    mingguan pemilik key (langkah 4) — makin panjang request,
    //    makin cepat kuota habis. Batas 4.000 karakter free tetap
    //    berlaku di chat web (/api/chat).

    // 4. Estimasi token prompt + cek kuota mingguan pemilik key.
    //    History diterjemahkan ke teks upstream (pesan tool /
    //    assistant tool_calls jadi baris deskriptor), lalu blok
    //    instruksi tool DITEMPEL DI AWAL pesan user terakhir (bukan
    //    dikirim sebagai pesan system — muse2api tidak meneruskan
    //    pesan system ke model, terbukti tes live 8 Des 15:22 WIB:
    //    instruksi "PISANG" di system diabaikan total; dibaca
    //    sebelum pertanyaan supaya model pakai frame tool dulu).
    //    Estimasi ikut menghitung blok itu.
    let mut upstream_messages: Vec<upstream::UpstreamMessage> =
        tool_emulation::translate_history(&to_incoming(&req.messages));
    if tools_active {
        tool_emulation::attach_tool_instruction(&mut upstream_messages, &tool_defs, &tool_choice);
    }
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
        // /v1 selalu user login (API key) — bukan tamu ephemeral.
        ephemeral: false,
        client_thread_id: None,
    };
    // 5. Jalur tools aktif (emulasi): panggil upstream SEKALI tanpa
    //    streaming — parse tool call butuh teks lengkap. stream=true
    //    tetap dibalas SSE, tapi chunk-nya dirakit dari teks lengkap
    //    (bukan token demi token). Parse/validasi gagal -> balasan
    //    teks biasa (jangan gagalkan request).
    if tools_active {
        let value = state
            .upstream
            .chat_completions_once(&model.upstream_model, &upstream_messages, &ctx)
            .await
            .map_err(|e| e.to_app_error())?;
        let content = extract_message_content(&value);
        let completion_estimate = tokens::estimate_tokens(&content);
        let (resp_id, created) = resp_id_and_created(&value);
        let usage = json!({
            "prompt_tokens": prompt_estimate,
            "completion_tokens": completion_estimate,
            "total_tokens": prompt_estimate + completion_estimate,
            "note": "Token adalah estimasi AiSenpai, bukan hitungan resmi upstream."
        });
        // Parse balasan jadi tool_calls: JSON dulu (bila model mau),
        // lalu baris PERINTAH:/BACA: (konvensi yang dipatuhi model —
        // lihat parse_command_lines). Satu call per balasan.
        let parsed = tool_emulation::parse_tool_calls(&content, &tool_defs)
            .or_else(|| tool_emulation::parse_command_lines(&content, &tool_defs));
        match parsed {
            Some(parsed) => {
                let leftover = if parsed.leftover_text.is_empty() {
                    None
                } else {
                    Some(parsed.leftover_text.clone())
                };
                record_v1_usage(
                    &state.pool,
                    caller.user.id,
                    caller.key_id,
                    prompt_estimate + completion_estimate,
                )
                .await;
                if req.stream {
                    let [d, f] = tool_emulation::build_tool_chunks(
                        &resp_id,
                        created,
                        &req.model,
                        &parsed.calls,
                        leftover,
                    );
                    return Ok(synthetic_sse(vec![d, f]).into_response());
                }
                let out = tool_emulation::build_tool_completion(
                    &resp_id,
                    created,
                    &req.model,
                    &parsed.calls,
                    leftover,
                    usage,
                );
                return Ok(Json(out).into_response());
            }
            None => {
                record_v1_usage(
                    &state.pool,
                    caller.user.id,
                    caller.key_id,
                    prompt_estimate + completion_estimate,
                )
                .await;
                if req.stream {
                    let [d, f] = tool_emulation::build_text_chunks(
                        &resp_id, created, &req.model, &content,
                    );
                    return Ok(synthetic_sse(vec![d, f]).into_response());
                }
                let mut out = value.clone();
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("usage".to_string(), usage);
                }
                return Ok(Json(out).into_response());
            }
        }
    }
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
        let content = extract_message_content(&value);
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
