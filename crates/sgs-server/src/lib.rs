use std::io;
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::path::PathBuf;

use axum::extract::State;
use axum::http::Uri;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use sgs_core::PROTOCOL_VERSION;
use socket2::{Domain, Protocol, Socket, Type};

use crate::protocol::HealthResponse;

pub mod protocol;
mod static_assets;
mod ws;

#[derive(Clone, Debug, Default)]
pub struct ServerConfig {
    pub web_dir: Option<PathBuf>,
}

#[derive(Clone)]
struct AppState {
    web_dir: Option<PathBuf>,
}

pub fn build_router(config: ServerConfig) -> Router {
    let state = AppState {
        web_dir: config.web_dir,
    };

    Router::new()
        .route("/api/health", get(health_handler))
        .route("/ws", get(ws::ws_handler))
        .fallback(spa_fallback_handler)
        .with_state(state)
}

async fn health_handler() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        protocol_version: PROTOCOL_VERSION,
    })
}

async fn spa_fallback_handler(State(state): State<AppState>, uri: Uri) -> impl IntoResponse {
    static_assets::serve_spa(uri, state.web_dir).await
}

/// Bind a TCP listener, enabling dual-stack (`IPV6_V6ONLY = false`) when binding `[::]`.
pub fn bind_listener(addr: SocketAddr) -> io::Result<tokio::net::TcpListener> {
    let domain = match addr {
        SocketAddr::V4(_) => Domain::IPV4,
        SocketAddr::V6(_) => Domain::IPV6,
    };
    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_reuse_address(true)?;
    if let SocketAddr::V6(v6) = addr
        && v6.ip().is_unspecified()
    {
        socket.set_only_v6(false)?;
    }
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    socket.listen(1024)?;

    let std_listener: StdTcpListener = socket.into();
    tokio::net::TcpListener::from_std(std_listener)
}
