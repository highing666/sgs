use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use sgs_ai::{AiPreset, AiSeat, SearchBudget};
use sgs_core::{
    Action, ActiveDecisionView, GameEvent, GameState, GeneralId, MatchConfig, MatchResult,
    MatchStatus, PlayerView, Prompt, PromptId, PromptKind, RecordingSink, Replay, ReplayRecorder,
    Role, SEAT_COUNT, Seat, SeatDeterminizer, StepOutcome, ViewEvent, ViewerScope, apply_action,
    current_prompt, draft_other_pool, legal_actions, project_events, project_view,
    step_until_decision, validate_action,
};

use crate::protocol::{
    DraftingPublicState, MemberId, RoomPhase, ServerMessage, format_state_hash_hex,
};

/// Base offset for synthetic parallel `OthersPick` prompt IDs so they never collide with
/// `sgs-core`'s sequential `PromptId` counter (which starts at 1).
const PARALLEL_DRAFT_PROMPT_BASE: u64 = 1_000_000;

#[derive(Clone, Debug)]
struct ParallelDraftState {
    lord_general: GeneralId,
    pools: [[GeneralId; 3]; 7],
    prompt_ids: [PromptId; 7],
    picks: [Option<GeneralId>; 7],
    /// Bit `s` = `Seat(s)` has locked its general pick. Bit 0 is always 1 (Lord locked).
    locked_mask: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AiTaskPurpose {
    /// Normal AI decision for an AI-controlled or host-managed seat.
    AiControlled,
    /// Off-mutex AI fallback triggered when a human seat's turn timer expires on a prompt
    /// where neither `Action::Pass` nor `Action::EndPlayPhase` is legal.
    TimeoutFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScheduledTaskKind {
    Ai(AiTaskPurpose),
    Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScheduledTask {
    token: u64,
    kind: ScheduledTaskKind,
    seat: Seat,
    prompt_id: PromptId,
    /// `seat_event_logs[seat].len()` synced into this AI task's `AiEventSync`.
    /// Committed to `ai_event_cursors[seat]` only when `complete_ai_action` accepts the task.
    synced_event_len: usize,
}

/// Emit-time `ViewEvent` synchronization payload delivered to `RoomHub`'s stateful `AiSeat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AiEventSync {
    /// Incremental emit-time `ViewEvent`s since this seat's last committed AI decision.
    Incremental(Vec<ViewEvent>),
    /// Full emit-time `ViewEvent` history from match start (used on a seat's first AI decision
    /// in a match or after mid-match `SetAiManaged(true)` takeover for zero-amnesia
    /// `AiSeat::rebuild_from_history` per ADR-0006).
    Rebuild(Vec<ViewEvent>),
}

/// Lightweight copyable identity shared by scheduled AI and human-timeout tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TaskKey {
    pub generation: u64,
    pub task_token: u64,
    pub seat: Seat,
    pub prompt_id: PromptId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplayReadyInfo {
    pub match_id: String,
    pub result: MatchResult,
    pub final_state_hash_hex: String,
    pub total_actions: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct ReplayPersistTask {
    pub generation: u64,
    pub match_id: String,
    pub replay: Box<Replay>,
    pub ready_info: ReplayReadyInfo,
}

/// Self-contained specification for an off-mutex stateful `AiSeat` decision task.
#[derive(Clone, Debug)]
pub(crate) struct AiTaskSpec {
    pub key: TaskKey,
    pub purpose: AiTaskPurpose,
    pub view: Box<PlayerView>,
    pub determinizer: SeatDeterminizer,
    pub event_sync: AiEventSync,
    pub preset: AiPreset,
    pub budget: SearchBudget,
    pub min_delay_ms: u32,
    pub step_seed: u64,
}

/// Self-contained specification for a human turn timeout timer task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TimeoutTaskSpec {
    pub key: TaskKey,
    pub duration: Duration,
}

/// Outcome of handling a human turn timeout inside `MatchSession::complete_timeout`.
#[derive(Debug)]
pub(crate) enum TimeoutOutcome {
    /// Timer was stale or superseded; no state changed.
    Ignored,
    /// Safe synchronous fallback (`Action::Pass` or `Action::EndPlayPhase`) applied with zero AI compute.
    Applied(MatchStepDelta),
    /// Neither `Pass` nor `EndPlayPhase` is legal; offload AI fallback off the room mutex.
    OffloadAi(Box<AiTaskSpec>),
}

#[derive(Clone, Debug)]
pub(crate) enum PlayingTask {
    Ai(Box<AiTaskSpec>),
    Timeout(TimeoutTaskSpec),
}

/// Opaque delta produced by a `MatchSession` transition, capturing per-`Seat` emit-time
/// `ViewEvent` log offsets and any finalized `ReplayPersistTask` emitted on `Match` completion.
#[derive(Debug)]
pub(crate) struct MatchStepDelta {
    event_offsets: [usize; SEAT_COUNT as usize],
    persist_replay: Option<ReplayPersistTask>,
}

impl MatchStepDelta {
    fn from_offsets(
        event_offsets: [usize; SEAT_COUNT as usize],
        persist_replay: Option<ReplayPersistTask>,
    ) -> Self {
        Self {
            event_offsets,
            persist_replay,
        }
    }

    pub fn take_persist_replay(&mut self) -> Option<ReplayPersistTask> {
        self.persist_replay.take()
    }
}

/// Atomically persist a finalized command-sourced `Replay` JSON archive to
/// `<replays_dir>/<safe-match-id>.json` using temp file + `fsync` + `rename`.
/// Intended to run off the room mutex on `tokio::task::spawn_blocking`.
pub(crate) fn persist_replay_to_disk(
    replays_dir: &Path,
    task: &ReplayPersistTask,
) -> io::Result<()> {
    let json = task
        .replay
        .to_json()
        .map_err(|err| io::Error::other(format!("replay serialization failed: {err:?}")))?;

    fs::create_dir_all(replays_dir)?;
    let tmp_path = replays_dir.join(format!(".{}.json.tmp", task.match_id));
    let final_path = replays_dir.join(format!("{}.json", task.match_id));
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp_path, &final_path)?;
    Ok(())
}

/// Strictly encapsulated single-`Match` state machine owning `Drafting` (`LordPick` + parallel
/// `OthersPick`), `Playing`, `Finished`, AI fallback validation, monotonic `task_token`s,
/// and emit-time per-`Seat` `ViewEvent` logs.
pub(crate) struct MatchSession {
    generation: u64,
    match_id: String,
    seed: u64,
    state: GameState,
    recorder: Option<ReplayRecorder>,
    seat_owners: [Option<MemberId>; SEAT_COUNT as usize],
    parallel_draft: Option<ParallelDraftState>,
    replay_ready: Option<ReplayReadyInfo>,
    next_task_token: u64,
    scheduled_task: Option<ScheduledTask>,
    seat_event_logs: [Vec<ViewEvent>; SEAT_COUNT as usize],
    ai_event_cursors: [usize; SEAT_COUNT as usize],
    ai_needs_rebuild: [bool; SEAT_COUNT as usize],
}

impl MatchSession {
    /// Start a new `MatchSession`, randomly assign online human `member_ids` to `Seat`s,
    /// advance to Stage 1 (`LordPick`), and immediately execute any AI draft steps ready now.
    pub fn start<F>(
        generation: u64,
        match_id: String,
        seed: u64,
        member_ids: &[MemberId],
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<(Self, MatchStepDelta), String>
    where
        F: Fn(&MemberId) -> bool,
    {
        let mut seat_indices: [u8; SEAT_COUNT as usize] = [0, 1, 2, 3, 4, 5, 6, 7];
        let mut seat_rng = ChaCha8Rng::seed_from_u64(seed ^ 0x5345_4154_A5A5_5A5A);
        for i in (1..seat_indices.len()).rev() {
            let j = (seat_rng.next_u64() as usize) % (i + 1);
            seat_indices.swap(i, j);
        }

        let mut seat_owners: [Option<MemberId>; SEAT_COUNT as usize] = Default::default();
        for (idx, member_id) in member_ids.iter().take(SEAT_COUNT as usize).enumerate() {
            seat_owners[usize::from(seat_indices[idx])] = Some(member_id.clone());
        }

        let match_config = MatchConfig::standard_eight_player();
        let mut state = GameState::new_match(match_config, seed);
        let recorder = ReplayRecorder::new(match_config, seed, Some(50));
        let mut sink = RecordingSink::new();
        let outcome = step_until_decision(&mut state, &mut sink);
        debug_assert!(
            matches!(outcome, StepOutcome::NeedDecision(ref p) if p.seat == Seat::LORD),
            "new match must open with Lord's DraftLord decision"
        );
        let init_events = sink.take_events();

        let mut session = Self {
            generation,
            match_id,
            seed,
            state,
            recorder: Some(recorder),
            seat_owners,
            parallel_draft: None,
            replay_ready: None,
            next_task_token: 1,
            scheduled_task: None,
            seat_event_logs: std::array::from_fn(|_| Vec::new()),
            ai_event_cursors: [0; SEAT_COUNT as usize],
            ai_needs_rebuild: [true; SEAT_COUNT as usize],
        };
        session.record_emitted_events(&init_events);

        let before_offsets = [0usize; SEAT_COUNT as usize];
        let finished = session.advance_ai_draft(preset, is_member_ai_managed)?;
        let persist_replay = finished.and_then(|res| session.take_finished_replay(res));
        Ok((
            session,
            MatchStepDelta::from_offsets(before_offsets, persist_replay),
        ))
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn room_phase(&self) -> RoomPhase {
        match self.state.status {
            MatchStatus::Drafting => RoomPhase::Drafting,
            MatchStatus::Playing => RoomPhase::Playing,
            MatchStatus::Finished => RoomPhase::Finished,
        }
    }

    pub fn seat_of(&self, member_id: &MemberId) -> Option<Seat> {
        self.seat_owners
            .iter()
            .enumerate()
            .find_map(|(idx, owner)| (owner.as_ref() == Some(member_id)).then_some(Seat(idx as u8)))
    }

    pub fn replay_ready(&self) -> Option<&ReplayReadyInfo> {
        self.replay_ready.as_ref()
    }

    pub fn mark_replay_persisted(&mut self, info: ReplayReadyInfo) {
        self.replay_ready = Some(info);
    }

    /// Read-only emit-time-projected `ViewEvent` log for one `Seat` (ADR-0006 zero-amnesia AI takeover).
    #[cfg(test)]
    pub fn seat_event_log(&self, seat: Seat) -> &[ViewEvent] {
        &self.seat_event_logs[seat.index()]
    }

    /// Handle a host `SetAiManaged` toggle for `member_id`.
    /// Invalidates any in-flight scheduled task belonging to that member's seat, marks that seat
    /// for full `AiSeat::rebuild_from_history` on its next AI turn, and if enabling AI management
    /// during `Drafting`, immediately advances AI draft steps.
    pub fn on_member_ai_managed_changed<F>(
        &mut self,
        member_id: &MemberId,
        enabled: bool,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<MatchStepDelta, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        if let Some(seat) = self.seat_of(member_id) {
            self.invalidate_task_for_seat(seat);
            self.ai_needs_rebuild[seat.index()] = true;
        }
        let before_offsets = self.event_offsets();
        let finished = if enabled {
            self.advance_ai_draft(preset, is_member_ai_managed)?
        } else {
            None
        };
        let persist_replay = finished.and_then(|res| self.take_finished_replay(res));
        Ok(MatchStepDelta::from_offsets(before_offsets, persist_replay))
    }

    /// Handle a human `ReclaimSeat`, invalidating any in-flight AI/timeout task for that seat
    /// so stale timers or superseded AI computations can never fire after reclaim, and marking
    /// that seat to rebuild cleanly if AI later takes over again.
    pub fn on_member_reclaimed(&mut self, member_id: &MemberId) {
        if let Some(seat) = self.seat_of(member_id) {
            self.invalidate_task_for_seat(seat);
            self.ai_needs_rebuild[seat.index()] = true;
        }
    }

    /// Validate and apply one human action across `Drafting` (`LordPick` or parallel `OthersPick`)
    /// and `Playing`. On error, engine state, recorder, event logs, and scheduled task are untouched.
    pub fn submit_human_action<F>(
        &mut self,
        member_id: &MemberId,
        prompt_id: PromptId,
        action: Action,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<MatchStepDelta, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        let Some(seat) = self.seat_of(member_id) else {
            return Err("当前会话未分配对局席位".to_owned());
        };
        let before_offsets = self.event_offsets();

        let finished = match self.state.status {
            MatchStatus::Drafting => {
                if self.parallel_draft.is_some() {
                    self.submit_parallel_draft_pick(seat, prompt_id, action)?
                } else {
                    // Stage 1: LordPick.
                    let fin = self.apply_validated_step(seat, prompt_id, action)?;
                    if fin.is_none() {
                        self.enter_parallel_others_pick(preset, is_member_ai_managed)?
                    } else {
                        fin
                    }
                }
            }
            MatchStatus::Playing => self.apply_validated_step(seat, prompt_id, action)?,
            MatchStatus::Finished => return Err("当前没有待决决策请求".to_owned()),
        };

        let persist_replay = finished.and_then(|res| self.take_finished_replay(res));
        Ok(MatchStepDelta::from_offsets(before_offsets, persist_replay))
    }

    /// If currently in `Playing` with an active prompt and no matching scheduled task yet,
    /// allocate a fresh monotonic `task_token` and return the task spec to schedule.
    pub fn schedule_playing_task<F>(
        &mut self,
        preset: AiPreset,
        max_think_ms: u32,
        min_delay_ms: u32,
        human_timeout: Option<Duration>,
        is_member_ai_managed: &F,
    ) -> Option<PlayingTask>
    where
        F: Fn(&MemberId) -> bool,
    {
        if self.state.status != MatchStatus::Playing {
            return None;
        }
        let prompt = current_prompt(&self.state)?;
        let is_ai = self.is_seat_ai_controlled(prompt.seat, is_member_ai_managed);

        if is_ai {
            if self.is_task_scheduled(
                |k| k == ScheduledTaskKind::Ai(AiTaskPurpose::AiControlled),
                prompt.seat,
                prompt.id,
            ) {
                return None;
            }
            Some(PlayingTask::Ai(Box::new(self.allocate_ai_task_spec(
                &prompt,
                AiTaskPurpose::AiControlled,
                preset,
                max_think_ms,
                min_delay_ms,
            ))))
        } else if let Some(duration) = human_timeout {
            if self.is_task_scheduled(
                |k| {
                    matches!(
                        k,
                        ScheduledTaskKind::Timeout
                            | ScheduledTaskKind::Ai(AiTaskPurpose::TimeoutFallback)
                    )
                },
                prompt.seat,
                prompt.id,
            ) {
                return None;
            }
            let token = self.allocate_task(ScheduledTaskKind::Timeout, prompt.seat, prompt.id, 0);
            Some(PlayingTask::Timeout(TimeoutTaskSpec {
                key: TaskKey {
                    generation: self.generation,
                    task_token: token,
                    seat: prompt.seat,
                    prompt_id: prompt.id,
                },
                duration,
            }))
        } else {
            None
        }
    }

    /// Complete a scheduled AI task (`AiControlled` or offloaded `TimeoutFallback`).
    /// Rejects stale/superseded tasks structurally via `verify_scheduled_task` and current
    /// seat control ownership.
    pub fn complete_ai_action<F>(
        &mut self,
        key: TaskKey,
        candidate: Action,
        is_member_ai_managed: &F,
    ) -> Result<Option<MatchStepDelta>, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        let Some((scheduled, prompt)) =
            self.verify_scheduled_task(key, |k| matches!(k, ScheduledTaskKind::Ai(_)))
        else {
            return Ok(None);
        };
        let is_ai_controlled = self.is_seat_ai_controlled(key.seat, is_member_ai_managed);
        let control_matches = match scheduled.kind {
            ScheduledTaskKind::Ai(AiTaskPurpose::AiControlled) => is_ai_controlled,
            ScheduledTaskKind::Ai(AiTaskPurpose::TimeoutFallback) => !is_ai_controlled,
            ScheduledTaskKind::Timeout => false,
        };
        if !control_matches {
            return Ok(None);
        }

        let synced_event_len = scheduled.synced_event_len;
        let action = self.resolve_valid_action(&prompt, candidate);
        let before_offsets = self.event_offsets();
        let finished = self.apply_validated_step(key.seat, key.prompt_id, action)?;
        self.ai_event_cursors[key.seat.index()] = synced_event_len;
        self.ai_needs_rebuild[key.seat.index()] = false;
        let persist_replay = finished.and_then(|res| self.take_finished_replay(res));
        Ok(Some(MatchStepDelta::from_offsets(
            before_offsets,
            persist_replay,
        )))
    }

    /// Complete a scheduled human timeout timer. Rejects stale timers from before
    /// `SetAiManaged` / `ReclaimSeat` / prior steps via monotonic `task_token`.
    ///
    /// Applies `Action::Pass` or `Action::EndPlayPhase` immediately synchronously (zero AI
    /// compute) when legal; otherwise emits `TimeoutOutcome::OffloadAi` so heavy AI fallback
    /// executes off the room mutex on `spawn_blocking`.
    pub fn complete_timeout<F>(
        &mut self,
        key: TaskKey,
        max_think_ms: u32,
        is_member_ai_managed: &F,
    ) -> Result<TimeoutOutcome, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        let Some((_, prompt)) =
            self.verify_scheduled_task(key, |k| k == ScheduledTaskKind::Timeout)
        else {
            return Ok(TimeoutOutcome::Ignored);
        };
        if self.is_seat_ai_controlled(key.seat, is_member_ai_managed) {
            return Ok(TimeoutOutcome::Ignored);
        }

        for safe in [Action::Pass, Action::EndPlayPhase] {
            if validate_action(&self.state, &prompt, &safe).is_ok() {
                let before_offsets = self.event_offsets();
                let finished = self.apply_validated_step(key.seat, key.prompt_id, safe)?;
                let persist_replay = finished.and_then(|res| self.take_finished_replay(res));
                return Ok(TimeoutOutcome::Applied(MatchStepDelta::from_offsets(
                    before_offsets,
                    persist_replay,
                )));
            }
        }

        let spec = self.allocate_ai_task_spec(
            &prompt,
            AiTaskPurpose::TimeoutFallback,
            AiPreset::Fast,
            max_think_ms,
            0,
        );
        Ok(TimeoutOutcome::OffloadAi(Box::new(spec)))
    }

    /// Build a strictly viewer-scoped `ServerMessage::GameFrame` for one human member using
    /// emit-time-projected `ViewEvent`s from `delta` (or empty events on reconnect/reclaim).
    /// Never leaks hidden cards, hidden roles, hidden pools, or AI markers.
    pub fn project_frame_for_seat(
        &self,
        seat: Seat,
        ai_takeover: bool,
        delta: Option<&MatchStepDelta>,
    ) -> ServerMessage {
        let scope = ViewerScope::Seat(seat);
        let mut view = project_view(&self.state, scope);
        let events = match delta {
            Some(d) => self.seat_event_logs[seat.index()][d.event_offsets[seat.index()]..].to_vec(),
            None => Vec::new(),
        };

        let drafting = match self.state.status {
            MatchStatus::Drafting => {
                if let Some(pd) = &self.parallel_draft {
                    if seat != Seat::LORD
                        && !ai_takeover
                        && pd.picks[usize::from(seat.0 - 1)].is_none()
                    {
                        let idx = usize::from(seat.0 - 1);
                        let pid = pd.prompt_ids[idx];
                        view.my_prompt = Some(Prompt {
                            id: pid,
                            seat,
                            kind: PromptKind::DraftOther {
                                candidates: pd.pools[idx].to_vec(),
                                lord_general: pd.lord_general,
                            },
                        });
                        view.active_decision = Some(ActiveDecisionView {
                            seat,
                            prompt_id: pid,
                            prompt_label: "DraftOther".to_owned(),
                        });
                    } else {
                        view.my_prompt = None;
                        view.active_decision = None;
                    }
                    Some(DraftingPublicState {
                        is_lord_pick: false,
                        lord_general: Some(pd.lord_general),
                        locked_seats: pd.locked_mask,
                    })
                } else {
                    if ai_takeover {
                        view.my_prompt = None;
                    }
                    Some(DraftingPublicState {
                        is_lord_pick: true,
                        lord_general: None,
                        locked_seats: 0,
                    })
                }
            }
            MatchStatus::Playing => {
                if ai_takeover {
                    view.my_prompt = None;
                }
                None
            }
            MatchStatus::Finished => {
                view.my_prompt = None;
                None
            }
        };

        ServerMessage::GameFrame {
            match_id: self.match_id.clone(),
            view: Box::new(view),
            events,
            drafting,
        }
    }

    // -------------------------------------------------------------------------
    // Internal lifecycle helpers
    // -------------------------------------------------------------------------

    fn is_seat_ai_controlled<F>(&self, seat: Seat, is_member_ai_managed: &F) -> bool
    where
        F: Fn(&MemberId) -> bool,
    {
        match &self.seat_owners[seat.index()] {
            None => true,
            Some(member_id) => is_member_ai_managed(member_id),
        }
    }

    fn step_seed(&self, prompt_id: PromptId) -> u64 {
        self.seed ^ prompt_id.0.wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }

    fn event_offsets(&self) -> [usize; SEAT_COUNT as usize] {
        std::array::from_fn(|idx| self.seat_event_logs[idx].len())
    }

    fn record_emitted_events(&mut self, raw_events: &[GameEvent]) {
        if raw_events.is_empty() {
            return;
        }
        for s in 0..SEAT_COUNT {
            let projected = project_events(&self.state, ViewerScope::Seat(Seat(s)), raw_events);
            self.seat_event_logs[usize::from(s)].extend(projected);
        }
    }

    fn is_task_scheduled(
        &self,
        kind_matches: impl FnOnce(ScheduledTaskKind) -> bool,
        seat: Seat,
        prompt_id: PromptId,
    ) -> bool {
        self.scheduled_task
            .is_some_and(|t| kind_matches(t.kind) && t.seat == seat && t.prompt_id == prompt_id)
    }

    /// Structural staleness guard shared by `complete_ai_action` and `complete_timeout`.
    fn verify_scheduled_task(
        &self,
        key: TaskKey,
        kind_matches: impl FnOnce(ScheduledTaskKind) -> bool,
    ) -> Option<(ScheduledTask, Prompt)> {
        if self.generation != key.generation || self.state.status != MatchStatus::Playing {
            return None;
        }
        let scheduled = self.scheduled_task?;
        if scheduled.token != key.task_token
            || !kind_matches(scheduled.kind)
            || scheduled.seat != key.seat
            || scheduled.prompt_id != key.prompt_id
        {
            return None;
        }
        let prompt = current_prompt(&self.state)?;
        if prompt.id != key.prompt_id || prompt.seat != key.seat {
            return None;
        }
        Some((scheduled, prompt))
    }

    fn allocate_ai_task_spec(
        &mut self,
        prompt: &Prompt,
        purpose: AiTaskPurpose,
        preset: AiPreset,
        max_think_ms: u32,
        min_delay_ms: u32,
    ) -> AiTaskSpec {
        let seat_idx = prompt.seat.index();
        let synced_event_len = self.seat_event_logs[seat_idx].len();
        let event_sync = if self.ai_needs_rebuild[seat_idx] {
            AiEventSync::Rebuild(self.seat_event_logs[seat_idx].clone())
        } else {
            let cursor = self.ai_event_cursors[seat_idx].min(synced_event_len);
            AiEventSync::Incremental(
                self.seat_event_logs[seat_idx][cursor..synced_event_len].to_vec(),
            )
        };
        let token = self.allocate_task(
            ScheduledTaskKind::Ai(purpose),
            prompt.seat,
            prompt.id,
            synced_event_len,
        );
        let step_seed = self.step_seed(prompt.id);
        // Zero-cheating boundary: AI task receives ONLY the acting seat's projected `PlayerView`,
        // its emit-time `ViewEvent`s, and an opaque `SeatDeterminizer` pinned to `prompt.seat`.
        let view = project_view(&self.state, ViewerScope::Seat(prompt.seat));
        let determinizer = SeatDeterminizer::from_state(&self.state, prompt.seat);
        let budget = SearchBudget::TimeLimit(Duration::from_millis(u64::from(max_think_ms)));
        AiTaskSpec {
            key: TaskKey {
                generation: self.generation,
                task_token: token,
                seat: prompt.seat,
                prompt_id: prompt.id,
            },
            purpose,
            view: Box::new(view),
            determinizer,
            event_sync,
            preset,
            budget,
            min_delay_ms,
            step_seed,
        }
    }

    fn allocate_task(
        &mut self,
        kind: ScheduledTaskKind,
        seat: Seat,
        prompt_id: PromptId,
        synced_event_len: usize,
    ) -> u64 {
        let token = self.next_task_token;
        self.next_task_token += 1;
        self.scheduled_task = Some(ScheduledTask {
            token,
            kind,
            seat,
            prompt_id,
            synced_event_len,
        });
        token
    }

    fn invalidate_task_for_seat(&mut self, seat: Seat) {
        if self.scheduled_task.is_some_and(|t| t.seat == seat) {
            self.scheduled_task = None;
        }
    }

    /// Advance any immediately actionable AI draft steps in Stage 1 (`LordPick`) or Stage 2 (`OthersPick`).
    fn advance_ai_draft<F>(
        &mut self,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<Option<MatchResult>, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        if self.state.status != MatchStatus::Drafting {
            return Ok(None);
        }
        if self.parallel_draft.is_none() {
            if self.maybe_auto_pick_lord(preset, is_member_ai_managed)? {
                return self.enter_parallel_others_pick(preset, is_member_ai_managed);
            }
            Ok(None)
        } else {
            self.auto_lock_ai_others_pick(preset, is_member_ai_managed)
        }
    }

    fn maybe_auto_pick_lord<F>(
        &mut self,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<bool, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        if self.state.status != MatchStatus::Drafting || self.parallel_draft.is_some() {
            return Ok(false);
        }
        if !self.is_seat_ai_controlled(Seat::LORD, is_member_ai_managed) {
            return Ok(false);
        }
        let Some(prompt) = current_prompt(&self.state) else {
            return Ok(false);
        };
        let PromptKind::DraftLord { candidates } = &prompt.kind else {
            return Ok(false);
        };
        let chosen = AiSeat::new(Seat::LORD, preset).choose_draft(
            Role::Lord,
            candidates,
            None,
            self.step_seed(prompt.id),
        );
        self.apply_validated_step(
            Seat::LORD,
            prompt.id,
            Action::PickGeneral { general_id: chosen },
        )?;
        Ok(true)
    }

    fn enter_parallel_others_pick<F>(
        &mut self,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<Option<MatchResult>, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        let mut pools = [[GeneralId(0); 3]; 7];
        let mut lord_general = None;
        for s in 1u8..SEAT_COUNT {
            let (lg, pool) = draft_other_pool(&self.state, Seat(s))
                .ok_or_else(|| format!("missing draft_other_pool for Seat({s})"))?;
            lord_general = Some(lg);
            pools[usize::from(s - 1)] = pool;
        }
        let lord_general = lord_general.expect("SEAT_COUNT == 8");
        let prompt_ids = std::array::from_fn(|idx| {
            PromptId(PARALLEL_DRAFT_PROMPT_BASE + u64::try_from(idx + 1).unwrap())
        });

        self.parallel_draft = Some(ParallelDraftState {
            lord_general,
            pools,
            prompt_ids,
            picks: [None; 7],
            locked_mask: 1 << 0, // Lord already locked.
        });

        self.auto_lock_ai_others_pick(preset, is_member_ai_managed)
    }

    fn auto_lock_ai_others_pick<F>(
        &mut self,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<Option<MatchResult>, String>
    where
        F: Fn(&MemberId) -> bool,
    {
        let all_locked = {
            let Some(pd) = self.parallel_draft.as_mut() else {
                return Ok(None);
            };
            for s in 1u8..SEAT_COUNT {
                let idx = usize::from(s - 1);
                if pd.picks[idx].is_some() {
                    continue;
                }
                let seat = Seat(s);
                let ai_controlled = match &self.seat_owners[seat.index()] {
                    None => true,
                    Some(member_id) => is_member_ai_managed(member_id),
                };
                if ai_controlled {
                    let my_role = self.state.players[seat.index()].role;
                    let chosen = AiSeat::new(seat, preset).choose_draft(
                        my_role,
                        &pd.pools[idx],
                        Some(pd.lord_general),
                        self.seed ^ u64::from(s).wrapping_mul(0x517C_C1B7_2722_0A95),
                    );
                    pd.picks[idx] = Some(chosen);
                    pd.locked_mask |= 1 << s;
                }
            }
            pd.locked_mask == 0xFF
        };

        if all_locked {
            self.commit_parallel_others_pick_in_seat_order()
        } else {
            Ok(None)
        }
    }

    fn submit_parallel_draft_pick(
        &mut self,
        seat: Seat,
        prompt_id: PromptId,
        action: Action,
    ) -> Result<Option<MatchResult>, String> {
        let all_locked = {
            let Some(pd) = self.parallel_draft.as_mut() else {
                return Err("当前未处于并行选将阶段".to_owned());
            };
            if seat == Seat::LORD || seat.0 >= SEAT_COUNT {
                return Err("当前并非你的选将时机".to_owned());
            }
            let idx = usize::from(seat.0 - 1);
            if pd.picks[idx].is_some() {
                return Err("你已锁定武将，请等待其他席位完成选将".to_owned());
            }
            if pd.prompt_ids[idx] != prompt_id {
                return Err("选将请求已过期（prompt_id 不匹配）".to_owned());
            }
            let general_id = match action {
                Action::PickGeneral { general_id } => general_id,
                _ => return Err("选将阶段仅允许提交 PickGeneral 动作".to_owned()),
            };
            if !pd.pools[idx].contains(&general_id) {
                return Err("所选武将不在你的 3 选候选池中".to_owned());
            }

            pd.picks[idx] = Some(general_id);
            pd.locked_mask |= 1 << seat.0;
            pd.locked_mask == 0xFF
        };

        if all_locked {
            self.commit_parallel_others_pick_in_seat_order()
        } else {
            Ok(None)
        }
    }

    /// Commit all 7 cached non-Lord picks in strict `Seat Order` (`Seat(1)..Seat(7)`),
    /// recording emit-time projected `ViewEvent`s at each commit step.
    fn commit_parallel_others_pick_in_seat_order(&mut self) -> Result<Option<MatchResult>, String> {
        let pd = self
            .parallel_draft
            .take()
            .ok_or_else(|| "parallel_draft missing".to_owned())?;
        let mut finished = None;

        for s in 1u8..SEAT_COUNT {
            let seat = Seat(s);
            let prompt = current_prompt(&self.state)
                .ok_or_else(|| format!("missing sgs-core DraftOther prompt for {seat:?}"))?;
            debug_assert_eq!(prompt.seat, seat);
            let general_id = pd.picks[usize::from(s - 1)]
                .ok_or_else(|| format!("missing locked general pick for {seat:?}"))?;
            let action = Action::PickGeneral { general_id };
            validate_action(&self.state, &prompt, &action)
                .map_err(|err| format!("draft pick validation failed for {seat:?}: {err:?}"))?;

            let mut sink = RecordingSink::new();
            apply_action(&mut self.state, action.clone(), &mut sink)
                .map_err(|err| format!("draft apply_action failed for {seat:?}: {err:?}"))?;
            if let Some(rec) = &mut self.recorder {
                rec.record_action(&prompt, &action, &self.state);
            }
            let outcome = step_until_decision(&mut self.state, &mut sink);
            let step_events = sink.take_events();
            self.record_emitted_events(&step_events);
            if let StepOutcome::Finished(res) = outcome {
                finished = Some(res);
                break;
            }
        }

        self.scheduled_task = None;
        Ok(finished)
    }

    /// 3-layer validated single decision execution for `LordPick` and `Playing`:
    /// 1. Seat ownership (`prompt.seat == seat`)
    /// 2. Exact `prompt_id` match (`prompt.id == prompt_id`)
    /// 3. `sgs_core::validate_action`
    ///
    /// On any error, `self.state`, `self.recorder`, `self.seat_event_logs`, and `self.scheduled_task`
    /// remain completely unmodified.
    fn apply_validated_step(
        &mut self,
        seat: Seat,
        prompt_id: PromptId,
        action: Action,
    ) -> Result<Option<MatchResult>, String> {
        let Some(prompt) = current_prompt(&self.state) else {
            return Err("当前没有待决决策请求".to_owned());
        };
        if prompt.seat != seat {
            return Err("当前并非你的决策时机".to_owned());
        }
        if prompt.id != prompt_id {
            return Err("决策请求已过期（prompt_id 不匹配）".to_owned());
        }
        if let Err(err) = validate_action(&self.state, &prompt, &action) {
            return Err(format!("非法动作：{err:?}"));
        }

        let mut sink = RecordingSink::new();
        apply_action(&mut self.state, action.clone(), &mut sink)
            .map_err(|err| format!("动作执行失败：{err:?}"))?;
        if let Some(rec) = &mut self.recorder {
            rec.record_action(&prompt, &action, &self.state);
        }
        let outcome = step_until_decision(&mut self.state, &mut sink);
        let step_events = sink.take_events();
        self.record_emitted_events(&step_events);
        let finished = match outcome {
            StepOutcome::NeedDecision(_) => None,
            StepOutcome::Finished(res) => Some(res),
        };
        self.scheduled_task = None;
        Ok(finished)
    }

    /// Single authoritative AI candidate validation + legal fallback.
    fn resolve_valid_action(&self, prompt: &Prompt, candidate: Action) -> Action {
        if validate_action(&self.state, prompt, &candidate).is_ok() {
            candidate
        } else {
            let mut legal = Vec::new();
            legal_actions(&self.state, prompt, &mut legal);
            legal.into_iter().next().unwrap_or(Action::Pass)
        }
    }

    /// Finalize `ReplayRecorder` into a pure `ReplayPersistTask` without performing any disk I/O.
    fn take_finished_replay(&mut self, result: MatchResult) -> Option<ReplayPersistTask> {
        let recorder = self.recorder.take()?;
        let replay = recorder.finish(&self.state, result);
        let ready_info = ReplayReadyInfo {
            match_id: self.match_id.clone(),
            result,
            final_state_hash_hex: format_state_hash_hex(replay.final_state_hash),
            total_actions: u32::try_from(replay.actions.len()).unwrap_or(u32::MAX),
        };
        Some(ReplayPersistTask {
            generation: self.generation,
            match_id: self.match_id.clone(),
            replay: Box::new(replay),
            ready_info,
        })
    }
}

#[cfg(test)]
mod tests {
    use sgs_core::{SpecialPileKind, Zone, verify_zero_leakage_with_events};

    use super::*;

    fn drive_ai_spec(ai_seats: &mut [Option<AiSeat>; 8], spec: &AiTaskSpec) -> Action {
        let ai = ai_seats[spec.key.seat.index()].get_or_insert_with(|| {
            AiSeat::new(spec.key.seat, spec.preset)
                .with_engine_mode(sgs_ai::AiEngineMode::HeuristicOnly)
        });
        ai.set_preset(spec.preset);
        match &spec.event_sync {
            AiEventSync::Rebuild(history) => ai.rebuild_from_history(history),
            AiEventSync::Incremental(delta) => {
                for ev in delta {
                    ai.observe(ev);
                }
            }
        }
        ai.decide(
            &spec.view,
            Some(spec.determinizer),
            spec.budget,
            spec.step_seed,
        )
    }

    fn is_hidden_zone(zone: Zone) -> bool {
        matches!(
            zone,
            Zone::DrawPile | Zone::Hand(_) | Zone::SpecialPile(_, SpecialPileKind::Qianxun)
        )
    }

    #[test]
    fn match_session_passes_core_verify_zero_leakage_and_records_isolated_seat_event_logs() {
        let all_ai = |_: &MemberId| true;
        let (mut session, mut delta) = MatchSession::start(
            1,
            "unit-leak-audit".to_owned(),
            2026_0909,
            &[MemberId("m-1".to_owned()), MemberId("m-2".to_owned())],
            AiPreset::Fast,
            &all_ai,
        )
        .expect("start all-AI match");
        assert_eq!(session.room_phase(), RoomPhase::Playing);
        assert!(delta.take_persist_replay().is_none());
        verify_zero_leakage_with_events(&session.state, &[]).expect("post-draft zero leakage");

        // Opening deal events must already be recorded at emit time in every seat's log,
        // with zero cross-seat CardId leakage.
        for s in 0..SEAT_COUNT {
            let viewer = Seat(s);
            let log = session.seat_event_log(viewer);
            assert!(
                !log.is_empty(),
                "seat {viewer:?} must have opening deal events"
            );
            let mut saw_own_draw_cards = false;
            for ev in log {
                if let ViewEvent::CardsMoved {
                    cards, from, to, ..
                } = ev
                {
                    if *from == Zone::DrawPile && *to == Zone::Hand(viewer) {
                        assert!(
                            cards.is_some(),
                            "seat {viewer:?} must see its own drawn cards"
                        );
                        saw_own_draw_cards = true;
                    } else if is_hidden_zone(*from) && is_hidden_zone(*to) {
                        assert!(
                            cards.is_none(),
                            "opening deal leaked hidden cards to {viewer:?}: {ev:?}"
                        );
                    }
                }
            }
            assert!(
                saw_own_draw_cards,
                "seat {viewer:?} missing own opening draw"
            );
        }

        let mut prev_log_lens = [0usize; SEAT_COUNT as usize];
        for s in 0..SEAT_COUNT {
            prev_log_lens[usize::from(s)] = session.seat_event_log(Seat(s)).len();
        }
        let mut observed_dead_pre_finish_events = 0usize;
        let mut ai_seats: [Option<AiSeat>; 8] = std::array::from_fn(|_| None);
        let mut steps = 0usize;
        let mut persist_task = None;

        while session.room_phase() == RoomPhase::Playing {
            let task = session
                .schedule_playing_task(AiPreset::Fast, 2000, 0, None, &all_ai)
                .expect("AI task scheduled");
            let PlayingTask::Ai(spec) = task else {
                panic!("expected PlayingTask::Ai");
            };
            let candidate = drive_ai_spec(&mut ai_seats, &spec);
            let mut step_delta = session
                .complete_ai_action(spec.key, candidate, &all_ai)
                .expect("complete ai step")
                .expect("task token matched");

            verify_zero_leakage_with_events(&session.state, &[])
                .expect("playing step zero leakage");

            // Audit newly appended emit-time ViewEvents for all 8 seats.
            let is_finished = session.room_phase() == RoomPhase::Finished;
            for s in 0..SEAT_COUNT {
                let viewer = Seat(s);
                let log = session.seat_event_log(viewer);
                let new_slice = &log[prev_log_lens[usize::from(s)]..];
                let viewer_alive = session.state.players[usize::from(s)].alive;

                if !is_finished {
                    for ev in new_slice {
                        if !viewer_alive {
                            observed_dead_pre_finish_events += 1;
                        }
                        match ev {
                            ViewEvent::CardsMoved {
                                cards, from, to, ..
                            } if is_hidden_zone(*from) && is_hidden_zone(*to) => {
                                let touches_me = viewer_alive
                                    && (*from == Zone::Hand(viewer)
                                        || *to == Zone::Hand(viewer)
                                        || *from
                                            == Zone::SpecialPile(viewer, SpecialPileKind::Qianxun)
                                        || *to
                                            == Zone::SpecialPile(viewer, SpecialPileKind::Qianxun));
                                if !touches_me {
                                    assert!(
                                        cards.is_none(),
                                        "emit-time log leaked hidden CardsMoved to {viewer:?} (alive={viewer_alive}): {ev:?}"
                                    );
                                }
                            }
                            ViewEvent::CardMoveSkipped {
                                card_id,
                                expected_from,
                                actual_zone,
                                ..
                            } if is_hidden_zone(*expected_from) && is_hidden_zone(*actual_zone) => {
                                let touches_me = viewer_alive
                                    && (*expected_from == Zone::Hand(viewer)
                                        || *actual_zone == Zone::Hand(viewer)
                                        || *expected_from
                                            == Zone::SpecialPile(viewer, SpecialPileKind::Qianxun)
                                        || *actual_zone
                                            == Zone::SpecialPile(viewer, SpecialPileKind::Qianxun));
                                if !touches_me {
                                    assert!(
                                        card_id.is_none(),
                                        "emit-time log leaked hidden CardMoveSkipped to {viewer:?} (alive={viewer_alive}): {ev:?}"
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                }
                prev_log_lens[usize::from(s)] = log.len();
            }

            if let Some(task) = step_delta.take_persist_replay() {
                persist_task = Some(task);
            }
            steps += 1;
            assert!(steps < 20_000, "match must terminate");
        }

        assert_eq!(session.room_phase(), RoomPhase::Finished);
        assert!(
            observed_dead_pre_finish_events > 0,
            "audit must observe real dead pre-finish emit-time events"
        );
        let task = persist_task.expect("finished match must emit ReplayPersistTask");
        assert!(
            session.replay_ready().is_none(),
            "replay_ready must stay None until on_replay_persisted confirms disk write"
        );
        let trace = task
            .replay
            .verify_and_replay()
            .expect("finished replay must verify bit-exact");
        assert_eq!(trace.result, task.ready_info.result);
    }

    #[test]
    fn persist_replay_to_disk_writes_atomically_without_tmp_residue() {
        let all_ai = |_: &MemberId| true;
        let (mut session, _) = MatchSession::start(
            1,
            "match-1-atomic-test".to_owned(),
            2026_0501,
            &[],
            AiPreset::Fast,
            &all_ai,
        )
        .expect("start match");

        let mut ai_seats: [Option<AiSeat>; 8] = std::array::from_fn(|_| None);
        let mut persist_task = None;
        while session.room_phase() == RoomPhase::Playing {
            let PlayingTask::Ai(spec) = session
                .schedule_playing_task(AiPreset::Fast, 2000, 0, None, &all_ai)
                .expect("ai task")
            else {
                panic!("expected AI task");
            };
            let cand = drive_ai_spec(&mut ai_seats, &spec);
            let mut delta = session
                .complete_ai_action(spec.key, cand, &all_ai)
                .expect("ai step")
                .expect("matched token");
            if let Some(t) = delta.take_persist_replay() {
                persist_task = Some(t);
            }
        }
        let task = persist_task.expect("persist task on finish");
        let tmp = tempfile::TempDir::new().unwrap();
        persist_replay_to_disk(tmp.path(), &task).expect("atomic persist succeeds");

        let final_path = tmp.path().join(format!("{}.json", task.match_id));
        assert!(final_path.exists(), "final replay JSON must exist");
        let names: Vec<String> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.ends_with(".tmp")),
            "atomic write must leave no .tmp files: {names:?}"
        );

        let json = fs::read_to_string(&final_path).unwrap();
        let replay = Replay::from_json(&json).expect("valid replay json");
        let trace = replay
            .verify_and_replay()
            .expect("disk replay must verify bit-exact");
        assert_eq!(trace.result, task.ready_info.result);
        assert_eq!(trace.total_steps, task.ready_info.total_actions as usize);
        assert_eq!(
            format!("0x{:016x}", trace.final_state_hash),
            task.ready_info.final_state_hash_hex
        );
    }

    #[test]
    fn task_token_rejects_stale_timeout_and_stale_ai_after_takeover_and_reclaim() {
        let m1 = MemberId("m-1".to_owned());
        let no_ai = |_: &MemberId| false;
        let only_m1_ai = |id: &MemberId| id == &m1;

        let (mut session, _) = MatchSession::start(
            1,
            "unit-token-test".to_owned(),
            2026_0502,
            std::slice::from_ref(&m1),
            AiPreset::Fast,
            &no_ai,
        )
        .expect("start match");

        // Complete drafting for m1 manually so we enter Playing with m1 human-controlled.
        let m1_seat = session.seat_of(&m1).expect("m1 seated");
        if session.room_phase() == RoomPhase::Drafting {
            let frame = session.project_frame_for_seat(m1_seat, false, None);
            let ServerMessage::GameFrame { view, .. } = frame else {
                panic!("expected GameFrame");
            };
            let prompt = view.my_prompt.expect("m1 draft prompt");
            let chosen = match &prompt.kind {
                PromptKind::DraftLord { candidates }
                | PromptKind::DraftOther { candidates, .. } => candidates[0],
                other => panic!("unexpected draft prompt: {other:?}"),
            };
            session
                .submit_human_action(
                    &m1,
                    prompt.id,
                    Action::PickGeneral { general_id: chosen },
                    AiPreset::Fast,
                    &no_ai,
                )
                .expect("m1 draft pick");
        }
        assert_eq!(session.room_phase(), RoomPhase::Playing);

        // Advance AI seats until m1 gets an active Playing prompt.
        let mut ai_seats: [Option<AiSeat>; 8] = std::array::from_fn(|_| None);
        let timeout_1 = loop {
            match session
                .schedule_playing_task(
                    AiPreset::Fast,
                    2000,
                    0,
                    Some(Duration::from_secs(15)),
                    &no_ai,
                )
                .expect("scheduled task")
            {
                PlayingTask::Ai(spec) => {
                    let cand = drive_ai_spec(&mut ai_seats, &spec);
                    session
                        .complete_ai_action(spec.key, cand, &no_ai)
                        .expect("ai step");
                }
                PlayingTask::Timeout(spec) => {
                    assert_eq!(spec.key.seat, m1_seat);
                    break spec;
                }
            }
        };

        // Host enables AI management for m1 -> schedules AI task with a higher token.
        session
            .on_member_ai_managed_changed(&m1, true, AiPreset::Fast, &only_m1_ai)
            .expect("enable AI takeover");
        let PlayingTask::Ai(ai_spec) = session
            .schedule_playing_task(
                AiPreset::Fast,
                2000,
                0,
                Some(Duration::from_secs(15)),
                &only_m1_ai,
            )
            .expect("AI task scheduled on takeover")
        else {
            panic!("expected PlayingTask::Ai");
        };
        assert!(ai_spec.key.task_token > timeout_1.key.task_token);

        // Human reclaims seat before AI finishes -> schedules a NEW timeout with an even higher token!
        session.on_member_reclaimed(&m1);
        let PlayingTask::Timeout(timeout_2) = session
            .schedule_playing_task(
                AiPreset::Fast,
                2000,
                0,
                Some(Duration::from_secs(15)),
                &no_ai,
            )
            .expect("new human timeout scheduled after reclaim")
        else {
            panic!("expected PlayingTask::Timeout");
        };
        assert!(timeout_2.key.task_token > ai_spec.key.task_token);
        assert_eq!(timeout_2.key.prompt_id, timeout_1.key.prompt_id);

        // Stale timeout_1 fires -> MUST be rejected (Ignored) and NOT advance the prompt!
        let stale_timeout_res = session
            .complete_timeout(timeout_1.key, 2000, &no_ai)
            .expect("stale timeout must not error");
        assert!(
            matches!(stale_timeout_res, TimeoutOutcome::Ignored),
            "stale timeout from before SetAiManaged+ReclaimSeat must be ignored"
        );

        // Stale AI task completes -> MUST also be rejected!
        let stale_ai_res = session
            .complete_ai_action(ai_spec.key, Action::Pass, &no_ai)
            .expect("stale AI must not error");
        assert!(stale_ai_res.is_none(), "stale AI task must be ignored");

        // Fresh timeout_2 fires -> MUST succeed and advance the prompt!
        let valid_timeout_res = session
            .complete_timeout(timeout_2.key, 2000, &no_ai)
            .expect("fresh timeout must succeed");
        assert!(
            matches!(valid_timeout_res, TimeoutOutcome::Applied(_)),
            "fresh timeout_2 must execute safe synchronous fallback"
        );
    }
}
