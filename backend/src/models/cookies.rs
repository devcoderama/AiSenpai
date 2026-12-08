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
    /// Nama cookie yang dirotasi pada merge terakhir (nama saja — aman
    /// tampil di dashboard). Diperbarui tiap auto-rotasi (§16).
    pub last_rotation_names: Vec<String>,
    /// Kapan audit "cookie.expiry_soon" pertama kali ditulis (NULL =
    /// belum pernah diperingatkan). Direset saat header diganti utuh
    /// atau rotasi memperpanjang expiry keluar jendela <6 jam.
    pub expiry_warned_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// Hasil probe token RSC terakhir (migrasi 0008): persen kuota
    /// terpakai (0..100), status 'sufficient'/'exhausted'/'unknown',
    /// dan kapan probe itu jalan. TAMPILAN ADMIN SAJA — tidak dipakai
    /// alokasi/fallback (probe rapuh; "token habis" pemakaian =
    /// kegagalan saat cookie dipakai, bukan kolom ini).
    pub token_percent_used: Option<i32>,
    pub token_status: Option<String>,
    pub token_checked_at: Option<DateTime<Utc>>,
    /// Label upstream dari probe terakhir (migrasi 0009): mis.
    /// "0% used (1B tokens left)" / nama tier.
    pub token_label: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Dihitung SQL: expires_at < sekarang + 6 jam (§16). Bukan kolom
    /// tabel — dihitung di COOKIE_COLS agar list/detail langsung bisa
    /// menampilkan lencana "segera kedaluwarsa".
    pub expires_soon: bool,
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

/// Satu baris `cookie_guest_seen` (migrasi 0006): jejak ANONIM tamu
/// yang pernah memakai cookie ini. Hanya hash device — tanpa email,
/// IP mentah, isi pesan/file/thread.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct GuestSeenRow {
    pub guest_device_hash: String,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    pub chat_count: i64,
}

/// Satu user LOGIN yang percakapannya pernah pin ke cookie ini
/// (migrasi 0006, seksi "pernah terhubung"): dari `conversations`
/// (bukan assignment) — jadi tampil juga bila assignment-nya sudah
/// dilepas tapi conversation-nya masih pin ke cookie ini.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PinnedUserRow {
    pub user_id: Uuid,
    pub email: String,
    pub role: String,
    pub pinned_conversations: i64,
    pub last_used: Option<DateTime<Utc>>,
}

const COOKIE_COLS: &str = "id, label, is_guest, cookie_names, status::text AS status, \
    expires_at, last_checked_at, last_used_at, use_count, rotation_noted_at, \
    last_rotation_names, expiry_warned_at, \
    (expires_at IS NOT NULL AND expires_at < now() + interval '6 hours') AS expires_soon, \
    last_error, token_percent_used, token_status, token_checked_at, token_label, created_at, updated_at";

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
    // last_error dibersihkan bila status kembali active, dan peringatan
    // expiry direset (sesi segar belum perlu diperingatkan).
    sqlx::query_as(&format!(
        "UPDATE upstream_cookies SET \
           cookie_header_encrypted = $2, cookie_header_nonce = $3, \
           cookie_names = $4, status = $5::cookie_status, last_error = $6, \
           expires_at = now() + interval '2 days', last_checked_at = now(), \
           expiry_warned_at = NULL \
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

/// Simpan hasil auto-rotasi (§16): header hasil merge (terenkripsi),
/// nama-nama cookie, `rotation_noted_at` = sekarang,
/// `last_rotation_names` = nama yang dirotasi, dan `expires_at` baru
/// HANYA bila `new_expires_at` Some (expiry hatch_vml yang lebih
/// lambat — lihat rotation::expiry_after_merge). Bila expiry baru
/// keluar dari jendela <6 jam, `expiry_warned_at` direset agar
/// peringatan bisa menyala lagi saat expiry berikutnya mendekat.
pub async fn apply_cookie_rotation(
    pool: &PgPool,
    id: Uuid,
    ciphertext: &[u8],
    nonce: &[u8],
    names: &[String],
    new_expires_at: Option<DateTime<Utc>>,
    rotated_names: &[String],
) -> Result<Option<UpstreamCookie>, sqlx::Error> {
    sqlx::query_as(&format!(
        "UPDATE upstream_cookies SET \
           cookie_header_encrypted = $2, cookie_header_nonce = $3, \
           cookie_names = $4, rotation_noted_at = now(), \
           last_rotation_names = $5, \
           expires_at = COALESCE($6, expires_at), \
           expiry_warned_at = CASE \
             WHEN $6 IS NOT NULL AND $6 > now() + interval '6 hours' THEN NULL \
             ELSE expiry_warned_at END \
         WHERE id = $1 RETURNING {COOKIE_COLS}"
    ))
    .bind(id)
    .bind(ciphertext)
    .bind(nonce)
    .bind(names)
    .bind(rotated_names)
    .bind(new_expires_at)
    .fetch_optional(pool)
    .await
}

/// Tandai peringatan expiry sudah ditulis (sekali saja — dipanggil
/// bersamaan dengan audit log "cookie.expiry_soon"). Mengembalikan
/// true hanya bila baris benar-benar berubah (belum pernah
/// diperingatkan); false bila sudah pernah (jangan spam audit).
pub async fn mark_expiry_warned(pool: &PgPool, id: Uuid) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "UPDATE upstream_cookies SET expiry_warned_at = now() \
         WHERE id = $1 AND expiry_warned_at IS NULL",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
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

/// Catat SATU chat tamu yang memakai cookie ini (migrasi 0006,
/// mode native saja — mode muse2api tidak memakai cookie apa pun).
/// Upsert anonim: hash device + hitung chat, tanpa isi apa pun.
/// Kegagalan di sini tidak boleh menggagalkan chat (pemanggil
/// mengabaikan error-nya) — jejak ini pelengkap, bukan inti.
pub async fn record_guest_seen(
    pool: &PgPool,
    cookie_id: Uuid,
    guest_device_hash: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO cookie_guest_seen (cookie_id, guest_device_hash, first_seen, last_seen, chat_count) \
         VALUES ($1, $2, now(), now(), 1) \
         ON CONFLICT (cookie_id, guest_device_hash) DO UPDATE \
         SET last_seen = now(), chat_count = cookie_guest_seen.chat_count + 1",
    )
    .bind(cookie_id)
    .bind(guest_device_hash)
    .execute(pool)
    .await?;
    Ok(())
}

/// Jejak anonim tamu yang pernah memakai cookie ini (terbaru dulu).
pub async fn list_cookie_guest_seen(
    pool: &PgPool,
    cookie_id: Uuid,
) -> Result<Vec<GuestSeenRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT guest_device_hash, first_seen, last_seen, chat_count \
         FROM cookie_guest_seen WHERE cookie_id = $1 ORDER BY last_seen DESC",
    )
    .bind(cookie_id)
    .fetch_all(pool)
    .await
}

/// User LOGIN yang percakapannya (masih ada, belum dihapus) pernah pin
/// ke cookie ini — dari `conversations.upstream_cookie_id`, bukan dari
/// assignment. Jadi tampil juga untuk cookie tamu / unassigned yang
/// dipakai tamu sebagai fallback: tamu login? tidak — tamu tidak punya
/// user_id; baris ini HANYA user login.
pub async fn list_cookie_pinned_users(
    pool: &PgPool,
    cookie_id: Uuid,
) -> Result<Vec<PinnedUserRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT conv.user_id, u.email, u.role::text AS role, \
                COUNT(*) AS pinned_conversations, MAX(conv.updated_at) AS last_used \
         FROM conversations conv JOIN users u ON u.id = conv.user_id \
         WHERE conv.upstream_cookie_id = $1 AND conv.user_id IS NOT NULL \
           AND conv.deleted_at IS NULL \
         GROUP BY conv.user_id, u.email, u.role ORDER BY last_used DESC NULLS LAST",
    )
    .bind(cookie_id)
    .fetch_all(pool)
    .await
}

// ============================================================================
// Migrasi 0008 — status token probe + jejak pemakaian per user login.
// ============================================================================

/// Simpan hasil probe token RSC ke kolom `upstream_cookies`
/// (token_percent_used / token_status / token_checked_at = sekarang,
/// token_label = label upstream). `label`: topup_row_label (fallback
/// nama tier) atau None bila probe tidak memberi label — bila None,
/// label lama DIBIARKAN (jangan timpa label bagus dengan kosong).
/// `percent_used`: Some(0..=100) atau None bila probe tidak memberi
/// angka yang bisa dihitung. `status`: 'sufficient' | 'exhausted' |
/// 'unknown' (mapping yang sama dengan `get_cookie_usage`).
/// Hanya tampilan admin — TIDAK mengubah status cookie dan TIDAK
/// dipakai alokasi/fallback.
pub async fn update_cookie_token_status(
    pool: &PgPool,
    id: Uuid,
    percent_used: Option<i32>,
    status: &str,
    label: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE upstream_cookies SET token_percent_used = $2, token_status = $3, \
         token_checked_at = now(), \
         token_label = COALESCE($4, token_label) WHERE id = $1",
    )
    .bind(id)
    .bind(percent_used)
    .bind(status)
    .bind(label)
    .execute(pool)
    .await?;
    Ok(())
}

/// Satu baris `cookie_user_usage` (migrasi 0008): user LOGIN pernah
/// chat lewat cookie ini — berapa chat + terakhir kapan. Sumber kedua
/// `login_users` di guest-users (digabung dengan pinned): tampil juga
/// bila conversation-nya sudah dihapus atau chat lewat /v1 tanpa
/// conversation.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct CookieUserUsageRow {
    pub cookie_id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub role: String,
    pub chat_count: i64,
    pub last_used_at: DateTime<Utc>,
}

/// Catat SATU chat login yang memakai cookie ini (migrasi 0008, mode
/// native saja — mode muse2api tidak memakai cookie apa pun).
/// Upsert: chat_count + 1, last_used_at = sekarang. Kegagalan di sini
/// tidak boleh menggagalkan chat (pemanggil mengabaikan error-nya) —
/// jejak ini pelengkap, bukan inti. Dipanggil di titik yang sama
/// dengan `touch_cookie_usage` (client.rs, sesudah Done).
pub async fn record_cookie_user_usage(
    pool: &PgPool,
    cookie_id: Uuid,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO cookie_user_usage (cookie_id, user_id, last_used_at, chat_count) \
         VALUES ($1, $2, now(), 1) \
         ON CONFLICT (cookie_id, user_id) DO UPDATE \
         SET last_used_at = now(), chat_count = cookie_user_usage.chat_count + 1",
    )
    .bind(cookie_id)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Jejak pemakaian login per cookie ini (terbaru dulu).
pub async fn list_cookie_user_usage(
    pool: &PgPool,
    cookie_id: Uuid,
) -> Result<Vec<CookieUserUsageRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT u.cookie_id, u.user_id, us.email, us.role::text AS role, \
                u.chat_count, u.last_used_at \
         FROM cookie_user_usage u JOIN users us ON us.id = u.user_id \
         WHERE u.cookie_id = $1 ORDER BY u.last_used_at DESC",
    )
    .bind(cookie_id)
    .fetch_all(pool)
    .await
}

/// Satu user LOGIN di seksi "pernah terhubung" — bentuk yang sama
/// dengan `PinnedUserRow` (dipakai langsung sebagai `login_users` di
/// respons guest-users).
#[derive(Debug, Clone, Serialize)]
pub struct LoginUserRow {
    pub user_id: Uuid,
    pub email: String,
    pub role: String,
    pub pinned_conversations: i64,
    pub last_used: Option<DateTime<Utc>>,
}

/// Gabungan dua sumber `login_users` (migrasi 0008):
/// conversation yang pin ke cookie ini (`list_cookie_pinned_users`)
/// + jejak chat (`cookie_user_usage` — tampil juga bila
/// conversation-nya sudah dihapus atau chat lewat /v1 tanpa
/// conversation). Dedupe per user_id; `last_used` = max keduanya;
/// `pinned_conversations` dari query pinned (0 bila hanya dari usage).
/// Urut last_used terbaru dulu (NULL terakhir).
pub async fn list_cookie_login_users(
    pool: &PgPool,
    cookie_id: Uuid,
) -> Result<Vec<LoginUserRow>, sqlx::Error> {
    let pinned = list_cookie_pinned_users(pool, cookie_id).await?;
    let usage = list_cookie_user_usage(pool, cookie_id).await?;
    let mut merged: std::collections::HashMap<Uuid, LoginUserRow> =
        std::collections::HashMap::new();
    for p in pinned {
        merged.insert(
            p.user_id,
            LoginUserRow {
                user_id: p.user_id,
                email: p.email,
                role: p.role,
                pinned_conversations: p.pinned_conversations,
                last_used: p.last_used,
            },
        );
    }
    for u in usage {
        merged
            .entry(u.user_id)
            .and_modify(|e| {
                e.last_used = match (e.last_used, Some(u.last_used_at)) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            })
            .or_insert(LoginUserRow {
                user_id: u.user_id,
                email: u.email,
                role: u.role,
                pinned_conversations: 0,
                last_used: Some(u.last_used_at),
            });
    }
    let mut rows: Vec<LoginUserRow> = merged.into_values().collect();
    rows.sort_by(|a, b| b.last_used.cmp(&a.last_used));
    Ok(rows)
}
