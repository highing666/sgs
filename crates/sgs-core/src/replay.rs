//! Command-sourced deterministic `Replay` archive, JSON codec, recorder & verification (ADR-0005).

use serde::{Deserialize, Serialize};

use crate::events::{EventSink, GameEvent, NoopSink, RecordingSink};
use crate::protocol::{Action, ActionError, Prompt};
use crate::state::{GameState, InvariantError};
use crate::types::{GeneralId, MatchConfig, MatchResult, PromptId, SEAT_COUNT, Seat};

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RULESET_ID: &str = "ol-classic-junzheng-v1";

/// Single recorded command in a command-sourced `Replay`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RecordedAction {
    pub prompt_id: PromptId,
    pub seat: Seat,
    pub action: Action,
}

/// Periodic `(step_index, state_hash)` checkpoint stored in a `Replay`.
/// `step_index == 0` refers to initial state before any action; `step_index == k`
/// refers to the state immediately after the `k`-th action has been applied.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CheckpointHash {
    pub step_index: u32,
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub state_hash: u64,
}

/// Self-contained deterministic command-sourced `Replay` archive (ADR-0005).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct Replay {
    pub engine_version: String,
    pub ruleset_id: String,
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub initial_seed: u64,
    pub match_config: MatchConfig,
    pub draft_picks: [GeneralId; SEAT_COUNT as usize],
    pub actions: Vec<RecordedAction>,
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub final_state_hash: u64,
    pub checkpoint_hashes: Vec<CheckpointHash>,
    pub result: MatchResult,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayTrace {
    pub final_state_hash: u64,
    pub total_steps: usize,
    pub result: MatchResult,
    pub draft_picks: [GeneralId; SEAT_COUNT as usize],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayError {
    VersionMismatch {
        expected: String,
        actual: String,
    },
    RulesetMismatch {
        expected: String,
        actual: String,
    },
    PromptIdMismatch {
        step: usize,
        expected: PromptId,
        actual: PromptId,
    },
    SeatMismatch {
        step: usize,
        expected: Seat,
        actual: Seat,
    },
    ActionFailed {
        step: usize,
        error: ActionError,
    },
    InvariantViolation {
        step: usize,
        error: InvariantError,
    },
    CheckpointHashMismatch {
        step_index: u32,
        expected: u64,
        actual: u64,
    },
    CheckpointOutOfRange {
        step_index: u32,
        total_actions: usize,
    },
    DraftPicksMismatch {
        expected: [GeneralId; SEAT_COUNT as usize],
        actual: [GeneralId; SEAT_COUNT as usize],
    },
    HashMismatch {
        expected: u64,
        actual: u64,
    },
    UnexpectedResult {
        expected: MatchResult,
        actual: MatchResult,
    },
    NotFinished,
    JsonError(String),
}

impl Replay {
    /// Serialize this `Replay` into deterministic JSON.
    pub fn to_json(&self) -> Result<String, ReplayError> {
        serde_json::to_string_pretty(self).map_err(|e| ReplayError::JsonError(e.to_string()))
    }

    /// Deserialize a `Replay` from JSON.
    pub fn from_json(json: &str) -> Result<Self, ReplayError> {
        serde_json::from_str(json).map_err(|e| ReplayError::JsonError(e.to_string()))
    }

    /// Replay from `(match_config, initial_seed)` completely detached from the originating match
    /// and verify bit-exact version, ruleset, prompts, invariants, checkpoints, `draft_picks`,
    /// `result`, and `final_state_hash`.
    pub fn verify_and_replay(&self) -> Result<ReplayTrace, ReplayError> {
        let mut sink = NoopSink;
        self.verify_and_replay_with_sink(&mut sink)
    }

    /// Replay and verify while forwarding all structured domain events into `sink`.
    pub fn verify_and_replay_with_sink<S: EventSink>(
        &self,
        sink: &mut S,
    ) -> Result<ReplayTrace, ReplayError> {
        self.verify_and_replay_inner(sink, |_, _, _| {})
    }

    /// Replay and verify while notifying `on_frame(frame_idx, state, events)` at every
    /// resting decision boundary and once at the final finished frame.
    ///
    /// - `frame_idx == 0`: initial resting state before any recorded action (after initial
    ///   `step_until_decision`), together with its emitted events.
    /// - `frame_idx == k` (`1..=actions.len()`): resting state immediately after action `k - 1`
    ///   has been applied and advanced to the next decision boundary (or `Finished`), together
    ///   with that step's emitted events.
    pub fn verify_and_replay_with_observer<F>(
        &self,
        mut on_frame: F,
    ) -> Result<ReplayTrace, ReplayError>
    where
        F: FnMut(usize, &GameState, Vec<GameEvent>),
    {
        let mut sink = RecordingSink::new();
        self.verify_and_replay_inner(&mut sink, |frame_idx, state, rec_sink| {
            on_frame(frame_idx, state, rec_sink.take_events());
        })
    }

    fn verify_and_replay_inner<S, F>(
        &self,
        sink: &mut S,
        mut on_frame: F,
    ) -> Result<ReplayTrace, ReplayError>
    where
        S: EventSink,
        F: FnMut(usize, &GameState, &mut S),
    {
        if self.engine_version != ENGINE_VERSION {
            return Err(ReplayError::VersionMismatch {
                expected: ENGINE_VERSION.to_owned(),
                actual: self.engine_version.clone(),
            });
        }
        if self.ruleset_id != RULESET_ID {
            return Err(ReplayError::RulesetMismatch {
                expected: RULESET_ID.to_owned(),
                actual: self.ruleset_id.clone(),
            });
        }

        for cp in &self.checkpoint_hashes {
            if usize::try_from(cp.step_index).unwrap_or(usize::MAX) > self.actions.len() {
                return Err(ReplayError::CheckpointOutOfRange {
                    step_index: cp.step_index,
                    total_actions: self.actions.len(),
                });
            }
        }

        let mut state = GameState::new_match(self.match_config, self.initial_seed);
        state
            .verify_invariants()
            .map_err(|error| ReplayError::InvariantViolation { step: 0, error })?;
        self.verify_checkpoints_at(0, &state)?;

        let mut next_outcome = crate::engine::step_until_decision(&mut state, sink);
        on_frame(0, &state, sink);

        for (step_idx, rec) in self.actions.iter().enumerate() {
            match next_outcome {
                crate::StepOutcome::NeedDecision(prompt) => {
                    if prompt.id != rec.prompt_id {
                        return Err(ReplayError::PromptIdMismatch {
                            step: step_idx,
                            expected: prompt.id,
                            actual: rec.prompt_id,
                        });
                    }
                    if prompt.seat != rec.seat {
                        return Err(ReplayError::SeatMismatch {
                            step: step_idx,
                            expected: prompt.seat,
                            actual: rec.seat,
                        });
                    }
                    crate::engine::apply_action(&mut state, rec.action.clone(), sink).map_err(
                        |error| ReplayError::ActionFailed {
                            step: step_idx,
                            error,
                        },
                    )?;
                    state
                        .verify_invariants()
                        .map_err(|error| ReplayError::InvariantViolation {
                            step: step_idx + 1,
                            error,
                        })?;
                    self.verify_checkpoints_at((step_idx + 1) as u32, &state)?;
                    next_outcome = crate::engine::step_until_decision(&mut state, sink);
                    on_frame(step_idx + 1, &state, sink);
                }
                crate::StepOutcome::Finished(_) => {
                    return Err(ReplayError::ActionFailed {
                        step: step_idx,
                        error: ActionError::MatchAlreadyFinished,
                    });
                }
            }
        }

        let actual_result = match next_outcome {
            crate::StepOutcome::Finished(r) => r,
            crate::StepOutcome::NeedDecision(_) => return Err(ReplayError::NotFinished),
        };
        state
            .verify_invariants()
            .map_err(|error| ReplayError::InvariantViolation {
                step: self.actions.len(),
                error,
            })?;

        if state.draft_picks != self.draft_picks {
            return Err(ReplayError::DraftPicksMismatch {
                expected: self.draft_picks,
                actual: state.draft_picks,
            });
        }
        if actual_result != self.result {
            return Err(ReplayError::UnexpectedResult {
                expected: self.result,
                actual: actual_result,
            });
        }
        let actual_hash = state.state_hash();
        if actual_hash != self.final_state_hash {
            return Err(ReplayError::HashMismatch {
                expected: self.final_state_hash,
                actual: actual_hash,
            });
        }
        Ok(ReplayTrace {
            final_state_hash: actual_hash,
            total_steps: self.actions.len(),
            result: actual_result,
            draft_picks: state.draft_picks,
        })
    }

    fn verify_checkpoints_at(&self, step_index: u32, state: &GameState) -> Result<(), ReplayError> {
        for cp in &self.checkpoint_hashes {
            if cp.step_index == step_index {
                let actual = state.state_hash();
                if actual != cp.state_hash {
                    return Err(ReplayError::CheckpointHashMismatch {
                        step_index,
                        expected: cp.state_hash,
                        actual,
                    });
                }
            }
        }
        Ok(())
    }
}

/// Helper for recording a live match into a self-contained command-sourced `Replay`.
#[derive(Clone, Debug)]
pub struct ReplayRecorder {
    initial_seed: u64,
    match_config: MatchConfig,
    checkpoint_interval: Option<u32>,
    actions: Vec<RecordedAction>,
    checkpoint_hashes: Vec<CheckpointHash>,
}

impl ReplayRecorder {
    pub fn new(
        match_config: MatchConfig,
        initial_seed: u64,
        checkpoint_interval: Option<u32>,
    ) -> Self {
        Self {
            initial_seed,
            match_config,
            checkpoint_interval: checkpoint_interval.filter(|&n| n > 0),
            actions: Vec::new(),
            checkpoint_hashes: Vec::new(),
        }
    }

    /// Record a validated action immediately after `apply_action` succeeds on `post_action_state`.
    pub fn record_action(
        &mut self,
        prompt: &Prompt,
        action: &Action,
        post_action_state: &GameState,
    ) {
        self.actions.push(RecordedAction {
            prompt_id: prompt.id,
            seat: prompt.seat,
            action: action.clone(),
        });
        let step_index = self.actions.len() as u32;
        if let Some(interval) = self.checkpoint_interval
            && step_index.is_multiple_of(interval)
        {
            self.checkpoint_hashes.push(CheckpointHash {
                step_index,
                state_hash: post_action_state.state_hash(),
            });
        }
    }

    /// Finalize the `Replay` immediately after `step_until_decision` returns `Finished(result)`.
    pub fn finish(self, final_state: &GameState, result: MatchResult) -> Replay {
        Replay {
            engine_version: ENGINE_VERSION.to_owned(),
            ruleset_id: RULESET_ID.to_owned(),
            initial_seed: self.initial_seed,
            match_config: self.match_config,
            draft_picks: final_state.draft_picks,
            actions: self.actions,
            final_state_hash: final_state.state_hash(),
            checkpoint_hashes: self.checkpoint_hashes,
            result,
        }
    }
}
