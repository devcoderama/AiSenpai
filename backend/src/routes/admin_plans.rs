// Admin paket langganan + metode pembayaran (migrasi 0007, 8 Des 2026).
// Semua endpoint /api/admin/* di sini butuh role admin (extractor
// AdminUser, pola yang sama dengan routes/admin.rs). Aksi tulis WAJIB
// tercatat di audit_logs (plan.create / plan.update / plan.delete /
// payment_method.create / payment_method.update).
//   GET    /api/admin/plans                 -> daftar semua plan
//   POST   /api/admin/plans                 -> buat plan baru
//   PATCH  /api/admin/plans/{slug}          -> ubah plan (partial)
//   DELETE /api/admin/plans/{slug}          -> hapus (tolak 'free';
//                                            409 bila masih dirujuk)
//   GET    /api/admin/payment-methods       -> daftar semua metode
//   POST   /api/admin/payment-methods       -> tambah metode
//   PATCH  /api/admin/payment-methods/{code} -> ubah metode
//   (TIDAK ada DELETE metode — nonaktifkan saja via is_active=false.)
//
// Publikasi (tanpa auth admin, dipakai halaman premium):
//   GET /api/plans           -> hanya plan is_active
//   GET /api/payment-methods -> hanya metode is_active
// Harga + durasi checkout tetap diambil dari tabel plans
// (routes/payments.rs) — client tidak pernah dipercaya soal harga.

use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::FromRow;

use super::AppState;
use crate::error::{AppError, AppResult};
use crate::middleware::admin::AdminUser;
use crate::models;

/// Kategori metode pembayaran yang diizinkan (CHECK di DB).
pub const METHOD_CATEGORIES: &[&str] = &["qris", "ewallet", "virtual_account", "pulsa", "retail"];

/// Baris `plans` untuk response JSON.
#[derive(Debug, FromRow, Serialize)]
pub struct PlanRow {
    pub slug: String,
    pub display_name: String,
    pub description: Option<String>,
    pub features: Vec<String>,
    pub weekly_token_limit: Option<i64>,
    pub price_idr: i64,
    pub original_price_idr: i64,
    pub discount_percent: i32,
    pub duration_days: i32,
    pub max_message_chars: Option<i32>,
    pub max_messages_per_conversation: Option<i32>,
    pub is_highlighted: bool,
    pub is_active: bool,
    pub sort_order: i32,
}

/// Baris `payment_methods` untuk response JSON.
#[derive(Debug, FromRow, Serialize)]
pub struct PaymentMethodRow {
    pub code: String,
    pub label: String,
    pub category: String,
    pub is_active: bool,
    pub sort_order: i32,
}

const PLAN_COLS: &str = "slug, display_name, description, features, weekly_token_limit, \
    price_idr, original_price_idr, discount_percent, duration_days, max_message_chars, \
    max_messages_per_conversation, is_highlighted, is_active, sort_order";
const METHOD_COLS: &str = "code, label, category, is_active, sort_order";

fn is_db_code(e: &sqlx::Error, code: &str) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some(code))
}

/// Slug plan: tidak kosong, hanya huruf kecil / angka / '-'.
/// (Huruf besar ditolak — slug dinormalisasi lowercase di tempat lain,
/// tapi endpoint admin menuntut bentuk kanoniknya langsung.)
pub fn valid_plan_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Kode metode: tidak kosong, hanya huruf besar / angka / '_'.
pub fn valid_method_code(code: &str) -> bool {
    !code.is_empty()
        && code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Validasi angka-angka plan (dipakai create + patch, hanya untuk
/// field yang diisi). weekly_token_limit / max_* NULL = tanpa batas.
pub fn validate_plan_values(
    price_idr: i64,
    original_price_idr: i64,
    discount_percent: i32,
    duration_days: i32,
    weekly_token_limit: Option<i64>,
    max_message_chars: Option<i32>,
    max_messages_per_conversation: Option<i32>,
) -> Result<(), String> {
    if price_idr < 0 {
        return Err("price_idr tidak boleh negatif".to_string());
    }
    if original_price_idr < 0 {
        return Err("original_price_idr tidak boleh negatif".to_string());
    }
    if !(0..=100).contains(&discount_percent) {
        return Err("discount_percent harus 0..100".to_string());
    }
    if duration_days <= 0 {
        return Err("duration_days harus > 0".to_string());
    }
    if let Some(l) = weekly_token_limit {
        if l <= 0 {
            return Err("weekly_token_limit harus > 0 (atau null = tanpa batas)".to_string());
        }
    }
    if let Some(c) = max_message_chars {
        if c <= 0 {
            return Err("max_message_chars harus > 0 (atau null = tanpa batas)".to_string());
        }
    }
    if let Some(m) = max_messages_per_conversation {
        if m <= 0 {
            return Err(
                "max_messages_per_conversation harus > 0 (atau null = tanpa batas)".to_string(),
            );
        }
    }
    Ok(())
}

async fn fetch_plans(pool: &sqlx::PgPool, only_active: bool) -> AppResult<Vec<PlanRow>> {
    let rows: Vec<PlanRow> = if only_active {
        sqlx::query_as(&format!(
            "SELECT {PLAN_COLS} FROM plans WHERE is_active ORDER BY sort_order, slug"
        ))
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as(&format!(
            "SELECT {PLAN_COLS} FROM plans ORDER BY sort_order, slug"
        ))
        .fetch_all(pool)
        .await?
    };
    Ok(rows)
}

async fn fetch_methods(pool: &sqlx::PgPool, only_active: bool) -> AppResult<Vec<PaymentMethodRow>> {
    let rows: Vec<PaymentMethodRow> = if only_active {
        sqlx::query_as(&format!(
            "SELECT {METHOD_COLS} FROM payment_methods WHERE is_active ORDER BY sort_order, code"
        ))
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as(&format!(
            "SELECT {METHOD_COLS} FROM payment_methods ORDER BY sort_order, code"
        ))
        .fetch_all(pool)
        .await?
    };
    Ok(rows)
}

// ============================================================================
// Publikasi (tanpa auth admin)
// ============================================================================

/// GET /api/plans — daftar paket aktif untuk halaman premium.
pub async fn list_plans_public(
    State(state): State<AppState>,
) -> AppResult<Json<serde_json::Value>> {
    let plans = fetch_plans(&state.pool, true).await?;
    Ok(Json(json!({ "plans": plans })))
}

/// GET /api/payment-methods — daftar metode aktif untuk checkout.
pub async fn list_payment_methods_public(
    State(state): State<AppState>,
) -> AppResult<Json<serde_json::Value>> {
    let methods = fetch_methods(&state.pool, true).await?;
    Ok(Json(json!({ "methods": methods })))
}

// ============================================================================
// Admin: plans
// ============================================================================

/// GET /api/admin/plans — semua plan (termasuk yang nonaktif).
pub async fn list_plans(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<serde_json::Value>> {
    let plans = fetch_plans(&state.pool, false).await?;
    Ok(Json(json!({ "plans": plans })))
}

#[derive(Deserialize)]
pub struct CreatePlanRequest {
    pub slug: String,
    pub display_name: String,
    pub description: Option<String>,
    pub features: Option<Vec<String>>,
    pub weekly_token_limit: Option<i64>,
    pub price_idr: i64,
    pub original_price_idr: i64,
    pub discount_percent: i32,
    pub duration_days: i32,
    pub max_message_chars: Option<i32>,
    pub max_messages_per_conversation: Option<i32>,
    pub is_highlighted: Option<bool>,
    pub is_active: Option<bool>,
    pub sort_order: Option<i32>,
}

/// POST /api/admin/plans — buat plan baru.
pub async fn create_plan(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(req): Json<CreatePlanRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let slug = req.slug.trim().to_string();
    if !valid_plan_slug(&slug) {
        return Err(AppError::BadRequest(
            "slug harus lowercase, hanya [a-z0-9-]".to_string(),
        ));
    }
    let display_name = req.display_name.trim().to_string();
    if display_name.is_empty() {
        return Err(AppError::BadRequest(
            "display_name wajib diisi".to_string(),
        ));
    }
    validate_plan_values(
        req.price_idr,
        req.original_price_idr,
        req.discount_percent,
        req.duration_days,
        req.weekly_token_limit,
        req.max_message_chars,
        req.max_messages_per_conversation,
    )
    .map_err(AppError::BadRequest)?;
    let row: PlanRow = match sqlx::query_as(&format!(
        "INSERT INTO plans ({PLAN_COLS}) VALUES \
         ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) \
         RETURNING {PLAN_COLS}"
    ))
    .bind(&slug)
    .bind(&display_name)
    .bind(req.description.as_deref())
    .bind(req.features.as_deref().unwrap_or(&[]))
    .bind(req.weekly_token_limit)
    .bind(req.price_idr)
    .bind(req.original_price_idr)
    .bind(req.discount_percent)
    .bind(req.duration_days)
    .bind(req.max_message_chars)
    .bind(req.max_messages_per_conversation)
    .bind(req.is_highlighted.unwrap_or(false))
    .bind(req.is_active.unwrap_or(true))
    .bind(req.sort_order.unwrap_or(0))
    .fetch_one(&state.pool)
    .await
    {
        Ok(r) => r,
        Err(e) if is_db_code(&e, "23505") => {
            return Err(AppError::Conflict(format!(
                "plan dengan slug '{slug}' sudah ada"
            )))
        }
        Err(e) => return Err(e.into()),
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "plan.create",
        "plan",
        &slug,
        &json!({
            "display_name": display_name,
            "price_idr": req.price_idr,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({ "plan": row })))
}

#[derive(Deserialize)]
pub struct PatchPlanRequest {
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub features: Option<Vec<String>>,
    /// None = tidak diubah; Some(None) = set NULL (tanpa batas);
    /// Some(Some(n)) = set n. Pola yang sama untuk max_*.
    /// `deserialize_with` penting: tanpa itu, serde membaca JSON
    /// `null` sebagai None (sama seperti field tak dikirim), sehingga
    /// "set NULL" tidak bisa dibedakan dari "tidak diubah".
    #[serde(default, deserialize_with = "de_opt_opt")]
    pub weekly_token_limit: Option<Option<i64>>,
    pub price_idr: Option<i64>,
    pub original_price_idr: Option<i64>,
    pub discount_percent: Option<i32>,
    pub duration_days: Option<i32>,
    #[serde(default, deserialize_with = "de_opt_opt")]
    pub max_message_chars: Option<Option<i32>>,
    #[serde(default, deserialize_with = "de_opt_opt")]
    pub max_messages_per_conversation: Option<Option<i32>>,
    pub is_highlighted: Option<bool>,
    pub is_active: Option<bool>,
    pub sort_order: Option<i32>,
}

/// Deserializer "double Option": field HILANG -> None; field ADA
/// (termasuk `null`) -> Some(Option::deserialize) — `null` jadi
/// Some(None), angka jadi Some(Some(n)).
fn de_opt_opt<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Ok(Some(Option::deserialize(d)?))
}

/// PATCH /api/admin/plans/{slug} — partial update (semua field
/// kecuali slug). Field yang tidak dikirim tidak berubah.
pub async fn patch_plan(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(slug): Path<String>,
    Json(req): Json<PatchPlanRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let slug = slug.trim().to_lowercase();
    let current: Option<PlanRow> = sqlx::query_as(&format!(
        "SELECT {PLAN_COLS} FROM plans WHERE slug = $1"
    ))
    .bind(&slug)
    .fetch_optional(&state.pool)
    .await?;
    let Some(current) = current else {
        return Err(AppError::NotFound("plan tidak ditemukan".to_string()));
    };
    // Validasi hanya field yang diisi, terhadap nilai akhirnya.
    let price = req.price_idr.unwrap_or(current.price_idr);
    let original = req.original_price_idr.unwrap_or(current.original_price_idr);
    let discount = req.discount_percent.unwrap_or(current.discount_percent);
    let duration = req.duration_days.unwrap_or(current.duration_days);
    let limit = req.weekly_token_limit.unwrap_or(current.weekly_token_limit);
    let chars = req.max_message_chars.unwrap_or(current.max_message_chars);
    let msgs = req
        .max_messages_per_conversation
        .unwrap_or(current.max_messages_per_conversation);
    validate_plan_values(price, original, discount, duration, limit, chars, msgs)
        .map_err(AppError::BadRequest)?;
    if let Some(name) = req.display_name.as_deref() {
        if name.trim().is_empty() {
            return Err(AppError::BadRequest(
                "display_name tidak boleh kosong".to_string(),
            ));
        }
    }
    // UPDATE dinamis: hanya kolom yang dikirim ikut di-SET.
    let mut qb = sqlx::QueryBuilder::new("UPDATE plans SET ");
    let mut sep = qb.separated(", ");
    if let Some(v) = req.display_name.as_deref() {
        sep.push("display_name = ").push_bind_unseparated(v.trim());
    }
    if let Some(v) = req.description.as_deref() {
        sep.push("description = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.features.as_deref() {
        sep.push("features = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.weekly_token_limit {
        match v {
            Some(n) => {
                sep.push("weekly_token_limit = ").push_bind_unseparated(n);
            }
            None => {
                sep.push("weekly_token_limit = NULL");
            }
        }
    }
    if let Some(v) = req.price_idr {
        sep.push("price_idr = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.original_price_idr {
        sep.push("original_price_idr = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.discount_percent {
        sep.push("discount_percent = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.duration_days {
        sep.push("duration_days = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.max_message_chars {
        match v {
            Some(n) => {
                sep.push("max_message_chars = ").push_bind_unseparated(n);
            }
            None => {
                sep.push("max_message_chars = NULL");
            }
        }
    }
    if let Some(v) = req.max_messages_per_conversation {
        match v {
            Some(n) => {
                sep.push("max_messages_per_conversation = ").push_bind_unseparated(n);
            }
            None => {
                sep.push("max_messages_per_conversation = NULL");
            }
        }
    }
    if let Some(v) = req.is_highlighted {
        sep.push("is_highlighted = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.is_active {
        sep.push("is_active = ").push_bind_unseparated(v);
    }
    if let Some(v) = req.sort_order {
        sep.push("sort_order = ").push_bind_unseparated(v);
    }
    // Tidak ada field yang dikirim -> 400 (QueryBuilder akan rusak
    // bila SET kosong, jadi tangkap dulu).
    let has_change = req.display_name.is_some()
        || req.description.is_some()
        || req.features.is_some()
        || req.weekly_token_limit.is_some()
        || req.price_idr.is_some()
        || req.original_price_idr.is_some()
        || req.discount_percent.is_some()
        || req.duration_days.is_some()
        || req.max_message_chars.is_some()
        || req.max_messages_per_conversation.is_some()
        || req.is_highlighted.is_some()
        || req.is_active.is_some()
        || req.sort_order.is_some();
    if !has_change {
        return Err(AppError::BadRequest(
            "tidak ada field yang diubah".to_string(),
        ));
    }
    // push() biasa (bukan push_unseparated) supaya ", " disisipkan
    // sebelum updated_at — push_unseparated akan menempelkan
    // "updated_at" langsung ke parameter terakhir ("$2updated_at").
    sep.push("updated_at = now()");
    drop(sep); // lepas pinjaman ke qb sebelum push WHERE/RETURNING
    qb.push(" WHERE slug = ").push_bind(&slug);
    qb.push(format!(" RETURNING {PLAN_COLS}"));
    let updated: Option<PlanRow> = qb
        .build_query_as()
        .fetch_optional(&state.pool)
        .await?;
    let Some(updated) = updated else {
        return Err(AppError::NotFound("plan tidak ditemukan".to_string()));
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "plan.update",
        "plan",
        &slug,
        &json!({
            "display_name": updated.display_name,
            "price_idr": updated.price_idr,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({ "plan": updated })))
}

/// DELETE /api/admin/plans/{slug} — hapus plan.
/// Tolak 400 untuk 'free' (paket dasar tidak boleh hilang); tolak 409
/// bila masih ada payments / subscriptions yang merujuk plan itu.
pub async fn delete_plan(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(slug): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let slug = slug.trim().to_lowercase();
    if slug == "free" {
        return Err(AppError::BadRequest(
            "plan 'free' tidak boleh dihapus".to_string(),
        ));
    }
    let current: Option<(String,)> =
        sqlx::query_as("SELECT display_name FROM plans WHERE slug = $1")
            .bind(&slug)
            .fetch_optional(&state.pool)
            .await?;
    let Some((display_name,)) = current else {
        return Err(AppError::NotFound("plan tidak ditemukan".to_string()));
    };
    let (used_payments, used_subs): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM payments WHERE plan_slug = $1), \
         EXISTS(SELECT 1 FROM subscriptions WHERE plan_slug = $1)",
    )
    .bind(&slug)
    .fetch_one(&state.pool)
    .await?;
    if used_payments || used_subs {
        return Err(AppError::Conflict(
            "plan masih dirujuk payments/subscriptions — nonaktifkan saja (is_active=false)"
                .to_string(),
        ));
    }
    sqlx::query("DELETE FROM plans WHERE slug = $1")
        .bind(&slug)
        .execute(&state.pool)
        .await?;
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "plan.delete",
        "plan",
        &slug,
        &json!({
            "display_name": display_name,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({ "deleted": true, "slug": slug, "display_name": display_name })))
}

// ============================================================================
// Admin: payment_methods
// ============================================================================

/// GET /api/admin/payment-methods — semua metode (termasuk nonaktif).
pub async fn list_payment_methods(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<serde_json::Value>> {
    let methods = fetch_methods(&state.pool, false).await?;
    Ok(Json(json!({ "methods": methods })))
}

#[derive(Deserialize)]
pub struct CreatePaymentMethodRequest {
    pub code: String,
    pub label: String,
    pub category: String,
    pub is_active: Option<bool>,
    pub sort_order: Option<i32>,
}

/// POST /api/admin/payment-methods — tambah metode.
/// Kategori 'pulsa' diizinkan di sini — admin yang menambahkan HARUS
/// memastikan kodenya benar-benar didukung Tokopay untuk merchant ini
/// (tidak ada channel pulsa yang di-seed migrasi 0007).
pub async fn create_payment_method(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(req): Json<CreatePaymentMethodRequest>,
) -> AppResult<Json<serde_json::Value>> {
    // Validasi bentuk kanoniknya langsung (tanpa normalisasi) —
    // konsisten dengan create_plan yang menolak slug huruf besar.
    let code = req.code.trim().to_string();
    if !valid_method_code(&code) {
        return Err(AppError::BadRequest(
            "code harus uppercase, hanya [A-Z0-9_]".to_string(),
        ));
    }
    let label = req.label.trim().to_string();
    if label.is_empty() {
        return Err(AppError::BadRequest("label wajib diisi".to_string()));
    }
    let category = req.category.trim().to_lowercase();
    if !METHOD_CATEGORIES.contains(&category.as_str()) {
        return Err(AppError::BadRequest(format!(
            "category tidak dikenal: {category} (pilih: {})",
            METHOD_CATEGORIES.join(", ")
        )));
    }
    let row: PaymentMethodRow = match sqlx::query_as(&format!(
        "INSERT INTO payment_methods ({METHOD_COLS}) VALUES ($1, $2, $3, $4, $5) \
         RETURNING {METHOD_COLS}"
    ))
    .bind(&code)
    .bind(&label)
    .bind(&category)
    .bind(req.is_active.unwrap_or(true))
    .bind(req.sort_order.unwrap_or(0))
    .fetch_one(&state.pool)
    .await
    {
        Ok(r) => r,
        Err(e) if is_db_code(&e, "23505") => {
            return Err(AppError::Conflict(format!(
                "payment method '{code}' sudah ada"
            )))
        }
        Err(e) => return Err(e.into()),
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "payment_method.create",
        "payment_method",
        &code,
        &json!({
            "label": label,
            "category": category,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({ "method": row })))
}

#[derive(Deserialize)]
pub struct PatchPaymentMethodRequest {
    pub label: Option<String>,
    pub category: Option<String>,
    pub is_active: Option<bool>,
    pub sort_order: Option<i32>,
}

/// PATCH /api/admin/payment-methods/{code} — ubah metode (code tidak
/// berubah). TIDAK ada DELETE: nonaktifkan via is_active=false.
pub async fn patch_payment_method(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(code): Path<String>,
    Json(req): Json<PatchPaymentMethodRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let code = code.trim().to_uppercase();
    let current: Option<PaymentMethodRow> = sqlx::query_as(&format!(
        "SELECT {METHOD_COLS} FROM payment_methods WHERE code = $1"
    ))
    .bind(&code)
    .fetch_optional(&state.pool)
    .await?;
    let Some(current) = current else {
        return Err(AppError::NotFound(
            "payment method tidak ditemukan".to_string(),
        ));
    };
    let label = req
        .label
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .unwrap_or(&current.label);
    if req.label.as_deref().is_some_and(|l| l.trim().is_empty()) {
        return Err(AppError::BadRequest("label tidak boleh kosong".to_string()));
    }
    let category = req
        .category
        .as_deref()
        .map(|c| c.trim().to_lowercase())
        .unwrap_or_else(|| current.category.clone());
    if !METHOD_CATEGORIES.contains(&category.as_str()) {
        return Err(AppError::BadRequest(format!(
            "category tidak dikenal: {category} (pilih: {})",
            METHOD_CATEGORIES.join(", ")
        )));
    }
    if req.label.is_none()
        && req.category.is_none()
        && req.is_active.is_none()
        && req.sort_order.is_none()
    {
        return Err(AppError::BadRequest(
            "tidak ada field yang diubah".to_string(),
        ));
    }
    let updated: Option<PaymentMethodRow> = sqlx::query_as(&format!(
        "UPDATE payment_methods SET label = $2, category = $3, \
         is_active = COALESCE($4, is_active), sort_order = COALESCE($5, sort_order), \
         updated_at = now() WHERE code = $1 RETURNING {METHOD_COLS}"
    ))
    .bind(&code)
    .bind(label)
    .bind(&category)
    .bind(req.is_active)
    .bind(req.sort_order)
    .fetch_optional(&state.pool)
    .await?;
    let Some(updated) = updated else {
        return Err(AppError::NotFound(
            "payment method tidak ditemukan".to_string(),
        ));
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "payment_method.update",
        "payment_method",
        &code,
        &json!({
            "label": updated.label,
            "category": updated.category,
            "is_active": updated.is_active,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({ "method": updated })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_plan_valid_dan_tidak() {
        assert!(valid_plan_slug("vip"));
        assert!(valid_plan_slug("vip-plus"));
        assert!(valid_plan_slug("plan1"));
        assert!(!valid_plan_slug(""));
        assert!(!valid_plan_slug("VIP"));
        assert!(!valid_plan_slug("vip_plus"));
        assert!(!valid_plan_slug("vip plus"));
        assert!(!valid_plan_slug("vip.vip"));
    }

    #[test]
    fn kode_metode_valid_dan_tidak() {
        assert!(valid_method_code("QRIS"));
        assert!(valid_method_code("BRIVA"));
        assert!(valid_method_code("OVO_1"));
        assert!(!valid_method_code(""));
        assert!(!valid_method_code("Qris"));
        assert!(!valid_method_code("Q-RIS"));
        assert!(!valid_method_code("QRIS "));
    }

    #[test]
    fn kategori_metode_lima_nilai() {
        assert_eq!(
            METHOD_CATEGORIES,
            &["qris", "ewallet", "virtual_account", "pulsa", "retail"]
        );
    }

    #[test]
    fn patch_plan_null_dibedakan_dari_tidak_dikirim() {
        // null eksplisit = set NULL (tanpa batas), BUKAN "tidak diubah".
        let req: PatchPlanRequest =
            serde_json::from_str(r#"{"weekly_token_limit":null}"#).unwrap();
        assert_eq!(req.weekly_token_limit, Some(None));
        let req: PatchPlanRequest = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(req.weekly_token_limit, None);
        let req: PatchPlanRequest =
            serde_json::from_str(r#"{"weekly_token_limit":500}"#).unwrap();
        assert_eq!(req.weekly_token_limit, Some(Some(500)));
    }

    #[test]
    fn validasi_nilai_plan_menolak_yang_salah() {
        // Semua sah (limit null = tanpa batas).
        assert!(validate_plan_values(25000, 50000, 50, 30, None, None, None).is_ok());
        assert!(validate_plan_values(0, 0, 0, 30, Some(1), Some(1), Some(1)).is_ok());
        assert!(validate_plan_values(-1, 50000, 50, 30, None, None, None).is_err());
        assert!(validate_plan_values(25000, -1, 50, 30, None, None, None).is_err());
        assert!(validate_plan_values(25000, 50000, 101, 30, None, None, None).is_err());
        assert!(validate_plan_values(25000, 50000, -1, 30, None, None, None).is_err());
        assert!(validate_plan_values(25000, 50000, 50, 0, None, None, None).is_err());
        assert!(validate_plan_values(25000, 50000, 50, 30, Some(0), None, None).is_err());
        assert!(validate_plan_values(25000, 50000, 50, 30, None, Some(0), None).is_err());
        assert!(validate_plan_values(25000, 50000, 50, 30, None, None, Some(0)).is_err());
    }
}
