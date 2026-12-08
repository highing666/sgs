use std::io::Write;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;

use clap::Parser;
use sgs_server::{ServerConfig, bind_listener, build_router, generate_admin_passcode};
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "sgs-server", about = "Single-binary SGS LAN server")]
struct Cli {
    /// IP address to bind (default `::` for IPv4/IPv6 dual-stack).
    #[arg(long, default_value_t = IpAddr::V6(Ipv6Addr::UNSPECIFIED))]
    host: IpAddr,

    /// TCP port to listen on.
    #[arg(long, short, default_value_t = 8080)]
    port: u16,

    /// Optional filesystem directory to serve static SPA assets instead of embedded `web/dist`.
    #[arg(long)]
    web_dir: Option<PathBuf>,

    /// Directory where finished match Replay JSON archives are persisted.
    #[arg(long, default_value = "replays")]
    replays_dir: PathBuf,

    /// Optional fixed RNG seed for deterministic match generation (testing/E2E).
    #[arg(long)]
    fixed_seed: Option<u64>,

    /// Optional override for AI minimum step pacing delay in milliseconds (testing/E2E).
    #[arg(long)]
    ai_min_step_delay_ms: Option<u32>,

    /// Optional override for AI maximum think budget in milliseconds (testing/E2E).
    #[arg(long)]
    ai_max_think_ms: Option<u32>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let bind_addr = SocketAddr::new(cli.host, cli.port);
    let listener = bind_listener(bind_addr)?;
    let local_addr = listener.local_addr()?;
    let admin_passcode = generate_admin_passcode();

    println!("SGS server listening on {local_addr}");
    println!("Admin host takeover passcode (one-time): {admin_passcode}");
    let _ = std::io::stdout().flush();

    if let Some(ref dir) = cli.web_dir {
        info!(
            addr = %local_addr,
            web_dir = %dir.display(),
            replays_dir = %cli.replays_dir.display(),
            "starting sgs-server with --web-dir override"
        );
    } else {
        info!(
            addr = %local_addr,
            replays_dir = %cli.replays_dir.display(),
            "starting sgs-server with embedded SPA assets"
        );
    }

    let app = build_router(ServerConfig {
        web_dir: cli.web_dir,
        replays_dir: cli.replays_dir,
        admin_passcode: Some(admin_passcode),
        fixed_seed: cli.fixed_seed,
        ai_min_step_delay_override_ms: cli.ai_min_step_delay_ms,
        ai_max_think_override_ms: cli.ai_max_think_ms,
        ..Default::default()
    });

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
