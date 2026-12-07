// Pembayaran VIP via Tokopay (Modul 7).
//   POST /api/payments/create          (login)  -> buat order Tokopay
//   GET  /api/payments/:id             (login)  -> status payment milik user
//   POST /api/payments/:id/check       (login)  -> "Cek Pembayaran"
//   POST /api/payments/webhook/tokopay (publik) -> callback Tokopay
// Aturan yang TIDAK BOLEH dilanggar:
// - Harga dari tabel plans, bukan dari client.
// - VIP aktif HANYA sesudah webhook terverifikasi ATAU cek status
//   server-side. Jangan pernah aktifkan dari redirect browser /
//   parameter URL.
// - Webhook: signature md5 diverifikasi waktu-konstan; balasan wajib
//   {"status":true} supaya Tokopay berhenti mengirim ulang.

use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::AppState;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::AuthUser;
use crate::models;
use crate::services::{billing, tokopay};

#[derive(Deserialize)]
pub struct CreatePaymentRequest {
    pub plan_slug: String,
    pub channel: String,
}

#[derive(Deserialize)]
pub struct TokopayWebhook {
    pub reff_id: Option<String>,
    pub status: Option<String>,
    pub signature: Option<String>,
    pub trx_id: Option<String>,
}

fn tokopay_client(state: &AppState) -> AppResult<tokopay::TokopayClient> {
    tokopay::TokopayClient::from_config(&state.config.tokopay).ok_or_else(|| {
        AppError::Internal(
            "Tokopay belum dikonfigurasi di server \
             (isi TOKOPAY_MERCHANT_ID dan TOKOPAY_SECRET_KEY di env)"
                .to_string(),
        )
    })
}

/// POST /api/payments/create — buat order VIP.
/// Body: {"plan_slug": "vip", "channel": "QRIS"}.
/// Harga + durasi diambil dari tabel plans (VIP: Rp25.000 / 30 hari).
pub async fn create_payment(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<CreatePaymentRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let client = tokopay_client(&state)?;
    let plan_slug = req.plan_slug.trim().to_lowercase();
    let channel = req.channel.trim().to_uppercase();
    let plan = models::get_plan_price(&state.pool, &plan_slug)
        .await?
        .ok_or_else(|| AppError::BadRequest(format!("paket {plan_slug} tidak ditemukan")))?;
    if !plan.is_active || plan.price_idr <= 0 {
        return Err(AppError::BadRequest(format!(
            "paket {plan_slug} tidak bisa dibeli"
        )));
    }
    if !tokopay::valid_channel(&channel) {
        return Err(AppError::BadRequest(format!(
            "channel {channel} tidak didukung"
        )));
    }
    // id dibuat di sini supaya reference (= reff_id Tokopay) diketahui
    // sebelum order dikirim.
    let payment_id = Uuid::new_v4();
    let reference = payment_id.to_string().replace('-', "");
    let payment = models::create_payment(
        &state.pool,
        payment_id,
        user.id,
        &reference,
        &channel,
        plan.price_idr,
        &plan_slug,
        plan.duration_days,
    )
    .await?;
    match client
        .create_order(&channel, &reference, plan.price_idr)
        .await
    {
        Ok(order) => {
            let qr_url = if !order.qr_link.is_empty() {
                order.qr_link.clone()
            } else {
                order.qr_string.clone()
            };
            models::update_payment_order(
                &state.pool,
                payment.id,
                &order.trx_id,
                &order.pay_url,
                &qr_url,
                &order.nomor_va,
            )
            .await?;
            let payment = models::find_payment_for_user(&state.pool, payment.id, user.id)
                .await?
                .ok_or_else(|| AppError::NotFound("payment tidak ditemukan".to_string()))?;
            Ok(Json(json!({
                "payment": payment,
                "checkout": {
                    "pay_url": order.pay_url,
                    "checkout_url": order.checkout_url,
                    "qr_url": qr_url,
                    "va_number": order.nomor_va,
                    "panduan": order.panduan,
                    "total_bayar": order.total_bayar,
                    "total_diterima": order.total_diterima,
                    "trx_id": order.trx_id,
                },
            })))
        }
        Err(msg) => {
            // Order ditolak Tokopay: tandai failed supaya tidak menggantung
            // sebagai pending selamanya.
            let _ = models::mark_payment_failed(&state.pool, payment.id).await;
            Err(AppError::Internal(format!("gagal buat order: {msg}")))
        }
    }
}

/// GET /api/payments/:id — status payment milik user yang login.
pub async fn get_payment(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let payment = models::find_payment_for_user(&state.pool, id, user.id)
        .await?
        .ok_or_else(|| AppError::NotFound("payment tidak ditemukan".to_string()))?;
    Ok(Json(json!({ "payment": payment })))
}

/// POST /api/payments/:id/check — "Cek Pembayaran": tanya status segar
/// ke Tokopay (server-side) dan aktifkan VIP bila sudah lunas.
/// Dipakai bila webhook telat / tidak sampai.
pub async fn check_payment(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let client = tokopay_client(&state)?;
    let payment = models::find_payment_for_user(&state.pool, id, user.id)
        .await?
        .ok_or_else(|| AppError::NotFound("payment tidak ditemukan".to_string()))?;
    if payment.status == "paid" {
        return Ok(Json(
            json!({ "payment": payment, "gateway_status": "Success" }),
        ));
    }
    let trx_id = payment.tokopay_trx_id.clone().unwrap_or_default();
    let gateway_status = client
        .check_order(&trx_id, &payment.reference)
        .await
        .map_err(|e| AppError::Internal(format!("gagal cek status: {e}")))?;
    if tokopay::is_paid(&gateway_status) {
        billing::activate_payment(&state.pool, payment.id, &trx_id).await?;
    }
    let payment = models::find_payment_for_user(&state.pool, id, user.id)
        .await?
        .ok_or_else(|| AppError::NotFound("payment tidak ditemukan".to_string()))?;
    Ok(Json(
        json!({ "payment": payment, "gateway_status": gateway_status }),
    ))
}

/// POST /api/payments/webhook/tokopay — callback Tokopay (tanpa login).
/// Body JSON: {"reff_id", "status", "signature", "trx_id"}.
/// Balasan SELALU {"status":true} bila signature valid — termasuk
/// untuk reff yang tidak dikenal — supaya Tokopay berhenti retry.
/// Signature salah -> 403 {"status":false}.
pub async fn tokopay_webhook(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> (axum::http::StatusCode, Json<serde_json::Value>) {
    let fail = |code: axum::http::StatusCode| (code, Json(json!({ "status": false })));
    let client = match tokopay::TokopayClient::from_config(&state.config.tokopay) {
        Some(c) => c,
        None => {
            tracing::error!("webhook Tokopay masuk tapi Tokopay belum dikonfigurasi");
            return fail(axum::http::StatusCode::SERVICE_UNAVAILABLE);
        }
    };
    let webhook: TokopayWebhook = match serde_json::from_value(body.clone()) {
        Ok(w) => w,
        Err(_) => return fail(axum::http::StatusCode::BAD_REQUEST),
    };
    let (Some(reff_id), Some(status), Some(signature)) = (
        webhook.reff_id.clone(),
        webhook.status.clone(),
        webhook.signature.clone(),
    ) else {
        return fail(axum::http::StatusCode::BAD_REQUEST);
    };
    if !tokopay::verify_callback(&client.merchant_id, &client.secret, &reff_id, &signature) {
        tracing::warn!("webhook Tokopay: signature tidak valid untuk reff {reff_id}");
        return fail(axum::http::StatusCode::FORBIDDEN);
    }
    // Idempotensi + audit: event (reff_id:status) yang sama hanya
    // diproses sekali. Aktivasi sendiri juga idempotent (lihat billing).
    let event_id = format!("{reff_id}:{status}");
    let payment = models::find_payment_by_reference(&state.pool, &reff_id)
        .await
        .ok()
        .flatten();
    let payment_id = payment.as_ref().map(|p| p.id);
    let is_new = models::record_webhook_event(&state.pool, &event_id, payment_id, &body)
        .await
        .unwrap_or(false);
    if tokopay::is_paid(&status) && is_new {
        if let Some(p) = payment {
            let trx = webhook.trx_id.clone().unwrap_or_default();
            if let Err(e) = billing::activate_payment(&state.pool, p.id, &trx).await {
                tracing::error!("gagal aktivasi dari webhook reff {reff_id}: {e:?}");
                return fail(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
            }
        } else {
            tracing::warn!("webhook Tokopay: reff {reff_id} tidak dikenal");
        }
    }
    (axum::http::StatusCode::OK, Json(json!({ "status": true })))
}
