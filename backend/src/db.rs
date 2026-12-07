// Koneksi database — satu PgPool dipakai semua route (PgPool itu Clone,
// jadi aman dibagikan lewat AppState).

use std::time::Duration;

use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

pub async fn create_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(5)
        // Timeout pendek itu penting: tanpa ini, saat Postgres mati,
        // `SELECT 1` di /healthz menggantung ~30 detik (default sqlx)
        // sebelum mengembalikan 503. Dengan acquire_timeout 3 detik,
        // healthz gagal cepat dan memberi 503 dalam hitungan detik.
        .acquire_timeout(Duration::from_secs(3))
        .connect(database_url)
        .await
}
