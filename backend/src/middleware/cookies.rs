// Cookie auth (dual auth) — sesi login AiSenpai lewat cookie HttpOnly,
// BUKAN hanya `Authorization: Bearer`.
//   - Web client (app-premium.my.id) memanggil API di
//     aisenpai2api.app-premium.my.id: same-site (satu domain induk),
//     jadi cookie bisa dibagi antar-subdomain.
//   - Dashboard admin (aisenpai-teal.vercel.app) cross-site terhadap
//     API: cookie TIDAK dipakai di sana (butuh SameSite=None dan
//     browser makin memblokir third-party cookie) — admin tetap Bearer.
//   - API key `sk-aisenpai-...` tetap header saja (hanya /v1/*).
//
// Aturan dual auth (didokumentasikan di docs/03 §0):
//   1. Bearer didahulukan bila keduanya ada; cookie dipakai bila
//      Bearer absen.
//   2. Cookie yang membawa token WAJIB JWT valid — token salah tidak
//      boleh diam-diam jadi tamu (sama seperti Bearer).
//   3. Request MUTASI (POST/PUT/PATCH/DELETE) yang diautentikasi via
//      cookie WAJIB lolos cek Origin/Referer (anti-CSRF). Request GET
//      (read-only) tidak perlu. Request Bearer tidak kena cek ini
//      (Bearer kebal CSRF: penyerang tidak bisa membaca token).
//
// Nama cookie: `aisenpai_access` (15 mnt, sama seperti access JWT)
// dan `aisenpai_refresh` (30 hari, sama seperti sesi refresh).
// Atribut: HttpOnly + Secure + SameSite=Lax + Path=/; Domain dari env
// COOKIE_DOMAIN (bila kosong = host-only, supaya dev localhost jalan;
// produksi `.app-premium.my.id`).
// Nilai token/cookie TIDAK PERNAH di-log/di-print di modul ini.

use axum::http::header::{HeaderMap, AUTHORIZATION, COOKIE, SET_COOKIE};
use axum::http::{HeaderValue, Method};

use crate::config::is_allowed_origin;
use crate::error::{AppError, AppResult};

/// Cookie access JWT (15 menit).
pub const ACCESS_COOKIE: &str = "aisenpai_access";
/// Cookie refresh token (30 hari).
pub const REFRESH_COOKIE: &str = "aisenpai_refresh";
/// Max-Age access cookie (detik) = umur access JWT (15 menit).
pub const ACCESS_MAX_AGE_SECS: i64 = 15 * 60;
/// Max-Age refresh cookie (detik) = umur sesi refresh (30 hari).
pub const REFRESH_MAX_AGE_SECS: i64 = 30 * 24 * 60 * 60;

/// Dari mana access token diambil — Bearer didahulukan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthSource {
    Bearer,
    Cookie,
}

/// Ambil satu nilai cookie dari header `Cookie` (bisa berisi banyak
/// cookie dipisah `; `). Mengembalikan None bila header/nama tak ada.
pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let cookie = headers.get(COOKIE)?.to_str().ok()?;
    for part in cookie.split(';') {
        let part = part.trim();
        if let Some((k, v)) = part.split_once('=') {
            if k.trim() == name {
                let v = v.trim();
                if v.is_empty() {
                    return None;
                }
                return Some(v.to_string());
            }
        }
    }
    None
}

/// Ambil access token: `Authorization: Bearer` dulu, lalu cookie
/// `aisenpai_access`. Bearer kosong (`"Bearer "`) diabaikan supaya
/// jatuh ke cookie, bukan gagal.
pub fn extract_access_token(headers: &HeaderMap) -> Option<(String, AuthSource)> {
    if let Some(h) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(t) = h.strip_prefix("Bearer ") {
            let t = t.trim();
            if !t.is_empty() {
                return Some((t.to_string(), AuthSource::Bearer));
            }
        }
    }
    cookie_value(headers, ACCESS_COOKIE).map(|t| (t, AuthSource::Cookie))
}

/// Apakah method ini mutasi (perlu cek CSRF bila auth via cookie)?
pub fn is_mutation(method: &Method) -> bool {
    matches!(
        method,
        &Method::POST | &Method::PUT | &Method::PATCH | &Method::DELETE
    )
}

/// Cek Origin/Referer melawan allowlist yang sama dengan CORS
/// (`config::is_allowed_origin`). Origin diutamakan; Referer dipakai
/// bila Origin absen (beberapa client lama tidak mengirim Origin).
/// Bila keduanya absen -> tolak: request cookie tanpa asal yang jelas
/// tidak bisa dibedakan dari CSRF.
pub fn check_csrf(headers: &HeaderMap) -> AppResult<()> {
    if let Some(origin) = headers.get("origin").and_then(|v| v.to_str().ok()) {
        if is_allowed_origin(origin) {
            return Ok(());
        }
        return Err(AppError::Forbidden(
            "origin tidak diizinkan".to_string(),
        ));
    }
    if let Some(referer) = headers.get("referer").and_then(|v| v.to_str().ok()) {
        // Referer = origin + path; ambil 3 segmen pertama (scheme://host).
        let origin: String = referer.split('/').take(3).collect::<Vec<_>>().join("/");
        if is_allowed_origin(&origin) {
            return Ok(());
        }
        return Err(AppError::Forbidden(
            "referer tidak diizinkan".to_string(),
        ));
    }
    Err(AppError::Forbidden(
        "origin tidak ada — request cookie butuh header Origin/Referer".to_string(),
    ))
}

fn cookie_header(name: &str, value: &str, max_age: i64, domain: Option<&str>) -> String {
    let mut s = format!("{name}={value}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={max_age}");
    if let Some(d) = domain {
        s.push_str(&format!("; Domain={d}"));
    }
    s
}

fn append_set_cookie(headers: &mut HeaderMap, value: String) {
    // Nilai cookie (JWT / refresh hex) hanya berisi [A-Za-z0-9._-],
    // jadi selalu valid sebagai HeaderValue. Bila gagal, abaikan —
    // jangan pernah panic di path auth.
    if let Ok(v) = HeaderValue::from_str(&value) {
        headers.append(SET_COOKIE, v);
    }
}

/// Setel kedua cookie sesi sesudah login (email-finish / OAuth web).
pub fn set_auth_cookies(
    headers: &mut HeaderMap,
    access: &str,
    refresh: &str,
    domain: Option<&str>,
) {
    append_set_cookie(
        headers,
        cookie_header(ACCESS_COOKIE, access, ACCESS_MAX_AGE_SECS, domain),
    );
    append_set_cookie(
        headers,
        cookie_header(REFRESH_COOKIE, refresh, REFRESH_MAX_AGE_SECS, domain),
    );
}

/// Setel ulang access cookie saja (sesudah /api/auth/refresh).
/// Refresh cookie TIDAK di-set ulang: refresh tidak rotasi, dan
/// Max-Age-nya tidak boleh diperpanjang diam-diam.
pub fn set_access_cookie(headers: &mut HeaderMap, access: &str, domain: Option<&str>) {
    append_set_cookie(
        headers,
        cookie_header(ACCESS_COOKIE, access, ACCESS_MAX_AGE_SECS, domain),
    );
}

/// Hapus kedua cookie sesi (logout): Max-Age=0 + value kosong.
pub fn clear_auth_cookies(headers: &mut HeaderMap, domain: Option<&str>) {
    append_set_cookie(headers, cookie_header(ACCESS_COOKIE, "", 0, domain));
    append_set_cookie(headers, cookie_header(REFRESH_COOKIE, "", 0, domain));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                axum::http::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn cookie_value_parse_beberapa_cookie() {
        let h = headers(&[(
            "cookie",
            "datr=x; aisenpai_access=ACC123; aisenpai_refresh=REF456; theme=dark",
        )]);
        assert_eq!(cookie_value(&h, ACCESS_COOKIE).as_deref(), Some("ACC123"));
        assert_eq!(
            cookie_value(&h, REFRESH_COOKIE).as_deref(),
            Some("REF456")
        );
        assert_eq!(cookie_value(&h, "tidak_ada"), None);
        // Value kosong = tidak ada.
        let h = headers(&[("cookie", "aisenpai_access=; lain=x")]);
        assert_eq!(cookie_value(&h, ACCESS_COOKIE), None);
        // Tanpa header Cookie sama sekali.
        assert_eq!(cookie_value(&HeaderMap::new(), ACCESS_COOKIE), None);
    }

    #[test]
    fn extract_access_token_bearer_didahulukan() {
        let h = headers(&[
            ("authorization", "Bearer TOKEN_BEARER"),
            ("cookie", "aisenpai_access=TOKEN_COOKIE"),
        ]);
        let (t, s) = extract_access_token(&h).unwrap();
        assert_eq!(t, "TOKEN_BEARER");
        assert_eq!(s, AuthSource::Bearer);

        let h = headers(&[("cookie", "aisenpai_access=TOKEN_COOKIE")]);
        let (t, s) = extract_access_token(&h).unwrap();
        assert_eq!(t, "TOKEN_COOKIE");
        assert_eq!(s, AuthSource::Cookie);

        // Bearer kosong -> jatuh ke cookie.
        let h = headers(&[
            ("authorization", "Bearer "),
            ("cookie", "aisenpai_access=TOKEN_COOKIE"),
        ]);
        let (t, s) = extract_access_token(&h).unwrap();
        assert_eq!(t, "TOKEN_COOKIE");
        assert_eq!(s, AuthSource::Cookie);

        assert!(extract_access_token(&HeaderMap::new()).is_none());
    }

    #[test]
    fn cookie_header_atribut_benar() {
        let s = cookie_header(ACCESS_COOKIE, "ACC", ACCESS_MAX_AGE_SECS, Some(".app-premium.my.id"));
        assert_eq!(
            s,
            "aisenpai_access=ACC; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=900; Domain=.app-premium.my.id"
        );
        // Tanpa domain (dev localhost) = host-only, tanpa atribut Domain.
        let s = cookie_header(REFRESH_COOKIE, "REF", REFRESH_MAX_AGE_SECS, None);
        assert_eq!(
            s,
            "aisenpai_refresh=REF; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=2592000"
        );
        assert!(!s.contains("Domain="));
    }

    #[test]
    fn set_dan_clear_cookie_menghasilkan_dua_set_cookie() {
        let mut h = HeaderMap::new();
        set_auth_cookies(&mut h, "ACC", "REF", Some(".app-premium.my.id"));
        let values: Vec<_> = h
            .get_all(SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect();
        assert_eq!(values.len(), 2);
        assert!(values[0].starts_with("aisenpai_access=ACC;"));
        assert!(values[1].starts_with("aisenpai_refresh=REF;"));

        let mut h = HeaderMap::new();
        clear_auth_cookies(&mut h, None);
        let values: Vec<_> = h
            .get_all(SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect();
        assert_eq!(values.len(), 2);
        assert!(values[0].contains("Max-Age=0"));
        assert!(values[1].contains("Max-Age=0"));
    }

    #[test]
    fn check_csrf_origin_allowlist() {
        // Origin sendiri lolos.
        let h = headers(&[("origin", "https://app-premium.my.id")]);
        assert!(check_csrf(&h).is_ok());
        let h = headers(&[("origin", "http://localhost:5173")]);
        assert!(check_csrf(&h).is_ok());
        // Subdomain Vercel (preview deployment) lolos — sama seperti CORS.
        let h = headers(&[("origin", "https://aisenpai-abc123.vercel.app")]);
        assert!(check_csrf(&h).is_ok());
        // Origin asing ditolak.
        let h = headers(&[("origin", "https://evil.example")]);
        assert!(matches!(check_csrf(&h), Err(AppError::Forbidden(_))));
        // Tanpa Origin -> Referer dipakai.
        let h = headers(&[("referer", "https://app-premium.my.id/chat")]);
        assert!(check_csrf(&h).is_ok());
        let h = headers(&[("referer", "https://evil.example/")]);
        assert!(matches!(check_csrf(&h), Err(AppError::Forbidden(_))));
        // Tanpa keduanya -> tolak.
        assert!(matches!(
            check_csrf(&HeaderMap::new()),
            Err(AppError::Forbidden(_))
        ));
    }

    #[test]
    fn is_mutation_membedakan_get_dan_post() {
        assert!(is_mutation(&Method::POST));
        assert!(is_mutation(&Method::PUT));
        assert!(is_mutation(&Method::PATCH));
        assert!(is_mutation(&Method::DELETE));
        assert!(!is_mutation(&Method::GET));
        assert!(!is_mutation(&Method::OPTIONS));
    }
}
