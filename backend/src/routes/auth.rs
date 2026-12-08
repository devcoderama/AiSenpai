// Auth email + OTP (Modul 2) — tanpa password.
//   POST /api/auth/email/start    -> kirim kode 6 digit (10 menit)
//   POST /api/auth/email/finish   -> tukar kode dengan JWT + refresh token
//   POST /api/auth/refresh        -> access token baru dari refresh token
//   POST /api/auth/logout         -> cabut refresh token
//   POST /api/auth/migrate-guest  -> pindahkan history tamu ke akun (butuh JWT)
// Google/GitHub OAuth menyusul (modul berikutnya) — route-nya belum ada.

use axum::extract::State;
use axum::http::header::HeaderMap;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::AppState;
use crate::auth;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::AuthUser;
use crate::middleware::cookies::{self, REFRESH_COOKIE};
use crate::models;
use crate::services::mail;

const MAX_OTP_PER_HOUR: i64 = 5;

#[derive(Deserialize)]
pub struct EmailStartRequest {
    pub email: String,
}

#[derive(Deserialize)]
pub struct EmailFinishRequest {
    pub email: String,
    pub code: String,
}

#[derive(Deserialize)]
pub struct RefreshRequest {
    /// Opsional: bila kosong/absen, refresh token dibaca dari cookie
    /// `aisenpai_refresh` (client web). Client Bearer (admin) tetap
    /// kirim di body. Body boleh `{}` bila pakai cookie.
    #[serde(default)]
    pub refresh_token: Option<String>,
}

/// Ambil refresh token: body didahulukan, lalu cookie.
/// Dipakai refresh + logout — satu aturan untuk keduanya.
fn refresh_token_from(req: &RefreshRequest, headers: &HeaderMap) -> Option<String> {
    req.refresh_token
        .as_deref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| cookies::cookie_value(headers, REFRESH_COOKIE))
}

/// Harus `pub`: handler dipakai dari routes/mod.rs, dan Axum menolak
/// handler yang mengembalikan tipe privat.
#[derive(Serialize)]
pub struct AuthResponse {
    access_token: String,
    refresh_token: String,
    user: UserResponse,
}

#[derive(Serialize)]
pub struct UserResponse {
    id: String,
    email: String,
    role: String,
}

/// Validasi email sederhana: ada '@', ada '.' sesudahnya, tidak ada spasi.
fn valid_email(email: &str) -> bool {
    let email = email.trim();
    !email.is_empty()
        && !email.contains(' ')
        && email.contains('@')
        && email
            .rsplit('@')
            .next()
            .map(|d| d.contains('.'))
            .unwrap_or(false)
}

fn user_response(user: &models::User) -> UserResponse {
    UserResponse {
        id: user.id.to_string(),
        email: user.email.clone(),
        role: user.role.clone(),
    }
}

/// Buat JWT + refresh token baru untuk user, simpan session-nya.
/// Dipakai finish (login baru) dan refresh (access baru).
/// `pub(crate)` supaya modul OAuth (routes/oauth.rs) bisa memakai
/// fungsi yang sama — satu tempat yang menerbitkan token.
pub(crate) async fn issue_tokens(
    state: &AppState,
    user: &models::User,
    device_id: Option<&str>,
) -> AppResult<(String, String)> {
    let access =
        auth::create_access_token(user.id, &user.email, &user.role, &state.config.jwt_secret)
            .map_err(|e| AppError::Internal(format!("gagal membuat JWT: {e}")))?;
    let refresh = auth::generate_refresh_token();
    let refresh_hash = auth::sha256_hex(&refresh);
    models::create_session(&state.pool, user.id, &refresh_hash, device_id).await?;
    Ok((access, refresh))
}

/// POST /api/auth/email/start
/// Selalu balas pesan yang sama, walau email belum terdaftar — jangan
/// bocorkan apakah email itu ada di database atau tidak.
pub async fn email_start(
    State(state): State<AppState>,
    Json(req): Json<EmailStartRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let email = req.email.trim().to_lowercase();
    if !valid_email(&email) {
        return Err(AppError::BadRequest("email tidak valid".to_string()));
    }
    // Rate-limit: max 5 OTP per jam per email.
    let recent = models::count_recent_otps(&state.pool, &email).await?;
    if recent >= MAX_OTP_PER_HOUR {
        return Err(AppError::BadRequest(
            "terlalu banyak permintaan kode, coba lagi dalam 1 jam".to_string(),
        ));
    }
    let code = auth::generate_otp();
    let code_hash = auth::hash_otp(&code, &state.config.otp_pepper);
    models::create_otp(&state.pool, &email, &code_hash).await?;
    // Kalau email gagal terkirim, OTP yang tadi dibuat tetap tersimpan —
    // tapi user tidak bisa login karena tidak menerima kode. Jadi gagalkan
    // request ini supaya user tahu untuk mencoba lagi.
    mail::send_otp_email(&state.config.smtp, &email, &code)
        .await
        .map_err(|e| AppError::Internal(format!("gagal mengirim kode OTP: {e}")))?;
    Ok(Json(json!({
        "message": "Kode OTP sudah dikirim ke email (berlaku 10 menit)."
    })))
}

/// POST /api/auth/email/finish
/// Respons JSON TETAP mengembalikan token seperti dulu (admin cross-site
/// butuh itu) — cookie diset BERSAMAAN lewat `Set-Cookie` supaya web
/// client bisa login tanpa menyimpan token di localStorage.
pub async fn email_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<EmailFinishRequest>,
) -> AppResult<(HeaderMap, Json<AuthResponse>)> {
    let email = req.email.trim().to_lowercase();
    let code = req.code.trim().to_string();
    if !valid_email(&email) || code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::BadRequest(
            "email atau kode tidak valid".to_string(),
        ));
    }
    let otp = models::find_usable_otp(&state.pool, &email)
        .await?
        .ok_or_else(|| AppError::BadRequest("kode salah atau sudah kedaluwarsa".to_string()))?;
    let expected = auth::hash_otp(&code, &state.config.otp_pepper);
    if expected != otp.code_hash {
        models::increment_otp_attempts(&state.pool, otp.id).await?;
        return Err(AppError::BadRequest(
            "kode salah atau sudah kedaluwarsa".to_string(),
        ));
    }
    models::mark_otp_used(&state.pool, otp.id).await?;
    let user = models::find_or_create_user_by_email(&state.pool, &email).await?;
    if user.is_banned {
        return Err(AppError::Unauthorized);
    }
    models::ensure_email_identity(&state.pool, user.id, &email).await?;
    let device_id = headers
        .get("X-Device-Id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let (access, refresh) = issue_tokens(&state, &user, device_id.as_deref()).await?;
    let mut out_headers = HeaderMap::new();
    cookies::set_auth_cookies(
        &mut out_headers,
        &access,
        &refresh,
        state.config.cookie_domain.as_deref(),
    );
    Ok((
        out_headers,
        Json(AuthResponse {
            access_token: access,
            refresh_token: refresh,
            user: user_response(&user),
        }),
    ))
}

/// POST /api/auth/refresh
/// Refresh token dari body ATAU cookie `aisenpai_refresh`. Access token
/// baru selalu disetel ulang sebagai cookie (refresh cookie TIDAK
/// di-set ulang: refresh tidak rotasi, Max-Age-nya tidak diperpanjang).
pub async fn refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RefreshRequest>,
) -> AppResult<(HeaderMap, Json<serde_json::Value>)> {
    let token = refresh_token_from(&req, &headers).ok_or(AppError::Unauthorized)?;
    let refresh_hash = auth::sha256_hex(token.trim());
    let session = models::find_active_session(&state.pool, &refresh_hash)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let user = models::find_user_by_id(&state.pool, session.user_id)
        .await?
        .ok_or(AppError::Unauthorized)?;
    if user.is_banned {
        return Err(AppError::Unauthorized);
    }
    let access =
        auth::create_access_token(user.id, &user.email, &user.role, &state.config.jwt_secret)
            .map_err(|e| AppError::Internal(format!("gagal membuat JWT: {e}")))?;
    let mut out_headers = HeaderMap::new();
    cookies::set_access_cookie(
        &mut out_headers,
        &access,
        state.config.cookie_domain.as_deref(),
    );
    Ok((out_headers, Json(json!({ "access_token": access }))))
}

/// POST /api/auth/logout — cabut refresh token ini saja (body ATAU
/// cookie) + hapus kedua cookie sesi. Tanpa token sama sekali pun
/// tetap 200 + clear-cookie: logout tidak boleh gagal hanya karena
/// sesi sudah tidak ada.
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RefreshRequest>,
) -> AppResult<(HeaderMap, Json<serde_json::Value>)> {
    if let Some(token) = refresh_token_from(&req, &headers) {
        let refresh_hash = auth::sha256_hex(token.trim());
        if let Some(session) = models::find_active_session(&state.pool, &refresh_hash).await? {
            models::revoke_session(&state.pool, session.id).await?;
        }
    }
    let mut out_headers = HeaderMap::new();
    cookies::clear_auth_cookies(&mut out_headers, state.config.cookie_domain.as_deref());
    Ok((out_headers, Json(json!({ "message": "berhasil keluar" }))))
}

/// GET /api/auth/me — siapa yang login (dari Bearer ATAU cookie).
/// Dipakai web client sesudah login OAuth via cookie (tidak ada token
/// di fragment lagi) + pemulihan sesi saat reload: satu sumber kebenaran
/// user yang tampil di UI, bukan klaim JWT yang di-decode client.
pub async fn me(user: AuthUser) -> AppResult<Json<serde_json::Value>> {
    Ok(Json(json!({
        "id": user.id.to_string(),
        "email": user.email,
        "role": user.role,
    })))
}

/// POST /api/auth/migrate-guest — pindahkan history tamu ke akun login.
/// Auth: Bearer ATAU cookie (extractor AuthUser) + X-Device-Id (device
/// saat jadi tamu).
/// EPHEMERAL (migrasi 0006): chat tamu baru tidak lagi tersimpan, jadi
/// tidak ada yang dipindah — respons `migrated_conversations: 0`.
/// Fungsi ini tetap ada untuk kompatibilitas (dan untuk percakapan
/// tamu LAMA yang belum ter-purge sebelum migrasi 0006 jalan).
pub async fn migrate_guest(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    let device_id = headers
        .get("X-Device-Id")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::BadRequest("X-Device-Id wajib diisi".to_string()))?;
    let moved = models::migrate_guest_conversations(&state.pool, user.id, device_id).await?;
    Ok(Json(json!({ "migrated_conversations": moved })))
}
