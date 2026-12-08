use std::io;
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::path::PathBuf;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::Uri;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use socket2::{Domain, Protocol, Socket, Type};

use crate::protocol::{HealthResponse, PROTOCOL_VERSION};
use crate::replay_api::{DEFAULT_REPLAY_CACHE_CAPACITY, MAX_REPLAY_JSON_BYTES, ReplayStore};
use crate::room::RoomHub;

mod match_session;
pub mod protocol;
mod replay_api;
mod room;
mod room_core;
mod static_assets;
mod ws;

pub use crate::replay_api::DEFAULT_REPLAY_CACHE_CAPACITY as REPLAY_CACHE_DEFAULT_CAPACITY;
pub use crate::room::generate_admin_passcode;

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub web_dir: Option<PathBuf>,
    pub replays_dir: PathBuf,
    /// Optional fixed one-time admin host takeover passcode (for deterministic tests or CLI startup).
    /// When `None`, a cryptographically random passcode is generated automatically.
    pub admin_passcode: Option<String>,
    /// Optional fixed RNG seed for deterministic match generation (testing/E2E).
    pub fixed_seed: Option<u64>,
    /// Optional override for AI minimum step pacing delay in milliseconds (e.g. `Some(0)` in tests/E2E).
    pub ai_min_step_delay_override_ms: Option<u32>,
    /// Optional override for AI maximum think cap in milliseconds (e.g. `Some(10)` in fast debug E2E).
    pub ai_max_think_override_ms: Option<u32>,
    /// Optional sub-second human turn timeout override for fast automated tests.
    pub human_turn_timeout_override: Option<Duration>,
    /// Bounded LRU capacity for cached decoded replays (defaults to 8).
    pub replay_cache_capacity: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            web_dir: None,
            replays_dir: PathBuf::from("replays"),
            admin_passcode: None,
            fixed_seed: None,
            ai_min_step_delay_override_ms: None,
            ai_max_think_override_ms: None,
            human_turn_timeout_override: None,
            replay_cache_capacity: DEFAULT_REPLAY_CACHE_CAPACITY,
        }
    }
}

#[derive(Clone)]
pub(crate) struct AppState {
    web_dir: Option<PathBuf>,
    hub: RoomHub,
    replays: ReplayStore,
}

pub fn build_router(config: ServerConfig) -> Router {
    let passcode = config
        .admin_passcode
        .unwrap_or_else(generate_admin_passcode);
    let replays = ReplayStore::new(config.replays_dir.clone(), config.replay_cache_capacity);
    let hub = RoomHub::new(
        config.replays_dir,
        crate::room_core::RoomCoreConfig {
            admin_passcode: passcode,
            fixed_seed: config.fixed_seed,
            ai_min_step_delay_override_ms: config.ai_min_step_delay_override_ms,
            ai_max_think_override_ms: config.ai_max_think_override_ms,
            human_turn_timeout_override: config.human_turn_timeout_override,
        },
    );
    let state = AppState {
        web_dir: config.web_dir,
        hub,
        replays,
    };

    let replay_load_route = post(replay_api::load_replay_handler)
        .layer(DefaultBodyLimit::max(MAX_REPLAY_JSON_BYTES + 1024));

    Router::new()
        .route("/api/health", get(health_handler))
        .route("/api/replay/load", replay_load_route)
        .route(
            "/api/replay/{replay_id}/frame/{idx}",
            get(replay_api::get_replay_frame_handler),
        )
        .route(
            "/api/replay/{match_id}/download",
            get(replay_api::download_replay_handler),
        )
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
