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
use axum::response::Html;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use sqlx::PgPool;

use crate::config::Config;
use crate::models::cookies;
use crate::services::cookie_crypto;
use crate::services::native::browser::detect_chromium_path;
use crate::services::native::client::NativeClient;
use crate::services::native::health::run_health_check_once;
use crate::services::native::token_probe::{check_token_balance, BalanceStatus};
use crate::services::upstream::{ChatContext, UpstreamMessage};

// ---- Mock halaman thread (selector asli §1.4) ----
// POLL_JS membaca bubble terakhir `div[class*="hatch-chat-groupable-bubble"]`
// yang mengandung class `hatch-agent-bubble-bg`, dan menganggap tombol Stop
// "terlihat" selama elemen `[data-testid="hatch-composer-stop-button"]`
// ADA di DOM — jadi mock MENGHAPUS elemennya saat streaming selesai
// (bukan sekadar menyembunyikan dengan CSS).
const MOCK_THREAD_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>mock muse.ai</title></head>
<body><main>
<div id="chat"></div>
<textarea placeholder="Tanya apa saja"></textarea>
<button data-testid="hatch-composer-send-button">Kirim</button>
</main>
<script>
const chunks = ["Halo ", "dari ", "mock!"];
document.querySelector('[data-testid="hatch-composer-send-button"]').addEventListener('click', () => {
  const bubble = document.createElement('div');
  bubble.className = 'hatch-chat-groupable-bubble hatch-agent-bubble-bg';
  document.getElementById('chat').appendChild(bubble);
  const stop = document.createElement('button');
  stop.setAttribute('data-testid', 'hatch-composer-stop-button');
  stop.textContent = 'Stop';
  document.body.appendChild(stop);
  let i = 0;
  const timer = setInterval(() => {
    if (i < chunks.length) { bubble.textContent += chunks[i]; i++; }
    else { clearInterval(timer); stop.remove(); }
  }, 150);
});
</script></body></html>"#;

// ---- Mock RSC probe (format sama dengan contoh teramati Rams, §15) ----
const RSC_SUFFICIENT: &str = "0:{\"a\":\"$@1\",\"q\":\"\",\"i\":false}\n1:{\"success\":true,\"subscription\":{\"subscriptionType\":\"FREE\",\"tier\":{\"tierId\":\"hatch_free\",\"name\":\"Muse Free\",\"tierCode\":\"HATCH_FREE\",\"isPaid\":false,\"rank\":0},\"usage\":{\"state\":\"METERED\",\"percentUsed\":0,\"resetsAt\":1797270182,\"quotaStatus\":\"SUFFICIENT\"},\"statusSubtitle\":\"Weekly limit resets on Dec 14\",\"topupBalance\":40000000,\"topupTotal\":40000000,\"topupRowValueLabel\":\"0% used (1B tokens left)\"}}";

async fn mock_thread_page() -> Html<&'static str> {
    Html(MOCK_THREAD_HTML)
}

async fn mock_session() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "assigned",
        "vm_state": "ready",
        "vm_id": "vm-mock"
    }))
}

async fn mock_wake() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

/// Probe RSC: respons dibedakan dari nilai dummy di header Cookie —
/// dummy-a = kuota cukup, dummy-b = kuota habis, dummy-c = bentuk tak
/// dikenal (unknown). Cookie lain = cukup.
async fn mock_probe(headers: HeaderMap) -> (StatusCode, HeaderMap, String) {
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

async fn start_mock_server() -> u16 {
    let app = Router::new()
        .route("/thread/new", get(mock_thread_page))
        .route("/api/session", get(mock_session))
        .route("/api/hatch/vm/wake", post(mock_wake))
        .route("/", post(mock_probe));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock server");
    let port = listener.local_addr().expect("port mock").port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve mock");
    });
    port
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
fn test_config(pg: &TempPg, mock_port: u16, chrome: &str) -> Config {
    static ENV_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = ENV_GUARD.lock().unwrap();
    let key_b64 = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode([0u8; 32])
    };
    std::env::set_var("DATABASE_URL", &pg.url);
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
        let mock_port = start_mock_server().await;
        let cfg = Arc::new(test_config(&pg, mock_port, &chrome));
        let key = cfg.cookie_enc_key.expect("COOKIE_ENC_KEY tes harus ada");

        // Tiga cookie dummy: A cukup, B habis, C bentuk tak dikenal.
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

        // 1. Health check: sesi hidup semua; probe token: A tetap aktif,
        //    B -> rate_limited, C -> tetap aktif (unknown tidak mengubah).
        let probed = run_health_check_once(&pg.pool, &cfg).await;
        assert_eq!(probed, 3, "health check harus mem-probe 3 cookie");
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
    })
    .await;
    assert!(res.is_ok(), "tes e2e kehabisan waktu 240 dtk");
}
