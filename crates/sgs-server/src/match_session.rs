use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use sgs_ai::{AiPreset, choose_action, choose_draft_general};
use sgs_core::{
    Action, ActiveDecisionView, GameEvent, GameState, GeneralId, MatchConfig, MatchResult,
    MatchStatus, Prompt, PromptId, PromptKind, RecordingSink, ReplayRecorder, SEAT_COUNT, Seat,
    StepOutcome, ViewerScope, apply_action, current_prompt, draft_other_pool, legal_actions,
    project_events, project_view, step_until_decision, validate_action,
};

use crate::protocol::{DraftingPublicState, MemberId, ServerMessage, format_state_hash_hex};

/// Base offset for synthetic parallel `OthersPick` prompt IDs so they never collide with
/// `sgs-core`'s sequential `PromptId` counter (which starts at 1).
const PARALLEL_DRAFT_PROMPT_BASE: u64 = 1_000_000;

pub(crate) type StepEvents = (Vec<GameEvent>, Option<MatchResult>);

#[derive(Clone, Debug)]
pub(crate) struct ParallelDraftState {
    pub lord_general: GeneralId,
    pub pools: [[GeneralId; 3]; 7],
    pub prompt_ids: [PromptId; 7],
    pub picks: [Option<GeneralId>; 7],
    /// Bit `s` = `Seat(s)` has locked its general pick. Bit 0 is always 1 (Lord locked).
    pub locked_mask: u8,
}

#[derive(Clone, Debug)]
pub(crate) struct ReplayReadyInfo {
    pub match_id: String,
    pub result: MatchResult,
    pub final_state_hash_hex: String,
    pub total_actions: u32,
}

pub(crate) struct MatchSession {
    pub generation: u64,
    pub match_id: String,
    pub seed: u64,
    pub state: GameState,
    pub recorder: Option<ReplayRecorder>,
    pub seat_owners: [Option<MemberId>; SEAT_COUNT as usize],
    pub parallel_draft: Option<ParallelDraftState>,
    pub replay_ready: Option<ReplayReadyInfo>,
    pub scheduled_ai_prompt: Option<PromptId>,
    pub scheduled_timeout_prompt: Option<PromptId>,
}

impl MatchSession {
    pub fn start(generation: u64, match_id: String, seed: u64, member_ids: &[MemberId]) -> Self {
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

        Self {
            generation,
            match_id,
            seed,
            state,
            recorder: Some(recorder),
            seat_owners,
            parallel_draft: None,
            replay_ready: None,
            scheduled_ai_prompt: None,
            scheduled_timeout_prompt: None,
        }
    }

    pub fn seat_of(&self, member_id: &MemberId) -> Option<Seat> {
        self.seat_owners
            .iter()
            .enumerate()
            .find_map(|(idx, owner)| (owner.as_ref() == Some(member_id)).then_some(Seat(idx as u8)))
    }

    pub fn is_seat_ai_controlled<F>(&self, seat: Seat, is_member_ai_managed: &F) -> bool
    where
        F: Fn(&MemberId) -> bool,
    {
        match &self.seat_owners[seat.index()] {
            None => true,
            Some(member_id) => is_member_ai_managed(member_id),
        }
    }

    pub fn step_seed(&self, prompt_id: PromptId) -> u64 {
        self.seed ^ prompt_id.0.wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }

    /// Execute AI Lord pick if currently in Stage 1 (`LordPick`) and `Seat::LORD` is AI-controlled.
    /// Returns `Ok(true)` if AI picked Lord and entered Stage 2 (`OthersPick`).
    pub fn maybe_auto_pick_lord<F>(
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
        let chosen = choose_draft_general(
            sgs_core::Role::Lord,
            candidates,
            None,
            preset,
            self.step_seed(prompt.id),
        );
        self.apply_lord_draft_pick(prompt.id, Action::PickGeneral { general_id: chosen })?;
        Ok(true)
    }

    /// Apply a validated Stage 1 `DraftLord` pick from `Seat::LORD`.
    pub fn apply_lord_draft_pick(
        &mut self,
        prompt_id: PromptId,
        action: Action,
    ) -> Result<(), String> {
        let (_events, _finished) = self.apply_validated_step(Seat::LORD, prompt_id, action)?;
        Ok(())
    }

    /// Transition from Stage 1 (`LordPick` completed) into Stage 2 parallel `OthersPick`.
    /// Immediately locks all AI / AI-managed non-Lord seats. If all 7 non-Lord seats are locked,
    /// commits them in deterministic `Seat Order` (`Seat(1)..Seat(7)`) and transitions to `Playing`.
    pub fn enter_parallel_others_pick<F>(
        &mut self,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<Option<StepEvents>, String>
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

    /// Lock any unlocked non-Lord seats that are AI-controlled (called on entering `OthersPick`
    /// and when the host enables AI takeover for a human during `OthersPick`).
    pub fn auto_lock_ai_others_pick<F>(
        &mut self,
        preset: AiPreset,
        is_member_ai_managed: &F,
    ) -> Result<Option<StepEvents>, String>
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
                    let chosen = choose_draft_general(
                        my_role,
                        &pd.pools[idx],
                        Some(pd.lord_general),
                        preset,
                        self.seed ^ u64::from(s).wrapping_mul(0x517C_C1B7_2722_0A95),
                    );
                    pd.picks[idx] = Some(chosen);
                    pd.locked_mask |= 1 << s;
                }
            }
            pd.locked_mask == 0xFF
        };

        if all_locked {
            self.commit_parallel_others_pick_in_seat_order().map(Some)
        } else {
            Ok(None)
        }
    }

    /// Validate and cache one non-Lord human's parallel `DraftOther` pick.
    /// When the 7th non-Lord seat locks, commits all 7 picks in deterministic `Seat Order`
    /// (`Seat(1)..Seat(7)`) into `sgs-core` and `ReplayRecorder`.
    pub fn submit_parallel_draft_pick(
        &mut self,
        seat: Seat,
        prompt_id: PromptId,
        action: Action,
    ) -> Result<Option<StepEvents>, String> {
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
            self.commit_parallel_others_pick_in_seat_order().map(Some)
        } else {
            Ok(None)
        }
    }

    /// Commit all 7 cached non-Lord picks in strict `Seat Order` (`Seat(1)..Seat(7)`),
    /// revealing generals, dealing 4 starting cards, and advancing to `Playing`.
    fn commit_parallel_others_pick_in_seat_order(
        &mut self,
    ) -> Result<(Vec<GameEvent>, Option<MatchResult>), String> {
        let pd = self
            .parallel_draft
            .take()
            .ok_or_else(|| "parallel_draft missing".to_owned())?;
        let mut all_events = Vec::new();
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
            all_events.extend(sink.take_events());
            if let StepOutcome::Finished(res) = outcome {
                finished = Some(res);
                break;
            }
        }

        self.scheduled_ai_prompt = None;
        self.scheduled_timeout_prompt = None;
        Ok((all_events, finished))
    }

    /// 3-layer validated single decision execution for `LordPick` and `Playing`:
    /// 1. Seat ownership (`prompt.seat == seat`)
    /// 2. Exact `prompt_id` match (`prompt.id == prompt_id`)
    /// 3. `sgs_core::validate_action`
    ///
    /// On any error, `self.state` and `self.recorder` remain completely unmodified.
    pub fn apply_validated_step(
        &mut self,
        seat: Seat,
        prompt_id: PromptId,
        action: Action,
    ) -> Result<(Vec<GameEvent>, Option<MatchResult>), String> {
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
        let finished = match outcome {
            StepOutcome::NeedDecision(_) => None,
            StepOutcome::Finished(res) => Some(res),
        };
        self.scheduled_ai_prompt = None;
        self.scheduled_timeout_prompt = None;
        Ok((sink.take_events(), finished))
    }

    /// Choose a guaranteed-legal action via `sgs-ai` using ONLY the acting seat's `PlayerView`
    /// (zero-cheating boundary). Falls back to `legal_actions` if ever needed.
    pub fn choose_ai_action_for_current_prompt(
        &self,
        preset: AiPreset,
    ) -> Option<(Seat, PromptId, Action)> {
        let prompt = current_prompt(&self.state)?;
        let view = project_view(&self.state, ViewerScope::Seat(prompt.seat));
        let candidate = choose_action(&view, preset, self.step_seed(prompt.id));
        let action = if validate_action(&self.state, &prompt, &candidate).is_ok() {
            candidate
        } else {
            let mut legal = Vec::new();
            legal_actions(&self.state, &prompt, &mut legal);
            legal.into_iter().next().unwrap_or(Action::Pass)
        };
        Some((prompt.seat, prompt.id, action))
    }

    /// Choose a safe legal fallback action when a human player's optional turn timer expires.
    /// Prefers `Action::Pass` or `Action::EndPlayPhase`, falling back to fast Heuristic AI.
    pub fn choose_timeout_fallback_action(&self) -> Option<(Seat, PromptId, Action)> {
        let prompt = current_prompt(&self.state)?;
        for safe in [Action::Pass, Action::EndPlayPhase] {
            if validate_action(&self.state, &prompt, &safe).is_ok() {
                return Some((prompt.seat, prompt.id, safe));
            }
        }
        self.choose_ai_action_for_current_prompt(AiPreset::Fast)
    }

    /// Finalize `ReplayRecorder` and atomically write standard command-sourced `Replay` JSON
    /// to `<replays_dir>/<safe-match-id>.json`.
    pub fn finalize_and_persist_replay(
        &mut self,
        result: MatchResult,
        replays_dir: &Path,
    ) -> io::Result<ReplayReadyInfo> {
        let recorder = self
            .recorder
            .take()
            .ok_or_else(|| io::Error::other("ReplayRecorder already finalized for this match"))?;
        let replay = recorder.finish(&self.state, result);
        let json = replay
            .to_json()
            .map_err(|err| io::Error::other(format!("replay serialization failed: {err:?}")))?;

        fs::create_dir_all(replays_dir)?;
        let tmp_path = replays_dir.join(format!(".{}.json.tmp", self.match_id));
        let final_path = replays_dir.join(format!("{}.json", self.match_id));
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, &final_path)?;

        let info = ReplayReadyInfo {
            match_id: self.match_id.clone(),
            result,
            final_state_hash_hex: format_state_hash_hex(replay.final_state_hash),
            total_actions: u32::try_from(replay.actions.len()).unwrap_or(u32::MAX),
        };
        self.replay_ready = Some(info.clone());
        Ok(info)
    }

    /// Build a strictly viewer-scoped `ServerMessage::GameFrame` for one human member.
    /// Never leaks hidden cards, hidden roles, hidden pools, or AI markers.
    pub fn project_frame_for_seat(
        &self,
        seat: Seat,
        ai_takeover: bool,
        raw_events: &[GameEvent],
    ) -> ServerMessage {
        let scope = ViewerScope::Seat(seat);
        let mut view = project_view(&self.state, scope);
        let events = project_events(&self.state, scope, raw_events);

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
}

#[cfg(test)]
mod tests {
    use sgs_core::verify_zero_leakage_with_events;

    use super::*;

    #[test]
    fn match_session_passes_core_verify_zero_leakage_with_events_every_step() {
        let mut session = MatchSession::start(
            1,
            "unit-leak-audit".to_owned(),
            2026_0909,
            &[MemberId("m-1".to_owned()), MemberId("m-2".to_owned())],
        );
        let all_ai = |_: &MemberId| true;
        verify_zero_leakage_with_events(&session.state, &[]).expect("initial state zero leakage");

        let picked_lord = session
            .maybe_auto_pick_lord(AiPreset::Fast, &all_ai)
            .expect("lord pick");
        assert!(picked_lord);
        verify_zero_leakage_with_events(&session.state, &[]).expect("post-lord zero leakage");

        let (draft_events, mut finished) = session
            .enter_parallel_others_pick(AiPreset::Fast, &all_ai)
            .expect("parallel others pick")
            .expect("all 7 locked immediately");
        verify_zero_leakage_with_events(&session.state, &draft_events)
            .expect("post-draft zero leakage with events");

        let mut steps = 0usize;
        while finished.is_none() {
            let (seat, pid, action) = session
                .choose_ai_action_for_current_prompt(AiPreset::Fast)
                .expect("playing prompt");
            let (events, fin) = session
                .apply_validated_step(seat, pid, action)
                .expect("validated ai step");
            verify_zero_leakage_with_events(&session.state, &events)
                .expect("playing step zero leakage with events");
            finished = fin;
            steps += 1;
            assert!(steps < 20_000, "match must terminate");
        }
        assert!(finished.is_some());
    }
}
