// Config — semua nilai dari environment (.env di dev, env server di VPS).
// Secret (MUSE2API_KEY, JWT_SECRET, ...) TIDAK PERNAH hardcode di sini.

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

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub app_base_url: String,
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
    /// Wajib diisi sebelum chat dipakai (modul 3).
    pub muse2api_key: String,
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
            .unwrap_or_else(|_| "https://chat.app-premium.my.id".to_string());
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
        let muse2api_key = std::env::var("MUSE2API_KEY").map_err(|_| {
            "MUSE2API_KEY belum diisi — chat tidak bisa jalan tanpa key upstream".to_string()
        })?;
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
            api_base_url,
            jwt_secret,
            otp_pepper,
            smtp,
            muse2api_base_url,
            muse2api_key,
        })
    }
}
