// Config — semua nilai dari environment (.env di dev, env server di VPS).
// Secret (MUSE2API_KEY, JWT_SECRET, ...) TIDAK PERNAH hardcode di sini.

/// Konfigurasi satu provider OAuth (Google / GitHub).
/// `client_id`/`client_secret` OPSIONAL: bila kosong, endpoint OAuth
/// provider itu menjawab "belum dikonfigurasi" — server tetap jalan
/// (login email-OTP + API key tidak butuh OAuth).
/// URL endpoint bisa ditimpa lewat env (dipakai tes dengan provider
/// dummy lokal); default-nya URL resmi Google/GitHub.
#[derive(Debug, Clone)]
pub struct OAuthProviderConfig {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub auth_url: String,
    pub token_url: String,
    pub userinfo_url: String,
    /// GitHub saja: /user/emails (email bisa null di /user).
    pub emails_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OAuthConfig {
    pub google: OAuthProviderConfig,
    pub github: OAuthProviderConfig,
}

/// Konfigurasi Tokopay (Modul 7).
/// `merchant_id`/`secret` OPSIONAL: bila kosong, endpoint pembayaran
/// menjawab "belum dikonfigurasi" — server tetap jalan. API URL bisa
/// ditimpa lewat env (dipakai tes dengan Tokopay dummy lokal).
#[derive(Debug, Clone)]
pub struct TokopayConfig {
    pub merchant_id: Option<String>,
    pub secret: Option<String>,
    pub api_url: String,
}

/// Konfigurasi SMTP untuk kirim OTP.
/// Gmail: host smtp.gmail.com, port 587, STARTTLS, user + App Password.
/// Dummy lokal (tes): host 127.0.0.1, port 1025, use_tls=false, tanpa user/pass.
#[derive(Debug, Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub use_tls: bool,
}

/// Mode upstream chat (Modul 10, desain §11).
/// - `muse2api`: path lama — chat lewat service muse2api eksternal
///   (default sampai cutover Fase 4).
/// - `native`: client Rust langsung ke muse.ai lewat Chromium (CDP).
///   Fase 1: native masih stub; mode ini menolak start bila
///   COOKIE_ENC_KEY tidak ada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamMode {
    Muse2Api,
    Native,
}

impl UpstreamMode {
    pub fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "muse2api" => Ok(Self::Muse2Api),
            "native" => Ok(Self::Native),
            other => Err(format!(
                "UPSTREAM_MODE tidak dikenal: {other} (yang dikenal: muse2api, native)"
            )),
        }
    }
}

impl Default for UpstreamMode {
    fn default() -> Self {
        Self::Muse2Api
    }
}

/// Origin yang diizinkan — SATU sumber kebenaran untuk CORS (main.rs)
/// dan cek CSRF cookie auth (middleware/cookies.rs). Daftar ini sama
/// dengan predikat CORS lama; jangan ubah satu tanpa yang lain.
/// Selain domain yang didaftar, semua origin *.vercel.app diizinkan
/// (URL deployment Vercel punya sufiks acak per deployment).
pub fn is_allowed_origin(origin: &str) -> bool {
    matches!(
        origin,
        "https://app-premium.my.id"
            | "https://chat.app-premium.my.id"
            | "http://localhost:5173"
            | "http://127.0.0.1:5173"
            | "http://localhost:5174"
            | "http://127.0.0.1:5174"
    ) || origin.ends_with(".vercel.app")
}

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub app_base_url: String,
    /// Origin dashboard admin (URL bawaan Vercel). Dipakai OAuth
    /// `target=admin`: token dikembalikan ke origin ini, bukan web.
    pub admin_base_url: String,
    pub api_base_url: String,
    /// Rahasia JWT access token (15 menit). Wajib diisi — server tidak
    /// boleh jalan dengan secret default.
    pub jwt_secret: String,
    /// Pepper untuk hash OTP (SHA-256). Beda dengan JWT_SECRET.
    pub otp_pepper: String,
    pub smtp: SmtpConfig,
    /// Alamat upstream muse2api (server-side saja, jangan ke client).
    pub muse2api_base_url: String,
    /// Key admin upstream — JANGAN pernah ke client / log.
    /// Wajib diisi bila UPSTREAM_MODE=muse2api (modul 3); di mode native
    /// boleh kosong (service lama dimatikan setelah cutover, Fase 4).
    pub muse2api_key: Option<String>,
    // --- Modul 10: Native Upstream (§11) ---
    pub upstream_mode: UpstreamMode,
    /// Kunci enkripsi header cookie (AES-256-GCM, 32 byte, base64).
    /// Wajib bila UPSTREAM_MODE=native; dipakai juga oleh endpoint admin
    /// cookie + health check untuk mendekripsi header.
    pub cookie_enc_key: Option<[u8; 32]>,
    /// Jumlah maksimum request native yang berjalan bersamaan
    /// (1 cookie = max 1 request; default 4, RAM VPS 6 GB).
    /// Dipakai semaphore client native di Fase 2.
    #[allow(dead_code)]
    pub native_concurrency: usize,
    /// Path executable Chromium untuk client native (Fase 2).
    /// None = auto-detect (/usr/bin/google-chrome, /usr/bin/chromium,
    /// cache Playwright). Diisi lewat NATIVE_CHROMIUM_PATH bila perlu.
    pub native_chromium_path: Option<String>,
    /// Deadline token pertama (detik) di mode native (default 40).
    pub native_first_token_timeout_secs: u64,
    /// Timeout absolut satu chat native (detik, default 300).
    pub native_chat_timeout_secs: u64,
    /// URL thread baru muse.ai (override hanya untuk tes — mock lokal;
    /// default https://muse.ai/thread/new).
    pub muse_chat_url: String,
    /// URL probe sesi muse.ai (override hanya untuk tes; default
    /// https://muse.ai/api/session).
    pub muse_session_url: String,
    /// URL wake VM (override hanya untuk tes; default
    /// https://muse.ai/api/hatch/vm/wake).
    pub muse_wake_url: String,
    /// URL probe sisa token (Server Action RSC). None = produksi
    /// (https://muse.ai/); override hanya untuk tes (mock lokal).
    /// Tanpa ini, health check tidak bisa diuji offline.
    pub muse_token_probe_url: Option<String>,
    /// Kredensial OAuth Google/GitHub (opsional — lihat OAuthConfig).
    pub oauth: OAuthConfig,
    /// Kredensial Tokopay (opsional — lihat TokopayConfig).
    pub tokopay: TokopayConfig,
    /// Domain cookie sesi login (cookie auth, dual auth).
    /// None = host-only (dev localhost jalan); Some(".app-premium.my.id")
    /// = cookie dibagi antar-subdomain web + API di produksi.
    /// Diisi lewat env COOKIE_DOMAIN; titik di depan ditambahkan otomatis
    /// bila belum ada.
    pub cookie_domain: Option<String>,
    /// Direktori penyimpanan file lampiran chat (foto/video/file).
    /// Env UPLOAD_DIR; default /opt/aisenpai/uploads (dibuat installer).
    /// Nama file di dalamnya acak UUID (tanpa path traversal).
    pub upload_dir: std::path::PathBuf,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        // dotenvy::dotenv() dipanggil di main() sebelum ini.
        let database_url = std::env::var("DATABASE_URL")
            .map_err(|_| "DATABASE_URL belum diisi (lihat backend/.env.example)".to_string())?;
        let port = std::env::var("PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(3000);
        let app_base_url = std::env::var("APP_BASE_URL")
            .unwrap_or_else(|_| "https://app-premium.my.id".to_string());
        let admin_base_url = std::env::var("ADMIN_BASE_URL")
            .unwrap_or_else(|_| "https://aisenpai-teal.vercel.app".to_string());
        let api_base_url = std::env::var("API_BASE_URL")
            .unwrap_or_else(|_| "https://aisenpai2api.app-premium.my.id".to_string());
        let jwt_secret = std::env::var("JWT_SECRET").map_err(|_| {
            "JWT_SECRET belum diisi — buat string acak panjang, jangan pakai default".to_string()
        })?;
        if jwt_secret.len() < 32 {
            return Err("JWT_SECRET terlalu pendek (minimal 32 karakter)".to_string());
        }
        let otp_pepper = std::env::var("OTP_PEPPER").map_err(|_| {
            "OTP_PEPPER belum diisi — buat string acak lain, jangan sama dengan JWT_SECRET"
                .to_string()
        })?;
        let muse2api_base_url = std::env::var("MUSE2API_BASE_URL")
            .unwrap_or_else(|_| "https://muse2api.app-premium.my.id".to_string());
        // --- Modul 10: mode upstream + kunci enkripsi cookie ---
        let upstream_mode = match std::env::var("UPSTREAM_MODE") {
            Ok(v) => UpstreamMode::from_str(&v)?,
            Err(_) => UpstreamMode::default(),
        };
        let cookie_enc_key = match std::env::var("COOKIE_ENC_KEY") {
            Ok(v) if !v.trim().is_empty() => Some(crate::services::cookie_crypto::parse_key(&v)?),
            _ => None,
        };
        if upstream_mode == UpstreamMode::Native && cookie_enc_key.is_none() {
            return Err(
                "UPSTREAM_MODE=native butuh COOKIE_ENC_KEY (base64 32 byte) — buat dengan: \
                 openssl rand -base64 32, lalu isi di backend.env dan restart service"
                    .to_string(),
            );
        }
        let native_concurrency = std::env::var("NATIVE_CONCURRENCY")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v >= 1)
            .unwrap_or(4);
        let native_chromium_path = std::env::var("NATIVE_CHROMIUM_PATH").ok();
        let native_first_token_timeout_secs = std::env::var("NATIVE_FIRST_TOKEN_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v >= 5)
            .unwrap_or(40);
        let native_chat_timeout_secs = std::env::var("NATIVE_CHAT_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v >= 60)
            .unwrap_or(300);
        let muse_chat_url = std::env::var("MUSE_CHAT_URL")
            .unwrap_or_else(|_| "https://muse.ai/thread/new".to_string());
        let muse_session_url = std::env::var("MUSE_SESSION_URL")
            .unwrap_or_else(|_| "https://muse.ai/api/session".to_string());
        let muse_wake_url = std::env::var("MUSE_WAKE_URL")
            .unwrap_or_else(|_| "https://muse.ai/api/hatch/vm/wake".to_string());
        let muse_token_probe_url = std::env::var("MUSE_TOKEN_PROBE_URL").ok();
        let muse2api_key = std::env::var("MUSE2API_KEY").ok();
        // Cookie auth (dual auth): domain cookie sesi login.
        // Kosong = host-only (dev localhost). Produksi: .app-premium.my.id
        // (ditulis installer ke backend.env).
        let cookie_domain = std::env::var("COOKIE_DOMAIN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(|v| {
                if v.starts_with('.') {
                    v
                } else {
                    format!(".{v}")
                }
            });
        // Lampiran chat (foto/video/file): direktori penyimpanan file.
        // Default /opt/aisenpai/uploads (dibuat installer di VPS).
        // Di dev, isi UPLOAD_DIR di .env (mis. /tmp/aisenpai-uploads).
        let upload_dir = std::env::var("UPLOAD_DIR")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("/opt/aisenpai/uploads"));
        if upstream_mode == UpstreamMode::Muse2Api && muse2api_key.is_none() {
            return Err(
                "MUSE2API_KEY belum diisi — chat tidak bisa jalan tanpa key upstream \
                 (atau set UPSTREAM_MODE=native bila sudah cutover)"
                    .to_string(),
            );
        }
        let oauth = OAuthConfig {
            google: OAuthProviderConfig {
                client_id: std::env::var("GOOGLE_CLIENT_ID").ok(),
                client_secret: std::env::var("GOOGLE_CLIENT_SECRET").ok(),
                auth_url: std::env::var("GOOGLE_AUTH_URL")
                    .unwrap_or_else(|_| "https://accounts.google.com/o/oauth2/v2/auth".to_string()),
                token_url: std::env::var("GOOGLE_TOKEN_URL")
                    .unwrap_or_else(|_| "https://oauth2.googleapis.com/token".to_string()),
                userinfo_url: std::env::var("GOOGLE_USERINFO_URL").unwrap_or_else(|_| {
                    "https://openidconnect.googleapis.com/v1/userinfo".to_string()
                }),
                emails_url: None,
            },
            github: OAuthProviderConfig {
                client_id: std::env::var("GITHUB_CLIENT_ID").ok(),
                client_secret: std::env::var("GITHUB_CLIENT_SECRET").ok(),
                auth_url: std::env::var("GITHUB_AUTH_URL")
                    .unwrap_or_else(|_| "https://github.com/login/oauth/authorize".to_string()),
                token_url: std::env::var("GITHUB_TOKEN_URL")
                    .unwrap_or_else(|_| "https://github.com/login/oauth/access_token".to_string()),
                userinfo_url: std::env::var("GITHUB_USER_URL")
                    .unwrap_or_else(|_| "https://api.github.com/user".to_string()),
                emails_url: Some(
                    std::env::var("GITHUB_EMAILS_URL")
                        .unwrap_or_else(|_| "https://api.github.com/user/emails".to_string()),
                ),
            },
        };
        let tokopay = TokopayConfig {
            merchant_id: std::env::var("TOKOPAY_MERCHANT_ID").ok(),
            secret: std::env::var("TOKOPAY_SECRET_KEY").ok(),
            api_url: std::env::var("TOKOPAY_API_URL")
                .unwrap_or_else(|_| "https://api.tokopay.id".to_string()),
        };
        let smtp = SmtpConfig {
            host: std::env::var("SMTP_HOST").unwrap_or_else(|_| "smtp.gmail.com".to_string()),
            port: std::env::var("SMTP_PORT")
                .ok()
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(587),
            username: std::env::var("SMTP_USER").unwrap_or_default(),
            password: std::env::var("SMTP_PASS").unwrap_or_default(),
            use_tls: std::env::var("SMTP_TLS")
                .ok()
                .map(|v| v != "false" && v != "0")
                .unwrap_or(true),
        };
        Ok(Self {
            database_url,
            port,
            app_base_url,
            admin_base_url,
            api_base_url,
            jwt_secret,
            otp_pepper,
            smtp,
            muse2api_base_url,
            muse2api_key,
            upstream_mode,
            cookie_enc_key,
            native_concurrency,
            native_chromium_path,
            native_first_token_timeout_secs,
            native_chat_timeout_secs,
            muse_chat_url,
            muse_session_url,
            muse_wake_url,
            muse_token_probe_url,
            oauth,
            tokopay,
            cookie_domain,
            upload_dir,
        })
    }
}
