use std::fs;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use sgs_core::{Action, PROTOCOL_VERSION};
use sgs_server::protocol::{ClientMessage, HealthResponse, ServerMessage};
use sgs_server::{ServerConfig, bind_listener, build_router};
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

#[tokio::test]
async fn health_endpoint_returns_ok_json() {
    let app = build_router(ServerConfig::default());

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let health: HealthResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(health.status, "ok");
    assert_eq!(health.protocol_version, PROTOCOL_VERSION);
    assert!(!health.version.is_empty());
}

#[tokio::test]
async fn web_dir_serves_static_assets_spa_fallback_and_blocks_traversal() {
    let parent = TempDir::new().unwrap();
    let web_dir = parent.path().join("dist");
    let assets_dir = web_dir.join("assets");
    fs::create_dir_all(&assets_dir).unwrap();
    fs::write(web_dir.join("index.html"), "<!doctype html><title>SGS</title>").unwrap();
    fs::write(assets_dir.join("app.js"), "console.log('sgs');").unwrap();
    fs::write(parent.path().join("secret.txt"), "top-secret").unwrap();

    let app = build_router(ServerConfig {
        web_dir: Some(web_dir),
    });

    // Root serves index.html
    let root = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(root.status(), StatusCode::OK);
    assert!(
        root.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let root_body = root.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&root_body[..], b"<!doctype html><title>SGS</title>");

    // Static asset serves with JS content type
    let asset = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset.status(), StatusCode::OK);
    let ct = asset.headers()[header::CONTENT_TYPE].to_str().unwrap();
    assert!(ct.contains("javascript"), "unexpected content type: {ct}");

    // Client-side SPA route falls back to index.html
    let spa = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/replay/match-42")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spa.status(), StatusCode::OK);
    let spa_body = spa.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&spa_body[..], b"<!doctype html><title>SGS</title>");

    // Unknown /api/* returns 404 (not SPA index.html)
    let unknown_api = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/does-not-exist")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unknown_api.status(), StatusCode::NOT_FOUND);

    // Path traversal never leaks parent secret.txt
    let traversal = app
        .oneshot(
            Request::builder()
                .uri("/../secret.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let traversal_body = traversal.into_body().collect().await.unwrap().to_bytes();
    assert_ne!(&traversal_body[..], b"top-secret");
}

#[tokio::test]
async fn dual_stack_listener_accepts_ipv4_and_ipv6_connections() {
    let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
    let listener = bind_listener(addr).expect("bind [::]:0 dual-stack listener");
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, build_router(ServerConfig::default())).await;
    });

    // IPv4 loopback connection must succeed on dual-stack [::] socket.
    let v4 = TcpStream::connect(("127.0.0.1", port)).await;
    assert!(v4.is_ok(), "IPv4 connect failed: {v4:?}");

    // IPv6 loopback connection must succeed on dual-stack [::] socket.
    let v6 = TcpStream::connect(("::1", port)).await;
    assert!(v6.is_ok(), "IPv6 connect failed: {v6:?}");

    server.abort();
}

#[tokio::test]
async fn ws_endpoint_completes_handshake_and_handles_smoke_messages() {
    let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
    let listener = bind_listener(addr).expect("bind [::]:0 listener");
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, build_router(ServerConfig::default())).await;
    });

    let url = format!("ws://127.0.0.1:{port}/ws");
    let (mut ws, _resp) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("connect /ws");

    // Server greets with Welcome frame.
    let first = ws.next().await.expect("welcome frame").expect("ws ok");
    let welcome: ServerMessage = serde_json::from_str(first.to_text().unwrap()).unwrap();
    assert!(matches!(
        welcome,
        ServerMessage::Welcome {
            protocol_version,
            ..
        } if protocol_version == PROTOCOL_VERSION
    ));

    // Ping -> Pong roundtrip.
    let ping = serde_json::to_string(&ClientMessage::Ping { seq: 42 }).unwrap();
    ws.send(Message::Text(ping.into())).await.unwrap();
    let pong_frame = ws.next().await.expect("pong frame").expect("ws ok");
    let pong: ServerMessage = serde_json::from_str(pong_frame.to_text().unwrap()).unwrap();
    assert_eq!(pong, ServerMessage::Pong { seq: 42 });

    // SubmitAction in M0 returns structured ActionRejected.
    let action_msg = serde_json::to_string(&ClientMessage::SubmitAction {
        prompt_id: 7,
        action: Action::Pass,
    })
    .unwrap();
    ws.send(Message::Text(action_msg.into())).await.unwrap();
    let rejected_frame = ws.next().await.expect("rejected frame").expect("ws ok");
    let rejected: ServerMessage = serde_json::from_str(rejected_frame.to_text().unwrap()).unwrap();
    assert!(matches!(
        rejected,
        ServerMessage::ActionRejected { prompt_id: 7, .. }
    ));

    let _ = ws.close(None).await;
    server.abort();
}
