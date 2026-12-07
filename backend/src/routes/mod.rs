// Router utama — gabung semua route + AppState (PgPool yang dibagikan).
// Modul 1: /healthz + GET /api/models + GET /v1/models.
// Route lain (auth/chat/keys/payments/admin) masih kerangka TODO.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use sqlx::PgPool;

pub mod admin;
pub mod auth;
pub mod chat;
pub mod keys;
pub mod openai;
pub mod payments;

/// State yang dibawa setiap handler. PgPool itu Clone, jadi router bisa
/// membagikannya ke semua request tanpa Mutex.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
}

pub fn router(pool: PgPool) -> Router {
    let state = AppState { pool };
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/models", get(openai::list_models))
        .route("/v1/models", get(openai::list_models))
        .with_state(state)
}

/// GET /healthz — cek server + database hidup.
/// Balas 200 {"status":"ok"} bila `SELECT 1` ke Postgres berhasil,
/// 503 {"status":"error"} bila database tidak terjangkau.
async fn healthz(State(state): State<AppState>) -> (StatusCode, Json<serde_json::Value>) {
    match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.pool)
        .await
    {
        Ok(_) => (StatusCode::OK, Json(json!({ "status": "ok" }))),
        Err(e) => {
            tracing::error!("healthz: database tidak terjangkau: {e}");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "status": "error", "detail": "database tidak terjangkau" })),
            )
        }
    }
}
