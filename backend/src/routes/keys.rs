// Manajemen API key (Modul 5) — login JWT.
//   POST   /api/keys     -> buat key baru (key lengkap tampil SEKALI)
//   GET    /api/keys     -> daftar key (prefix saja, tanpa key lengkap)
//   DELETE /api/keys/:id -> cabut (is_active=false, bukan DELETE)
// Key dipakai HANYA di /v1/* (Bearer sk-aisenpai-...). JWT tidak berlaku
// di /v1/* dan API key tidak berlaku di /api/* — sengaja dipisah supaya
// key client yang bocor tidak bisa membuka akun (ganti role, bayar, dll).

use axum::extract::{Path, State};
use axum::Json;
use rand::distributions::{Alphanumeric, DistString};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::AppState;
use crate::auth;
use crate::error::{AppError, AppResult};
use crate::middleware::auth::AuthUser;
use crate::models;

#[derive(Deserialize)]
pub struct CreateKeyRequest {
    pub name: String,
}

/// Buat key baru: "sk-aisenpai-" + 32 karakter acak (A-Z, a-z, 0-9).
/// Yang disimpan: prefix 12 char pertama bagian acak + SHA-256 hash.
/// Response berisi key lengkap SEKALI — client harus menyimpannya
/// sendiri, karena server tidak bisa menampilkannya lagi.
pub async fn create_key(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<CreateKeyRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(AppError::BadRequest(
            "nama key wajib diisi (max 100 karakter)".to_string(),
        ));
    }
    let random = Alphanumeric.sample_string(&mut rand::thread_rng(), 32);
    let full_key = format!("sk-aisenpai-{random}");
    let prefix = &random[..12];
    let key_hash = auth::sha256_hex(&full_key);
    let row = models::create_api_key(&state.pool, user.id, name, prefix, &key_hash).await?;
    Ok(Json(json!({
        "id": row.id,
        "name": row.name,
        "key": full_key,
        "key_prefix": row.key_prefix,
        "is_active": row.is_active,
        "created_at": row.created_at.to_rfc3339(),
        "note": "Simpan key ini sekarang — tidak akan ditampilkan lagi."
    })))
}

pub async fn list_keys(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    let rows = models::list_api_keys(&state.pool, user.id).await?;
    Ok(Json(json!({ "data": rows })))
}

pub async fn revoke_key(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let revoked = models::revoke_api_key(&state.pool, id, user.id).await?;
    if !revoked {
        return Err(AppError::NotFound("API key tidak ditemukan".to_string()));
    }
    Ok(Json(json!({ "message": "API key dicabut" })))
}
