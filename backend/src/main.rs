// AiSenpai backend — entrypoint.
// Modul 1: /healthz + /v1/models. Modul 2: auth email-OTP.
// Alur: baca .env -> Config -> konek Postgres -> pasang router -> serve.

mod auth;
mod config;
mod db;
mod error;
mod middleware;
mod models;
mod routes;
mod services;
mod tokens;

use std::net::SocketAddr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // .env hanya untuk dev lokal. Di VPS, env diisi systemd — dotenvy
    // tidak menemukan .env pun tidak apa-apa (makanya .ok()).
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt::init();

    let cfg = config::Config::from_env()?;
    tracing::info!("AiSenpai backend mulai — web: {}", cfg.app_base_url);

    let pool = db::create_pool(&cfg.database_url).await?;
    tracing::info!("terhubung ke Postgres");

    let app = routes::router(pool, cfg.clone());
    let addr = SocketAddr::from(([0, 0, 0, 0], cfg.port));
    tracing::info!(
        "mendengarkan di http://{addr}  (GET /healthz, GET /v1/models, POST /api/auth/*)"
    );

    let listener = tokio::net::TcpListener::bind(addr).await?;
    // into_make_service_with_connect_info: supaya handler bisa baca IP
    // client lewat ConnectInfo (dipakai hash IP tamu).
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
