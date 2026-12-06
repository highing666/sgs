use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tracing::{debug, error};

use crate::match_session::persist_replay_to_disk;
use crate::protocol::{Action, PromptId, RoomControl, ServerMessage};
use crate::room_core::{RoomCore, RoomCoreConfig, RoomEffect};

pub use crate::room_core::generate_admin_passcode;

#[derive(Debug)]
pub(crate) enum WsCommand {
    Send(ServerMessage),
    SendAndClose(ServerMessage),
}

pub(crate) type WsSender = mpsc::UnboundedSender<WsCommand>;

/// Thin async I/O adapter around the pure synchronous `RoomCore`.
///
/// Invariant: `self.core` mutex is NEVER held across `.await`, WebSocket sends,
/// AI computation, or filesystem persistence.
#[derive(Clone)]
pub(crate) struct RoomHub {
    core: Arc<Mutex<RoomCore>>,
    conns: Arc<Mutex<HashMap<u64, WsSender>>>,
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
                    tokio::spawn(async move {
                        debug!(
                            generation = spec.generation,
                            task_token = spec.task_token,
                            seat = ?spec.seat,
                            prompt_id = ?spec.prompt_id,
                            max_think_ms = spec.max_think_ms,
                            "running off-mutex AI decision task"
                        );
                        let started = Instant::now();
                        let view = spec.view.clone();
                        let preset = spec.preset;
                        let step_seed = spec.step_seed;
                        let chosen = match tokio::task::spawn_blocking(move || {
                            sgs_ai::choose_action(&view, preset, step_seed)
                        })
                        .await
                        {
                            Ok(action) => action,
                            Err(err) => {
                                error!(error = %err, "AI spawn_blocking task failed");
                                return;
                            }
                        };

                        if spec.min_delay_ms > 0 {
                            let target = Duration::from_millis(u64::from(spec.min_delay_ms));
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
                            core.on_ai_action_completed(&spec, chosen)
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
                            core.on_timeout(&spec)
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

    use sgs_core::{MatchStatus, Replay};
    use tempfile::TempDir;
    use tokio::time::timeout;

    use super::*;
    use crate::protocol::{MemberId, RoomPhase};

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
}
