// Probe sesi HTTP ke muse.ai (Modul 10, §1.2 desain).
// HTTP saja — tidak membuka browser. Dipakai health check (§10) dan
// endpoint admin "uji sesi" (§7).
// TIDAK PERNAH mencatat nilai cookie ke log: yang dicatat hanya status
// HTTP, vm_state, dan ada/tidaknya Set-Cookie. Header Cookie dikirim
// verbatim dari string yang sudah didekripsi (di memori saja).

use reqwest::{Client, StatusCode};
use serde::Deserialize;

use super::browser_headers::browser_headers;

/// Hasil probe GET /api/session (+ wake bila perlu).
#[derive(Debug, Clone, Default)]
pub struct SessionProbe {
    /// Sesi hidup (200 + status == "assigned").
    pub alive: bool,
    /// Nilai field `status` dari body JSON (mis. "assigned").
    pub status: Option<String>,
    pub vm_id: Option<String>,
    pub vm_state: Option<String>,
    /// Respons membawa Set-Cookie (rotasi mungkin terjadi — §6.4 desain).
    pub rotation_noted: bool,
    /// Baris `Set-Cookie` mentah dari respons (untuk auto-rotasi, §16).
    /// MENGANDUNG NILAI COOKIE — hanya dipakai in-memory untuk merge,
    /// TIDAK PERNAH di-log, TIDAK PERNAH masuk respons API, TIDAK
    /// PERNAH di-derive ke string debug yang dicetak.
    pub set_cookies: Vec<String>,
    pub http_status: Option<u16>,
    /// Pesan error tanpa nilai cookie (untuk last_error / respons API).
    pub error: Option<String>,
    /// VM berhasil dibangunkan (bila wake dipanggil).
    pub wake_ok: bool,
}

#[derive(Debug, Deserialize)]
struct SessionBody {
    status: Option<String>,
    vm_id: Option<String>,
    vm_state: Option<String>,
}

/// Header probe sesi: fingerprint browser bersama
/// (`browser_headers` — Brave/macOS dari tangkapan Rams) + header
/// spesifik endpoint ini (`Origin`, `Referer`, `Cookie`).
fn session_headers(cookie_header: &str) -> Vec<(&'static str, String)> {
    let mut headers: Vec<(&'static str, String)> = browser_headers()
        .into_iter()
        .map(|(k, v)| (k, v.to_string()))
        .collect();
    headers.push(("Origin", "https://muse.ai".to_string()));
    headers.push(("Referer", "https://muse.ai/thread/new".to_string()));
    headers.push(("Cookie", cookie_header.to_string()));
    headers
}

/// GET /api/session sekali (tanpa wake). Dipakai internal oleh
/// `probe_session` dan oleh tes.
pub async fn probe_once(
    client: &Client,
    session_url: &str,
    cookie_header: &str,
) -> SessionProbe {
    let mut req = client.get(session_url);
    for (k, v) in session_headers(cookie_header) {
        req = req.header(k, v);
    }
    let resp = match req.timeout(std::time::Duration::from_secs(30)).send().await {
        Ok(r) => r,
        Err(e) => {
            return SessionProbe {
                error: Some(format!("gagal menghubungi muse.ai: {e}")),
                ..Default::default()
            };
        }
    };
    let http_status = resp.status().as_u16();
    // Kumpulkan SEMUA baris Set-Cookie (satu header per baris — tidak
    // ada masalah koma di tanggal Expires). Nilai hanya dipakai
    // in-memory untuk auto-rotasi (§16), tidak pernah di-log.
    let set_cookies: Vec<String> = resp
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok().map(|s| s.to_string()))
        .collect();
    let rotation_noted = !set_cookies.is_empty();
    if resp.status() == StatusCode::UNAUTHORIZED {
        return SessionProbe {
            http_status: Some(http_status),
            rotation_noted,
            set_cookies,
            error: Some("sesi mati (401 dari muse.ai)".to_string()),
            ..Default::default()
        };
    }
    if resp.status() == StatusCode::FORBIDDEN {
        return SessionProbe {
            http_status: Some(http_status),
            rotation_noted,
            set_cookies,
            error: Some("akses ditolak muse.ai (403, kemungkinan region/egress diblokir)".to_string()),
            ..Default::default()
        };
    }
    if !resp.status().is_success() {
        return SessionProbe {
            http_status: Some(http_status),
            rotation_noted,
            set_cookies,
            error: Some(format!("muse.ai menjawab HTTP {http_status}")),
            ..Default::default()
        };
    }
    let body: SessionBody = match resp.json().await {
        Ok(b) => b,
        Err(e) => {
            return SessionProbe {
                http_status: Some(http_status),
                rotation_noted,
                set_cookies,
                error: Some(format!("respons /api/session bukan JSON yang dikenal: {e}")),
                ..Default::default()
            };
        }
    };
    let alive = body.status.as_deref() == Some("assigned");
    SessionProbe {
        alive,
        status: body.status.clone(),
        vm_id: body.vm_id,
        vm_state: body.vm_state,
        rotation_noted,
        set_cookies,
        http_status: Some(http_status),
        error: if alive {
            None
        } else {
            Some(format!(
                "workspace muse.ai tidak tersedia (status={})",
                body.status.as_deref().unwrap_or("-")
            ))
        },
        ..Default::default()
    }
}

/// Apakah VM perlu dibangunkan (D3a — muse2api `renew_session_http`,
/// engine.py:650: `if wake_vm and vm_id and vm_state != "DISABLED"`):
/// wake bila ada vm_id dan vm_state BUKAN "DISABLED" — TERMASUK saat
/// vm_state tidak ada (None/UNKNOWN). Dulu: vm_state None tidak pernah
/// di-wake, padahal itu justru keadaan VM yang belum diketahui
/// (screenshot "Uji sesi: HIDUP (vm_state=UNKNOWN)" = tidak pernah
/// di-wake). Wake pada VM yang sudah RUNNING pun tidak apa-apa
/// (muse2api melakukannya juga — wake call idempotent, lalu
/// verifikasi ulang /api/session).
pub fn needs_wake(vm_id: Option<&str>, vm_state: Option<&str>) -> bool {
    vm_id.is_some_and(|id| !id.is_empty()) && vm_state != Some("DISABLED")
}

/// Probe sesi lengkap: GET /api/session; bila sesi hidup tapi VM belum
/// RUNNING (dan bukan DISABLED), panggil POST /api/hatch/vm/wake lalu
/// verifikasi ulang dengan GET /api/session (§1.2 desain).
pub async fn probe_session(
    client: &Client,
    session_url: &str,
    wake_url: &str,
    cookie_header: &str,
) -> SessionProbe {
    let mut probe = probe_once(client, session_url, cookie_header).await;
    if !probe.alive {
        return probe;
    }
    if !needs_wake(probe.vm_id.as_deref(), probe.vm_state.as_deref()) {
        return probe;
    }
    let vm_id = probe.vm_id.clone().unwrap_or_default();
    let body = serde_json::json!({
        "vm_id": vm_id,
        "retry_count": 0,
        "connect_attempt_id": uuid::Uuid::new_v4().to_string(),
    });
    let mut req = client.post(wake_url).json(&body);
    for (k, v) in session_headers(cookie_header) {
        req = req.header(k, v);
    }
    match req.timeout(std::time::Duration::from_secs(30)).send().await {
        Ok(r) => {
            if !r.status().is_success() {
                probe.error = Some(format!("wake VM gagal (HTTP {})", r.status().as_u16()));
                return probe;
            }
        }
        Err(e) => {
            probe.error = Some(format!("gagal membangunkan VM muse.ai: {e}"));
            return probe;
        }
    }
    // Verifikasi ulang setelah wake.
    let recheck = probe_once(client, session_url, cookie_header).await;
    probe.wake_ok = recheck.vm_state.as_deref() == Some("RUNNING");
    probe.vm_state = recheck.vm_state;
    probe.vm_id = recheck.vm_id;
    probe.status = recheck.status;
    probe.rotation_noted = probe.rotation_noted || recheck.rotation_noted;
    probe.set_cookies.extend(recheck.set_cookies);
    probe.error = recheck.error;
    probe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_dibutuhkan_bila_vm_state_tidak_diketahui() {
        // D3a — muse2api wake kecuali DISABLED, termasuk vm_state None.
        assert!(needs_wake(Some("vm-1"), None));
        assert!(needs_wake(Some("vm-1"), Some("UNKNOWN")));
        assert!(needs_wake(Some("vm-1"), Some("STOPPED")));
        // muse2api juga wake saat RUNNING (wake idempotent + verifikasi
        // ulang) — samakan, jangan mengira RUNNING = tidak butuh wake.
        assert!(needs_wake(Some("vm-1"), Some("RUNNING")));
        // DISABLED saja yang dilewati; tanpa vm_id tidak ada yang
        // dibangunkan.
        assert!(!needs_wake(Some("vm-1"), Some("DISABLED")));
        assert!(!needs_wake(None, None));
        assert!(!needs_wake(None, Some("STOPPED")));
        assert!(!needs_wake(Some(""), Some("STOPPED")));
    }
}
