//! Katalis Server (Rust/Axum) — server utama port 3000.
//! API native Rust + reverse proxy UI ke Next.js internal (127.0.0.1:3102).

mod admin_ops;
mod auth;
mod config;
mod core_auth;
mod error;
mod jsonutil;
mod pricing;
mod product_view;
mod proxy;
mod routes;
mod sse;
mod state;
mod store;
mod taxonomy;
mod thumbs;
mod types;
mod users;

use std::sync::Arc;

use axum::extract::{ConnectInfo, Request};
use axum::middleware::Next;
use axum::response::Response;
use tracing_subscriber::EnvFilter;

/// Tambahkan IP peer aktual (socket) ke x-forwarded-for sebelum request diproses.
/// Dengan ini, entri paling kanan XFF selalu berasal dari hop terpercaya terdekat
/// (gateway ini), sehingga pemalsuan header oleh klien tidak bisa melewati rate
/// limit maupun menipu pencatatan IP audit.
async fn inject_forwarded_peer(mut req: Request, next: Next) -> Response {
    if let Some(info) = req.extensions().get::<ConnectInfo<std::net::SocketAddr>>() {
        let peer = info.0.ip().to_string();
        let existing = req
            .headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let merged = match existing {
            Some(prev) => format!("{prev}, {peer}"),
            None => peer,
        };
        if let Ok(val) = axum::http::HeaderValue::from_str(&merged) {
            req.headers_mut().insert("x-forwarded-for", val);
        }
    }
    next.run(req).await
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = config::Config::load();
    let app = Arc::new(state::AppState::new(config.clone()));

    // Pastikan signing secret siap sebelum melayani trafik.
    if let Err(e) = auth::get_signing_secret(&config) {
        tracing::error!("Signing secret gagal dimuat: {:?}", e);
        return Err(anyhow::anyhow!("Signing secret gagal dimuat"));
    }

    let router = routes::build_router(app.clone())
        .layer(axum::middleware::from_fn(inject_forwarded_peer));

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], config.port));
    tracing::info!(
        "Katalis Rust server (engine native) berjalan di http://{} (UI proxy: {})",
        addr,
        config.internal_origin
    );

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
