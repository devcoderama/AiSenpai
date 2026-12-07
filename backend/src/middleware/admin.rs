// Extractor admin (Modul 8): AuthUser yang role-nya 'admin'.
// Tanpa token / token salah -> 401 (dari AuthUser).
// Login tapi bukan admin -> 403.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use super::super::routes::AppState;
use super::auth::AuthUser;
use crate::error::AppError;

#[derive(Debug, Clone)]
pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if user.role != "admin" {
            return Err(AppError::Forbidden(
                "endpoint ini hanya untuk admin".to_string(),
            ));
        }
        Ok(AdminUser(user))
    }
}
