// Model + query cookie upstream (Modul 10, §3/§7 desain).
// PERINGATAN KEAMANAN: nilai header cookie terenkripsi TIDAK PERNAH
// dikembalikan ke pemanggil API. Fungsi di sini hanya mengembalikan
// metadata (label, nama cookie, status). Dekripsi hanya terjadi di
// dalam service yang membutuhkannya (health check / native client),
// dan hasil dekripsi tidak pernah ditulis ke log.
// `status` dipilih sebagai `status::text` agar enum Postgres terbaca
// sebagai String.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

/// Satu baris upstream_cookies — TANPA nilai header (hanya metadata).
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct UpstreamCookie {
    pub id: Uuid,
    pub label: String,
    pub is_guest: bool,
    pub cookie_names: Vec<String>,
    pub status: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub use_count: i64,
    pub rotation_noted_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Satu assignment user -> cookie, dengan metadata cookie (untuk
/// halaman detail user). Slot 1..5 = urutan fallback.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AssignmentWithCookie {
    pub cookie_id: Uuid,
    pub label: String,
    pub is_guest: bool,
    pub cookie_names: Vec<String>,
    pub status: String,
    pub slot: i32,
    pub assigned_at: DateTime<Utc>,
}

/// Satu assignment dari sisi cookie: user yang terdampak bila cookie
/// ini mati (untuk halaman detail cookie, §5.3 desain).
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AssignmentWithUser {
    pub user_id: Uuid,
    pub email: String,
    pub role: String,
    pub slot: i32,
    pub assigned_at: DateTime<Utc>,
    /// Jumlah conversation user itu yang sedang pin ke cookie ini.
    pub pinned_conversations: i64,
}

const COOKIE_COLS: &str = "id, label, is_guest, cookie_names, status::text AS status, \
    expires_at, last_checked_at, last_used_at, use_count, rotation_noted_at, \
    last_error, created_at, updated_at";

pub async fn create_cookie(
    pool: &PgPool,
    label: &str,
    is_guest: bool,
    ciphertext: &[u8],
    nonce: &[u8],
    names: &[String],
    created_by: Option<Uuid>,
) -> Result<UpstreamCookie, sqlx::Error> {
    // expires_at awal = import + 2 hari (estimasi umur hatch_vml, §1.3).
    sqlx::query_as(&format!(
        "INSERT INTO upstream_cookies \
         (label, is_guest, cookie_header_encrypted, cookie_header_nonce, cookie_names, expires_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, now() + interval '2 days', $6) \
         RETURNING {COOKIE_COLS}"
    ))
    .bind(label)
    .bind(is_guest)
    .bind(ciphertext)
    .bind(nonce)
    .bind(names)
    .bind(created_by)
    .fetch_one(pool)
    .await
}

pub async fn list_cookies(pool: &PgPool) -> Result<Vec<UpstreamCookie>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {COOKIE_COLS} FROM upstream_cookies ORDER BY created_at ASC"
    ))
    .fetch_all(pool)
    .await
}

pub async fn get_cookie(pool: &PgPool, id: Uuid) -> Option<UpstreamCookie> {
    sqlx::query_as(&format!(
        "SELECT {COOKIE_COLS} FROM upstream_cookies WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

/// Ambil (ciphertext, nonce) untuk dekripsi internal (health check /
/// uji sesi / native client). TIDAK PERNAH dipakai untuk respons API.
pub async fn get_cookie_ciphertext(pool: &PgPool, id: Uuid) -> Option<(Vec<u8>, Vec<u8>)> {
    sqlx::query_as::<_, (Vec<u8>, Vec<u8>)>(
        "SELECT cookie_header_encrypted, cookie_header_nonce FROM upstream_cookies WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

pub async fn update_cookie_meta(
    pool: &PgPool,
    id: Uuid,
    label: &str,
    is_guest: bool,
) -> Result<Option<UpstreamCookie>, sqlx::Error> {
    sqlx::query_as(&format!(
        "UPDATE upstream_cookies SET label = $2, is_guest = $3 WHERE id = $1 \
         RETURNING {COOKIE_COLS}"
    ))
    .bind(id)
    .bind(label)
    .bind(is_guest)
    .fetch_optional(pool)
    .await
}

pub async fn replace_cookie_header(
    pool: &PgPool,
    id: Uuid,
    ciphertext: &[u8],
    nonce: &[u8],
    names: &[String],
    new_status: &str,
    last_error: Option<&str>,
) -> Result<Option<UpstreamCookie>, sqlx::Error> {
    // Header baru = sesi baru: expires_at di-reset ke import + 2 hari,
    // last_error dibersihkan bila status kembali active.
    sqlx::query_as(&format!(
        "UPDATE upstream_cookies SET \
           cookie_header_encrypted = $2, cookie_header_nonce = $3, \
           cookie_names = $4, status = $5::cookie_status, last_error = $6, \
           expires_at = now() + interval '2 days', last_checked_at = now() \
         WHERE id = $1 RETURNING {COOKIE_COLS}"
    ))
    .bind(id)
    .bind(ciphertext)
    .bind(nonce)
    .bind(names)
    .bind(new_status)
    .bind(last_error)
    .fetch_optional(pool)
    .await
}

/// Hapus cookie. Gagal (foreign_key_violation) bila masih ada assignment
/// — RESTRICT disengaja, admin harus re-assign dulu (§3 desain).
pub async fn delete_cookie(pool: &PgPool, id: Uuid) -> Result<u64, sqlx::Error> {
    let r = sqlx::query("DELETE FROM upstream_cookies WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected())
}

/// Simpan hasil health check / uji sesi.
/// `new_status`: Some("active"/"dead"/"blocked") untuk mengubah status;
/// None bila status harus tetap (mis. error jaringan sesaat).
pub async fn update_cookie_health(
    pool: &PgPool,
    id: Uuid,
    new_status: Option<&str>,
    last_error: Option<&str>,
    rotation_noted: bool,
) -> Result<(), sqlx::Error> {
    if let Some(status) = new_status {
        sqlx::query(
            "UPDATE upstream_cookies SET status = $2::cookie_status, last_checked_at = now(), \
             last_error = $3, \
             rotation_noted_at = CASE WHEN $4 THEN now() ELSE rotation_noted_at END \
             WHERE id = $1",
        )
        .bind(id)
        .bind(status)
        .bind(last_error)
        .bind(rotation_noted)
        .execute(pool)
        .await?;
    } else {
        sqlx::query(
            "UPDATE upstream_cookies SET last_checked_at = now(), last_error = $2, \
             rotation_noted_at = CASE WHEN $3 THEN now() ELSE rotation_noted_at END \
             WHERE id = $1",
        )
        .bind(id)
        .bind(last_error)
        .bind(rotation_noted)
        .execute(pool)
        .await?;
    }
    Ok(())
}

pub async fn list_user_assignments(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<AssignmentWithCookie>, sqlx::Error> {
    sqlx::query_as(
        "SELECT a.cookie_id, c.label, c.is_guest, c.cookie_names, c.status::text AS status, \
                a.slot, a.assigned_at \
         FROM user_cookie_assignments a \
         JOIN upstream_cookies c ON c.id = a.cookie_id \
         WHERE a.user_id = $1 ORDER BY a.slot ASC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn list_cookie_assignments(
    pool: &PgPool,
    cookie_id: Uuid,
) -> Result<Vec<AssignmentWithUser>, sqlx::Error> {
    sqlx::query_as(
        "SELECT a.user_id, u.email, u.role::text AS role, a.slot, a.assigned_at, \
                (SELECT COUNT(*) FROM conversations conv \
                 WHERE conv.user_id = a.user_id AND conv.upstream_cookie_id = a.cookie_id) \
                 AS pinned_conversations \
         FROM user_cookie_assignments a \
         JOIN users u ON u.id = a.user_id \
         WHERE a.cookie_id = $1 ORDER BY a.slot ASC",
    )
    .bind(cookie_id)
    .fetch_all(pool)
    .await
}

pub async fn add_assignment(
    pool: &PgPool,
    user_id: Uuid,
    cookie_id: Uuid,
    slot: i32,
    assigned_by: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO user_cookie_assignments (user_id, cookie_id, slot, assigned_by) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(user_id)
    .bind(cookie_id)
    .bind(slot)
    .bind(assigned_by)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_assignment(
    pool: &PgPool,
    user_id: Uuid,
    cookie_id: Uuid,
) -> Result<u64, sqlx::Error> {
    let r = sqlx::query(
        "DELETE FROM user_cookie_assignments WHERE user_id = $1 AND cookie_id = $2",
    )
    .bind(user_id)
    .bind(cookie_id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}

// ============================================================================
// Helper Fase 2 — alokasi tetap + pin per-conversation (§5 desain).
// ============================================================================

/// Cookie sehat (status='active') yang paling sedikit pemakainya, untuk
/// assignment baru / top-up / pin admin. Urutan "paling sedikit pemakai"
/// (§5.1): jumlah assignment yang menunjuk cookie itu, lalu use_count,
/// lalu last_used_at (NULL dulu). `include_guest=false` mengecualikan
/// cookie khusus tamu (tidak pernah masuk assignment VIP/free).
pub async fn least_loaded_healthy(
    pool: &PgPool,
    exclude: &[Uuid],
    include_guest: bool,
    limit: i64,
) -> Result<Vec<UpstreamCookie>, sqlx::Error> {
    let guest_filter = if include_guest { "" } else { "AND is_guest = FALSE" };
    sqlx::query_as(&format!(
        "SELECT {COOKIE_COLS} FROM upstream_cookies c \
         WHERE status = 'active' {guest_filter} AND id != ALL($1) \
         ORDER BY (SELECT COUNT(*) FROM user_cookie_assignments a WHERE a.cookie_id = c.id) ASC, \
                  c.use_count ASC, c.last_used_at ASC NULLS FIRST \
         LIMIT $2"
    ))
    .bind(exclude)
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// Cookie sehat yang BELUM dirujuk assignment VIP/free mana pun
/// (pool unassigned untuk tamu, §5.2/D10). Cookie tamu (is_guest)
/// tidak termasuk — itu fallback terakhir tamu, bukan pool ini.
pub async fn list_unassigned_healthy(pool: &PgPool) -> Result<Vec<UpstreamCookie>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {COOKIE_COLS} FROM upstream_cookies c \
         WHERE status = 'active' AND is_guest = FALSE \
           AND NOT EXISTS (SELECT 1 FROM user_cookie_assignments a WHERE a.cookie_id = c.id) \
         ORDER BY (SELECT COUNT(*) FROM conversations conv \
                   WHERE conv.upstream_cookie_id = c.id AND conv.deleted_at IS NULL) ASC, \
                  c.use_count ASC, c.last_used_at ASC NULLS FIRST"
    ))
    .fetch_all(pool)
    .await
}

/// Pin cookie conversation (kolom conversations.upstream_cookie_id).
pub async fn get_conversation_pin(
    pool: &PgPool,
    conversation_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT upstream_cookie_id FROM conversations WHERE id = $1",
    )
    .bind(conversation_id)
    .fetch_optional(pool)
    .await
    .map(|r| r.flatten())
}

/// Tulis / pindahkan pin conversation. Dipakai saat conversation dibuat
/// dan saat fallback berurutan (§5.2) — pin menetap di slot baru.
pub async fn set_conversation_pin(
    pool: &PgPool,
    conversation_id: Uuid,
    cookie_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE conversations SET upstream_cookie_id = $2 WHERE id = $1")
        .bind(conversation_id)
        .bind(cookie_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Jumlah conversation (belum dihapus) yang pin ke cookie ini — ukuran
/// beban untuk memilih pin least-loaded (§5.2).
pub async fn count_pinned_conversations(
    pool: &PgPool,
    cookie_id: Uuid,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM conversations \
         WHERE upstream_cookie_id = $1 AND deleted_at IS NULL",
    )
    .bind(cookie_id)
    .fetch_one(pool)
    .await
}

/// Catat pemakaian cookie sesudah satu chat native berhasil:
/// use_count + 1, last_used_at = sekarang.
pub async fn touch_cookie_usage(pool: &PgPool, cookie_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE upstream_cookies SET use_count = use_count + 1, last_used_at = now() WHERE id = $1",
    )
    .bind(cookie_id)
    .execute(pool)
    .await?;
    Ok(())
}
