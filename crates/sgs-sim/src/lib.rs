//! Headless self-play simulator, invariant verifier, and Replay round-trip harness for SGS.

use std::fmt;

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use sgs_ai::{AiEngineMode, AiPreset, AiSeat, SearchBudget};
use sgs_core::{
    Action, ActionError, GENERAL_COUNT, GameState, GeneralId, InvariantError, LeakError,
    MatchConfig, MatchResult, NoopSink, Prompt, RecordingSink, Replay, ReplayError, ReplayRecorder,
    SEAT_COUNT, Seat, SeatDeterminizer, StepOutcome, ViewerScope, apply_action, general_def,
    legal_actions, project_events, project_view, step_until_decision, validate_action,
    verify_zero_leakage, verify_zero_leakage_with_events,
};

/// Default number of games run by the M2 32-general headless deep smoke gate.
pub const DEFAULT_SMOKE_GAMES: usize = 1_000;

/// Fixed deterministic base seed for the headless smoke suite.
pub const DEFAULT_SMOKE_BASE_SEED: u64 = 2026_0100;

/// Default periodic checkpoint interval recorded into each smoke game's `Replay`.
pub const DEFAULT_CHECKPOINT_INTERVAL: Option<u32> = Some(50);

/// Generous upper bound on decision steps per game to fail fast on any deadlock/infinite loop.
pub const DEFAULT_MAX_ACTIONS_PER_GAME: usize = 20_000;

/// Minimum appearance floor enforced for every one of the 32 generals across 1,000 games.
/// (In 8-player two-stage draft, non-Lord generals average ~238 appearances and Lord generals ~303.)
pub const DEFAULT_MIN_GENERAL_APPEARANCES: u32 = 100;

/// Strict upper bound on `DrawByTurnLimit` percentage (`draws * 100 < games * max_pct`, i.e. `< 5%`).
pub const DEFAULT_MAX_DRAW_RATE_PERCENT: u8 = 5;

/// Compute a sensible default per-general minimum appearance floor scaled to `games`.
pub const fn scaled_min_general_appearances(games: usize) -> Option<u32> {
    if games >= DEFAULT_SMOKE_GAMES {
        Some(DEFAULT_MIN_GENERAL_APPEARANCES)
    } else if games >= 100 {
        Some((games / 10) as u32)
    } else {
        None
    }
}

/// Action-selection policy used by all 8 seats in headless self-play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimPolicy {
    /// Uniform random legal action sampled from `sgs_core::legal_actions`.
    #[default]
    Random,
    /// Eight zero-cheating stateful `sgs_ai::AiSeat` instances fed emit-time per-`Seat`
    /// `ViewEvent`s, an opaque `SeatDeterminizer`, and `SearchBudget::FixedSimulations`.
    Heuristic(AiPreset),
}

/// Configuration for running a batch of fixed-seed headless self-play smoke matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmokeConfig {
    pub games: usize,
    pub base_seed: u64,
    pub policy: SimPolicy,
    pub checkpoint_interval: Option<u32>,
    pub max_actions_per_game: usize,
    /// Optional minimum appearance floor enforced for every one of the 32 generals.
    pub min_general_appearances: Option<u32>,
    /// Optional strict upper bound on `DrawByTurnLimit` percentage (`draws * 100 < games * max_pct`).
    pub max_draw_rate_percent: Option<u8>,
}

impl Default for SmokeConfig {
    fn default() -> Self {
        Self {
            games: DEFAULT_SMOKE_GAMES,
            base_seed: DEFAULT_SMOKE_BASE_SEED,
            policy: SimPolicy::Random,
            checkpoint_interval: DEFAULT_CHECKPOINT_INTERVAL,
            max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
            min_general_appearances: Some(DEFAULT_MIN_GENERAL_APPEARANCES),
            max_draw_rate_percent: Some(DEFAULT_MAX_DRAW_RATE_PERCENT),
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
    pub generals: [GeneralId; SEAT_COUNT as usize],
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
    pub general_appearances: [u32; GENERAL_COUNT],
    pub summaries: Vec<GameSummary>,
}

impl SmokeReport {
    /// Return `(GeneralId, appearances)` for the least-frequently drafted general.
    pub fn min_general_appearances(&self) -> (GeneralId, u32) {
        let mut best_idx = 0usize;
        let mut best_val = self.general_appearances[0];
        for (i, &count) in self.general_appearances.iter().enumerate().skip(1) {
            if count < best_val {
                best_idx = i;
                best_val = count;
            }
        }
        (GeneralId(best_idx as u8), best_val)
    }

    /// Return `(GeneralId, appearances)` for the most-frequently drafted general.
    pub fn max_general_appearances(&self) -> (GeneralId, u32) {
        let mut best_idx = 0usize;
        let mut best_val = self.general_appearances[0];
        for (i, &count) in self.general_appearances.iter().enumerate().skip(1) {
            if count > best_val {
                best_idx = i;
                best_val = count;
            }
        }
        (GeneralId(best_idx as u8), best_val)
    }

    /// Return `DrawByTurnLimit` percentage (`0.0..=100.0`).
    pub fn draw_rate_pct(&self) -> f64 {
        if self.games_run == 0 {
            0.0
        } else {
            (self.draws_by_turn_limit as f64) * 100.0 / (self.games_run as f64)
        }
    }

    /// Enforce configured M2 DoD assertions (100% replay verification, 32-general appearance floor,
    /// and strict `< max_draw_rate_percent%` draw-rate cap).
    pub fn validate_gates(&self, config: SmokeConfig) -> Result<(), SmokeError> {
        if self.replays_verified != self.games_run {
            return Err(SmokeError::ReplayCountMismatch {
                expected: self.games_run,
                actual: self.replays_verified,
            });
        }
        if let Some(min_required) = config.min_general_appearances {
            let (general, appearances) = self.min_general_appearances();
            if appearances < min_required {
                return Err(SmokeError::GeneralCoverageBelowFloor {
                    general,
                    appearances,
                    min_required,
                });
            }
        }
        if let Some(max_pct) = config.max_draw_rate_percent
            && self.games_run > 0
            && self.draws_by_turn_limit.saturating_mul(100)
                >= self.games_run.saturating_mul(usize::from(max_pct))
        {
            return Err(SmokeError::DrawRateExceeded {
                draws: self.draws_by_turn_limit,
                games: self.games_run,
                max_draw_rate_percent: max_pct,
            });
        }
        Ok(())
    }
}

/// Structured failure returned if any invariant, leakage, liveness, replay, or DoD gate check fails.
#[derive(Clone, Debug)]
pub enum SmokeError {
    GeneralSkillsDisabled {
        seed: u64,
        mask: u8,
    },
    EmptyLegalActions {
        seed: u64,
        step: usize,
        prompt: Box<Prompt>,
    },
    ValidationRejected {
        seed: u64,
        step: usize,
        action: Box<Action>,
        error: ActionError,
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
    ReplayCountMismatch {
        expected: usize,
        actual: usize,
    },
    GeneralCoverageBelowFloor {
        general: GeneralId,
        appearances: u32,
        min_required: u32,
    },
    DrawRateExceeded {
        draws: usize,
        games: usize,
        max_draw_rate_percent: u8,
    },
}

impl fmt::Display for SmokeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GeneralSkillsDisabled { seed, mask } => write!(
                f,
                "seed={seed}: expected all 8 seats general skills enabled (0xFF), got {mask:#04x}"
            ),
            Self::EmptyLegalActions { seed, step, prompt } => write!(
                f,
                "seed={seed} step={step}: legal_actions returned empty for prompt {prompt:?}"
            ),
            Self::ValidationRejected {
                seed,
                step,
                action,
                error,
            } => write!(
                f,
                "seed={seed} step={step}: legal action {action:?} rejected by validate_action: {error:?}"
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
            Self::ReplayCountMismatch { expected, actual } => write!(
                f,
                "replay verification count mismatch: expected {expected}, verified {actual}"
            ),
            Self::GeneralCoverageBelowFloor {
                general,
                appearances,
                min_required,
            } => write!(
                f,
                "general {:?} ({}) appeared {appearances} times, below minimum floor {min_required}",
                general,
                general_def(*general).code
            ),
            Self::DrawRateExceeded {
                draws,
                games,
                max_draw_rate_percent,
            } => write!(
                f,
                "DrawByTurnLimit rate {:.2}% ({draws}/{games}) is not strictly below {max_draw_rate_percent}%",
                (*draws as f64) * 100.0 / (*games as f64)
            ),
        }
    }
}

impl std::error::Error for SmokeError {}

/// Run a single complete 8-player 32-general Junzheng match using uniformly random legal
/// actions driven by a deterministic per-game `ChaCha8Rng`.
pub fn run_single_random_game(
    seed: u64,
    checkpoint_interval: Option<u32>,
    max_actions: usize,
) -> Result<GameSummary, SmokeError> {
    run_single_game(seed, SimPolicy::Random, checkpoint_interval, max_actions)
}

/// Run a single complete 8-player 32-general Junzheng match under `policy`.
///
/// In `SimPolicy::Heuristic(preset)` mode, eight stateful `AiSeat` instances each receive ONLY
/// their own `ViewerScope::Seat(seat)` emit-time `ViewEvent`s, `PlayerView`, opaque
/// `SeatDeterminizer`, and wall-clock-independent `SearchBudget::FixedSimulations` (zero access
/// to `&GameState`), and emitted `GameEvent`s are audited via `verify_zero_leakage_with_events`.
///
/// On step 0 and on every decision step / immediately after every `apply_action`:
/// - asserts `state.general_skills_enabled_mask == 0xFF` (all 32 generals active);
/// - asserts `validate_action(&state, &prompt, &action).is_ok()` before every `apply_action`;
/// - asserts `state.verify_invariants()` (160-card conservation across 7 zones + valid stack);
/// - asserts zero information leakage across all 8 seats + `PublicObserver`;
/// - enforces `max_actions` cap to fail immediately on any deadlock or infinite loop.
///
/// Upon completion, serializes the recorded `Replay` to JSON, deserializes it back, and runs
/// `Replay::verify_and_replay()` to confirm bit-exact `state_hash` and checkpoint reproduction.
pub fn run_single_game(
    seed: u64,
    policy: SimPolicy,
    checkpoint_interval: Option<u32>,
    max_actions: usize,
) -> Result<GameSummary, SmokeError> {
    let config = MatchConfig::standard_eight_player();
    let mut state = GameState::new_match(config, seed);
    if state.general_skills_enabled_mask != 0xFF {
        return Err(SmokeError::GeneralSkillsDisabled {
            seed,
            mask: state.general_skills_enabled_mask,
        });
    }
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
    let mut noop_sink = NoopSink;
    let mut rec_sink = RecordingSink::new();
    let mut ai_seats: Option<[AiSeat; SEAT_COUNT as usize]> = match policy {
        SimPolicy::Random => None,
        SimPolicy::Heuristic(preset) => Some(core::array::from_fn(|s| {
            AiSeat::new(Seat(s as u8), preset).with_engine_mode(AiEngineMode::HeuristicOnly)
        })),
    };
    let mut legal = Vec::with_capacity(64);
    let mut step = 0usize;

    let result = loop {
        let outcome = match policy {
            SimPolicy::Random => step_until_decision(&mut state, &mut noop_sink),
            SimPolicy::Heuristic(_) => step_until_decision(&mut state, &mut rec_sink),
        };
        match outcome {
            StepOutcome::NeedDecision(prompt) => {
                if step >= max_actions {
                    return Err(SmokeError::ActionLimitExceeded { seed, max_actions });
                }

                // Verify invariants & zero-leakage while the active Prompt is live.
                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                match policy {
                    SimPolicy::Random => {
                        verify_zero_leakage(&state)
                            .map_err(|error| SmokeError::LeakageViolation { seed, step, error })?;
                    }
                    SimPolicy::Heuristic(_) => {
                        audit_and_observe_events(
                            &state,
                            &mut rec_sink,
                            ai_seats.as_mut().expect("heuristic ai_seats"),
                            seed,
                            step,
                        )?;
                    }
                }

                let action =
                    match policy {
                        SimPolicy::Random => {
                            legal_actions(&state, &prompt, &mut legal);
                            if legal.is_empty() {
                                return Err(SmokeError::EmptyLegalActions {
                                    seed,
                                    step,
                                    prompt: Box::new(prompt),
                                });
                            }
                            let idx = (action_rng.next_u64() as usize) % legal.len();
                            legal[idx].clone()
                        }
                        SimPolicy::Heuristic(preset) => {
                            let view = project_view(&state, ViewerScope::Seat(prompt.seat));
                            let determinizer = SeatDeterminizer::from_state(&state, prompt.seat);
                            let budget =
                                SearchBudget::FixedSimulations(preset.default_simulations());
                            let step_seed = action_rng.next_u64();
                            ai_seats.as_mut().expect("heuristic ai_seats")[prompt.seat.index()]
                                .decide(&view, Some(determinizer), budget, step_seed)
                        }
                    };

                validate_action(&state, &prompt, &action).map_err(|error| {
                    SmokeError::ValidationRejected {
                        seed,
                        step,
                        action: Box::new(action.clone()),
                        error,
                    }
                })?;

                let apply_res = match policy {
                    SimPolicy::Random => apply_action(&mut state, action.clone(), &mut noop_sink),
                    SimPolicy::Heuristic(_) => {
                        apply_action(&mut state, action.clone(), &mut rec_sink)
                    }
                };
                apply_res.map_err(|error| SmokeError::ActionRejected {
                    seed,
                    step,
                    action: Box::new(action.clone()),
                    error,
                })?;

                step += 1;
                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                match policy {
                    SimPolicy::Random => {
                        verify_zero_leakage(&state)
                            .map_err(|error| SmokeError::LeakageViolation { seed, step, error })?;
                    }
                    SimPolicy::Heuristic(_) => {
                        audit_and_observe_events(
                            &state,
                            &mut rec_sink,
                            ai_seats.as_mut().expect("heuristic ai_seats"),
                            seed,
                            step,
                        )?;
                    }
                }
                recorder.record_action(&prompt, &action, &state);
            }
            StepOutcome::Finished(result) => {
                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                match policy {
                    SimPolicy::Random => {
                        verify_zero_leakage(&state)
                            .map_err(|error| SmokeError::LeakageViolation { seed, step, error })?;
                    }
                    SimPolicy::Heuristic(_) => {
                        audit_and_observe_events(
                            &state,
                            &mut rec_sink,
                            ai_seats.as_mut().expect("heuristic ai_seats"),
                            seed,
                            step,
                        )?;
                    }
                }
                break result;
            }
        }
    };

    let final_state_hash = state.state_hash();
    let turns = state.turn_count;
    let generals = core::array::from_fn(|s| state.players[s].general);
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
        generals,
    })
}

fn audit_and_observe_events(
    state: &GameState,
    rec_sink: &mut RecordingSink,
    ai_seats: &mut [AiSeat; SEAT_COUNT as usize],
    seed: u64,
    step: usize,
) -> Result<(), SmokeError> {
    let raw = rec_sink.events();
    verify_zero_leakage_with_events(state, raw).map_err(|error| SmokeError::LeakageViolation {
        seed,
        step,
        error,
    })?;
    if !raw.is_empty() {
        for s in 0..SEAT_COUNT {
            let projected = project_events(state, ViewerScope::Seat(Seat(s)), raw);
            let seat_ai = &mut ai_seats[usize::from(s)];
            for ev in &projected {
                seat_ai.observe(ev);
            }
        }
    }
    rec_sink.clear();
    Ok(())
}

/// Run a deterministic batch of fixed-seed headless self-play smoke matches.
///
/// Games are executed concurrently across available CPU threads while preserving
/// exact deterministic seed ordering in `SmokeReport::summaries`. Enforces configured
/// DoD assertions (`min_general_appearances`, `< max_draw_rate_percent%`, and 100% replay).
pub fn run_smoke_suite(config: SmokeConfig) -> Result<SmokeReport, SmokeError> {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(config.games.max(1));

    let results: Vec<Result<GameSummary, SmokeError>> = if workers <= 1 || config.games <= 1 {
        (0..config.games)
            .map(|i| {
                let seed = config.base_seed.wrapping_add(i as u64);
                run_single_game(
                    seed,
                    config.policy,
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
                        local.push(run_single_game(
                            seed,
                            config.policy,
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
        general_appearances: [0u32; GENERAL_COUNT],
        summaries: Vec::with_capacity(config.games),
    };

    for res in results {
        let summary = res?;
        report.games_run += 1;
        report.total_actions += summary.actions;
        report.replays_verified += 1;
        for &gen_id in &summary.generals {
            report.general_appearances[gen_id.index()] += 1;
        }
        match summary.result {
            MatchResult::LordLoyalistWin => report.lord_loyalist_wins += 1,
            MatchResult::RebelWin => report.rebel_wins += 1,
            MatchResult::RenegadeWin => report.renegade_wins += 1,
            MatchResult::DrawByTurnLimit => report.draws_by_turn_limit += 1,
        }
        report.summaries.push(summary);
    }

    report.validate_gates(config)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_report(games: usize, draws: usize, min_appearances: u32) -> SmokeReport {
        let mut general_appearances = [min_appearances + 50; GENERAL_COUNT];
        general_appearances[13] = min_appearances;
        SmokeReport {
            games_run: games,
            total_actions: games * 200,
            lord_loyalist_wins: games.saturating_sub(draws),
            rebel_wins: 0,
            renegade_wins: 0,
            draws_by_turn_limit: draws,
            replays_verified: games,
            general_appearances,
            summaries: Vec::new(),
        }
    }

    #[test]
    fn default_config_targets_1000_games_with_m2_dod_gates() {
        let cfg = SmokeConfig::default();
        assert_eq!(cfg.games, 1_000);
        assert_eq!(cfg.min_general_appearances, Some(100));
        assert_eq!(cfg.max_draw_rate_percent, Some(5));
        assert_eq!(scaled_min_general_appearances(1_000), Some(100));
        assert_eq!(scaled_min_general_appearances(100), Some(10));
        assert_eq!(scaled_min_general_appearances(10), None);
    }

    #[test]
    fn validate_gates_enforces_strict_draw_rate_and_32_general_floor_and_replay_parity() {
        let cfg = SmokeConfig::default();

        // 49/1000 = 4.9% (< 5%) and min general appearances == 100 -> PASS
        let ok_report = synthetic_report(1_000, 49, 100);
        assert!(ok_report.validate_gates(cfg).is_ok());
        assert_eq!(ok_report.min_general_appearances(), (GeneralId(13), 100));

        // 50/1000 = 5.0% (NOT strictly < 5%) -> FAIL
        let high_draw = synthetic_report(1_000, 50, 100);
        assert!(matches!(
            high_draw.validate_gates(cfg),
            Err(SmokeError::DrawRateExceeded {
                draws: 50,
                games: 1_000,
                max_draw_rate_percent: 5
            })
        ));

        // GeneralId(13) appearances == 99 (< 100) -> FAIL
        let low_cov = synthetic_report(1_000, 10, 99);
        assert!(matches!(
            low_cov.validate_gates(cfg),
            Err(SmokeError::GeneralCoverageBelowFloor {
                general: GeneralId(13),
                appearances: 99,
                min_required: 100
            })
        ));

        // Replay count mismatch -> FAIL
        let mut bad_replay = synthetic_report(1_000, 0, 100);
        bad_replay.replays_verified = 999;
        assert!(matches!(
            bad_replay.validate_gates(cfg),
            Err(SmokeError::ReplayCountMismatch {
                expected: 1_000,
                actual: 999
            })
        ));
    }

    #[test]
    fn small_smoke_suite_is_deterministic_tracks_32_generals_and_verifies_replays() {
        let cfg = SmokeConfig {
            games: 4,
            base_seed: 2026_9900,
            policy: SimPolicy::Random,
            checkpoint_interval: Some(25),
            max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
            min_general_appearances: None,
            max_draw_rate_percent: None,
        };
        let r1 = run_smoke_suite(cfg).expect("4-game deterministic smoke suite must pass");
        let r2 = run_smoke_suite(cfg).expect("repeat 4-game smoke suite must pass");
        assert_eq!(
            r1, r2,
            "parallel smoke suite must be bit-exact deterministic"
        );
        assert_eq!(r1.games_run, 4);
        assert_eq!(r1.replays_verified, 4);
        let total_slots: u32 = r1.general_appearances.iter().sum();
        assert_eq!(total_slots, 4 * u32::from(SEAT_COUNT));
    }
}
