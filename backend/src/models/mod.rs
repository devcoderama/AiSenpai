// Struct yang dipetakan ke tabel database (serde <-> SQLx).
// Modul 1 baru butuh Model; struct lain (User, Conversation, ...) menyusul
// di modul berikutnya — satu struct per tabel, namanya sama dengan tabel.

use sqlx::PgPool;

/// Satu baris dari tabel `models`.
/// Field `status`: "available" | "coming_soon" | "disabled".
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Model {
    pub slug: String,
    pub display_name: String,
    pub provider: String,
    pub status: String,
    pub sort_order: i32,
}

/// Ambil semua model, urutkan seperti di seed (muse-spark dulu).
/// Termasuk yang `coming_soon` — client BOLEH melihatnya, tapi TIDAK
/// BOLEH memilihnya (validasi itu ada di route chat, modul berikutnya).
pub async fn list_models(pool: &PgPool) -> Result<Vec<Model>, sqlx::Error> {
    sqlx::query_as::<_, Model>(
        // `status::text` wajib — kolomnya enum Postgres (`model_status`),
        // dan sqlx tidak bisa decode enum langsung ke String Rust.
        "SELECT slug, display_name, provider, status::text AS status, sort_order \
         FROM models ORDER BY sort_order ASC, slug ASC",
    )
    .fetch_all(pool)
    .await
}
