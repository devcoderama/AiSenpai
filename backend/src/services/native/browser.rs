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
//   3. tunggu hidrasi (D2, 60 dtk) lalu klasifikasikan body bila
//      tidak siap (D1): login wall -> sesi mati; "Connecting..." ->
//      PageNotReady (transien); sisanya -> Timeout. HANYA bukti
//      eksplisit yang boleh memvonis mati.
//   3a. verifikasi thread kosong (P2): chat baru yang halamannya
//      berisi bubble -> navigasi ulang ke /thread/new, tunggu kosong
//      ~10 dtk, bila tetap berisi -> PageNotReady (jangan kirim).
//      Q4: dialog overlay ditutup dulu (port muse2api reset_thread).
//   3b. resolusi thread (D14/P3): id pra-kirim yang bukan lanjutan
//      thread tersimpan TIDAK dikunci ke conversation.
//      Q2: jeda tenang 1200 ms sesudah ini — greeting yang render
//      telat memicu reset P2 sekali lagi sebelum prompt diisi.
//   4. fokus + klik nyata di composer, isi prompt lewat React setter
//      (cara muse2api), fallback Input.insertText (D7)
//   5. klik Send via resolver muse2api (tunggu siap s.d. 3 dtk),
//      fallback Ctrl+Enter lalu Enter via CDP nyata (D7/D8);
//      verifikasi kirim ~2 dtk sesudah klik: prompt masih di kotak ->
//      klik ulang sekali, lalu Timeout (P4)
//   6. polling bubble tiap 60 ms: delta = sufiks baru teks bubble
//      asisten terakhir; selesai bila tombol Stop hilang + 3 poll tanpa
//      teks baru, atau teks stabil >= 80 poll — HANYA sesudah token
//      pertama atau bubble baru (D5: tanpa itu, Done kosong = Timeout).
//      P1: teks yang sama dengan potret sebelum kirim (base_text)
//      tanpa bubble non-kosong baru = teks BASI — diabaikan (bukan
//      token pertama, bukan delta, bukan Done); 40 dtk tanpa teks baru
//      -> Timeout.
//      Q1: base dipotret GANDA sampai tenang (2 snapshot sama) —
//      greeting di jendela P2->kirim menjadi base (basi), bukan jawaban.
//      Q3: teks onboarding/greeting (<=300 karakter, pola nama
//      panggilan) TIDAK PERNAH menjadi token pertama/delta/Done.
//      Q4: bukti server — prompt harus muncul sebagai bubble user
//      dalam 8 dtk sesudah kirim, kalau tidak -> Timeout.
//      Q6: bila hanya onboarding yang muncul dalam budget token
//      pertama -> outcome Onboarding (bukan Timeout biasa).
//   7. deteksi error dari teks/DOM: kuota (regex §1.4), stuck/timeout
//   Q5: tiap langkah penentu dicatat ke log (thread yang didarati,
//      hasil P2/Q2, dialog, sidik base_text, metode kirim, token
//      pertama, onboarding, alasan Done/Timeout) — diagnosis dari
//      journalctl tanpa tebak-tebakan.
//
// KEAMANAN: nilai cookie TIDAK PERNAH ditulis ke log — yang dicatat
// hanya nama cookie yang diinjeksikan, status HTTP, dan potongan pesan
// error (tanpa header). Header cookie hanya hidup di memori selama
// percobaan ini.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, DispatchMouseEventParams,
    DispatchMouseEventType, InsertTextParams, MouseButton,
};
use chromiumoxide::cdp::browser_protocol::network::CookieParam;
use chromiumoxide::cdp::browser_protocol::network::TimeSinceEpoch;
use chromiumoxide::Page;
use futures_util::StreamExt as _;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::services::upstream::UpstreamError;

/// Selector DOM muse.ai (temuan riset §1.4 — rapuh terhadap perubahan UI).
/// D8: tombol kirim/stop TIDAK LAGI satu data-testid — resolver JS
/// `SEND_BUTTON_JS` + deteksi Stop di `POLL_JS` (port muse2api).
/// Selector tombol Stop + bubble asisten dipakai di dalam POLL_JS
/// (string inline) — bukan sebagai konstanta terpisah.

/// Regex kuota upstream (§1.4) sebagai pencocokan substring — tanpa crate
/// regex (cukup untuk pola tetap ini).
const QUOTA_MARKERS: &[&str] = &[
    "额度不足",
    "积分不足",
    "out of credits",
    "达到上限",
    "token limit",
];

/// Teks yang menandakan generation stuck (§1.4) — ditambah dua
/// frasa Mandarin dari muse2api (`Still sending|Delivery not
/// confirmed|正在发送|未确认送达`).
const STUCK_MARKERS: &[&str] = &[
    "still sending",
    "delivery not confirmed",
    "connecting...",
    "正在发送",
    "未确认送达",
];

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

/// Penanda login wall di teks body halaman (D1 — muse2api
/// `ensure_page`, regex `log in|sign in|create an account|登录|use
/// another account`, dicek pada body lowercase).
const LOGIN_WALL_MARKERS: &[&str] = &[
    "log in",
    "sign in",
    "create an account",
    "登录",
    "use another account",
];

/// Hasil klasifikasi kegagalan load halaman (D1 — meniru muse2api):
/// hanya LoginWall yang merupakan bukti sesi mati.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageLoadClass {
    /// Teks login wall ditemukan — sesi benar-benar logout/mati.
    LoginWall,
    /// Halaman masih "Connecting..." — transien, bukan bukti mati.
    NotReady,
    /// Tidak ada bukti apa pun — timeout load biasa.
    Timeout,
}

/// Klasifikasikan teks body (sudah lowercase, max 1200 karakter)
/// seperti muse2api `ensure_page`: "connecting..." dulu (transien),
/// lalu regex login-wall, sisanya timeout biasa. Urutan ini penting:
/// halaman yang masih connecting TIDAK BOLEH divonis mati walau
/// ada kata login di body-nya.
pub fn classify_page_body(body_lower: &str) -> PageLoadClass {
    if body_lower.contains("connecting...") {
        return PageLoadClass::NotReady;
    }
    if LOGIN_WALL_MARKERS.iter().any(|m| body_lower.contains(m)) {
        return PageLoadClass::LoginWall;
    }
    PageLoadClass::Timeout
}

/// Sidik teks untuk log (Q5): panjang + hash 32-bit — TIDAK PERNAH
/// teks utuh (isi bubble bisa memuat prompt user) dan TIDAK PERNAH
/// nilai cookie. Cukup untuk membedakan "bubble yang sama" di log
/// (mis. apakah Done mengembalikan teks base/greeting atau jawaban
/// segar) tanpa menulis isi chat ke journalctl.
pub fn text_sig(text: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    format!("len={} hash={:08x}", text.chars().count(), h.finish() & 0xffff_ffff)
}

/// Guard base_text (P1 — port muse2api `base_text`, engine.py:1630):
/// apakah teks poll ini adalah teks BASI, yaitu sama dengan potret
/// teks bubble terakhir SEBELUM kirim, tanpa ada bubble non-kosong
/// baru (cnt tidak naik)? Bila ya, poll ini BUKAN jawaban — diabaikan
/// sepenuhnya (bukan token pertama, bukan delta, bukan Done).
/// `base_text` kosong = thread kosong sebelum kirim, semua teks segar.
/// Perbandingan memakai `cnt` (bukan `total`, seperti muse2api
/// `cnt <= base_agent`): bubble baru yang masih kosong belum berisi
/// teks — teks terakhir non-empty tetap teks basi, dan total yang
/// naik saja tidak boleh membuat teks basi lolos.
pub fn is_stale_text(text: &str, base_text: &str, cnt: usize, base_cnt: usize) -> bool {
    !base_text.is_empty() && text == base_text && cnt <= base_cnt
}

/// Apakah deadline token pertama sudah lewat tanpa token apa pun
/// (P1: teks basi tidak pernah dihitung sebagai token, jadi deadline
/// ini yang mengubah "tidak ada jawaban baru" menjadi Timeout —
/// bukan Done berisi teks basi).
pub fn first_token_expired(has_token: bool, elapsed: Duration, deadline: Duration) -> bool {
    !has_token && elapsed > deadline
}

/// Pola teks greeting/onboarding akun upstream (Q3 — gejala bf7c859c:
/// "Kamu mau memanggilku apa? Kamu bisa mengubahnya kapan saja.
/// Scout Astro Muse"). Teks ini BUKAN jawaban atas prompt — ia adalah
/// pertanyaan nama panggilan dari akun yang onboarding-nya belum
/// selesai, atau greeting yang ke-render telat di thread baru.
/// Hanya cocok bila teks PENDEK (<= 300 karakter): jawaban asli yang
/// kebetulan diawali sapaan akan cepat melampaui batas itu dan tidak
/// ikut terfilter. Marker dipilih yang SPESIFIK (pertanyaan nama +
/// "bisa diubah kapan saja") — bukan "panggil aku"/"nama panggilan"
/// yang bisa muncul di jawaban asli ("Panggil aku Muse").
const ONBOARDING_MARKERS: &[&str] = &[
    "mau memanggilku apa",
    "kamu bisa mengubahnya kapan saja",
    "what should i call you",
    "what do you want to call me",
    "you can change it anytime",
    "我应该怎么称呼你",
    // Konfirmasi nama dari akun yang onboarding-nya belum selesai
    // (bukti Rams 20:07 WIB, chat 4a4c6325 pasca-wipe DB: "Siap, king.
    // Mulai sekarang aku panggil kamu king." — bubble BENERAN thread
    // onboarding, bukan jawaban fotosintesis; DB sudah 0, jadi ini
    // definitif dari halaman live). Sengaja frasa lengkap "mulai
    // sekarang aku panggil" — bukan "aku panggil kamu" saja, yang
    // bisa muncul di jawaban cerita/roleplay yang sah.
    "mulai sekarang aku panggil",
    "sekarang aku panggil kamu",
];

/// Marker layar onboarding STATIS (bukti Rams 19:56 WIB — teks halaman
/// onboarding "Hubungkan aplikasi Anda ... Mau mulai dengan menghubungkan
/// Gmail?..." dibaca poller sebagai balasan, 3x identik, padahal prompt
/// + balasan itu TIDAK ADA di riwayat akun upstream): frasa ini spesifik
/// halaman onboarding — cocok di panjang berapa pun, karena teks layar
/// onboarding bisa panjang (seluruh layar digabung jadi satu bubble)
/// dan jawaban asli hampir tidak pernah mengandung frasa tanya ini.
/// Sengaja TIDAK dimasukkan: "kelola kotak masuk" / "hubungkan gmail"
/// saja — terlalu generik, bisa muncul di jawaban how-to Gmail yang sah.
/// Risiko sisa: jawaban how-to "cara menghubungkan aplikasi" yang
/// mengandung frasa di atas ikut terfilter (kecil — frasa tanya ini
/// bukan cara model biasa menjelaskan langkah).
const ONBOARDING_MARKERS_ANY_LEN: &[&str] = &[
    "hubungkan aplikasi anda",
    "mau mulai dengan menghubungkan",
    "connect your apps",
    "start by connecting",
];

/// Apakah teks ini adalah greeting/onboarding (Q3)? Lihat
/// ONBOARDING_MARKERS + ONBOARDING_MARKERS_ANY_LEN — teks panjang
/// tidak pernah dihitung onboarding walau mengandung frasanya (jawaban
/// asli yang panjang), KECUALI bila mengandung marker layar onboarding
/// statis (teks halaman onboarding memang bisa panjang).
pub fn is_onboarding_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    // Layar onboarding statis: cocok di panjang berapa pun (Q3).
    if ONBOARDING_MARKERS_ANY_LEN
        .iter()
        .any(|m| lower.contains(m))
    {
        return true;
    }
    if text.chars().count() > 300 {
        return false;
    }
    ONBOARDING_MARKERS.iter().any(|m| {
        if m.chars().all(|c| c.is_ascii()) {
            lower.contains(m)
        } else {
            text.contains(m)
        }
    })
}

/// Done-gate (P1 + D5): selesai hanya bila ada token pertama ATAU
/// bubble baru, DAN poll terakhir bukan teks basi. Tanpa token/bubble
/// baru, "stabil" hanyalah halaman yang belum mulai; dengan teks basi,
/// "stabil" hanyalah bubble lama yang tidak berubah.
pub fn should_finish(
    has_first_token: bool,
    has_new_bubble: bool,
    stale: bool,
    stop_visible: bool,
    unchanged_polls: u32,
) -> bool {
    if stale || (!has_first_token && !has_new_bubble) {
        return false;
    }
    (!stop_visible && unchanged_polls >= 3) || (stop_visible && unchanged_polls >= 80)
}

/// Apakah chat baru wajib di-reset ke thread kosong (P2 — muse2api
/// `reset_thread`, engine.py:772-815)? Hanya untuk conversation
/// TANPA thread tersimpan yang halamannya berisi bubble: thread
/// lanjutan memang berisi bubble, jadi tidak di-reset.
pub fn needs_thread_reset(stored_thread_id: Option<&str>, total_bubbles: usize) -> bool {
    stored_thread_id.is_none() && total_bubbles > 0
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
    /// P3: `pre_send` = id sudah ada di URL SEBELUM prompt dikirim
    /// (browser mendarat di thread lama akun) — client TIDAK BOLEH
    /// menguncinya ke conversation baru; `pre_send: false` = id muncul
    /// SETELAH kirim (thread baru terbentuk — URL berubah dari
    /// /thread/new) — boleh dikunci.
    ThreadResolved { id: String, pre_send: bool },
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
    /// Halaman belum siap sesudah budget hidrasi habis (masih
    /// "Connecting..." / belum ter-hidrasi) — transien, BUKAN bukti
    /// sesi mati. Pemanggil (client.rs) memperlakukannya seperti
    /// Timeout: fallback ke cookie berikutnya TANPA menulis status
    /// dead ke DB (D1).
    PageNotReady,
    /// Token pertama tidak datang dalam batas waktu, atau chat melewati
    /// timeout absolut.
    Timeout,
    /// Hanya teks onboarding/greeting yang muncul dalam budget token
    /// pertama (Q6): akun upstream belum menyelesaikan onboarding
    /// "mau memanggilku apa", jadi pesan pertama dijawab pertanyaan
    /// nama — BUKAN jawaban atas prompt. Bukan Timeout biasa: client
    /// memetakannya ke error yang menyebut penyebabnya + boleh coba
    /// cookie berikutnya (akun lain mungkin tidak onboarding).
    Onboarding,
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

/// JS polling bubble (D6 — port `_POLL_CHAT_JS` muse2api,
/// engine.py:1573-1584): cari elemen scrollable TERBESAR (overflowY
/// auto/scroll, scrollHeight > clientHeight+100) dan scroll ke bawah
/// — virtual list muse.ai hanya me-render bubble bila container
/// dalamnya di-scroll, bukan `document.scrollingElement`. Scope
/// pencarian bubble: `main` / `[class*="chat-scroll"]` /
/// `[class*="hatch-chat-scroll"]`.
/// D14: ikut kumpulkan `src` semua <img> di bubble asisten terakhir
/// yang berisi teks (gambar balasan — dulu hanya teks yang dibaca,
/// gambar hilang di perjalanan). `img.src` (properti) selalu URL
/// absolut — siap fetch ulang / dedupe.
/// D7: ikut kembalikan `composer_len` (teks yang masih di kotak —
/// remedial kirim) dan `tail` (1200 karakter terakhir body — deteksi
/// stuck/kuota). D8: deteksi Stop multi-sinyal (data-testid ATAU
/// `button[aria-label*="Stop" i]` ATAU `aria-label*="停止"`).
const POLL_JS: &str = r#"() => {
  var els=[...document.querySelectorAll('*')].filter(function(e){
    var s=getComputedStyle(e);
    return (s.overflowY==='auto'||s.overflowY==='scroll')&&e.scrollHeight>e.clientHeight+100;});
  els.sort(function(a,b){return b.scrollHeight-a.scrollHeight;});
  if(els[0])els[0].scrollTop=els[0].scrollHeight;
  var scope=document.querySelector('main,[class*="chat-scroll"],[class*="hatch-chat-scroll"]')||document.body;
  var bs=[].slice.call(scope.querySelectorAll('div[class*="hatch-chat-groupable-bubble"]'))
    .filter(function(b){return /hatch-agent-bubble-bg/.test(b.className||'');});
  var nonEmpty=bs.filter(function(b){return ((b.innerText||'').trim().length)>0;});
  var txt=nonEmpty.length?(nonEmpty[nonEmpty.length-1].innerText||'').trim():'';
  var images=[];
  if (nonEmpty.length) {
    images = Array.from(nonEmpty[nonEmpty.length-1].querySelectorAll('img')).map(i => i.src).filter(s => s);
  }
  var stop=!!(document.querySelector('[data-testid="hatch-composer-stop-button"]')
    ||document.querySelector('button[aria-label*="Stop" i]')
    ||document.querySelector('button[aria-label*="停止"]'));
  var composer = !!document.querySelector('textarea');
  var composerLen = (document.querySelector('textarea')||{value:''}).value.length;
  var tail = document.body ? (document.body.innerText||'').slice(-1200) : '';
  var ubs=[].slice.call(scope.querySelectorAll('div[class*="chat-user-bubble"]'));
  var userLast=ubs.length?((ubs[ubs.length-1].innerText||'').trim().slice(0,400)):'';
  return { text: txt, cnt: nonEmpty.length, total: bs.length, stop_visible: stop, has_composer: composer, images: images, composer_len: composerLen, tail: tail, user_cnt: ubs.length, user_last: userLast };
}"#;

/// JS isi prompt lewat React setter (cara muse2api — input React tidak
/// merespons penugasan .value biasa). Mengembalikan panjang nilai
/// yang menempel (0 = tidak ada textarea / setter gagal) — muse2api
/// memakai panjang ini untuk memutuskan fallback `Input.insertText`.
/// Prompt disisipkan sebagai literal string JSON (aman dari injeksi).
fn set_prompt_js(prompt: &str) -> String {
    let lit = serde_json::to_string(prompt).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"() => {{
  const prompt = {lit};
  const ta = document.querySelector('textarea');
  if (!ta) return 0;
  ta.focus();
  const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
  setter.call(ta, prompt);
  ta.dispatchEvent(new Event('input', {{ bubbles: true }}));
  ta.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return (ta.value || '').length;
}}"#
    )
}

/// JS fokus composer (D7 — muse2api `_send` langkah 1): scroll
/// textarea ke tengah viewport + fokus nyata sebelum diisi.
const FOCUS_TEXTAREA_JS: &str = r#"() => {
  const ta = document.querySelector('textarea');
  if (!ta) return false;
  ta.scrollIntoView({block: 'center', inline: 'nearest'});
  ta.focus();
  return true;
}"#;

/// JS koordinat tengah textarea (D7): untuk klik mouse nyata via CDP
/// (`Input.dispatchMouseEvent`, seperti muse2api). Null bila tidak
/// ada textarea.
const TEXTAREA_RECT_JS: &str = r#"() => {
  const t = document.querySelector('textarea');
  if (!t) return null;
  const r = t.getBoundingClientRect();
  return {x: r.left + r.width / 2, y: r.top + r.height / 2};
}"#;

#[derive(Debug, serde::Deserialize)]
struct Point {
    x: f64,
    y: f64,
}

/// Resolver tombol kirim (D8 — port `_SEND_BUTTON_JS` muse2api,
/// engine.py:1103-1141, verbatim): cari dari ancestor terdekat
/// textarea — terima `aria-label` "send message"/"发送消息"/dst ATAU
/// `data-testid` hatch-composer-send-button|composer-send-button|
/// send-button ATAU innerText; cek visible, kecualikan nav/aside/
/// bubble. JANGAN cari di seluruh dokumen: preview riwayat bisa
/// mengandung kata "send"/"Resend"/"Send feedback".
const SEND_BUTTON_JS: &str = r##"(function(){
    function visible(e){
        return e.getClientRects().length > 0
            && getComputedStyle(e).visibility !== 'hidden';
    }
    var ta = document.activeElement;
    if (!ta || !ta.matches('textarea') || !visible(ta)) {
        ta = Array.from(document.querySelectorAll('textarea')).find(visible);
    }
    if (!ta) return null;
    var label = /^(?:send(?:\s+message)?|发送(?:消息)?|發送(?:訊息)?|傳送(?:訊息)?|送出)$/i;
    var testId = /^(?:hatch-composer-send-button|composer-send-button|send-button)$/i;
    function isSend(b){
        if (!visible(b) || b.closest('aside,nav,[role="navigation"],'
            + 'div[class*="chat-user-bubble"],div[class*="group/msg"],'
            + 'div[class*="hatch-chat-groupable-bubble"]')) return false;
        return label.test((b.getAttribute('aria-label') || '').trim())
            || testId.test((b.getAttribute('data-testid') || '').trim())
            || label.test((b.innerText || '').trim());
    }
    for (var r = ta.parentElement; r && r !== document.body; r = r.parentElement) {
        var b = Array.from(r.querySelectorAll('button,[role="button"]')).find(isSend);
        if (b) return b;
        if (r.matches('form,main,[role="main"]')) break;
    }
    return null;
})()"##;

/// Kondisi tombol kirim "disabled" (D8 — muse2api `_SEND_DISABLED_JS`).
const SEND_DISABLED_JS: &str = "b.disabled || b.matches(':disabled') || b.getAttribute('aria-disabled') === 'true' || b.closest('[inert]')";

/// JS klik kirim (D8 — muse2api `_CLICK_SEND_JS`): 'clicked' /
/// 'disabled' / 'no-button'. Dibangun dari resolver + kondisi
/// disabled di atas (bukan satu data-testid seperti dulu).
fn click_send_js() -> String {
    format!(
        "(function(){{var b={};if(!b)return 'no-button';if({})return 'disabled';b.click();return 'clicked';}})()",
        SEND_BUTTON_JS, SEND_DISABLED_JS
    )
}

/// Klik mouse nyata (CDP `Input.dispatchMouseEvent`) di koordinat
/// viewport — meniru muse2api `_send` (bukan synthetic JS click).
async fn cdp_mouse_click(page: &Page, x: f64, y: f64) -> bool {
    let mut ok = true;
    for t in [
        DispatchMouseEventType::MousePressed,
        DispatchMouseEventType::MouseReleased,
    ] {
        let cmd = match DispatchMouseEventParams::builder()
            .r#type(t)
            .x(x)
            .y(y)
            .button(MouseButton::Left)
            .click_count(1)
            .build()
        {
            Ok(c) => c,
            Err(_) => return false,
        };
        if page.execute(cmd).await.is_err() {
            ok = false;
        }
    }
    ok
}

/// Tekan Enter via CDP nyata (`Input.dispatchKeyEvent`: keyDown,
/// char, keyUp) — meniru muse2api `_send` fallback (BUKAN synthetic
/// `KeyboardEvent` JS seperti dulu). `modifiers` 1 = kombinasi
/// pertama muse2api (Ctrl+Enter di sana), 0 = Enter biasa.
async fn cdp_press_enter(page: &Page, modifiers: i64) -> bool {
    for t in [
        DispatchKeyEventType::KeyDown,
        DispatchKeyEventType::Char,
        DispatchKeyEventType::KeyUp,
    ] {
        let mut b = DispatchKeyEventParams::builder()
            .r#type(t.clone())
            .key("Enter")
            .code("Enter")
            .windows_virtual_key_code(13)
            .native_virtual_key_code(13)
            .modifiers(modifiers);
        if t == DispatchKeyEventType::Char {
            b = b.text("\r").unmodified_text("\r");
        }
        let cmd = match b.build() {
            Ok(c) => c,
            Err(_) => return false,
        };
        if page.execute(cmd).await.is_err() {
            return false;
        }
    }
    true
}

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
    /// Jumlah bubble asisten berisi teks (muse2api `_POLL_CHAT_JS`
    /// `cnt`). Dipakai remedial kirim (D7): balasan baru = cnt naik.
    #[serde(default)]
    cnt: usize,
    /// Jumlah SEMUA bubble asisten, termasuk yang teksnya kosong
    /// (mis. balasan hanya gambar, D14). Dipakai D5: Done kosong
    /// hanya sah bila ada bubble baru (`total` naik).
    #[serde(default)]
    total: usize,
    /// Panjang teks yang masih di kotak composer (D7: remedial kirim).
    #[serde(default)]
    composer_len: usize,
    /// 1200 karakter terakhir body (D7: deteksi stuck).
    #[serde(default)]
    tail: String,
    /// Jumlah bubble USER di thread (Q4: bukti server — prompt yang
    /// terkirim HARUS muncul sebagai bubble user; mock/lama tanpa
    /// field ini tetap bisa diparse berkat default 0).
    #[serde(default)]
    user_cnt: usize,
    /// Teks bubble user terakhir, dipotong 400 karakter (Q4/Q5: log
    /// bukti kirim — bukan untuk pencocokan isi).
    #[serde(default)]
    user_last: String,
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

/// Tunggu hidrasi React selesai (D2 — port `_wait_ws_ready` muse2api,
/// engine.py:749-770): poll tiap 100 ms sampai readyState complete
/// DAN ada textarea DAN `data-hatch-shell-hydration-state` bernilai
/// 'hydrated' DAN tidak ada teks 'Connecting...' DAN textarea tidak
/// disabled. `false` = budget habis — pemanggil mengklasifikasi body
/// (D1), BUKAN langsung memvonis sesi mati. Budget muse2api untuk
/// login: 60 dtk.
async fn wait_ws_ready(page: &Page, timeout: Duration) -> bool {
    const WAIT_WS_READY_JS: &str = r#"(function(){
        if (document.readyState !== 'complete') return 'loading';
        if (!document.querySelector('textarea')) return 'no-ta';
        var h = document.querySelector('[data-hatch-shell-hydration-state]');
        if (h && h.getAttribute('data-hatch-shell-hydration-state') !== 'hydrated') return 'hydrating';
        var b = document.body ? (document.body.innerText || '') : '';
        if (b.indexOf('Connecting...') !== -1) return 'connecting';
        if (document.querySelector('textarea').disabled) return 'input-disabled';
        return 'ready';
    })()"#;
    let start = Instant::now();
    loop {
        let state = page
            .evaluate(WAIT_WS_READY_JS)
            .await
            .map(|r| r.into_value::<String>().unwrap_or_default())
            .unwrap_or_default();
        if state == "ready" {
            return true;
        }
        if start.elapsed() > timeout {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Akhiri percobaan karena halaman tidak mencapai keadaan siap (D1):
/// baca body (1200 karakter), klasifikasikan seperti muse2api
/// (login wall -> SessionDead; "Connecting..." -> PageNotReady;
/// sisanya -> Timeout), tutup page. Hanya LoginWall yang boleh
/// divonis mati — dua lainnya transien.
async fn finish_page_load_failure(page: Page) -> BrowserChatResult {
    let body = page
        .evaluate("document.body ? document.body.innerText.slice(0,1200) : ''")
        .await
        .map(|r| r.into_value::<String>().unwrap_or_default())
        .unwrap_or_default()
        .to_lowercase();
    let _ = page.close().await;
    let outcome = match classify_page_body(&body) {
        PageLoadClass::LoginWall => BrowserOutcome::SessionDead,
        PageLoadClass::NotReady => BrowserOutcome::PageNotReady,
        PageLoadClass::Timeout => BrowserOutcome::Timeout,
    };
    BrowserChatResult {
        full_text: String::new(),
        first_token_ms: None,
        outcome,
        thread_id: None,
        images: Vec::new(),
    }
}

/// Satu poll bubble (D6): baca state lewat POLL_JS. Dipakai untuk
/// hitungan dasar sebelum kirim (D5/D7) dan di loop polling.
async fn poll_once(page: &Page) -> Result<PollState, UpstreamError> {
    match page.evaluate_function(POLL_JS).await {
        Ok(r) => r.into_value::<PollState>().map_err(|_| {
            UpstreamError::Browser(
                "gagal membaca bubble jawaban (UI muse.ai mungkin berubah)".to_string(),
            )
        }),
        Err(e) => Err(UpstreamError::Browser(format!("polling bubble gagal: {e}"))),
    }
}

/// Hasil PageNotReady (transien): prompt tidak dikirim, sesi TIDAK
/// divonis mati — dipakai langkah P2/Q2 bila /thread/new tetap berisi
/// bubble sesudah navigasi ulang.
fn page_not_ready_result() -> BrowserChatResult {
    BrowserChatResult {
        full_text: String::new(),
        first_token_ms: None,
        outcome: BrowserOutcome::PageNotReady,
        thread_id: None,
        images: Vec::new(),
    }
}

/// Pastikan halaman thread baru kosong (P2 — muse2api `reset_thread`,
/// engine.py:772-815). Dipakai langkah 3a dan jeda tenang Q2.
/// Ok(true) = halaman kosong, lanjut. Ok(false) = tetap berisi bubble
/// sesudah satu navigasi ulang -> pemanggil mengembalikan PageNotReady.
/// Err(()) = navigasi/hidrasi gagal -> pemanggil mengembalikan
/// finish_page_load_failure. Poll gagal dibaca = fail-open (total 0):
/// guard base_text P1 tetap melindungi jawaban.
async fn ensure_empty_thread(page: &Page, page_url: &str) -> Result<bool, ()> {
    let total_now = poll_once(page).await.map(|s| s.total).unwrap_or(0);
    if !needs_thread_reset(None, total_now) {
        return Ok(true);
    }
    tracing::warn!(
        "browser chat: halaman thread baru berisi {total_now} bubble — navigasi ulang ke /thread/new (P2)"
    );
    if page.goto(page_url).await.is_err() {
        return Err(());
    }
    if wait_ready(page, Duration::from_secs(30)).await.is_err()
        || !wait_ws_ready(page, Duration::from_secs(12)).await
    {
        return Err(());
    }
    let empty_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < empty_deadline {
        match poll_once(page).await {
            Ok(s) if s.total == 0 => {
                tracing::info!("browser chat: /thread/new kosong sesudah navigasi ulang (P2)");
                return Ok(true);
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    tracing::warn!(
        "browser chat: /thread/new tetap berisi bubble sesudah navigasi ulang — PageNotReady, prompt tidak dikirim (P2)"
    );
    Ok(false)
}

/// Tekan Escape via CDP nyata (Q4 — muse2api `_dismiss_quota_ui`,
/// engine.py:970-975: Escape membersihkan menu/dialog yang terbuka).
async fn cdp_press_escape(page: &Page) -> bool {
    for t in [DispatchKeyEventType::KeyDown, DispatchKeyEventType::KeyUp] {
        let cmd = match DispatchKeyEventParams::builder()
            .r#type(t)
            .key("Escape")
            .code("Escape")
            .windows_virtual_key_code(27)
            .native_virtual_key_code(27)
            .build()
        {
            Ok(c) => c,
            Err(_) => return false,
        };
        if page.execute(cmd).await.is_err() {
            return false;
        }
    }
    true
}

/// Tutup dialog overlay (Q4 — port muse2api `reset_thread`,
/// engine.py:772-815, yang menutup `[role="dialog"]` sebelum menilai
/// halaman): cari dialog/modal yang terlihat, klik tombol tutupnya
/// (`aria-label` mengandung "close"). Bila tidak ada tombol tutup,
/// kirim Escape. Mengembalikan true bila ada dialog yang ditemukan.
/// SENGAJA tidak mengklik tombol apa pun selain tutup (beda dengan
/// muse2api yang mengklik tombol pertama dialog): tombol utama dialog
/// onboarding bisa MENYELESAIKAN onboarding (mis. "Lanjutkan" dengan
/// nama default) — itu keputusan user, bukan kita. Fail-open: dialog
/// yang tidak bisa ditutup hanya dicatat — guard onboarding Q3 tetap
/// menjadi penahan terakhir.
async fn dismiss_dialogs(page: &Page) -> bool {
    const DIALOG_JS: &str = r#"(function(){
  var d = document.querySelector('[role="dialog"],[aria-modal="true"]');
  if (!d || !d.getClientRects().length || getComputedStyle(d).visibility === 'hidden') return 'none';
  var b = d.querySelector('button[aria-label*="close" i], button[aria-label*="Close" i]');
  if (b) { b.click(); return 'clicked'; }
  return 'present';
})()"#;
    let mut found = false;
    for _ in 0..2 {
        let state = page
            .evaluate(DIALOG_JS)
            .await
            .map(|r| r.into_value::<String>().unwrap_or_default())
            .unwrap_or_default();
        match state.as_str() {
            "none" => break,
            "clicked" => {
                found = true;
                tracing::info!("browser chat: dialog ditutup via tombol close (Q4)");
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            _ => {
                found = true;
                tracing::info!("browser chat: dialog tanpa tombol close — kirim Escape (Q4)");
                cdp_press_escape(page).await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
    }
    found
}

/// Tangkap base state yang TENANG (Q1): poll dua kali berselang 500 ms;
/// bila berubah (greeting telat render di antara snapshot), ulangi
/// sampai dua snapshot berurutan sama (maks 3 percobaan, ~1,5 dtk).
/// Base yang tenang membuat greeting yang render di jendela P2->kirim
/// menjadi base_text (basi -> diabaikan P1), bukan jawaban.
/// Mengembalikan (cnt, total, text, user_cnt).
async fn capture_settled_base(page: &Page) -> (usize, usize, String, usize) {
    const SETTLE_MS: u64 = 500;
    const MAX_ATTEMPTS: u32 = 3;
    let mut prev: Option<(usize, usize, String, usize)> = None;
    let mut last = (0usize, 0usize, String::new(), 0usize);
    for _ in 0..MAX_ATTEMPTS {
        let cur = match poll_once(page).await {
            Ok(s) => (s.cnt, s.total, s.text, s.user_cnt),
            Err(_) => (0, 0, String::new(), 0),
        };
        if prev.as_ref() == Some(&cur) {
            return cur;
        }
        prev = Some(cur.clone());
        last = cur;
        tokio::time::sleep(Duration::from_millis(SETTLE_MS)).await;
    }
    tracing::warn!(
        "browser chat: base snapshot tidak tenang sesudah {MAX_ATTEMPTS} percobaan — pakai snapshot terakhir (Q1)"
    );
    last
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

    // 1. Injeksi cookie PER COOKIE (D9 — muse2api `_apply_cookies`,
    //    engine.py:694-721): tiap (nama, domain) di-set sendiri; satu
    //    gagal hanya dicatat (nama saja, TIDAK PERNAH nilai) dan tidak
    //    menggagalkan yang lain. Bila NOL cookie berhasil, kembalikan
    //    error — JANGAN lanjutkan percobaan tanpa sesi (dulu: satu
    //    panggilan set_cookies untuk semua; satu Err -> lanjut tanpa
    //    cookie sama sekali -> login wall -> SessionDead palsu).
    let pairs = split_cookie_header(cookie_header);
    let domains = cookie_domains_for(page_url);
    let expiry = TimeSinceEpoch::new(
        (chrono::Utc::now() + chrono::Duration::days(7)).timestamp() as f64,
    );
    let mut injected_names: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for (name, value) in &pairs {
        for domain in &domains {
            let mut p = CookieParam::new(name.clone(), value.clone());
            p.domain = Some(domain.clone());
            p.path = Some("/".to_string());
            p.secure = Some(true);
            p.expires = Some(expiry.clone());
            match page.set_cookie(p).await {
                Ok(_) => {
                    injected_names.insert(name.as_str());
                }
                Err(e) => {
                    tracing::warn!("injeksi cookie gagal (nama={name}, domain={domain}): {e}");
                }
            }
        }
    }
    let injected = injected_names.len();
    tracing::debug!("cookie diinjeksikan ke browser: {injected} nama");
    if injected == 0 && !pairs.is_empty() {
        let _ = page.close().await;
        return Err(UpstreamError::Browser(
            "injeksi cookie ke browser gagal semua — percobaan tidak dilanjutkan tanpa sesi"
                .to_string(),
        ));
    }

    // 2. Reload supaya halaman termuat dengan sesi itu.
    page.reload().await
        .map_err(|e| UpstreamError::Browser(format!("gagal reload halaman: {e}")))?;

    // 3. Tunggu hidrasi (D2 — 60 dtk, muse2api `login_wait`), lalu
    // klasifikasikan bila tidak siap (D1). Dulu: cek `textarea`
    // sekali, 0 dtk sesudah readyState complete — halaman yang belum
    // ter-hidrasi langsung divonis sesi mati.
    if !wait_ws_ready(&page, Duration::from_secs(60)).await {
        return Ok(finish_page_load_failure(page).await);
    }
    // wait_ws_ready sudah memastikan ada textarea yang enabled — cek
    // ulang defensif; bila hilang (balapan), klasifikasikan juga.
    let has_composer = page
        .evaluate("!!document.querySelector('textarea')")
        .await
        .map(|r| r.into_value::<bool>().unwrap_or(false))
        .unwrap_or(false);
    if !has_composer {
        return Ok(finish_page_load_failure(page).await);
    }

    // Q4: tutup dialog overlay yang terbuka saat load (port muse2api
    // `reset_thread`) — SEBELUM menilai bubble: dialog onboarding bisa
    // menutupi composer / memuat greeting.
    dismiss_dialogs(&page).await;

    // 3a. Verifikasi thread kosong (P2 — muse2api `reset_thread`,
    //    engine.py:772-815): chat baru (tanpa thread tersimpan) HARUS
    //    mulai dari halaman kosong. /thread/new bisa mendarat di
    //    thread lama akun (redirect / SPA restore) — mengirim prompt
    //    ke sana berarti prompt masuk ke thread orang lain dan jawaban
    //    yang dibaca adalah bubble basi thread itu.
    if req.stored_thread_id.is_none() {
        match ensure_empty_thread(&page, page_url).await {
            Ok(true) => {}
            Ok(false) => {
                let _ = page.close().await;
                return Ok(page_not_ready_result());
            }
            Err(()) => return Ok(finish_page_load_failure(page).await),
        }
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
            .send(BrowserEvent::ThreadResolved {
                id: tid.clone(),
                // P3: id sudah ada di URL SEBELUM kirim — client hanya
                // boleh menguncinya bila ia melanjutkan thread tersimpan.
                pre_send: true,
            })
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
    // Q5: langkah penentu untuk diagnosis dari journalctl.
    tracing::info!(
        "browser chat: mendarat thread={resolved_thread_id:?} continuing={continuing} prompt_len={}",
        prompt.chars().count()
    );

    // Q2 — jeda tenang sesudah P2, SEBELUM isi prompt: greeting/dialog
    // bisa render TELAT (sesudah cek P2 tapi sebelum snapshot base) —
    // beri 1200 ms, lalu poll ulang; bila chat baru ternyata berisi
    // bubble, jalankan lagi reset P2 sekali; bila tetap berisi ->
    // PageNotReady. Dialog yang muncul saat jeda ikut ditutup (Q4).
    // Hanya chat baru: thread lanjutan memang berisi bubble.
    if req.stored_thread_id.is_none() {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        dismiss_dialogs(&page).await;
        match ensure_empty_thread(&page, page_url).await {
            Ok(true) => {}
            Ok(false) => {
                let _ = page.close().await;
                return Ok(page_not_ready_result());
            }
            Err(()) => return Ok(finish_page_load_failure(page).await),
        }
        // Reset (bila terjadi) memuat ulang halaman — dialog bisa
        // muncul lagi sesudah navigasi; tutup sekali lagi.
        dismiss_dialogs(&page).await;
    }

    // 4. Fokus + klik nyata di composer, lalu isi prompt (D7 —
    //    muse2api `_send`, engine.py:1155-1228).
    let _ = page.evaluate(FOCUS_TEXTAREA_JS).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let rect = page
        .evaluate(TEXTAREA_RECT_JS)
        .await
        .map(|r| r.into_value::<Point>().ok())
        .ok()
        .flatten();
    let Some(rect) = rect else {
        let _ = page.close().await;
        return Err(UpstreamError::Browser(
            "kotak chat tidak ditemukan (UI muse.ai mungkin berubah)".to_string(),
        ));
    };
    cdp_mouse_click(&page, rect.x, rect.y).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Isi prompt lewat React setter; bila tidak ada yang menempel dan
    // prompt pendek, fallback `Input.insertText` lalu setter lagi
    // (muse2api — setter langsung <1 dtk untuk konteks panjang).
    let mut set_len = page
        .evaluate(set_prompt_js(prompt))
        .await
        .map(|r| r.into_value::<usize>().unwrap_or(0))
        .unwrap_or(0);
    if set_len == 0 && prompt.len() < 500 {
        let _ = page.execute(InsertTextParams::new(prompt)).await;
        set_len = page
            .evaluate(set_prompt_js(prompt))
            .await
            .map(|r| r.into_value::<usize>().unwrap_or(0))
            .unwrap_or(0);
    }
    let _ = set_len;

    // Jumlah bubble agen SEBELUM kirim (D5/D7 — muse2api `base_agent`):
    // balasan baru = cnt/total naik sesudah kirim.
    // P1: ikut potret TEKS bubble terakhir (muse2api `base_text`) —
    // angka saja tidak cukup: teks basi yang non-empty lolos sebagai
    // "token pertama" bila hanya angka yang dibandingkan.
    // Q1: potret GANDA yang tenang — greeting yang render di antara
    // snapshot tunggal dan kirim membuat guard P1 mati; snapshot yang
    // tenang membuat greeting itu menjadi base (basi -> diabaikan).
    // Q4: ikut potret jumlah bubble user (bukti server — prompt yang
    // terkirim harus muncul sebagai bubble user).
    let (base_agent_cnt, base_agent_total, base_text, base_user_cnt) =
        capture_settled_base(&page).await;
    tracing::info!(
        "browser chat: base tenang cnt={base_agent_cnt} total={base_agent_total} user_cnt={base_user_cnt} sig={}",
        text_sig(&base_text)
    );

    // 5. Klik Send (D8 — resolver muse2api, tunggu siap s.d. 3 dtk);
    // fallback Ctrl+Enter lalu Enter via CDP nyata (D7).
    let click_js = click_send_js();
    let mut sent = false;
    let mut send_method = "click";
    let send_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < send_deadline {
        let res = page
            .evaluate(click_js.clone())
            .await
            .map(|r| r.into_value::<String>().unwrap_or_default())
            .unwrap_or_default();
        if res == "clicked" {
            sent = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    if !sent {
        send_method = "enter";
        for modifiers in [1i64, 0i64] {
            cdp_press_enter(&page, modifiers).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let empty = page
                .evaluate("!(document.querySelector('textarea')||{value:''}).value")
                .await
                .map(|r| r.into_value::<bool>().unwrap_or(false))
                .unwrap_or(false);
            if empty {
                sent = true;
                break;
            }
        }
    }
    if !sent {
        let _ = page.close().await;
        return Err(UpstreamError::Browser(
            "tombol Send tidak ditemukan / prompt tidak terkirim (UI muse.ai mungkin berubah)"
                .to_string(),
        ));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    // D4: jam token pertama + remedial kirim dihitung SEJAK KIRIM
    // (muse2api `t_sent`), bukan sejak launch browser.
    let sent_at = Instant::now();
    // Q5: metode kirim untuk diagnosis (klik vs Enter).
    tracing::info!("browser chat: prompt terkirim via {send_method}");

    // P3: thread yang terbentuk sesudah kirim — URL berubah dari
    // /thread/new ke /thread/<id> (bukti thread baru). Laporkan
    // sebagai pre_send=false supaya client BOLEH menguncinya (beda
    // dengan id pra-kirim di langkah 3b). Bila URL belum berubah saat
    // ini (thread terbentuk belakangan), Done mengambilnya lewat
    // result.thread_id.
    if let Some(tid) = current_thread_id(&page).await {
        if resolved_thread_id.as_deref() != Some(tid.as_str()) {
            let _ = tx
                .send(BrowserEvent::ThreadResolved {
                    id: tid,
                    pre_send: false,
                })
                .await;
        }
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
    // D7: remedial kirim — sudah klik kirim ulang sekali atau belum.
    let mut resent = false;
    // P4: verifikasi kirim segera — sudah dicek sekali atau belum, dan
    // kapan klik ulang dilakukan (Timeout bila prompt tetap di kotak
    // 2 dtk sesudah klik ulang).
    let mut send_checked = false;
    let mut send_reclick_at: Option<Instant> = None;
    // Q3: pernah melihat teks onboarding/greeting selama attempt ini
    // (bila deadline token pertama habis dengan hanya itu -> Q6).
    let mut saw_onboarding = false;
    // Q4: verifikasi bukti server sudah dicek sekali atau belum.
    let mut evidence_checked = false;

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
        let state: PollState = match poll_once(&page).await {
            Ok(s) => s,
            Err(e) => {
                let _ = page.close().await;
                return Err(e);
            }
        };
        let text = state.text;
        // P1: teks basi? Poll ini diabaikan sepenuhnya bila teksnya
        // sama dengan potret sebelum kirim tanpa bubble non-kosong baru
        // — ia adalah bubble lama thread yang didarati, BUKAN jawaban
        // atas prompt ini. Tanpa guard ini, teks basi dihitung token
        // pertama + dijadikan delta utuh, lalu Done ~200 ms.
        let is_stale = is_stale_text(&text, &base_text, state.cnt, base_agent_cnt);
        // Q3: teks onboarding/greeting? Bukan jawaban — diperlakukan
        // seperti teks basi (bukan token pertama, bukan delta, bukan
        // Done). Greeting yang ke-render telat (sesudah snapshot base
        // yang tenang) maupun jawaban nama dari akun yang onboarding-
        // nya belum selesai sama-sama tertangkap di sini. Dicatat
        // sekali per attempt untuk Q6.
        let is_onboarding = !is_stale && is_onboarding_text(&text);
        if is_onboarding && !saw_onboarding {
            saw_onboarding = true;
            tracing::warn!(
                "browser chat: teks onboarding/greeting terdeteksi (Q3) sig={} — diabaikan, bukan jawaban",
                text_sig(&text)
            );
        }

        // P4: verifikasi kirim segera (~2 dtk sesudah klik Send) —
        // prompt yang masih di kotak = klik tidak terkirim: klik ulang
        // sekali. Bila 2 dtk sesudah klik ulang prompt tetap di kotak
        // (dan belum ada bubble baru) -> Timeout — jangan tunggu
        // remedial 25 dtk. Berjalan di semua poll (termasuk yang basi:
        // isi composer tidak ada hubungannya dengan umur bubble).
        if !send_checked && sent_at.elapsed() > Duration::from_secs(2) {
            send_checked = true;
            if state.composer_len > 0 && state.cnt == base_agent_cnt {
                tracing::warn!(
                    "browser chat: prompt masih di kotak 2 dtk sesudah kirim — klik kirim ulang (P4)"
                );
                let _ = page.evaluate(click_send_js()).await;
                send_reclick_at = Some(Instant::now());
            }
        } else if let Some(t) = send_reclick_at {
            if t.elapsed() > Duration::from_secs(2)
                && state.composer_len > 0
                && state.cnt == base_agent_cnt
            {
                tracing::warn!(
                    "browser chat: prompt tetap di kotak sesudah klik ulang — Timeout (P4)"
                );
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
        }

        // Kumpulkan src gambar bubble (D14) — gabungan antar poll.
        // Poll basi/onboarding di-skip: gambarnya milik jawaban LAMA
        // atau greeting, bukan jawaban attempt ini.
        if !is_stale && !is_onboarding {
            for src in state.images {
                if !seen_images.contains(&src) {
                    seen_images.push(src);
                }
            }
        }

        // Token pertama? (D4: jam dihitung sejak kirim, bukan launch.)
        // P1: hanya dari teks yang lolos guard basi. Q3: teks
        // onboarding TIDAK PERNAH menjadi token pertama.
        if !is_stale && !is_onboarding && first_token_ms.is_none() && !text.trim().is_empty() {
            first_token_ms = Some(sent_at.elapsed().as_millis() as u64);
            tracing::info!(
                "browser chat: token pertama {}ms sig={}",
                first_token_ms.unwrap(),
                text_sig(&text)
            );
        }
        // Deadline token pertama (40 dtk sejak kirim): belum ada token
        // sama sekali. Teks "Still sending"/"Connecting..." menandakan
        // stuck (§1.4) — keduanya dipetakan ke Timeout (504) di sisi
        // client. P1: teks basi tidak pernah mengisi first_token_ms,
        // jadi deadline ini yang mengubah "tidak ada jawaban baru"
        // menjadi Timeout (bukan Done berisi teks basi).
        // Q6: bila yang muncul hanya teks onboarding selama budget ini
        // -> outcome Onboarding (bukan Timeout biasa): akun upstream
        // belum menyelesaikan onboarding nama panggilan.
        if first_token_expired(first_token_ms.is_some(), sent_at.elapsed(), first_token_deadline) {
            if is_stuck_text(&text) {
                tracing::warn!("browser chat: token pertama tidak datang, teks stuck terdeteksi");
            }
            let thread_id = current_thread_id(&page).await;
            let _ = page.close().await;
            if saw_onboarding {
                tracing::warn!(
                    "browser chat: hanya teks onboarding dalam budget token pertama — outcome Onboarding (Q6)"
                );
                return Ok(BrowserChatResult {
                    full_text,
                    first_token_ms,
                    outcome: BrowserOutcome::Onboarding,
                    thread_id,
                    images: Vec::new(),
                });
            }
            return Ok(BrowserChatResult {
                full_text,
                first_token_ms,
                outcome: BrowserOutcome::Timeout,
                thread_id,
                images: Vec::new(),
            });
        }

        // Q4 — bukti server: prompt yang terkirim HARUS muncul sebagai
        // bubble user di thread. Sekali, ~8 dtk sesudah kirim (masih
        // jauh sebelum deadline 40 dtk): bila belum ada token pertama
        // DAN kotak sudah kosong (prompt keluar dari composer) DAN
        // jumlah bubble user tidak bertambah -> prompt hilang di
        // perjalanan (klik terkirim tapi pesan tidak sampai ke server)
        // -> Timeout. Token yang sudah datang adalah bukti kirim yang
        // lebih kuat, jadi cek ini dilewati bila token sudah ada.
        if !evidence_checked
            && first_token_ms.is_none()
            && sent_at.elapsed() > Duration::from_secs(8)
        {
            evidence_checked = true;
            if state.composer_len == 0 && state.user_cnt <= base_user_cnt {
                tracing::warn!(
                    "browser chat: prompt tidak terlihat sebagai bubble user 8 dtk sesudah kirim (user_cnt={} base={} user_last_sig={}) — Timeout (Q4)",
                    state.user_cnt,
                    base_user_cnt,
                    text_sig(&state.user_last)
                );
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
        }

        // Delta = sufiks baru; bila teks tidak melanjutkan teks lama
        // (bubble diganti), kirim teks baru utuh sebagai delta.
        // P1: poll basi tidak menghasilkan delta (prev_text tidak
        // diperbarui) — delta pertama jawaban segar nanti adalah teks
        // segar itu utuh. Q3: sama untuk teks onboarding.
        let delta = if text.starts_with(&prev_text) {
            text[prev_text.len()..].to_string()
        } else if prev_text.is_empty() {
            text.clone()
        } else if text != prev_text {
            text.clone()
        } else {
            String::new()
        };
        if !is_stale && !is_onboarding && !delta.is_empty() {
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

        // Deteksi kuota dari teks balasan (§1.4). P1: teks basi
        // di-skip — pesan kuota di bubble LAMA bukan bukti kuota
        // attempt ini habis. Q3: sama untuk teks onboarding.
        if !is_stale && !is_onboarding && is_quota_text(&text) {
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

        // D7: remedial kirim (muse2api, engine.py:1381-1395) — 25 dtk
        // sesudah kirim belum ada bubble baru dan prompt masih di
        // kotak = pesan tidak terkirim: klik kirim sekali lagi. Bila
        // sesudah 60 dtk masih belum terkirim -> Timeout (client
        // boleh coba lagi; pin TIDAK dimajukan — sesi belum terbukti
        // mati, lihat catatan D7 di laporan).
        let has_new_bubble = state.total > base_agent_total;
        if state.cnt == base_agent_cnt && state.composer_len > 0 {
            if sent_at.elapsed() > Duration::from_secs(25) && !resent {
                resent = true;
                tracing::warn!(
                    "browser chat: prompt masih di kotak sesudah 25 dtk, klik kirim sekali lagi"
                );
                let _ = page.evaluate(click_send_js()).await;
            } else if sent_at.elapsed() > Duration::from_secs(60) {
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
        }
        // D7: "Still sending / Delivery not confirmed" sesudah 30 dtk
        // tanpa bubble baru = pesan tidak sampai ke backend.
        if sent_at.elapsed() > Duration::from_secs(30)
            && state.cnt == base_agent_cnt
            && is_stuck_text(&state.tail)
        {
            tracing::warn!("browser chat: pesan tidak sampai ke backend (Still sending)");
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

        // Selesai? (§1.4 langkah 5) — D5: HANYA sesudah token pertama
        // atau bubble agen baru. Tanpa keduanya, "selesai" hanyalah
        // halaman yang belum mulai (dulu: Done kosong dikembalikan
        // sebagai sukses — chat "tidak balas"). Balasan hanya gambar
        // (teks kosong, bubble baru ada) tetap sah -> finish_done
        // mengunduh gambarnya. P1: poll basi tidak boleh menyelesaikan
        // (should_finish menolak Done basi — teks lama yang "stabil"
        // bukan bukti jawaban selesai) dan tidak menaikkan
        // unchanged_polls — poll basi jatuh ke cabang else yang
        // me-reset penghitung. Q3: sama untuk teks onboarding —
        // greeting yang "stabil" bukan bukti jawaban selesai.
        if !is_stale && !is_onboarding && (first_token_ms.is_some() || has_new_bubble) {
            if text.len() == last_len {
                unchanged_polls += 1;
            } else {
                unchanged_polls = 0;
                last_len = text.len();
            }
            let done = should_finish(
                first_token_ms.is_some(),
                has_new_bubble,
                is_stale,
                state.stop_visible,
                unchanged_polls,
            );
            if done {
                // Q5: alasan Done untuk diagnosis (sidik + awalan teks
                // — bukan teks utuh — + thread akhir).
                let prefix: String = full_text.chars().take(60).collect();
                tracing::info!(
                    "browser chat: Done sig={} prefix={prefix:?} thread={:?}",
                    text_sig(&full_text),
                    current_thread_id(&page).await
                );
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
        } else {
            // Belum ada tanda jawaban — teks kosong yang "stabil"
            // bukan bukti selesai; reset penghitung.
            unchanged_polls = 0;
            last_len = text.len();
        }

        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn klasifikasi_body_halaman() {
        // Login wall -> mati (satu-satunya bukti eksplisit).
        assert_eq!(
            classify_page_body("please log in to continue"),
            PageLoadClass::LoginWall
        );
        assert_eq!(
            classify_page_body("sign in with google"),
            PageLoadClass::LoginWall
        );
        assert_eq!(
            classify_page_body("create an account to chat"),
            PageLoadClass::LoginWall
        );
        assert_eq!(classify_page_body("请登录"), PageLoadClass::LoginWall);
        assert_eq!(
            classify_page_body("use another account"),
            PageLoadClass::LoginWall
        );
        // "Connecting..." menang atas segalanya (transien) — urutan
        // muse2api: halaman yang masih connecting TIDAK BOLEH divonis
        // mati walau ada kata login di body-nya.
        assert_eq!(
            classify_page_body("connecting... please log in"),
            PageLoadClass::NotReady
        );
        assert_eq!(
            classify_page_body("connecting..."),
            PageLoadClass::NotReady
        );
        // Sisanya timeout biasa — bukan bukti sesi mati.
        assert_eq!(classify_page_body(""), PageLoadClass::Timeout);
        assert_eq!(
            classify_page_body("something went wrong"),
            PageLoadClass::Timeout
        );
    }

    #[test]
    fn resolver_tombol_kirim_memuat_pola_muse2api() {
        // Port _SEND_BUTTON_JS: testid + aria-label + innerText,
        // dengan pengecualian nav/aside/bubble.
        assert!(SEND_BUTTON_JS.contains("hatch-composer-send-button"));
        assert!(SEND_BUTTON_JS.contains("composer-send-button"));
        assert!(SEND_BUTTON_JS.contains("aria-label"));
        assert!(SEND_BUTTON_JS.contains("chat-user-bubble"));
        assert!(SEND_BUTTON_JS.contains("hatch-chat-groupable-bubble"));
        let click = click_send_js();
        assert!(click.contains("no-button"));
        assert!(click.contains("disabled"));
        assert!(click.contains("clicked"));
        // POLL_JS: scrollable terbesar + scope chat-scroll + Stop
        // multi-sinyal + field D7.
        assert!(POLL_JS.contains("hatch-chat-scroll"));
        assert!(POLL_JS.contains("aria-label*=\"Stop\""));
        assert!(POLL_JS.contains("composer_len"));
    }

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

    // ---- P1–P4: guard base_text, done-gate, deadline, reset thread ----

    #[test]
    fn teks_basi_bukan_jawaban() {
        // (a) teks == base_text tanpa bubble non-kosong baru = basi.
        let basi = "Ya, buatkan briefing pagi untuk besok. Lanjutan dari cek tadi pagi, ai3.";
        assert!(is_stale_text(basi, basi, 1, 1));
        assert!(is_stale_text(basi, basi, 0, 1));
        // Bubble baru berisi teks yang sama persis = jawaban baru
        // (cnt naik), bukan basi.
        assert!(!is_stale_text(basi, basi, 2, 1));
        // Teks berbeda = segar, walau cnt belum naik.
        assert!(!is_stale_text("Fotosintesis adalah proses…", basi, 1, 1));
        // Thread kosong sebelum kirim (base kosong) = semua teks segar.
        assert!(!is_stale_text("Halo", "", 1, 0));
        assert!(!is_stale_text("", "", 0, 0));
        // Teks kosong dengan base berisi = bukan basi (belum ada teks).
        assert!(!is_stale_text("", basi, 1, 1));
    }

    #[test]
    fn done_gate_menolak_done_basi() {
        // (b) Done basi ditolak walau "token pertama" sudah terlanjur
        // diset + teks stabil lama — stale mengalahkan segalanya.
        assert!(!should_finish(true, false, true, false, 10));
        assert!(!should_finish(true, true, true, false, 10));
        assert!(!should_finish(true, true, true, true, 100));
        // Segar + token pertama + stabil 3 poll tanpa Stop = Done.
        assert!(should_finish(true, false, false, false, 3));
        assert!(!should_finish(true, false, false, false, 2));
        // Segar + bubble baru tanpa token (balasan hanya gambar) = Done.
        assert!(should_finish(false, true, false, false, 3));
        // Tanpa token dan tanpa bubble baru = belum mulai, bukan Done.
        assert!(!should_finish(false, false, false, false, 100));
        // Stop masih terlihat: butuh 80 poll stabil.
        assert!(should_finish(true, false, false, true, 80));
        assert!(!should_finish(true, false, false, true, 79));
    }

    #[test]
    fn deadline_token_pertama_tanpa_teks_baru() {
        // (c) 40 dtk tanpa teks baru -> Timeout. Teks basi tidak pernah
        // mengisi token, jadi deadline ini yang menutup attempt yang
        // mendarat di thread berisi bubble (bukan Done basi).
        let d = Duration::from_secs(40);
        assert!(first_token_expired(false, Duration::from_secs(41), d));
        assert!(!first_token_expired(false, Duration::from_secs(39), d));
        assert!(!first_token_expired(false, d, d));
        // Token sudah ada -> deadline tidak berlaku.
        assert!(!first_token_expired(true, Duration::from_secs(100), d));
    }

    #[test]
    fn thread_baru_berisi_bubble_harus_direset() {
        // (d) Chat baru (tanpa thread tersimpan) + halaman berisi
        // bubble -> reset. Thread lanjutan memang berisi bubble.
        assert!(needs_thread_reset(None, 1));
        assert!(needs_thread_reset(None, 5));
        assert!(!needs_thread_reset(None, 0));
        assert!(!needs_thread_reset(Some("abc-123"), 5));
        assert!(!needs_thread_reset(Some("abc-123"), 0));
    }

    // ---- Q1–Q6: onboarding/greeting bukan jawaban ----

    #[test]
    fn teks_onboarding_bukan_jawaban() {
        // Teks bf7c859c persis (ID): pertanyaan nama + bisa diubah.
        assert!(is_onboarding_text(
            "Kamu mau memanggilku apa? Kamu bisa mengubahnya kapan saja.\nScout Astro Muse"
        ));
        assert!(is_onboarding_text("Kamu mau memanggilku apa?"));
        assert!(is_onboarding_text("What should I call you?"));
        assert!(is_onboarding_text(
            "What do you want to call me? You can change it anytime."
        ));
        // Jawaban asli: tidak mengandung pola onboarding.
        assert!(!is_onboarding_text(
            "Fotosintesis adalah proses tumbuhan mengubah cahaya matahari menjadi energi."
        ));
        assert!(!is_onboarding_text("Halo dari mock!"));
        assert!(!is_onboarding_text(""));
        // Teks PANJANG yang kebetulan mengandung frasa onboarding
        // tidak ikut terfilter (jawaban asli yang diawali sapaan).
        let long = format!(
            "Kamu mau memanggilku apa? {}",
            "Jawaban panjang sesudah sapaan. ".repeat(20)
        );
        assert!(long.chars().count() > 300);
        assert!(!is_onboarding_text(&long));
        // Batas 300 karakter: tepat 300 masih dihitung, 301 tidak.
        // ("Kamu mau memanggilku apa? " = 26 karakter.)
        let at_limit = format!("{}{}", "Kamu mau memanggilku apa? ", "x".repeat(274));
        assert_eq!(at_limit.chars().count(), 300);
        assert!(is_onboarding_text(&at_limit));
        let over_limit = format!("{at_limit}x");
        assert_eq!(over_limit.chars().count(), 301);
        assert!(!is_onboarding_text(&over_limit));
        // Teks STATIS layar onboarding (bukti Rams 19:56 WIB — chat
        // 5be95862, "kamu lagi apa" 3x dijawab teks identik yang tidak
        // ada di riwayat upstream): frasa hubungkan-aplikasi cocok
        // walau pendek maupun PANJANG (marker any-len).
        assert!(is_onboarding_text(
            "Hubungkan aplikasi Anda Gmail Kelola kotak masuk... Mau mulai dengan menghubungkan Gmail?"
        ));
        let long_static = format!(
            "Hubungkan aplikasi Anda {} Mau mulai dengan menghubungkan Gmail?",
            "teks layar onboarding yang panjang. ".repeat(20)
        );
        assert!(long_static.chars().count() > 300);
        assert!(is_onboarding_text(&long_static));
        // Padanannya dalam bahasa Inggris.
        assert!(is_onboarding_text("Connect your apps to get started"));
        assert!(is_onboarding_text(
            "Would you like to start by connecting Gmail?"
        ));
        // Konfirmasi nama (bukti Rams 20:07 WIB, chat 4a4c6325).
        assert!(is_onboarding_text(
            "Siap, king. Mulai sekarang aku panggil kamu king."
        ));
    }

    #[test]
    fn sidik_teks_untuk_log() {
        // Sama untuk teks sama, beda untuk teks beda; tidak memuat
        // teks utuh (Q5: isi chat tidak boleh ke log).
        let a = text_sig("Kamu mau memanggilku apa?");
        let b = text_sig("Kamu mau memanggilku apa?");
        let c = text_sig("Halo dari mock!");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("len=25 hash="));
        assert!(!a.contains("memanggilku"));
    }
}
