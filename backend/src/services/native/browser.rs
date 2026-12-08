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

/// Ambil id thread dari URL halaman muse.ai (D14): segmen sesudah
/// `/thread/`. `/thread/new` (thread belum terbentuk) -> None.
/// Parsing string sederhana — tanpa crate url (URL di sini selalu
/// bentuk `https://muse.ai/thread/<uuid>` atau URL mock setara).
pub fn thread_id_from_url(url: &str) -> Option<String> {
    let after_scheme = url.split("://").nth(1).unwrap_or(url);
    let path = after_scheme.split(['?', '#']).next().unwrap_or(after_scheme);
    let mut segments = path.split('/').filter(|s| !s.is_empty());
    for seg in segments.by_ref() {
        if seg == "thread" {
            return match segments.next() {
                Some(id) if !id.is_empty() && id != "new" => Some(id.to_string()),
                _ => None,
            };
        }
    }
    None
}

/// Bangun URL thread dari URL dasar chat (D14): `MUSE_CHAT_URL`
/// default-nya `https://muse.ai/thread/new` (atau URL mock setara) —
/// ganti ekor `/thread/new` dengan `/thread/<id>`. Bila dasar tidak
/// berakhiran `/thread/new`, tempel `/thread/<id>` di ujungnya.
pub fn thread_url_for(base_chat_url: &str, thread_id: &str) -> String {
    let base = base_chat_url.trim_end_matches('/');
    match base.strip_suffix("/thread/new") {
        Some(origin) => format!("{origin}/thread/{thread_id}"),
        None => format!("{base}/thread/{thread_id}"),
    }
}

/// Event yang dikirim browser ke client selama polling: delta teks atau
/// error di tengah stream (SSE error — lihat §1.7 desain).
#[derive(Debug, Clone)]
pub enum BrowserEvent {
    Delta(String),
    Error { error_type: String, message: String },
    /// Browser mendarat di thread muse.ai (D14): id thread dari URL
    /// hasil navigasi/reload. Dikirim SEGERA sesudah navigasi, supaya
    /// client bisa mengunci id thread ke conversation SEBELUM stream
    /// selesai — pesan berikutnya yang datang selagi stream ini masih
    /// jalan tidak membuka thread baru lagi.
    ThreadResolved(String),
}

/// Satu gambar yang diunduh dari bubble jawaban asisten (D14).
#[derive(Debug, Clone)]
pub struct DownloadedImage {
    /// URL sumber di halaman (https/blob:/data:) — untuk dedupe + log.
    pub src: String,
    /// Nama file untuk tampilan/unduhan (disanitasi).
    pub filename: String,
    /// MIME hasil sniffing isi (bukan deklarasi server).
    pub mime: String,
    /// Isi file (sudah dibatasi ≤10 MB saat unduh).
    pub bytes: Vec<u8>,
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
    /// Id thread dari URL akhir halaman (D14). None bila halaman
    /// berakhir di /thread/new (thread belum terbentuk — mis. gagal
    /// kirim) atau navigasi tidak menghasilkan id.
    pub thread_id: Option<String>,
    /// Gambar balasan asisten yang berhasil diunduh (D14). Kosong bila
    /// `capture_images` false (/v1, uji chat) atau tidak ada gambar.
    pub images: Vec<DownloadedImage>,
}

/// Parameter satu percobaan chat browser (D14).
#[derive(Debug, Clone)]
pub struct BrowserChatRequest<'a> {
    /// Prompt untuk thread BARU (hasil fold_prompt — histori dilipat).
    pub prompt_new: &'a str,
    /// Prompt bila MELANJUTKAN thread tersimpan: turn user terakhir
    /// verbatim (tanpa lipat histori — thread sudah menyimpan histori,
    /// melipat lagi = model melihat histori dua kali, §1.5).
    /// None = tidak ada thread tersimpan (selalu thread baru).
    pub prompt_continue: Option<&'a str>,
    /// Id thread tersimpan conversation ini (None = belum ada).
    pub stored_thread_id: Option<&'a str>,
    /// URL awal navigasi: /thread/new, atau /thread/<id> tersimpan.
    pub page_url: &'a str,
    /// Tangkap + unduh gambar balasan. True hanya untuk /api/chat
    /// (ada conversation untuk dikaitkan); false untuk /v1 + uji chat.
    pub capture_images: bool,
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
/// D14: ikut kumpulkan `src` semua <img> di bubble itu (gambar balasan
/// asisten — dulu hanya teks yang dibaca, gambar hilang di perjalanan).
/// `img.src` (properti) selalu URL absolut — siap fetch ulang / dedupe.
const POLL_JS: &str = r#"() => {
  const scroller = document.querySelector('main') || document.scrollingElement;
  if (scroller) scroller.scrollTop = scroller.scrollHeight;
  const bubbles = Array.from(document.querySelectorAll('div[class*="hatch-chat-groupable-bubble"]'));
  let text = '';
  let images = [];
  for (const b of bubbles) {
    if (b.className.includes('hatch-agent-bubble-bg')) {
      const t = (b.innerText || '');
      if (t.trim()) {
        text = t;
        images = Array.from(b.querySelectorAll('img')).map(i => i.src).filter(s => s);
      }
    }
  }
  const stop = !!document.querySelector('[data-testid="hatch-composer-stop-button"]');
  const composer = !!document.querySelector('textarea');
  return { text, stop_visible: stop, has_composer: composer, images };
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
    /// src <img> di bubble asisten terakhir (D14). Default kosong —
    /// halaman lama/mock tanpa field ini tetap bisa diparse.
    #[serde(default)]
    images: Vec<String>,
}

/// Hasil fetch satu gambar di dalam halaman (D14).
#[derive(Debug, serde::Deserialize)]
struct DownloadResult {
    ok: bool,
    #[serde(default)]
    mime: String,
    /// Isi file sebagai base64 (None bila gagal / terlalu besar).
    #[serde(default)]
    b64: Option<String>,
}

/// JS unduh satu gambar DI DALAM halaman (D14): fetch dengan cookie
/// sesi halaman (`credentials: 'include'`) — request langsung dari
/// Rust tidak membawa cookie muse.ai. Berlaku untuk src https: dan
/// blob: (blob hanya bisa di-resolve halaman itu sendiri).
/// `evaluate` chromiumoxide menunggu promise (awaitPromise default
/// true), jadi IIFE async ini mengembalikan objek hasil, bukan Promise.
fn download_image_js(src: &str) -> String {
    let lit = serde_json::to_string(src).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(async () => {{
  const src = {lit};
  try {{
    const res = await fetch(src, {{ credentials: 'include' }});
    if (!res.ok) return {{ ok: false }};
    const buf = await res.arrayBuffer();
    const bytes = new Uint8Array(buf);
    let bin = '';
    const CH = 0x8000;
    for (let i = 0; i < bytes.length; i += CH) {{
      bin += String.fromCharCode.apply(null, bytes.subarray(i, i + CH));
    }}
    return {{ ok: true, mime: res.headers.get('content-type') || '', b64: btoa(bin) }};
  }} catch (e) {{ return {{ ok: false }}; }}
}})()"#
    )
}

/// Parse URL data: (`data:<mime>;base64,<data>`) langsung di Rust —
/// tidak perlu fetch. Hanya base64 (gambar data: praktis selalu
/// base64); bentuk lain -> None (di-skip, bukan gagal).
fn parse_data_url(src: &str) -> Option<(String, Vec<u8>)> {
    let rest = src.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    if !meta.contains(";base64") {
        return None;
    }
    let mime = meta.split(';').next().unwrap_or("").to_string();
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some((mime, bytes))
}

/// Ekstensi file dari MIME gambar (untuk nama file simpanan).
fn image_ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/avif" => "avif",
        _ => "png",
    }
}

/// Nama file simpanan dari src + MIME (D14): pakai basename path URL
/// bila berujung ekstensi gambar yang dikenal, kalau tidak
/// `gambar.<ext-dari-mime>`. Selalu disanitasi (tanpa traversal).
fn image_filename(src: &str, mime: &str) -> String {
    let ext = image_ext_for_mime(mime);
    let path = src.split(['?', '#']).next().unwrap_or(src);
    let base = path.rsplit('/').next().unwrap_or("");
    let known = ["jpg", "jpeg", "png", "gif", "webp", "bmp", "avif"];
    if let Some((stem, e)) = base.rsplit_once('.') {
        if known.contains(&e.to_ascii_lowercase().as_str()) && !stem.is_empty() {
            let name = crate::services::uploads::sanitize_filename(base);
            if name != "file" {
                return name;
            }
        }
    }
    format!("gambar.{ext}")
}

/// Unduh daftar src gambar (sudah dedupe + dibatasi pemanggil).
/// Kegagalan satu gambar TIDAK menggagalkan chat: di-skip + dicatat
/// log (gambar yang gagal unduh — mis. CDN tanpa header CORS sehingga
/// fetch in-page ditolak — memang tidak bisa dipaksa dari sisi kita).
/// Yang oversize (>10 MB, batas image) juga di-skip.
async fn download_images(page: &Page, srcs: &[String]) -> Vec<DownloadedImage> {
    let mut out: Vec<DownloadedImage> = Vec::new();
    for src in srcs {
        // data: -> parse langsung; sisanya (https/blob:) -> fetch in-page.
        let (mime_declared, bytes) = if let Some((m, b)) = parse_data_url(src) {
            (m, b)
        } else {
            let js = download_image_js(src);
            let res = page
                .evaluate(js)
                .await
                .map(|r| r.into_value::<DownloadResult>().ok())
                .ok()
                .flatten();
            let Some(res) = res.filter(|r| r.ok) else {
                tracing::warn!("gambar balasan gagal diunduh (di-skip): {src}");
                continue;
            };
            let Some(b64) = res.b64 else {
                tracing::warn!("gambar balasan tanpa isi (di-skip): {src}");
                continue;
            };
            use base64::Engine;
            match base64::engine::general_purpose::STANDARD.decode(&b64) {
                Ok(b) => (res.mime, b),
                Err(_) => {
                    tracing::warn!("gambar balasan base64 rusak (di-skip): {src}");
                    continue;
                }
            }
        };
        if bytes.len() as u64 > crate::services::uploads::MAX_IMAGE_BYTES {
            tracing::warn!(
                "gambar balasan oversize {} byte > 10 MB (di-skip): {src}",
                bytes.len()
            );
            continue;
        }
        // MIME final dari ISI (magic bytes), bukan deklarasi — sama
        // seperti upload user. Bukan gambar -> skip.
        let Some(sniffed) = crate::services::uploads::sniff_mime(&bytes) else {
            tracing::warn!("gambar balasan tipe tak dikenal (di-skip): {src}");
            continue;
        };
        if !sniffed.starts_with("image/") {
            tracing::warn!("gambar balasan bukan image/* ({sniffed}) (di-skip): {src}");
            continue;
        }
        let _ = mime_declared;
        out.push(DownloadedImage {
            src: src.clone(),
            filename: image_filename(src, sniffed),
            mime: sniffed.to_string(),
            bytes,
        });
    }
    out
}

/// Id thread dari URL halaman saat ini (D14). Dipakai sesudah
/// navigasi (thread lanjutan), sesudah kirim (thread baru mendapat id),
/// dan saat Done/Timeout/Kuota (thread mungkin sudah terbentuk walau
/// jawaban tidak selesai — request berikutnya harus melanjutkannya).
async fn current_thread_id(page: &Page) -> Option<String> {
    let url: String = page
        .evaluate("window.location.href")
        .await
        .map(|r| r.into_value::<String>().unwrap_or_default())
        .unwrap_or_default();
    thread_id_from_url(&url)
}

/// Akhiri percobaan dengan Done (D14): baca id thread akhir + unduh
/// gambar balasan bila diminta. HARUS dipanggil SEBELUM page.close()
/// (butuh halaman hidup untuk location + fetch gambar).
async fn finish_done(
    page: &Page,
    full_text: String,
    first_token_ms: Option<u64>,
    capture_images: bool,
    seen_images: &[String],
) -> BrowserChatResult {
    let thread_id = current_thread_id(page).await;
    // Dedupe (src sama muncul di banyak poll) + maks 5 gambar per
    // balasan (sama dengan batas lampiran/pesan).
    let mut unique: Vec<String> = Vec::new();
    for src in seen_images {
        if !unique.contains(src) {
            unique.push(src.clone());
        }
        if unique.len() >= crate::services::uploads::MAX_ATTACHMENTS_PER_MESSAGE {
            break;
        }
    }
    let images = if capture_images && !unique.is_empty() {
        download_images(page, &unique).await
    } else {
        Vec::new()
    };
    BrowserChatResult {
        full_text,
        first_token_ms,
        outcome: BrowserOutcome::Done,
        thread_id,
        images,
    }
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
/// `req.page_url`: URL thread baru (default https://muse.ai/thread/new;
/// di-override ke mock lokal saat tes) atau /thread/<id> tersimpan (D14).
/// Prompt efektif diputuskan SESUDAH navigasi: bila browser mendarat di
/// thread tersimpan -> prompt_continue (verbatim); bila tidak -> prompt
/// baru (fold) — lihat run_attempt.
pub async fn run_browser_chat(
    cfg: &Config,
    cookie_header: &str,
    req: &BrowserChatRequest<'_>,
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

    let result = run_attempt(&mut browser, cookie_header, req, &tx, started, first_token_deadline, chat_deadline).await;

    // Tutup browser (best-effort) + bersihkan profil temp.
    let _ = browser.close().await;
    let _ = std::fs::remove_dir_all(&profile_dir);
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_attempt(
    browser: &mut Browser,
    cookie_header: &str,
    req: &BrowserChatRequest<'_>,
    tx: &mpsc::Sender<BrowserEvent>,
    started: Instant,
    first_token_deadline: Duration,
    chat_deadline: Duration,
) -> Result<BrowserChatResult, UpstreamError> {
    let page_url = req.page_url;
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
            thread_id: None,
            images: Vec::new(),
        });
    }

    // 3b. Resolusi thread (D14): baca URL hasil navigasi/reload.
    // Thread tersimpan yang hilang (dihapus upstream) me-redirect ke
    // /thread/new — id di URL akhir itulah kebenarannya, bukan yang
    // diminta. Bila mendarat di thread tersimpan -> lanjutkan thread
    // itu (prompt verbatim, tanpa lipat histori); bila tidak -> thread
    // baru (prompt lipatan). Id dilaporkan segera lewat event supaya
    // client menguncinya ke conversation sebelum stream selesai.
    let resolved_thread_id = current_thread_id(&page).await;
    if let Some(tid) = &resolved_thread_id {
        let _ = tx
            .send(BrowserEvent::ThreadResolved(tid.clone()))
            .await;
    }
    let continuing = match (req.stored_thread_id, &resolved_thread_id) {
        (Some(stored), Some(resolved)) => stored == resolved,
        _ => false,
    };
    let prompt = if continuing {
        req.prompt_continue.unwrap_or(req.prompt_new)
    } else {
        req.prompt_new
    };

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
    // src <img> bubble asisten yang pernah terlihat (D14): gabungan
    // antar poll (virtual list bisa me-render ulang bubble) — dedupe
    // + unduh baru terjadi saat Done.
    let mut seen_images: Vec<String> = Vec::new();

    loop {
        if started.elapsed() > chat_deadline {
            let thread_id = current_thread_id(&page).await;
            let _ = page.close().await;
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::Timeout,
                thread_id,
                images: Vec::new(),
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
        // Kumpulkan src gambar bubble (D14) — gabungan antar poll.
        for src in state.images {
            if !seen_images.contains(&src) {
                seen_images.push(src);
            }
        }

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
            let thread_id = current_thread_id(&page).await;
            let _ = page.close().await;
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::Timeout,
                thread_id,
                images: Vec::new(),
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
                // Client menutup koneksi — berhenti, simpan yang sudah ada
                // (termasuk gambar + id thread — route mungkin tetap
                // menyimpan jawaban parsial ini).
                let result = finish_done(
                    &page,
                    full_text,
                    first_token_ms,
                    req.capture_images,
                    &seen_images,
                )
                .await;
                let _ = page.close().await;
                return Ok(result);
            }
        }

        // Deteksi kuota dari teks balasan (§1.4).
        if is_quota_text(&text) {
            let thread_id = current_thread_id(&page).await;
            let _ = page.close().await;
            if !yielded_any {
                return Ok(BrowserChatResult {
                    full_text,
                    first_token_ms,
                    outcome: BrowserOutcome::QuotaBeforeYield,
                    thread_id,
                    images: Vec::new(),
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
                thread_id,
                images: Vec::new(),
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
            let result = finish_done(
                &page,
                full_text,
                first_token_ms,
                req.capture_images,
                &seen_images,
            )
            .await;
            let _ = page.close().await;
            return Ok(result);
        }
        // Belum ada token tapi tombol Stop sudah hilang + teks stabil:
        // jawaban kosong / langsung selesai. Gambar saja (tanpa teks)
        // tetap mungkin — finish_done tetap mengunduhnya.
        if done && first_token_ms.is_none() {
            let result = finish_done(
                &page,
                full_text,
                first_token_ms,
                req.capture_images,
                &seen_images,
            )
            .await;
            let _ = page.close().await;
            return Ok(result);
        }

        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_id_dari_url() {
        assert_eq!(
            thread_id_from_url("https://muse.ai/thread/a10fce69-15f9-4cc6-8611-5756bd2c1d7d"),
            Some("a10fce69-15f9-4cc6-8611-5756bd2c1d7d".to_string())
        );
        assert_eq!(
            thread_id_from_url("https://muse.ai/thread/abc123?x=1#frag"),
            Some("abc123".to_string())
        );
        // /thread/new = belum ada thread.
        assert_eq!(thread_id_from_url("https://muse.ai/thread/new"), None);
        assert_eq!(thread_id_from_url("https://muse.ai/thread/"), None);
        assert_eq!(thread_id_from_url("https://muse.ai/"), None);
        // URL mock lokal.
        assert_eq!(
            thread_id_from_url("http://127.0.0.1:1234/thread/mock-thread-1"),
            Some("mock-thread-1".to_string())
        );
    }

    #[test]
    fn thread_url_dari_base() {
        assert_eq!(
            thread_url_for("https://muse.ai/thread/new", "abc-1"),
            "https://muse.ai/thread/abc-1"
        );
        assert_eq!(
            thread_url_for("http://127.0.0.1:1234/thread/new", "mock-thread-1"),
            "http://127.0.0.1:1234/thread/mock-thread-1"
        );
        // Dasar tanpa ekor /thread/new.
        assert_eq!(
            thread_url_for("https://muse.ai", "abc-1"),
            "https://muse.ai/thread/abc-1"
        );
        assert_eq!(
            thread_url_for("https://muse.ai/thread/new/", "abc-1"),
            "https://muse.ai/thread/abc-1"
        );
    }

    #[test]
    fn data_url_diparse() {
        let (mime, bytes) = parse_data_url("data:image/png;base64,iVBORw0KGgo=").unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(bytes, vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
        assert!(parse_data_url("data:image/png,hello").is_none());
        assert!(parse_data_url("https://x/y.png").is_none());
    }

    #[test]
    fn nama_file_gambar() {
        assert_eq!(
            image_filename("https://cdn.x/kucing-2d.png", "image/png"),
            "kucing-2d.png"
        );
        assert_eq!(
            image_filename("https://cdn.x/thumb?id=9", "image/jpeg"),
            "gambar.jpg"
        );
        assert_eq!(
            image_filename("blob:https://muse.ai/abc-123", "image/webp"),
            "gambar.webp"
        );
        // Traversal di basename dibersihkan.
        assert_eq!(
            image_filename("https://cdn.x/../../etc/passwd.png", "image/png"),
            "passwd.png"
        );
    }
}
