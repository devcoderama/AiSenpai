//! E2E lokal Modul 10 Fase 2 — hanya dikompilasi di `cargo test`.
//!
//! Mock muse.ai (axum, port ephemeral): halaman thread dengan selector
//! asli (§1.4), GET /api/session, POST / probe RSC. Chromium lokal (cache
//! Playwright) + PostgreSQL 16 temp cluster (initdb sebagai user
//! `postgres` — initdb menolak jalan sebagai root).
//!
//! TIDAK memakai cookie asli — semua header cookie dummy
//! ("hatch_sess=dummy-..."). Bila Chromium atau PostgreSQL tidak ada di
//! mesin ini, tes SKIP (bukan gagal) dengan pesan jelas.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use sqlx::PgPool;

use crate::config::Config;
use crate::models::cookies;
use crate::services::cookie_crypto;
use crate::services::native::browser::{
    detect_chromium_path, run_browser_chat, BrowserChatRequest, BrowserEvent, BrowserOutcome,
};
use crate::services::native::browser_headers::BROWSER_UA;
use crate::services::native::client::NativeClient;
use crate::services::native::health::run_health_check_once;
use crate::services::native::pool;
use crate::services::native::token_probe::{check_token_balance, BalanceStatus};
use crate::services::upstream::{ChatContext, UpstreamMessage};

// ---- Mock halaman thread (selector asli §1.4) ----
// POLL_JS membaca bubble terakhir `div[class*="hatch-chat-groupable-bubble"]`
// yang mengandung class `hatch-agent-bubble-bg`, dan menganggap tombol Stop
// "terlihat" selama elemen `[data-testid="hatch-composer-stop-button"]`
// ADA di DOM — jadi mock MENGHAPUS elemennya saat streaming selesai
// (bukan sekadar menyembunyikan dengan CSS).
//
// D14: mock juga mensimulasikan thread + gambar balasan:
// - Teks jawaban ditulis ke <span> di dalam bubble (BUKAN textContent
//   bubble — itu akan menghapus <img> anak bubble).
// - Tiap bubble jawaban berisi 4 <img>: https (same-origin mock),
//   data:, blob: (dari fetch + createObjectURL), dan SATU duplikat
//   src https (untuk uji dedupe — yang tersimpan harus 3, bukan 4).
// - Saat kirim dari /thread/new, mock meminta id thread baru ke server
//   (GET /__next-thread-id) lalu replaceState ke /thread/<id> —
//   meniru muse.ai yang baru memberi id sesudah pesan pertama terkirim.
//   Saat kirim dari /thread/<id> yang sudah ada, URL TIDAK berubah
//   (melanjutkan thread).
// - Prompt yang dikirim direkam ke server (POST /__prompt) supaya tes
//   bisa menegaskan: thread baru = lipatan, thread lanjutan = hanya
//   turn baru verbatim.
const MOCK_THREAD_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>mock muse.ai</title></head>
<body><main>
<div id="chat"></div>
<textarea placeholder="Tanya apa saja"></textarea>
<button data-testid="hatch-composer-send-button">Kirim</button>
</main>
<script>
const chunks = ["Halo ", "dari ", "mock!"];
const PNG_B64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=";
document.querySelector('[data-testid="hatch-composer-send-button"]').addEventListener('click', async () => {
  const ta = document.querySelector('textarea');
  try { await fetch('/__prompt', { method: 'POST', body: ta.value }); } catch (e) {}
  // Q4: pesan yang terkirim muncul sebagai bubble user + composer
  // dikosongkan (perilaku muse.ai asli — bukti server bahwa prompt
  // sampai ke thread). Tanpa ini, verifikasi bukti server Q4 tidak
  // bisa diuji (dan P4 akan klik ulang tanpa henti).
  const ub = document.createElement('div');
  ub.className = 'hatch-chat-groupable-bubble chat-user-bubble';
  ub.textContent = ta.value;
  document.getElementById('chat').appendChild(ub);
  ta.value = '';
  if (window.location.pathname.endsWith('/thread/new')) {
    try {
      const id = await (await fetch('/__next-thread-id')).text();
      window.history.replaceState({}, '', '/thread/' + id);
    } catch (e) {}
  }
  const bubble = document.createElement('div');
  bubble.className = 'hatch-chat-groupable-bubble hatch-agent-bubble-bg';
  const span = document.createElement('span');
  bubble.appendChild(span);
  const imgHttp = document.createElement('img');
  imgHttp.src = '/__img/cat.png';
  bubble.appendChild(imgHttp);
  const imgDup = document.createElement('img');
  imgDup.src = '/__img/cat.png';
  bubble.appendChild(imgDup);
  const imgData = document.createElement('img');
  imgData.src = 'data:image/png;base64,' + PNG_B64;
  bubble.appendChild(imgData);
  fetch('/__img/cat.png').then(r => r.blob()).then(b => {
    const imgBlob = document.createElement('img');
    imgBlob.src = URL.createObjectURL(b);
    bubble.appendChild(imgBlob);
  }).catch(() => {});
  document.getElementById('chat').appendChild(bubble);
  const stop = document.createElement('button');
  stop.setAttribute('data-testid', 'hatch-composer-stop-button');
  stop.textContent = 'Stop';
  document.body.appendChild(stop);
  let i = 0;
  const timer = setInterval(() => {
    if (i < chunks.length) { span.textContent += chunks[i]; i++; }
    else { clearInterval(timer); stop.remove(); }
  }, 150);
});
</script></body></html>"#;

// PNG 1x1 transparan (68 byte) — disajikan mock di /__img/cat.png.
const MOCK_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
    0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 11, 73, 68, 65, 84, 120, 156, 99, 96, 0, 2, 0, 0, 5, 0, 1,
    122, 94, 171, 63, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

/// State mock server (D14): jejak URL thread yang dikunjungi, prompt
/// yang dikirim, dan counter id thread baru.
#[derive(Debug, Default)]
struct MockState {
    visited_paths: tokio::sync::Mutex<Vec<String>>,
    prompts: tokio::sync::Mutex<Vec<String>>,
    next_thread: tokio::sync::Mutex<u32>,
    /// Berapa kali /once-stale/thread/new disajikan (P1–P4): sajian
    /// pertama berisi bubble basi, sajian berikut halaman kosong.
    once_stale_served: tokio::sync::Mutex<u32>,
    /// Apakah tombol tutup dialog diklik (Q4): handler
    /// /__dialog-closed mencatatnya.
    dialog_closed: tokio::sync::Mutex<bool>,
}

/// Halaman thread dengan SATU bubble agen basi (P1–P4 — meniru thread
/// kopi yang didarati /thread/new): teksnya harus TIDAK PERNAH muncul
/// di jawaban tes — bila muncul, guard base_text / verifikasi thread
/// kosong gagal.
fn seeded_thread_html() -> String {
    MOCK_THREAD_HTML.replacen(
        "<div id=\"chat\"></div>",
        "<div id=\"chat\"><div class=\"hatch-chat-groupable-bubble hatch-agent-bubble-bg\"><span>Jawaban basi kopi — Seduh Senja yang kemarin aku bilang belum dicek, ternyata juga sudah dipakai.</span></div></div>",
        1,
    )
}

async fn mock_once_stale_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    let mut n = st.once_stale_served.lock().await;
    *n += 1;
    if *n == 1 {
        Html(seeded_thread_html()).into_response()
    } else {
        Html(MOCK_THREAD_HTML).into_response()
    }
}

async fn mock_always_stale_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    Html(seeded_thread_html()).into_response()
}

async fn mock_land_new_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    // /thread/new me-redirect ke thread lama akun (P3).
    axum::response::Redirect::temporary("/land/thread/preexisting-1").into_response()
}

/// Halaman dengan greeting onboarding yang render TELAT (Q1–Q3):
/// greeting muncul 600 ms sesudah textarea pertama kali difokuskan —
/// yaitu sesudah cek P2 tapi di jendela snapshot base. Bila guard
/// bekerja, greeting menjadi base (basi) / difilter Q3, dan jawaban
/// yang dikembalikan tetap "Halo dari mock!", bukan greeting.
fn greet_html() -> String {
    const GREET_SNIPPET: &str = r#"
let greetDone = false;
document.querySelector('textarea').addEventListener('focus', () => {
  if (greetDone) return; greetDone = true;
  setTimeout(() => {
    const b = document.createElement('div');
    b.className = 'hatch-chat-groupable-bubble hatch-agent-bubble-bg';
    const s = document.createElement('span');
    s.textContent = 'Kamu mau memanggilku apa? Kamu bisa mengubahnya kapan saja. Scout Astro Muse';
    b.appendChild(s);
    document.getElementById('chat').appendChild(b);
  }, 600);
});
"#;
    MOCK_THREAD_HTML.replacen("</script>", &format!("{GREET_SNIPPET}</script>"), 1)
}

async fn mock_greet_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    Html(greet_html()).into_response()
}

/// Halaman yang "jawaban" modelnya ADALAH teks onboarding (Q3+Q6):
/// chunk jawaban diganti greeting bf7c859c. Poller harus memfilter
/// semuanya -> outcome Onboarding, 0 delta, full_text kosong.
fn onboarding_answer_html() -> String {
    MOCK_THREAD_HTML.replacen(
        r#"const chunks = ["Halo ", "dari ", "mock!"];"#,
        r#"const chunks = ["Kamu mau memanggilku apa? ", "Kamu bisa mengubahnya kapan saja. ", "Scout Astro Muse"];"#,
        1,
    )
}

async fn mock_onboard_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    Html(onboarding_answer_html()).into_response()
}

/// Halaman yang "jawaban" modelnya ADALAH teks statis layar onboarding
/// (Q3 — bukti Rams 19:56 WIB, chat 5be95862: "Hubungkan aplikasi Anda
/// Gmail Kelola kotak masuk... Mau mulai dengan menghubungkan Gmail?..."
/// 3x identik, bukan isi thread). Poller harus memfilter semuanya ->
/// outcome Onboarding, walau teksnya lebih panjang dari chunk greeting.
fn onboarding_static_html() -> String {
    MOCK_THREAD_HTML.replacen(
        r#"const chunks = ["Halo ", "dari ", "mock!"];"#,
        r#"const chunks = ["Hubungkan aplikasi Anda ", "Gmail Kelola kotak masuk... ", "Mau mulai dengan menghubungkan Gmail?"];"#,
        1,
    )
}

async fn mock_onboard_static_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    Html(onboarding_static_html()).into_response()
}

/// Halaman dengan dialog overlay [role=dialog] (Q4): tombol tutup
/// mencatat ke server (/__dialog-closed) lalu menghapus dialog.
/// Meniru dialog onboarding muse.ai yang menutupi composer.
fn dialog_html() -> String {
    const DIALOG_HTML: &str = r#"<div role="dialog" aria-modal="true" style="position:fixed;inset:0;background:rgba(0,0,0,0.5)"><div><p>Selamat datang di Muse!</p><button aria-label="Close">Tutup</button></div></div>
<script>
document.querySelector('[role="dialog"] button').addEventListener('click', async () => {
  try { await fetch('/__dialog-closed', {method: 'POST'}); } catch (e) {}
  const d = document.querySelector('[role="dialog"]');
  if (d) d.remove();
});
</script>
"#;
    MOCK_THREAD_HTML.replacen("</body>", &format!("{DIALOG_HTML}</body>"), 1)
}

async fn mock_dialog_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    Html(dialog_html()).into_response()
}

async fn mock_dialog_closed(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
) {
    *st.dialog_closed.lock().await = true;
}

/// Halaman yang kirimnya TIDAK PERNAH memunculkan bubble user (Q4):
/// composer dikosongkan tapi tidak ada bubble apa pun — prompt hilang
/// di perjalanan. Harus Timeout di ~8 dtk (bukti server), bukan
/// menunggu deadline token pertama 40 dtk.
const MOCK_NO_USER_BUBBLE_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>mock no-user-bubble</title></head>
<body><main>
<div id="chat"></div>
<textarea placeholder="Tanya apa saja"></textarea>
<button data-testid="hatch-composer-send-button">Kirim</button>
</main>
<script>
document.querySelector('[data-testid="hatch-composer-send-button"]').addEventListener('click', async () => {
  const ta = document.querySelector('textarea');
  try { await fetch('/__prompt', { method: 'POST', body: ta.value }); } catch (e) {}
  ta.value = '';
});
</script></body></html>"#;

async fn mock_no_user_bubble_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    st.visited_paths
        .lock()
        .await
        .push(uri.path().to_string());
    Html(MOCK_NO_USER_BUBBLE_HTML).into_response()
}

async fn mock_thread_page(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    let path = uri.path().to_string();
    st.visited_paths.lock().await.push(path.clone());
    // Thread "hilang" (dihapus upstream) -> redirect ke /thread/new,
    // meniru muse.ai. Tes memakai id "hilang-123".
    if path.starts_with("/thread/hilang-") {
        return axum::response::Redirect::temporary("/thread/new").into_response();
    }
    Html(MOCK_THREAD_HTML).into_response()
}

async fn mock_png() -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut h = HeaderMap::new();
    h.insert("content-type", "image/png".parse().unwrap());
    (StatusCode::OK, h, MOCK_PNG.to_vec())
}

async fn mock_next_thread_id(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
) -> String {
    let mut n = st.next_thread.lock().await;
    *n += 1;
    format!("mock-thread-{n}")
}

async fn mock_record_prompt(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<MockState>>,
    body: bytes::Bytes,
) {
    st.prompts
        .lock()
        .await
        .push(String::from_utf8_lossy(&body).to_string());
}

// ---- Mock RSC probe (format sama dengan contoh teramati Rams, §15) ----
const RSC_SUFFICIENT: &str = "0:{\"a\":\"$@1\",\"q\":\"\",\"i\":false}\n1:{\"success\":true,\"subscription\":{\"subscriptionType\":\"FREE\",\"tier\":{\"tierId\":\"hatch_free\",\"name\":\"Muse Free\",\"tierCode\":\"HATCH_FREE\",\"isPaid\":false,\"rank\":0},\"usage\":{\"state\":\"METERED\",\"percentUsed\":0,\"resetsAt\":1797270182,\"quotaStatus\":\"SUFFICIENT\"},\"statusSubtitle\":\"Weekly limit resets on Dec 14\",\"topupBalance\":40000000,\"topupTotal\":40000000,\"topupRowValueLabel\":\"0% used (1B tokens left)\"}}";

/// GET /api/session mock — dibedakan dari nilai dummy di header
/// Cookie (seperti mock_probe):
/// - dummy-f = 401 (sesi mati) + Set-Cookie yang TIDAK BOLEH di-merge
///   (pengaman: respons non-2xx bukan sumber rotasi, §16).
/// - dummy-g = 200 tapi status "unavailable" (workspace tidak tersedia)
///   + Set-Cookie hatch_gw — rotasi dari respons non-"assigned" TETAP
///   disimpan (panen sebelum menilai status workspace, §16).
/// - dummy-a = 200 assigned + Set-Cookie hatch_gw ber-Expires 2027 —
///   header berubah, TAPI expires_at TIDAK BOLEH bergerak (hanya
///   expiry hatch_vml yang menggeser, §16).
/// - dummy-d = 200 assigned + Set-Cookie hatch_vml ber-Expires
///   2027-01-01 — expires_at HARUS geser ke tanggal itu (eksperimen Q3).
/// - cookie lain = 200 assigned tanpa Set-Cookie.
async fn mock_session(headers: HeaderMap) -> (StatusCode, HeaderMap, Json<serde_json::Value>) {
    // Bukti wire: probe sesi harus membawa fingerprint browser bersama.
    assert_eq!(
        headers.get("user-agent").and_then(|v| v.to_str().ok()),
        Some(BROWSER_UA),
        "probe sesi harus memakai UA Brave/macOS dari browser_headers()"
    );
    // Pencocokan harus pada hatch_sess ("hatch_sess=dummy-g"), BUKAN
    // substring "dummy-g" — "dummy-gw-..." ada di header SEMUA cookie.
    let cookie = headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut out = HeaderMap::new();
    if cookie.contains("hatch_sess=dummy-f") {
        out.insert(
            "set-cookie",
            "hatch_gw=dummy-gw-f2; Path=/".parse().unwrap(),
        );
        return (
            StatusCode::UNAUTHORIZED,
            out,
            Json(serde_json::json!({ "status": "unauthorized" })),
        );
    }
    if cookie.contains("hatch_sess=dummy-g") {
        out.insert(
            "set-cookie",
            "hatch_gw=dummy-gw-g2; Path=/".parse().unwrap(),
        );
        return (
            StatusCode::OK,
            out,
            Json(serde_json::json!({
                "status": "unavailable",
                "vm_state": "ready",
                "vm_id": "vm-mock"
            })),
        );
    }
    if cookie.contains("hatch_sess=dummy-a") {
        out.insert(
            "set-cookie",
            "hatch_gw=dummy-gw-a2; Expires=Fri, 01 Jan 2027 00:00:00 GMT; Path=/"
                .parse()
                .unwrap(),
        );
    }
    if cookie.contains("hatch_sess=dummy-d") {
        out.insert(
            "set-cookie",
            "hatch_vml=dummy-vml-d2; Expires=Fri, 01 Jan 2027 00:00:00 GMT; Path=/"
                .parse()
                .unwrap(),
        );
    }
    (
        StatusCode::OK,
        out,
        Json(serde_json::json!({
            "status": "assigned",
            "vm_state": "ready",
            "vm_id": "vm-mock"
        })),
    )
}

async fn mock_wake() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

/// Probe RSC: respons dibedakan dari nilai dummy di header Cookie —
/// dummy-a = kuota cukup, dummy-b = kuota habis, dummy-c = bentuk tak
/// dikenal (unknown). Cookie lain = cukup.
async fn mock_probe(headers: HeaderMap) -> (StatusCode, HeaderMap, String) {
    // Bukti wire: probe token harus membawa fingerprint browser bersama.
    assert_eq!(
        headers.get("user-agent").and_then(|v| v.to_str().ok()),
        Some(BROWSER_UA),
        "probe token harus memakai UA Brave/macOS dari browser_headers()"
    );
    let cookie = headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let body = if cookie.contains("dummy-b") {
        RSC_SUFFICIENT
            .replace("\"percentUsed\":0", "\"percentUsed\":100")
            .replace("\"quotaStatus\":\"SUFFICIENT\"", "\"quotaStatus\":\"EXCEEDED\"")
    } else if cookie.contains("dummy-c") {
        "0:{\"a\":\"x\"}\n".to_string()
    } else {
        RSC_SUFFICIENT.to_string()
    };
    let mut out = HeaderMap::new();
    out.insert("content-type", "text/x-component".parse().unwrap());
    (StatusCode::OK, out, body)
}

async fn start_mock_server() -> (u16, std::sync::Arc<MockState>) {
    let state = std::sync::Arc::new(MockState::default());
    let app = Router::new()
        .route("/thread/new", get(mock_thread_page))
        .route("/thread/{id}", get(mock_thread_page))
        // Varian P1–P4 (lihat mock_once_stale_page dkk).
        .route("/once-stale/thread/new", get(mock_once_stale_page))
        .route("/once-stale/thread/{id}", get(mock_thread_page))
        .route("/always-stale/thread/new", get(mock_always_stale_page))
        .route("/always-stale/thread/{id}", get(mock_thread_page))
        .route("/land/thread/new", get(mock_land_new_page))
        .route("/land/thread/{id}", get(mock_thread_page))
        // Varian Q1–Q6 (lihat mock_greet_page dkk).
        .route("/greet/thread/new", get(mock_greet_page))
        .route("/greet/thread/{id}", get(mock_thread_page))
        .route("/onboard/thread/new", get(mock_onboard_page))
        .route("/onboard/thread/{id}", get(mock_thread_page))
        .route("/onboard-static/thread/new", get(mock_onboard_static_page))
        .route("/onboard-static/thread/{id}", get(mock_thread_page))
        .route("/dialog/thread/new", get(mock_dialog_page))
        .route("/dialog/thread/{id}", get(mock_thread_page))
        .route("/no-user-bubble/thread/new", get(mock_no_user_bubble_page))
        .route("/no-user-bubble/thread/{id}", get(mock_no_user_bubble_page))
        .route("/__dialog-closed", post(mock_dialog_closed))
        .route("/__img/cat.png", get(mock_png))
        .route("/__next-thread-id", get(mock_next_thread_id))
        .route("/__prompt", post(mock_record_prompt))
        .route("/api/session", get(mock_session))
        .route("/api/hatch/vm/wake", post(mock_wake))
        .route("/", post(mock_probe))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock server");
    let port = listener.local_addr().expect("port mock").port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve mock");
    });
    (port, state)
}

// ---- PostgreSQL temp cluster (sebagai user postgres) ----

/// Penjaga cluster: Drop selalu menghentikan postgres + menghapus dir,
/// walau tes gagal/panic di tengah (mencegah cluster bocor).
struct ClusterGuard {
    dir: PathBuf,
}

impl Drop for ClusterGuard {
    fn drop(&mut self) {
        let bin = PathBuf::from("/usr/lib/postgresql/16/bin");
        let data = self.dir.join("data");
        let _ = std::process::Command::new("runuser")
            .args([
                "-u",
                "postgres",
                "--",
                &bin.join("pg_ctl").to_string_lossy(),
                "-D",
                &data.to_string_lossy(),
                "stop",
                "-m",
                "fast",
            ])
            .output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct TempPg {
    // Guard disimpan agar Drop-nya jalan saat TempPg didrop.
    _guard: ClusterGuard,
    url: String,
    pool: PgPool,
}

impl TempPg {
    /// None = PostgreSQL tidak tersedia di mesin ini (skip, bukan gagal).
    async fn start() -> Option<Self> {
        let bin = PathBuf::from("/usr/lib/postgresql/16/bin");
        for b in ["initdb", "pg_ctl", "psql"] {
            if !bin.join(b).exists() {
                eprintln!("SKIP e2e: {b} tidak ada di {bin:?}");
                return None;
            }
        }
        // Jalankan perintah PG sebagai user postgres (initdb menolak root).
        let as_pg = |prog: &str, args: &[String]| {
            let mut cmd = tokio::process::Command::new("runuser");
            cmd.arg("-u").arg("postgres").arg("--").arg(prog);
            for a in args {
                cmd.arg(a);
            }
            cmd
        };
        let dir = std::env::temp_dir().join(format!("aisenpai-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        // Dir harus bisa ditulis postgres.
        let _ = std::process::Command::new("chown")
            .args(["postgres:postgres", &dir.to_string_lossy()])
            .output();
        // Guard dibuat sedini mungkin: apa pun yang gagal sesudah ini,
        // cluster yang sudah jalan tetap dibersihkan.
        let guard = ClusterGuard { dir: dir.clone() };
        let port = 15432 + (std::process::id() % 400) as u16;
        let data = dir.join("data");
        let out = as_pg(
            &bin.join("initdb").to_string_lossy(),
            &[
                "-D".into(),
                data.to_string_lossy().into_owned(),
                "-U".into(),
                "postgres".into(),
                "--auth=trust".into(),
            ],
        )
        .output()
        .await
        .ok()?;
        if !out.status.success() {
            eprintln!(
                "SKIP e2e: initdb gagal: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            return None;
        }
        let out = as_pg(
            &bin.join("pg_ctl").to_string_lossy(),
            &[
                "-D".into(),
                data.to_string_lossy().into_owned(),
                "-l".into(),
                dir.join("log").to_string_lossy().into_owned(),
                "-o".into(),
                format!("-p {port} -k {} -c listen_addresses=127.0.0.1", dir.display()),
                "start".into(),
            ],
        )
        .output()
        .await
        .ok()?;
        if !out.status.success() {
            eprintln!(
                "SKIP e2e: pg_ctl start gagal: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            return None;
        }
        let admin_url = format!("postgres://postgres@127.0.0.1:{port}/postgres");
        let mut admin: Option<PgPool> = None;
        for _ in 0..50 {
            if let Ok(p) = PgPool::connect(&admin_url).await {
                admin = Some(p);
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let admin = admin?;
        // Cluster baru tiap run — CREATE DATABASE praktis selalu lolos;
        // bila gagal, psql di bawah akan gagal dan tes gagal (bukan skip:
        // ini bug, bukan alat yang hilang).
        let _ = sqlx::query("CREATE DATABASE aisenpai_e2e")
            .execute(&admin)
            .await;
        // psql jalan sebagai user postgres — ia TIDAK bisa membaca file di
        // bawah /home/hatch (izin home), jadi salin schema.sql ke temp dir
        // (file 644, bisa dibaca postgres).
        let schema_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("schema.sql");
        let schema_dst = dir.join("schema.sql");
        std::fs::copy(&schema_src, &schema_dst).expect("salin schema.sql ke temp dir");
        // fs::copy MEMPERTAHANKAN mode sumber (660 root) — postgres tidak
        // bisa baca; longgarkan eksplisit ke 644.
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&schema_dst, std::fs::Permissions::from_mode(0o644))
                .expect("chmod schema.sql temp");
        }
        let out = as_pg(
            &bin.join("psql").to_string_lossy(),
            &[
                "-h".into(),
                "127.0.0.1".into(),
                "-p".into(),
                port.to_string(),
                "-U".into(),
                "postgres".into(),
                "-d".into(),
                "aisenpai_e2e".into(),
                "-v".into(),
                "ON_ERROR_STOP=1".into(),
                "-f".into(),
                schema_dst.to_string_lossy().into_owned(),
            ],
        )
        .output()
        .await
        .expect("jalankan psql");
        assert!(
            out.status.success(),
            "psql schema gagal: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let url = format!("postgres://postgres@127.0.0.1:{port}/aisenpai_e2e");
        let pool = PgPool::connect(&url).await.ok()?;
        Some(Self {
            _guard: guard,
            url,
            pool,
        })
    }
}

/// Config tes dari env (diproteksi mutex — Config::from_env membaca env
/// proses yang dipakai bersama semua thread tes).
fn test_config(pg: &TempPg, mock_port: u16, chrome: &str, upload_dir: &PathBuf) -> Config {
    static ENV_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = ENV_GUARD.lock().unwrap();
    let key_b64 = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode([0u8; 32])
    };
    std::env::set_var("DATABASE_URL", &pg.url);
    std::env::set_var("UPLOAD_DIR", upload_dir);
    std::env::set_var("JWT_SECRET", "e2e-test-secret-yang-cukup-panjang-123456");
    std::env::set_var("OTP_PEPPER", "e2e-test-pepper-yang-cukup-panjang-123456");
    std::env::set_var("UPSTREAM_MODE", "native");
    std::env::set_var("COOKIE_ENC_KEY", key_b64);
    std::env::set_var("NATIVE_CHROMIUM_PATH", chrome);
    std::env::set_var("NATIVE_FIRST_TOKEN_TIMEOUT_SECS", "40");
    std::env::set_var("NATIVE_CHAT_TIMEOUT_SECS", "120");
    std::env::set_var(
        "MUSE_CHAT_URL",
        format!("http://127.0.0.1:{mock_port}/thread/new"),
    );
    std::env::set_var(
        "MUSE_SESSION_URL",
        format!("http://127.0.0.1:{mock_port}/api/session"),
    );
    std::env::set_var(
        "MUSE_WAKE_URL",
        format!("http://127.0.0.1:{mock_port}/api/hatch/vm/wake"),
    );
    std::env::set_var(
        "MUSE_TOKEN_PROBE_URL",
        format!("http://127.0.0.1:{mock_port}/"),
    );
    Config::from_env().expect("Config::from_env untuk tes e2e")
}

async fn insert_dummy_cookie(
    pool: &PgPool,
    key: &[u8; 32],
    label: &str,
    header: &str,
) -> uuid::Uuid {
    let (ct, nonce) = cookie_crypto::encrypt(key, header.as_bytes());
    let names = vec!["hatch_sess".to_string(), "hatch_vml".to_string()];
    let c = cookies::create_cookie(pool, label, false, &ct, nonce.as_slice(), &names, None)
        .await
        .expect("insert cookie dummy");
    c.id
}

/// Baca header tersimpan (dekripsi) — untuk menegaskan hasil merge.
/// Hanya dipakai tes; nilai dummy saja.
async fn stored_header(pool: &PgPool, key: &[u8; 32], id: uuid::Uuid) -> String {
    let (ct, nonce) = cookies::get_cookie_ciphertext(pool, id)
        .await
        .expect("ciphertext dummy harus ada");
    let bytes = cookie_crypto::decrypt(key, &nonce, &ct).expect("dekripsi dummy harus lolos");
    String::from_utf8(bytes).expect("header dummy harus UTF-8")
}

async fn count_audit(pool: &PgPool, action: &str, target_id: uuid::Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM audit_logs WHERE action = $1 AND target_id = $2",
    )
    .bind(action)
    .bind(target_id.to_string())
    .fetch_one(pool)
    .await
    .expect("hitung audit log")
}

/// Jalankan chat_stream sampai habis; kembalikan (raw SSE, jawaban teks).
async fn drain_chat(
    client: &NativeClient,
    messages: &[UpstreamMessage],
    ctx: &ChatContext,
) -> (String, String) {
    let mut stream = client
        .chat_stream(messages, ctx)
        .await
        .expect("chat_stream harus resolve (ada cookie sehat)");
    let mut raw = String::new();
    let mut answer = String::new();
    while let Some(item) = stream.next().await {
        let bytes = item.expect("stream chat tidak boleh error");
        raw.push_str(&String::from_utf8_lossy(&bytes));
    }
    for line in raw.lines() {
        let Some(data) = line.strip_prefix("data: ") else {
            continue;
        };
        if data == "[DONE]" {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
            if let Some(content) = v
                .get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("delta"))
                .and_then(|d| d.get("content"))
                .and_then(|c| c.as_str())
            {
                answer.push_str(content);
            }
        }
    }
    (raw, answer)
}

#[tokio::test]
async fn native_e2e_mock() {
    // Timeout keseluruhan — jangan pernah menggantung (CI/VM lambat).
    let res = tokio::time::timeout(Duration::from_secs(240), async {
        let Some(chrome) = detect_chromium_path(None) else {
            eprintln!("SKIP e2e: Chromium tidak ditemukan");
            return;
        };
        let Some(pg) = TempPg::start().await else {
            return; // Pesan skip sudah dicetak di start().
        };
        let (mock_port, mock_state) = start_mock_server().await;
        let upload_dir =
            std::env::temp_dir().join(format!("aisenpai-e2e-uploads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&upload_dir);
        std::fs::create_dir_all(&upload_dir).expect("buat upload dir tes");
        let cfg = Arc::new(test_config(&pg, mock_port, &chrome, &upload_dir));
        let key = cfg.cookie_enc_key.expect("COOKIE_ENC_KEY tes harus ada");

        // Tujuh cookie dummy: A cukup (+rotasi gw), B habis, C bentuk
        // tak dikenal, D rotasi vml ber-expiry 2027, E expiry <6 jam,
        // F sesi mati (401), G workspace tidak tersedia (200
        // non-"assigned" + rotasi).
        let a = insert_dummy_cookie(
            &pg.pool,
            &key,
            "e2e-A",
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
        )
        .await;
        let b = insert_dummy_cookie(
            &pg.pool,
            &key,
            "e2e-B",
            "hatch_sess=dummy-b; hatch_vml=dummy-vml-b; hatch_gw=dummy-gw-b",
        )
        .await;
        let c = insert_dummy_cookie(
            &pg.pool,
            &key,
            "e2e-C",
            "hatch_sess=dummy-c; hatch_vml=dummy-vml-c; hatch_gw=dummy-gw-c",
        )
        .await;
        let d = insert_dummy_cookie(
            &pg.pool,
            &key,
            "e2e-D",
            "hatch_sess=dummy-d; hatch_vml=dummy-vml-d; hatch_gw=dummy-gw-d",
        )
        .await;
        let e = insert_dummy_cookie(
            &pg.pool,
            &key,
            "e2e-E",
            "hatch_sess=dummy-e; hatch_vml=dummy-vml-e; hatch_gw=dummy-gw-e",
        )
        .await;
        let f = insert_dummy_cookie(
            &pg.pool,
            &key,
            "e2e-F",
            "hatch_sess=dummy-f; hatch_vml=dummy-vml-f; hatch_gw=dummy-gw-f",
        )
        .await;
        let g = insert_dummy_cookie(
            &pg.pool,
            &key,
            "e2e-G",
            "hatch_sess=dummy-g; hatch_vml=dummy-vml-g; hatch_gw=dummy-gw-g",
        )
        .await;
        // E: expiry dibuat dekat (<6 jam) untuk pengingat expiry.
        sqlx::query(
            "UPDATE upstream_cookies SET expires_at = now() + interval '2 hours' WHERE id = $1",
        )
        .bind(e)
        .execute(&pg.pool)
        .await
        .expect("set expiry E dekat");
        let expires_a_sebelum = cookies::get_cookie(&pg.pool, a)
            .await
            .unwrap()
            .expires_at;

        // 1. Health check: sesi hidup semua; probe token: A tetap aktif,
        //    B -> rate_limited, C -> tetap aktif (unknown tidak mengubah).
        let probed = run_health_check_once(&pg.pool, &cfg).await;
        assert_eq!(probed, 7, "health check harus mem-probe 7 cookie");
        assert_eq!(
            cookies::get_cookie(&pg.pool, a).await.unwrap().status,
            "active"
        );
        assert_eq!(
            cookies::get_cookie(&pg.pool, b).await.unwrap().status,
            "rate_limited"
        );
        assert_eq!(
            cookies::get_cookie(&pg.pool, c).await.unwrap().status,
            "active"
        );

        // 1b. Auto-rotasi (§16) — rotasi hatch_gw mengubah header
        // tersimpan; rotasi hatch_vml ber-expiry 2027 menggeser
        // expires_at; rotasi dari respons non-"assigned" tetap disimpan;
        // Set-Cookie dari respons 401 TIDAK di-merge.
        let header_a = stored_header(&pg.pool, &key, a).await;
        assert!(
            header_a.contains("hatch_gw=dummy-gw-a2"),
            "header A harus berisi gw hasil rotasi, dapat: {header_a}"
        );
        assert!(
            header_a.contains("hatch_sess=dummy-a")
                && header_a.contains("hatch_vml=dummy-vml-a"),
            "nama lain A harus utuh, dapat: {header_a}"
        );
        let row_a = cookies::get_cookie(&pg.pool, a).await.unwrap();
        assert_eq!(
            row_a.expires_at, expires_a_sebelum,
            "expiry gw TIDAK BOLEH menggeser expires_at"
        );
        assert!(
            row_a.last_rotation_names.contains(&"hatch_gw".to_string()),
            "last_rotation_names A harus mencatat hatch_gw"
        );
        let header_d = stored_header(&pg.pool, &key, d).await;
        assert!(
            header_d.contains("hatch_vml=dummy-vml-d2"),
            "header D harus berisi vml hasil rotasi, dapat: {header_d}"
        );
        let row_d = cookies::get_cookie(&pg.pool, d).await.unwrap();
        assert_eq!(
            row_d.expires_at,
            Some(
                chrono::DateTime::parse_from_rfc3339("2027-01-01T00:00:00Z")
                    .unwrap()
                    .with_timezone(&chrono::Utc)
            ),
            "expiry vml 2027 HARUS menggeser expires_at D"
        );
        assert_eq!(
            cookies::get_cookie(&pg.pool, g).await.unwrap().status,
            "blocked",
            "G 200 non-assigned -> blocked"
        );
        let header_g = stored_header(&pg.pool, &key, g).await;
        assert!(
            header_g.contains("hatch_gw=dummy-gw-g2"),
            "rotasi dari respons non-assigned TETAP disimpan, dapat: {header_g}"
        );
        assert_eq!(
            cookies::get_cookie(&pg.pool, f).await.unwrap().status,
            "dead",
            "F 401 -> dead"
        );
        let header_f = stored_header(&pg.pool, &key, f).await;
        assert!(
            !header_f.contains("dummy-gw-f2"),
            "Set-Cookie dari 401 TIDAK BOLEH di-merge, dapat: {header_f}"
        );
        assert!(
            header_f.contains("hatch_gw=dummy-gw-f"),
            "header F harus tetap seperti semula, dapat: {header_f}"
        );

        // 1c. Pengingat expiry (§16): E <6 jam -> flag + SATU audit
        // log; F mati -> SATU audit log. Siklus ke-2 tidak boleh
        // menambah audit (transisi/pertama-kali saja, jangan spam).
        let row_e = cookies::get_cookie(&pg.pool, e).await.unwrap();
        assert!(row_e.expires_soon, "E harus bertanda expires_soon");
        assert_eq!(
            count_audit(&pg.pool, "cookie.expiry_soon", e).await,
            1,
            "audit expiry_soon E harus tepat 1"
        );
        assert_eq!(
            count_audit(&pg.pool, "cookie.dead", f).await,
            1,
            "audit cookie.dead F harus tepat 1"
        );
        let probed2 = run_health_check_once(&pg.pool, &cfg).await;
        assert_eq!(probed2, 7, "siklus ke-2 tetap mem-probe 7 cookie");
        assert_eq!(
            count_audit(&pg.pool, "cookie.expiry_soon", e).await,
            1,
            "siklus ke-2 tidak boleh menambah audit expiry_soon"
        );
        assert_eq!(
            count_audit(&pg.pool, "cookie.dead", f).await,
            1,
            "siklus ke-2 tidak boleh menambah audit cookie.dead"
        );

        // 2. Probe token langsung via HTTP mock.
        let http = reqwest::Client::new();
        let probe_url = format!("http://127.0.0.1:{mock_port}/");
        let bal_a = check_token_balance(
            &http,
            Some(&probe_url),
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a",
        )
        .await;
        assert_eq!(bal_a.status, BalanceStatus::Sufficient);
        assert_eq!(bal_a.percent_used, Some(0.0));
        assert_eq!(bal_a.topup_balance, Some(40000000));
        let bal_b = check_token_balance(
            &http,
            Some(&probe_url),
            "hatch_sess=dummy-b; hatch_vml=dummy-vml-b",
        )
        .await;
        assert_eq!(bal_b.status, BalanceStatus::Exhausted);
        let bal_c = check_token_balance(
            &http,
            Some(&probe_url),
            "hatch_sess=dummy-c; hatch_vml=dummy-vml-c",
        )
        .await;
        assert_eq!(bal_c.status, BalanceStatus::Unknown);

        // 3. Chat native penuh lewat browser mock (sebagai tamu — tanpa
        //    user/conversation, pin tidak disimpan).
        let client = NativeClient::new(pg.pool.clone(), Arc::clone(&cfg));
        let ctx = ChatContext {
            user_id: None,
            role: "guest".to_string(),
            conversation_id: None,
            attempt_id: uuid::Uuid::new_v4(),
            guest_device_id: None,
            ephemeral: false,
            client_thread_id: None,
        };
        let messages = [UpstreamMessage {
            role: "user".to_string(),
            content: "halo, jawab singkat".to_string(),
        }];
        let mut stream = client
            .chat_stream(&messages, &ctx)
            .await
            .expect("chat_stream tamu harus resolve (ada cookie sehat)");
        let mut raw = String::new();
        let mut answer = String::new();
        while let Some(item) = stream.next().await {
            let bytes = item.expect("stream chat tidak boleh error");
            raw.push_str(&String::from_utf8_lossy(&bytes));
        }
        for line in raw.lines() {
            let Some(data) = line.strip_prefix("data: ") else {
                continue;
            };
            if data == "[DONE]" {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
                if let Some(content) = v
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("delta"))
                    .and_then(|d| d.get("content"))
                    .and_then(|c| c.as_str())
                {
                    answer.push_str(content);
                }
            }
        }
        assert!(
            raw.contains("data: [DONE]"),
            "stream harus ditutup [DONE], dapat: {raw}"
        );
        assert!(
            answer.contains("Halo dari mock!"),
            "jawaban harus berisi teks mock, dapat: {answer:?}"
        );

        // 4. Persistensi thread + gambar balasan (D14).
        // Conversation tamu (device "e2e-dev-1"). Counter id thread
        // mock: bagian 3 sudah memakai mock-thread-1 (kirim dari
        // /thread/new), jadi pesan 1 di sini mendapat mock-thread-2.
        let conv = crate::models::create_conversation(
            &pg.pool,
            None,
            Some("e2e-dev-1"),
            None,
            "tes thread",
            "muse-spark",
        )
        .await
        .expect("buat conversation tamu");
        let guest_ctx = |attempt: uuid::Uuid| ChatContext {
            user_id: None,
            role: "guest".to_string(),
            conversation_id: Some(conv.id),
            attempt_id: attempt,
            guest_device_id: Some("e2e-dev-1".to_string()),
            ephemeral: false,
            client_thread_id: None,
        };
        // 4a. Pesan 1 (multi-turn, thread baru): prompt = lipatan;
        // thread mock-thread-2 tersimpan; 3 gambar tersimpan (dedupe
        // src duplikat) + tertaut ke pesan asisten.
        let attempt1 = uuid::Uuid::new_v4();
        let msg1 = [
            UpstreamMessage {
                role: "user".to_string(),
                content: "siapa kamu?".to_string(),
            },
            UpstreamMessage {
                role: "assistant".to_string(),
                content: "saya Muse.".to_string(),
            },
            UpstreamMessage {
                role: "user".to_string(),
                content: "buatkan gambar kucin 2d".to_string(),
            },
        ];
        let (raw1, ans1) = drain_chat(&client, &msg1, &guest_ctx(attempt1)).await;
        assert!(raw1.contains("data: [DONE]"), "pesan 1 harus [DONE]");
        assert!(ans1.contains("Halo dari mock!"), "pesan 1: {ans1:?}");
        let prompts = mock_state.prompts.lock().await;
        assert_eq!(prompts.len(), 2, "prompt tercatat: 1 (bagian 3) + 1 ini");
        assert_eq!(
            prompts[1],
            "User:\nsiapa kamu?\n\nAssistant:\nsaya Muse.\n\nUser:\nbuatkan gambar kucin 2d",
            "thread baru: prompt harus lipatan multi-turn"
        );
        drop(prompts);
        let tid1 = crate::models::get_conversation_thread_id(&pg.pool, conv.id)
            .await
            .expect("baca thread");
        assert_eq!(tid1.as_deref(), Some("mock-thread-2"));
        let img_ids1 = client.take_assistant_images(attempt1).await;
        assert_eq!(
            img_ids1.len(),
            3,
            "3 gambar balasan harus tersimpan (https+data:+blob:, duplikat ter-dedupe), dapat: {img_ids1:?}"
        );
        for id in &img_ids1 {
            let row = crate::models::find_upload(&pg.pool, *id)
                .await
                .expect("cari upload")
                .expect("upload harus ada");
            assert_eq!(row.kind, "image");
            assert_eq!(row.mime, "image/png");
            assert_eq!(row.guest_device_id.as_deref(), Some("e2e-dev-1"));
            let bytes = tokio::fs::read(upload_dir.join(id.to_string()))
                .await
                .expect("baca file gambar di disk");
            assert_eq!(bytes, MOCK_PNG.to_vec(), "isi file harus PNG mock");
        }
        // Kaitkan ke pesan asisten (meniru route) -> muncul di payload
        // conversation (GET /api/conversations/:id).
        let mut tx = pg.pool.begin().await.expect("tx pesan asisten");
        let mid = crate::models::insert_message(
            &mut tx, conv.id, "assistant", &ans1, "muse-spark", 0, 0,
        )
        .await
        .expect("simpan pesan asisten");
        let rows: Vec<crate::models::UploadRow> = {
            let mut v = Vec::new();
            for id in &img_ids1 {
                v.push(
                    crate::models::find_upload(&pg.pool, *id)
                        .await
                        .expect("cari upload")
                        .expect("upload harus ada"),
                );
            }
            v
        };
        crate::models::link_attachments(&mut tx, mid, &rows)
            .await
            .expect("kaitkan gambar ke pesan asisten");
        tx.commit().await.expect("commit pesan asisten");
        let atts = crate::models::list_attachments_for_messages(&pg.pool, &[mid])
            .await
            .expect("muat lampiran");
        let list = atts.get(&mid).expect("lampiran pesan asisten");
        assert_eq!(list.len(), 3, "payload conversation harus membawa 3 gambar");
        assert!(
            list.iter().all(|a| a.kind == "image"),
            "semua lampiran harus kind image"
        );

        // 4b. Pesan 2 (conversation sama): HARUS memakai ulang thread
        // mock-thread-2 (bukan /thread/new) + prompt HANYA turn baru.
        let attempt2 = uuid::Uuid::new_v4();
        let msg2 = [
            UpstreamMessage {
                role: "user".to_string(),
                content: "siapa kamu?".to_string(),
            },
            UpstreamMessage {
                role: "assistant".to_string(),
                content: "saya Muse.".to_string(),
            },
            UpstreamMessage {
                role: "user".to_string(),
                content: "buatkan gambar kucin 2d".to_string(),
            },
            UpstreamMessage {
                role: "assistant".to_string(),
                content: ans1.clone(),
            },
            UpstreamMessage {
                role: "user".to_string(),
                content: "warnanya oranye ya".to_string(),
            },
        ];
        let (raw2, ans2) = drain_chat(&client, &msg2, &guest_ctx(attempt2)).await;
        assert!(raw2.contains("data: [DONE]"), "pesan 2 harus [DONE]");
        assert!(ans2.contains("Halo dari mock!"), "pesan 2: {ans2:?}");
        let prompts = mock_state.prompts.lock().await;
        assert_eq!(prompts.len(), 3);
        assert_eq!(
            prompts[2], "warnanya oranye ya",
            "thread lanjutan: prompt harus HANYA turn baru verbatim (tanpa lipat histori)"
        );
        drop(prompts);
        let tid2 = crate::models::get_conversation_thread_id(&pg.pool, conv.id)
            .await
            .expect("baca thread");
        assert_eq!(tid2.as_deref(), Some("mock-thread-2"), "thread tidak boleh berubah");
        let visited = mock_state.visited_paths.lock().await;
        let new_visits = visited.iter().filter(|p| p.as_str() == "/thread/new").count();
        // new_page + reload per attempt: bagian 3 (2) + pesan 1 (2) = 4;
        // pesan 2 TIDAK boleh menambah kunjungan /thread/new.
        assert_eq!(new_visits, 4, "pesan 2 tidak boleh membuka /thread/new, kunjungan: {visited:?}");
        let cont_visits = visited
            .iter()
            .filter(|p| p.as_str() == "/thread/mock-thread-2")
            .count();
        assert_eq!(
            cont_visits, 2,
            "pesan 2 harus navigasi ke /thread/mock-thread-2 (new_page+reload), kunjungan: {visited:?}"
        );
        drop(visited);
        let img_ids2 = client.take_assistant_images(attempt2).await;
        assert_eq!(img_ids2.len(), 3, "pesan 2 juga membawa 3 gambar");

        // 4c. Thread tersimpan hilang (mock redirect ke /thread/new):
        // fallback thread baru + id diperbarui + prompt lipatan lagi.
        crate::models::set_conversation_thread_id(&pg.pool, conv.id, "hilang-123")
            .await
            .expect("set thread hilang");
        let attempt3 = uuid::Uuid::new_v4();
        let msg3 = [
            UpstreamMessage {
                role: "user".to_string(),
                content: "siapa kamu?".to_string(),
            },
            UpstreamMessage {
                role: "assistant".to_string(),
                content: "saya Muse.".to_string(),
            },
            UpstreamMessage {
                role: "user".to_string(),
                content: "halo lagi".to_string(),
            },
        ];
        let (raw3, ans3) = drain_chat(&client, &msg3, &guest_ctx(attempt3)).await;
        assert!(raw3.contains("data: [DONE]"), "pesan 3 harus [DONE]");
        assert!(ans3.contains("Halo dari mock!"), "pesan 3: {ans3:?}");
        let prompts = mock_state.prompts.lock().await;
        assert_eq!(prompts.len(), 4);
        assert_eq!(
            prompts[3],
            "User:\nsiapa kamu?\n\nAssistant:\nsaya Muse.\n\nUser:\nhalo lagi",
            "thread hilang -> thread baru: prompt harus lipatan lagi"
        );
        drop(prompts);
        let tid3 = crate::models::get_conversation_thread_id(&pg.pool, conv.id)
            .await
            .expect("baca thread");
        assert_eq!(
            tid3.as_deref(),
            Some("mock-thread-3"),
            "id thread harus diperbarui ke thread baru"
        );
        let visited = mock_state.visited_paths.lock().await;
        assert!(
            visited.iter().any(|p| p == "/thread/hilang-123"),
            "browser harus mencoba thread tersimpan dulu, kunjungan: {visited:?}"
        );
        drop(visited);
        let img_ids3 = client.take_assistant_images(attempt3).await;
        assert_eq!(img_ids3.len(), 3, "pesan 3 juga membawa 3 gambar");

        let _ = std::fs::remove_dir_all(&upload_dir);
    })
    .await;
    assert!(res.is_ok(), "tes e2e kehabisan waktu 240 dtk");
}

// ---- Tes alokasi 0008 (ADR-017) — DB saja, tanpa Chromium/mock ----

async fn insert_test_user(pool: &PgPool, email: &str, role: &str) -> uuid::Uuid {
    sqlx::query_scalar::<_, uuid::Uuid>(
        "INSERT INTO users (email, role) VALUES ($1, $2::user_role) RETURNING id",
    )
    .bind(email)
    .bind(role)
    .fetch_one(pool)
    .await
    .expect("insert user tes")
}

async fn mark_guest(pool: &PgPool, id: uuid::Uuid) {
    sqlx::query("UPDATE upstream_cookies SET is_guest = TRUE WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .expect("tandai cookie tamu");
}

/// (D) cookie nol-pemakai dulu + (E) fallback tamu sesudah set habis +
/// helper status token / jejak pemakaian (migrasi 0008).
#[tokio::test]
async fn cookie_allocation_zero_user_and_guest_fallback() {
    let res = tokio::time::timeout(Duration::from_secs(120), async {
        let Some(pg) = TempPg::start().await else {
            return; // Pesan skip sudah dicetak di start().
        };
        let key = [0u8; 32];
        // schema.sql SUDAH membawa kolom/tabel 0008 — jalankan file
        // migrasi 0008 di atasnya untuk membuktikan idempotensi.
        let mig = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("migrations/0008_cookie_token_status.sql"),
        )
        .expect("baca migrasi 0008");
        sqlx::raw_sql(&mig)
            .execute(&pg.pool)
            .await
            .expect("migrasi 0008 harus lolos (idempotent di atas schema.sql)");
        sqlx::raw_sql(&mig)
            .execute(&pg.pool)
            .await
            .expect("migrasi 0008 jalan kedua harus tetap lolos");

        let a = insert_dummy_cookie(&pg.pool, &key, "t-A", "hatch_sess=t-a; hatch_vml=t-vml-a")
            .await;
        let b = insert_dummy_cookie(&pg.pool, &key, "t-B", "hatch_sess=t-b; hatch_vml=t-vml-b")
            .await;
        let g = insert_dummy_cookie(&pg.pool, &key, "t-G", "hatch_sess=t-g; hatch_vml=t-vml-g")
            .await;
        mark_guest(&pg.pool, g).await;

        // (D1) Free user pertama: pin = salah satu cookie nol-pemakai
        // (A/B) + assignment slot 1 ke cookie itu.
        let u_free = insert_test_user(&pg.pool, "free1@tes.local", "free").await;
        let pin1 = pool::pick_pin_for_new_conversation(&pg.pool, Some(u_free), "free")
            .await
            .expect("pick free1");
        assert!(
            pin1 == Some(a) || pin1 == Some(b),
            "free1 harus pin ke cookie nol-pemakai A/B, dapat: {pin1:?}"
        );
        let picked = pin1.unwrap();
        let asg1 = cookies::list_user_assignments(&pg.pool, u_free)
            .await
            .expect("assignment free1");
        assert_eq!(asg1.len(), 1, "free1 harus punya 1 assignment");
        assert_eq!(asg1[0].cookie_id, picked);
        assert_eq!(asg1[0].slot, 1);

        // (D2) VIP user: pin = cookie nol-pemakai yang tersisa (bukan
        // yang sudah dipakai free1) + assignment slot 1.
        let other = if picked == a { b } else { a };
        let u_vip = insert_test_user(&pg.pool, "vip1@tes.local", "vip").await;
        let pin2 = pool::pick_pin_for_new_conversation(&pg.pool, Some(u_vip), "vip")
            .await
            .expect("pick vip1");
        assert_eq!(
            pin2,
            Some(other),
            "vip1 harus pin ke cookie nol-pemakai tersisa"
        );
        let asg2 = cookies::list_user_assignments(&pg.pool, u_vip)
            .await
            .expect("assignment vip1");
        assert_eq!(asg2.len(), 1);
        assert_eq!(asg2[0].cookie_id, other);

        // (D3) Tidak ada cookie nol-pemakai: cookie C unassigned TAPI
        // 1 pinned conversation -> BUKAN nol-pemakai. Free user baru
        // jatuh ke logika set tetap lama (least-loaded -> C).
        let c = insert_dummy_cookie(&pg.pool, &key, "t-C", "hatch_sess=t-c; hatch_vml=t-vml-c")
            .await;
        let conv_c = crate::models::create_conversation(
            &pg.pool,
            Some(u_free),
            None,
            None,
            "pin C",
            "muse-spark",
        )
        .await
        .expect("conversation pin C");
        cookies::set_conversation_pin(&pg.pool, conv_c.id, c)
            .await
            .expect("pin C");
        let u_free2 = insert_test_user(&pg.pool, "free2@tes.local", "free").await;
        let pin3 = pool::pick_pin_for_new_conversation(&pg.pool, Some(u_free2), "free")
            .await
            .expect("pick free2");
        assert_eq!(
            pin3,
            Some(c),
            "tanpa cookie nol-pemakai, free2 harus jatuh ke set tetap (C)"
        );

        // (D4) Slot penuh: VIP dengan 5 assignment + cookie Z
        // nol-pemakai -> pin ke SET SENDIRI (slot 1, least-loaded),
        // BUKAN ke Z. Perbaikan 8 Des 2026: dulu pin Z tanpa syarat
        // — user dengan set penuh tidak boleh memakai cookie ke-2
        // lewat jalur nol-pemakai (produksi: free ter-assign "muse2"
        // tapi chat baru di-pin ke "muse 1.1"). Assignment tetap 5.
        let u_vip2 = insert_test_user(&pg.pool, "vip2@tes.local", "vip").await;
        let mut d_ids = Vec::new();
        for i in 1..=5 {
            let d = insert_dummy_cookie(
                &pg.pool,
                &key,
                &format!("t-D{i}"),
                &format!("hatch_sess=t-d{i}; hatch_vml=t-vml-d{i}"),
            )
            .await;
            cookies::add_assignment(&pg.pool, u_vip2, d, i, None)
                .await
                .expect("assignment vip2");
            d_ids.push(d);
        }
        let z = insert_dummy_cookie(&pg.pool, &key, "t-Z", "hatch_sess=t-z; hatch_vml=t-vml-z")
            .await;
        let pin4 = pool::pick_pin_for_new_conversation(&pg.pool, Some(u_vip2), "vip")
            .await
            .expect("pick vip2");
        assert_eq!(
            pin4,
            Some(d_ids[0]),
            "vip2 slot penuh harus pin ke set sendiri (slot 1), bukan Z"
        );
        let asg4 = cookies::list_user_assignments(&pg.pool, u_vip2)
            .await
            .expect("assignment vip2 sesudah pick");
        assert_eq!(asg4.len(), 5, "vip2 harus tetap 5 assignment (tanpa tambah)");
        assert!(
            !asg4.iter().any(|x| x.cookie_id == z),
            "Z tidak boleh masuk assignment vip2 yang slotnya penuh"
        );

        // (E1) Set habis (free, 1 slot) -> cadangan cookie tamu G.
        let s1 = d_ids[0];
        let u_free3 = insert_test_user(&pg.pool, "free3@tes.local", "free").await;
        cookies::add_assignment(&pg.pool, u_free3, s1, 1, None)
            .await
            .expect("assignment free3");
        let fb1 = pool::next_fallback_cookie(&pg.pool, Some(u_free3), "free", s1, &[s1])
            .await
            .expect("fallback free3");
        assert_eq!(fb1, Some(g), "set free habis -> cadangan cookie tamu G");

        // (E2) Set masih ada slot berikut (VIP slot 1 -> 2): tamu
        // TIDAK dipakai — fallback tetap dalam set.
        let u_vip3 = insert_test_user(&pg.pool, "vip3@tes.local", "vip").await;
        cookies::add_assignment(&pg.pool, u_vip3, d_ids[0], 1, None)
            .await
            .expect("assignment vip3/1");
        cookies::add_assignment(&pg.pool, u_vip3, d_ids[1], 2, None)
            .await
            .expect("assignment vip3/2");
        let fb2 = pool::next_fallback_cookie(
            &pg.pool,
            Some(u_vip3),
            "vip",
            d_ids[0],
            &[d_ids[0]],
        )
        .await
        .expect("fallback vip3");
        assert_eq!(fb2, Some(d_ids[1]), "VIP harus fallback ke slot 2, bukan tamu");

        // (E3) Pin di luar set (cookie nol-pemakai tanpa assignment):
        // fallback coba slot set yang belum dicoba dulu.
        let fb3 = pool::next_fallback_cookie(&pg.pool, Some(u_free3), "free", z, &[z])
            .await
            .expect("fallback pin luar set");
        assert_eq!(fb3, Some(s1), "pin luar set -> slot 1 set yang belum dicoba");

        // (E4) Set + tamu sudah dicoba semua -> None.
        let fb4 = pool::next_fallback_cookie(&pg.pool, Some(u_free3), "free", s1, &[s1, g])
            .await
            .expect("fallback habis");
        assert_eq!(fb4, None, "set + tamu sudah dicoba -> None");

        // (B) Status token: simpan + baca kembali lewat get_cookie.
        cookies::update_cookie_token_status(&pg.pool, a, Some(87), "sufficient", Some("0% used (1B tokens left)"))
            .await
            .expect("simpan status token A");
        let row_a = cookies::get_cookie(&pg.pool, a).await.expect("cookie A ada");
        assert_eq!(row_a.token_percent_used, Some(87));
        assert_eq!(row_a.token_status.as_deref(), Some("sufficient"));
        assert_eq!(
            row_a.token_label.as_deref(),
            Some("0% used (1B tokens left)")
        );
        assert!(
            row_a.token_checked_at.is_some(),
            "token_checked_at harus terisi"
        );
        // Label None = label lama dipertahankan, bukan ditimpa kosong.
        cookies::update_cookie_token_status(&pg.pool, a, None, "unknown", None)
            .await
            .expect("simpan status unknown A");
        let row_a2 = cookies::get_cookie(&pg.pool, a).await.expect("cookie A ada");
        assert_eq!(row_a2.token_percent_used, None);
        assert_eq!(row_a2.token_status.as_deref(), Some("unknown"));
        assert_eq!(
            row_a2.token_label.as_deref(),
            Some("0% used (1B tokens left)")
        );

        // (C) Jejak pemakaian: upsert chat_count + gabungan login_users.
        cookies::record_cookie_user_usage(&pg.pool, a, u_free)
            .await
            .expect("usage free1/A #1");
        cookies::record_cookie_user_usage(&pg.pool, a, u_free)
            .await
            .expect("usage free1/A #2");
        cookies::record_cookie_user_usage(&pg.pool, a, u_vip)
            .await
            .expect("usage vip1/A");
        let usage = cookies::list_cookie_user_usage(&pg.pool, a)
            .await
            .expect("list usage A");
        assert_eq!(usage.len(), 2, "usage A harus 2 user");
        let u_free_row = usage.iter().find(|r| r.user_id == u_free).expect("baris free1");
        assert_eq!(u_free_row.chat_count, 2, "chat_count free1 harus 2");
        // Gabungan: u_free ada di usage saja (pinned_conversations 0),
        // u_vip ada di pinned (conversation pin C? bukan — pin C milik
        // u_free; buat conversation u_vip pin A) + usage.
        let conv_a = crate::models::create_conversation(
            &pg.pool,
            Some(u_vip),
            None,
            None,
            "pin A",
            "muse-spark",
        )
        .await
        .expect("conversation pin A");
        cookies::set_conversation_pin(&pg.pool, conv_a.id, a)
            .await
            .expect("pin A");
        let login_users = cookies::list_cookie_login_users(&pg.pool, a)
            .await
            .expect("list login users A");
        assert_eq!(login_users.len(), 2, "login_users A harus 2 user (dedupe)");
        let vip_row = login_users
            .iter()
            .find(|r| r.user_id == u_vip)
            .expect("baris vip1");
        assert_eq!(
            vip_row.pinned_conversations, 1,
            "vip1 pinned_conversations harus 1"
        );
        assert!(vip_row.last_used.is_some());
        let free_row = login_users
            .iter()
            .find(|r| r.user_id == u_free)
            .expect("baris free1");
        assert_eq!(
            free_row.pinned_conversations, 0,
            "free1 hanya dari usage -> pinned 0"
        );
        assert!(free_row.last_used.is_some());
    })
    .await;
    assert!(res.is_ok(), "tes alokasi 0008 kehabisan waktu 120 dtk");
}

/// Perbaikan pin free 8 Des 2026 (Tugas A): user free dengan set
/// PENUH (1 assignment) + cookie unassigned sehat HARUS di-pin ke
/// cookie ASSIGNED-nya — bukan ke cookie unassigned (dulu: return
/// nol-pemakai tanpa syarat membuat chat baru free ter-assign "muse2"
/// tapi di-pin ke "muse 1.1"). User free dengan 0 assignment tetap
/// dapat cookie unassigned + assignment baru (jalur lama dipertahankan).
#[tokio::test]
async fn pin_free_set_penuh_tidak_pakai_unassigned() {
    let res = tokio::time::timeout(Duration::from_secs(120), async {
        let Some(pg) = TempPg::start().await else {
            return; // Pesan skip sudah dicetak di start().
        };
        let key = [0u8; 32];
        let x = insert_dummy_cookie(&pg.pool, &key, "t-X", "hatch_sess=t-x; hatch_vml=t-vml-x")
            .await;
        let y = insert_dummy_cookie(&pg.pool, &key, "t-Y", "hatch_sess=t-y; hatch_vml=t-vml-y")
            .await;

        // (a) Free dengan set penuh (1 assignment ke X) + Y unassigned
        // sehat -> pin HARUS X, dua kali berturut-turut; assignment
        // tetap 1 dan Y tidak pernah masuk set.
        let u_full = insert_test_user(&pg.pool, "free-full@tes.local", "free").await;
        cookies::add_assignment(&pg.pool, u_full, x, 1, None)
            .await
            .expect("assignment free-full/X");
        for _ in 0..2 {
            let pin = pool::pick_pin_for_new_conversation(&pg.pool, Some(u_full), "free")
                .await
                .expect("pick free-full");
            assert_eq!(
                pin,
                Some(x),
                "free set penuh harus pin ke cookie assigned (X), bukan unassigned (Y)"
            );
        }
        let asg_full = cookies::list_user_assignments(&pg.pool, u_full)
            .await
            .expect("assignment free-full sesudah pick");
        assert_eq!(asg_full.len(), 1, "free-full harus tetap 1 assignment");
        assert_eq!(asg_full[0].cookie_id, x);
        assert!(
            !asg_full.iter().any(|a| a.cookie_id == y),
            "Y tidak boleh masuk assignment free-full"
        );

        // (b) Free dengan 0 assignment -> tetap dapat Y (unassigned)
        // + assignment baru slot 1 ke Y.
        let u_empty = insert_test_user(&pg.pool, "free-empty@tes.local", "free").await;
        let pin_b = pool::pick_pin_for_new_conversation(&pg.pool, Some(u_empty), "free")
            .await
            .expect("pick free-empty");
        assert_eq!(
            pin_b,
            Some(y),
            "free 0 assignment harus pin ke cookie unassigned (Y)"
        );
        let asg_b = cookies::list_user_assignments(&pg.pool, u_empty)
            .await
            .expect("assignment free-empty sesudah pick");
        assert_eq!(asg_b.len(), 1, "free-empty harus dapat 1 assignment");
        assert_eq!(asg_b[0].cookie_id, y);
        assert_eq!(asg_b[0].slot, 1);
    })
    .await;
    assert!(res.is_ok(), "tes pin free kehabisan waktu 120 dtk");
}

/// E2E P1–P4 — gejala produksi 8 Des 2026: dua chat baru berbeda
/// dibalas teks basi yang IDENTIK dari thread kopi akun upstream.
/// Skenario memakai halaman mock bervarian (lihat mock_*_page):
/// - A: /once-stale/thread/new berisi bubble basi pada sajian pertama,
///   kosong sesudah navigasi ulang -> P2 pulih, P1 menjaga jawaban.
/// - B: /always-stale/thread/new SELALU berisi bubble basi -> P2
///   menyerah PageNotReady, prompt TIDAK BOLEH terkirim.
/// - C: /land/thread/new me-redirect ke thread lama akun (tanpa
///   bubble) -> chat berhasil, TAPI P3 melarang thread pra-kirim
///   dikunci ke conversation.
#[tokio::test]
async fn native_e2e_stale_bubble_p1p4() {
    let res = tokio::time::timeout(Duration::from_secs(240), async {
        let Some(chrome) = detect_chromium_path(None) else {
            eprintln!("SKIP e2e: Chromium tidak ditemukan");
            return;
        };
        let Some(pg) = TempPg::start().await else {
            return; // Pesan skip sudah dicetak di start().
        };
        let (mock_port, mock_state) = start_mock_server().await;
        let upload_dir =
            std::env::temp_dir().join(format!("aisenpai-e2e-p1p4-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&upload_dir);
        std::fs::create_dir_all(&upload_dir).expect("buat upload dir tes");
        let cfg = Arc::new(test_config(&pg, mock_port, &chrome, &upload_dir));
        let key = cfg.cookie_enc_key.expect("COOKIE_ENC_KEY tes harus ada");
        let _a = insert_dummy_cookie(
            &pg.pool,
            &key,
            "p1p4-A",
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
        )
        .await;

        let count_visits = |paths: &[String], want: &str| {
            paths.iter().filter(|p| p.as_str() == want).count()
        };

        // ---- Skenario A (P2 pulih + P1): sajian pertama berisi
        // bubble basi, sajian berikut kosong.
        let cfg_a = {
            let mut c = (*cfg).clone();
            c.muse_chat_url = format!("http://127.0.0.1:{mock_port}/once-stale/thread/new");
            Arc::new(c)
        };
        let client_a = NativeClient::new(pg.pool.clone(), Arc::clone(&cfg_a));
        let conv_a = crate::models::create_conversation(
            &pg.pool,
            None,
            Some("p1p4-dev-a"),
            None,
            "tes p2",
            "muse-spark",
        )
        .await
        .expect("buat conversation A");
        let ctx_a = ChatContext {
            user_id: None,
            role: "guest".to_string(),
            conversation_id: Some(conv_a.id),
            attempt_id: uuid::Uuid::new_v4(),
            guest_device_id: Some("p1p4-dev-a".to_string()),
            ephemeral: false,
            client_thread_id: None,
        };
        let (raw_a, answer_a) = drain_chat(
            &client_a,
            &[UpstreamMessage {
                role: "user".to_string(),
                content: "jelaskan fotosintesis dengan bahasa sederhana".to_string(),
            }],
            &ctx_a,
        )
        .await;
        assert!(
            raw_a.contains("data: [DONE]"),
            "skenario A harus [DONE], dapat: {raw_a}"
        );
        assert!(
            answer_a.contains("Halo dari mock!"),
            "skenario A harus berisi jawaban mock yang segar, dapat: {answer_a:?}"
        );
        assert!(
            !answer_a.contains("Seduh Senja"),
            "skenario A TIDAK BOLEH berisi teks basi kopi, dapat: {answer_a:?}"
        );
        let thread_a = crate::models::get_conversation_thread_id(&pg.pool, conv_a.id)
            .await
            .expect("baca thread A")
            .expect("skenario A harus mengikat thread baru");
        assert!(
            thread_a.starts_with("mock-thread-"),
            "thread A harus id baru dari mock, dapat: {thread_a}"
        );
        let visits_a =
            count_visits(&mock_state.visited_paths.lock().await, "/once-stale/thread/new");
        assert!(
            visits_a >= 2,
            "P2 harus navigasi ulang ke /thread/new (kunjungan >= 2), dapat: {visits_a}"
        );
        assert_eq!(
            mock_state.prompts.lock().await.last().map(String::as_str),
            Some("jelaskan fotosintesis dengan bahasa sederhana"),
            "prompt A harus terkirim verbatim sesudah navigasi ulang"
        );

        // ---- Skenario B (P2 PageNotReady): halaman SELALU berisi
        // bubble basi — prompt tidak boleh terkirim, outcome
        // PageNotReady, tanpa delta / ThreadResolved.
        let prompts_before = mock_state.prompts.lock().await.len();
        let cfg_b = {
            let mut c = (*cfg).clone();
            c.muse_chat_url = format!("http://127.0.0.1:{mock_port}/always-stale/thread/new");
            Arc::new(c)
        };
        let (btx, mut brx) = tokio::sync::mpsc::channel::<BrowserEvent>(64);
        let drain_b = tokio::spawn(async move {
            let mut deltas = 0usize;
            let mut resolved = 0usize;
            while let Some(ev) = brx.recv().await {
                match ev {
                    BrowserEvent::Delta(_) => deltas += 1,
                    BrowserEvent::ThreadResolved { .. } => resolved += 1,
                    BrowserEvent::Error { .. } => {}
                }
            }
            (deltas, resolved)
        });
        let req_b = BrowserChatRequest {
            prompt_new: "halo, jawab singkat",
            prompt_continue: None,
            stored_thread_id: None,
            page_url: &cfg_b.muse_chat_url,
            capture_images: false,
        };
        let result_b = run_browser_chat(
            &cfg_b,
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
            &req_b,
            btx,
        )
        .await
        .expect("run_browser_chat B tidak boleh error");
        let (deltas_b, resolved_b) = drain_b.await.expect("drain B");
        assert_eq!(
            result_b.outcome,
            BrowserOutcome::PageNotReady,
            "skenario B harus PageNotReady"
        );
        assert!(
            result_b.full_text.is_empty(),
            "skenario B full_text harus kosong"
        );
        assert_eq!(deltas_b, 0, "skenario B tidak boleh ada delta");
        assert_eq!(
            resolved_b, 0,
            "skenario B tidak boleh ada ThreadResolved (P2 sebelum 3b)"
        );
        assert_eq!(
            mock_state.prompts.lock().await.len(),
            prompts_before,
            "skenario B prompt TIDAK BOLEH terkirim ke halaman"
        );
        let visits_b = count_visits(
            &mock_state.visited_paths.lock().await,
            "/always-stale/thread/new",
        );
        assert!(
            visits_b >= 2,
            "P2 harus navigasi ulang sebelum menyerah (kunjungan >= 2), dapat: {visits_b}"
        );

        // ---- Skenario C (P3): /thread/new me-redirect ke thread lama
        // akun (tanpa bubble). Chat berhasil, TAPI conversation TIDAK
        // BOLEH terikat ke thread pra-kirim itu.
        let cfg_c = {
            let mut c = (*cfg).clone();
            c.muse_chat_url = format!("http://127.0.0.1:{mock_port}/land/thread/new");
            Arc::new(c)
        };
        let client_c = NativeClient::new(pg.pool.clone(), Arc::clone(&cfg_c));
        let conv_c = crate::models::create_conversation(
            &pg.pool,
            None,
            Some("p1p4-dev-c"),
            None,
            "tes p3",
            "muse-spark",
        )
        .await
        .expect("buat conversation C");
        let ctx_c = ChatContext {
            user_id: None,
            role: "guest".to_string(),
            conversation_id: Some(conv_c.id),
            attempt_id: uuid::Uuid::new_v4(),
            guest_device_id: Some("p1p4-dev-c".to_string()),
            ephemeral: false,
            client_thread_id: None,
        };
        let (raw_c, answer_c) = drain_chat(
            &client_c,
            &[UpstreamMessage {
                role: "user".to_string(),
                content: "siapa kamu?".to_string(),
            }],
            &ctx_c,
        )
        .await;
        assert!(
            raw_c.contains("data: [DONE]"),
            "skenario C harus [DONE], dapat: {raw_c}"
        );
        assert!(
            answer_c.contains("Halo dari mock!"),
            "skenario C harus berisi jawaban mock, dapat: {answer_c:?}"
        );
        let thread_c = crate::models::get_conversation_thread_id(&pg.pool, conv_c.id)
            .await
            .expect("baca thread C");
        assert!(
            thread_c.is_none(),
            "skenario C: thread pra-kirim TIDAK BOLEH dikunci ke conversation, dapat: {thread_c:?}"
        );
        let paths_c = mock_state.visited_paths.lock().await;
        assert!(
            paths_c.iter().any(|p| p == "/land/thread/new"),
            "skenario C harus mengunjungi /land/thread/new"
        );
        assert!(
            paths_c.iter().any(|p| p == "/land/thread/preexisting-1"),
            "skenario C harus mendarat di thread lama sesudah redirect"
        );
    })
    .await;
    assert!(res.is_ok(), "tes P1–P4 kehabisan waktu 240 dtk");
}

/// E2E Q1–Q6 — gejala produksi 8 Des 2026 (chat bf7c859c): prompt
/// fotosintesis dijawab greeting onboarding "Kamu mau memanggilku
/// apa? Kamu bisa mengubahnya kapan saja. Scout Astro Muse".
/// Skenario memakai halaman mock bervarian (lihat mock_*_page):
/// - A: /greet/thread/new — greeting render TELAT (600 ms sesudah
///   fokus, di jendela snapshot base) -> jawaban harus tetap "Halo
///   dari mock!", greeting TIDAK BOLEH muncul di jawaban.
/// - B: /onboard/thread/new — "jawaban" model ADALAH teks onboarding
///   -> outcome Onboarding (Q6), 0 delta, full_text kosong.
/// - C: /dialog/thread/new — dialog overlay [role=dialog] saat load
///   -> dialog harus ditutup (Q4) + chat tetap [DONE].
/// - D: /no-user-bubble/thread/new — kirim tanpa bubble user ->
///   Timeout di ~8 dtk (bukti server Q4), bukan deadline 40 dtk.
#[tokio::test]
async fn native_e2e_onboarding_q1q6() {
    let res = tokio::time::timeout(Duration::from_secs(240), async {
        let Some(chrome) = detect_chromium_path(None) else {
            eprintln!("SKIP e2e: Chromium tidak ditemukan");
            return;
        };
        let Some(pg) = TempPg::start().await else {
            return; // Pesan skip sudah dicetak di start().
        };
        let (mock_port, mock_state) = start_mock_server().await;
        let upload_dir =
            std::env::temp_dir().join(format!("aisenpai-e2e-q1q6-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&upload_dir);
        std::fs::create_dir_all(&upload_dir).expect("buat upload dir tes");
        let cfg = Arc::new(test_config(&pg, mock_port, &chrome, &upload_dir));
        let key = cfg.cookie_enc_key.expect("COOKIE_ENC_KEY tes harus ada");
        let _a = insert_dummy_cookie(
            &pg.pool,
            &key,
            "q1q6-A",
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
        )
        .await;

        // ---- Skenario A (Q1+Q2+Q3): greeting telat render.
        let cfg_a = {
            let mut c = (*cfg).clone();
            c.muse_chat_url = format!("http://127.0.0.1:{mock_port}/greet/thread/new");
            Arc::new(c)
        };
        let client_a = NativeClient::new(pg.pool.clone(), Arc::clone(&cfg_a));
        let conv_a = crate::models::create_conversation(
            &pg.pool,
            None,
            Some("q1q6-dev-a"),
            None,
            "tes greeting telat",
            "muse-spark",
        )
        .await
        .expect("buat conversation A");
        let ctx_a = ChatContext {
            user_id: None,
            role: "guest".to_string(),
            conversation_id: Some(conv_a.id),
            attempt_id: uuid::Uuid::new_v4(),
            guest_device_id: Some("q1q6-dev-a".to_string()),
            ephemeral: false,
            client_thread_id: None,
        };
        let (raw_a, answer_a) = drain_chat(
            &client_a,
            &[UpstreamMessage {
                role: "user".to_string(),
                content: "jelaskan fotosintesis dengan bahasa sederhana".to_string(),
            }],
            &ctx_a,
        )
        .await;
        assert!(
            raw_a.contains("data: [DONE]"),
            "skenario A harus [DONE], dapat: {raw_a}"
        );
        assert!(
            answer_a.contains("Halo dari mock!"),
            "skenario A harus berisi jawaban mock yang segar, dapat: {answer_a:?}"
        );
        assert!(
            !answer_a.contains("memanggilku apa"),
            "skenario A TIDAK BOLEH berisi teks greeting onboarding, dapat: {answer_a:?}"
        );

        // ---- Skenario B (Q3+Q6): jawaban = onboarding -> Onboarding.
        let cfg_b = {
            let mut c = (*cfg).clone();
            c.muse_chat_url = format!("http://127.0.0.1:{mock_port}/onboard/thread/new");
            // Deadline token pertama dipendekkan supaya tes tidak
            // menunggu 40 dtk penuh — outcome-nya yang dibuktikan.
            c.native_first_token_timeout_secs = 10;
            Arc::new(c)
        };
        let (btx, mut brx) = tokio::sync::mpsc::channel::<BrowserEvent>(64);
        let drain_b = tokio::spawn(async move {
            let mut deltas = 0usize;
            while let Some(ev) = brx.recv().await {
                if matches!(ev, BrowserEvent::Delta(_)) {
                    deltas += 1;
                }
            }
            deltas
        });
        let req_b = BrowserChatRequest {
            prompt_new: "jelaskan fotosintesis dengan bahasa sederhana",
            prompt_continue: None,
            stored_thread_id: None,
            page_url: &cfg_b.muse_chat_url,
            capture_images: false,
        };
        let started_b = std::time::Instant::now();
        let result_b = run_browser_chat(
            &cfg_b,
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
            &req_b,
            btx,
        )
        .await
        .expect("run_browser_chat B tidak boleh error");
        let deltas_b = drain_b.await.expect("drain B");
        assert_eq!(
            result_b.outcome,
            BrowserOutcome::Onboarding,
            "skenario B harus Onboarding (Q6), dapat: {:?}",
            result_b.outcome
        );
        assert!(
            result_b.full_text.is_empty(),
            "skenario B full_text harus kosong, dapat: {:?}",
            result_b.full_text
        );
        assert_eq!(deltas_b, 0, "skenario B tidak boleh ada delta");
        assert!(
            started_b.elapsed() < Duration::from_secs(25),
            "skenario B harus selesai dalam budget token pertama (10 dtk) + overhead, elapsed: {:?}",
            started_b.elapsed()
        );

        // ---- Skenario E (Q3 any-len): jawaban = teks statis layar
        // onboarding "Hubungkan aplikasi Anda ... Mau mulai dengan
        // menghubungkan Gmail?" (bukti Rams 19:56 WIB) -> Onboarding.
        let cfg_e = {
            let mut c = (*cfg).clone();
            c.muse_chat_url = format!("http://127.0.0.1:{mock_port}/onboard-static/thread/new");
            c.native_first_token_timeout_secs = 10;
            Arc::new(c)
        };
        let (etx, mut erx) = tokio::sync::mpsc::channel::<BrowserEvent>(64);
        let drain_e = tokio::spawn(async move {
            let mut deltas = 0usize;
            while let Some(ev) = erx.recv().await {
                if matches!(ev, BrowserEvent::Delta(_)) {
                    deltas += 1;
                }
            }
            deltas
        });
        let req_e = BrowserChatRequest {
            prompt_new: "kamu lagi apa",
            prompt_continue: None,
            stored_thread_id: None,
            page_url: &cfg_e.muse_chat_url,
            capture_images: false,
        };
        let started_e = std::time::Instant::now();
        let result_e = run_browser_chat(
            &cfg_e,
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
            &req_e,
            etx,
        )
        .await
        .expect("run_browser_chat E tidak boleh error");
        let deltas_e = drain_e.await.expect("drain E");
        assert_eq!(
            result_e.outcome,
            BrowserOutcome::Onboarding,
            "skenario E harus Onboarding (Q3 any-len), dapat: {:?}",
            result_e.outcome
        );
        assert!(
            result_e.full_text.is_empty(),
            "skenario E full_text harus kosong, dapat: {:?}",
            result_e.full_text
        );
        assert_eq!(deltas_e, 0, "skenario E tidak boleh ada delta");
        assert!(
            started_e.elapsed() < Duration::from_secs(25),
            "skenario E harus selesai dalam budget token pertama (10 dtk) + overhead, elapsed: {:?}",
            started_e.elapsed()
        );

        // ---- Skenario C (Q4): dialog overlay ditutup + chat [DONE].
        let cfg_c = {
            let mut c = (*cfg).clone();
            c.muse_chat_url = format!("http://127.0.0.1:{mock_port}/dialog/thread/new");
            Arc::new(c)
        };
        let client_c = NativeClient::new(pg.pool.clone(), Arc::clone(&cfg_c));
        let conv_c = crate::models::create_conversation(
            &pg.pool,
            None,
            Some("q1q6-dev-c"),
            None,
            "tes dialog",
            "muse-spark",
        )
        .await
        .expect("buat conversation C");
        let ctx_c = ChatContext {
            user_id: None,
            role: "guest".to_string(),
            conversation_id: Some(conv_c.id),
            attempt_id: uuid::Uuid::new_v4(),
            guest_device_id: Some("q1q6-dev-c".to_string()),
            ephemeral: false,
            client_thread_id: None,
        };
        let (raw_c, answer_c) = drain_chat(
            &client_c,
            &[UpstreamMessage {
                role: "user".to_string(),
                content: "siapa kamu?".to_string(),
            }],
            &ctx_c,
        )
        .await;
        assert!(
            raw_c.contains("data: [DONE]"),
            "skenario C harus [DONE], dapat: {raw_c}"
        );
        assert!(
            answer_c.contains("Halo dari mock!"),
            "skenario C harus berisi jawaban mock, dapat: {answer_c:?}"
        );
        assert!(
            *mock_state.dialog_closed.lock().await,
            "skenario C: tombol tutup dialog harus diklik (Q4)"
        );

        // ---- Skenario D (Q4): kirim tanpa bubble user -> Timeout ~8 dtk.
        let cfg_d = {
            let mut c = (*cfg).clone();
            c.muse_chat_url =
                format!("http://127.0.0.1:{mock_port}/no-user-bubble/thread/new");
            Arc::new(c)
        };
        let (dtx, mut drx) = tokio::sync::mpsc::channel::<BrowserEvent>(64);
        let drain_d = tokio::spawn(async move {
            let mut deltas = 0usize;
            while let Some(ev) = drx.recv().await {
                if matches!(ev, BrowserEvent::Delta(_)) {
                    deltas += 1;
                }
            }
            deltas
        });
        let req_d = BrowserChatRequest {
            prompt_new: "halo, jawab singkat",
            prompt_continue: None,
            stored_thread_id: None,
            page_url: &cfg_d.muse_chat_url,
            capture_images: false,
        };
        let started_d = std::time::Instant::now();
        let result_d = run_browser_chat(
            &cfg_d,
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
            &req_d,
            dtx,
        )
        .await
        .expect("run_browser_chat D tidak boleh error");
        let deltas_d = drain_d.await.expect("drain D");
        assert_eq!(
            result_d.outcome,
            BrowserOutcome::Timeout,
            "skenario D harus Timeout (bukti server Q4), dapat: {:?}",
            result_d.outcome
        );
        assert!(
            result_d.full_text.is_empty(),
            "skenario D full_text harus kosong"
        );
        assert_eq!(deltas_d, 0, "skenario D tidak boleh ada delta");
        assert!(
            started_d.elapsed() < Duration::from_secs(20),
            "skenario D harus Timeout di ~8 dtk (Q4), bukan deadline 40 dtk, elapsed: {:?}",
            started_d.elapsed()
        );
        assert_eq!(
            mock_state.prompts.lock().await.last().map(String::as_str),
            Some("halo, jawab singkat"),
            "skenario D: prompt HARUS terkirim (yang hilang adalah bukti servernya)"
        );

        let _ = std::fs::remove_dir_all(&upload_dir);
    })
    .await;
    assert!(res.is_ok(), "tes Q1–Q6 kehabisan waktu 240 dtk");
}

/// Log upstream (migrasi 0010, Tugas C): satu chat native yang Done
/// menulis TEPAT SATU baris `upstream_chat_logs` berisi prompt yang
/// dikirim + respons yang benar (bukan teks basi / greeting) + outcome
/// "done" + first_token_ms terisi + conversation + cookie terisi.
#[tokio::test]
async fn upstream_log_tertulis_saat_done() {
    let res = tokio::time::timeout(Duration::from_secs(180), async {
        let Some(chrome) = detect_chromium_path(None) else {
            eprintln!("SKIP e2e: Chromium tidak ditemukan");
            return;
        };
        let Some(pg) = TempPg::start().await else {
            return; // Pesan skip sudah dicetak di start().
        };
        // Migrasi 0010 di atas schema.sql (idempotent — jalan 2x).
        let mig = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("migrations/0010_upstream_chat_logs.sql"),
        )
        .expect("baca migrasi 0010");
        sqlx::raw_sql(&mig)
            .execute(&pg.pool)
            .await
            .expect("migrasi 0010 harus lolos (idempotent di atas schema.sql)");
        sqlx::raw_sql(&mig)
            .execute(&pg.pool)
            .await
            .expect("migrasi 0010 jalan kedua harus tetap lolos");

        let (mock_port, _mock_state) = start_mock_server().await;
        let upload_dir =
            std::env::temp_dir().join(format!("aisenpai-e2e-uplog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&upload_dir);
        std::fs::create_dir_all(&upload_dir).expect("buat upload dir tes");
        let cfg = Arc::new(test_config(&pg, mock_port, &chrome, &upload_dir));
        let key = cfg.cookie_enc_key.expect("COOKIE_ENC_KEY tes harus ada");
        let cookie_a = insert_dummy_cookie(
            &pg.pool,
            &key,
            "uplog-A",
            "hatch_sess=dummy-a; hatch_vml=dummy-vml-a; hatch_gw=dummy-gw-a",
        )
        .await;
        let client = NativeClient::new(pg.pool.clone(), Arc::clone(&cfg));
        let conv = crate::models::create_conversation(
            &pg.pool,
            None,
            Some("uplog-dev"),
            None,
            "tes log upstream",
            "muse-spark",
        )
        .await
        .expect("buat conversation tes log");
        let ctx = ChatContext {
            user_id: None,
            role: "guest".to_string(),
            conversation_id: Some(conv.id),
            attempt_id: uuid::Uuid::new_v4(),
            guest_device_id: Some("uplog-dev".to_string()),
            ephemeral: false,
            client_thread_id: None,
        };
        let (raw, answer) = drain_chat(
            &client,
            &[UpstreamMessage {
                role: "user".to_string(),
                content: "jelaskan fotosintesis dengan bahasa sederhana".to_string(),
            }],
            &ctx,
        )
        .await;
        assert!(
            raw.contains("data: [DONE]"),
            "chat log harus [DONE], dapat: {raw}"
        );
        assert!(
            answer.contains("Halo dari mock!"),
            "chat log harus berisi jawaban mock, dapat: {answer:?}"
        );

        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM upstream_chat_logs")
            .fetch_one(&pg.pool)
            .await
            .expect("hitung baris log");
        assert_eq!(n, 1, "tepat satu baris log per attempt Done");
        let row: (String, String, String, Option<i64>, Option<uuid::Uuid>, Option<uuid::Uuid>) =
            sqlx::query_as(
                "SELECT prompt_text, response_text, outcome, first_token_ms, \
                 conversation_id, cookie_id FROM upstream_chat_logs \
                 ORDER BY created_at DESC LIMIT 1",
            )
            .fetch_one(&pg.pool)
            .await
            .expect("baca baris log");
        assert_eq!(
            row.0, "jelaskan fotosintesis dengan bahasa sederhana",
            "prompt log harus prompt yang dikirim"
        );
        assert!(
            row.1.contains("Halo dari mock!"),
            "respons log harus berisi jawaban mock, dapat: {:?}",
            row.1
        );
        assert_eq!(row.2, "done", "outcome log harus done");
        assert!(row.3.is_some(), "first_token_ms harus terisi saat Done");
        assert_eq!(row.4, Some(conv.id), "conversation log harus conversation tes");
        assert_eq!(row.5, Some(cookie_a), "cookie log harus cookie attempt");

        let _ = std::fs::remove_dir_all(&upload_dir);
    })
    .await;
    assert!(res.is_ok(), "tes log upstream kehabisan waktu 180 dtk");
}
