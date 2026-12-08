// Health check berkala cookie upstream (Modul 10, §10 desain).
// Fase 1: mode "amati saja" — probe GET /api/session tiap 15 menit,
// perbarui status / last_checked_at / last_error / rotation_noted_at.
// Hasilnya tampil di dashboard (§8). Chat BELUM memakai cookie ini
// (masih lewat muse2api), jadi health check tidak mengubah perilaku chat.
// §16 (keputusan Rams 8 Des 07:58 WIB): health check kini JUGA
// menerapkan auto-rotasi (merge Set-Cookie dari respons HTTP 200 —
// dipanen SEBELUM menilai status workspace, seperti renew_session_http
// muse2api) + pengingat expiry (audit log sekali saat pertama kali
// masuk jendela <6 jam, dan saat transisi ke mati).
// Aturan yang dijaga:
// - 401 -> status 'dead'; 403 -> 'blocked'; 200 tapi status !=
//   "assigned" (workspace tidak tersedia) -> 'blocked' (tidak bisa
//   melayani chat; diperlakukan seperti dead untuk fallback Fase 2).
// - Probe sukses -> status kembali 'active', last_error dibersihkan.
// - Error jaringan (timeout/DNS) -> status TIDAK diubah, hanya
//   last_checked_at + last_error (jangan bunuh cookie sehat karena
//   satu kali gangguan jaringan).
// - Rotasi TIDAK PERNAH diterapkan dari respons non-2xx (401/403 bisa
//   membawa Set-Cookie penghapus yang merusak header tersimpan).
// - `expires_at` hanya naik dari expiry `hatch_vml` hasil rotasi yang
//   lebih lambat (rotation::expiry_after_merge) — TIDAK PERNAH naik
//   hanya karena probe berhasil (§1.2).

use std::sync::Arc;

use chrono::Utc;
use reqwest::Client;
use serde_json::json;
use sqlx::PgPool;
use tracing::{info, warn};

use crate::config::Config;
use crate::models::{self, cookies};
use crate::services::cookie_crypto;

use super::rotation;
use super::session::probe_session;
use super::token_probe::{check_token_balance, BalanceStatus};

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
        // §16 — auto-rotasi: panen Set-Cookie DULU, sebelum menilai
        // status workspace (pola renew_session_http muse2api). Merge
        // untuk SEMUA respons HTTP 200, apa pun isi body-nya (200 +
        // status != "assigned" pun rotasinya tetap disimpan). Respons
        // non-2xx tidak pernah di-merge (lihat rotation.rs).
        // Throttle <10 menit untuk cookie aktif ditangani di dalam
        // apply_rotation_if_any.
        let mut effective_expires_at = cookie.expires_at;
        if probe.http_status == Some(200) {
            if let Some(updated) = rotation::apply_rotation_if_any(
                pool,
                &key,
                cookie.id,
                &header,
                &probe.set_cookies,
                cookie.expires_at,
                cookie.status.as_str(),
                cookie.rotation_noted_at,
            )
            .await
            {
                effective_expires_at = updated.expires_at;
            }
        }
        let mut new_status: Option<&str> = if probe.alive {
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
        // Fase 2 — probe sisa token (observe-only, §15 desain): bila sesi
        // hidup, cek kuota upstream. Kuota habis (quotaStatus bukan
        // SUFFICIENT / percentUsed >= 100) -> status 'rate_limited'.
        // Probe "unknown" (bentuk respons tak dikenal / x-deployment-id
        // berubah) TIDAK mengubah apa pun — hanya warning di log.
        // TIDAK PERNAH menaikkan expires_at dari hasil probe.
        let mut final_error = probe.error.clone();
        if probe.alive {
            let balance =
                check_token_balance(&client, cfg.muse_token_probe_url.as_deref(), &header).await;
            match balance.status {
                BalanceStatus::Exhausted => {
                    new_status = Some("rate_limited");
                    final_error = Some(format!(
                        "kuota upstream habis ({}% used, quota={})",
                        balance.percent_used.unwrap_or(-1.0),
                        balance.quota_status.as_deref().unwrap_or("-")
                    ));
                    info!(
                        "health check cookie {}: kuota habis (percent={:?}, quota={:?})",
                        cookie.id, balance.percent_used, balance.quota_status
                    );
                }
                BalanceStatus::Unknown => {
                    warn!(
                        "health check cookie {}: probe sisa token tidak dikenal ({})",
                        cookie.id,
                        balance.note.as_deref().unwrap_or("-")
                    );
                }
                BalanceStatus::Sufficient => {}
            }
        }
        if let Err(e) = cookies::update_cookie_health(
            pool,
            cookie.id,
            new_status,
            final_error.as_deref(),
            probe.rotation_noted,
        )
        .await
        {
            warn!("health check: gagal menyimpan hasil probe cookie {}: {e}", cookie.id);
        }
        // §16 — pengingat expiry: pertama kali masuk jendela <6 jam,
        // tulis SATU audit log "cookie.expiry_soon" (mark_expiry_warned
        // menjamin sekali per pendekatan expiry; direset bila header
        // diganti utuh atau rotasi memperpanjang expiry keluar jendela).
        if rotation::is_expires_soon(effective_expires_at, Utc::now())
            && cookie.expiry_warned_at.is_none()
        {
            let detail = json!({
                "label": cookie.label,
                "expires_at": effective_expires_at,
            });
            match models::record_system_audit_log(
                pool,
                "cookie.expiry_soon",
                "upstream_cookie",
                &cookie.id.to_string(),
                &detail,
            )
            .await
            {
                Ok(()) => {
                    if let Err(e) = cookies::mark_expiry_warned(pool, cookie.id).await {
                        warn!("health check: gagal menandai peringatan expiry cookie {}: {e}", cookie.id);
                    } else {
                        info!(
                            "health check cookie {}: masuk jendela segera kedaluwarsa (<6 jam)",
                            cookie.id
                        );
                    }
                }
                Err(e) => {
                    warn!("health check: gagal mencatat audit expiry_soon cookie {}: {e}", cookie.id);
                }
            }
        }
        // §16 — transisi mati: status baru 'dead' padahal sebelumnya
        // bukan 'dead' -> SATU audit log "cookie.dead". Siklus
        // berikutnya status lama sudah 'dead', jadi tidak spam.
        if new_status == Some("dead") && cookie.status != "dead" {
            let detail = json!({
                "label": cookie.label,
                "error": final_error,
            });
            if let Err(e) = models::record_system_audit_log(
                pool,
                "cookie.dead",
                "upstream_cookie",
                &cookie.id.to_string(),
                &detail,
            )
            .await
            {
                warn!("health check: gagal mencatat audit cookie mati {}: {e}", cookie.id);
            }
        }
        if probe.alive {
            info!(
                "health check cookie {}: hidup (vm_state={:?}, status_efektif={:?})",
                cookie.id,
                probe.vm_state,
                new_status
            );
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
