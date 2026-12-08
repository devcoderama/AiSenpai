// Lampiran chat — upload + serve file (8 Des 2026, lihat docs/03 §2).
//   POST /api/uploads      -> multipart/form-data, satu file (field `file`)
//   GET  /api/uploads/:id -> sajikan file HANYA untuk pemilik
// Auth sama seperti chat: JWT cookie/Bearer ATAU tamu X-Device-Id.
// Serve juga menerima `?device=<device-id>` (untuk <img>/<video> tamu
// yang tidak bisa mengirim header). Bukan pemilik -> 404 (disamarkan).
// File disimpan di disk (UPLOAD_DIR), nama acak UUID; DB hanya metadata.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::{ConnectInfo, Multipart, Path, Query, State};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

use super::chat::{resolve_caller, Caller};
use super::AppState;
use crate::error::{AppError, AppResult};
use crate::middleware::{auth as auth_mw, cookies as cookies_mw, guest as guest_mw};
use crate::models;
use crate::services::uploads as up;

// ---------------------------------------------------------------------------
// POST /api/uploads
// ---------------------------------------------------------------------------

pub async fn upload(
    State(state): State<AppState>,
    connect_info: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    let connect_ip = Some(connect_info.0.ip().to_string());
    let caller = resolve_caller(&state, &headers, connect_ip, true).await?;
    // TAMU EPHEMERAL (migrasi 0006): upload DITOLAK. Upload adalah dua
    // langkah (file ditulis dulu, baru dikaitkan saat chat) — file tamu
    // pasti menetap di disk/DB sebelum chat, bahkan bila chat-nya tidak
    // pernah terjadi. Satu-satunya jaminan "tamu tidak menyimpan apa
    // pun" adalah menolak di depan, dengan error yang jelas.
    if matches!(caller, Caller::Guest { .. }) {
        return Err(AppError::BadRequest(
            "lampiran tidak tersedia untuk tamu (mode ephemeral): chat tamu tidak menyimpan file — login untuk mengirim lampiran".to_string(),
        ));
    }
    let (user_id, guest_device_id) = match &caller {
        Caller::User { user, .. } => (Some(user.id), None),
        Caller::Guest { device_id, .. } => (None, Some(device_id.clone())),
    };

    // Ambil field `file` pertama; field lain diabaikan.
    let mut file_field: Option<(Option<String>, Vec<u8>)> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("multipart tidak valid: {e}")))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let filename = field.file_name().map(|s| s.to_string());
        // Streaming dengan batas keras — jangan buffer tanpa batas.
        // Batas efektif diturunkan sesudah jenis diketahui dari magic
        // bytes (gambar >10 MB ditolak sebelum 100 MB terbuffer).
        let mut bytes: Vec<u8> = Vec::new();
        let mut limit = up::MAX_UPLOAD_BYTES;
        let mut sniffed: Option<&'static str> = None;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| AppError::BadRequest(format!("gagal membaca upload: {e}")))?
        {
            bytes.extend_from_slice(&chunk);
            if bytes.len() as u64 > limit {
                return Err(AppError::BadRequest(format!(
                    "file terlalu besar (maks {})",
                    up::format_size_id(limit)
                )));
            }
            if sniffed.is_none() && bytes.len() >= 64 {
                // Hanya magic biner yang dipakai di sini (teks baru
                // diputuskan di akhir, dari isi lengkap).
                if let Some(m) = up::sniff_mime(&bytes) {
                    if m != "text/plain" {
                        sniffed = Some(m);
                        limit = up::limit_for_kind(up::kind_for_mime(m));
                    }
                }
            }
        }
        file_field = Some((filename, bytes));
        break;
    }
    let Some((filename, bytes)) = file_field else {
        return Err(AppError::BadRequest(
            "field `file` wajib diisi".to_string(),
        ));
    };
    if bytes.is_empty() {
        return Err(AppError::BadRequest("file kosong".to_string()));
    }
    // Validasi akhir dari isi LENGKAP (teks polos baru diputuskan di sini).
    let mime = up::sniff_mime(&bytes);
    let raw_name = filename.as_deref().unwrap_or("file");
    let kind = up::validate_upload(raw_name, mime, bytes.len() as u64)
        .map_err(AppError::BadRequest)?;
    let mime = mime.expect("validate_upload lolos berarti mime ada");
    let filename = up::sanitize_filename(raw_name);

    // Tulis file dulu (nama = UUID), baru jejak DB; bila DB gagal,
    // hapus file supaya tidak yatim tanpa jejak.
    let id = Uuid::new_v4();
    tokio::fs::create_dir_all(&state.config.upload_dir)
        .await
        .map_err(|e| {
            AppError::Internal(format!("tidak bisa membuat direktori upload: {e}"))
        })?;
    let path = state.config.upload_dir.join(id.to_string());
    if let Err(e) = tokio::fs::write(&path, &bytes).await {
        return Err(AppError::Internal(format!(
            "tidak bisa menyimpan file: {e}"
        )));
    }
    if let Err(e) = models::create_upload(
        &state.pool,
        id,
        user_id,
        guest_device_id.as_deref(),
        &filename,
        mime,
        bytes.len() as i64,
        kind.as_str(),
    )
    .await
    {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(AppError::Internal(format!("database error: {e}")));
    }
    let meta = models::AttachmentMeta::from_upload_parts(
        id,
        &filename,
        mime,
        bytes.len() as i64,
        kind.as_str(),
    );
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "id": meta.id,
            "filename": meta.filename,
            "mime": meta.mime,
            "size": meta.size,
            "kind": meta.kind,
            "url": meta.url,
        })),
    ))
}

// ---------------------------------------------------------------------------
// GET /api/uploads/:id
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct ServeQuery {
    device: Option<String>,
}

/// Identitas untuk serve: Bearer/cookie dulu; lalu X-Device-Id;
/// lalu `?device=` (untuk <img>/<video> tamu tanpa header).
async fn identify_for_serve(
    state: &AppState,
    headers: &HeaderMap,
    query_device: Option<&str>,
) -> AppResult<(Option<Uuid>, Option<String>)> {
    if let Some((token, _)) = cookies_mw::extract_access_token(headers) {
        // Token ada tapi salah -> 401 (jangan diam-diam jadi tamu).
        let user = auth_mw::resolve_user(state, &token).await?;
        return Ok((Some(user.id), None));
    }
    if let Some(d) = guest_mw::device_id(headers) {
        return Ok((None, Some(d)));
    }
    if let Some(d) = query_device {
        if !d.trim().is_empty() {
            return Ok((None, Some(d.trim().to_string())));
        }
    }
    Err(AppError::Unauthorized)
}

/// Parse `Range: bytes=start-end` (satu range saja).
/// Kembali (start, end_inklusif, status). Range tidak valid ->
/// sajikan penuh (200) — browser mentolerir; range di luar ukuran -> 416.
fn parse_range(range: Option<&HeaderValue>, size: u64) -> (u64, u64, StatusCode) {
    let Some(v) = range.and_then(|h| h.to_str().ok()) else {
        return (0, size.saturating_sub(1), StatusCode::OK);
    };
    let Some(spec) = v.strip_prefix("bytes=") else {
        return (0, size.saturating_sub(1), StatusCode::OK);
    };
    let spec = spec.split(',').next().unwrap_or("").trim();
    let Some((start_s, end_s)) = spec.split_once('-') else {
        return (0, size.saturating_sub(1), StatusCode::OK);
    };
    // "bytes=-500" (suffix) tidak didukung — sajikan penuh.
    if start_s.is_empty() {
        return (0, size.saturating_sub(1), StatusCode::OK);
    }
    let Ok(start) = start_s.parse::<u64>() else {
        return (0, size.saturating_sub(1), StatusCode::OK);
    };
    if start >= size {
        return (0, 0, StatusCode::RANGE_NOT_SATISFIABLE);
    }
    let end = if end_s.is_empty() {
        size - 1
    } else {
        match end_s.parse::<u64>() {
            Ok(e) => e.min(size - 1),
            Err(_) => size - 1,
        }
    };
    if end < start {
        return (0, size.saturating_sub(1), StatusCode::OK);
    }
    (start, end, StatusCode::PARTIAL_CONTENT)
}

/// Stream 64 KB per chunk dari file (tanpa memuat seluruh file ke RAM).
fn file_stream(
    file: tokio::fs::File,
    remaining: u64,
) -> impl futures_util::Stream<Item = Result<bytes::Bytes, std::io::Error>> {
    futures_util::stream::unfold((file, remaining), |(mut f, mut left)| async move {
        if left == 0 {
            return None;
        }
        let n = left.min(64 * 1024) as usize;
        let mut buf = vec![0u8; n];
        match f.read_exact(&mut buf).await {
            Ok(_) => {
                left -= n as u64;
                Some((Ok(bytes::Bytes::from(buf)), (f, left)))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    })
}

pub async fn serve(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<ServeQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let (user_id, device_id) =
        identify_for_serve(&state, &headers, q.device.as_deref()).await?;
    let row = models::find_upload(&state.pool, id)
        .await?
        .ok_or_else(|| AppError::NotFound("lampiran tidak ditemukan".to_string()))?;
    let owned = match (user_id, row.user_id) {
        (Some(uid), Some(ruid)) => uid == ruid,
        _ => false,
    } || match (device_id.as_deref(), row.guest_device_id.as_deref()) {
        (Some(d), Some(rd)) => d == rd,
        _ => false,
    };
    if !owned {
        // Sengaja 404 (bukan 403) — jangan bocorkan keberadaan file.
        return Err(AppError::NotFound("lampiran tidak ditemukan".to_string()));
    }
    let path = state.config.upload_dir.join(id.to_string());
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| AppError::NotFound("lampiran tidak ditemukan".to_string()))?;
    let size = meta.len();
    let (start, end, status) = parse_range(headers.get(header::RANGE), size);
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        return Ok((
            status,
            [
                (header::CONTENT_RANGE, format!("bytes */{size}")),
                (header::ACCEPT_RANGES, "bytes".to_string()),
            ],
            Body::empty(),
        )
            .into_response());
    }
    let mut file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| AppError::NotFound("lampiran tidak ditemukan".to_string()))?;
    file.seek(std::io::SeekFrom::Start(start))
        .await
        .map_err(|e| AppError::Internal(format!("gagal membaca file: {e}")))?;
    let len = end - start + 1;
    let kind = up::kind_for_mime(&row.mime);
    let disposition = match kind {
        up::AttachmentKind::Image | up::AttachmentKind::Video => "inline".to_string(),
        up::AttachmentKind::File => {
            // Nama aman ASCII untuk header (non-ASCII -> '_').
            let safe: String = row
                .filename
                .chars()
                .map(|c| if c.is_ascii() && !c.is_control() { c } else { '_' })
                .collect();
            format!("attachment; filename=\"{safe}\"")
        }
    };
    let mut resp = Response::new(Body::from_stream(file_stream(file, len)));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&row.mime).unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .unwrap_or(HeaderValue::from_static("attachment")),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{size}"))
                .unwrap_or(HeaderValue::from_static("bytes */*")),
        );
    }
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;

    use axum::routing::post;
    use axum::Router;
    use sqlx::PgPool;

    use crate::config::{
        Config, OAuthConfig, OAuthProviderConfig, SmtpConfig, TokopayConfig, UpstreamMode,
    };

    /// PNG palsu — cukup magic 8 byte untuk sniffing + body bebas.
    const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nisi-png-palsu-untuk-tes";

    /// Bangun body multipart manual (reqwest tanpa fitur multipart).
    fn multipart_body(boundary: &str, filename: &str, mime: &str, bytes: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        b.extend_from_slice(bytes);
        b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        b
    }

    /// Mock muse2api: POST /v1/chat/completions (stream + non-stream).
    async fn mock_completions(Json(body): Json<serde_json::Value>) -> Response {
        if body.get("stream").and_then(|v| v.as_bool()) == Some(true) {
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"halo\"}}]}\n\ndata: [DONE]\n\n";
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                sse.to_string(),
            )
                .into_response()
        } else {
            Json(serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": "halo dari mock"}}]
            }))
            .into_response()
        }
    }

    async fn start_mock_muse2api() -> u16 {
        let app = Router::new().route("/v1/chat/completions", post(mock_completions));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock muse2api");
        let port = listener.local_addr().expect("port mock").port();
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve mock");
        });
        port
    }

    /// Penjaga cluster: Drop selalu menghentikan postgres + menghapus dir,
    /// walau tes gagal/panic (pola sama seperti native/e2e_test.rs).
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
        _guard: ClusterGuard,
        url: String,
        pool: PgPool,
        dir: PathBuf,
    }

    impl TempPg {
        /// None = PostgreSQL tidak tersedia di mesin ini (skip, bukan gagal).
        async fn start() -> Option<Self> {
            let bin = PathBuf::from("/usr/lib/postgresql/16/bin");
            for b in ["initdb", "pg_ctl", "psql"] {
                if !bin.join(b).exists() {
                    eprintln!("SKIP e2e upload: {b} tidak ada di {bin:?}");
                    return None;
                }
            }
            let as_pg = |prog: &str, args: &[String]| {
                let mut cmd = tokio::process::Command::new("runuser");
                cmd.arg("-u").arg("postgres").arg("--").arg(prog);
                for a in args {
                    cmd.arg(a);
                }
                cmd
            };
            let dir =
                std::env::temp_dir().join(format!("aisenpai-upload-e2e-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).ok()?;
            let _ = std::process::Command::new("chown")
                .args(["postgres:postgres", &dir.to_string_lossy()])
                .output();
            let guard = ClusterGuard { dir: dir.clone() };
            // Basis port BERBEDA dari tes e2e native (15432 + pid%400):
            // kedua tes jalan paralel dalam satu proses (pid sama) —
            // basis sama = berebut satu port, salah satu pg_ctl gagal
            // start (flake yang lama tertutup "SKIP").
            let port = 15832 + (std::process::id() % 400) as u16;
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
                    "SKIP e2e upload: initdb gagal: {}",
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
                    "SKIP e2e upload: pg_ctl start gagal: {}",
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
            let _ = sqlx::query("CREATE DATABASE aisenpai_upload_e2e")
                .execute(&admin)
                .await;
            // psql (sebagai postgres) tidak bisa membaca /home/hatch —
            // salin schema + migrasi ke temp dir (644).
            let mut files = vec!["schema.sql".to_string()];
            for n in ["0001_init", "0002_native_upstream", "0003_cookie_rotation", "0004_uploads"]
            {
                files.push(format!("migrations/{n}.sql"));
            }
            let mut dsts = Vec::new();
            for f in &files {
                let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(f);
                let dst = dir.join(f.replace('/', "_"));
                std::fs::copy(&src, &dst).expect("salin sql ke temp dir");
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o644))
                        .expect("chmod sql temp");
                }
                dsts.push(dst);
            }
            for dst in &dsts {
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
                        "aisenpai_upload_e2e".into(),
                        "-v".into(),
                        "ON_ERROR_STOP=1".into(),
                        "-q".into(),
                        "-f".into(),
                        dst.to_string_lossy().into_owned(),
                    ],
                )
                .output()
                .await
                .expect("jalankan psql");
                assert!(
                    out.status.success(),
                    "psql {} gagal: {}",
                    dst.display(),
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            let url = format!("postgres://postgres@127.0.0.1:{port}/aisenpai_upload_e2e");
            let pool = PgPool::connect(&url).await.ok()?;
            Some(Self {
                _guard: guard,
                url,
                pool,
                dir,
            })
        }
    }

    /// Config tes — dibangun langsung (tanpa env proses, supaya tidak
    /// bentrok dengan tes lain yang juga menyetel env).
    fn test_config(pg: &TempPg, upload_dir: PathBuf, mock_port: u16) -> Config {
        let no_oauth = || OAuthProviderConfig {
            client_id: None,
            client_secret: None,
            auth_url: "http://127.0.0.1/x".to_string(),
            token_url: "http://127.0.0.1/x".to_string(),
            userinfo_url: "http://127.0.0.1/x".to_string(),
            emails_url: None,
        };
        Config {
            database_url: pg.url.clone(),
            port: 0,
            app_base_url: "http://127.0.0.1".to_string(),
            admin_base_url: "http://127.0.0.1".to_string(),
            api_base_url: "http://127.0.0.1".to_string(),
            jwt_secret: "e2e-upload-secret-yang-cukup-panjang-123456".to_string(),
            otp_pepper: "e2e-upload-pepper-yang-cukup-panjang-123456".to_string(),
            smtp: SmtpConfig {
                host: "127.0.0.1".to_string(),
                port: 1025,
                username: String::new(),
                password: String::new(),
                use_tls: false,
            },
            muse2api_base_url: format!("http://127.0.0.1:{mock_port}"),
            muse2api_key: Some("dummy-key".to_string()),
            upstream_mode: UpstreamMode::Muse2Api,
            cookie_enc_key: None,
            native_concurrency: 4,
            native_chromium_path: None,
            native_first_token_timeout_secs: 40,
            native_chat_timeout_secs: 120,
            muse_chat_url: "http://127.0.0.1/x".to_string(),
            muse_session_url: "http://127.0.0.1/x".to_string(),
            muse_wake_url: "http://127.0.0.1/x".to_string(),
            muse_token_probe_url: None,
            oauth: OAuthConfig {
                google: no_oauth(),
                github: no_oauth(),
            },
            tokopay: TokopayConfig {
                merchant_id: None,
                secret: None,
                api_url: "http://127.0.0.1/x".to_string(),
            },
            cookie_domain: None,
            upload_dir,
        }
    }

    #[tokio::test]
    async fn uploads_e2e_guest_ephemeral() {
        // Tamu EPHEMERAL (migrasi 0006): upload tamu DITOLAK 400,
        // chat tamu dengan lampiran DITOLAK 400, chat teks tamu jalan
        // TANPA menyimpan apa pun (conversation_id null, daftar
        // conversation kosong, GET conversation 404).
        let res = tokio::time::timeout(Duration::from_secs(180), async {
            let Some(pg) = TempPg::start().await else {
                return; // Pesan skip sudah dicetak di start().
            };
            // 1. Migrasi 0004 + 0006 idempotent: jalankan 2x.
            let mig4 = std::fs::read_to_string(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations/0004_uploads.sql"),
            )
            .expect("baca 0004");
            sqlx::raw_sql(&mig4)
                .execute(&pg.pool)
                .await
                .expect("0004 pertama");
            sqlx::raw_sql(&mig4)
                .execute(&pg.pool)
                .await
                .expect("0004 kedua (idempotent)");
            let mig6 = std::fs::read_to_string(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations/0006_guest_ephemeral.sql"),
            )
            .expect("baca 0006");
            sqlx::raw_sql(&mig6)
                .execute(&pg.pool)
                .await
                .expect("0006 pertama");
            sqlx::raw_sql(&mig6)
                .execute(&pg.pool)
                .await
                .expect("0006 kedua (idempotent)");
            let n: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM information_schema.tables \
                 WHERE table_name IN ('uploads','message_attachments','cookie_guest_seen','guest_ephemeral_sessions')",
            )
            .fetch_one(&pg.pool)
            .await
            .expect("hitung tabel");
            assert_eq!(n, 4, "keempat tabel harus ada sesudah 2x jalan");

            // 2. Server nyata + mock muse2api.
            let mock_port = start_mock_muse2api().await;
            let upload_dir = pg.dir.join("uploads");
            let cfg = test_config(&pg, upload_dir.clone(), mock_port);
            let app = crate::routes::router(pg.pool.clone(), cfg);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind server tes");
            let port = listener.local_addr().expect("port server").port();
            tokio::spawn(async move {
                axum::serve(
                    listener,
                    app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await
                .expect("serve server tes");
            });
            let base = format!("http://127.0.0.1:{port}");
            let http = reqwest::Client::new();
            let dev1 = "test-device-1";

            // 3. Upload PNG sebagai tamu -> 400 (ephemeral, bukan 201).
            let up1 = http
                .post(format!("{base}/api/uploads"))
                .header("X-Device-Id", dev1)
                .header(
                    "Content-Type",
                    "multipart/form-data; boundary=BOUNDARY1",
                )
                .body(multipart_body("BOUNDARY1", "kucing.png", "image/png", PNG_BYTES))
                .send()
                .await
                .expect("POST upload png tamu");
            assert_eq!(up1.status(), 400, "upload tamu harus ditolak 400 (ephemeral)");
            let n_up: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM uploads")
                .fetch_one(&pg.pool)
                .await
                .expect("hitung uploads");
            assert_eq!(n_up, 0, "tidak boleh ada baris uploads tamu");

            // 4. Chat tamu dengan lampiran -> 400.
            let chat_att = http
                .post(format!("{base}/api/chat"))
                .header("X-Device-Id", dev1)
                .json(&serde_json::json!({
                    "conversation_id": null,
                    "model": "muse-spark",
                    "messages": [{"role": "user", "content": "lihat foto ini"}],
                    "attachments": ["00000000-0000-0000-0000-000000000001"],
                    "stream": false,
                }))
                .send()
                .await
                .expect("POST chat tamu + lampiran");
            assert_eq!(
                chat_att.status(),
                400,
                "chat tamu dengan lampiran harus ditolak 400"
            );

            // 5. Chat teks tamu (sesi ephemeral baru) -> 200,
            //    conversation_id null, jawaban mock tampil.
            let chat = http
                .post(format!("{base}/api/chat"))
                .header("X-Device-Id", dev1)
                .json(&serde_json::json!({
                    "conversation_id": null,
                    "model": "muse-spark",
                    "messages": [{"role": "user", "content": "halo"}],
                    "ephemeral_session_id": "sesi-tes-1",
                    "stream": false,
                }))
                .send()
                .await
                .expect("POST chat tamu");
            assert_eq!(chat.status(), 200, "chat teks tamu harus 200");
            let chat: serde_json::Value = chat.json().await.expect("json chat");
            assert!(
                chat.get("conversation_id").map(|v| v.is_null()).unwrap_or(false),
                "conversation_id tamu harus null, dapat: {chat}"
            );
            assert_eq!(chat["choices"][0]["message"]["content"], "halo dari mock");

            // 6. Turn lanjutan sesi yang sama (riwayat dikirim client)
            //    -> 200 lagi, dan TIDAK memakan jatah baru: jatah tamu
            //    tetap 1 (bukan 2) di jendela ini.
            let chat2 = http
                .post(format!("{base}/api/chat"))
                .header("X-Device-Id", dev1)
                .json(&serde_json::json!({
                    "conversation_id": null,
                    "model": "muse-spark",
                    "messages": [
                        {"role": "user", "content": "halo"},
                        {"role": "assistant", "content": "halo dari mock"},
                        {"role": "user", "content": "lanjut"}
                    ],
                    "ephemeral_session_id": "sesi-tes-1",
                    "stream": false,
                }))
                .send()
                .await
                .expect("POST chat tamu turn 2");
            assert_eq!(chat2.status(), 200, "turn lanjutan sesi sama harus 200");

            // 7. TIDAK ADA yang tersimpan: conversations/messages kosong,
            //    daftar conversation tamu kosong, GET conversation 404.
            let n_conv: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations")
                .fetch_one(&pg.pool)
                .await
                .expect("hitung conversations");
            assert_eq!(n_conv, 0, "tidak boleh ada conversation tamu tersimpan");
            let n_msg: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
                .fetch_one(&pg.pool)
                .await
                .expect("hitung messages");
            assert_eq!(n_msg, 0, "tidak boleh ada pesan tamu tersimpan");
            let list = http
                .get(format!("{base}/api/conversations"))
                .header("X-Device-Id", dev1)
                .send()
                .await
                .expect("GET daftar conversation tamu");
            assert_eq!(list.status(), 200);
            let list: serde_json::Value = list.json().await.expect("json daftar");
            assert_eq!(
                list["data"].as_array().map(|a| a.len()).unwrap_or(99),
                0,
                "daftar conversation tamu harus kosong"
            );
            let get_one = http
                .get(format!("{base}/api/conversations/00000000-0000-0000-0000-000000000001"))
                .header("X-Device-Id", dev1)
                .send()
                .await
                .expect("GET conversation tamu");
            assert_eq!(get_one.status(), 404, "GET conversation tamu harus 404");

            // 8. Sesi ephemeral tercatat (1 baris), jatah tetap 1.
            let n_sess: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM guest_ephemeral_sessions")
                    .fetch_one(&pg.pool)
                    .await
                    .expect("hitung sesi ephemeral");
            assert_eq!(n_sess, 1, "satu sesi ephemeral harus tercatat sekali");
            let n_lim: i64 = sqlx::query_scalar(
                "SELECT COALESCE(SUM(chat_count), 0) FROM guest_limits",
            )
            .fetch_one(&pg.pool)
            .await
            .expect("hitung jatah");
            assert_eq!(n_lim, 1, "dua turn satu sesi hanya memakan 1 jatah");
        })
        .await;
        assert!(res.is_ok(), "tes upload e2e timeout");
    }
}
