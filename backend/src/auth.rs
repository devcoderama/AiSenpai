// Auth primitif — hash, OTP, JWT, refresh token.
// Aturan: kode/token asli TIDAK PERNAH disimpan — hanya SHA-256 hash-nya.
// Satu-satunya tempat token asli ada adalah di tangan user (response)
// dan di memori sesaat saat verifikasi.

use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Isi JWT access token (15 menit).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    /// User id (sub = subject).
    pub sub: Uuid,
    pub email: String,
    /// Role saat token dibuat ("admin" | "vip" | "free").
    /// Role efektif tetap dicek ulang ke DB di endpoint sensitif.
    pub role: String,
    pub exp: usize,
    pub iat: usize,
}

/// SHA-256 hex dari sebuah string. Dipakai untuk refresh token, OTP
/// (dengan pepper), dan API key (modul berikutnya).
pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Hash OTP: SHA-256 dari "pepper:code". Pepper dari env (OTP_PEPPER)
/// supaya hash di DB tidak bisa di-crack dengan rainbow table biasa.
/// Kode asli 6 digit tidak pernah disimpan / di-log.
pub fn hash_otp(code: &str, pepper: &str) -> String {
    sha256_hex(&format!("{pepper}:{code}"))
}

/// Kode OTP 6 digit acak, nol di depan dipertahankan ("004213").
pub fn generate_otp() -> String {
    let n: u32 = rand::thread_rng().gen_range(0..1_000_000);
    format!("{n:06}")
}

/// Refresh token mentah: 32 byte acak -> 64 karakter hex.
/// Yang disimpan di DB hanya sha256_hex-nya.
pub fn generate_refresh_token() -> String {
    let bytes: [u8; 32] = rand::thread_rng().gen();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Buat JWT access token (berlaku 15 menit) untuk user ini.
pub fn create_access_token(
    user_id: Uuid,
    email: &str,
    role: &str,
    jwt_secret: &str,
) -> Result<String, jsonwebtoken::errors::Error> {
    let now = chrono::Utc::now().timestamp() as usize;
    let claims = Claims {
        sub: user_id,
        email: email.to_string(),
        role: role.to_string(),
        iat: now,
        exp: now + 15 * 60,
    };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(jwt_secret.as_bytes()),
    )
}

/// Verifikasi JWT access token. Gagal bila signature salah / kedaluwarsa.
pub fn verify_access_token(
    token: &str,
    jwt_secret: &str,
) -> Result<Claims, jsonwebtoken::errors::Error> {
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(jwt_secret.as_bytes()),
        &Validation::default(),
    )?;
    Ok(data.claims)
}
