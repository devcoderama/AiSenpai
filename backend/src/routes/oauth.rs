// OAuth Google + GitHub (Modul 6) — login tanpa password.
//   GET /api/auth/google          -> 302 ke Google
//   GET /api/auth/google/callback -> tukar code -> buat sesi -> 302 ke web
//   GET /api/auth/github          -> 302 ke GitHub
//   GET /api/auth/github/callback -> tukar code -> buat sesi -> 302 ke web
//
// Alur (authorization code grant, standar OAuth 2.0):
//   1. Web arahkan user ke /api/auth/google (atau github).
//   2. Server balas 302 ke halaman login Google/GitHub dengan `state`
//      yang ditandatangani HMAC (anti-CSRF, berlaku 10 menit) + alamat
//      tujuan di web sesudah login (`?redirect=/chat`).
//   3. Provider mengembalikan user ke /callback?code=...&state=...
//   4. Server menukar code dengan access token (server-to-server,
//      client_secret TIDAK PERNAH ke browser), lalu ambil profil
//      (email + id provider), cari/buat user, terbitkan JWT + refresh.
//   5. Server balas 302 ke web: {APP_BASE_URL}{redirect}#access_token=...
//      &refresh_token=... — token di FRAGMENT (#), bukan query (?):
//      fragment tidak dikirim ke server di request berikutnya dan
//      tidak masuk access log server. Web membaca fragment lalu
//      menyimpannya di localStorage dan membersihkan URL.
//
// Client ID/secret dari env (GOOGLE_CLIENT_ID/SECRET,
// GITHUB_CLIENT_ID/SECRET). Bila kosong, endpoint provider itu
// menjawab 500 "belum dikonfigurasi" — server tetap jalan.

use axum::extract::{Query, State};
use axum::http::header::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use chrono::Utc;
use hmac::{Hmac, Mac};
use rand::Rng;
use serde::Deserialize;
use sha2::Sha256;

use super::AppState;
use crate::config::OAuthProviderConfig;
use crate::error::{AppError, AppResult};
use crate::models;
use crate::routes::auth::issue_tokens;

type HmacSha256 = Hmac<Sha256>;

#[derive(Deserialize)]
pub struct StartQuery {
    pub redirect: Option<String>,
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// `state` — token anti-CSRF yang ditandatangani sendiri (tanpa tabel).
// Format: "{timestamp}.{random_hex}.{redirect}.{hmac_hex}"
// HMAC-SHA256 memakai JWT_SECRET; berlaku 10 menit.
// ---------------------------------------------------------------------------

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(s: &str) -> AppResult<Vec<u8>> {
    if s.len() % 2 != 0 {
        return Err(AppError::BadRequest("state tidak valid".to_string()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|_| AppError::BadRequest("state tidak valid".to_string()))
        })
        .collect()
}

fn sign_state(secret: &str, redirect: &str) -> AppResult<String> {
    let ts = Utc::now().timestamp();
    let random: [u8; 16] = rand::thread_rng().gen();
    let payload = format!("{ts}.{}.{redirect}", to_hex(&random));
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|e| AppError::Internal(format!("gagal siapkan HMAC: {e}")))?;
    mac.update(payload.as_bytes());
    Ok(format!(
        "{payload}.{}",
        to_hex(&mac.finalize().into_bytes())
    ))
}

/// Periksa `state` dari callback. Mengembalikan redirect tujuan bila valid.
fn verify_state(secret: &str, state: &str) -> AppResult<String> {
    let parts: Vec<&str> = state.split('.').collect();
    if parts.len() != 4 {
        return Err(AppError::BadRequest("state tidak valid".to_string()));
    }
    let (ts, random_hex, redirect, sig_hex) = (parts[0], parts[1], parts[2], parts[3]);
    let ts: i64 = ts
        .parse()
        .map_err(|_| AppError::BadRequest("state tidak valid".to_string()))?;
    if Utc::now().timestamp() - ts > 10 * 60 || ts > Utc::now().timestamp() + 60 {
        return Err(AppError::BadRequest("state sudah kedaluwarsa".to_string()));
    }
    let payload = format!("{ts}.{random_hex}.{redirect}");
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|e| AppError::Internal(format!("gagal siapkan HMAC: {e}")))?;
    mac.update(payload.as_bytes());
    let expected = from_hex(sig_hex)?;
    // verify_slice membandingkan dalam waktu konstan (anti timing attack).
    mac.verify_slice(&expected)
        .map_err(|_| AppError::BadRequest("state tidak valid".to_string()))?;
    Ok(redirect.to_string())
}

/// Redirect tujuan harus path internal web ("/chat", "/auth/callback") —
/// JANGAN izinkan URL eksternal (open redirect = phishing).
fn validate_redirect(redirect: Option<&str>) -> AppResult<String> {
    let r = redirect.unwrap_or("/auth/callback");
    if !r.starts_with('/') || r.starts_with("//") {
        return Err(AppError::BadRequest(
            "redirect harus path internal (mis. /chat)".to_string(),
        ));
    }
    Ok(r.to_string())
}

fn require_creds(cfg: &OAuthProviderConfig, name: &str) -> AppResult<(String, String)> {
    match (&cfg.client_id, &cfg.client_secret) {
        (Some(id), Some(secret)) => Ok((id.clone(), secret.clone())),
        _ => Err(AppError::Internal(format!(
            "OAuth {name} belum dikonfigurasi di server \
             (isi {0}_CLIENT_ID dan {0}_CLIENT_SECRET di env)",
            name.to_uppercase()
        ))),
    }
}

fn callback_url(state: &AppState, provider: &str) -> String {
    format!("{}/api/auth/{provider}/callback", state.config.api_base_url)
}

// ---------------------------------------------------------------------------
// Penyelesaian login bersama (Google + GitHub).
// ---------------------------------------------------------------------------

async fn finish_oauth_login(
    state: &AppState,
    headers: &HeaderMap,
    provider: &str,
    provider_sub: &str,
    email: &str,
    redirect: &str,
) -> AppResult<Response> {
    let email = email.trim().to_lowercase();
    let user = models::find_or_create_user_by_email(&state.pool, &email).await?;
    if user.is_banned {
        // Akun diblokir: arahkan kembali ke halaman masuk dengan pesan.
        let url = format!("{}/masuk?oauth=akun_diblokir", state.config.app_base_url);
        return Ok(Redirect::to(&url).into_response());
    }
    models::ensure_identity(&state.pool, user.id, provider, provider_sub, &email).await?;
    let device_id = headers
        .get("X-Device-Id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let (access, refresh) = issue_tokens(state, &user, device_id.as_deref()).await?;
    // Token di fragment (#): tidak terkirim ke server, tidak masuk log.
    let url = format!(
        "{}{redirect}#access_token={access}&refresh_token={refresh}",
        state.config.app_base_url
    );
    Ok(Redirect::to(&url).into_response())
}

fn http_client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Internal(format!("gagal siapkan HTTP client: {e}")))
}

// ---------------------------------------------------------------------------
// Google
// ---------------------------------------------------------------------------

pub async fn google_start(
    State(state): State<AppState>,
    Query(q): Query<StartQuery>,
) -> AppResult<Response> {
    let cfg = &state.config.oauth.google;
    let (client_id, _secret) = require_creds(cfg, "Google")?;
    let redirect = validate_redirect(q.redirect.as_deref())?;
    let signed = sign_state(&state.config.jwt_secret, &redirect)?;
    let mut url = reqwest::Url::parse(&cfg.auth_url)
        .map_err(|e| AppError::Internal(format!("GOOGLE_AUTH_URL salah: {e}")))?;
    url.query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &callback_url(&state, "google"))
        .append_pair("response_type", "code")
        .append_pair("scope", "openid email profile")
        .append_pair("state", &signed);
    Ok(Redirect::to(url.as_str()).into_response())
}

pub async fn google_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> AppResult<Response> {
    if let Some(err) = q.error {
        tracing::warn!("Google OAuth ditolak user: {err}");
        let url = format!("{}/masuk?oauth=ditolak", state.config.app_base_url);
        return Ok(Redirect::to(&url).into_response());
    }
    let code = q
        .code
        .ok_or_else(|| AppError::BadRequest("code tidak ada".to_string()))?;
    let state_param = q
        .state
        .ok_or_else(|| AppError::BadRequest("state tidak ada".to_string()))?;
    let redirect = verify_state(&state.config.jwt_secret, &state_param)?;
    let cfg = &state.config.oauth.google;
    let (client_id, client_secret) = require_creds(cfg, "Google")?;

    // 1. Tukar code -> access token (server-to-server).
    let client = http_client()?;
    let token: serde_json::Value = client
        .post(&cfg.token_url)
        .form(&[
            ("code", code.as_str()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("redirect_uri", callback_url(&state, "google").as_str()),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("gagal tukar kode Google: {e}")))?
        .json()
        .await
        .map_err(|e| AppError::Internal(format!("jawaban token Google tidak valid: {e}")))?;
    let access_token = token
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            AppError::Internal(format!(
                "Google menolak kode: {}",
                token
                    .get("error_description")
                    .or(token.get("error"))
                    .map(|v| v.to_string())
                    .unwrap_or_default()
            ))
        })?;

    // 2. Ambil profil: sub + email terverifikasi + nama.
    let profile: serde_json::Value = client
        .get(&cfg.userinfo_url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("gagal ambil profil Google: {e}")))?
        .json()
        .await
        .map_err(|e| AppError::Internal(format!("jawaban profil Google tidak valid: {e}")))?;
    let email = profile
        .get("email")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::Internal("Google tidak mengembalikan email".to_string()))?;
    if profile.get("email_verified").and_then(|v| v.as_bool()) != Some(true) {
        return Err(AppError::BadRequest(
            "email Google belum terverifikasi".to_string(),
        ));
    }
    let sub = profile
        .get("sub")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::Internal("Google tidak mengembalikan sub".to_string()))?;

    finish_oauth_login(&state, &headers, "google", sub, email, &redirect).await
}

// ---------------------------------------------------------------------------
// GitHub
// ---------------------------------------------------------------------------

pub async fn github_start(
    State(state): State<AppState>,
    Query(q): Query<StartQuery>,
) -> AppResult<Response> {
    let cfg = &state.config.oauth.github;
    let (client_id, _secret) = require_creds(cfg, "GitHub")?;
    let redirect = validate_redirect(q.redirect.as_deref())?;
    let signed = sign_state(&state.config.jwt_secret, &redirect)?;
    let mut url = reqwest::Url::parse(&cfg.auth_url)
        .map_err(|e| AppError::Internal(format!("GITHUB_AUTH_URL salah: {e}")))?;
    url.query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &callback_url(&state, "github"))
        .append_pair("scope", "user:email")
        .append_pair("state", &signed);
    Ok(Redirect::to(url.as_str()).into_response())
}

pub async fn github_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> AppResult<Response> {
    if let Some(err) = q.error {
        tracing::warn!("GitHub OAuth ditolak user: {err}");
        let url = format!("{}/masuk?oauth=ditolak", state.config.app_base_url);
        return Ok(Redirect::to(&url).into_response());
    }
    let code = q
        .code
        .ok_or_else(|| AppError::BadRequest("code tidak ada".to_string()))?;
    let state_param = q
        .state
        .ok_or_else(|| AppError::BadRequest("state tidak ada".to_string()))?;
    let redirect = verify_state(&state.config.jwt_secret, &state_param)?;
    let cfg = &state.config.oauth.github;
    let (client_id, client_secret) = require_creds(cfg, "GitHub")?;

    // 1. Tukar code -> access token (GitHub minta Accept: application/json).
    let client = http_client()?;
    let token: serde_json::Value = client
        .post(&cfg.token_url)
        .header("Accept", "application/json")
        .form(&[
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("code", code.as_str()),
            ("redirect_uri", callback_url(&state, "github").as_str()),
        ])
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("gagal tukar kode GitHub: {e}")))?
        .json()
        .await
        .map_err(|e| AppError::Internal(format!("jawaban token GitHub tidak valid: {e}")))?;
    let access_token = token
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            AppError::Internal(format!(
                "GitHub menolak kode: {}",
                token
                    .get("error_description")
                    .or(token.get("error"))
                    .map(|v| v.to_string())
                    .unwrap_or_default()
            ))
        })?;

    // 2. Ambil profil. Email sering null di /user (privat) — ambil dari
    //    /user/emails: yang primary + verified.
    let profile: serde_json::Value = client
        .get(&cfg.userinfo_url)
        .bearer_auth(access_token)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("gagal ambil profil GitHub: {e}")))?
        .json()
        .await
        .map_err(|e| AppError::Internal(format!("jawaban profil GitHub tidak valid: {e}")))?;
    let github_id = profile
        .get("id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| AppError::Internal("GitHub tidak mengembalikan id".to_string()))?;
    let mut email = profile
        .get("email")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if email.is_none() {
        if let Some(emails_url) = &cfg.emails_url {
            let emails: serde_json::Value = client
                .get(emails_url)
                .bearer_auth(access_token)
                .header("Accept", "application/vnd.github+json")
                .send()
                .await
                .map_err(|e| AppError::Internal(format!("gagal ambil email GitHub: {e}")))?
                .json()
                .await
                .map_err(|e| {
                    AppError::Internal(format!("jawaban email GitHub tidak valid: {e}"))
                })?;
            let list = emails.as_array().cloned().unwrap_or_default();
            let picked = list
                .iter()
                .find(|e| {
                    e.get("primary").and_then(|v| v.as_bool()) == Some(true)
                        && e.get("verified").and_then(|v| v.as_bool()) == Some(true)
                })
                .or_else(|| {
                    list.iter()
                        .find(|e| e.get("verified").and_then(|v| v.as_bool()) == Some(true))
                });
            email = picked
                .and_then(|e| e.get("email"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
        }
    }
    let email = email.ok_or_else(|| {
        AppError::BadRequest("GitHub tidak memberikan email terverifikasi".to_string())
    })?;

    finish_oauth_login(
        &state,
        &headers,
        "github",
        &github_id.to_string(),
        &email,
        &redirect,
    )
    .await
}
