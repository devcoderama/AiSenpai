// Router utama — gabung semua route + AppState (PgPool + Config).
// Modul 1: /healthz + GET /api/models + GET /v1/models.
// Modul 2: POST /api/auth/* (email OTP, refresh, logout, migrate-guest).
// Modul 5: /api/keys (buat/daftar/cabut API key) + POST /v1/chat/completions.
// Modul 7: /api/payments/* (Tokopay) + poller 1 menit (webhook dihapus 8 Des 2026).
// Modul 8: /api/admin/* (role admin saja) + audit log.
// Route lain (chat/keys/admin) masih kerangka TODO.

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use sqlx::PgPool;

use crate::config::Config;
use crate::services::upstream::UpstreamClient;

pub mod admin;
pub mod admin_plans;
pub mod auth;
pub mod chat;
pub mod keys;
pub mod oauth;
pub mod openai;
pub mod payments;
pub mod uploads;

/// State yang dibawa setiap handler. PgPool dan Config itu Clone
/// (Config dibungkus Arc), jadi router bisa membagikannya ke semua
/// request tanpa Mutex.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<Config>,
    /// Client upstream yang dipakai chat (dipilih dari UPSTREAM_MODE
    /// saat server start; default muse2api — Modul 10).
    pub upstream: UpstreamClient,
}

pub fn router(pool: PgPool, config: Config) -> Router {
    let upstream = UpstreamClient::from_config(&config, pool.clone());
    let state = AppState {
        pool,
        config: Arc::new(config),
        upstream,
    };
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/models", get(openai::list_models))
        .route("/v1/models", get(openai::list_models))
        .route("/v1/models/{id}", get(openai::get_model))
        .route("/api/auth/google", get(oauth::google_start))
        .route("/api/auth/google/callback", get(oauth::google_callback))
        .route("/api/auth/github", get(oauth::github_start))
        .route("/api/auth/github/callback", get(oauth::github_callback))
        .route("/api/auth/email/start", post(auth::email_start))
        .route("/api/auth/email/finish", post(auth::email_finish))
        .route("/api/auth/refresh", post(auth::refresh))
        .route("/api/auth/logout", post(auth::logout))
        .route("/api/auth/me", get(auth::me))
        .route("/api/auth/migrate-guest", post(auth::migrate_guest))
        .route("/api/keys", post(keys::create_key).get(keys::list_keys))
        .route("/api/keys/{id}", axum::routing::delete(keys::revoke_key))
        .route("/v1/chat/completions", post(openai::chat_completions))
        .route("/api/chat", post(chat::chat))
        // Lampiran chat (8 Des 2026): upload dimatikan dari body limit
        // default Axum (2 MB) — batas ukuran ditegakkan sendiri per jenis
        // file di handler (gambar 10 MB / video 100 MB / lain 25 MB).
        .route(
            "/api/uploads",
            post(uploads::upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/uploads/{id}", get(uploads::serve))
        .route("/api/conversations", get(chat::list_conversations))
        .route(
            "/api/conversations/{id}",
            get(chat::get_conversation).delete(chat::delete_conversation),
        )
        .route("/api/usage", get(chat::usage))
        .route("/api/payments/create", post(payments::create_payment))
        .route("/api/payments", get(payments::list_payments))
        .route("/api/payments/{id}", get(payments::get_payment))
        .route("/api/payments/{id}/check", post(payments::check_payment))
        // Paket + metode pembayaran publik (migrasi 0007, tanpa auth admin).
        .route("/api/plans", get(admin_plans::list_plans_public))
        .route(
            "/api/payment-methods",
            get(admin_plans::list_payment_methods_public),
        )
        // Admin: CRUD paket + metode pembayaran (migrasi 0007).
        .route(
            "/api/admin/plans",
            get(admin_plans::list_plans).post(admin_plans::create_plan),
        )
        .route(
            "/api/admin/plans/{slug}",
            axum::routing::patch(admin_plans::patch_plan)
                .delete(admin_plans::delete_plan),
        )
        .route(
            "/api/admin/payment-methods",
            get(admin_plans::list_payment_methods).post(admin_plans::create_payment_method),
        )
        .route(
            "/api/admin/payment-methods/{code}",
            axum::routing::patch(admin_plans::patch_payment_method),
        )
        .route("/api/admin/users", get(admin::list_users))
        .route("/api/admin/users/{id}/role", post(admin::change_role))
        // Modul 10: kelola cookie upstream (role admin saja).
        .route("/api/admin/cookies", get(admin::list_cookies).post(admin::add_cookie))
        .route("/api/admin/cookies/{id}", get(admin::get_cookie).patch(admin::patch_cookie).delete(admin::delete_cookie))
        .route("/api/admin/cookies/{id}/guest-users", get(admin::list_cookie_guest_users))
        .route("/api/admin/cookies/{id}/header", post(admin::replace_cookie_header))
        .route("/api/admin/cookies/{id}/test", post(admin::test_cookie))
        .route("/api/admin/cookies/{id}/test-chat", post(admin::test_chat_cookie))
        .route("/api/admin/cookies/{id}/usage", get(admin::get_cookie_usage))
        .route("/api/admin/cookies/usage-refresh", post(admin::refresh_all_cookie_usage))
        .route("/api/admin/cookies/{id}/refresh", post(admin::refresh_cookie))
        .route("/api/admin/users/{id}/cookies", get(admin::list_user_cookies).post(admin::add_user_cookie))
        .route("/api/admin/users/{id}/cookies/{cookie_id}", axum::routing::delete(admin::remove_user_cookie))
        .route("/api/admin/payments", get(admin::list_payments))
        .route("/api/admin/usage", get(admin::usage))
        .route("/api/admin/audit-logs", get(admin::list_audit_logs))
        // Log upstream chat native (migrasi 0010, permintaan Rams).
        .route("/api/admin/upstream-logs", get(admin::list_upstream_logs))
        .route("/api/admin/upstream-logs/{id}", get(admin::get_upstream_log))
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
