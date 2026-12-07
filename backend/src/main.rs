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

    // CORS untuk dua hosting web (keputusan Rams 8 Des 01:42 WIB):
    // web client (chat.app-premium.my.id) + dashboard admin
    // (admin.app-premium.my.id) — keduanya SvelteKit + Netlify, keduanya
    // manggil API ini dari browser. Dev lokal: Vite di 5173/5174.
    // Token dikirim lewat header Authorization, bukan cookie — jadi
    // tidak perlu allow_credentials.
    use tower_http::cors::{AllowOrigin, CorsLayer};
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list([
            "https://chat.app-premium.my.id".parse().unwrap(),
            "https://admin.app-premium.my.id".parse().unwrap(),
            "http://localhost:5173".parse().unwrap(),
            "http://127.0.0.1:5173".parse().unwrap(),
            "http://localhost:5174".parse().unwrap(),
            "http://127.0.0.1:5174".parse().unwrap(),
        ]))
        .allow_methods([
            axum::http::Method::GET,
            axum::http::Method::POST,
            axum::http::Method::DELETE,
            axum::http::Method::OPTIONS,
        ])
        .allow_headers([
            axum::http::header::AUTHORIZATION,
            axum::http::header::CONTENT_TYPE,
            "X-Device-Id".parse().unwrap(),
        ]);
    let app = routes::router(pool, cfg.clone()).layer(cors);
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
