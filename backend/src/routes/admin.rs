// Admin (Modul 8) — semua endpoint di sini butuh role admin
// (extractor AdminUser: tanpa token -> 401, bukan admin -> 403).
//   GET  /api/admin/users            -> daftar user + role + pemakaian
//   POST /api/admin/users/:id/role   -> ubah role (dicatat audit log)
//   GET  /api/admin/payments        -> daftar pembayaran
//   GET  /api/admin/usage           -> agregat pemakaian mingguan
//   GET  /api/admin/audit-logs      -> daftar audit log (tambahan modul 8)
// Aksi ubah role WAJIB tercatat di audit_logs (siapa, kapan, role lama
// -> baru). Admin tidak bisa mengubah role dirinya sendiri (cegah
// lockout tidak sengaja). Bootstrap admin pertama: UPDATE users SET
// role='admin' langsung di psql (tidak ada endpoint register admin).

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::AppState;
use crate::error::{AppError, AppResult};
use crate::middleware::admin::AdminUser;
use crate::models;

#[derive(Deserialize)]
pub struct Pagination {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct UserListQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// Cari berdasarkan email (ILIKE %q%).
    pub q: Option<String>,
}

fn page(p: &Pagination) -> (i64, i64) {
    let limit = p.limit.unwrap_or(50).clamp(1, 100);
    let offset = p.offset.unwrap_or(0).max(0);
    (limit, offset)
}

pub async fn list_users(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(query): Query<UserListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let (limit, offset) = page(&Pagination {
        limit: query.limit,
        offset: query.offset,
    });
    let users = models::list_users_admin(&state.pool, limit, offset, query.q.as_deref()).await?;
    Ok(Json(
        json!({ "users": users, "limit": limit, "offset": offset }),
    ))
}

#[derive(Deserialize)]
pub struct ChangeRoleRequest {
    pub role: String,
}

pub async fn change_role(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<ChangeRoleRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let new_role = req.role.trim().to_lowercase();
    if !matches!(new_role.as_str(), "admin" | "vip" | "free") {
        return Err(AppError::BadRequest(format!(
            "role {new_role} tidak dikenal (admin/vip/free)"
        )));
    }
    if id == admin.0.id {
        return Err(AppError::Forbidden(
            "tidak bisa mengubah role sendiri".to_string(),
        ));
    }
    let Some((_uid, email, old_role)) =
        models::update_user_role(&state.pool, id, &new_role).await?
    else {
        return Err(AppError::NotFound("user tidak ditemukan".to_string()));
    };
    models::record_audit_log(
        &state.pool,
        admin.0.id,
        "role_change",
        "user",
        &id.to_string(),
        &json!({
            "email": email,
            "old_role": old_role,
            "new_role": new_role,
            "actor_email": admin.0.email,
        }),
    )
    .await?;
    Ok(Json(json!({
        "user_id": id,
        "email": email,
        "old_role": old_role,
        "role": new_role,
    })))
}

pub async fn list_payments(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(p): Query<Pagination>,
) -> AppResult<Json<serde_json::Value>> {
    let (limit, offset) = page(&p);
    let payments = models::list_payments_admin(&state.pool, limit, offset).await?;
    Ok(Json(
        json!({ "payments": payments, "limit": limit, "offset": offset }),
    ))
}

pub async fn usage(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<serde_json::Value>> {
    let week_start = crate::services::limits::current_week_start();
    let by_role = models::weekly_usage_by_role(&state.pool).await?;
    let summary = models::admin_usage_summary(&state.pool).await?;
    Ok(Json(json!({
        "week_start": week_start,
        "by_role": by_role,
        "summary": summary,
    })))
}

pub async fn list_audit_logs(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(p): Query<Pagination>,
) -> AppResult<Json<serde_json::Value>> {
    let (limit, offset) = page(&p);
    let logs = models::list_audit_logs(&state.pool, limit, offset).await?;
    Ok(Json(
        json!({ "audit_logs": logs, "limit": limit, "offset": offset }),
    ))
}
