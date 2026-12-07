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

    // Modul 10: health check cookie upstream (observe-only, tiap 15 menit).
    // Hanya jalan bila COOKIE_ENC_KEY ada — tanpa kunci, endpoint cookie
    // menolak dengan pesan jelas dan tidak ada yang diprobe.
    if cfg.cookie_enc_key.is_some() {
        let hp = pool.clone();
        let hc = std::sync::Arc::new(cfg.clone());
        tokio::spawn(async move {
            crate::services::native::health::health_check_loop(hp, hc).await;
        });
        tracing::info!("health check cookie upstream aktif (tiap 15 menit)");
    } else {
        tracing::info!("health check cookie nonaktif (COOKIE_ENC_KEY belum diisi)");
    }

    // CORS untuk dua hosting web (keputusan Rams 8 Des 01:42 WIB):
    // web client (app-premium.my.id) + dashboard admin
    // (aisenpai-teal.vercel.app, URL bawaan Vercel — domain custom
    // admin.app-premium.my.id dilepas 8 Des 06:34 WIB) — keduanya
    // SvelteKit di Vercel (keputusan Rams 8 Des 04:12 WIB), keduanya
    // manggil API ini dari browser. Dev lokal: Vite di 5173/5174.
    // Token dikirim lewat header Authorization, bukan cookie — jadi
    // tidak perlu allow_credentials.
    // Selain domain custom, semua origin *.vercel.app diizinkan:
    // URL deployment Vercel punya sufiks acak per deployment
    // (mis. aisenpai-ef19wk8r4-smilans-projects.vercel.app), jadi
    // tidak bisa didaftar satu-satu. API tetap butuh JWT/API key
    // untuk endpoint ber-auth; endpoint tamu memang publik by design.
    use tower_http::cors::{AllowOrigin, CorsLayer};
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(
            |origin: &axum::http::HeaderValue, _| {
                let Ok(origin) = origin.to_str() else {
                    return false;
                };
                matches!(
                    origin,
                    "https://app-premium.my.id"
                        | "https://chat.app-premium.my.id"
                        | "http://localhost:5173"
                        | "http://127.0.0.1:5173"
                        | "http://localhost:5174"
                        | "http://127.0.0.1:5174"
                ) || origin.ends_with(".vercel.app")
            },
        ))
        .allow_methods([
            axum::http::Method::GET,
            axum::http::Method::POST,
            axum::http::Method::PATCH,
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
