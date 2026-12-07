// Middleware auth — ubah header `Authorization: Bearer <JWT>` menjadi
// `AuthUser` yang bisa dipakai handler. Dipakai endpoint yang butuh
// login (mis. /api/auth/migrate-guest). Route /v1/* pakai API key
// (modul berikutnya) — bukan middleware ini.

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use uuid::Uuid;

use super::super::routes::AppState;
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
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or(AppError::Unauthorized)?;
        let token = header
            .strip_prefix("Bearer ")
            .ok_or(AppError::Unauthorized)?;
        let claims = auth::verify_access_token(token, &state.config.jwt_secret)
            .map_err(|_| AppError::Unauthorized)?;
        let user = models::find_user_by_id(&state.pool, claims.sub)
            .await?
            .ok_or(AppError::Unauthorized)?;
        if user.is_banned {
            return Err(AppError::Unauthorized);
        }
        Ok(AuthUser {
            id: user.id,
            email: user.email,
            role: user.role,
        })
    }
}
