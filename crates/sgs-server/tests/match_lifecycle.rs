use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use sgs_core::{
    Action, GeneralId, MatchResult, MatchStatus, PromptId, PromptKind, Replay, Role, Seat,
    SpecialPileKind, ViewEvent, Zone,
};
use sgs_server::protocol::{
    AiPreset, ClientMessage, DraftingPublicState, ErrorCode, MemberId, RoomControl, RoomPhase,
    RoomPublicState, RoomSettings, ServerMessage,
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
    let welcome = recv_msg(&mut ws).await;
    assert!(
        matches!(welcome, ServerMessage::Welcome { .. }),
        "expected Welcome, got {welcome:?}"
    );
    ws
}

async fn send_msg(ws: &mut WsClient, msg: &ClientMessage) {
    let text = serde_json::to_string(msg).unwrap();
    ws.send(Message::Text(text.into())).await.unwrap();
}

async fn recv_msg(ws: &mut WsClient) -> ServerMessage {
    let frame = timeout(Duration::from_secs(5), ws.next())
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
            reconnected,
            ..
        } => {
            assert!(!reconnected);
            (member_id, session_token)
        }
        other => panic!("expected SessionAssigned, got {other:?}"),
    };
    let room = match recv_msg(ws).await {
        ServerMessage::RoomSnapshot { room } => room,
        other => panic!("expected RoomSnapshot, got {other:?}"),
    };
    (member_id, token, room)
}

#[derive(Default)]
struct ClientInbox {
    room: Option<RoomPublicState>,
    last_frame: Option<(String, sgs_core::PlayerView, Option<DraftingPublicState>)>,
    all_events: Vec<ViewEvent>,
}

async fn drain_until<F>(ws: &mut WsClient, inbox: &mut ClientInbox, mut pred: F)
where
    F: FnMut(&ClientInbox) -> bool,
{
    while !pred(inbox) {
        match recv_msg(ws).await {
            ServerMessage::RoomSnapshot { room } => inbox.room = Some(room),
            ServerMessage::GameFrame {
                match_id,
                view,
                events,
                drafting,
            } => {
                inbox.all_events.extend(events);
                inbox.last_frame = Some((match_id, *view, drafting));
            }
            ServerMessage::ReplayReady { .. } | ServerMessage::Pong { .. } => {}
            other => panic!("unexpected server message while draining: {other:?}"),
        }
    }
}

#[tokio::test]
async fn parallel_draft_commits_in_seat_order_redacts_draw_events_and_rejects_mid_game_joins() {
    let tmp = TempDir::new().unwrap();
    let (port, server) = spawn_test_server(ServerConfig {
        replays_dir: tmp.path().to_path_buf(),
        fixed_seed: Some(2026_0303),
        ai_min_step_delay_override_ms: Some(0),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let mut c1 = connect_ws(&url).await;
    let mut c2 = connect_ws(&url).await;
    let mut c3 = connect_ws(&url).await;
    let (m1, _, _) = join_new(&mut c1, "主机").await;
    let (m2, _, _) = join_new(&mut c2, "二号").await;
    let (m3, _, _) = join_new(&mut c3, "三号").await;

    // Host starts match.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::StartMatch,
        },
    )
    .await;

    let mut inboxes = [
        ClientInbox::default(),
        ClientInbox::default(),
        ClientInbox::default(),
    ];
    let clients = [&mut c1, &mut c2, &mut c3];
    let member_ids = [m1.clone(), m2.clone(), m3.clone()];

    for (ws, inbox) in clients.into_iter().zip(inboxes.iter_mut()) {
        drain_until(ws, inbox, |ib| {
            ib.room
                .as_ref()
                .is_some_and(|r| r.phase == RoomPhase::Drafting)
                && ib.last_frame.is_some()
        })
        .await;
    }

    // Mid-game fresh join without token must be rejected during Drafting.
    let mut intruder = connect_ws(&url).await;
    send_msg(
        &mut intruder,
        &ClientMessage::JoinRoom {
            nickname: "旁观者".to_owned(),
            session_token: None,
        },
    )
    .await;
    assert!(matches!(
        recv_msg(&mut intruder).await,
        ServerMessage::Error {
            code: ErrorCode::MatchInProgress,
            ..
        }
    ));

    // Determine seat mapping for the 3 humans.
    let room = inboxes[0].room.as_ref().unwrap().clone();
    let seat_of: HashMap<MemberId, Seat> = room
        .members
        .iter()
        .map(|m| (m.member_id.clone(), m.seat.expect("seat assigned")))
        .collect();

    // If one of the humans is Lord, submit DraftLord pick first.
    if let Some(lord_idx) = member_ids.iter().position(|id| seat_of[id] == Seat::LORD) {
        let (_, view, drafting) = inboxes[lord_idx].last_frame.as_ref().unwrap();
        assert!(drafting.unwrap().is_lord_pick);
        let prompt = view
            .my_prompt
            .as_ref()
            .expect("Lord must have DraftLord prompt");
        let chosen = match &prompt.kind {
            PromptKind::DraftLord { candidates } => {
                assert_eq!(candidates.len(), 5);
                candidates[0]
            }
            other => panic!("expected DraftLord, got {other:?}"),
        };
        let ws = match lord_idx {
            0 => &mut c1,
            1 => &mut c2,
            _ => &mut c3,
        };
        send_msg(
            ws,
            &ClientMessage::SubmitAction {
                prompt_id: prompt.id,
                action: Action::PickGeneral { general_id: chosen },
            },
        )
        .await;

        let mut clients = [&mut c1, &mut c2, &mut c3];
        for (ws, inbox) in clients.iter_mut().zip(inboxes.iter_mut()) {
            drain_until(ws, inbox, |ib| {
                ib.last_frame
                    .as_ref()
                    .and_then(|(_, _, d)| *d)
                    .is_some_and(|d| !d.is_lord_pick && d.lord_general.is_some())
            })
            .await;
        }
    }

    // Now we must be in parallel OthersPick with all AI non-lord seats already locked.
    let mut non_lord_humans: Vec<(usize, Seat)> = member_ids
        .iter()
        .enumerate()
        .filter_map(|(i, id)| {
            let s = seat_of[id];
            (s != Seat::LORD).then_some((i, s))
        })
        .collect();
    assert!(
        non_lord_humans.len() >= 2,
        "with 3 humans at least 2 must be non-lord"
    );
    // Sort DESCENDING by Seat so we intentionally submit in REVERSE Seat Order!
    non_lord_humans.sort_by_key(|a| std::cmp::Reverse(a.1.0));

    let mut chosen_by_seat: HashMap<Seat, sgs_core::GeneralId> = HashMap::new();
    for (step_idx, &(client_idx, seat)) in non_lord_humans.iter().enumerate() {
        let (_, view, drafting) = inboxes[client_idx].last_frame.as_ref().unwrap();
        let drafting = drafting.expect("drafting state during OthersPick");
        assert!(!drafting.is_lord_pick);
        assert!(drafting.lord_general.is_some());
        assert_eq!(drafting.locked_seats & (1 << seat.0), 0);

        let prompt = view
            .my_prompt
            .as_ref()
            .expect("unlocked non-lord human must have DraftOther prompt");
        let chosen = match &prompt.kind {
            PromptKind::DraftOther { candidates, .. } => {
                assert_eq!(candidates.len(), 3);
                candidates[1]
            }
            other => panic!("expected DraftOther, got {other:?}"),
        };
        chosen_by_seat.insert(seat, chosen);

        let ws = match client_idx {
            0 => &mut c1,
            1 => &mut c2,
            _ => &mut c3,
        };
        send_msg(
            ws,
            &ClientMessage::SubmitAction {
                prompt_id: prompt.id,
                action: Action::PickGeneral { general_id: chosen },
            },
        )
        .await;

        let is_last = step_idx + 1 == non_lord_humans.len();
        let mut clients = [&mut c1, &mut c2, &mut c3];
        for (ws, inbox) in clients.iter_mut().zip(inboxes.iter_mut()) {
            if !is_last {
                drain_until(ws, inbox, |ib| {
                    ib.last_frame
                        .as_ref()
                        .and_then(|(_, _, d)| *d)
                        .is_some_and(|d| (d.locked_seats & (1 << seat.0)) != 0)
                })
                .await;
            } else {
                drain_until(ws, inbox, |ib| {
                    ib.room
                        .as_ref()
                        .is_some_and(|r| r.phase == RoomPhase::Playing)
                        && ib
                            .last_frame
                            .as_ref()
                            .is_some_and(|(_, v, _)| v.status == MatchStatus::Playing)
                })
                .await;
            }
        }
    }

    // Verify all 8 generals are revealed, every seat has their chosen general,
    // and every human sees ONLY their own 4 starting cards (others' draw events redacted!).
    for (idx, id) in member_ids.iter().enumerate() {
        let my_seat = seat_of[id];
        let (_, view, drafting) = inboxes[idx].last_frame.as_ref().unwrap();
        assert!(drafting.is_none());
        assert_eq!(view.status, MatchStatus::Playing);
        for sv in &view.seats {
            assert!(sv.general.is_some(), "all 8 generals revealed");
        }
        for (&s, &g) in &chosen_by_seat {
            assert_eq!(view.seats[s.index()].general, Some(g));
        }
        assert!(view.my_hand.len() >= 4, "viewer must see own dealt hand");

        // Zero-leakage check on initial deal CardsMoved events:
        for ev in &inboxes[idx].all_events {
            if let ViewEvent::CardsMoved {
                cards,
                from: Zone::DrawPile,
                to: Zone::Hand(target_seat),
                ..
            } = ev
                && *target_seat != my_seat
            {
                assert!(
                    cards.is_none(),
                    "other seat draw event leaked CardIds to {my_seat:?}: {ev:?}"
                );
            }
        }
    }

    server.abort();
}

#[derive(Default)]
struct FullInbox {
    room: Option<RoomPublicState>,
    frames: Vec<(
        String,
        sgs_core::PlayerView,
        Vec<ViewEvent>,
        Option<DraftingPublicState>,
    )>,
    raw_game_frame_texts: Vec<String>,
    replay_ready: Option<(String, MatchResult, String, u32)>,
    rejected: Vec<(PromptId, String)>,
    errors: Vec<(ErrorCode, String)>,
}

impl FullInbox {
    fn last_view(&self) -> Option<&sgs_core::PlayerView> {
        self.frames.last().map(|(_, v, _, _)| v)
    }

    fn ingest(&mut self, raw_text: &str) {
        let msg: ServerMessage = serde_json::from_str(raw_text).expect("valid ServerMessage");
        match msg {
            ServerMessage::RoomSnapshot { room } => self.room = Some(room),
            ServerMessage::GameFrame {
                match_id,
                view,
                events,
                drafting,
            } => {
                self.raw_game_frame_texts.push(raw_text.to_owned());
                self.frames.push((match_id, *view, events, drafting));
            }
            ServerMessage::ReplayReady {
                match_id,
                result,
                final_state_hash_hex,
                total_actions,
            } => {
                self.replay_ready = Some((match_id, result, final_state_hash_hex, total_actions));
            }
            ServerMessage::ActionRejected { prompt_id, reason } => {
                self.rejected.push((prompt_id, reason));
            }
            ServerMessage::Error { code, reason } => {
                self.errors.push((code, reason));
            }
            ServerMessage::Welcome { .. }
            | ServerMessage::SessionAssigned { .. }
            | ServerMessage::Pong { .. } => {}
        }
    }
}

async fn recv_raw(ws: &mut WsClient) -> String {
    let frame = timeout(Duration::from_secs(10), ws.next())
        .await
        .expect("timed out waiting for ws frame")
        .expect("expected ws frame")
        .expect("ws ok");
    frame.to_text().expect("text ws frame").to_owned()
}

async fn drain_full_until<F>(ws: &mut WsClient, inbox: &mut FullInbox, mut pred: F)
where
    F: FnMut(&FullInbox) -> bool,
{
    while !pred(inbox) {
        let raw = recv_raw(ws).await;
        inbox.ingest(&raw);
    }
}

fn is_hidden_zone(zone: Zone) -> bool {
    matches!(
        zone,
        Zone::DrawPile | Zone::Hand(_) | Zone::SpecialPile(_, SpecialPileKind::Qianxun)
    )
}

#[tokio::test]
async fn full_match_to_finished_persists_verifiable_replay_and_supports_rematch() {
    let tmp = TempDir::new().unwrap();
    let (port, server) = spawn_test_server(ServerConfig {
        replays_dir: tmp.path().to_path_buf(),
        fixed_seed: Some(2026_0501),
        ai_min_step_delay_override_ms: Some(0),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let mut c1 = connect_ws(&url).await;
    let mut c2 = connect_ws(&url).await;
    let (m1, _, _) = join_new(&mut c1, "曹操").await;
    let (m2, _, _) = join_new(&mut c2, "刘备").await;

    // Configure custom Lobby settings so we can verify Rematch preserves them.
    let custom_settings = RoomSettings {
        ai_preset: AiPreset::Fast,
        ai_max_think_ms: 1500,
        ai_min_step_delay_ms: 250,
        human_turn_timeout_secs: None,
    };
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::UpdateSettings {
                settings: custom_settings.clone(),
            },
        },
    )
    .await;

    let mut i1 = FullInbox::default();
    let mut i2 = FullInbox::default();
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.settings == custom_settings)
    })
    .await;
    drain_full_until(&mut c2, &mut i2, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.settings == custom_settings)
    })
    .await;

    // Start match and switch both humans to AI takeover so the entire 8-player match finishes.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::StartMatch,
        },
    )
    .await;
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Drafting)
    })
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

    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Finished)
            && ib.replay_ready.is_some()
            && ib
                .last_view()
                .is_some_and(|v| v.status == MatchStatus::Finished)
    })
    .await;
    drain_full_until(&mut c2, &mut i2, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Finished)
            && ib.replay_ready.is_some()
            && ib
                .last_view()
                .is_some_and(|v| v.status == MatchStatus::Finished)
    })
    .await;

    // Verify all 8 real roles are revealed in Finished view (1 Lord, 2 Loyalist, 4 Rebel, 1 Renegade).
    let final_view = i1.last_view().unwrap();
    let mut role_counts = [0u8; 4];
    for s in &final_view.seats {
        match s.role.expect("all 8 roles must be revealed at Finished") {
            Role::Lord => role_counts[0] += 1,
            Role::Loyalist => role_counts[1] += 1,
            Role::Rebel => role_counts[2] += 1,
            Role::Renegade => role_counts[3] += 1,
        }
    }
    assert_eq!(role_counts, [1, 2, 4, 1]);

    // Verify Replay JSON persisted atomically on disk and passes `Replay::verify_and_replay()`.
    let (match_id, result, hash_hex, total_actions) = i1.replay_ready.clone().unwrap();
    let replay_path = tmp.path().join(format!("{match_id}.json"));
    assert!(replay_path.exists(), "replay JSON must exist on disk");
    let entries: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries.iter().all(|name| !name.ends_with(".tmp")),
        "atomic write must leave no .tmp files: {entries:?}"
    );

    let json = fs::read_to_string(&replay_path).unwrap();
    let replay = Replay::from_json(&json).expect("valid Replay JSON");
    let trace = replay
        .verify_and_replay()
        .expect("on-disk Replay must verify bit-exact");
    assert_eq!(trace.result, result);
    assert_eq!(trace.total_steps, total_actions as usize);
    assert_eq!(format!("0x{:016x}", trace.final_state_hash), hash_hex);

    // Host clicks Rematch -> both online humans return to Lobby with preserved settings.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::Rematch,
        },
    )
    .await;
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Lobby)
    })
    .await;
    drain_full_until(&mut c2, &mut i2, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Lobby)
    })
    .await;

    let lobby_room = i1.room.as_ref().unwrap();
    assert_eq!(lobby_room.members.len(), 2);
    assert_eq!(lobby_room.settings, custom_settings);
    assert!(
        lobby_room
            .members
            .iter()
            .all(|m| m.seat.is_none() && !m.ai_takeover)
    );

    server.abort();
}

#[tokio::test]
async fn three_layer_action_rejection_preserves_state_and_human_timeout_falls_back() {
    let tmp = TempDir::new().unwrap();
    let (port, server) = spawn_test_server(ServerConfig {
        replays_dir: tmp.path().to_path_buf(),
        fixed_seed: Some(2026_0502),
        ai_min_step_delay_override_ms: Some(0),
        human_turn_timeout_override: Some(Duration::from_millis(250)),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let mut c1 = connect_ws(&url).await;
    let mut c2 = connect_ws(&url).await;
    let (m1, _, _) = join_new(&mut c1, "甲").await;
    let (m2, _, _) = join_new(&mut c2, "乙").await;

    // Enable optional human turn timeout in settings.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::UpdateSettings {
                settings: RoomSettings {
                    human_turn_timeout_secs: Some(15),
                    ..Default::default()
                },
            },
        },
    )
    .await;
    let mut i1 = FullInbox::default();
    let mut i2 = FullInbox::default();
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.settings.human_turn_timeout_secs == Some(15))
    })
    .await;
    drain_full_until(&mut c2, &mut i2, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.settings.human_turn_timeout_secs == Some(15))
    })
    .await;

    // Start match and complete draft quickly by temporarily letting AI lock non-lords if needed,
    // or manually picking generals. Let's pick manually cleanly.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::StartMatch,
        },
    )
    .await;
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Drafting)
            && ib.last_view().is_some()
    })
    .await;
    drain_full_until(&mut c2, &mut i2, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Drafting)
            && ib.last_view().is_some()
    })
    .await;

    // Complete drafting manually for whichever human holds prompts.
    loop {
        if i1
            .last_view()
            .is_some_and(|v| v.status == MatchStatus::Playing)
            && i2
                .last_view()
                .is_some_and(|v| v.status == MatchStatus::Playing)
        {
            break;
        }
        let mut submitted = false;
        for (ws, ib) in [(&mut c1, &mut i1), (&mut c2, &mut i2)] {
            if let Some(prompt) = ib.last_view().and_then(|v| v.my_prompt.clone()) {
                match &prompt.kind {
                    PromptKind::DraftLord { candidates }
                    | PromptKind::DraftOther { candidates, .. } => {
                        send_msg(
                            ws,
                            &ClientMessage::SubmitAction {
                                prompt_id: prompt.id,
                                action: Action::PickGeneral {
                                    general_id: candidates[0],
                                },
                            },
                        )
                        .await;
                        submitted = true;
                    }
                    _ => {}
                }
            }
        }
        if submitted {
            let prev1 = i1.frames.len();
            let prev2 = i2.frames.len();
            drain_full_until(&mut c1, &mut i1, |ib| ib.frames.len() > prev1).await;
            drain_full_until(&mut c2, &mut i2, |ib| ib.frames.len() > prev2).await;
        } else {
            let prev1 = i1.frames.len();
            drain_full_until(&mut c1, &mut i1, |ib| ib.frames.len() > prev1).await;
            drain_full_until(&mut c2, &mut i2, |ib| {
                ib.last_view().map(|v| v.frame_seq) == i1.last_view().map(|v| v.frame_seq)
            })
            .await;
        }
    }

    // Wait until one of the 2 humans has an active Playing prompt.
    let (active_idx, active_prompt, frame_seq_before) = loop {
        if let Some(v1) = i1.last_view()
            && let Some(p) = v1.my_prompt.clone()
        {
            break (0usize, p, v1.frame_seq);
        }
        if let Some(v2) = i2.last_view()
            && let Some(p) = v2.my_prompt.clone()
        {
            break (1usize, p, v2.frame_seq);
        }
        let raw1 = recv_raw(&mut c1).await;
        i1.ingest(&raw1);
        let raw2 = recv_raw(&mut c2).await;
        i2.ingest(&raw2);
    };

    let (active_ws, active_ib, other_ws, other_ib) = if active_idx == 0 {
        (&mut c1, &mut i1, &mut c2, &mut i2)
    } else {
        (&mut c2, &mut i2, &mut c1, &mut i1)
    };
    let _ = (&m1, &m2);

    // Layer 1: Wrong seat submits action with the active prompt_id -> ActionRejected.
    let prev_rej_other = other_ib.rejected.len();
    send_msg(
        other_ws,
        &ClientMessage::SubmitAction {
            prompt_id: active_prompt.id,
            action: Action::EndPlayPhase,
        },
    )
    .await;
    drain_full_until(other_ws, other_ib, |ib| ib.rejected.len() > prev_rej_other).await;
    assert_eq!(other_ib.rejected.last().unwrap().0, active_prompt.id);

    // Layer 2: Stale / mismatched prompt_id from active seat -> ActionRejected.
    let stale_pid = PromptId(active_prompt.id.0 + 777);
    let prev_rej_active = active_ib.rejected.len();
    send_msg(
        active_ws,
        &ClientMessage::SubmitAction {
            prompt_id: stale_pid,
            action: Action::EndPlayPhase,
        },
    )
    .await;
    drain_full_until(active_ws, active_ib, |ib| {
        ib.rejected.len() > prev_rej_active
    })
    .await;
    assert_eq!(active_ib.rejected.last().unwrap().0, stale_pid);

    // Layer 3: Invalid Action for Playing prompt -> ActionRejected.
    let prev_rej_active = active_ib.rejected.len();
    send_msg(
        active_ws,
        &ClientMessage::SubmitAction {
            prompt_id: active_prompt.id,
            action: Action::PickGeneral {
                general_id: GeneralId(0),
            },
        },
    )
    .await;
    drain_full_until(active_ws, active_ib, |ib| {
        ib.rejected.len() > prev_rej_active
    })
    .await;
    assert_eq!(active_ib.rejected.last().unwrap().0, active_prompt.id);

    // State must NOT have mutated from any of the 3 rejected actions.
    assert_eq!(active_ib.last_view().unwrap().frame_seq, frame_seq_before);

    // Now do nothing and wait for optional human turn timeout to auto-fallback and advance frame_seq!
    drain_full_until(active_ws, active_ib, |ib| {
        ib.last_view()
            .is_some_and(|v| v.frame_seq > frame_seq_before)
    })
    .await;

    server.abort();
}

#[tokio::test]
async fn host_ai_takeover_immediate_handoff_self_reclaim_and_two_step_abort() {
    let tmp = TempDir::new().unwrap();
    let (port, server) = spawn_test_server(ServerConfig {
        replays_dir: tmp.path().to_path_buf(),
        fixed_seed: Some(2026_0503),
        ai_min_step_delay_override_ms: Some(0),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let mut c1 = connect_ws(&url).await;
    let mut c2 = connect_ws(&url).await;
    let (m1, _, _) = join_new(&mut c1, "房主").await;
    let (m2, _, _) = join_new(&mut c2, "客座").await;

    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::StartMatch,
        },
    )
    .await;
    let mut i1 = FullInbox::default();
    let mut i2 = FullInbox::default();
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Drafting)
            && ib.last_view().is_some()
    })
    .await;
    drain_full_until(&mut c2, &mut i2, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Drafting)
            && ib.last_view().is_some()
    })
    .await;

    // Complete drafting manually.
    loop {
        if i1
            .last_view()
            .is_some_and(|v| v.status == MatchStatus::Playing)
            && i2
                .last_view()
                .is_some_and(|v| v.status == MatchStatus::Playing)
        {
            break;
        }
        let mut submitted = false;
        for (ws, ib) in [(&mut c1, &mut i1), (&mut c2, &mut i2)] {
            if let Some(prompt) = ib.last_view().and_then(|v| v.my_prompt.clone()) {
                match &prompt.kind {
                    PromptKind::DraftLord { candidates }
                    | PromptKind::DraftOther { candidates, .. } => {
                        send_msg(
                            ws,
                            &ClientMessage::SubmitAction {
                                prompt_id: prompt.id,
                                action: Action::PickGeneral {
                                    general_id: candidates[0],
                                },
                            },
                        )
                        .await;
                        submitted = true;
                    }
                    _ => {}
                }
            }
        }
        if submitted {
            let prev1 = i1.frames.len();
            let prev2 = i2.frames.len();
            drain_full_until(&mut c1, &mut i1, |ib| ib.frames.len() > prev1).await;
            drain_full_until(&mut c2, &mut i2, |ib| ib.frames.len() > prev2).await;
        } else {
            let prev1 = i1.frames.len();
            drain_full_until(&mut c1, &mut i1, |ib| ib.frames.len() > prev1).await;
            drain_full_until(&mut c2, &mut i2, |ib| {
                ib.last_view().map(|v| v.frame_seq) == i1.last_view().map(|v| v.frame_seq)
            })
            .await;
        }
    }

    // Wait until a human has an active prompt during Playing.
    let (active_member_id, active_idx, seq_before) = loop {
        if let Some(v1) = i1.last_view()
            && v1.my_prompt.is_some()
        {
            break (m1.clone(), 0usize, v1.frame_seq);
        }
        if let Some(v2) = i2.last_view()
            && v2.my_prompt.is_some()
        {
            break (m2.clone(), 1usize, v2.frame_seq);
        }
        let raw1 = recv_raw(&mut c1).await;
        i1.ingest(&raw1);
        let raw2 = recv_raw(&mut c2).await;
        i2.ingest(&raw2);
    };

    // Host toggles AI takeover ON for that active human -> AI immediately advances the active prompt!
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::SetAiManaged {
                member_id: active_member_id.clone(),
                enabled: true,
            },
        },
    )
    .await;

    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.last_view().is_some_and(|v| v.frame_seq > seq_before)
            && ib.room.as_ref().is_some_and(|r| {
                r.members
                    .iter()
                    .find(|m| m.member_id == active_member_id)
                    .is_some_and(|m| m.ai_takeover)
            })
    })
    .await;

    // That human sends ReclaimSeat -> ai_takeover flips back to false.
    let reclaim_ws = if active_idx == 0 { &mut c1 } else { &mut c2 };
    send_msg(
        reclaim_ws,
        &ClientMessage::RoomControl {
            control: RoomControl::ReclaimSeat,
        },
    )
    .await;
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room.as_ref().is_some_and(|r| {
            r.members
                .iter()
                .find(|m| m.member_id == active_member_id)
                .is_some_and(|m| !m.ai_takeover)
        })
    })
    .await;

    // Two-step abort: confirmed=false must be rejected without leaving Playing.
    let prev_err = i1.errors.len();
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::AbortMatch { confirmed: false },
        },
    )
    .await;
    drain_full_until(&mut c1, &mut i1, |ib| ib.errors.len() > prev_err).await;
    assert_eq!(i1.errors.last().unwrap().0, ErrorCode::ConfirmationRequired);
    assert_eq!(i1.room.as_ref().unwrap().phase, RoomPhase::Playing);

    // Two-step abort: confirmed=true cleanly returns all humans to Lobby.
    send_msg(
        &mut c1,
        &ClientMessage::RoomControl {
            control: RoomControl::AbortMatch { confirmed: true },
        },
    )
    .await;
    drain_full_until(&mut c1, &mut i1, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Lobby)
    })
    .await;
    drain_full_until(&mut c2, &mut i2, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Lobby)
    })
    .await;
    assert!(
        i1.room
            .as_ref()
            .unwrap()
            .members
            .iter()
            .all(|m| m.seat.is_none() && !m.ai_takeover)
    );

    server.abort();
}

#[tokio::test]
async fn eight_seat_and_dead_pre_finish_zero_leakage_audit_across_full_match() {
    let tmp = TempDir::new().unwrap();
    let (port, server) = spawn_test_server(ServerConfig {
        replays_dir: tmp.path().to_path_buf(),
        fixed_seed: Some(2026_0504),
        ai_min_step_delay_override_ms: Some(0),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let mut clients = Vec::with_capacity(8);
    let mut member_ids = Vec::with_capacity(8);
    for idx in 0..8 {
        let mut ws = connect_ws(&url).await;
        let (mid, _, _) = join_new(&mut ws, &format!("玩家{idx}")).await;
        clients.push(ws);
        member_ids.push(mid);
    }

    // Start match and delegate all 8 seats to AI takeover so all 8 live WS clients observe
    // every single frame of a complete 8-player match including pre-finish deaths!
    send_msg(
        &mut clients[0],
        &ClientMessage::RoomControl {
            control: RoomControl::StartMatch,
        },
    )
    .await;
    for mid in &member_ids {
        send_msg(
            &mut clients[0],
            &ClientMessage::RoomControl {
                control: RoomControl::SetAiManaged {
                    member_id: mid.clone(),
                    enabled: true,
                },
            },
        )
        .await;
    }

    let mut inboxes: Vec<FullInbox> = (0..8).map(|_| FullInbox::default()).collect();
    for (ws, inbox) in clients.iter_mut().zip(inboxes.iter_mut()) {
        drain_full_until(ws, inbox, |ib| {
            ib.room
                .as_ref()
                .is_some_and(|r| r.phase == RoomPhase::Finished)
                && ib.replay_ready.is_some()
        })
        .await;
    }

    let mut observed_dead_pre_finish_frames = 0usize;

    for inbox in &inboxes {
        for (raw_text, (_, view, events, _)) in
            inbox.raw_game_frame_texts.iter().zip(inbox.frames.iter())
        {
            // Zero AI markers or draw_pile card array in any GameFrame wire text.
            assert!(
                !raw_text.contains("\"is_ai\"")
                    && !raw_text.contains("\"ai_takeover\"")
                    && !raw_text.contains("\"ai_thinking\"")
                    && !raw_text.contains("\"draw_pile\":"),
                "GameFrame leaked forbidden field: {raw_text}"
            );

            let viewer_seat = view
                .viewer_seat
                .expect("player GameFrame must have viewer_seat");
            let viewer_alive = view.seats[viewer_seat.index()].alive;

            if view.status != MatchStatus::Finished {
                // Hidden roles of other alive non-lord seats MUST remain None before Finished.
                for (s, seat_view) in view.seats.iter().enumerate() {
                    let target = Seat(s as u8);
                    if target != viewer_seat && target != Seat::LORD && seat_view.alive {
                        assert!(
                            seat_view.role.is_none(),
                            "hidden Role of alive {target:?} leaked to {viewer_seat:?}"
                        );
                    }
                }

                // Dead pre-finish human MUST receive public-only view & fully redacted hidden events!
                if !viewer_alive {
                    observed_dead_pre_finish_frames += 1;
                    assert!(
                        view.my_hand.is_empty(),
                        "dead pre-finish seat {viewer_seat:?} received non-empty my_hand"
                    );
                    assert!(
                        view.my_prompt.is_none(),
                        "dead pre-finish seat {viewer_seat:?} received my_prompt"
                    );
                    for sv in &view.seats {
                        assert!(sv.distance_from_me.is_none());
                        assert!(!sv.in_my_attack_range);
                    }
                    for ev in events {
                        match ev {
                            ViewEvent::CardsMoved {
                                cards, from, to, ..
                            } if is_hidden_zone(*from) && is_hidden_zone(*to) => {
                                assert!(
                                    cards.is_none(),
                                    "dead pre-finish seat {viewer_seat:?} received hidden CardsMoved CardIds: {ev:?}"
                                );
                            }
                            ViewEvent::CardMoveSkipped {
                                card_id,
                                expected_from,
                                actual_zone,
                                ..
                            } if is_hidden_zone(*expected_from) && is_hidden_zone(*actual_zone) => {
                                assert!(
                                    card_id.is_none(),
                                    "dead pre-finish seat {viewer_seat:?} received hidden CardMoveSkipped CardId: {ev:?}"
                                );
                            }
                            _ => {}
                        }
                    }
                } else {
                    // Alive viewer MUST NOT see other seats' hidden-to-hidden moves.
                    for ev in events {
                        if let ViewEvent::CardsMoved {
                            cards, from, to, ..
                        } = ev
                        {
                            let touches_me = *from == Zone::Hand(viewer_seat)
                                || *to == Zone::Hand(viewer_seat)
                                || *from
                                    == Zone::SpecialPile(viewer_seat, SpecialPileKind::Qianxun)
                                || *to == Zone::SpecialPile(viewer_seat, SpecialPileKind::Qianxun);
                            if !touches_me && is_hidden_zone(*from) && is_hidden_zone(*to) {
                                assert!(
                                    cards.is_none(),
                                    "alive seat {viewer_seat:?} received other seat's hidden CardsMoved CardIds: {ev:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    assert!(
        observed_dead_pre_finish_frames > 0,
        "audit must observe at least one real dead pre-finish frame during the 8-player match"
    );

    server.abort();
}

#[tokio::test]
async fn start_match_excludes_offline_lobby_members_and_starts_without_stalling() {
    let tmp = TempDir::new().unwrap();
    let (port, server) = spawn_test_server(ServerConfig {
        replays_dir: tmp.path().to_path_buf(),
        fixed_seed: Some(2026_0911),
        ai_min_step_delay_override_ms: Some(0),
        ..Default::default()
    });
    let url = format!("ws://127.0.0.1:{port}/ws");

    let mut host = connect_ws(&url).await;
    let mut offline_guest = connect_ws(&url).await;
    let (host_id, _, _) = join_new(&mut host, "在线房主").await;
    let (guest_id, _, _) = join_new(&mut offline_guest, "掉线成员").await;

    let mut host_inbox = ClientInbox::default();
    drain_until(&mut host, &mut host_inbox, |ib| {
        ib.room.as_ref().is_some_and(|r| r.members.len() == 2)
    })
    .await;

    // Guest drops connection in Lobby before StartMatch (stays offline, NOT kicked).
    drop(offline_guest);
    drain_until(&mut host, &mut host_inbox, |ib| {
        ib.room.as_ref().is_some_and(|r| {
            r.members
                .iter()
                .any(|m| m.member_id == guest_id && !m.online)
        })
    })
    .await;

    // Host starts the match -> offline member must be pruned and NOT seated!
    send_msg(
        &mut host,
        &ClientMessage::RoomControl {
            control: RoomControl::StartMatch,
        },
    )
    .await;

    drain_until(&mut host, &mut host_inbox, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Drafting)
            && ib.last_frame.is_some()
    })
    .await;

    let room = host_inbox.room.as_ref().unwrap();
    assert_eq!(
        room.members.len(),
        1,
        "offline Lobby member must be pruned on StartMatch, got {:?}",
        room.members
    );
    assert_eq!(room.members[0].member_id, host_id);
    assert!(room.members[0].seat.is_some());

    // Host completes its single draft pick -> match must immediately enter Playing (never stalled by offline guest).
    let (_, view, _) = host_inbox.last_frame.as_ref().unwrap();
    let prompt = view
        .my_prompt
        .as_ref()
        .expect("online host must receive a draft prompt");
    let chosen = match &prompt.kind {
        PromptKind::DraftLord { candidates } | PromptKind::DraftOther { candidates, .. } => {
            candidates[0]
        }
        other => panic!("expected draft prompt, got {other:?}"),
    };
    send_msg(
        &mut host,
        &ClientMessage::SubmitAction {
            prompt_id: prompt.id,
            action: Action::PickGeneral { general_id: chosen },
        },
    )
    .await;

    drain_until(&mut host, &mut host_inbox, |ib| {
        ib.room
            .as_ref()
            .is_some_and(|r| r.phase == RoomPhase::Playing)
    })
    .await;

    server.abort();
}
