// Struct yang dipetakan ke tabel database (serde <-> SQLx).
// Modul 1 baru butuh Model; struct lain (User, Conversation, ...) menyusul
// di modul berikutnya — satu struct per tabel, namanya sama dengan tabel.

use sqlx::PgPool;

/// Satu baris dari tabel `models`.
/// Field `status`: "available" | "coming_soon" | "disabled".
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Model {
    pub slug: String,
    pub display_name: String,
    pub provider: String,
    pub status: String,
    pub sort_order: i32,
}

/// Ambil semua model, urutkan seperti di seed (muse-spark dulu).
/// Termasuk yang `coming_soon` — client BOLEH melihatnya, tapi TIDAK
/// BOLEH memilihnya (validasi itu ada di route chat, modul berikutnya).
pub async fn list_models(pool: &PgPool) -> Result<Vec<Model>, sqlx::Error> {
    sqlx::query_as::<_, Model>(
        // `status::text` wajib — kolomnya enum Postgres (`model_status`),
        // dan sqlx tidak bisa decode enum langsung ke String Rust.
        "SELECT slug, display_name, provider, status::text AS status, sort_order \
         FROM models ORDER BY sort_order ASC, slug ASC",
    )
    .fetch_all(pool)
    .await
}

// ---------------------------------------------------------------------------
// Modul 2: User, Identity, OTP, Session.
// `role::text` di SELECT — alasannya sama seperti `status::text` di atas:
// enum Postgres tidak bisa di-decode sqlx langsung ke String Rust.
// ---------------------------------------------------------------------------

/// Satu baris dari tabel `users`.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub role: String,
    pub is_banned: bool,
}

use uuid::Uuid;

/// Cari user berdasarkan email (tanpa peduli huruf besar/kecil).
pub async fn find_user_by_email(pool: &PgPool, email: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "SELECT id, email, name, role::text AS role, is_banned \
         FROM users WHERE lower(email) = lower($1)",
    )
    .bind(email)
    .fetch_optional(pool)
    .await
}

/// Cari user berdasarkan id.
pub async fn find_user_by_id(pool: &PgPool, id: Uuid) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "SELECT id, email, name, role::text AS role, is_banned FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Cari user berdasarkan email; bila belum ada, buat baru (role free).
/// INSERT memakai ON CONFLICT DO NOTHING pada index lower(email) supaya
/// dua request bersamaan tidak membuat user ganda.
pub async fn find_or_create_user_by_email(pool: &PgPool, email: &str) -> Result<User, sqlx::Error> {
    if let Some(user) = find_user_by_email(pool, email).await? {
        return Ok(user);
    }
    sqlx::query(
        "INSERT INTO users (email, role) VALUES (lower($1), 'free') \
         ON CONFLICT (lower(email)) DO NOTHING",
    )
    .bind(email)
    .execute(pool)
    .await?;
    find_user_by_email(pool, email)
        .await?
        .ok_or(sqlx::Error::RowNotFound)
}

/// Pastikan ada baris identities (provider='email', provider_sub=email).
/// Idempotent — dipanggil setiap login sukses.
pub async fn ensure_email_identity(
    pool: &PgPool,
    user_id: Uuid,
    email: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO identities (user_id, provider, provider_sub, email) \
         VALUES ($1, 'email', lower($2), lower($2)) \
         ON CONFLICT (provider, provider_sub) DO NOTHING",
    )
    .bind(user_id)
    .bind(email)
    .execute(pool)
    .await?;
    Ok(())
}

/// Satu baris OTP yang masih bisa dipakai (belum dipakai, belum
/// kedaluwarsa, percobaan < 5). Ambil yang terbaru.
#[derive(Debug, sqlx::FromRow)]
pub struct EmailOtp {
    pub id: Uuid,
    pub code_hash: String,
    pub attempts: i32,
}

pub async fn find_usable_otp(pool: &PgPool, email: &str) -> Result<Option<EmailOtp>, sqlx::Error> {
    sqlx::query_as::<_, EmailOtp>(
        "SELECT id, code_hash, attempts FROM email_otps \
         WHERE lower(email) = lower($1) AND used_at IS NULL \
         AND expires_at > now() AND attempts < 5 \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(email)
    .fetch_optional(pool)
    .await
}

/// Simpan OTP baru (hanya hash-nya). Berlaku 10 menit.
pub async fn create_otp(pool: &PgPool, email: &str, code_hash: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO email_otps (email, code_hash, expires_at) \
         VALUES (lower($1), $2, now() + interval '10 minutes')",
    )
    .bind(email)
    .bind(code_hash)
    .execute(pool)
    .await?;
    Ok(())
}

/// Hitung OTP yang dibuat untuk email ini dalam 1 jam terakhir.
/// Dipakai untuk rate-limit: max 5 OTP/jam per email.
pub async fn count_recent_otps(pool: &PgPool, email: &str) -> Result<i64, sqlx::Error> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM email_otps \
         WHERE lower(email) = lower($1) AND created_at > now() - interval '1 hour'",
    )
    .bind(email)
    .fetch_one(pool)
    .await?;
    Ok(n)
}

pub async fn increment_otp_attempts(pool: &PgPool, otp_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE email_otps SET attempts = attempts + 1 WHERE id = $1")
        .bind(otp_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn mark_otp_used(pool: &PgPool, otp_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE email_otps SET used_at = now() WHERE id = $1")
        .bind(otp_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Simpan session refresh token (hanya hash-nya). Berlaku 30 hari.
pub async fn create_session(
    pool: &PgPool,
    user_id: Uuid,
    refresh_hash: &str,
    device_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO sessions (user_id, refresh_token_hash, device_id, expires_at) \
         VALUES ($1, $2, $3, now() + interval '30 days')",
    )
    .bind(user_id)
    .bind(refresh_hash)
    .bind(device_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Cari session aktif berdasarkan hash refresh token.
#[derive(Debug, sqlx::FromRow)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
}

pub async fn find_active_session(
    pool: &PgPool,
    refresh_hash: &str,
) -> Result<Option<Session>, sqlx::Error> {
    sqlx::query_as::<_, Session>(
        "SELECT id, user_id FROM sessions \
         WHERE refresh_token_hash = $1 AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(refresh_hash)
    .fetch_optional(pool)
    .await
}

pub async fn revoke_session(pool: &PgPool, session_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1")
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Pindahkan conversation tamu ke user yang login.
/// Mengembalikan jumlah conversation yang dipindahkan.
pub async fn migrate_guest_conversations(
    pool: &PgPool,
    user_id: Uuid,
    device_id: &str,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE conversations \
         SET user_id = $1, guest_device_id = NULL, guest_ip_hash = NULL \
         WHERE guest_device_id = $2 AND user_id IS NULL",
    )
    .bind(user_id)
    .bind(device_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}
