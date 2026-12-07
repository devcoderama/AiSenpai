// AiSenpai backend — entrypoint.
// TODO (langkah 1 di docs/05-code-structure.md §5):
//   1. baca Config dari env (config.rs)
//   2. buat PgPool (db.rs)
//   3. pasang router (routes/mod.rs) + /healthz
//   4. serve di 0.0.0.0:3000 (atau PORT dari env)

mod auth;
mod config;
mod db;
mod error;
mod middleware;
mod models;
mod routes;
mod services;
mod tokens;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();
    // TODO: implementasi menyusul — saat ini binary hanya compile-check.
    // Jalankan `cargo check` untuk memastikan kerangka + dependensi benar.
    println!("AiSenpai backend — kerangka saja, lihat docs/05-code-structure.md");
}
