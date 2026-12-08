// Poller pembayaran Tokopay (migrasi 0007, 8 Des 2026).
// MENGGANTIKAN webhook Tokopay (route + handler dihapus): aktivasi VIP
// kini hanya lewat loop ini + tombol "Cek Pembayaran" di client —
// keduanya memakai SATU-SATUNYA jalur aktivasi yang sama,
// routes::payments::recheck_and_activate (billing.rs, transaksi +
// FOR UPDATE, idempotent).
//
// Cara kerja tiap tick (60 detik, tick pertama langsung saat start):
// 1. Bila Tokopay belum dikonfigurasi, log warn SEKALI lalu skip
//    (jangan spam tiap tick).
// 2. Tandai 'expired' semua payment pending yang expires_at-nya sudah
//    lewat (sweep massal — murah, tanpa panggil Tokopay).
// 3. Ambil payment pending yang belum expired, maks 20 per tick,
//    tertua dulu, proses SEKUENSIAL (jangan paralel — hindari
//    membanjiri Tokopay dan antrean kunci yang sama di billing).
// 4. Per payment: check_order(trx_id, reff_id=id tanpa strip).
//    - is_paid (Success/Completed) -> recheck_and_activate.
//    - Failed/Expired/Cancelled -> cerminkan ke payments.status.
//    - Unpaid/lainnya -> biarkan pending, dicek tick berikutnya.
//    - check_order error (jaringan) -> log warn, lanjut ke payment
//      berikutnya. Loop TIDAK PERNAH crash karena satu payment gagal.

use std::sync::Arc;

use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use crate::config::Config;
use crate::routes::payments;
use crate::services::tokopay::{self, TokopayClient};

/// Interval polling (60 detik).
pub const POLL_INTERVAL_SECS: u64 = 60;
/// Payment pending yang diproses per tick (tertua dulu).
const MAX_PER_TICK: i64 = 20;

/// Petakan status gateway Tokopay ke payments.status (tanpa aktivasi).
/// None = belum final, biarkan pending.
pub fn map_gateway_status(status: &str) -> Option<&'static str> {
    match status {
        "Failed" => Some("failed"),
        "Expired" => Some("expired"),
        "Cancelled" => Some("cancelled"),
        _ => None,
    }
}

/// Loop latar: tick pertama langsung, lalu tiap 60 detik.
/// Tidak pernah berhenti sendiri — error per payment hanya di-log.
pub async fn payment_poll_loop(pool: PgPool, config: Arc<Config>) {
    let mut warned_unconfigured = false;
    loop {
        run_poll_once(&pool, &config, &mut warned_unconfigured).await;
        tokio::time::sleep(std::time::Duration::from_secs(POLL_INTERVAL_SECS)).await;
    }
}

/// Satu tick polling. Dipisah dari loop supaya bisa dipanggil manual
/// (mis. dari tes) tanpa menunggu interval.
async fn run_poll_once(pool: &PgPool, config: &Config, warned_unconfigured: &mut bool) {
    let Some(client) = TokopayClient::from_config(&config.tokopay) else {
        if !*warned_unconfigured {
            warn!(
                "payment poller dilewati: Tokopay belum dikonfigurasi \
                 (isi TOKOPAY_MERCHANT_ID dan TOKOPAY_SECRET_KEY di env)"
            );
            *warned_unconfigured = true;
        }
        return;
    };
    *warned_unconfigured = false;

    // 2. Sweep: payment pending yang sudah lewat expires_at -> expired.
    match sqlx::query(
        "UPDATE payments SET status = 'expired', updated_at = now() \
         WHERE status = 'pending' AND expires_at IS NOT NULL AND expires_at <= now()",
    )
    .execute(pool)
    .await
    {
        Ok(r) if r.rows_affected() > 0 => {
            info!(
                "payment poller: {} payment pending kedaluwarsa -> expired",
                r.rows_affected()
            );
        }
        Ok(_) => {}
        Err(e) => {
            warn!("payment poller: gagal sweep expired: {e}");
            return;
        }
    }

    // 3. Ambil pending yang belum expired, tertua dulu.
    // idx_payments_status_created (0001) sudah menutup query ini —
    // tidak perlu index baru.
    let rows: Vec<(Uuid, Option<String>)> = match sqlx::query_as(
        "SELECT id, tokopay_trx_id FROM payments \
         WHERE status = 'pending' AND (expires_at IS NULL OR expires_at > now()) \
         ORDER BY created_at ASC LIMIT $1",
    )
    .bind(MAX_PER_TICK)
    .fetch_all(pool)
    .await
    {
        Ok(r) => r,
        Err(e) => {
            warn!("payment poller: gagal baca payment pending: {e}");
            return;
        }
    };
    if rows.is_empty() {
        return;
    }

    // 4. Sekuensial, satu per satu.
    for (payment_id, trx_id) in rows {
        let trx = trx_id.unwrap_or_default();
        let reff_id = payment_id.simple().to_string();
        let status = match client.check_order(&trx, &reff_id).await {
            Ok(s) => s,
            Err(e) => {
                warn!("payment poller: cek payment {payment_id} gagal: {e}");
                continue;
            }
        };
        if tokopay::is_paid(&status) {
            match payments::recheck_and_activate(pool, &client, payment_id, &trx).await {
                Ok((_gateway_status, activated)) => {
                    if activated {
                        info!("payment poller: payment {payment_id} lunas -> VIP aktif");
                    }
                }
                Err(e) => {
                    warn!("payment poller: aktivasi payment {payment_id} gagal: {e}");
                }
            }
            continue;
        }
        if let Some(new_status) = map_gateway_status(&status) {
            let _ = sqlx::query(
                "UPDATE payments SET status = $2::payment_status, updated_at = now() \
                 WHERE id = $1 AND status = 'pending'",
            )
            .bind(payment_id)
            .bind(new_status)
            .execute(pool)
            .await;
            info!("payment poller: payment {payment_id} gateway={status} -> {new_status}");
        }
        // Unpaid / status lain: biarkan pending, dicek tick berikutnya.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pemetaan_status_gateway() {
        assert_eq!(map_gateway_status("Failed"), Some("failed"));
        assert_eq!(map_gateway_status("Expired"), Some("expired"));
        assert_eq!(map_gateway_status("Cancelled"), Some("cancelled"));
        // Lunas + belum final -> None (lunas ditangani is_paid, bukan di sini).
        assert_eq!(map_gateway_status("Success"), None);
        assert_eq!(map_gateway_status("Completed"), None);
        assert_eq!(map_gateway_status("Unpaid"), None);
        assert_eq!(map_gateway_status("Pending"), None);
        assert_eq!(map_gateway_status(""), None);
    }
}
