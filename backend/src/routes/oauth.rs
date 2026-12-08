// OAuth Google + GitHub (Modul 6) — login tanpa password.
//   GET /api/auth/google          -> 302 ke Google
//   GET /api/auth/google/callback -> tukar code -> buat sesi -> 302 ke web
//   GET /api/auth/github          -> 302 ke GitHub
//   GET /api/auth/github/callback -> tukar code -> buat sesi -> 302 ke web
// Parameter `target` di start (Opsi B, 8 Des 06:37 WIB): `web` (default,
// token kembali ke APP_BASE_URL) atau `admin` (token kembali ke
// ADMIN_BASE_URL, dashboard admin). Target diikat ke `state` HMAC.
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
//   5. Server balas 302 ke origin target:
//      - admin: {ADMIN_BASE_URL}{redirect}#access_token=...&refresh_token=...
//        (token di FRAGMENT (#), bukan query — fragment tidak dikirim
//        ke server di request berikutnya dan tidak masuk access log).
//      - web: cookie HttpOnly disetel + redirect ke {APP_BASE_URL}{redirect}
//        TANPA token di fragment; halaman callback memverifikasi sesi
//        lewat GET /api/auth/me.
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
    /// Origin tujuan token: "web" (default) atau "admin".
    pub target: Option<String>,
}

/// Tujuan OAuth: origin mana yang menerima token sesudah login.
/// - `web`: web client (default, perilaku lama).
/// - `admin`: dashboard admin — token kembali ke ADMIN_BASE_URL.
/// Hanya dua nilai ini yang diizinkan (allowlist); nilai lain -> 400.
/// Target diikat ke dalam `state` HMAC supaya tidak bisa ditukar
/// setelah start (open redirect = phishing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OAuthTarget {
    #[default]
    Web,
    Admin,
}

impl OAuthTarget {
    pub fn as_str(&self) -> &'static str {
        match self {
            OAuthTarget::Web => "web",
            OAuthTarget::Admin => "admin",
        }
    }
}

/// Validasi parameter `target` dari query start. Tanpa parameter -> `web`.
fn validate_target(target: Option<&str>) -> AppResult<OAuthTarget> {
    match target {
        None => Ok(OAuthTarget::Web),
        Some("web") => Ok(OAuthTarget::Web),
        Some("admin") => Ok(OAuthTarget::Admin),
        Some(other) => Err(AppError::BadRequest(format!(
            "target tidak dikenal: {other} (yang dikenal: web, admin)"
        ))),
    }
}

/// Origin tujuan token sesuai target (allowlist — jangan pernah terima
/// origin sembarangan dari client).
fn target_base_url<'a>(
    app_base_url: &'a str,
    admin_base_url: &'a str,
    target: OAuthTarget,
) -> &'a str {
    match target {
        OAuthTarget::Web => app_base_url,
        OAuthTarget::Admin => admin_base_url,
    }
}

/// URL sukses OAuth (target=admin saja): {base}{redirect}#access_token=...
/// Token di fragment (#), bukan query — tidak masuk log server.
/// Target=web tidak memakai ini: cookie + redirect tanpa fragment.
fn oauth_success_url(base: &str, redirect: &str, access: &str, refresh: &str) -> String {
    format!("{base}{redirect}#access_token={access}&refresh_token={refresh}")
}

/// URL error OAuth: {base}/masuk?oauth={alasan}.
fn oauth_error_url(base: &str, reason: &str) -> String {
    format!("{base}/masuk?oauth={reason}")
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// `state` — token anti-CSRF yang ditandatangani sendiri (tanpa tabel).
// Format BARU: "{timestamp}.{random_hex}.{target}.{redirect}.{hmac_hex}"
// HMAC-SHA256 memakai JWT_SECRET; berlaku 10 menit. Target ikut
// di-HMAC supaya tidak bisa ditukar setelah start.
// Format LAMA ("{ts}.{random}.{redirect}.{hmac}", tanpa target) masih
// diterima dan diperlakukan sebagai `web` — tapi HANYA bila HMAC-nya
// valid menurut skema lama. Redirect boleh mengandung '.', jadi
// bagian tengah (redirect) digabung kembali saat verifikasi.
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

/// Hasil verifikasi `state`: redirect tujuan + target origin.
#[derive(Debug)]
pub struct VerifiedState {
    pub redirect: String,
    pub target: OAuthTarget,
}

fn sign_state(secret: &str, target: OAuthTarget, redirect: &str) -> AppResult<String> {
    let ts = Utc::now().timestamp();
    let random: [u8; 16] = rand::thread_rng().gen();
    let payload = format!("{ts}.{}.{}.{redirect}", to_hex(&random), target.as_str());
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|e| AppError::Internal(format!("gagal siapkan HMAC: {e}")))?;
    mac.update(payload.as_bytes());
    Ok(format!(
        "{payload}.{}",
        to_hex(&mac.finalize().into_bytes())
    ))
}

/// Periksa `state` dari callback. Mengembalikan redirect + target bila valid.
fn verify_state(secret: &str, state: &str) -> AppResult<VerifiedState> {
    let parts: Vec<&str> = state.split('.').collect();
    if parts.len() < 4 {
        return Err(AppError::BadRequest("state tidak valid".to_string()));
    }
    let (ts, random_hex, sig_hex) = (parts[0], parts[1], parts[parts.len() - 1]);
    let ts: i64 = ts
        .parse()
        .map_err(|_| AppError::BadRequest("state tidak valid".to_string()))?;
    if Utc::now().timestamp() - ts > 10 * 60 || ts > Utc::now().timestamp() + 60 {
        return Err(AppError::BadRequest("state sudah kedaluwarsa".to_string()));
    }
    // Format baru bila bagian ke-3 adalah target yang dikenal (redirect
    // lama selalu berawalan '/', target tidak — jadi tidak ambigu).
    let (target, redirect, payload) = if parts.len() >= 5
        && (parts[2] == "web" || parts[2] == "admin")
    {
        let target = if parts[2] == "admin" {
            OAuthTarget::Admin
        } else {
            OAuthTarget::Web
        };
        let redirect = parts[3..parts.len() - 1].join(".");
        let payload = format!("{ts}.{random_hex}.{}.{redirect}", parts[2]);
        (target, redirect, payload)
    } else {
        let redirect = parts[2..parts.len() - 1].join(".");
        let payload = format!("{ts}.{random_hex}.{redirect}");
        (OAuthTarget::Web, redirect, payload)
    };
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|e| AppError::Internal(format!("gagal siapkan HMAC: {e}")))?;
    mac.update(payload.as_bytes());
    let expected = from_hex(sig_hex)?;
    // verify_slice membandingkan dalam waktu konstan (anti timing attack).
    mac.verify_slice(&expected)
        .map_err(|_| AppError::BadRequest("state tidak valid".to_string()))?;
    Ok(VerifiedState { redirect, target })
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
    target: OAuthTarget,
    redirect: &str,
) -> AppResult<Response> {
    let base = target_base_url(
        &state.config.app_base_url,
        &state.config.admin_base_url,
        target,
    );
    let email = email.trim().to_lowercase();
    let user = models::find_or_create_user_by_email(&state.pool, &email).await?;
    if user.is_banned {
        // Akun diblokir: arahkan kembali ke halaman masuk origin target.
        let url = oauth_error_url(base, "akun_diblokir");
        return Ok(Redirect::to(&url).into_response());
    }
    models::ensure_identity(&state.pool, user.id, provider, provider_sub, &email).await?;
    let device_id = headers
        .get("X-Device-Id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let (access, refresh) = issue_tokens(state, &user, device_id.as_deref()).await?;
    match target {
        OAuthTarget::Admin => {
            // Admin cross-site (Vercel): tetap token di fragment (#) —
            // cookie tidak bisa dipakai di sana.
            let url = oauth_success_url(base, redirect, &access, &refresh);
            Ok(Redirect::to(&url).into_response())
        }
        OAuthTarget::Web => {
            // Web same-site: setel cookie HttpOnly lalu redirect TANPA
            // token di fragment. Halaman callback web memverifikasi sesi
            // lewat GET /api/auth/me (bukan membaca token dari URL).
            let mut headers = HeaderMap::new();
            crate::middleware::cookies::set_auth_cookies(
                &mut headers,
                &access,
                &refresh,
                state.config.cookie_domain.as_deref(),
            );
            let url = format!("{base}{redirect}");
            Ok((headers, Redirect::to(&url)).into_response())
        }
    }
}

/// Target dari `state` di cabang error callback (provider mengembalikan
/// `error`, biasanya beserta `state`). Bila state tidak ada/tidak valid,
/// fallback ke `web` — aman karena error tidak membawa token.
fn target_from_error_state(secret: &str, state_param: Option<&str>) -> OAuthTarget {
    state_param
        .and_then(|s| verify_state(secret, s).ok())
        .map(|v| v.target)
        .unwrap_or_default()
}

/// User-Agent untuk semua panggilan server-to-server OAuth (Google +
/// GitHub: tukar kode, profil, email). WAJIB: `api.github.com`
/// menolak request tanpa User-Agent dengan 403 + body HTML — 8 Des
/// 2026 login GitHub live gagal dengan "error decoding response body"
/// karena `.json()` dipanggil ke body HTML itu. reqwest 0.12 TIDAK
/// mengirim UA bawaan, jadi disetel eksplisit di sini.
pub const OAUTH_USER_AGENT: &str = "AiSenpai/1.0 (+https://app-premium.my.id)";

fn http_client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(OAUTH_USER_AGENT)
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Internal(format!("gagal siapkan HTTP client: {e}")))
}

/// Baca body JSON dari provider OAuth. Bila status HTTP bukan sukses,
/// JANGAN langsung `.json()` (body error bisa berupa HTML — itulah
/// yang dulu menghasilkan "error decoding response body" yang tidak
/// memberi tahu apa-apa): baca body sebagai teks, batasi 500 karakter,
/// tulis status + cuplikan ke log, lalu kembalikan error yang menyebut
/// provider + status HTTP. Isi body TIDAK dibocorkan ke pesan error
/// yang dilihat user.
async fn baca_json_provider(
    resp: reqwest::Response,
    provider: &str,
    langkah: &str,
) -> AppResult<serde_json::Value> {
    let status = resp.status();
    if !status.is_success() {
        let cuplikan: String = resp.text().await.unwrap_or_default().chars().take(500).collect();
        tracing::warn!("{provider} menolak {langkah}: HTTP {status} — {cuplikan}");
        return Err(AppError::Internal(format!(
            "{provider} menolak {langkah}: HTTP {status}"
        )));
    }
    resp.json().await.map_err(|e| {
        AppError::Internal(format!("jawaban {langkah} {provider} tidak valid: {e}"))
    })
}

/// Pilih email dari daftar `/user/emails` GitHub: primary + verified
/// dulu, lalu verified saja. Dipakai bila `/user` mengembalikan
/// email null (privat).
fn pilih_email_terverifikasi(emails: &[serde_json::Value]) -> Option<String> {
    let picked = emails
        .iter()
        .find(|e| {
            e.get("primary").and_then(|v| v.as_bool()) == Some(true)
                && e.get("verified").and_then(|v| v.as_bool()) == Some(true)
        })
        .or_else(|| {
            emails
                .iter()
                .find(|e| e.get("verified").and_then(|v| v.as_bool()) == Some(true))
        });
    picked
        .and_then(|e| e.get("email"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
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
    let target = validate_target(q.target.as_deref())?;
    let redirect = validate_redirect(q.redirect.as_deref())?;
    let signed = sign_state(&state.config.jwt_secret, target, &redirect)?;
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
        let target = target_from_error_state(&state.config.jwt_secret, q.state.as_deref());
        let base = target_base_url(
            &state.config.app_base_url,
            &state.config.admin_base_url,
            target,
        );
        let url = oauth_error_url(base, "ditolak");
        return Ok(Redirect::to(&url).into_response());
    }
    let code = q
        .code
        .ok_or_else(|| AppError::BadRequest("code tidak ada".to_string()))?;
    let state_param = q
        .state
        .ok_or_else(|| AppError::BadRequest("state tidak ada".to_string()))?;
    let verified = verify_state(&state.config.jwt_secret, &state_param)?;
    let cfg = &state.config.oauth.google;
    let (client_id, client_secret) = require_creds(cfg, "Google")?;

    // 1. Tukar code -> access token (server-to-server).
    let client = http_client()?;
    let resp = client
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
        .map_err(|e| AppError::Internal(format!("gagal tukar kode Google: {e}")))?;
    let token: serde_json::Value = baca_json_provider(resp, "Google", "tukar kode").await?;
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
    let resp = client
        .get(&cfg.userinfo_url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("gagal ambil profil Google: {e}")))?;
    let profile: serde_json::Value = baca_json_provider(resp, "Google", "profil").await?;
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

    finish_oauth_login(&state, &headers, "google", sub, email, verified.target, &verified.redirect).await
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
    let target = validate_target(q.target.as_deref())?;
    let redirect = validate_redirect(q.redirect.as_deref())?;
    let signed = sign_state(&state.config.jwt_secret, target, &redirect)?;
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
        let target = target_from_error_state(&state.config.jwt_secret, q.state.as_deref());
        let base = target_base_url(
            &state.config.app_base_url,
            &state.config.admin_base_url,
            target,
        );
        let url = oauth_error_url(base, "ditolak");
        return Ok(Redirect::to(&url).into_response());
    }
    let code = q
        .code
        .ok_or_else(|| AppError::BadRequest("code tidak ada".to_string()))?;
    let state_param = q
        .state
        .ok_or_else(|| AppError::BadRequest("state tidak ada".to_string()))?;
    let verified = verify_state(&state.config.jwt_secret, &state_param)?;
    let cfg = &state.config.oauth.github;
    let (client_id, client_secret) = require_creds(cfg, "GitHub")?;

    // 1. Tukar code -> access token (GitHub minta Accept: application/json).
    let client = http_client()?;
    let resp = client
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
        .map_err(|e| AppError::Internal(format!("gagal tukar kode GitHub: {e}")))?;
    let token: serde_json::Value = baca_json_provider(resp, "GitHub", "tukar kode").await?;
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
    let resp = client
        .get(&cfg.userinfo_url)
        .bearer_auth(access_token)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("gagal ambil profil GitHub: {e}")))?;
    let profile: serde_json::Value = baca_json_provider(resp, "GitHub", "profil").await?;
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
            let resp = client
                .get(emails_url)
                .bearer_auth(access_token)
                .header("Accept", "application/vnd.github+json")
                .send()
                .await
                .map_err(|e| AppError::Internal(format!("gagal ambil email GitHub: {e}")))?;
            let emails: serde_json::Value =
                baca_json_provider(resp, "GitHub", "email").await?;
            let list = emails.as_array().cloned().unwrap_or_default();
            email = pilih_email_terverifikasi(&list);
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
        verified.target,
        &verified.redirect,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "rahasia-tes-yang-cukup-panjang-0123456789";

    /// Tiru penandatanganan format LAMA (tanpa target) untuk uji kompatibilitas.
    fn sign_old_format(secret: &str, redirect: &str) -> String {
        let ts = Utc::now().timestamp();
        let random: [u8; 16] = rand::thread_rng().gen();
        let payload = format!("{ts}.{}.{redirect}", to_hex(&random));
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(payload.as_bytes());
        format!("{payload}.{}", to_hex(&mac.finalize().into_bytes()))
    }

    /// Tiru penandatanganan format baru dengan timestamp eksplisit (uji expiry).
    fn sign_with_ts(secret: &str, target: OAuthTarget, redirect: &str, ts: i64) -> String {
        let random: [u8; 16] = rand::thread_rng().gen();
        let payload = format!("{ts}.{}.{}.{redirect}", to_hex(&random), target.as_str());
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(payload.as_bytes());
        format!("{payload}.{}", to_hex(&mac.finalize().into_bytes()))
    }

    #[test]
    fn validate_target_default_dan_nilai_sah() {
        assert_eq!(validate_target(None).unwrap(), OAuthTarget::Web);
        assert_eq!(
            validate_target(Some("web")).unwrap(),
            OAuthTarget::Web
        );
        assert_eq!(
            validate_target(Some("admin")).unwrap(),
            OAuthTarget::Admin
        );
    }

    #[test]
    fn validate_target_menolak_yang_tidak_dikenal() {
        for bad in ["evil", "", "ADMIN", "https://aisenpai-teal.vercel.app", "web/admin"] {
            assert!(
                validate_target(Some(bad)).is_err(),
                "target {bad:?} seharusnya ditolak"
            );
        }
    }

    #[test]
    fn state_format_baru_roundtrip_admin_dan_web() {
        let s = sign_state(SECRET, OAuthTarget::Admin, "/auth/callback").unwrap();
        assert_eq!(s.split('.').count(), 5);
        let v = verify_state(SECRET, &s).unwrap();
        assert_eq!(v.target, OAuthTarget::Admin);
        assert_eq!(v.redirect, "/auth/callback");

        let s = sign_state(SECRET, OAuthTarget::Web, "/chat").unwrap();
        let v = verify_state(SECRET, &s).unwrap();
        assert_eq!(v.target, OAuthTarget::Web);
        assert_eq!(v.redirect, "/chat");
    }

    #[test]
    fn state_target_yang_diubah_ditolak() {
        let s = sign_state(SECRET, OAuthTarget::Admin, "/auth/callback").unwrap();
        // Penyerang menukar ".admin." menjadi ".web." tanpa HMAC baru.
        let tampered = s.replacen(".admin.", ".web.", 1);
        assert_ne!(s, tampered);
        assert!(verify_state(SECRET, &tampered).is_err());
        // Menukar redirect pun ditolak.
        let tampered = s.replace("/auth/callback", "/chat");
        assert!(verify_state(SECRET, &tampered).is_err());
    }

    #[test]
    fn state_format_lama_diterima_sebagai_web() {
        let s = sign_old_format(SECRET, "/chat");
        assert_eq!(s.split('.').count(), 4);
        let v = verify_state(SECRET, &s).unwrap();
        assert_eq!(v.target, OAuthTarget::Web);
        assert_eq!(v.redirect, "/chat");
    }

    #[test]
    fn state_format_lama_yang_diubah_ditolak() {
        let s = sign_old_format(SECRET, "/chat");
        let tampered = s.replace("/chat", "/auth/callback");
        assert!(verify_state(SECRET, &tampered).is_err());
        assert!(verify_state(SECRET, "bukan-state").is_err());
        assert!(verify_state(SECRET, "").is_err());
    }

    #[test]
    fn state_kedaluwarsa_ditolak() {
        let old_ts = Utc::now().timestamp() - 11 * 60;
        let s = sign_with_ts(SECRET, OAuthTarget::Admin, "/auth/callback", old_ts);
        let err = verify_state(SECRET, &s).unwrap_err();
        assert!(
            matches!(err, AppError::BadRequest(ref m) if m.contains("kedaluwarsa")),
            "{err:?}"
        );
    }

    #[test]
    fn validate_redirect_tetap_menolak_url_eksternal() {
        assert_eq!(validate_redirect(None).unwrap(), "/auth/callback");
        assert_eq!(validate_redirect(Some("/chat")).unwrap(), "/chat");
        for bad in [
            "https://evil.example",
            "http://app-premium.my.id/chat",
            "//evil.example",
            "chat",
            "",
        ] {
            assert!(
                validate_redirect(Some(bad)).is_err(),
                "redirect {bad:?} seharusnya ditolak"
            );
        }
    }

    #[test]
    fn target_base_url_memilih_origin_allowlist() {
        let web = "https://app-premium.my.id";
        let admin = "https://aisenpai-teal.vercel.app";
        assert_eq!(target_base_url(web, admin, OAuthTarget::Web), web);
        assert_eq!(target_base_url(web, admin, OAuthTarget::Admin), admin);
    }

    #[test]
    fn oauth_success_url_token_di_fragment() {
        let url = oauth_success_url(
            "https://aisenpai-teal.vercel.app",
            "/auth/callback",
            "acc",
            "ref",
        );
        assert_eq!(
            url,
            "https://aisenpai-teal.vercel.app/auth/callback#access_token=acc&refresh_token=ref"
        );
        // Tidak ada '?' sebelum '#': token tidak masuk query string.
        assert!(!url.split('#').next().unwrap().contains('?'));
    }

    #[test]
    fn oauth_error_url_ke_halaman_masuk_target() {
        assert_eq!(
            oauth_error_url("https://aisenpai-teal.vercel.app", "ditolak"),
            "https://aisenpai-teal.vercel.app/masuk?oauth=ditolak"
        );
        assert_eq!(
            oauth_error_url("https://app-premium.my.id", "akun_diblokir"),
            "https://app-premium.my.id/masuk?oauth=akun_diblokir"
        );
    }

    // ---- User-Agent + baca_json_provider (bug login GitHub 8 Des 2026) ----

    /// Dummy server kecil yang merekam header User-Agent tiap request.
    /// Membuktikan `http_client()` mengirim UA di semua panggilan OAuth
    /// (tukar kode + profil + email) — tanpa UA, api.github.com menolak
    /// dengan 403 HTML.
    async fn jalankan_dummy_ua(
        seen: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    ) -> u16 {
        use axum::extract::State;
        use axum::http::StatusCode;
        use axum::routing::{get, post};
        use axum::Router;

        async fn catat(
            State(seen): State<std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>>,
            method: axum::http::Method,
            uri: axum::http::Uri,
            headers: HeaderMap,
        ) -> (StatusCode, String) {
            let ua = headers
                .get(axum::http::header::USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("<tanpa UA>")
                .to_string();
            seen.lock()
                .unwrap()
                .push((format!("{} {}", method, uri.path()), ua));
            (StatusCode::OK, "{\"ok\":true}".to_string())
        }

        let app = Router::new()
            .route("/token", post(catat))
            .route("/user", get(catat))
            .route("/user/emails", get(catat))
            .with_state(seen);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        port
    }

    /// Dummy server yang selalu menjawab status + body tetap.
    async fn jalankan_dummy_tetap(status: axum::http::StatusCode, body: &'static str) -> u16 {
        use axum::routing::get;
        use axum::Router;
        let app = Router::new().route("/user", get(move || async move { (status, body) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        port
    }

    #[tokio::test]
    async fn user_agent_terkirim_di_semua_panggilan_oauth() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let port = jalankan_dummy_ua(seen.clone()).await;
        let base = format!("http://127.0.0.1:{port}");
        let client = http_client().unwrap();
        // Tukar kode (POST) + profil (GET) + email (GET) — pola GitHub;
        // Google memakai pola yang sama lewat http_client().
        client.post(format!("{base}/token")).send().await.unwrap();
        client.get(format!("{base}/user")).send().await.unwrap();
        client
            .get(format!("{base}/user/emails"))
            .send()
            .await
            .unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "semua panggilan harus tercatat: {seen:?}");
        for (rute, ua) in seen.iter() {
            assert_eq!(
                ua, OAUTH_USER_AGENT,
                "UA di {rute} harus {OAUTH_USER_AGENT}"
            );
        }
    }

    #[tokio::test]
    async fn jawaban_403_html_dilaporkan_dengan_status() {
        // Persis respons api.github.com tanpa UA: 403 + body HTML.
        // "RAHASIA-BODY" adalah penanda isi body — tidak boleh bocor
        // ke pesan error (kata "Forbidden" di pesan berasal dari
        // frasa alasan status HTTP itu sendiri, bukan dari body).
        let port = jalankan_dummy_tetap(
            axum::http::StatusCode::FORBIDDEN,
            "<html><body>RAHASIA-BODY-123</body></html>",
        )
        .await;
        let resp = http_client()
            .unwrap()
            .get(format!("http://127.0.0.1:{port}/user"))
            .send()
            .await
            .unwrap();
        let err = baca_json_provider(resp, "GitHub", "profil")
            .await
            .unwrap_err();
        match err {
            AppError::Internal(ref m) => {
                assert_eq!(m, "GitHub menolak profil: HTTP 403 Forbidden");
                assert!(
                    !m.contains("RAHASIA-BODY"),
                    "isi body tidak boleh bocor ke user: {m}"
                );
                assert!(
                    !m.to_lowercase().contains("decod"),
                    "jangan lagi decode error polos: {m}"
                );
            }
            other => panic!("harusnya Internal, dapat: {other:?}"),
        }
    }

    #[tokio::test]
    async fn jawaban_200_json_tetap_dibaca() {
        let port = jalankan_dummy_tetap(axum::http::StatusCode::OK, "{\"id\":123}").await;
        let resp = http_client()
            .unwrap()
            .get(format!("http://127.0.0.1:{port}/user"))
            .send()
            .await
            .unwrap();
        let v = baca_json_provider(resp, "GitHub", "profil").await.unwrap();
        assert_eq!(v.get("id").and_then(|x| x.as_i64()), Some(123));
    }

    #[test]
    fn pilih_email_terverifikasi_utamakan_primary() {
        let list = vec![
            serde_json::json!({"email": "a@contoh.id", "primary": false, "verified": true}),
            serde_json::json!({"email": "b@contoh.id", "primary": true, "verified": true}),
        ];
        assert_eq!(
            pilih_email_terverifikasi(&list).as_deref(),
            Some("b@contoh.id")
        );
    }

    #[test]
    fn pilih_email_terverifikasi_fallback_verified_saja() {
        let list = vec![
            serde_json::json!({"email": "a@contoh.id", "primary": true, "verified": false}),
            serde_json::json!({"email": "b@contoh.id", "primary": false, "verified": true}),
        ];
        assert_eq!(
            pilih_email_terverifikasi(&list).as_deref(),
            Some("b@contoh.id")
        );
    }

    #[test]
    fn pilih_email_terverifikasi_kosong_bila_tak_ada_yang_verified() {
        let list = vec![
            serde_json::json!({"email": "a@contoh.id", "primary": true, "verified": false}),
        ];
        assert_eq!(pilih_email_terverifikasi(&list), None);
        let kosong: Vec<serde_json::Value> = vec![];
        assert_eq!(pilih_email_terverifikasi(&kosong), None);
    }
}
