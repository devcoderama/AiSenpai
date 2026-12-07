// Identifikasi tamu (Modul 3) — tanpa login, identitas tamu adalah
// (ip_hash + device_id). Device id dari header `X-Device-Id` (dibuat
// client, disimpan di localStorage / DataStore). IP dari ConnectInfo
// (langsung) atau X-Forwarded-For (di belakang reverse proxy).

use axum::http::header::HeaderMap;
use sha2::{Digest, Sha256};

/// Hash SHA-256 hex dari IP. Satu-satunya bentuk IP yang disimpan.
pub fn hash_ip(ip: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ip.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Ambil IP client: utamakan X-Forwarded-For (entri pertama = client
/// asli di belakang proxy), bila tidak ada pakai alamat koneksi langsung.
pub fn client_ip(headers: &HeaderMap, connect_ip: Option<String>) -> Option<String> {
    if let Some(forwarded) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = forwarded.split(',').next() {
            let ip = first.trim();
            if !ip.is_empty() {
                return Some(ip.to_string());
            }
        }
    }
    connect_ip
}

/// Ambil device id tamu dari header. Wajib ada untuk chat tamu.
pub fn device_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("X-Device-Id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}
