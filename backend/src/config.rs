// Config — semua nilai dari environment (.env di dev, env server di VPS).
// Secret (MUSE2API_KEY, JWT_SECRET, ...) TIDAK PERNAH hardcode di sini.
// Modul 1 baru memakai database_url + port; field lain dibaca sebagai
// Option supaya server tetap jalan sebelum OAuth/Tokopay diisi.

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub app_base_url: String,
    pub api_base_url: String,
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
        Ok(Self {
            database_url,
            port,
            app_base_url,
            api_base_url,
        })
    }
}
