// Middleware auth — ubah kredensial login menjadi `AuthUser` yang bisa
// dipakai handler. Dipakai endpoint yang butuh login (mis.
// /api/auth/migrate-guest). Route /v1/* pakai API key (modul
// berikutnya) — bukan middleware ini.
//
// Dual auth (cookie auth): access JWT diterima dari DUA sumber —
// header `Authorization: Bearer` (didahulukan) ATAU cookie HttpOnly
// `aisenpai_access` (lihat middleware/cookies.rs). Request MUTASI
// (POST/PUT/PATCH/DELETE) yang diautentikasi via cookie WAJIB lolos
// cek Origin/Referer (anti-CSRF); GET read-only tidak perlu; Bearer
// tidak kena cek ini (kebal CSRF).

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use uuid::Uuid;

use super::super::routes::AppState;
use super::cookies::{self, AuthSource};
use crate::auth;
use crate::error::AppError;
use crate::models;

/// User yang sudah login (dari JWT + dicek ulang ke DB supaya role
/// terbaru + status banned selalu benar, bukan dari klaim token lama).
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub email: String,
    pub role: String,
    /// true bila request ini diautentikasi lewat cookie (bukan Bearer).
    /// Saat ini hanya untuk observability/dokumentasi — aturan CSRF
    /// sudah ditegakkan di extractor; handler boleh memakainya nanti.
    #[allow(dead_code)]
    pub via_cookie: bool,
}

/// Verifikasi access JWT + cek user ke DB (role terbaru + banned).
/// Dipakai extractor AuthUser dan resolve_caller chat (auth opsional) —
/// satu tempat, supaya aturannya tidak menyimpang.
pub(crate) async fn resolve_user(state: &AppState, token: &str) -> Result<models::User, AppError> {
    let claims = auth::verify_access_token(token, &state.config.jwt_secret)
        .map_err(|_| AppError::Unauthorized)?;
    let user = models::find_user_by_id(&state.pool, claims.sub)
        .await?
        .ok_or(AppError::Unauthorized)?;
    if user.is_banned {
        return Err(AppError::Unauthorized);
    }
    Ok(user)
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let (token, source) = cookies::extract_access_token(&parts.headers)
            .ok_or(AppError::Unauthorized)?;
        let user = resolve_user(state, &token).await?;
        // CSRF: hanya untuk mutasi via cookie. Token dicek dulu (401
        // bila token salah), baru origin (403 bila origin asing).
        if source == AuthSource::Cookie && cookies::is_mutation(&parts.method) {
            cookies::check_csrf(&parts.headers)?;
        }
        Ok(AuthUser {
            id: user.id,
            email: user.email,
            role: user.role,
            via_cookie: source == AuthSource::Cookie,
        })
    }
}
