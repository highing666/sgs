use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use sgs_server::protocol::{ClientMessage, ErrorCode, MemberId, RoomPublicState, ServerMessage};
use sgs_server::{ServerConfig, bind_listener, build_router};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type WsClient = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn spawn_test_server(config: ServerConfig, with_connect_info: bool) -> (u16, JoinHandle<()>) {
    let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
    let listener = bind_listener(addr).expect("bind [::]:0 dual-stack listener");
    let port = listener.local_addr().unwrap().port();
    let app = build_router(config);
    let handle = tokio::spawn(async move {
        if with_connect_info {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        } else {
            let _ = axum::serve(listener, app).await;
        }
    });
    (port, handle)
}

async fn connect_ws(url: &str) -> (WsClient, bool) {
    let (mut ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connect /ws");
    match recv_msg(&mut ws).await {
        ServerMessage::Welcome { is_loopback, .. } => (ws, is_loopback),
        other => panic!("expected Welcome, got {other:?}"),
    }
}

async fn send_msg(ws: &mut WsClient, msg: &ClientMessage) {
    let text = serde_json::to_string(msg).unwrap();
    ws.send(Message::Text(text.into())).await.unwrap();
}

async fn recv_msg(ws: &mut WsClient) -> ServerMessage {
    let frame = timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timed out waiting for ws message")
        .expect("expected ws frame")
        .expect("ws ok");
    serde_json::from_str(frame.to_text().expect("text ws frame")).expect("valid ServerMessage")
}

async fn join_new(ws: &mut WsClient, nickname: &str) -> (MemberId, String, RoomPublicState) {
    send_msg(
        ws,
        &ClientMessage::JoinRoom {
            nickname: nickname.to_owned(),
            session_token: None,
        },
    )
    .await;
    let (member_id, token) = match recv_msg(ws).await {
        ServerMessage::SessionAssigned {
            member_id,
            session_token,
            reconnected: false,
            ..
        } => (member_id, session_token),
        other => panic!("expected SessionAssigned, got {other:?}"),
    };
    let room = match recv_msg(ws).await {
        ServerMessage::RoomSnapshot { room } => room,
        other => panic!("expected RoomSnapshot, got {other:?}"),
    };
    (member_id, token, room)
}

/// Real dual-stack TCP + Axum `ConnectInfo<SocketAddr>` transport smoke test.
#[tokio::test]
async fn dual_stack_connect_info_detects_ipv4_ipv6_loopback_and_non_loopback() {
    let (port, server) = spawn_test_server(ServerConfig::default(), true);
    let (_, v4_loopback) = connect_ws(&format!("ws://127.0.0.1:{port}/ws")).await;
    assert!(
        v4_loopback,
        "IPv4 127.0.0.1 connecting to dual-stack [::] must be detected as loopback"
    );
    let (_, v6_loopback) = connect_ws(&format!("ws://[::1]:{port}/ws")).await;
    assert!(v6_loopback, "IPv6 ::1 must be detected as loopback");
    server.abort();

    // Without ConnectInfo extension, ws_handler must conservatively report is_loopback=false.
    let (remote_port, remote_server) = spawn_test_server(ServerConfig::default(), false);
    let (_, remote_loopback) = connect_ws(&format!("ws://127.0.0.1:{remote_port}/ws")).await;
    assert!(!remote_loopback);
    remote_server.abort();
}

/// Real WebSocket framing & `SendAndClose` teardown smoke test for same-token session takeover.
#[tokio::test]
async fn ws_session_supersede_sends_error_and_closes_old_socket_cleanly() {
    let (port, server) = spawn_test_server(ServerConfig::default(), true);
    let url = format!("ws://127.0.0.1:{port}/ws");

    let (mut old_ws, _) = connect_ws(&url).await;
    let (member_id, token, _) = join_new(&mut old_ws, "曹操").await;

    let (mut new_ws, _) = connect_ws(&url).await;
    send_msg(
        &mut new_ws,
        &ClientMessage::JoinRoom {
            nickname: String::new(),
            session_token: Some(token),
        },
    )
    .await;

    // Old socket receives SessionSuperseded and closes promptly via SendAndClose.
    assert!(matches!(
        recv_msg(&mut old_ws).await,
        ServerMessage::Error {
            code: ErrorCode::SessionSuperseded,
            ..
        }
    ));
    let closed = timeout(Duration::from_secs(2), old_ws.next())
        .await
        .expect("old socket should close promptly");
    assert!(
        matches!(closed, None | Some(Ok(Message::Close(_)))),
        "expected Close/EOF on superseded socket, got {closed:?}"
    );

    // New socket receives SessionAssigned + RoomSnapshot and stays connected after old teardown.
    assert!(matches!(
        recv_msg(&mut new_ws).await,
        ServerMessage::SessionAssigned {
            reconnected: true,
            ..
        }
    ));
    match recv_msg(&mut new_ws).await {
        ServerMessage::RoomSnapshot { room } => {
            assert!(
                room.members
                    .iter()
                    .find(|m| m.member_id == member_id)
                    .unwrap()
                    .online
            );
        }
        other => panic!("expected RoomSnapshot, got {other:?}"),
    }

    send_msg(&mut new_ws, &ClientMessage::Ping { seq: 99 }).await;
    assert_eq!(recv_msg(&mut new_ws).await, ServerMessage::Pong { seq: 99 });

    server.abort();
}

#[test]
fn cli_supports_replays_dir_flag() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_sgs-server"))
        .arg("--help")
        .output()
        .expect("run sgs-server --help");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("--replays-dir"),
        "expected --replays-dir in --help:\n{stdout}"
    );
}
