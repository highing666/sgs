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
    pub fn new(replays_dir: PathBuf, config: RoomCoreConfig) -> Self {
        let core = RoomCore::new(config);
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

    use sgs_ai::{AiEngineMode, ROLE_PERM_COUNT};
    use sgs_core::{HandNegEvidence, MatchStatus, PromptKind, Replay, Role, ViewEvent};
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

    fn is_non_uniform_belief(belief: &[f64; ROLE_PERM_COUNT]) -> bool {
        let uniform = 1.0 / (ROLE_PERM_COUNT as f64);
        belief.iter().any(|&p| (p - uniform).abs() > 1e-6)
    }

    #[tokio::test]
    async fn room_hub_offloads_ai_and_persists_replay_to_disk_before_emitting_replay_ready() {
        let tmp = TempDir::new().unwrap();
        let hub = RoomHub::new(
            tmp.path().to_path_buf(),
            RoomCoreConfig {
                admin_passcode: "TEST-1234".to_owned(),
                fixed_seed: Some(2026_0501),
                ai_min_step_delay_override_ms: Some(0),
                ai_max_think_override_ms: Some(15),
                human_turn_timeout_override: None,
            },
        );

        let (tx, mut rx) = mpsc::unbounded_channel();
        let conn_id = hub.register_connection(tx);
        hub.join_room(conn_id, "曹操".to_owned(), None);

        let member_id: MemberId = match recv_cmd(&mut rx).await {
            WsCommand::Send(ServerMessage::SessionAssigned { member_id, .. }) => member_id,
            other => panic!("expected SessionAssigned, got {other:?}"),
        };
        match recv_cmd(&mut rx).await {
            WsCommand::Send(ServerMessage::RoomSnapshot { room }) => {
                assert_eq!(room.settings, RoomSettings::default());
                assert_eq!(room.settings.ai_max_think_ms, 2500);
            }
            other => panic!("expected Lobby RoomSnapshot, got {other:?}"),
        }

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

        // Verify off-mutex spawn_blocking AI seats ran M4 FullSearch with non-uniform 105-dim beliefs.
        let mut active_full_search_seats = 0usize;
        for slot in hub.ai_seats.iter() {
            let rt = slot.lock().expect("ai seat mutex");
            if let Some(ai) = &rt.ai {
                assert_eq!(ai.engine_mode(), AiEngineMode::FullSearch);
                assert!(ai.observed_events() > 0);
                assert!(
                    is_non_uniform_belief(ai.public_belief()),
                    "M4 FullSearch AiSeat must maintain non-uniform 105-dim Role belief"
                );
                active_full_search_seats += 1;
            }
        }
        assert!(
            active_full_search_seats >= 4,
            "expected multiple AI seats to execute off-mutex FullSearch decisions"
        );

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
            tmp.path().to_path_buf(),
            RoomCoreConfig {
                admin_passcode: "TEST-5678".to_owned(),
                fixed_seed: Some(2026_0520),
                ai_min_step_delay_override_ms: Some(0),
                ai_max_think_override_ms: Some(15),
                human_turn_timeout_override: None,
            },
        );

        let (tx, mut rx) = mpsc::unbounded_channel();
        let conn_id = hub.register_connection(tx);
        hub.join_room(conn_id, "刘备".to_owned(), None);

        let member_id: MemberId = match recv_cmd(&mut rx).await {
            WsCommand::Send(ServerMessage::SessionAssigned { member_id, .. }) => member_id,
            other => panic!("expected SessionAssigned, got {other:?}"),
        };
        match recv_cmd(&mut rx).await {
            WsCommand::Send(ServerMessage::RoomSnapshot { room }) => {
                assert_eq!(room.settings.ai_max_think_ms, 2500);
            }
            other => panic!("expected Lobby RoomSnapshot, got {other:?}"),
        }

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
        let mut human_role: Option<Role> = None;
        let mut took_over = false;
        let mut collected_events: Vec<ViewEvent> = Vec::new();
        let mut live_observer: Option<AiSeat> = None;
        let mut non_neutral_snapshot: Option<(usize, HandNegEvidence)> = None;
        let match1_replay = loop {
            match recv_cmd(&mut rx).await {
                WsCommand::Send(ServerMessage::GameFrame { view, events, .. }) => {
                    if human_seat.is_none() {
                        human_seat = view.viewer_seat;
                    }
                    if human_role.is_none() {
                        human_role = view.my_role;
                    }
                    if let Some(seat) = human_seat {
                        let obs =
                            live_observer.get_or_insert_with(|| AiSeat::new(seat, AiPreset::Fast));
                        for ev in &events {
                            collected_events.push(ev.clone());
                            obs.observe(ev);
                            if non_neutral_snapshot.is_none()
                                && obs.hand_evidence() != &HandNegEvidence::neutral()
                            {
                                non_neutral_snapshot =
                                    Some((collected_events.len(), *obs.hand_evidence()));
                            }
                        }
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
                                let seat = human_seat.expect("human seat known before Playing");
                                // Confirm cold-start before mid-match SetAiManaged(true).
                                {
                                    let rt =
                                        hub.ai_seats[seat.index()].lock().expect("ai seat mutex");
                                    assert!(
                                        rt.ai.is_none(),
                                        "human-controlled seat must cold-start on mid-match takeover"
                                    );
                                }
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
        let human_role = human_role.expect("human viewer must know its own Role");

        // Verify the taken-over seat's RoomHub AiSeat ran M4 FullSearch, rebuilt exact non-uniform
        // 105-dim Role belief and HandNegEvidence from the emit-time ViewEvent log with zero amnesia.
        let (
            gen1,
            gen1_preset,
            gen1_engine_mode,
            gen1_observed,
            gen1_belief,
            gen1_marginals,
            gen1_evidence,
        ) = {
            let rt = hub.ai_seats[human_seat.index()]
                .lock()
                .expect("ai seat mutex");
            let ai = rt
                .ai
                .as_ref()
                .expect("RoomHub must instantiate stateful AiSeat for taken-over seat");
            (
                rt.generation,
                ai.preset(),
                ai.engine_mode(),
                ai.observed_events(),
                *ai.public_belief(),
                ai.role_marginals(human_role),
                *ai.hand_evidence(),
            )
        };
        assert_eq!(gen1_preset, AiPreset::Fast);
        assert_eq!(gen1_engine_mode, AiEngineMode::FullSearch);
        assert!(
            gen1_observed > 0 && gen1_observed <= collected_events.len(),
            "stateful AiSeat must have observed emit-time ViewEvents from history (observed={gen1_observed}, total={})",
            collected_events.len()
        );
        assert!(
            is_non_uniform_belief(&gen1_belief),
            "cold-start takeover AiSeat must rebuild non-uniform 105-dim Role belief"
        );

        let mut online_ref = AiSeat::new(human_seat, AiPreset::Fast);
        for ev in &collected_events[..gen1_observed] {
            online_ref.observe(ev);
        }
        assert_eq!(
            gen1_belief,
            *online_ref.public_belief(),
            "mid-match takeover rebuilt 105-dim Role belief must be bit-identical to online observer"
        );
        assert_eq!(
            gen1_marginals,
            online_ref.role_marginals(human_role),
            "mid-match takeover rebuilt Role marginals must be bit-identical to online observer"
        );
        assert_eq!(
            gen1_evidence,
            *online_ref.hand_evidence(),
            "mid-match takeover rebuilt HandNegEvidence must be bit-identical to online observer"
        );

        // Confirm non-neutral HandNegEvidence is tracked from emit-time ViewEvents and survives cold rebuild.
        let (ev_prefix_len, expected_non_neutral) = non_neutral_snapshot
            .expect("full 8-player match must produce non-neutral HandNegEvidence from ViewEvents");
        let mut rebuilt_at_snapshot = AiSeat::new(human_seat, AiPreset::Fast);
        rebuilt_at_snapshot.rebuild_from_history(&collected_events[..ev_prefix_len]);
        assert_eq!(
            *rebuilt_at_snapshot.hand_evidence(),
            expected_non_neutral,
            "cold-start rebuild_from_history must reproduce exact non-neutral HandNegEvidence"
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
            if rt.generation > gen1
                && let Some(ai) = &rt.ai
                && ai.preset() == AiPreset::Standard
                && ai.engine_mode() == AiEngineMode::FullSearch
                && ai.observed_events() > 0
                && is_non_uniform_belief(ai.public_belief())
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
