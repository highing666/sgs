use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use sgs_server::protocol::{
    AiPreset, ClientMessage, ErrorCode, MemberId, RoomControl, RoomPhase, RoomPublicState,
    RoomSettings, ServerMessage,
};
use sgs_server::{ServerConfig, bind_listener, build_router};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type WsClient = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn spawn_test_server(config: ServerConfig) -> (u16, JoinHandle<()>) {
    let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
    let listener = bind_listener(addr).expect("bind [::]:0 dual-stack listener");
    let port = listener.local_addr().unwrap().port();
    let app = build_router(config);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    (port, handle)
}

async fn connect_ws(url: &str) -> (WsClient, bool) {
    let (mut ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connect /ws");
    let welcome = recv_msg(&mut ws).await;
    match welcome {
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
    let assigned = recv_msg(ws).await;
    let (member_id, token) = match assigned {
        ServerMessage::SessionAssigned {
            member_id,
            session_token,
            reconnected,
            ..
        } => {
            assert!(!reconnected, "new join must not report reconnected=true");
            assert!(
                session_token.len() >= 32,
                "session_token must have sufficient cryptographic entropy"
            );
            (member_id, session_token)
        }
        other => panic!("expected SessionAssigned, got {other:?}"),
    };
    let snapshot = match recv_msg(ws).await {
        ServerMessage::RoomSnapshot { room } => room,
        other => panic!("expected RoomSnapshot, got {other:?}"),
    };
    (member_id, token, snapshot)
}

#[tokio::test]
async fn join_enforces_unique_nickname_max_8_humans_and_detects_dual_stack_loopback() {
    let (port, server) = spawn_test_server(ServerConfig::default());
    let v4_url = format!("ws://127.0.0.1:{port}/ws");
    let v6_url = format!("ws://[::1]:{port}/ws");

    // Both IPv4 (arriving as ::ffff:127.0.0.1 on [::]) and IPv6 ::1 must detect loopback.
    let (mut c1, v4_loopback) = connect_ws(&v4_url).await;
    assert!(
        v4_loopback,
        "IPv4 127.0.0.1 connecting to dual-stack [::] must be detected as loopback"
    );
    let (mut c2, v6_loopback) = connect_ws(&v6_url).await;
    assert!(v6_loopback, "IPv6 ::1 must be detected as loopback");

    // Empty/whitespace nickname rejected.
    send_msg(
        &mut c1,
        &ClientMessage::JoinRoom {
            nickname: "   ".to_owned(),
            session_token: None,
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut c1).await,
        ServerMessage::Error {
            code: ErrorCode::InvalidNickname,
            ..
        }
    ));

    // First join succeeds and becomes host.
    let (m1, token1, snap1) = join_new(&mut c1, "曹操").await;
    assert_eq!(snap1.phase, RoomPhase::Lobby);
    assert_eq!(snap1.host_member_id, Some(m1.clone()));
    assert_eq!(snap1.members.len(), 1);
    assert!(snap1.members[0].is_host);
    assert!(snap1.members[0].online);
    // Secret session token must never appear in RoomSnapshot JSON.
    let snap_json = serde_json::to_string(&snap1).unwrap();
    assert!(!snap_json.contains(&token1));

    // Duplicate nickname rejected.
    send_msg(
        &mut c2,
        &ClientMessage::JoinRoom {
            nickname: "曹操".to_owned(),
            session_token: None,
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut c2).await,
        ServerMessage::Error {
            code: ErrorCode::NicknameTaken,
            ..
        }
    ));

    // Fill up to 8 total human members.
    let mut clients = vec![c1];
    let (_, _, _) = join_new(&mut c2, "刘备").await;
    // c1 receives broadcast snapshot.
    assert!(matches!(
        recv_msg(&mut clients[0]).await,
        ServerMessage::RoomSnapshot { .. }
    ));
    clients.push(c2);

    for name in ["孙权", "吕布", "诸葛亮", "司马懿", "周瑜", "郭嘉"] {
        let (mut cx, _) = connect_ws(&v4_url).await;
        let (_, _, snap) = join_new(&mut cx, name).await;
        assert_eq!(snap.members.len(), clients.len() + 1);
        for existing in &mut clients {
            assert!(matches!(
                recv_msg(existing).await,
                ServerMessage::RoomSnapshot { .. }
            ));
        }
        clients.push(cx);
    }
    assert_eq!(clients.len(), 8);

    // 9th human rejected with RoomFull.
    let (mut c9, _) = connect_ws(&v4_url).await;
    send_msg(
        &mut c9,
        &ClientMessage::JoinRoom {
            nickname: "关羽".to_owned(),
            session_token: None,
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut c9).await,
        ServerMessage::Error {
            code: ErrorCode::RoomFull,
            ..
        }
    ));

    server.abort();
}

#[tokio::test]
async fn session_token_reconnect_restores_member_and_same_token_takeover_kicks_old_conn() {
    let (port, server) = spawn_test_server(ServerConfig::default());
    let url = format!("ws://127.0.0.1:{port}/ws");

    let (mut c1, _) = connect_ws(&url).await;
    let (m1, token1, _) = join_new(&mut c1, "曹操").await;
    let (mut c2, _) = connect_ws(&url).await;
    let (_m2, _token2, _) = join_new(&mut c2, "刘备").await;
    // Drain c1's broadcast snapshot from c2 joining.
    assert!(matches!(
        recv_msg(&mut c1).await,
        ServerMessage::RoomSnapshot { .. }
    ));

    // Invalid token is rejected with InvalidSessionToken.
    let (mut bad, _) = connect_ws(&url).await;
    send_msg(
        &mut bad,
        &ClientMessage::JoinRoom {
            nickname: String::new(),
            session_token: Some("non-existent-token".to_owned()),
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut bad).await,
        ServerMessage::Error {
            code: ErrorCode::InvalidSessionToken,
            ..
        }
    ));

    // Disconnect c1 (simulates page refresh / drop); c2 observes c1 going offline.
    let _ = c1.close(None).await;
    drop(c1);
    let snap_offline = match recv_msg(&mut c2).await {
        ServerMessage::RoomSnapshot { room } => room,
        other => panic!("expected RoomSnapshot on disconnect, got {other:?}"),
    };
    let c1_view = snap_offline
        .members
        .iter()
        .find(|m| m.member_id == m1)
        .unwrap();
    assert!(!c1_view.online);
    assert!(
        c1_view.is_host,
        "disconnected host keeps seat/host for reconnect"
    );

    // Reconnect with token1 restores m1 as online host.
    let (mut c1_reconnected, _) = connect_ws(&url).await;
    send_msg(
        &mut c1_reconnected,
        &ClientMessage::JoinRoom {
            nickname: "ignored-nickname".to_owned(),
            session_token: Some(token1.clone()),
        },
    )
    .await;
    match recv_msg(&mut c1_reconnected).await {
        ServerMessage::SessionAssigned {
            member_id,
            nickname,
            session_token,
            reconnected,
            ..
        } => {
            assert_eq!(member_id, m1);
            assert_eq!(nickname, "曹操");
            assert_eq!(session_token, token1);
            assert!(reconnected);
        }
        other => panic!("expected SessionAssigned on reconnect, got {other:?}"),
    }
    let snap_reconnected = match recv_msg(&mut c1_reconnected).await {
        ServerMessage::RoomSnapshot { room } => room,
        other => panic!("expected RoomSnapshot on reconnect, got {other:?}"),
    };
    assert!(
        snap_reconnected
            .members
            .iter()
            .find(|m| m.member_id == m1)
            .unwrap()
            .online
    );
    // Drain c2's broadcast snapshot.
    assert!(matches!(
        recv_msg(&mut c2).await,
        ServerMessage::RoomSnapshot { .. }
    ));

    // Same-token takeover from a new tab kicks the old connection with SessionSuperseded.
    let (mut c1_new_tab, _) = connect_ws(&url).await;
    send_msg(
        &mut c1_new_tab,
        &ClientMessage::JoinRoom {
            nickname: String::new(),
            session_token: Some(token1.clone()),
        },
    )
    .await;

    // Old connection receives SessionSuperseded and then closes.
    assert!(matches!(
        recv_msg(&mut c1_reconnected).await,
        ServerMessage::Error {
            code: ErrorCode::SessionSuperseded,
            ..
        }
    ));
    let next_on_old = timeout(Duration::from_secs(2), c1_reconnected.next())
        .await
        .expect("old socket should close promptly");
    assert!(
        matches!(next_on_old, None | Some(Ok(Message::Close(_)))),
        "expected old socket close frame, got {next_on_old:?}"
    );

    // New tab receives SessionAssigned + RoomSnapshot and remains online even after old socket closes.
    assert!(matches!(
        recv_msg(&mut c1_new_tab).await,
        ServerMessage::SessionAssigned {
            reconnected: true,
            ..
        }
    ));
    let snap_after_takeover = match recv_msg(&mut c1_new_tab).await {
        ServerMessage::RoomSnapshot { room } => room,
        other => panic!("expected RoomSnapshot after takeover, got {other:?}"),
    };
    assert!(
        snap_after_takeover
            .members
            .iter()
            .find(|m| m.member_id == m1)
            .unwrap()
            .online
    );

    // Verify old socket teardown did NOT race and flip m1 offline by doing a Ping roundtrip.
    tokio::time::sleep(Duration::from_millis(50)).await;
    send_msg(&mut c1_new_tab, &ClientMessage::Ping { seq: 99 }).await;
    assert_eq!(
        recv_msg(&mut c1_new_tab).await,
        ServerMessage::Pong { seq: 99 }
    );

    server.abort();
}

#[tokio::test]
async fn host_controls_settings_kick_offline_and_rejects_non_host() {
    let (port, server) = spawn_test_server(ServerConfig::default());
    let url = format!("ws://127.0.0.1:{port}/ws");

    let (mut host, _) = connect_ws(&url).await;
    let (_host_id, _, _) = join_new(&mut host, "房主").await;
    let (mut guest, _) = connect_ws(&url).await;
    let (guest_id, guest_token, _) = join_new(&mut guest, "访客").await;
    let _ = recv_msg(&mut host).await; // join snapshot

    // Non-host cannot update settings, kick, or transfer host.
    let updated = RoomSettings {
        ai_preset: AiPreset::Master,
        ai_max_think_ms: 4000,
        ai_min_step_delay_ms: 750,
        human_turn_timeout_secs: Some(45),
    };
    send_msg(
        &mut guest,
        &ClientMessage::RoomControl {
            control: RoomControl::UpdateSettings {
                settings: updated.clone(),
            },
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut guest).await,
        ServerMessage::Error {
            code: ErrorCode::NotHost,
            ..
        }
    ));

    // Invalid settings bounds rejected even for host.
    send_msg(
        &mut host,
        &ClientMessage::RoomControl {
            control: RoomControl::UpdateSettings {
                settings: RoomSettings {
                    ai_max_think_ms: 10,
                    ..RoomSettings::default()
                },
            },
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut host).await,
        ServerMessage::Error {
            code: ErrorCode::InvalidSettings,
            ..
        }
    ));

    // Host updates settings -> broadcast to both host and guest.
    send_msg(
        &mut host,
        &ClientMessage::RoomControl {
            control: RoomControl::UpdateSettings {
                settings: updated.clone(),
            },
        },
    )
    .await;
    for client in [&mut host, &mut guest] {
        match recv_msg(client).await {
            ServerMessage::RoomSnapshot { room } => assert_eq!(room.settings, updated),
            other => panic!("expected RoomSnapshot with updated settings, got {other:?}"),
        }
    }

    // Host cannot kick an online member.
    send_msg(
        &mut host,
        &ClientMessage::RoomControl {
            control: RoomControl::KickOfflineMember {
                member_id: guest_id.clone(),
            },
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut host).await,
        ServerMessage::Error {
            code: ErrorCode::MemberNotOffline,
            ..
        }
    ));

    // Once guest disconnects, host can kick them and their token becomes invalid.
    let _ = guest.close(None).await;
    drop(guest);
    let _ = recv_msg(&mut host).await; // offline snapshot

    send_msg(
        &mut host,
        &ClientMessage::RoomControl {
            control: RoomControl::KickOfflineMember {
                member_id: guest_id.clone(),
            },
        },
    )
    .await;
    match recv_msg(&mut host).await {
        ServerMessage::RoomSnapshot { room } => {
            assert_eq!(room.members.len(), 1);
            assert!(room.members.iter().all(|m| m.member_id != guest_id));
        }
        other => panic!("expected RoomSnapshot after kick, got {other:?}"),
    }

    let (mut kicked_retry, _) = connect_ws(&url).await;
    send_msg(
        &mut kicked_retry,
        &ClientMessage::JoinRoom {
            nickname: String::new(),
            session_token: Some(guest_token),
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut kicked_retry).await,
        ServerMessage::Error {
            code: ErrorCode::InvalidSessionToken,
            ..
        }
    ));

    server.abort();
}

#[tokio::test]
async fn host_transfer_leave_auto_succession_and_localhost_plus_onetime_passcode_takeover() {
    let passcode = "TEST-9876".to_owned();
    let (port, server) = spawn_test_server(ServerConfig {
        admin_passcode: Some(passcode.clone()),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let (mut c1, _) = connect_ws(&url).await;
    let (m1, _, _) = join_new(&mut c1, "甲").await;
    let (mut c2, _) = connect_ws(&url).await;
    let (m2, _, _) = join_new(&mut c2, "乙").await;
    let _ = recv_msg(&mut c1).await;
    let (mut c3, _) = connect_ws(&url).await;
    let (m3, _, _) = join_new(&mut c3, "丙").await;
    let _ = recv_msg(&mut c1).await;
    let _ = recv_msg(&mut c2).await;

    // Host (c1) transfers host to c2.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::TransferHost {
                target_member_id: m2.clone(),
            },
        },
    )
    .await;
    for client in [&mut c1, &mut c2, &mut c3] {
        match recv_msg(client).await {
            ServerMessage::RoomSnapshot { room } => {
                assert_eq!(room.host_member_id, Some(m2.clone()))
            }
            other => panic!("expected RoomSnapshot after transfer, got {other:?}"),
        }
    }

    // Wrong passcode rejected.
    send_msg(
        &mut c3,
        &ClientMessage::RoomControl {
            control: RoomControl::TakeoverHost {
                passcode: Some("WRONG-0000".to_owned()),
            },
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut c3).await,
        ServerMessage::Error {
            code: ErrorCode::InvalidPasscode,
            ..
        }
    ));

    // Localhost loopback takeover (passcode: None) succeeds without consuming the one-time passcode.
    send_msg(
        &mut c3,
        &ClientMessage::RoomControl {
            control: RoomControl::TakeoverHost { passcode: None },
        },
    )
    .await;
    for client in [&mut c1, &mut c2, &mut c3] {
        match recv_msg(client).await {
            ServerMessage::RoomSnapshot { room } => {
                assert_eq!(room.host_member_id, Some(m3.clone()))
            }
            other => panic!("expected RoomSnapshot after localhost takeover, got {other:?}"),
        }
    }

    // One-time passcode takeover succeeds once for c1...
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::TakeoverHost {
                passcode: Some(passcode.clone()),
            },
        },
    )
    .await;
    for client in [&mut c1, &mut c2, &mut c3] {
        match recv_msg(client).await {
            ServerMessage::RoomSnapshot { room } => {
                assert_eq!(room.host_member_id, Some(m1.clone()))
            }
            other => panic!("expected RoomSnapshot after passcode takeover, got {other:?}"),
        }
    }

    // ...and reusing the consumed one-time passcode is rejected!
    send_msg(
        &mut c2,
        &ClientMessage::RoomControl {
            control: RoomControl::TakeoverHost {
                passcode: Some(passcode),
            },
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut c2).await,
        ServerMessage::Error {
            code: ErrorCode::InvalidPasscode,
            ..
        }
    ));

    // Disconnect c2 (so c2 is offline); when host c1 explicitly leaves, host auto-succeeds to online c3 (skipping offline c2).
    let _ = c2.close(None).await;
    drop(c2);
    let _ = recv_msg(&mut c1).await;
    let _ = recv_msg(&mut c3).await;

    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::LeaveRoom,
        },
    )
    .await;
    let _ = recv_msg(&mut c1).await; // leave snapshot
    match recv_msg(&mut c3).await {
        ServerMessage::RoomSnapshot { room } => {
            assert_eq!(room.host_member_id, Some(m3));
            assert!(room.members.iter().all(|m| m.member_id != m1));
        }
        other => panic!("expected RoomSnapshot with auto-succeeded host, got {other:?}"),
    }

    server.abort();
}

#[tokio::test]
async fn non_loopback_connection_cannot_takeover_without_passcode() {
    // Serve without ConnectInfo (or non-loopback peer) so is_loopback == false.
    let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
    let listener = bind_listener(addr).unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = build_router(ServerConfig {
        admin_passcode: Some("REMOTE-PASS".to_owned()),
        ..Default::default()
    });
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let url = format!("ws://127.0.0.1:{port}/ws");
    let (mut c1, is_loopback1) = connect_ws(&url).await;
    assert!(!is_loopback1);
    let (_m1, _, _) = join_new(&mut c1, "远端房主").await;

    let (mut c2, is_loopback2) = connect_ws(&url).await;
    assert!(!is_loopback2);
    let (m2, _, _) = join_new(&mut c2, "远端成员").await;
    let _ = recv_msg(&mut c1).await;

    // Without passcode, non-loopback is rejected with NotLocalhost.
    send_msg(
        &mut c2,
        &ClientMessage::RoomControl {
            control: RoomControl::TakeoverHost { passcode: None },
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut c2).await,
        ServerMessage::Error {
            code: ErrorCode::NotLocalhost,
            ..
        }
    ));

    // With valid one-time passcode, non-loopback succeeds.
    send_msg(
        &mut c2,
        &ClientMessage::RoomControl {
            control: RoomControl::TakeoverHost {
                passcode: Some("REMOTE-PASS".to_owned()),
            },
        },
    )
    .await;
    match recv_msg(&mut c2).await {
        ServerMessage::RoomSnapshot { room } => assert_eq!(room.host_member_id, Some(m2)),
        other => panic!("expected RoomSnapshot, got {other:?}"),
    }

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
