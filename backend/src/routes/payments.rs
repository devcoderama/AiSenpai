// Pembayaran VIP via Tokopay (Modul 7).
//   POST /api/payments/create          -> buat order (JWT, harga dari tabel plans)
//   GET  /api/payments                -> daftar payment milik user (JWT)
//   GET  /api/payments/{id}           -> status satu payment milik user (JWT)
//   POST /api/payments/{id}/check     -> "Cek Pembayaran": cek-ulang ke Tokopay (JWT)
//
// Webhook Tokopay DIHAPUS 8 Des 2026 (migrasi 0007) — diganti poller
// 1 menit (services/payment_poller.rs). URL callback di merchant
// Tokopay boleh dikosongkan.
//
// Kontrak Tokopay DIVERIFIKASI dari implementasi SubSenpai yang sudah
// jalan live (backend/internal/payments/tokopay.go + httpapi/gateways.go):
// - Buat order: GET {base}/v1/order?merchant&secret&ref_id&nominal&metode
//   (BUKAN POST JSON — POST selalu dibalas {"error_msg":"JSON not valid"}).
// - Cek status: GET {base}/v1/check-order?merchant_id&secret&trx_id|ref_id,
//   balasan {"status":1,"data":{"status":"Success"|...}}.
// - reff_id = id payment (UUID) TANPA tanda hubung (32 hex). Kolom
//   payments.reference ("AIS-<yyyymmdd>-<acak>") hanya untuk tampil di
//   client / audit — BUKAN yang dikirim ke Tokopay.
// - Respons create-order Tokopay TIDAK membawa masa berlaku, jadi
//   expires_at diisi lokal: dibuat + 24 jam.
// Harga TIDAK PERNAH dari client — selalu dari tabel `plans`.
// Channel HARUS ada di tabel `payment_methods` dan is_active.
// VIP TIDAK PERNAH diaktifkan dari redirect browser — hanya poller
// 1 menit + tombol "Cek Pembayaran".

use axum::extract::{Path, State};
use axum::Json;
use chrono::{DateTime, Utc};
use rand::distributions::{Alphanumeric, DistString};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;
use uuid::Uuid;

use super::AppState;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::AuthUser;
use crate::services::billing;
use crate::services::tokopay::{self, TokopayClient};

/// Baris `payments` untuk response JSON.
#[derive(Debug, FromRow, Serialize)]
pub struct PaymentRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub reference: String,
    pub tokopay_trx_id: Option<String>,
    pub channel: String,
    pub amount_idr: i64,
    pub plan_slug: String,
    pub duration_days: i32,
    pub status: String,
    pub checkout_url: Option<String>,
    pub qr_url: Option<String>,
    pub va_number: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub paid_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

const PAYMENT_COLS: &str = "id, user_id, reference, tokopay_trx_id, channel, amount_idr, \
    plan_slug, duration_days, status::text AS status, checkout_url, qr_url, va_number, \
    expires_at, paid_at, created_at";

#[derive(Deserialize)]
pub struct CreatePaymentRequest {
    pub plan: String,
    pub channel: String,
}

/// Ambil client Tokopay dari config, atau 500 "belum dikonfigurasi"
/// (pola yang sama dengan OAuth di routes/oauth.rs).
fn require_tokopay(state: &AppState) -> AppResult<TokopayClient> {
    TokopayClient::from_config(&state.config.tokopay).ok_or_else(|| {
        AppError::Internal(
            "Tokopay belum dikonfigurasi di server \
             (isi TOKOPAY_MERCHANT_ID dan TOKOPAY_SECRET_KEY di env)"
                .to_string(),
        )
    })
}

/// Reference untuk client: "AIS-<yyyymmdd>-<8 huruf/angka acak>".
fn new_reference() -> String {
    let date = Utc::now().format("%Y%m%d");
    let random = Alphanumeric
        .sample_string(&mut rand::thread_rng(), 8)
        .to_uppercase();
    format!("AIS-{date}-{random}")
}

/// POST /api/payments/create — buat order berbayar.
/// 1. Validasi plan (slug apa pun yang is_active + price_idr > 0 —
///    BUKAN lagi hardcode 'vip') + channel (harus ada di tabel
///    `payment_methods` dan is_active). Plan 'free' / harga 0 -> 400.
/// 2. Harga + durasi dari tabel `plans` (bukan dari client).
/// 3. Simpan payment `pending`, panggil Tokopay, simpan hasil
///    (trx_id, checkout_url/qr_url/va_number) ke baris yang sama.
/// Bila Tokopay menolak, baris pending dihapus lagi supaya client
/// tidak melihat order setengah jadi — client boleh coba lagi.
pub async fn create_payment(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<CreatePaymentRequest>,
) -> AppResult<Json<Value>> {
    let plan = req.plan.trim().to_lowercase();
    let channel = req.channel.trim().to_uppercase();
    // Plan: harus ada, aktif, dan berbayar. 'free' (harga 0) dan plan
    // yang tidak dikenal sama-sama ditolak 400.
    let plan_row: Option<(i64, i32)> = sqlx::query_as(
        "SELECT price_idr, duration_days FROM plans WHERE slug = $1 AND is_active",
    )
    .bind(&plan)
    .fetch_optional(&state.pool)
    .await?;
    let Some((amount_idr, duration_days)) = plan_row else {
        return Err(AppError::BadRequest(format!(
            "plan '{plan}' tidak tersedia (tidak ditemukan / tidak aktif)"
        )));
    };
    if amount_idr <= 0 {
        return Err(AppError::BadRequest(format!(
            "plan '{plan}' gratis (harga 0) — tidak bisa dibayar"
        )));
    }
    // Channel: harus ada di payment_methods dan aktif (data, bukan
    // konstanta — admin yang mengelolanya, lihat routes/admin_plans.rs).
    let channel_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM payment_methods WHERE code = $1")
            .bind(&channel)
            .fetch_optional(&state.pool)
            .await?;
    match channel_active {
        Some(true) => {}
        Some(false) => {
            return Err(AppError::BadRequest(format!(
                "channel {channel} sedang nonaktif"
            )))
        }
        None => {
            return Err(AppError::BadRequest(format!(
                "channel tidak dikenal: {channel}"
            )))
        }
    }
    let client = require_tokopay(&state)?;

    let reference = new_reference();
    let payment_id: Uuid = sqlx::query_scalar(
        "INSERT INTO payments (user_id, reference, channel, amount_idr, plan_slug, duration_days) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(user.id)
    .bind(&reference)
    .bind(&channel)
    .bind(amount_idr)
    .bind(&plan)
    .bind(duration_days)
    .fetch_one(&state.pool)
    .await?;
    // reff_id Tokopay = id payment tanpa tanda hubung (32 hex).
    let reff_id = payment_id.simple().to_string();
    let order = match client.create_order(&channel, &reff_id, amount_idr).await {
        Ok(order) => order,
        Err(e) => {
            // Order gagal dibuat di Tokopay — hapus baris pendingnya.
            let _ = sqlx::query("DELETE FROM payments WHERE id = $1")
                .bind(payment_id)
                .execute(&state.pool)
                .await;
            return Err(AppError::Internal(e));
        }
    };
    let expires_at = Utc::now() + chrono::Duration::hours(24);
    let checkout_url = if order.checkout_url.is_empty() {
        None
    } else {
        Some(order.checkout_url.clone())
    };
    let qr_url = if order.qr_link.is_empty() {
        None
    } else {
        Some(order.qr_link.clone())
    };
    let va_number = if order.nomor_va.is_empty() {
        None
    } else {
        Some(order.nomor_va.clone())
    };
    sqlx::query(
        "UPDATE payments SET tokopay_trx_id = $2, checkout_url = $3, qr_url = $4, \
         va_number = $5, expires_at = $6 WHERE id = $1",
    )
    .bind(payment_id)
    .bind(&order.trx_id)
    .bind(&checkout_url)
    .bind(&qr_url)
    .bind(&va_number)
    .bind(expires_at)
    .execute(&state.pool)
    .await?;

    Ok(Json(json!({
        "payment_id": payment_id,
        "reference": reference,
        "plan_slug": plan,
        "amount_idr": amount_idr,
        "channel": channel,
        "status": "pending",
        "checkout_url": checkout_url,
        "qr_url": qr_url,
        "va_number": va_number,
        "expires_at": expires_at.to_rfc3339(),
    })))
}

/// GET /api/payments — daftar payment milik user, terbaru dulu.
pub async fn list_payments(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Value>> {
    let rows: Vec<PaymentRow> = sqlx::query_as(&format!(
        "SELECT {PAYMENT_COLS} FROM payments WHERE user_id = $1 ORDER BY created_at DESC LIMIT 50"
    ))
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(json!({ "data": rows })))
}

/// GET /api/payments/{id} — status satu payment milik user.
/// Payment orang lain dibalas 404 (jangan bocorkan keberadaannya).
pub async fn get_payment(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let row: Option<PaymentRow> = sqlx::query_as(&format!(
        "SELECT {PAYMENT_COLS} FROM payments WHERE id = $1 AND user_id = $2"
    ))
    .bind(id)
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?;
    match row {
        Some(p) => Ok(Json(json!(p))),
        None => Err(AppError::NotFound("payment tidak ditemukan".to_string())),
    }
}

/// Cek-ulang status ke Tokopay dari server, lalu aktifkan VIP bila
/// sudah lunas. Dipakai bersama oleh poller 1 menit dan tombol "Cek
/// Pembayaran" — SATU-SATUNYA jalur yang boleh mengaktifkan VIP.
/// Mengembalikan (gateway_status, sudah_baru_diaktifkan).
pub(crate) async fn recheck_and_activate(
    pool: &sqlx::PgPool,
    client: &TokopayClient,
    payment_id: Uuid,
    trx_id: &str,
) -> Result<(String, bool), String> {
    let reff_id = payment_id.simple().to_string();
    let status = client.check_order(trx_id, &reff_id).await?;
    if !tokopay::is_paid(&status) {
        return Ok((status, false));
    }
    let activated = billing::activate_payment(pool, payment_id, trx_id)
        .await
        .map_err(|e| format!("gagal aktivasi: {e:?}"))?;
    Ok((status, activated))
}

/// POST /api/payments/{id}/check — tombol "Cek Pembayaran" di client.
/// Hanya pemilik payment. Bila Tokopay masih "Unpaid", balas status
/// apa adanya tanpa mengubah apa pun.
pub async fn check_payment(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let client = require_tokopay(&state)?;
    let row: Option<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT status::text, tokopay_trx_id, reference FROM payments \
         WHERE id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((status, trx_id, reference)) = row else {
        return Err(AppError::NotFound("payment tidak ditemukan".to_string()));
    };
    if status == "paid" {
        return Ok(Json(json!({
            "payment_id": id,
            "reference": reference,
            "status": "paid",
            "gateway_status": "Success",
            "activated": false,
            "note": "sudah lunas sebelumnya",
        })));
    }
    let trx = trx_id.unwrap_or_default();
    let (gateway_status, activated) = recheck_and_activate(&state.pool, &client, id, &trx)
        .await
        .map_err(AppError::Internal)?;
    let new_status = if activated || gateway_status == "Success" || gateway_status == "Completed" {
        "paid"
    } else {
        status.as_str()
    };
    Ok(Json(json!({
        "payment_id": id,
        "reference": reference,
        "status": new_status,
        "gateway_status": gateway_status,
        "activated": activated,
    })))
}

// Webhook Tokopay DIHAPUS 8 Des 2026 (migrasi 0007) — diganti poller
// 1 menit (services/payment_poller.rs). Tabel `webhook_events`
// dibiarkan di DB sebagai jejak audit lama, tidak dipakai lagi.
