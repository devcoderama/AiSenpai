// Jatah tamu (Modul 3): max 5 chat per 30 menit per (ip_hash, device_id).
// Jendela 30 menit dihitung dari epoch UTC (mis. 00:00–00:30, 00:30–01:00).
// IP mentah tidak pernah disimpan — hanya SHA-256 hash-nya.

use crate::auth;
use crate::error::AppError;
use chrono::{DateTime, Utc};

pub const MAX_GUEST_CHATS_PER_WINDOW: i64 = 5;
const WINDOW_SECONDS: i64 = 30 * 60;

/// Awal jendela 30 menit untuk waktu ini.
pub fn window_start(now: DateTime<Utc>) -> DateTime<Utc> {
    let secs = now.timestamp() / WINDOW_SECONDS * WINDOW_SECONDS;
    DateTime::from_timestamp(secs, 0).unwrap_or(now)
}

/// Cek + tambah jatah tamu dalam satu transaksi: bila chat_count sudah 5,
/// tolak 429. Baris dikunci (FOR UPDATE) supaya dua request bersamaan
/// tidak sama-sama lolos. Dipanggil BERSAMAAN dengan pembuatan conversation
/// tamu — bila upstream gagal sesudahnya, 1 jatah tetap terpakai.
pub async fn consume_guest_chat(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ip_hash: &str,
    device_id: &str,
) -> Result<(), AppError> {
    let window = window_start(Utc::now());
    sqlx::query(
        "INSERT INTO guest_limits (ip_hash, device_id, window_start, chat_count) \
         VALUES ($1, $2, $3, 0) ON CONFLICT (ip_hash, device_id, window_start) DO NOTHING",
    )
    .bind(ip_hash)
    .bind(device_id)
    .bind(window)
    .execute(&mut **tx)
    .await?;
    let (count,): (i32,) = sqlx::query_as(
        "SELECT chat_count FROM guest_limits \
         WHERE ip_hash = $1 AND device_id = $2 AND window_start = $3 FOR UPDATE",
    )
    .bind(ip_hash)
    .bind(device_id)
    .bind(window)
    .fetch_one(&mut **tx)
    .await?;
    if i64::from(count) >= MAX_GUEST_CHATS_PER_WINDOW {
        return Err(AppError::QuotaExceeded);
    }
    sqlx::query(
        "UPDATE guest_limits SET chat_count = chat_count + 1, updated_at = now() \
         WHERE ip_hash = $1 AND device_id = $2 AND window_start = $3",
    )
    .bind(ip_hash)
    .bind(device_id)
    .bind(window)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// SHA-256 hex dari IP client. Satu-satunya bentuk IP yang disimpan.
pub fn hash_ip(ip: &str) -> String {
    auth::sha256_hex(ip)
}
