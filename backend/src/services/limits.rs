// Limit token mingguan + batas panjang chat (Modul 3).
// Semua angka dibaca dari tabel `plans` (data, bukan hardcode).
// Role efektif dihitung dari DB setiap chat — bukan dari klaim JWT,
// supaya perubahan role / habisnya VIP langsung berlaku.

use chrono::Utc;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;

/// Batas yang berlaku untuk satu user saat ini.
#[derive(Debug, Clone)]
pub struct EffectiveLimits {
    /// "admin" | "vip" | "free".
    pub role: String,
    /// NULL = tanpa limit (admin).
    pub weekly_token_limit: Option<i64>,
    /// NULL = tanpa batas (vip/admin).
    pub max_message_chars: Option<i32>,
    /// NULL = tanpa batas (vip/admin).
    pub max_messages_per_conversation: Option<i32>,
}

/// Hitung role efektif + batasnya.
/// - users.role = 'admin' -> tanpa limit.
/// - Ada subscription VIP aktif (ends_at > now) -> vip.
/// - Selain itu -> role dari users.role ('vip' bila sudah dibayar,
///   'free' bila belum). VIP yang sudah dibayar tapi subscription-nya
///   habis kembali jadi free di sini (dan job terjadwal menurunkan
///   users.role — TODO modul admin).
pub async fn effective_limits(pool: &PgPool, user_id: Uuid) -> Result<EffectiveLimits, AppError> {
    let (role,): (String,) = sqlx::query_as("SELECT role::text FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    if role == "admin" {
        return Ok(EffectiveLimits {
            role,
            weekly_token_limit: None,
            max_message_chars: None,
            max_messages_per_conversation: None,
        });
    }
    let (has_vip,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM subscriptions \
         WHERE user_id = $1 AND status = 'active' AND ends_at > now())",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let effective = if has_vip { "vip".to_string() } else { role };
    let limits = sqlx::query_as::<_, (Option<i64>, Option<i32>, Option<i32>)>(
        "SELECT weekly_token_limit, max_message_chars, max_messages_per_conversation \
         FROM plans WHERE slug = $1",
    )
    .bind(&effective)
    .fetch_one(pool)
    .await?;
    Ok(EffectiveLimits {
        role: effective,
        weekly_token_limit: limits.0,
        max_message_chars: limits.1,
        max_messages_per_conversation: limits.2,
    })
}

/// Awal minggu ini (Senin 00:00 UTC) — sama dengan week_monday() di SQL.
pub fn current_week_start() -> chrono::NaiveDate {
    let now = Utc::now();
    let days_since_monday = now.weekday().num_days_from_monday() as i64;
    now.date_naive() - chrono::Days::new(days_since_monday as u64)
}

/// Awal minggu BERIKUTNYA (Senin 00:00 UTC) — tanggal reset kuota mingguan.
pub fn next_week_start() -> chrono::NaiveDate {
    current_week_start() + chrono::Days::new(7)
}

use chrono::Datelike;

/// Total token (estimasi) yang sudah dipakai user minggu ini.
pub async fn weekly_total(pool: &PgPool, user_id: Uuid) -> Result<i64, AppError> {
    let week = current_week_start();
    let row: Option<(Option<i64>,)> = sqlx::query_as(
        "SELECT total_tokens FROM user_token_usage_weekly \
         WHERE user_id = $1 AND week_start = $2",
    )
    .bind(user_id)
    .bind(week)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|r| r.0).unwrap_or(0))
}

/// Cek kuota SEBELUM upstream dipanggil: tolak 429 bila
/// total minggu ini + estimasi prompt sudah melewati limit.
/// Baris mingguan dikunci (FOR UPDATE) supaya dua chat bersamaan
/// tidak sama-sama lolos dari kuota yang sama.
pub async fn check_quota(
    pool: &PgPool,
    user_id: Uuid,
    estimated_prompt: i64,
) -> Result<(), AppError> {
    let limits = effective_limits(pool, user_id).await?;
    let Some(limit) = limits.weekly_token_limit else {
        return Ok(()); // admin: tanpa limit
    };
    let week = current_week_start();
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO user_token_usage_weekly (user_id, week_start, total_tokens) \
         VALUES ($1, $2, 0) ON CONFLICT (user_id, week_start) DO NOTHING",
    )
    .bind(user_id)
    .bind(week)
    .execute(&mut *tx)
    .await?;
    let (total,): (i64,) = sqlx::query_as(
        "SELECT total_tokens FROM user_token_usage_weekly \
         WHERE user_id = $1 AND week_start = $2 FOR UPDATE",
    )
    .bind(user_id)
    .bind(week)
    .fetch_one(&mut *tx)
    .await?;
    if total + estimated_prompt > limit {
        return Err(AppError::QuotaExceeded);
    }
    tx.commit().await?;
    Ok(())
}

/// Tambah pemakaian token minggu ini (dipanggil sesudah jawaban
/// lengkap diterima). Dijalankan dalam transaksi yang sama dengan
/// penyimpanan pesan assistant — lihat routes/chat.rs.
pub async fn add_usage(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: Uuid,
    tokens: i64,
) -> Result<(), AppError> {
    let week = current_week_start();
    sqlx::query(
        "INSERT INTO user_token_usage_weekly (user_id, week_start, total_tokens) \
         VALUES ($1, $2, $3) \
         ON CONFLICT (user_id, week_start) \
         DO UPDATE SET total_tokens = user_token_usage_weekly.total_tokens + EXCLUDED.total_tokens, \
         updated_at = now()",
    )
    .bind(user_id)
    .bind(week)
    .bind(tokens)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
