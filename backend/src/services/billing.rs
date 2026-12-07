// Aktivasi VIP sesudah pembayaran lunas (Modul 7).
// ANTI-DOBEL (pola SubSenpai, permintaan Rams 2026-11-26): seluruh
// aktivasi berjalan dalam SATU transaksi dengan baris payment dikunci
// (SELECT ... FOR UPDATE). Webhook callback dan "Cek Pembayaran" yang
// tiba bersamaan saling antre pada kunci itu; yang kedua melihat
// status sudah 'paid' dan berhenti — VIP tidak pernah diperpanjang
// dua kali untuk satu pembayaran. Bila perpanjangan gagal, transaksi
// dibatalkan sehingga payment tetap 'pending' dan percobaan berikutnya
// (webhook ulang / cek manual) masih bisa mengaktifkannya.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;

/// Aktifkan payment yang sudah lunas: tandai paid + perpanjang/buat
/// subscription VIP + ubah users.role jadi 'vip'.
/// Mengembalikan true bila BARU diaktifkan, false bila sudah paid
/// sebelumnya (webhook duplikat / cek berulang — aman dipanggil lagi).
/// `matched_trx_id`: trx_id Tokopay dari webhook / cek status.
pub async fn activate_payment(
    pool: &PgPool,
    payment_id: Uuid,
    matched_trx_id: &str,
) -> Result<bool, AppError> {
    let mut tx = pool.begin().await?;
    let row: Option<(Uuid, String, i32, String)> = sqlx::query_as(
        "SELECT user_id, status::text, duration_days, plan_slug \
         FROM payments WHERE id = $1 FOR UPDATE",
    )
    .bind(payment_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((user_id, status, duration_days, plan_slug)) = row else {
        return Err(AppError::NotFound("payment tidak ditemukan".to_string()));
    };
    if status == "paid" {
        tx.commit().await?;
        return Ok(false);
    }
    sqlx::query(
        "UPDATE payments \
         SET status = 'paid', tokopay_trx_id = COALESCE(tokopay_trx_id, $2), \
             paid_at = now(), updated_at = now() \
         WHERE id = $1",
    )
    .bind(payment_id)
    .bind(matched_trx_id)
    .execute(&mut *tx)
    .await?;

    // Subscription VIP: bila masih ada yang aktif, PERPANJANG dari
    // ends_at-nya; bila tidak ada, buat baru dari sekarang.
    let active: Option<(Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, ends_at FROM subscriptions \
         WHERE user_id = $1 AND plan_slug = $2 AND status = 'active' AND ends_at > now() \
         ORDER BY ends_at DESC LIMIT 1 FOR UPDATE",
    )
    .bind(user_id)
    .bind(&plan_slug)
    .fetch_optional(&mut *tx)
    .await?;
    match active {
        Some((sub_id, _ends)) => {
            sqlx::query(
                "UPDATE subscriptions \
                 SET ends_at = ends_at + ($2 || ' days')::interval, \
                     payment_id = $3, updated_at = now() \
                 WHERE id = $1",
            )
            .bind(sub_id)
            .bind(duration_days.to_string())
            .bind(payment_id)
            .execute(&mut *tx)
            .await?;
        }
        None => {
            sqlx::query(
                "INSERT INTO subscriptions (user_id, plan_slug, payment_id, status, starts_at, ends_at) \
                 VALUES ($1, $2, $3, 'active', now(), now() + ($4 || ' days')::interval)",
            )
            .bind(user_id)
            .bind(&plan_slug)
            .bind(payment_id)
            .bind(duration_days.to_string())
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("UPDATE users SET role = 'vip' WHERE id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}
