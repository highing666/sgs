//! Command-sourced deterministic `Replay` archive & verification (implemented in #22).

use serde::{Deserialize, Serialize};

use crate::protocol::{Action, ActionError};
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayError {
    RulesetMismatch {
        expected: String,
        actual: String,
    },
    ActionFailed {
        step: usize,
        error: ActionError,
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
}

impl Replay {
    /// Deterministic replay & hash verification (full draft + replay loop finalized in #22).
    pub fn verify_and_replay(&self) -> Result<ReplayTrace, ReplayError> {
        if self.ruleset_id != RULESET_ID {
            return Err(ReplayError::RulesetMismatch {
                expected: RULESET_ID.to_owned(),
                actual: self.ruleset_id.clone(),
            });
        }
        let mut state = crate::GameState::new_match(self.match_config, self.initial_seed);
        let mut sink = crate::NoopSink;
        let mut step_idx = 0usize;

        for rec in &self.actions {
            match crate::engine::step_until_decision(&mut state, &mut sink) {
                crate::StepOutcome::NeedDecision(_prompt) => {
                    crate::engine::apply_action(&mut state, rec.action.clone(), &mut sink)
                        .map_err(|error| ReplayError::ActionFailed {
                            step: step_idx,
                            error,
                        })?;
                    step_idx += 1;
                }
                crate::StepOutcome::Finished(_) => {
                    return Err(ReplayError::ActionFailed {
                        step: step_idx,
                        error: ActionError::MatchAlreadyFinished,
                    });
                }
            }
        }

        let actual_result = match crate::engine::step_until_decision(&mut state, &mut sink) {
            crate::StepOutcome::Finished(r) => r,
            crate::StepOutcome::NeedDecision(_) => return Err(ReplayError::NotFinished),
        };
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
            total_steps: step_idx,
            result: actual_result,
        })
    }
}
