// Health check berkala cookie upstream (Modul 10, §10 desain).
// Fase 1: mode "amati saja" — probe GET /api/session tiap 15 menit,
// perbarui status / last_checked_at / last_error / rotation_noted_at.
// Hasilnya tampil di dashboard (§8). Chat BELUM memakai cookie ini
// (masih lewat muse2api), jadi health check tidak mengubah perilaku chat.
// Aturan yang dijaga:
// - 401 -> status 'dead'; 403 -> 'blocked'; 200 tapi status !=
//   "assigned" (workspace tidak tersedia) -> 'blocked' (tidak bisa
//   melayani chat; diperlakukan seperti dead untuk fallback Fase 2).
// - Probe sukses -> status kembali 'active', last_error dibersihkan.
// - Error jaringan (timeout/DNS) -> status TIDAK diubah, hanya
//   last_checked_at + last_error (jangan bunuh cookie sehat karena
//   satu kali gangguan jaringan).
// - TIDAK PERNAH menaikkan expires_at dari hasil probe (§1.2).

use std::sync::Arc;

use reqwest::Client;
use sqlx::PgPool;
use tracing::{info, warn};

use crate::config::Config;
use crate::models::cookies;
use crate::services::cookie_crypto;

use super::session::probe_session;

/// Interval health check (15 menit, sama seperti keepalive muse2api).
pub const HEALTH_CHECK_INTERVAL_SECS: u64 = 15 * 60;

/// Satu siklus health check untuk SEMUA cookie. Mengembalikan jumlah
/// cookie yang diprobe. Dipakai background task dan bisa dipanggil
/// manual (mis. dari tes).
pub async fn run_health_check_once(pool: &PgPool, cfg: &Config) -> usize {
    let Some(key) = cfg.cookie_enc_key else {
        warn!("health check cookie dilewati: COOKIE_ENC_KEY belum dikonfigurasi");
        return 0;
    };
    let list = match cookies::list_cookies(pool).await {
        Ok(l) => l,
        Err(e) => {
            warn!("health check cookie gagal membaca daftar cookie: {e}");
            return 0;
        }
    };
    if list.is_empty() {
        return 0;
    }
    let client = Client::new();
    let mut probed = 0;
    for cookie in &list {
        // Cookie disabled manual tidak diprobe — statusnya keputusan admin.
        if cookie.status == "disabled" {
            continue;
        }
        let Some((ciphertext, nonce)) = cookies::get_cookie_ciphertext(pool, cookie.id).await
        else {
            warn!("health check: cookie {} tidak ditemukan saat probe", cookie.id);
            continue;
        };
        let header = match cookie_crypto::decrypt(&key, &nonce, &ciphertext) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(s) => s,
                Err(_) => {
                    warn!("health check: header cookie {} bukan UTF-8", cookie.id);
                    continue;
                }
            },
            Err(e) => {
                warn!("health check: gagal mendekripsi cookie {}: {e}", cookie.id);
                continue;
            }
        };
        let probe = probe_session(
            &client,
            &cfg.muse_session_url,
            &cfg.muse_wake_url,
            &header,
        )
        .await;
        probed += 1;
        let new_status: Option<&str> = if probe.alive {
            Some("active")
        } else if probe.http_status == Some(401) {
            Some("dead")
        } else if probe.http_status == Some(403)
            || (probe.http_status == Some(200) && probe.error.is_some())
        {
            Some("blocked")
        } else {
            // Error jaringan / HTTP lain: status tetap, hanya catat error.
            None
        };
        if let Err(e) = cookies::update_cookie_health(
            pool,
            cookie.id,
            new_status,
            probe.error.as_deref(),
            probe.rotation_noted,
        )
        .await
        {
            warn!("health check: gagal menyimpan hasil probe cookie {}: {e}", cookie.id);
        }
        if probe.alive {
            info!("health check cookie {}: hidup (vm_state={:?})", cookie.id, probe.vm_state);
        } else {
            info!(
                "health check cookie {}: tidak hidup (http={:?}, error={:?})",
                cookie.id, probe.http_status, probe.error
            );
        }
    }
    probed
}

/// Loop background: jalan selamanya, satu siklus tiap 15 menit.
pub async fn health_check_loop(pool: PgPool, cfg: Arc<Config>) {
    loop {
        let n = run_health_check_once(&pool, &cfg).await;
        if n > 0 {
            info!("health check cookie selesai: {n} cookie diprobe");
        }
        tokio::time::sleep(std::time::Duration::from_secs(HEALTH_CHECK_INTERVAL_SECS)).await;
    }
}
