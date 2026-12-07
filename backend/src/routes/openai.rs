// Endpoint gaya OpenAI — dipakai agent lain (Hermes, dll) maupun web kita.
// Modul 1 baru: GET /v1/models (+ /api/models, route yang sama).
// POST /v1/chat/completions menyusul di modul chat (butuh auth API key + limit).

use axum::extract::State;
use axum::Json;
use serde_json::json;

use super::AppState;
use crate::error::AppResult;
use crate::models;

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
