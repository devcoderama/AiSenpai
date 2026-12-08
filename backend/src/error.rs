// AppError — semua error handler dibalas sebagai JSON yang sama:
//   {"error": {"code": "...", "message": "..."}}
// supaya client (web/Android/Hermes) tidak perlu menebak-nebak format.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug)]
pub enum AppError {
    /// 500 — query DB gagal, upstream down, dan sejenisnya.
    Internal(String),
    /// 400 — input client tidak valid.
    BadRequest(String),
    /// 401 — belum login / token salah.
    Unauthorized,
    /// 403 — sudah login tapi bukan admin (Modul 8).
    Forbidden(String),
    /// 404 — resource tidak ada.
    NotFound(String),
    /// 409 — konflik state (mis. hapus cookie yang masih dirujuk
    /// assignment, Modul 10).
    Conflict(String),
    /// 429 — kuota token mingguan habis (login) atau jatah tamu habis.
    QuotaExceeded,
    /// 429 — kuota akun upstream (muse.ai) habis (Modul 10 native).
    UpstreamQuota(String),
    /// 502 — upstream bermasalah (sesi cookie mati, browser gagal).
    BadGateway(String),
    /// 503 — layanan upstream belum tersedia / sibuk (tidak ada cookie
    /// sehat, antre cookie penuh).
    ServiceUnavailable(String),
    /// 504 — upstream tidak merespons dalam batas waktu.
    GatewayTimeout(String),
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        AppError::Internal(format!("database error: {err}"))
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            AppError::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, "internal_error", msg),
            AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, "invalid_input", msg),
            AppError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "login dulu".to_string(),
            ),
            AppError::Forbidden(msg) => (StatusCode::FORBIDDEN, "forbidden", msg),
            AppError::NotFound(msg) => (StatusCode::NOT_FOUND, "not_found", msg),
            AppError::Conflict(msg) => (StatusCode::CONFLICT, "conflict", msg),
            AppError::QuotaExceeded => (
                StatusCode::TOO_MANY_REQUESTS,
                "quota_exceeded",
                "kuota token minggu ini habis".to_string(),
            ),
            AppError::UpstreamQuota(msg) => (
                StatusCode::TOO_MANY_REQUESTS,
                "upstream_quota_exceeded",
                msg,
            ),
            AppError::BadGateway(msg) => (StatusCode::BAD_GATEWAY, "bad_gateway", msg),
            AppError::ServiceUnavailable(msg) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "service_unavailable",
                msg,
            ),
            AppError::GatewayTimeout(msg) => (
                StatusCode::GATEWAY_TIMEOUT,
                "gateway_timeout",
                msg,
            ),
        };
        let body = Json(json!({ "error": { "code": code, "message": message } }));
        (status, body).into_response()
    }
}

// Supaya handler bisa pakai `?` dan mengembalikan Result<_, AppError>.
pub type AppResult<T> = Result<T, AppError>;
