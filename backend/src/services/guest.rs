// Jatah tamu (Modul 3): max 5 chat per 30 menit per (ip_hash, device_id).
// Jendela 30 menit dihitung dari epoch UTC (mis. 00:00–00:30, 00:30–01:00).
// IP mentah tidak pernah disimpan — hanya SHA-256 hash-nya.

use crate::error::AppError;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

pub const MAX_GUEST_CHATS_PER_WINDOW: i64 = 5;
const WINDOW_SECONDS: i64 = 30 * 60;

/// Hash SHA-256 hex dari device id tamu. Satu-satunya bentuk device id
/// yang boleh disimpan (tabel `cookie_guest_seen`) — device mentah
/// tidak pernah masuk DB, sama seperti IP (hanya `hash_ip`-nya).
pub fn hash_device(device_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(device_id.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Id sesi ephemeral dari frontend: 1..=64 karakter `[A-Za-z0-9-_]`
/// (UUID frontend lolos). Di luar itu dianggap tidak ada — tiap request
/// lalu diperlakukan sebagai chat baru (jatah dimakan tiap turn).
pub fn valid_session_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Jatah tamu EPHEMERAL (migrasi 0006): satu sesi ephemeral (= satu
/// chat tamu) hanya memakan 1 jatah per jendela 30 menit, walau chat
/// itu berlanjut puluhan turn. Mengembalikan `true` bila sesi ini BARU
/// di jendela ini (jatah dimakan), `false` bila sesi sudah dikenal
/// (turn lanjutan — jatah tidak dimakan lagi).
/// Dipanggil dalam transaksi yang sama dengan pemakaian jatah, supaya
/// dua request bersamaan dengan sesi baru yang sama tidak sama-sama
/// lolos (baris sesi dikunci via INSERT ... ON CONFLICT DO NOTHING +
/// cek rows_affected di dalam transaksi pemanggil).
pub async fn consume_guest_ephemeral_chat(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ip_hash: &str,
    device_id: &str,
    session_id: &str,
) -> Result<bool, AppError> {
    let window = window_start(Utc::now());
    let inserted = sqlx::query(
        "INSERT INTO guest_ephemeral_sessions (session_id, ip_hash, device_id, window_start) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (session_id, window_start) DO NOTHING",
    )
    .bind(session_id)
    .bind(ip_hash)
    .bind(device_id)
    .bind(window)
    .execute(&mut **tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(false); // sesi sudah dikenal di jendela ini
    }
    consume_guest_chat(tx, ip_hash, device_id).await?;
    Ok(true)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_device_deterministis_dan_bukan_device_mentah() {
        let h1 = hash_device("device-abc-123");
        let h2 = hash_device("device-abc-123");
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
        assert_ne!(h1, "device-abc-123");
        assert_ne!(hash_device("device-abc-124"), h1);
    }

    #[test]
    fn valid_session_id_menerima_uuid_dan_menolak_aneh() {
        assert!(valid_session_id("550e8400-e29b-41d4-a716-446655440000"));
        assert!(valid_session_id("sesi_1-abc"));
        assert!(!valid_session_id(""));
        assert!(!valid_session_id("ada spasi"));
        assert!(!valid_session_id("ada/slash"));
        assert!(!valid_session_id(&"x".repeat(65)));
    }

    #[test]
    fn window_start_dibulatkan_ke_30_menit() {
        let t = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        let w = window_start(t);
        assert_eq!(w.timestamp() % WINDOW_SECONDS, 0);
    }
}
