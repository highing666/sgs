//! Headless self-play simulator, invariant verifier, and Replay round-trip harness for SGS.

use std::fmt;

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use sgs_core::{
    Action, ActionError, GameState, InvariantError, LeakError, MatchConfig, MatchResult, NoopSink,
    Prompt, Replay, ReplayError, ReplayRecorder, StepOutcome, apply_action, legal_actions,
    step_until_decision, verify_zero_leakage,
};

/// Default number of games run by the M1 headless smoke suite.
pub const DEFAULT_SMOKE_GAMES: usize = 100;

/// Fixed deterministic base seed for the M1 100-game headless smoke suite.
pub const DEFAULT_SMOKE_BASE_SEED: u64 = 2026_0100;

/// Default periodic checkpoint interval recorded into each smoke game's `Replay`.
pub const DEFAULT_CHECKPOINT_INTERVAL: Option<u32> = Some(50);

/// Generous upper bound on decision steps per game to fail fast on any deadlock/infinite loop.
pub const DEFAULT_MAX_ACTIONS_PER_GAME: usize = 20_000;

/// Configuration for running a batch of fixed-seed headless random self-play smoke matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmokeConfig {
    pub games: usize,
    pub base_seed: u64,
    pub checkpoint_interval: Option<u32>,
    pub max_actions_per_game: usize,
}

impl Default for SmokeConfig {
    fn default() -> Self {
        Self {
            games: DEFAULT_SMOKE_GAMES,
            base_seed: DEFAULT_SMOKE_BASE_SEED,
            checkpoint_interval: DEFAULT_CHECKPOINT_INTERVAL,
            max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        }
    }
}

/// Summary metrics for one completed and replay-verified match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameSummary {
    pub seed: u64,
    pub result: MatchResult,
    pub turns: u16,
    pub actions: usize,
    pub final_state_hash: u64,
    pub replay_bytes: usize,
}

/// Aggregate report across a batch of smoke matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmokeReport {
    pub games_run: usize,
    pub total_actions: usize,
    pub lord_loyalist_wins: usize,
    pub rebel_wins: usize,
    pub renegade_wins: usize,
    pub draws_by_turn_limit: usize,
    pub replays_verified: usize,
    pub summaries: Vec<GameSummary>,
}

/// Structured failure returned if any invariant, leakage, liveness, or replay check fails.
#[derive(Clone, Debug)]
pub enum SmokeError {
    EmptyLegalActions {
        seed: u64,
        step: usize,
        prompt: Box<Prompt>,
    },
    ActionRejected {
        seed: u64,
        step: usize,
        action: Box<Action>,
        error: ActionError,
    },
    InvariantViolation {
        seed: u64,
        step: usize,
        error: InvariantError,
    },
    LeakageViolation {
        seed: u64,
        step: usize,
        error: LeakError,
    },
    ActionLimitExceeded {
        seed: u64,
        max_actions: usize,
    },
    ReplaySerializeFailed {
        seed: u64,
        error: ReplayError,
    },
    ReplayDeserializeFailed {
        seed: u64,
        error: ReplayError,
    },
    ReplayVerifyFailed {
        seed: u64,
        error: ReplayError,
    },
    ReplayHashMismatch {
        seed: u64,
        expected: u64,
        actual: u64,
    },
}

impl fmt::Display for SmokeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyLegalActions { seed, step, prompt } => write!(
                f,
                "seed={seed} step={step}: legal_actions returned empty for prompt {prompt:?}"
            ),
            Self::ActionRejected {
                seed,
                step,
                action,
                error,
            } => write!(
                f,
                "seed={seed} step={step}: legal action {action:?} rejected by apply_action: {error:?}"
            ),
            Self::InvariantViolation { seed, step, error } => {
                write!(f, "seed={seed} step={step}: invariant violation: {error:?}")
            }
            Self::LeakageViolation { seed, step, error } => {
                write!(
                    f,
                    "seed={seed} step={step}: zero-leakage violation: {error:?}"
                )
            }
            Self::ActionLimitExceeded { seed, max_actions } => write!(
                f,
                "seed={seed}: exceeded action step cap ({max_actions}), possible infinite loop"
            ),
            Self::ReplaySerializeFailed { seed, error } => {
                write!(
                    f,
                    "seed={seed}: replay JSON serialization failed: {error:?}"
                )
            }
            Self::ReplayDeserializeFailed { seed, error } => {
                write!(
                    f,
                    "seed={seed}: replay JSON deserialization failed: {error:?}"
                )
            }
            Self::ReplayVerifyFailed { seed, error } => {
                write!(f, "seed={seed}: replay verification failed: {error:?}")
            }
            Self::ReplayHashMismatch {
                seed,
                expected,
                actual,
            } => write!(
                f,
                "seed={seed}: replay final_state_hash mismatch (expected {expected:#018x}, actual {actual:#018x})"
            ),
        }
    }
}

impl std::error::Error for SmokeError {}

/// Run a single complete 8-player blank-general Junzheng match using uniformly random legal
/// actions driven by a deterministic per-game `ChaCha8Rng`.
///
/// On step 0 and immediately after every `apply_action`:
/// - asserts `state.verify_invariants()` (160-card conservation across 7 zones + valid stack);
/// - asserts `verify_zero_leakage(&state)` (all 8 seats + `PublicObserver`);
/// - enforces `max_actions` cap to fail immediately on any deadlock or infinite loop.
///
/// Upon completion, serializes the recorded `Replay` to JSON, deserializes it back, and runs
/// `Replay::verify_and_replay()` to confirm bit-exact `state_hash` and checkpoint reproduction.
pub fn run_single_random_game(
    seed: u64,
    checkpoint_interval: Option<u32>,
    max_actions: usize,
) -> Result<GameSummary, SmokeError> {
    let config = MatchConfig::standard_eight_player();
    let mut state = GameState::new_match(config, seed);
    state
        .verify_invariants()
        .map_err(|error| SmokeError::InvariantViolation {
            seed,
            step: 0,
            error,
        })?;
    verify_zero_leakage(&state).map_err(|error| SmokeError::LeakageViolation {
        seed,
        step: 0,
        error,
    })?;

    let mut recorder = ReplayRecorder::new(config, seed, checkpoint_interval);
    let mut action_rng = ChaCha8Rng::seed_from_u64(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut sink = NoopSink;
    let mut legal = Vec::with_capacity(64);
    let mut step = 0usize;

    let result = loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(prompt) => {
                if step >= max_actions {
                    return Err(SmokeError::ActionLimitExceeded { seed, max_actions });
                }

                // Verify invariants & zero-leakage while the active Prompt is live (covers
                // DraftLord/DraftOther/ChooseZoneCard/PlayPhase/RespondCard prompt isolation).
                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                verify_zero_leakage(&state).map_err(|error| SmokeError::LeakageViolation {
                    seed,
                    step,
                    error,
                })?;

                legal_actions(&state, &prompt, &mut legal);
                if legal.is_empty() {
                    return Err(SmokeError::EmptyLegalActions {
                        seed,
                        step,
                        prompt: Box::new(prompt),
                    });
                }

                let idx = (action_rng.next_u64() as usize) % legal.len();
                let action = legal[idx].clone();

                apply_action(&mut state, action.clone(), &mut sink).map_err(|error| {
                    SmokeError::ActionRejected {
                        seed,
                        step,
                        action: Box::new(action.clone()),
                        error,
                    }
                })?;

                step += 1;
                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                verify_zero_leakage(&state).map_err(|error| SmokeError::LeakageViolation {
                    seed,
                    step,
                    error,
                })?;
                recorder.record_action(&prompt, &action, &state);
            }
            StepOutcome::Finished(result) => {
                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                verify_zero_leakage(&state).map_err(|error| SmokeError::LeakageViolation {
                    seed,
                    step,
                    error,
                })?;
                break result;
            }
        }
    };

    let final_state_hash = state.state_hash();
    let turns = state.turn_count;
    let replay = recorder.finish(&state, result);

    let json = replay
        .to_json()
        .map_err(|error| SmokeError::ReplaySerializeFailed { seed, error })?;
    let replay_bytes = json.len();
    let decoded = Replay::from_json(&json)
        .map_err(|error| SmokeError::ReplayDeserializeFailed { seed, error })?;
    let trace = decoded
        .verify_and_replay()
        .map_err(|error| SmokeError::ReplayVerifyFailed { seed, error })?;

    if trace.final_state_hash != final_state_hash {
        return Err(SmokeError::ReplayHashMismatch {
            seed,
            expected: final_state_hash,
            actual: trace.final_state_hash,
        });
    }

    Ok(GameSummary {
        seed,
        result,
        turns,
        actions: step,
        final_state_hash,
        replay_bytes,
    })
}

/// Run a deterministic batch of fixed-seed headless random self-play smoke matches.
///
/// Games are executed concurrently across available CPU threads while preserving
/// exact deterministic seed ordering in `SmokeReport::summaries`.
pub fn run_smoke_suite(config: SmokeConfig) -> Result<SmokeReport, SmokeError> {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(config.games.max(1));

    let results: Vec<Result<GameSummary, SmokeError>> = if workers <= 1 || config.games <= 1 {
        (0..config.games)
            .map(|i| {
                let seed = config.base_seed.wrapping_add(i as u64);
                run_single_random_game(
                    seed,
                    config.checkpoint_interval,
                    config.max_actions_per_game,
                )
            })
            .collect()
    } else {
        let chunk_size = config.games.div_ceil(workers);
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for w in 0..workers {
                let start = w * chunk_size;
                let end = (start + chunk_size).min(config.games);
                if start >= end {
                    break;
                }
                handles.push(scope.spawn(move || {
                    let mut local = Vec::with_capacity(end - start);
                    for i in start..end {
                        let seed = config.base_seed.wrapping_add(i as u64);
                        local.push(run_single_random_game(
                            seed,
                            config.checkpoint_interval,
                            config.max_actions_per_game,
                        ));
                    }
                    local
                }));
            }
            let mut combined = Vec::with_capacity(config.games);
            for handle in handles {
                combined.extend(handle.join().expect("smoke worker thread panicked"));
            }
            combined
        })
    };

    let mut report = SmokeReport {
        games_run: 0,
        total_actions: 0,
        lord_loyalist_wins: 0,
        rebel_wins: 0,
        renegade_wins: 0,
        draws_by_turn_limit: 0,
        replays_verified: 0,
        summaries: Vec::with_capacity(config.games),
    };

    for res in results {
        let summary = res?;
        report.games_run += 1;
        report.total_actions += summary.actions;
        report.replays_verified += 1;
        match summary.result {
            MatchResult::LordLoyalistWin => report.lord_loyalist_wins += 1,
            MatchResult::RebelWin => report.rebel_wins += 1,
            MatchResult::RenegadeWin => report.renegade_wins += 1,
            MatchResult::DrawByTurnLimit => report.draws_by_turn_limit += 1,
        }
        report.summaries.push(summary);
    }

    Ok(report)
}
