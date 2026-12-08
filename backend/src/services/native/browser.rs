// Otomasi browser muse.ai lewat CDP (Modul 10 Fase 2, §1.4/§9.2 desain).
// Satu browser Chromium headless PER REQUEST (bukan satu browser bersama:
// cookie adalah milik per-profile browser, jadi satu browser bersama
// akan mencampur cookie antar user; browser per request memberi isolasi
// penuh — biayanya ~1 dtk startup, masih jauh di bawah deadline token
// pertama 40 dtk; optimasi "satu browser per cookie" ditunda ke fase
// lanjut).
//
// Alur per percobaan (satu cookie):
//   1. launch Chromium headless (path dari NATIVE_CHROMIUM_PATH atau
//      auto-detect) + user-data-dir temp unik
//   2. buka /thread/new (atau URL mock saat tes), injeksi cookie
//      (Network.setCookie untuk .muse.ai + muse.ai, secure, path /,
//      expiry +7 hari bila tidak diketahui — meniru muse2api),
//      reload supaya halaman termuat dengan sesi itu
//   3. cek ada composer (textarea) — bila tidak ada, sesi mati
//   4. isi prompt lewat React setter + event input/change (cara muse2api),
//      fallback ketik langsung (type_str)
//   5. klik Send (data-testid hatch-composer-send-button), fallback
//      klik via JS, fallback tombol Enter
//   6. polling bubble tiap 60 ms: delta = sufiks baru teks bubble
//      asisten terakhir; selesai bila tombol Stop hilang + 3 poll tanpa
//      teks baru, atau teks stabil >= 80 poll
//   7. deteksi error dari teks/DOM: kuota (regex §1.4), stuck/timeout
//
// KEAMANAN: nilai cookie TIDAK PERNAH ditulis ke log — yang dicatat
// hanya nama cookie yang diinjeksikan, status HTTP, dan potongan pesan
// error (tanpa header). Header cookie hanya hidup di memori selama
// percobaan ini.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::network::CookieParam;
use chromiumoxide::cdp::browser_protocol::network::TimeSinceEpoch;
use chromiumoxide::Page;
use futures_util::StreamExt as _;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::services::upstream::UpstreamError;

/// Selector DOM muse.ai (temuan riset §1.4 — rapuh terhadap perubahan UI).
pub const SEND_BUTTON_SELECTOR: &str = "[data-testid=\"hatch-composer-send-button\"]";
pub const COMPOSER_SELECTOR: &str = "textarea";
// Selector tombol Stop + bubble asisten dipakai di dalam POLL_JS
// (string inline) — bukan sebagai konstanta terpisah.

/// Regex kuota upstream (§1.4) sebagai pencocokan substring — tanpa crate
/// regex (cukup untuk pola tetap ini).
const QUOTA_MARKERS: &[&str] = &[
    "额度不足",
    "积分不足",
    "out of credits",
    "达到上限",
    "token limit",
];

/// Teks yang menandakan generation stuck (§1.4).
const STUCK_MARKERS: &[&str] = &["still sending", "delivery not confirmed", "connecting..."];

/// Apakah teks balasan menandakan kuota akun upstream habis.
pub fn is_quota_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    QUOTA_MARKERS.iter().any(|m| {
        if m.chars().all(|c| c.is_ascii()) {
            lower.contains(m)
        } else {
            text.contains(m)
        }
    })
}

/// Apakah teks menandakan generation stuck.
pub fn is_stuck_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    STUCK_MARKERS.iter().any(|m| lower.contains(m))
}

/// Event yang dikirim browser ke client selama polling: delta teks atau
/// error di tengah stream (SSE error — lihat §1.7 desain).
#[derive(Debug, Clone)]
pub enum BrowserEvent {
    Delta(String),
    Error { error_type: String, message: String },
}

/// Hasil satu percobaan browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserOutcome {
    /// Jawaban selesai (tombol Stop hilang / teks stabil).
    Done,
    /// Teks kuota terdeteksi SEBELUM ada delta yang di-yield — pemanggil
    /// boleh fallback ke slot berikutnya tanpa menggandakan jawaban.
    QuotaBeforeYield,
    /// Kuota terdeteksi SETELAH delta di-yield — SSE error sudah dikirim,
    /// jangan retry (request berikutnya memakai slot baru).
    QuotaMidStream,
    /// Sesi mati (tidak ada composer sesudah reload / login wall).
    SessionDead,
    /// Token pertama tidak datang dalam batas waktu, atau chat melewati
    /// timeout absolut.
    Timeout,
}

#[derive(Debug)]
pub struct BrowserChatResult {
    pub full_text: String,
    pub first_token_ms: Option<u64>,
    pub outcome: BrowserOutcome,
}

/// Pecah string header Cookie utuh menjadi pasangan (nama, nilai).
/// Nilai diambil verbatim (apa adanya, termasuk '=' di dalamnya) —
/// JANGAN di-decode: nilai yang tersimpan memang bentuk yang dikirim
/// browser (mis. %3A adalah bagian dari nilai itu sendiri).
pub fn split_cookie_header(header: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for seg in header.split(';') {
        let seg = seg.trim();
        if seg.is_empty() {
            continue;
        }
        let Some(eq) = seg.find('=') else {
            continue;
        };
        let name = seg[..eq].trim().to_string();
        let value = seg[eq + 1..].trim().to_string();
        if !name.is_empty() && !value.is_empty() {
            out.push((name, value));
        }
    }
    out
}

/// Cari executable Chromium: NATIVE_CHROMIUM_PATH dulu, lalu path umum
/// Linux, lalu cache Playwright (dipakai dev lokal).
pub fn detect_chromium_path(explicit: Option<&str>) -> Option<String> {
    if let Some(p) = explicit.filter(|s| !s.trim().is_empty()) {
        let path = PathBuf::from(p);
        if path.exists() {
            return Some(p.to_string());
        }
    }
    for cand in [
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/opt/google/chrome/chrome",
    ] {
        if PathBuf::from(cand).exists() {
            return Some(cand.to_string());
        }
    }
    // Cache Playwright: ~/.cache/ms-playwright/chromium-*/chrome-linux*/chrome
    // dan chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell.
    let home = std::env::var("HOME").ok()?;
    let base = PathBuf::from(home).join(".cache/ms-playwright");
    let Ok(entries) = std::fs::read_dir(&base) else {
        return None;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    for name in names {
        if let Some(dir) = name.strip_prefix("chromium-") {
            let _ = dir;
            let dir_path = base.join(&name);
            if let Ok(subs) = std::fs::read_dir(&dir_path) {
                for sub in subs.flatten() {
                    let chrome = sub.path().join("chrome");
                    if chrome.exists() {
                        return Some(chrome.to_string_lossy().to_string());
                    }
                }
            }
        }
        if name.starts_with("chromium_headless_shell-") {
            let shell = base
                .join(&name)
                .join("chrome-headless-shell-linux64")
                .join("chrome-headless-shell");
            if shell.exists() {
                return Some(shell.to_string_lossy().to_string());
            }
        }
    }
    None
}

/// Domain untuk injeksi cookie dari URL halaman. Produksi (muse.ai):
/// .muse.ai + muse.ai (meniru muse2api). URL lain (mock lokal saat tes):
/// host halaman itu sendiri, supaya mock bisa membaca document.cookie.
fn cookie_domains_for(page_url: &str) -> Vec<String> {
    if page_url.contains("muse.ai") {
        return vec![".muse.ai".to_string(), "muse.ai".to_string()];
    }
    // Host dari URL generik: buang skema, ambil sampai '/' atau ':'.
    let after_scheme = page_url.split("://").nth(1).unwrap_or(page_url);
    let host = after_scheme
        .split(['/', ':', '?', '#'])
        .next()
        .unwrap_or("");
    if host.is_empty() {
        Vec::new()
    } else {
        vec![host.to_string()]
    }
}

/// JS polling bubble (§1.4): scroll ke bawah (virtual list), baca bubble
/// asisten terakhir yang tidak kosong + status tombol Stop + ada composer.
const POLL_JS: &str = r#"() => {
  const scroller = document.querySelector('main') || document.scrollingElement;
  if (scroller) scroller.scrollTop = scroller.scrollHeight;
  const bubbles = Array.from(document.querySelectorAll('div[class*="hatch-chat-groupable-bubble"]'));
  let text = '';
  for (const b of bubbles) {
    if (b.className.includes('hatch-agent-bubble-bg')) {
      const t = (b.innerText || '');
      if (t.trim()) text = t;
    }
  }
  const stop = !!document.querySelector('[data-testid="hatch-composer-stop-button"]');
  const composer = !!document.querySelector('textarea');
  return { text, stop_visible: stop, has_composer: composer };
}"#;

/// JS isi prompt lewat React setter (cara muse2api — input React tidak
/// merespons penugasan .value biasa). Prompt disisipkan sebagai literal
/// string JSON (aman dari injeksi).
fn set_prompt_js(prompt: &str) -> String {
    let lit = serde_json::to_string(prompt).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"() => {{
  const prompt = {lit};
  const ta = document.querySelector('textarea');
  if (!ta) return false;
  const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
  setter.call(ta, prompt);
  ta.dispatchEvent(new Event('input', {{ bubbles: true }}));
  ta.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return true;
}}"#
    )
}

/// JS fallback klik Send (bila CDP click tidak menemukan tombol).
const CLICK_SEND_JS: &str = r#"() => {
  const btn = document.querySelector('[data-testid="hatch-composer-send-button"]');
  if (!btn) return false;
  btn.click();
  return true;
}"#;

/// JS fallback tekan Enter di composer.
const PRESS_ENTER_JS: &str = r#"() => {
  const ta = document.querySelector('textarea');
  if (!ta) return false;
  ta.focus();
  ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
  return true;
}"#;

#[derive(Debug, serde::Deserialize)]
struct PollState {
    text: String,
    stop_visible: bool,
    #[allow(dead_code)]
    has_composer: bool,
}

/// Tunggu document.readyState == "complete" (maks `timeout`).
async fn wait_ready(page: &Page, timeout: Duration) -> Result<(), UpstreamError> {
    let start = Instant::now();
    loop {
        let state = page
            .evaluate("document.readyState")
            .await
            .map(|r| r.into_value::<String>().unwrap_or_default())
            .unwrap_or_default();
        if state == "complete" {
            return Ok(());
        }
        if start.elapsed() > timeout {
            return Err(UpstreamError::Browser(
                "halaman muse.ai tidak selesai dimuat (timeout)".to_string(),
            ));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Satu percobaan chat penuh di browser: launch -> navigasi -> injeksi
/// cookie -> reload -> isi prompt -> kirim -> polling delta.
/// `tx` menerima BrowserEvent::Delta selama polling. Browser ditutup
/// sebelum fungsi kembali (apa pun hasilnya).
/// `page_url`: URL thread baru (default https://muse.ai/thread/new;
/// di-override ke mock lokal saat tes).
pub async fn run_browser_chat(
    cfg: &Config,
    cookie_header: &str,
    prompt: &str,
    page_url: &str,
    tx: mpsc::Sender<BrowserEvent>,
) -> Result<BrowserChatResult, UpstreamError> {
    let chrome = detect_chromium_path(cfg.native_chromium_path.as_deref()).ok_or_else(|| {
        UpstreamError::Browser(
            "Chromium tidak ditemukan — isi NATIVE_CHROMIUM_PATH atau pasang Google Chrome \
             (installer: deploy/install-vps.sh)"
                .to_string(),
        )
    })?;
    let started = Instant::now();
    let first_token_deadline = Duration::from_secs(cfg.native_first_token_timeout_secs);
    let chat_deadline = Duration::from_secs(cfg.native_chat_timeout_secs);

    // User-data-dir temp unik per request (hindari bentrok profil).
    let profile_dir = std::env::temp_dir()
        .join(format!("aisenpai-chrome-{}", uuid::Uuid::new_v4()));
    let browser_config = BrowserConfig::builder()
        .chrome_executable(chrome)
        .no_sandbox()
        .window_size(1440, 2400)
        .launch_timeout(Duration::from_secs(30))
        .user_data_dir(&profile_dir)
        .build()
        .map_err(|e| UpstreamError::Browser(format!("gagal menyiapkan Chromium: {e}")))?;

    let (mut browser, mut handler) = tokio::time::timeout(
        Duration::from_secs(35),
        Browser::launch(browser_config),
    )
    .await
    .map_err(|_| UpstreamError::Browser("launch Chromium timeout (35 dtk)".to_string()))?
    .map_err(|e| UpstreamError::Browser(format!("gagal menjalankan Chromium: {e}")))?;
    // Handler CDP harus terus dibaca (bila tidak, channel internal penuh
    // dan browser menggantung) — jalankan di task latar.
    tokio::spawn(async move {
        while handler.next().await.is_some() {}
    });

    let result = run_attempt(&mut browser, cookie_header, prompt, page_url, &tx, started, first_token_deadline, chat_deadline).await;

    // Tutup browser (best-effort) + bersihkan profil temp.
    let _ = browser.close().await;
    let _ = std::fs::remove_dir_all(&profile_dir);
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_attempt(
    browser: &mut Browser,
    cookie_header: &str,
    prompt: &str,
    page_url: &str,
    tx: &mpsc::Sender<BrowserEvent>,
    started: Instant,
    first_token_deadline: Duration,
    chat_deadline: Duration,
) -> Result<BrowserChatResult, UpstreamError> {
    let page = browser
        .new_page(page_url)
        .await
        .map_err(|e| UpstreamError::Browser(format!("gagal membuka halaman: {e}")))?;
    wait_ready(&page, Duration::from_secs(30)).await?;

    // 1. Injeksi cookie (per nama, per domain). Kegagalan satu cookie
    //    tidak menggagalkan percobaan — dicatat sebagai warning (di mock
    //    lokal, domain muse.ai memang tidak bisa di-set).
    let pairs = split_cookie_header(cookie_header);
    let domains = cookie_domains_for(page_url);
    let expiry = TimeSinceEpoch::new(
        (chrono::Utc::now() + chrono::Duration::days(7)).timestamp() as f64,
    );
    let mut injected = 0usize;
    let mut params: Vec<CookieParam> = Vec::new();
    for (name, value) in &pairs {
        for domain in &domains {
            let mut p = CookieParam::new(name.clone(), value.clone());
            p.domain = Some(domain.clone());
            p.path = Some("/".to_string());
            p.secure = Some(true);
            p.expires = Some(expiry.clone());
            params.push(p);
        }
    }
    if !params.is_empty() {
        match page.set_cookies(params).await {
            Ok(_) => injected = pairs.len(),
            Err(e) => {
                tracing::warn!("injeksi cookie ke browser gagal (sebagian): {e}");
            }
        }
    }
    tracing::debug!("cookie diinjeksikan ke browser: {injected} nama");

    // 2. Reload supaya halaman termuat dengan sesi itu.
    page.reload().await
        .map_err(|e| UpstreamError::Browser(format!("gagal reload halaman: {e}")))?;
    wait_ready(&page, Duration::from_secs(30)).await?;

    // 3. Composer harus ada — bila tidak, sesi mati (login wall).
    let has_composer = page
        .evaluate("!!document.querySelector('textarea')")
        .await
        .map(|r| r.into_value::<bool>().unwrap_or(false))
        .unwrap_or(false);
    if !has_composer {
        let _ = page.close().await;
        return Ok(BrowserChatResult {
            full_text: String::new(),
            first_token_ms: None,
            outcome: BrowserOutcome::SessionDead,
        });
    }

    // 4. Isi prompt (React setter; fallback type_str).
    let set_ok = page
        .evaluate(set_prompt_js(prompt))
        .await
        .map(|r| r.into_value::<bool>().unwrap_or(false))
        .unwrap_or(false);
    if !set_ok {
        let el = page
            .find_element(COMPOSER_SELECTOR)
            .await
            .map_err(|e| UpstreamError::Browser(format!("composer tidak ditemukan: {e}")))?;
        el.click()
            .await
            .map_err(|e| UpstreamError::Browser(format!("gagal fokus composer: {e}")))?;
        el.type_str(prompt)
            .await
            .map_err(|e| UpstreamError::Browser(format!("gagal mengetik prompt: {e}")))?;
    }

    // 5. Klik Send (CDP click; fallback JS click; fallback Enter).
    let mut sent = false;
    if let Ok(btn) = page.find_element(SEND_BUTTON_SELECTOR).await {
        if btn.click().await.is_ok() {
            sent = true;
        }
    }
    if !sent {
        sent = page
            .evaluate(CLICK_SEND_JS)
            .await
            .map(|r| r.into_value::<bool>().unwrap_or(false))
            .unwrap_or(false);
    }
    if !sent {
        sent = page
            .evaluate(PRESS_ENTER_JS)
            .await
            .map(|r| r.into_value::<bool>().unwrap_or(false))
            .unwrap_or(false);
    }
    if !sent {
        let _ = page.close().await;
        return Err(UpstreamError::Browser(
            "tombol Send tidak ditemukan (UI muse.ai mungkin berubah)".to_string(),
        ));
    }

    // 6. Polling bubble tiap 60 ms.
    let mut prev_text = String::new();
    let mut full_text = String::new();
    let mut first_token_ms: Option<u64> = None;
    let mut yielded_any = false;
    let mut unchanged_polls = 0u32;
    let mut last_len = 0usize;

    loop {
        if started.elapsed() > chat_deadline {
            let _ = page.close().await;
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::Timeout,
            });
        }
        let state: PollState = match page.evaluate_function(POLL_JS).await {
            Ok(r) => match r.into_value::<PollState>() {
                Ok(s) => s,
                Err(_) => {
                    let _ = page.close().await;
                    return Err(UpstreamError::Browser(
                        "gagal membaca bubble jawaban (UI muse.ai mungkin berubah)".to_string(),
                    ));
                }
            },
            Err(e) => {
                let _ = page.close().await;
                return Err(UpstreamError::Browser(format!("polling bubble gagal: {e}")));
            }
        };
        let text = state.text;

        // Token pertama?
        if first_token_ms.is_none() && !text.trim().is_empty() {
            first_token_ms = Some(started.elapsed().as_millis() as u64);
        }
        // Deadline token pertama (40 dtk): belum ada token sama sekali.
        // Teks "Still sending"/"Connecting..." menandakan stuck (§1.4) —
        // keduanya dipetakan ke Timeout (504) di sisi client.
        if first_token_ms.is_none() && started.elapsed() > first_token_deadline {
            if is_stuck_text(&text) {
                tracing::warn!("browser chat: token pertama tidak datang, teks stuck terdeteksi");
            }
            let _ = page.close().await;
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::Timeout,
            });
        }

        // Delta = sufiks baru; bila teks tidak melanjutkan teks lama
        // (bubble diganti), kirim teks baru utuh sebagai delta.
        let delta = if text.starts_with(&prev_text) {
            text[prev_text.len()..].to_string()
        } else if prev_text.is_empty() {
            text.clone()
        } else if text != prev_text {
            text.clone()
        } else {
            String::new()
        };
        if !delta.is_empty() {
            full_text.push_str(&delta);
            prev_text = text.clone();
            yielded_any = true;
            if tx.send(BrowserEvent::Delta(delta)).await.is_err() {
                // Client menutup koneksi — berhenti, simpan yang sudah ada.
                let _ = page.close().await;
                return Ok(BrowserChatResult {
                    full_text,
                    first_token_ms,
                    outcome: BrowserOutcome::Done,
                });
            }
        }

        // Deteksi kuota dari teks balasan (§1.4).
        if is_quota_text(&text) {
            let _ = page.close().await;
            if !yielded_any {
                return Ok(BrowserChatResult {
                    full_text,
                    first_token_ms,
                    outcome: BrowserOutcome::QuotaBeforeYield,
                });
            }
            let _ = tx
                .send(BrowserEvent::Error {
                    error_type: "quota_exceeded".to_string(),
                    message: "Kuota akun upstream habis.".to_string(),
                })
                .await;
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::QuotaMidStream,
            });
        }

        // Selesai? (§1.4 langkah 5)
        if text.len() == last_len {
            unchanged_polls += 1;
        } else {
            unchanged_polls = 0;
            last_len = text.len();
        }
        let done = (!state.stop_visible && unchanged_polls >= 3)
            || (state.stop_visible && unchanged_polls >= 80);
        if done && first_token_ms.is_some() {
            let _ = page.close().await;
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::Done,
            });
        }
        // Belum ada token tapi tombol Stop sudah hilang + teks stabil:
        // jawaban kosong / langsung selesai.
        if done && first_token_ms.is_none() {
            let _ = page.close().await;
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::Done,
            });
        }

        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}
