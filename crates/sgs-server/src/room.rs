use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sgs_ai::AiSeat;
use sgs_core::SEAT_COUNT;
use tokio::sync::mpsc;
use tracing::{debug, error};

use crate::match_session::{AiEventSync, AiTaskSpec, TaskKey, persist_replay_to_disk};
use crate::protocol::{Action, PromptId, RoomControl, ServerMessage};
use crate::room_core::{RoomCore, RoomCoreConfig, RoomEffect};

pub use crate::room_core::generate_admin_passcode;

#[derive(Debug)]
pub(crate) enum WsCommand {
    Send(ServerMessage),
    SendAndClose(ServerMessage),
}

pub(crate) type WsSender = mpsc::UnboundedSender<WsCommand>;

#[derive(Default)]
struct SeatAiRuntime {
    generation: u64,
    last_task_token: u64,
    ai: Option<AiSeat>,
}

/// Thin async I/O adapter around the pure synchronous `RoomCore`.
///
/// Invariant: `self.core` mutex is NEVER held across `.await`, WebSocket sends,
/// AI computation, or filesystem persistence. Per-`Seat` stateful `AiSeat` instances
/// live inside `self.ai_seats` and are driven strictly inside `tokio::task::spawn_blocking`.
#[derive(Clone)]
pub(crate) struct RoomHub {
    core: Arc<Mutex<RoomCore>>,
    conns: Arc<Mutex<HashMap<u64, WsSender>>>,
    ai_seats: Arc<[Mutex<SeatAiRuntime>; SEAT_COUNT as usize]>,
    replays_dir: Arc<PathBuf>,
}

impl RoomHub {
    pub fn new(
        admin_passcode: String,
        replays_dir: PathBuf,
        fixed_seed: Option<u64>,
        ai_min_step_delay_override_ms: Option<u32>,
        human_turn_timeout_override: Option<Duration>,
    ) -> Self {
        let core = RoomCore::new(RoomCoreConfig {
            admin_passcode,
            fixed_seed,
            ai_min_step_delay_override_ms,
            human_turn_timeout_override,
        });
        Self {
            core: Arc::new(Mutex::new(core)),
            conns: Arc::new(Mutex::new(HashMap::new())),
            ai_seats: Arc::new(std::array::from_fn(
                |_| Mutex::new(SeatAiRuntime::default()),
            )),
            replays_dir: Arc::new(replays_dir),
        }
    }

    pub fn register_connection(&self, tx: WsSender) -> u64 {
        let conn_id = {
            let mut core = self.core.lock().expect("room core mutex poisoned");
            core.allocate_conn_id()
        };
        let mut conns = self.conns.lock().expect("conns mutex poisoned");
        conns.insert(conn_id, tx);
        conn_id
    }

    pub fn join_room(&self, conn_id: u64, nickname: String, session_token: Option<String>) {
        let effects = {
            let mut core = self.core.lock().expect("room core mutex poisoned");
            core.join_room(conn_id, nickname, session_token)
        };
        self.execute_effects(effects);
    }

    pub fn handle_room_control(&self, conn_id: u64, is_loopback: bool, control: RoomControl) {
        let effects = {
            let mut core = self.core.lock().expect("room core mutex poisoned");
            core.handle_room_control(conn_id, is_loopback, control)
        };
        self.execute_effects(effects);
    }

    pub fn submit_action(&self, conn_id: u64, prompt_id: PromptId, action: Action) {
        let effects = {
            let mut core = self.core.lock().expect("room core mutex poisoned");
            core.submit_action(conn_id, prompt_id, action)
        };
        self.execute_effects(effects);
    }

    pub fn disconnect(&self, conn_id: u64) {
        {
            let mut conns = self.conns.lock().expect("conns mutex poisoned");
            conns.remove(&conn_id);
        }
        let effects = {
            let mut core = self.core.lock().expect("room core mutex poisoned");
            core.disconnect(conn_id)
        };
        self.execute_effects(effects);
    }

    fn send_to_conn(&self, conn_id: u64, cmd: WsCommand, remove_sender: bool) {
        let tx = {
            let mut conns = self.conns.lock().expect("conns mutex poisoned");
            if remove_sender {
                conns.remove(&conn_id)
            } else {
                conns.get(&conn_id).cloned()
            }
        };
        if let Some(tx) = tx {
            let _ = tx.send(cmd);
        }
    }

    fn execute_effects(&self, effects: Vec<RoomEffect>) {
        for effect in effects {
            match effect {
                RoomEffect::Send { conn_id, msg } => {
                    self.send_to_conn(conn_id, WsCommand::Send(msg), false);
                }
                RoomEffect::SendAndClose { conn_id, msg } => {
                    self.send_to_conn(conn_id, WsCommand::SendAndClose(msg), true);
                }
                RoomEffect::ScheduleAi(spec) => {
                    let hub = self.clone();
                    let ai_seats = Arc::clone(&self.ai_seats);
                    tokio::spawn(async move {
                        let AiTaskSpec {
                            key,
                            purpose,
                            view,
                            determinizer,
                            event_sync,
                            preset,
                            budget,
                            min_delay_ms,
                            step_seed,
                        } = *spec;
                        let TaskKey {
                            generation,
                            task_token,
                            seat,
                            prompt_id,
                        } = key;
                        debug!(
                            generation,
                            task_token,
                            seat = ?seat,
                            prompt_id = ?prompt_id,
                            purpose = ?purpose,
                            preset = ?preset,
                            budget = ?budget,
                            "running off-mutex stateful AiSeat decision task"
                        );
                        let started = Instant::now();
                        let chosen = match tokio::task::spawn_blocking(move || {
                            let mut runtime = ai_seats[seat.index()]
                                .lock()
                                .expect("ai seat mutex poisoned");

                            if generation < runtime.generation
                                || (generation == runtime.generation
                                    && task_token <= runtime.last_task_token)
                            {
                                return None;
                            }

                            if generation != runtime.generation {
                                runtime.generation = generation;
                                runtime.last_task_token = 0;
                                runtime.ai = None;
                            }
                            runtime.last_task_token = task_token;

                            let ai = runtime.ai.get_or_insert_with(|| AiSeat::new(seat, preset));
                            ai.set_preset(preset);
                            match &event_sync {
                                AiEventSync::Rebuild(history) => ai.rebuild_from_history(history),
                                AiEventSync::Incremental(delta) => {
                                    for ev in delta {
                                        ai.observe(ev);
                                    }
                                }
                            }
                            Some(ai.decide(&view, Some(determinizer), budget, step_seed))
                        })
                        .await
                        {
                            Ok(Some(action)) => action,
                            Ok(None) => return,
                            Err(err) => {
                                error!(error = %err, "AI spawn_blocking task failed");
                                return;
                            }
                        };

                        if min_delay_ms > 0 {
                            let target = Duration::from_millis(u64::from(min_delay_ms));
                            if let Some(remaining) = target.checked_sub(started.elapsed())
                                && !remaining.is_zero()
                            {
                                tokio::time::sleep(remaining).await;
                            }
                        } else {
                            tokio::task::yield_now().await;
                        }

                        let next_effects = {
                            let mut core = hub.core.lock().expect("room core mutex poisoned");
                            core.on_ai_action_completed(key, chosen)
                        };
                        hub.execute_effects(next_effects);
                    });
                }
                RoomEffect::ScheduleTimeout(spec) => {
                    let hub = self.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(spec.duration).await;
                        let next_effects = {
                            let mut core = hub.core.lock().expect("room core mutex poisoned");
                            core.on_timeout(spec.key)
                        };
                        hub.execute_effects(next_effects);
                    });
                }
                RoomEffect::PersistReplay(task) => {
                    let hub = self.clone();
                    let replays_dir = Arc::clone(&self.replays_dir);
                    tokio::spawn(async move {
                        let generation = task.generation;
                        let ready_info = task.ready_info.clone();
                        let persist_result = tokio::task::spawn_blocking(move || {
                            persist_replay_to_disk(&replays_dir, &task)
                        })
                        .await;
                        match persist_result {
                            Ok(Ok(())) => {
                                let next_effects = {
                                    let mut core =
                                        hub.core.lock().expect("room core mutex poisoned");
                                    core.on_replay_persisted(generation, ready_info)
                                };
                                hub.execute_effects(next_effects);
                            }
                            Ok(Err(err)) => {
                                error!(error = %err, "failed to persist replay JSON to disk");
                            }
                            Err(err) => {
                                error!(error = %err, "replay persistence spawn_blocking task failed");
                            }
                        }
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use sgs_core::{MatchStatus, PromptKind, Replay};
    use tempfile::TempDir;
    use tokio::time::timeout;

    use super::*;
    use crate::protocol::{AiPreset, MemberId, RoomPhase, RoomSettings};

    async fn recv_cmd(rx: &mut mpsc::UnboundedReceiver<WsCommand>) -> WsCommand {
        timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("timed out waiting for WsCommand")
            .expect("channel closed unexpectedly")
    }

    #[tokio::test]
    async fn room_hub_offloads_ai_and_persists_replay_to_disk_before_emitting_replay_ready() {
        let tmp = TempDir::new().unwrap();
        let hub = RoomHub::new(
            "TEST-1234".to_owned(),
            tmp.path().to_path_buf(),
            Some(2026_0501),
            Some(0),
            None,
        );

        let (tx, mut rx) = mpsc::unbounded_channel();
        let conn_id = hub.register_connection(tx);
        hub.join_room(conn_id, "曹操".to_owned(), None);

        let member_id: MemberId = match recv_cmd(&mut rx).await {
            WsCommand::Send(ServerMessage::SessionAssigned { member_id, .. }) => member_id,
            other => panic!("expected SessionAssigned, got {other:?}"),
        };
        let _ = recv_cmd(&mut rx).await; // Lobby RoomSnapshot

        hub.handle_room_control(
            conn_id,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    ai_preset: AiPreset::Fast,
                    ai_max_think_ms: 100,
                    ai_min_step_delay_ms: 0,
                    human_turn_timeout_secs: None,
                },
            },
        );
        let _ = recv_cmd(&mut rx).await; // Updated Lobby RoomSnapshot

        hub.handle_room_control(conn_id, true, RoomControl::StartMatch);
        hub.handle_room_control(
            conn_id,
            true,
            RoomControl::SetAiManaged {
                member_id,
                enabled: true,
            },
        );

        let mut saw_finished_frame = false;
        let mut saw_finished_snapshot = false;
        let replay_ready = loop {
            match recv_cmd(&mut rx).await {
                WsCommand::Send(ServerMessage::RoomSnapshot { room }) => {
                    if room.phase == RoomPhase::Finished {
                        saw_finished_snapshot = true;
                    }
                }
                WsCommand::Send(ServerMessage::GameFrame { view, .. }) => {
                    if view.status == MatchStatus::Finished {
                        saw_finished_frame = true;
                    }
                }
                WsCommand::Send(ServerMessage::ReplayReady {
                    match_id,
                    result,
                    final_state_hash_hex,
                    total_actions,
                }) => {
                    // Invariant: Finished snapshot + GameFrame already emitted, AND file already on disk!
                    assert!(saw_finished_snapshot);
                    assert!(saw_finished_frame);
                    let replay_path = tmp.path().join(format!("{match_id}.json"));
                    assert!(
                        replay_path.exists(),
                        "Replay JSON must already exist on disk when ReplayReady arrives"
                    );
                    break (match_id, result, final_state_hash_hex, total_actions);
                }
                WsCommand::Send(_) => {}
                WsCommand::SendAndClose(msg) => panic!("unexpected close: {msg:?}"),
            }
        };

        let (match_id, result, hash_hex, total_actions) = replay_ready;
        let json = fs::read_to_string(tmp.path().join(format!("{match_id}.json"))).unwrap();
        let replay = Replay::from_json(&json).expect("valid Replay JSON");
        let trace = replay.verify_and_replay().expect("bit-exact replay");
        assert_eq!(trace.result, result);
        assert_eq!(trace.total_steps, total_actions as usize);
        assert_eq!(format!("0x{:016x}", trace.final_state_hash), hash_hex);
    }

    #[tokio::test]
    async fn room_hub_drives_stateful_ai_seat_across_mid_match_takeover_and_rematch() {
        let tmp = TempDir::new().unwrap();
        let hub = RoomHub::new(
            "TEST-5678".to_owned(),
            tmp.path().to_path_buf(),
            Some(2026_0520),
            Some(0),
            None,
        );

        let (tx, mut rx) = mpsc::unbounded_channel();
        let conn_id = hub.register_connection(tx);
        hub.join_room(conn_id, "刘备".to_owned(), None);

        let member_id: MemberId = match recv_cmd(&mut rx).await {
            WsCommand::Send(ServerMessage::SessionAssigned { member_id, .. }) => member_id,
            other => panic!("expected SessionAssigned, got {other:?}"),
        };
        let _ = recv_cmd(&mut rx).await; // Lobby RoomSnapshot

        hub.handle_room_control(
            conn_id,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    ai_preset: AiPreset::Fast,
                    ai_max_think_ms: 100,
                    ai_min_step_delay_ms: 0,
                    human_turn_timeout_secs: None,
                },
            },
        );
        let _ = recv_cmd(&mut rx).await; // Updated Lobby RoomSnapshot

        // Match 1: human completes draft manually, waits for a Playing prompt (while 7 AI seats
        // run via spawn_blocking stateful AiSeats), then hands over via mid-match SetAiManaged(true).
        hub.handle_room_control(conn_id, true, RoomControl::StartMatch);
        let mut human_seat = None;
        let mut took_over = false;
        let match1_replay = loop {
            match recv_cmd(&mut rx).await {
                WsCommand::Send(ServerMessage::GameFrame { view, .. }) => {
                    if human_seat.is_none() {
                        human_seat = view.viewer_seat;
                    }
                    if let Some(prompt) = &view.my_prompt {
                        match &prompt.kind {
                            PromptKind::DraftLord { candidates }
                            | PromptKind::DraftOther { candidates, .. } => {
                                hub.submit_action(
                                    conn_id,
                                    prompt.id,
                                    Action::PickGeneral {
                                        general_id: candidates[0],
                                    },
                                );
                            }
                            _ if !took_over => {
                                took_over = true;
                                hub.handle_room_control(
                                    conn_id,
                                    true,
                                    RoomControl::SetAiManaged {
                                        member_id: member_id.clone(),
                                        enabled: true,
                                    },
                                );
                            }
                            _ => {}
                        }
                    }
                }
                WsCommand::Send(ServerMessage::ReplayReady {
                    match_id,
                    result,
                    final_state_hash_hex,
                    total_actions,
                }) => break (match_id, result, final_state_hash_hex, total_actions),
                WsCommand::Send(_) => {}
                WsCommand::SendAndClose(msg) => panic!("unexpected close: {msg:?}"),
            }
        };
        assert!(
            took_over,
            "human must reach a Playing prompt and trigger mid-match SetAiManaged(true)"
        );
        let human_seat = human_seat.expect("human was assigned a seat");

        // Verify the taken-over seat's RoomHub AiSeat actually absorbed match history & ran in gen 1.
        let gen1_state = {
            let rt = hub.ai_seats[human_seat.index()]
                .lock()
                .expect("ai seat mutex");
            let ai = rt
                .ai
                .as_ref()
                .expect("RoomHub must instantiate stateful AiSeat for taken-over seat");
            (rt.generation, ai.preset(), ai.observed_events())
        };
        assert_eq!(gen1_state.1, AiPreset::Fast);
        assert!(
            gen1_state.2 > 0,
            "stateful AiSeat must have observed emit-time ViewEvents from history"
        );

        let (m1_id, m1_res, m1_hash, m1_actions) = match1_replay;
        let m1_json = fs::read_to_string(tmp.path().join(format!("{m1_id}.json"))).unwrap();
        let m1_trace = Replay::from_json(&m1_json)
            .expect("valid match 1 Replay JSON")
            .verify_and_replay()
            .expect("match 1 bit-exact replay");
        assert_eq!(m1_trace.result, m1_res);
        assert_eq!(m1_trace.total_steps, m1_actions as usize);
        assert_eq!(format!("0x{:016x}", m1_trace.final_state_hash), m1_hash);

        // Rematch + change AiPreset -> Standard -> start Match 2 (new generation resets AiSeats cleanly!).
        hub.handle_room_control(conn_id, true, RoomControl::Rematch);
        hub.handle_room_control(
            conn_id,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    ai_preset: AiPreset::Standard,
                    ai_max_think_ms: 100,
                    ai_min_step_delay_ms: 0,
                    human_turn_timeout_secs: None,
                },
            },
        );
        hub.handle_room_control(conn_id, true, RoomControl::StartMatch);
        hub.handle_room_control(
            conn_id,
            true,
            RoomControl::SetAiManaged {
                member_id,
                enabled: true,
            },
        );

        let match2_replay = loop {
            match recv_cmd(&mut rx).await {
                WsCommand::Send(ServerMessage::ReplayReady {
                    match_id,
                    result,
                    final_state_hash_hex,
                    total_actions,
                }) => break (match_id, result, final_state_hash_hex, total_actions),
                WsCommand::Send(_) => {}
                WsCommand::SendAndClose(msg) => panic!("unexpected close: {msg:?}"),
            }
        };

        let (m2_id, m2_res, m2_hash, m2_actions) = match2_replay;
        assert_ne!(m2_id, m1_id);
        let m2_json = fs::read_to_string(tmp.path().join(format!("{m2_id}.json"))).unwrap();
        let m2_trace = Replay::from_json(&m2_json)
            .expect("valid match 2 Replay JSON")
            .verify_and_replay()
            .expect("match 2 bit-exact replay");
        assert_eq!(m2_trace.result, m2_res);
        assert_eq!(m2_trace.total_steps, m2_actions as usize);
        assert_eq!(format!("0x{:016x}", m2_trace.final_state_hash), m2_hash);

        // Verify Match 2 advanced generation and updated AiPreset to Standard across active AI seats.
        let mut saw_gen2_standard = false;
        for slot in hub.ai_seats.iter() {
            let rt = slot.lock().expect("ai seat mutex");
            if rt.generation > gen1_state.0
                && let Some(ai) = &rt.ai
                && ai.preset() == AiPreset::Standard
                && ai.observed_events() > 0
            {
                saw_gen2_standard = true;
            }
        }
        assert!(
            saw_gen2_standard,
            "Rematch + StartMatch must reset RoomHub AiSeats for the new generation and updated preset"
        );
    }
}
