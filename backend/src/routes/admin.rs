// Admin (Modul 8) — semua endpoint di sini butuh role admin
// (extractor AdminUser: tanpa token -> 401, bukan admin -> 403).
//   GET  /api/admin/users            -> daftar user + role + pemakaian
//   POST /api/admin/users/:id/role   -> ubah role (dicatat audit log)
//   GET  /api/admin/payments        -> daftar pembayaran
//   GET  /api/admin/usage           -> agregat pemakaian mingguan
//   GET  /api/admin/audit-logs      -> daftar audit log (tambahan modul 8)
// Aksi ubah role WAJIB tercatat di audit_logs (siapa, kapan, role lama
// -> baru). Admin tidak bisa mengubah role dirinya sendiri (cegah
// lockout tidak sengaja). Bootstrap admin pertama: UPDATE users SET
// role='admin' langsung di psql (tidak ada endpoint register admin).

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

use super::AppState;
use crate::error::{AppError, AppResult};
use crate::middleware::admin::AdminUser;
use crate::models;

#[derive(Deserialize)]
pub struct Pagination {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct UserListQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// Cari berdasarkan email (ILIKE %q%).
    pub q: Option<String>,
}

fn page(p: &Pagination) -> (i64, i64) {
    let limit = p.limit.unwrap_or(50).clamp(1, 100);
    let offset = p.offset.unwrap_or(0).max(0);
    (limit, offset)
}

pub async fn list_users(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(query): Query<UserListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let (limit, offset) = page(&Pagination {
        limit: query.limit,
        offset: query.offset,
    });
    let users = models::list_users_admin(&state.pool, limit, offset, query.q.as_deref()).await?;
    Ok(Json(
        json!({ "users": users, "limit": limit, "offset": offset }),
    ))
}

#[derive(Deserialize)]
pub struct ChangeRoleRequest {
    pub role: String,
}

pub async fn change_role(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<ChangeRoleRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let new_role = req.role.trim().to_lowercase();
    if !matches!(new_role.as_str(), "admin" | "vip" | "free") {
        return Err(AppError::BadRequest(format!(
            "role {new_role} tidak dikenal (admin/vip/free)"
        )));
    }
    if id == admin.0.id {
        return Err(AppError::Forbidden(
            "tidak bisa mengubah role sendiri".to_string(),
        ));
    }
    let Some((_uid, email, old_role)) =
        models::update_user_role(&state.pool, id, &new_role).await?
    else {
        return Err(AppError::NotFound("user tidak ditemukan".to_string()));
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "role_change",
        "user",
        &id.to_string(),
        &json!({
            "email": email,
            "old_role": old_role,
            "new_role": new_role,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({
        "user_id": id,
        "email": email,
        "old_role": old_role,
        "role": new_role,
    })))
}

pub async fn list_payments(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(p): Query<Pagination>,
) -> AppResult<Json<serde_json::Value>> {
    let (limit, offset) = page(&p);
    let payments = models::list_payments_admin(&state.pool, limit, offset).await?;
    Ok(Json(
        json!({ "payments": payments, "limit": limit, "offset": offset }),
    ))
}

pub async fn usage(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<serde_json::Value>> {
    let week_start = crate::services::limits::current_week_start();
    let by_role = models::weekly_usage_by_role(&state.pool).await?;
    let summary = models::admin_usage_summary(&state.pool).await?;
    Ok(Json(json!({
        "week_start": week_start,
        "by_role": by_role,
        "summary": summary,
    })))
}

pub async fn list_audit_logs(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(p): Query<Pagination>,
) -> AppResult<Json<serde_json::Value>> {
    let (limit, offset) = page(&p);
    let logs = models::list_audit_logs(&state.pool, limit, offset).await?;
    Ok(Json(
        json!({ "audit_logs": logs, "limit": limit, "offset": offset }),
    ))
}

// ===========================================================================
// Log upstream chat native (migrasi 0010 — permintaan Rams 19:56 WIB):
// satu baris per percobaan chat native (prompt yang dikirim + respons
// + outcome), untuk halaman "Log Upstream" di admin-web. Tamu ephemeral
// ikut tercatat (conversation_id NULL). Nilai cookie TIDAK PERNAH tampil
// di sini — hanya cookie_id + label.
//   GET /api/admin/upstream-logs     -> list + filter + paginasi
//   GET /api/admin/upstream-logs/:id -> detail (prompt + respons lengkap)
// ===========================================================================

#[derive(Deserialize)]
pub struct UpstreamLogQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub conversation_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub cookie_id: Option<Uuid>,
    pub outcome: Option<String>,
}

pub async fn list_upstream_logs(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(q): Query<UpstreamLogQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let (limit, offset) = page(&Pagination {
        limit: q.limit,
        offset: q.offset,
    });
    let filter = crate::models::upstream_logs::UpstreamLogFilter {
        conversation_id: q.conversation_id,
        user_id: q.user_id,
        cookie_id: q.cookie_id,
        outcome: q.outcome,
    };
    let logs =
        crate::models::upstream_logs::list_upstream_logs(&state.pool, &filter, limit, offset)
            .await?;
    Ok(Json(
        json!({ "upstream_logs": logs, "limit": limit, "offset": offset }),
    ))
}

pub async fn get_upstream_log(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let log = crate::models::upstream_logs::get_upstream_log(&state.pool, id)
        .await?
        .ok_or_else(|| AppError::NotFound("log upstream tidak ditemukan".to_string()))?;
    Ok(Json(json!({ "upstream_log": log })))
}

// ============================================================================
// Cookie upstream (Modul 10) — semua endpoint di bawah butuh role admin.
// KEAMANAN: nilai header cookie TIDAK PERNAH muncul di respons, log,
// atau audit detail. Yang tampil: label, nama cookie, status, mask
// tidak ada — hanya nama. Dekripsi hanya di memori untuk probe sesi
// dan health check.
//   GET    /api/admin/cookies                    -> daftar cookie (metadata)
//   POST   /api/admin/cookies                    -> tambah cookie (header utuh)
//   GET    /api/admin/cookies/:id                -> detail + user terdampak
//   GET    /api/admin/cookies/:id/guest-users     -> user yang pernah terhubung (login pin + tamu anonim)
//   PATCH  /api/admin/cookies/:id                -> ubah label / flag tamu
//   DELETE /api/admin/cookies/:id                -> hapus (409 bila masih
//                                                   dirujuk assignment)
//   POST   /api/admin/cookies/:id/header         -> ganti header utuh
//   POST   /api/admin/cookies/:id/test           -> uji sesi (HTTP saja)
//   POST   /api/admin/cookies/:id/test-chat      -> uji chat penuh (browser)
//   GET    /api/admin/cookies/:id/usage          -> cek sisa token (probe RSC)
//   POST   /api/admin/cookies/:id/refresh        -> paksa pembaruan sesi
//   GET    /api/admin/users/:id/cookies          -> assignment user
//   POST   /api/admin/users/:id/cookies          -> tambah assignment manual
//   DELETE /api/admin/users/:id/cookies/:cookie  -> lepas assignment
// ============================================================================

use crate::models::cookies;
use crate::services::cookie_crypto;
use crate::services::cookie_header::{self, ParsedHeader};
use crate::services::native::client::NativeClient;
use crate::services::native::rotation;
use crate::services::native::session::{probe_session, SessionProbe};
use crate::services::native::token_probe::{check_token_balance, BalanceStatus, TokenBalance};

/// Kunci enkripsi cookie wajib ada untuk semua endpoint cookie.
/// (Installer menghasilkannya saat fresh install; bila belum ada,
/// admin diminta mengisi COOKIE_ENC_KEY di backend.env + restart.)
fn require_enc_key(state: &AppState) -> AppResult<[u8; 32]> {
    state.config.cookie_enc_key.ok_or_else(|| {
        AppError::Internal(
            "COOKIE_ENC_KEY belum dikonfigurasi di server — isi di backend.env \
             (buat dengan: openssl rand -base64 32) lalu restart service"
                .to_string(),
        )
    })
}

fn is_db_code(e: &sqlx::Error, code: &str) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some(code))
}

/// Terima header utuh (string) ATAU cookies_json (array nama/nilai).
/// Validasi §6.3: hatch_sess wajib; error 400 bila tidak valid.
fn parse_cookie_input(
    header: Option<String>,
    json: Option<serde_json::Value>,
) -> AppResult<ParsedHeader> {
    match (header, json) {
        (Some(h), _) => cookie_header::parse_header(&h).map_err(AppError::BadRequest),
        (None, Some(j)) => cookie_header::parse_json_cookies(&j).map_err(AppError::BadRequest),
        (None, None) => Err(AppError::BadRequest(
            "isi cookie_header (string header utuh dari DevTools) atau cookies_json".to_string(),
        )),
    }
}

/// Petakan hasil probe ke (status baru, last_error).
/// - hidup -> active, error dibersihkan.
/// - 401 -> dead; 403 / workspace tidak tersedia -> blocked.
/// - error jaringan (probe tidak sampai ke server) -> status tetap
///   active di konteks tambah/ganti (cookie belum terbukti mati),
///   tapi error dicatat di last_error supaya terlihat di dashboard.
fn status_from_probe(probe: &SessionProbe) -> (&'static str, Option<String>) {
    if probe.alive {
        ("active", None)
    } else if probe.http_status == Some(401) {
        ("dead", probe.error.clone())
    } else if probe.http_status == Some(403)
        || (probe.http_status == Some(200) && probe.error.is_some())
    {
        ("blocked", probe.error.clone())
    } else {
        ("active", probe.error.clone())
    }
}

#[derive(Deserialize)]
pub struct AddCookieRequest {
    pub label: String,
    pub cookie_header: Option<String>,
    pub cookies_json: Option<serde_json::Value>,
    pub is_guest: Option<bool>,
}

pub async fn list_cookies(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<serde_json::Value>> {
    let list = cookies::list_cookies(&state.pool).await?;
    Ok(Json(json!({ "cookies": list })))
}

pub async fn add_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(req): Json<AddCookieRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let key = require_enc_key(&state)?;
    let label = req.label.trim().to_string();
    if label.is_empty() {
        return Err(AppError::BadRequest("label cookie wajib diisi".to_string()));
    }
    let parsed = parse_cookie_input(req.cookie_header, req.cookies_json)?;
    let is_guest = req.is_guest.unwrap_or(false);
    // Uji sesi awal (HTTP saja, tanpa browser) dengan header baru.
    let client = reqwest::Client::new();
    let probe = probe_session(
        &client,
        &state.config.muse_session_url,
        &state.config.muse_wake_url,
        &parsed.canonical,
    )
    .await;
    let (status, _err) = status_from_probe(&probe);
    let (ciphertext, nonce) = cookie_crypto::encrypt(&key, parsed.canonical.as_bytes());
    let mut cookie = cookies::create_cookie(
        &state.pool,
        &label,
        is_guest,
        &ciphertext,
        &nonce,
        &parsed.names,
        Some(admin.0.id),
    )
    .await?;
    // Status hasil probe (bila tidak hidup, tandai sesuai probe).
    if status != "active" || probe.error.is_some() {
        cookies::update_cookie_health(
            &state.pool,
            cookie.id,
            Some(status),
            probe.error.as_deref(),
            probe.rotation_noted,
        )
        .await?;
        cookie.status = status.to_string();
        cookie.last_error = probe.error.clone();
    }
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "cookie.add",
        "upstream_cookie",
        &cookie.id.to_string(),
        &json!({
            "label": label,
            "is_guest": is_guest,
            "cookie_names": parsed.names,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({
        "cookie": cookie,
        "test": {
            "ok": probe.alive,
            "vm_state": probe.vm_state,
            "error": probe.error,
        },
        "warnings": parsed.warnings,
    })))
}

pub async fn get_cookie(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(cookie) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let affected = cookies::list_cookie_assignments(&state.pool, id).await?;
    Ok(Json(json!({
        "cookie": cookie,
        "affected_users": affected,
    })))
}

/// GET /api/admin/cookies/:id/guest-users — "Pengguna yang pernah
/// terhubung" (migrasi 0006 + 0008). Dua sumber, dipisah jelas:
/// (a) `login_users`: user LOGIN yang pernah memakai cookie ini —
///     GABUNGAN dua sumber (migrasi 0008): conversation yang pin ke
///     cookie ini (`list_cookie_pinned_users`) + jejak chat
///     (`cookie_user_usage`, ditulis client native sesudah Done —
///     tampil juga bila conversation-nya sudah dihapus atau chat
///     lewat /v1 tanpa conversation). Dedupe per user_id;
///     `last_used` = max keduanya; `pinned_conversations` dari query
///     pinned (0 bila hanya dari usage).
/// (b) `guest_seen`: tamu ANONIM dari `cookie_guest_seen` — hash device
///     dipotong 12 karakter untuk tampil (hash utuh tidak pernah
///     keluar dari server), tanpa email/IP/isi.
/// Mode muse2api tidak memakai cookie apa pun — daftar ini hanya terisi
/// dari chat mode native (dan dari pin conversation login yang ada).
pub async fn list_cookie_guest_users(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(cookie) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let login_users = cookies::list_cookie_login_users(&state.pool, id).await?;
    let seen = cookies::list_cookie_guest_seen(&state.pool, id).await?;
    let guest_seen: Vec<serde_json::Value> = seen
        .iter()
        .map(|r| {
            json!({
                "device_hash_prefix": r.guest_device_hash.chars().take(12).collect::<String>(),
                "first_seen": r.first_seen,
                "last_seen": r.last_seen,
                "chat_count": r.chat_count,
            })
        })
        .collect();
    Ok(Json(json!({
        "cookie_id": cookie.id,
        "label": cookie.label,
        "login_users": login_users,
        "guest_seen": guest_seen,
    })))
}

#[derive(Deserialize)]
pub struct PatchCookieRequest {
    pub label: Option<String>,
    pub is_guest: Option<bool>,
}

pub async fn patch_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<PatchCookieRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(current) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let label = req
        .label
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or(current.label.clone());
    let is_guest = req.is_guest.unwrap_or(current.is_guest);
    let Some(updated) = cookies::update_cookie_meta(&state.pool, id, &label, is_guest).await?
    else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "cookie.patch",
        "upstream_cookie",
        &id.to_string(),
        &json!({
            "label": label,
            "is_guest": is_guest,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({ "cookie": updated })))
}

pub async fn delete_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(cookie) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    match cookies::delete_cookie(&state.pool, id).await {
        Ok(0) => Err(AppError::NotFound("cookie tidak ditemukan".to_string())),
        Ok(_) => {
            models::record_audit_log(
                &state.pool,
                admin.0.id,
                "cookie.delete",
                "upstream_cookie",
                &id.to_string(),
                &json!({
                    "label": cookie.label,
                    "actor_email": admin.0.email,
                }),
            )
            .await?;
            Ok(Json(json!({ "deleted": true, "id": id, "label": cookie.label })))
        }
        Err(e) if is_db_code(&e, "23503") => Err(AppError::Conflict(
            "cookie masih dirujuk assignment user — lepas/re-assign dulu sebelum menghapus"
                .to_string(),
        )),
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize)]
pub struct ReplaceHeaderRequest {
    pub cookie_header: Option<String>,
    pub cookies_json: Option<serde_json::Value>,
}

pub async fn replace_cookie_header(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<ReplaceHeaderRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let key = require_enc_key(&state)?;
    let Some(_current) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let parsed = parse_cookie_input(req.cookie_header, req.cookies_json)?;
    // Uji header baru dulu; bila lolos, cookie hidup lagi (status active).
    let client = reqwest::Client::new();
    let probe = probe_session(
        &client,
        &state.config.muse_session_url,
        &state.config.muse_wake_url,
        &parsed.canonical,
    )
    .await;
    let (status, last_error) = status_from_probe(&probe);
    let (ciphertext, nonce) = cookie_crypto::encrypt(&key, parsed.canonical.as_bytes());
    let Some(updated) = cookies::replace_cookie_header(
        &state.pool,
        id,
        &ciphertext,
        &nonce,
        &parsed.names,
        status,
        last_error.as_deref(),
    )
    .await?
    else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "cookie.replace_header",
        "upstream_cookie",
        &id.to_string(),
        &json!({
            "label": updated.label,
            "cookie_names": parsed.names,
            "new_status": status,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({
        "cookie": updated,
        "test": {
            "ok": probe.alive,
            "vm_state": probe.vm_state,
            "error": probe.error,
        },
        "warnings": parsed.warnings,
    })))
}

/// Uji sesi (cepat, HTTP saja): GET /api/session + wake bila perlu.
/// Tidak membuka browser. Respons §7: {ok, vm_state, status_baru, detail}.
pub async fn test_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let key = require_enc_key(&state)?;
    let Some(cookie) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let Some((ciphertext, nonce)) = cookies::get_cookie_ciphertext(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let header = cookie_crypto::decrypt(&key, &nonce, &ciphertext)
        .map_err(AppError::Internal)
        .and_then(|b| {
            String::from_utf8(b).map_err(|_| {
                AppError::Internal("header cookie tersimpan bukan UTF-8".to_string())
            })
        })?;
    let client = reqwest::Client::new();
    let probe = probe_session(
        &client,
        &state.config.muse_session_url,
        &state.config.muse_wake_url,
        &header,
    )
    .await;
    // §16 — auto-rotasi (pola renew_session_http): merge Set-Cookie
    // dari respons HTTP 200, apa pun isi body-nya. Respons non-2xx
    // tidak pernah di-merge (lihat rotation.rs).
    if probe.http_status == Some(200) {
        rotation::apply_rotation_if_any(
            &state.pool,
            &key,
            id,
            &header,
            &probe.set_cookies,
            cookie.expires_at,
            cookie.status.as_str(),
            cookie.rotation_noted_at,
        )
        .await;
    }
    let (status, _err) = status_from_probe(&probe);
    // Error jaringan: status tetap (jangan bunuh cookie karena gangguan).
    let new_status = if probe.http_status.is_some() {
        Some(status)
    } else {
        None
    };
    cookies::update_cookie_health(
        &state.pool,
        id,
        new_status,
        probe.error.as_deref(),
        probe.rotation_noted,
    )
    .await?;
    let status_baru = new_status.unwrap_or(cookie.status.as_str()).to_string();
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "cookie.test",
        "upstream_cookie",
        &id.to_string(),
        &json!({
            "label": cookie.label,
            "ok": probe.alive,
            "status_baru": status_baru,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({
        "ok": probe.alive,
        "vm_state": probe.vm_state,
        "status_baru": status_baru,
        "detail": probe.error.unwrap_or_else(|| "sesi hidup".to_string()),
    })))
}

/// Hitung (percent_used, token_status) dari hasil probe mentah untuk
/// disimpan ke `upstream_cookies` (migrasi 0008).
/// - persen: `usage.percentUsed` bila ada (dibulatkan, dijepit 0..100);
///   bila tidak ada, dihitung dari topup (`100 * (1 - balance/total)`,
///   mis. balance=total -> 0% used — sesuai label upstream "0% used");
///   NULL bila keduanya tidak tersedia.
/// - status: mapping yang sama dengan probe (`sufficient` /
///   `exhausted` / `unknown`).
fn token_percent_and_status(balance: &TokenBalance) -> (Option<i32>, &'static str) {
    let status = match balance.status {
        BalanceStatus::Sufficient => "sufficient",
        BalanceStatus::Exhausted => "exhausted",
        BalanceStatus::Unknown => "unknown",
    };
    let percent = balance
        .percent_used
        .map(|p| p.round().clamp(0.0, 100.0) as i32)
        .or_else(|| match (balance.topup_balance, balance.topup_total) {
            (Some(bal), Some(total)) if total > 0 => Some(
                ((1.0 - bal as f64 / total as f64) * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as i32,
            ),
            _ => None,
        });
    (percent, status)
}

/// Label upstream dari hasil probe mentah untuk disimpan ke
/// `upstream_cookies.token_label` (migrasi 0009): label baris topup
/// dulu (mis. "0% used (1B tokens left)"), fallback nama tier, lalu
/// jenis subscription. None bila semuanya kosong.
fn token_label(balance: &TokenBalance) -> Option<String> {
    [balance.topup_row_label.as_deref(), balance.tier_name.as_deref(), balance.subscription_type.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_string)
}

/// GET /api/admin/cookies/{id}/usage — cek sisa token/kuota upstream
/// cookie ini (probe Server Action muse.ai, §15 desain).
/// Respons berisi angka MENTAH apa adanya (topupBalance/topupTotal +
/// label upstream) + status: sufficient | exhausted | unknown.
/// Probe "unknown" TIDAK mengubah status cookie dan TIDAK menggagalkan
/// apa pun — lihat token_probe.rs.
/// (Migrasi 0008: hasil probe JUGA disimpan ke kolom token_* cookie
/// ini — `token_percent_used` / `token_status` / `token_checked_at` —
/// supaya dashboard bisa menampilkan sisa token tanpa mem-probe ulang.
/// Gagal simpan tidak menggagalkan respons.)
pub async fn get_cookie_usage(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let key = require_enc_key(&state)?;
    let Some(cookie) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let Some((ciphertext, nonce)) = cookies::get_cookie_ciphertext(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let header = cookie_crypto::decrypt(&key, &nonce, &ciphertext)
        .map_err(AppError::Internal)
        .and_then(|b| {
            String::from_utf8(b).map_err(|_| {
                AppError::Internal("header cookie tersimpan bukan UTF-8".to_string())
            })
        })?;
    let client = reqwest::Client::new();
    let balance = check_token_balance(
        &client,
        state.config.muse_token_probe_url.as_deref(),
        &header,
    )
    .await;
    let (percent, token_status) = token_percent_and_status(&balance);
    if let Err(e) = cookies::update_cookie_token_status(
        &state.pool,
        id,
        percent,
        token_status,
        token_label(&balance).as_deref(),
    )
    .await
    {
        tracing::warn!("usage: gagal menyimpan status token cookie {id}: {e}");
    }
    Ok(Json(json!({
        "cookie_id": id,
        "label": cookie.label,
        "status": cookie.status,
        "usage": balance,
    })))
}

/// POST /api/admin/cookies/usage-refresh — probe ulang sisa token
/// SEMUA cookie sekaligus (migrasi 0008).
/// Probe jalan SEQUENSIAL satu per satu (JANGAN paralel — satu sesi
/// muse.ai per cookie, hindari rate-limit bersamaan); tiap hasil
/// disimpan ke kolom token_* cookie itu (lihat
/// `token_percent_and_status`). Cookie yang gagal di-probe (dekripsi
/// gagal / probe unknown / DB error) mendapat status 'unknown' +
/// percent NULL, dan refresh LANJUT ke cookie berikutnya.
/// Respons ringkasan:
/// `{total, ok, exhausted, unknown, results: [{cookie_id, label,
/// status}]}` — `status` per cookie = token_status-nya, `ok` =
/// jumlah 'sufficient'.
pub async fn refresh_all_cookie_usage(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<serde_json::Value>> {
    let key = require_enc_key(&state)?;
    let list = cookies::list_cookies(&state.pool).await?;
    let total = list.len();
    let mut ok = 0usize;
    let mut exhausted = 0usize;
    let mut unknown = 0usize;
    let mut results = Vec::with_capacity(total);
    let client = reqwest::Client::new();
    for cookie in &list {
        let balance_opt: Option<TokenBalance> =
            match cookies::get_cookie_ciphertext(&state.pool, cookie.id).await {
                Some((ciphertext, nonce)) => {
                    match cookie_crypto::decrypt(&key, &nonce, &ciphertext)
                        .ok()
                        .and_then(|b| String::from_utf8(b).ok())
                    {
                        Some(header) => Some(
                            check_token_balance(
                                &client,
                                state.config.muse_token_probe_url.as_deref(),
                                &header,
                            )
                            .await,
                        ),
                        None => None,
                    }
                }
                None => None,
            };
        let (percent, token_status): (Option<i32>, &str) = match &balance_opt {
            Some(balance) => token_percent_and_status(balance),
            None => (None, "unknown"),
        };
        let label = balance_opt.as_ref().and_then(token_label);
        if let Err(e) = cookies::update_cookie_token_status(
            &state.pool,
            cookie.id,
            percent,
            token_status,
            label.as_deref(),
        )
        .await
        {
            tracing::warn!(
                "usage-refresh: gagal menyimpan status token cookie {}: {e}",
                cookie.id
            );
        }
        match token_status {
            "sufficient" => ok += 1,
            "exhausted" => exhausted += 1,
            _ => unknown += 1,
        }
        results.push(json!({
            "cookie_id": cookie.id,
            "label": cookie.label,
            "status": token_status,
            "token_label": label,
        }));
    }
    Ok(Json(json!({
        "total": total,
        "ok": ok,
        "exhausted": exhausted,
        "unknown": unknown,
        "results": results,
    })))
}

#[derive(Deserialize)]
pub struct TestChatRequest {
    pub prompt: Option<String>,
}

/// POST /api/admin/cookies/{id}/test-chat — uji chat penuh via browser
/// (§7): kirim prompt (default "ping"), tunggu token pertama, maks 60 dtk.
/// Memakai satu slot semaphore global. Respons: {ok, first_token_ms,
/// snippet, detail}. Tidak mengubah pin/assignment apa pun.
pub async fn test_chat_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<TestChatRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(cookie) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let prompt = req
        .prompt
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "ping".to_string());
    let client = NativeClient::new(state.pool.clone(), Arc::clone(&state.config));
    let result = client
        .test_chat(id, &prompt)
        .await
        .map_err(|e| e.to_app_error())?;
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "cookie.test_chat",
        "upstream_cookie",
        &id.to_string(),
        &json!({
            "label": cookie.label,
            "ok": result.ok,
            "first_token_ms": result.first_token_ms,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({
        "ok": result.ok,
        "first_token_ms": result.first_token_ms,
        "snippet": result.snippet,
        "detail": result.detail,
    })))
}

/// Paksa pembaruan sesi sekarang (/api/session + wake bila perlu).
/// Implementasinya sama dengan uji sesi — bedanya niat (admin memaksa
/// refresh, bukan sekadar mengetes) dan jejak audit-nya.
pub async fn refresh_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let key = require_enc_key(&state)?;
    let Some(cookie) = cookies::get_cookie(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let Some((ciphertext, nonce)) = cookies::get_cookie_ciphertext(&state.pool, id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let header = cookie_crypto::decrypt(&key, &nonce, &ciphertext)
        .map_err(AppError::Internal)
        .and_then(|b| {
            String::from_utf8(b).map_err(|_| {
                AppError::Internal("header cookie tersimpan bukan UTF-8".to_string())
            })
        })?;
    let client = reqwest::Client::new();
    let probe = probe_session(
        &client,
        &state.config.muse_session_url,
        &state.config.muse_wake_url,
        &header,
    )
    .await;
    // §16 — auto-rotasi (pola renew_session_http): merge Set-Cookie
    // dari respons HTTP 200, apa pun isi body-nya. Respons non-2xx
    // tidak pernah di-merge (lihat rotation.rs).
    if probe.http_status == Some(200) {
        rotation::apply_rotation_if_any(
            &state.pool,
            &key,
            id,
            &header,
            &probe.set_cookies,
            cookie.expires_at,
            cookie.status.as_str(),
            cookie.rotation_noted_at,
        )
        .await;
    }
    let (status, _err) = status_from_probe(&probe);
    let new_status = if probe.http_status.is_some() {
        Some(status)
    } else {
        None
    };
    cookies::update_cookie_health(
        &state.pool,
        id,
        new_status,
        probe.error.as_deref(),
        probe.rotation_noted,
    )
    .await?;
    let status_baru = new_status.unwrap_or(cookie.status.as_str()).to_string();
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "cookie.refresh",
        "upstream_cookie",
        &id.to_string(),
        &json!({
            "label": cookie.label,
            "ok": probe.alive,
            "status_baru": status_baru,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({
        "ok": probe.alive,
        "vm_state": probe.vm_state,
        "status_baru": status_baru,
        "detail": probe.error.unwrap_or_else(|| "sesi hidup".to_string()),
    })))
}

pub async fn list_user_cookies(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(user) = models::find_user_by_id(&state.pool, id).await? else {
        return Err(AppError::NotFound("user tidak ditemukan".to_string()));
    };
    let assignments = cookies::list_user_assignments(&state.pool, id).await?;
    Ok(Json(json!({
        "user_id": id,
        "email": user.email,
        "role": user.role,
        "assignments": assignments,
    })))
}

#[derive(Deserialize)]
pub struct AddUserCookieRequest {
    pub cookie_id: Uuid,
    pub slot: i32,
}

pub async fn add_user_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<AddUserCookieRequest>,
) -> AppResult<Json<serde_json::Value>> {
    if !(1..=5).contains(&req.slot) {
        return Err(AppError::BadRequest("slot harus 1..5".to_string()));
    }
    let Some(user) = models::find_user_by_id(&state.pool, id).await? else {
        return Err(AppError::NotFound("user tidak ditemukan".to_string()));
    };
    let Some(cookie) = cookies::get_cookie(&state.pool, req.cookie_id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    if cookie.is_guest {
        return Err(AppError::BadRequest(
            "cookie tamu tidak pernah masuk assignment VIP/free".to_string(),
        ));
    }
    if cookie.status != "active" {
        return Err(AppError::BadRequest(format!(
            "cookie '{}' tidak sehat (status: {}) — hanya cookie active yang bisa di-assign",
            cookie.label, cookie.status
        )));
    }
    match cookies::add_assignment(&state.pool, id, req.cookie_id, req.slot, Some(admin.0.id))
        .await
    {
        Ok(()) => {
            models::record_audit_log(
                &state.pool,
                admin.0.id,
                "cookie.assign",
                "user",
                &id.to_string(),
                &json!({
                    "email": user.email,
                    "cookie_label": cookie.label,
                    "cookie_id": req.cookie_id.to_string(),
                    "slot": req.slot,
                    "actor_email": admin.0.email,
                }),
            )
            .await?;
            Ok(Json(json!({
                "user_id": id,
                "email": user.email,
                "cookie_id": req.cookie_id,
                "slot": req.slot,
            })))
        }
        Err(e) if is_db_code(&e, "23505") => Err(AppError::Conflict(
            "user sudah punya assignment ke cookie ini, atau slot itu sudah terisi".to_string(),
        )),
        Err(e) => Err(e.into()),
    }
}

pub async fn remove_user_cookie(
    State(state): State<AppState>,
    admin: AdminUser,
    Path((id, cookie_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(user) = models::find_user_by_id(&state.pool, id).await? else {
        return Err(AppError::NotFound("user tidak ditemukan".to_string()));
    };
    let Some(cookie) = cookies::get_cookie(&state.pool, cookie_id).await else {
        return Err(AppError::NotFound("cookie tidak ditemukan".to_string()));
    };
    let n = cookies::remove_assignment(&state.pool, id, cookie_id).await?;
    if n == 0 {
        return Err(AppError::NotFound(
            "assignment tidak ditemukan".to_string(),
        ));
    }
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "cookie.unassign",
        "user",
        &id.to_string(),
        &json!({
            "email": user.email,
            "cookie_label": cookie.label,
            "cookie_id": cookie_id.to_string(),
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({ "removed": true, "user_id": id, "cookie_id": cookie_id })))
}
