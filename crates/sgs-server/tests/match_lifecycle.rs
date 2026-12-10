use std::fs;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use sgs_core::{MatchResult, MatchStatus, Replay};
use sgs_server::protocol::{
    AiPreset, ClientMessage, MemberId, RoomControl, RoomPhase, RoomPublicState, RoomSettings,
    ServerMessage,
};
use sgs_server::{ServerConfig, bind_listener, build_router};
use tempfile::TempDir;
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

async fn connect_ws(url: &str) -> WsClient {
    let (mut ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connect /ws");
    assert!(matches!(
        recv_msg(&mut ws).await,
        ServerMessage::Welcome { .. }
    ));
    ws
}

async fn send_msg(ws: &mut WsClient, msg: &ClientMessage) {
    let text = serde_json::to_string(msg).unwrap();
    ws.send(Message::Text(text.into())).await.unwrap();
}

async fn recv_msg(ws: &mut WsClient) -> ServerMessage {
    let frame = timeout(Duration::from_secs(10), ws.next())
        .await
        .expect("timed out waiting for ws frame")
        .expect("expected ws frame")
        .expect("ws ok");
    serde_json::from_str(frame.to_text().expect("text ws frame")).expect("valid ServerMessage")
}

async fn join_new(ws: &mut WsClient, nickname: &str) -> (MemberId, RoomPublicState) {
    send_msg(
        ws,
        &ClientMessage::JoinRoom {
            nickname: nickname.to_owned(),
            session_token: None,
        },
    )
    .await;
    let member_id = match recv_msg(ws).await {
        ServerMessage::SessionAssigned {
            member_id,
            reconnected: false,
            ..
        } => member_id,
        other => panic!("expected SessionAssigned, got {other:?}"),
    };
    let room = match recv_msg(ws).await {
        ServerMessage::RoomSnapshot { room } => room,
        other => panic!("expected RoomSnapshot, got {other:?}"),
    };
    (member_id, room)
}

/// Real TCP + Axum + WebSocket + `spawn_blocking` AI + atomic disk `Replay` persistence smoke test.
/// Full behavioral coverage lives in deterministic `RoomCore` and `MatchSession` `--lib` tests.
#[tokio::test]
async fn ws_full_match_runs_spawn_blocking_ai_persists_replay_before_replay_ready_and_rematches() {
    let tmp = TempDir::new().unwrap();
    let (port, server) = spawn_test_server(ServerConfig {
        replays_dir: tmp.path().to_path_buf(),
        fixed_seed: Some(2026_0501),
        ai_min_step_delay_override_ms: Some(0),
        ai_max_think_override_ms: Some(15),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let mut c1 = connect_ws(&url).await;
    let mut c2 = connect_ws(&url).await;
    let (m1, initial_room) = join_new(&mut c1, "曹操").await;
    assert_eq!(initial_room.settings.ai_preset, AiPreset::Standard);
    assert_eq!(initial_room.settings.ai_max_think_ms, 2500);
    let (m2, _) = join_new(&mut c2, "刘备").await;

    // Configure a fast per-step cap so this full 8-player TCP/WS integration test finishes quickly
    // under M4 FullSearch even in debug builds.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::UpdateSettings {
                settings: RoomSettings {
                    ai_preset: AiPreset::Fast,
                    ai_max_think_ms: 100,
                    ai_min_step_delay_ms: 0,
                    human_turn_timeout_secs: None,
                },
            },
        },
    )
    .await;

    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::StartMatch,
        },
    )
    .await;
    for mid in [&m1, &m2] {
        send_msg(
            &mut c1,
            &ClientMessage::RoomControl {
                control: RoomControl::SetAiManaged {
                    member_id: mid.clone(),
                    enabled: true,
                },
            },
        )
        .await;
    }

    let mut saw_finished_snapshot = false;
    let mut saw_finished_frame = false;
    let replay_ready: (String, MatchResult, String, u32) = loop {
        match recv_msg(&mut c1).await {
            ServerMessage::RoomSnapshot { room } => {
                if room.phase == RoomPhase::Finished {
                    saw_finished_snapshot = true;
                }
            }
            ServerMessage::GameFrame { view, .. } => {
                if view.status == MatchStatus::Finished {
                    saw_finished_frame = true;
                }
            }
            ServerMessage::ReplayReady {
                match_id,
                result,
                final_state_hash_hex,
                total_actions,
            } => {
                assert!(
                    saw_finished_snapshot && saw_finished_frame,
                    "Finished RoomSnapshot and GameFrame must arrive before ReplayReady"
                );
                let replay_path = tmp.path().join(format!("{match_id}.json"));
                assert!(
                    replay_path.exists(),
                    "Replay JSON must already exist on disk when ReplayReady arrives"
                );
                break (match_id, result, final_state_hash_hex, total_actions);
            }
            _ => {}
        }
    };

    // Drain c2 until ReplayReady arrives as well.
    loop {
        if matches!(recv_msg(&mut c2).await, ServerMessage::ReplayReady { .. }) {
            break;
        }
    }

    // Verify atomic disk persistence (zero .tmp residue) and bit-exact Replay verification.
    let (match_id, result, hash_hex, total_actions) = replay_ready;
    let entries: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries.iter().all(|name| !name.ends_with(".tmp")),
        "atomic write must leave no .tmp files: {entries:?}"
    );
    let json = fs::read_to_string(tmp.path().join(format!("{match_id}.json"))).unwrap();
    let replay = Replay::from_json(&json).expect("valid Replay JSON");
    let trace = replay
        .verify_and_replay()
        .expect("on-disk Replay must verify bit-exact");
    assert_eq!(trace.result, result);
    assert_eq!(trace.total_steps, total_actions as usize);
    assert_eq!(format!("0x{:016x}", trace.final_state_hash), hash_hex);

    // Rematch returns both WS clients cleanly to Lobby.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::Rematch,
        },
    )
    .await;
    for ws in [&mut c1, &mut c2] {
        loop {
            if let ServerMessage::RoomSnapshot { room } = recv_msg(ws).await
                && room.phase == RoomPhase::Lobby
            {
                assert_eq!(room.members.len(), 2);
                assert!(
                    room.members
                        .iter()
                        .all(|m| m.seat.is_none() && !m.ai_takeover)
                );
                break;
            }
        }
    }

    server.abort();
}
