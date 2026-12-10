//! Headless self-play simulator, invariant verifier, and Replay round-trip harness for SGS.

mod belief_eval;
mod matchup;
mod report;
mod stats;

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use sgs_ai::{AiEngineMode, AiPreset, AiSeat, EvalWeights, ROLE_PERM_COUNT, SearchBudget};
use sgs_core::{
    Action, ActionError, GENERAL_COUNT, GameEvent, GameState, GeneralId, InvariantError, LeakError,
    MatchConfig, MatchResult, NoopSink, Prompt, PromptKind, RecordingSink, Replay, ReplayError,
    ReplayRecorder, Role, SEAT_COUNT, Seat, SeatDeterminizer, StepOutcome, TURN_LIMIT, ViewerScope,
    apply_action, general_def, legal_actions, project_events, project_view, step_until_decision,
    validate_action, verify_zero_leakage, verify_zero_leakage_with_events,
};

pub use belief_eval::{
    BeliefObserverMetrics, M5_BELIEF_ALPHA, M5_MIN_AUROC, MAJORITY_REBEL_BASELINE,
    ObserverMatchSample, PRE_GAME_PRIOR_DESCRIPTION, Round2BeliefReport, Round2MatchBeliefInput,
    Round2MatchBeliefSample, UNIFORM_ROLE_BASELINE, aggregate_round2_beliefs,
    evaluate_round2_snapshot,
};
pub use matchup::{
    DEFAULT_MATCHUP_PAIRS, M5_HOLDOUT_TIER1_SEED_START, M5_HOLDOUT_TIER2_HEURISTIC_SEED_START,
    M5_HOLDOUT_TIER2_NO_BELIEF_SEED_START, M5_TIER2_REGRESSION_ALPHA, M5_TIER2_VS_HEURISTIC_ALPHA,
    M5_TIER2_VS_HEURISTIC_MIN_LORD_DELTA, M5_TIER2_VS_HEURISTIC_MIN_POOLED_DELTA,
    M5_TIER2_VS_HEURISTIC_MIN_REBEL_DELTA, M5_TIER2_VS_HEURISTIC_MIN_RENEGADE_DELTA,
    M5_TIER2_VS_NO_BELIEF_ALPHA, M5_TIER2_VS_NO_BELIEF_TARGET_ALPHA, MatchupAllocation,
    MatchupConfig, MatchupJsonReport, MatchupReport, MirrorPairSummary, PairedOutcomeStats,
    TargetFaction, Tier2GateEvaluation, Tier2GateMode, run_matchup_suite,
};
pub use report::{
    BenchJsonReport, BenchLatencyBridge, FactionWinRateCis, FactionWinRates, GateCheck,
    GeneralDiagnostic, M5_LORD_TEAM_WIN_RATE_MAX_PCT, M5_LORD_TEAM_WIN_RATE_MIN_PCT,
    M5_MAX_DRAW_RATE_PCT, M5_REBEL_WIN_RATE_MAX_PCT, M5_REBEL_WIN_RATE_MIN_PCT,
    M5_RENEGADE_WIN_RATE_MAX_PCT, M5_RENEGADE_WIN_RATE_MIN_PCT, MatchDiagnostics, SmokeDiagnostics,
    Tier1GateEvaluation, Tier1JsonReport,
};
pub use stats::{
    AurocResult, WilsonInterval, compute_binary_auroc, exact_binomial_upper_tail_p,
    exact_mcnemar_one_sided_p, exact_mcnemar_regression_p, perm_105_log_likelihood_and_brier,
    wilson_ci_95,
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

/// Compute a sensible default per-general minimum appearance floor scaled to `games` for Random smoke.
pub const fn scaled_min_general_appearances(games: usize) -> Option<u32> {
    if games >= DEFAULT_SMOKE_GAMES {
        Some(DEFAULT_MIN_GENERAL_APPEARANCES)
    } else if games >= 100 {
        Some((games / 10) as u32)
    } else {
        None
    }
}

/// Compute the default per-general minimum appearance floor for a given `SimPolicy` and game count.
///
/// - `SimPolicy::Random`: preserves the strict 32-general coverage floor (`100` at 1,000 games,
///   `games / 10` at `>= 100` games).
/// - AI policies (`Heuristic`, `NoBeliefSearch`, `Ismcts`): enforces non-zero coverage (`>= 1`)
///   for all 32 generals when `games >= 100` without distorting rational role-aware drafting,
///   and disables the floor for small smoke runs (`games < 100`).
pub const fn default_min_general_appearances(policy: SimPolicy, games: usize) -> Option<u32> {
    match policy {
        SimPolicy::Random => scaled_min_general_appearances(games),
        SimPolicy::Heuristic(_) | SimPolicy::NoBeliefSearch(_) | SimPolicy::Ismcts(_) => {
            if games >= 100 { Some(1) } else { None }
        }
    }
}

/// Serialize compiled default `EvalWeights::default()` as a pretty-printed JSON template.
pub fn default_weights_json() -> Result<String, SmokeError> {
    serde_json::to_string_pretty(&EvalWeights::default()).map_err(|err| {
        SmokeError::WeightsParseFailed {
            reason: err.to_string(),
        }
    })
}

/// Parse an `EvalWeights` JSON string, inheriting `EvalWeights::default()` for any omitted fields.
pub fn parse_weights_json(json: &str) -> Result<EvalWeights, SmokeError> {
    serde_json::from_str::<EvalWeights>(json).map_err(|err| SmokeError::WeightsParseFailed {
        reason: err.to_string(),
    })
}

/// Load an `EvalWeights` JSON override file from disk, inheriting defaults for omitted fields.
pub fn load_weights_from_path(path: &Path) -> Result<EvalWeights, SmokeError> {
    let raw = std::fs::read_to_string(path).map_err(|err| SmokeError::WeightsIoFailed {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })?;
    parse_weights_json(&raw)
}

/// Action-selection policy used by all 8 seats in headless self-play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimPolicy {
    /// Uniform random legal action sampled from `sgs_core::legal_actions`.
    #[default]
    Random,
    /// Eight zero-cheating stateful `sgs_ai::AiSeat` instances running `AiEngineMode::HeuristicOnly`.
    Heuristic(AiPreset),
    /// Eight zero-cheating stateful `sgs_ai::AiSeat` instances running `AiEngineMode::NoBeliefSearch`
    /// (Root-Parallel SO-ISMCTS with uniform valid hidden `Role` sampling and neutral `HandNegEvidence`).
    NoBeliefSearch(AiPreset),
    /// Eight zero-cheating stateful `sgs_ai::AiSeat` instances running `AiEngineMode::FullSearch`
    /// (Root-Parallel Belief-Biased SO-ISMCTS with 105-dim Bayesian `Role` filter and `HandNegEvidence`).
    Ismcts(AiPreset),
}

impl SimPolicy {
    /// Return `(AiPreset, AiEngineMode)` for AI-driven policies, or `None` for `SimPolicy::Random`.
    #[inline]
    pub const fn ai_config(self) -> Option<(AiPreset, AiEngineMode)> {
        match self {
            Self::Random => None,
            Self::Heuristic(preset) => Some((preset, AiEngineMode::HeuristicOnly)),
            Self::NoBeliefSearch(preset) => Some((preset, AiEngineMode::NoBeliefSearch)),
            Self::Ismcts(preset) => Some((preset, AiEngineMode::FullSearch)),
        }
    }
}

/// Configuration for running a batch of fixed-seed headless self-play smoke / Tier 1 matches.
#[derive(Clone, Debug, PartialEq)]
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
    /// Optional `SearchBudget::FixedSimulations` override (defaults to `preset.default_simulations()`).
    pub sims_override: Option<u32>,
    /// Optional thread budget override: controls per-decision Root-Parallel worker threads when
    /// `games == 1`, or game-level concurrent workers (with 1 thread per AI decision to avoid
    /// oversubscription) when `games > 1`.
    pub threads: Option<usize>,
    /// Optional runtime `EvalWeights` override applied to all 8 AI seats.
    pub weights: Option<EvalWeights>,
    /// Optional directory where any match ending in `DrawByTurnLimit` saves its full `Replay` JSON.
    pub save_draws_dir: Option<PathBuf>,
    /// Optional `MatchConfig::turn_limit` override (`None` uses standard `TURN_LIMIT = 200`).
    pub turn_limit: Option<u16>,
    /// Enforce M5 Tier 1 ecology, 32-general (`> 0`), and Round-2-end hidden `Role` inference gates.
    pub enforce_tier1_gates: bool,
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
            sims_override: None,
            threads: None,
            weights: None,
            save_draws_dir: None,
            turn_limit: None,
            enforce_tier1_gates: false,
        }
    }
}

/// Full option bundle for running one headless self-play match.
#[derive(Clone, Debug, PartialEq)]
pub struct SingleGameOptions {
    pub seed: u64,
    pub policy: SimPolicy,
    pub checkpoint_interval: Option<u32>,
    pub max_actions: usize,
    pub sims_override: Option<u32>,
    pub worker_threads: Option<usize>,
    pub weights: Option<EvalWeights>,
    pub save_draws_dir: Option<PathBuf>,
    pub turn_limit: Option<u16>,
}

impl Default for SingleGameOptions {
    fn default() -> Self {
        Self {
            seed: DEFAULT_SMOKE_BASE_SEED,
            policy: SimPolicy::Random,
            checkpoint_interval: DEFAULT_CHECKPOINT_INTERVAL,
            max_actions: DEFAULT_MAX_ACTIONS_PER_GAME,
            sims_override: None,
            worker_threads: None,
            weights: None,
            save_draws_dir: None,
            turn_limit: None,
        }
    }
}

/// Configuration for a single `Seat`'s AI policy, compute budget, and optional `EvalWeights`.
#[derive(Clone, Debug, PartialEq)]
pub struct SeatAgentConfig {
    pub policy: SimPolicy,
    pub sims_override: Option<u32>,
    pub weights: Option<EvalWeights>,
}

/// Full option bundle for running one mixed-seat headless AI match where each of the 8 `Seat`s
/// may bind an independent AI policy (`Heuristic`, `NoBeliefSearch`, or `Ismcts`), simulation
/// budget, and `EvalWeights`.
#[derive(Clone, Debug, PartialEq)]
pub struct MixedGameOptions {
    pub seed: u64,
    pub seat_configs: [SeatAgentConfig; SEAT_COUNT as usize],
    pub checkpoint_interval: Option<u32>,
    pub max_actions: usize,
    pub worker_threads: Option<usize>,
    pub save_draws_dir: Option<PathBuf>,
    pub draw_replay_tag: Option<String>,
    pub turn_limit: Option<u16>,
}

/// Configuration for benchmarking single-step Root-Parallel SO-ISMCTS throughput on a real
/// mid-game `PlayPhase` decision reached deterministically from `seed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SingleStepBenchConfig {
    pub seed: u64,
    pub policy: SimPolicy,
    pub sims: u32,
    pub warmup_sims: u32,
    pub threads: Option<usize>,
    pub min_turn: u16,
}

impl Default for SingleStepBenchConfig {
    fn default() -> Self {
        Self {
            seed: DEFAULT_SMOKE_BASE_SEED,
            policy: SimPolicy::Ismcts(AiPreset::Standard),
            sims: 4_096,
            warmup_sims: 128,
            threads: None,
            min_turn: 4,
        }
    }
}

/// Measured throughput result for one deterministic single-step search benchmark.
#[derive(Clone, Debug, PartialEq)]
pub struct SingleStepBenchReport {
    pub seed: u64,
    pub policy: SimPolicy,
    pub turn_count: u16,
    pub seat: Seat,
    pub root_candidates: usize,
    pub sims: u32,
    pub worker_threads: usize,
    pub elapsed: Duration,
    pub sims_per_sec: f64,
    pub chosen_action: Action,
}

impl SingleStepBenchReport {
    /// Evaluate whether measured throughput stably completes at least `min_sims` within the
    /// online `budget_ms` wall-clock cap (`ai_max_think_ms`).
    pub fn evaluate_latency_bridge(&self, budget_ms: u64, min_sims: u32) -> BenchLatencyBridge {
        report::evaluate_bench_latency_bridge(self, budget_ms, min_sims)
    }

    /// Enforce the online latency-bridge assertion, returning `Err(SmokeError::BenchLatencyBridgeFailed)`
    /// if projected simulations within `budget_ms` fall below `min_sims`.
    pub fn validate_latency_bridge(
        &self,
        budget_ms: u64,
        min_sims: u32,
    ) -> Result<BenchLatencyBridge, SmokeError> {
        let bridge = self.evaluate_latency_bridge(budget_ms, min_sims);
        if !bridge.passed {
            return Err(SmokeError::BenchLatencyBridgeFailed {
                budget_ms,
                min_sims,
                projected_sims: bridge.projected_sims_in_budget,
                sims_per_sec: self.sims_per_sec,
            });
        }
        Ok(bridge)
    }

    /// Build a structured serializable JSON report for this benchmark measurement.
    pub fn to_json_report(&self, latency_bridge: Option<BenchLatencyBridge>) -> BenchJsonReport {
        report::build_bench_json_report(self, latency_bridge)
    }

    /// Render a Markdown report for this benchmark measurement and optional latency-bridge gate.
    pub fn format_markdown(&self, latency_bridge: Option<&BenchLatencyBridge>) -> String {
        report::format_bench_markdown(self, latency_bridge)
    }
}

/// Summary metrics for one completed and replay-verified match.
#[derive(Clone, Debug, PartialEq)]
pub struct GameSummary {
    pub seed: u64,
    pub result: MatchResult,
    pub turns: u16,
    pub actions: usize,
    pub final_state_hash: u64,
    pub replay_bytes: usize,
    pub generals: [GeneralId; SEAT_COUNT as usize],
    pub roles: [Role; SEAT_COUNT as usize],
    /// Round-2-end hidden `Role` inference sample captured at the first `RoundStarted { round: 3 }`,
    /// or `None` for `SimPolicy::Random` / matches that ended before Round 3.
    pub round2_belief: Option<Round2MatchBeliefSample>,
    /// Path of the saved `Replay` JSON archive if this match hit `DrawByTurnLimit` with `--save-draws`.
    pub saved_draw_replay: Option<PathBuf>,
    /// Per-match forensic diagnostics (kills by role pair, Renegade 1v1 entry, Kingmaking, early finish).
    pub diagnostics: MatchDiagnostics,
}

/// Aggregate report across a batch of smoke / Tier 1 matches.
#[derive(Clone, Debug, PartialEq)]
pub struct SmokeReport {
    pub games_run: usize,
    pub total_actions: usize,
    pub lord_loyalist_wins: usize,
    pub rebel_wins: usize,
    pub renegade_wins: usize,
    pub draws_by_turn_limit: usize,
    pub replays_verified: usize,
    pub general_appearances: [u32; GENERAL_COUNT],
    pub general_wins: [u32; GENERAL_COUNT],
    pub round2_belief: Option<Round2BeliefReport>,
    pub saved_draw_replays: Vec<PathBuf>,
    pub diagnostics: SmokeDiagnostics,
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

    /// Return `DrawByTurnLimit` percentage (`0.0..=100.0`) over total completed matches.
    pub fn draw_rate_pct(&self) -> f64 {
        if self.games_run == 0 {
            0.0
        } else {
            (self.draws_by_turn_limit as f64) * 100.0 / (self.games_run as f64)
        }
    }

    /// Return three-`Faction` win rates and `DrawByTurnLimit` rate over total completed matches
    /// (including draws).
    pub fn faction_win_rates(&self) -> FactionWinRates {
        report::compute_faction_win_rates(self)
    }

    /// Return two-sided 95% Wilson score confidence intervals for three-`Faction` win rates and draw rate.
    pub fn faction_win_rate_cis(&self) -> FactionWinRateCis {
        report::compute_faction_win_rate_cis(self)
    }

    /// Render a text forensic summary (role-pair kill matrix, Renegade 1v1 entry/conversion, early finishes).
    pub fn format_diagnostics_text(&self) -> String {
        report::format_diagnostics_text(&self.diagnostics)
    }

    /// Render a Markdown forensic diagnostics section.
    pub fn format_diagnostics_markdown(&self) -> String {
        report::format_diagnostics_markdown(&self.diagnostics)
    }

    /// Return per-`General` appearance, pick-rate, win-count, and win-rate diagnostics for all 32 generals.
    pub fn general_diagnostics(&self) -> Vec<GeneralDiagnostic> {
        report::compute_general_diagnostics(self)
    }

    /// Evaluate all M5 Tier 1 ecology, 32-`General`, and Round-2-end hidden `Role` inference gates.
    pub fn evaluate_tier1_gates(&self, policy: SimPolicy) -> Tier1GateEvaluation {
        report::evaluate_tier1_gates(self, policy)
    }

    /// Build a structured serializable Tier 1 JSON report.
    pub fn to_json_report(&self, policy: SimPolicy, sims_override: Option<u32>) -> Tier1JsonReport {
        report::build_json_report(self, policy, sims_override)
    }

    /// Format a Markdown diagnostic table of pick rates and win rates across all 32 generals.
    pub fn format_general_table(&self) -> String {
        report::format_general_table(self)
    }

    /// Render a full Markdown Tier 1 evaluation report (three-faction win rates with 95% Wilson CIs,
    /// Round-2-end belief inference, M5 gate checklist, and 32-general diagnostic table).
    pub fn format_markdown(&self, policy: SimPolicy, sims_override: Option<u32>) -> String {
        report::format_markdown(self, policy, sims_override, false)
    }

    /// Render a full Markdown Tier 1 evaluation report with optional match-forensics diagnostics section.
    pub fn format_markdown_with_diagnostics(
        &self,
        policy: SimPolicy,
        sims_override: Option<u32>,
        include_diagnostics: bool,
    ) -> String {
        report::format_markdown(self, policy, sims_override, include_diagnostics)
    }

    /// Enforce configured DoD assertions (100% replay verification, 32-general appearance floor,
    /// strict `< max_draw_rate_percent%` draw-rate cap, and optional M5 Tier 1 ecology/belief gates).
    pub fn validate_gates(&self, config: &SmokeConfig) -> Result<(), SmokeError> {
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
        if config.enforce_tier1_gates {
            let eval = self.evaluate_tier1_gates(config.policy);
            if !eval.all_passed {
                return Err(SmokeError::Tier1GateFailed {
                    failures: eval.failure_messages(),
                });
            }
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
    BenchSetupFailed {
        seed: u64,
        reason: &'static str,
    },
    WeightsIoFailed {
        path: PathBuf,
        reason: String,
    },
    WeightsParseFailed {
        reason: String,
    },
    DrawReplayWriteFailed {
        seed: u64,
        path: PathBuf,
        reason: String,
    },
    InvalidTurnLimit {
        turn_limit: u16,
    },
    Tier1GateFailed {
        failures: Vec<String>,
    },
    InvalidMatchupConfig {
        reason: String,
    },
    MirrorDraftMismatch {
        seed: u64,
        faction: TargetFaction,
        game_a_generals: [GeneralId; SEAT_COUNT as usize],
        game_b_generals: [GeneralId; SEAT_COUNT as usize],
    },
    Tier2GateFailed {
        mode: Tier2GateMode,
        failures: Vec<String>,
    },
    BenchLatencyBridgeFailed {
        budget_ms: u64,
        min_sims: u32,
        projected_sims: f64,
        sims_per_sec: f64,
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
            Self::BenchSetupFailed { seed, reason } => {
                write!(
                    f,
                    "seed={seed}: single-step benchmark setup failed: {reason}"
                )
            }
            Self::WeightsIoFailed { path, reason } => {
                write!(
                    f,
                    "failed to read EvalWeights JSON at {}: {reason}",
                    path.display()
                )
            }
            Self::WeightsParseFailed { reason } => {
                write!(f, "failed to parse/serialize EvalWeights JSON: {reason}")
            }
            Self::DrawReplayWriteFailed { seed, path, reason } => write!(
                f,
                "seed={seed}: failed to save DrawByTurnLimit replay to {}: {reason}",
                path.display()
            ),
            Self::InvalidTurnLimit { turn_limit } => {
                write!(f, "invalid turn_limit={turn_limit} (must be >= 1)")
            }
            Self::Tier1GateFailed { failures } => {
                write!(f, "M5 Tier 1 gate failed: {}", failures.join("; "))
            }
            Self::InvalidMatchupConfig { reason } => {
                write!(f, "invalid matchup configuration: {reason}")
            }
            Self::MirrorDraftMismatch {
                seed,
                faction,
                game_a_generals,
                game_b_generals,
            } => write!(
                f,
                "seed={seed} faction={}: mirror draft mismatch (A=[{}] vs B=[{}])",
                faction.label(),
                matchup::format_generals_short(game_a_generals),
                matchup::format_generals_short(game_b_generals),
            ),
            Self::Tier2GateFailed { mode, failures } => write!(
                f,
                "M5 Tier 2 gate ({}) failed: {}",
                mode.label(),
                failures.join("; ")
            ),
            Self::BenchLatencyBridgeFailed {
                budget_ms,
                min_sims,
                projected_sims,
                sims_per_sec,
            } => write!(
                f,
                "online latency-bridge assertion failed: measured {sims_per_sec:.1} sims/sec projects {projected_sims:.1} sims in {budget_ms} ms (required >= {min_sims})"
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

/// Run a single complete 8-player 32-general Junzheng match under `policy` using preset defaults.
pub fn run_single_game(
    seed: u64,
    policy: SimPolicy,
    checkpoint_interval: Option<u32>,
    max_actions: usize,
) -> Result<GameSummary, SmokeError> {
    run_single_game_with_options(seed, policy, checkpoint_interval, max_actions, None, None)
}

/// Run a single complete 8-player 32-general Junzheng match under `policy` with explicit
/// `FixedSimulations` and per-decision Root-Parallel worker thread overrides.
pub fn run_single_game_with_options(
    seed: u64,
    policy: SimPolicy,
    checkpoint_interval: Option<u32>,
    max_actions: usize,
    sims_override: Option<u32>,
    worker_threads: Option<usize>,
) -> Result<GameSummary, SmokeError> {
    run_single_game_detailed(&SingleGameOptions {
        seed,
        policy,
        checkpoint_interval,
        max_actions,
        sims_override,
        worker_threads,
        weights: None,
        save_draws_dir: None,
        turn_limit: None,
    })
}

/// Run a single complete 8-player 32-general Junzheng match where each `Seat` uses its own
/// independent AI policy (`Heuristic`, `NoBeliefSearch`, or `Ismcts`), simulation budget, and
/// optional `EvalWeights`.
///
/// Preserves strict zero-cheating isolation across mixed seats: each `AiSeat` observes only its
/// own `ViewerScope::Seat(seat)` emit-time `ViewEvent`s, `PlayerView`, and opaque
/// `SeatDeterminizer`, while enforcing per-step invariants, `verify_zero_leakage_with_events`,
/// `validate_action`, and 100% bit-exact JSON `Replay` round-trip verification.
pub fn run_mixed_game_detailed(options: &MixedGameOptions) -> Result<GameSummary, SmokeError> {
    let mut seat_ai_cfgs: [(AiPreset, AiEngineMode, u32); SEAT_COUNT as usize] =
        [(AiPreset::Standard, AiEngineMode::FullSearch, 0); SEAT_COUNT as usize];
    for s in 0..usize::from(SEAT_COUNT) {
        let Some((preset, engine_mode)) = options.seat_configs[s].policy.ai_config() else {
            return Err(SmokeError::InvalidMatchupConfig {
                reason: format!(
                    "seat {s} uses {:?}; mixed-seat AI matches require Heuristic, NoBeliefSearch, or Ismcts",
                    options.seat_configs[s].policy
                ),
            });
        };
        let sims = options.seat_configs[s]
            .sims_override
            .unwrap_or_else(|| preset.default_simulations());
        seat_ai_cfgs[s] = (preset, engine_mode, sims);
    }

    let seed = options.seed;
    let turn_limit = options.turn_limit.unwrap_or(TURN_LIMIT);
    if turn_limit == 0 {
        return Err(SmokeError::InvalidTurnLimit { turn_limit });
    }
    let config = MatchConfig {
        seat_count: SEAT_COUNT,
        turn_limit,
    };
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

    let mut recorder = ReplayRecorder::new(config, seed, options.checkpoint_interval);
    let mut action_rng = ChaCha8Rng::seed_from_u64(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut rec_sink = RecordingSink::new();
    let mut ai_seats: [AiSeat; SEAT_COUNT as usize] = core::array::from_fn(|s| {
        let (preset, engine_mode, _) = seat_ai_cfgs[s];
        let seat_ai = match options.seat_configs[s].weights.as_ref() {
            Some(w) => AiSeat::with_weights(Seat(s as u8), preset, w.clone()),
            None => AiSeat::new(Seat(s as u8), preset),
        };
        seat_ai
            .with_engine_mode(engine_mode)
            .with_worker_threads(options.worker_threads)
    });
    let mut round2_belief: Option<Round2MatchBeliefSample> = None;
    let mut diag_tracker = DiagnosticsTracker::new(&state);
    let mut step = 0usize;

    let result = loop {
        match step_until_decision(&mut state, &mut rec_sink) {
            StepOutcome::NeedDecision(prompt) => {
                if step >= options.max_actions {
                    return Err(SmokeError::ActionLimitExceeded {
                        seed,
                        max_actions: options.max_actions,
                    });
                }

                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                audit_and_observe_events(
                    &state,
                    &mut rec_sink,
                    &mut ai_seats,
                    Some(&mut round2_belief),
                    Some(&mut diag_tracker),
                    seed,
                    step,
                )?;

                let seat_idx = prompt.seat.index();
                let view = project_view(&state, ViewerScope::Seat(prompt.seat));
                let determinizer = SeatDeterminizer::from_state(&state, prompt.seat);
                let sims = seat_ai_cfgs[seat_idx].2;
                let budget = SearchBudget::FixedSimulations(sims);
                let step_seed = action_rng.next_u64();
                let action =
                    ai_seats[seat_idx].decide(&view, Some(determinizer), budget, step_seed);

                validate_action(&state, &prompt, &action).map_err(|error| {
                    SmokeError::ValidationRejected {
                        seed,
                        step,
                        action: Box::new(action.clone()),
                        error,
                    }
                })?;

                apply_action(&mut state, action.clone(), &mut rec_sink).map_err(|error| {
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
                audit_and_observe_events(
                    &state,
                    &mut rec_sink,
                    &mut ai_seats,
                    Some(&mut round2_belief),
                    Some(&mut diag_tracker),
                    seed,
                    step,
                )?;
                recorder.record_action(&prompt, &action, &state);
            }
            StepOutcome::Finished(result) => {
                state
                    .verify_invariants()
                    .map_err(|error| SmokeError::InvariantViolation { seed, step, error })?;
                audit_and_observe_events(
                    &state,
                    &mut rec_sink,
                    &mut ai_seats,
                    Some(&mut round2_belief),
                    Some(&mut diag_tracker),
                    seed,
                    step,
                )?;
                break result;
            }
        }
    };

    finalize_game_summary(FinalizeGameInput {
        state: &state,
        recorder,
        seed,
        step,
        result,
        round2_belief,
        diagnostics: diag_tracker.finish(),
        draw_save: options
            .save_draws_dir
            .as_deref()
            .map(|dir| (dir, options.draw_replay_tag.as_deref())),
    })
}

#[inline]
const fn diag_role_index(role: Role) -> usize {
    match role {
        Role::Lord => 0,
        Role::Loyalist => 1,
        Role::Rebel => 2,
        Role::Renegade => 3,
    }
}

struct DiagnosticsTracker {
    roles: [Role; SEAT_COUNT as usize],
    alive: [bool; SEAT_COUNT as usize],
    saw_round3: bool,
    diag: MatchDiagnostics,
}

impl DiagnosticsTracker {
    fn new(state: &GameState) -> Self {
        Self {
            roles: core::array::from_fn(|s| state.players[s].role),
            alive: [true; SEAT_COUNT as usize],
            saw_round3: false,
            diag: MatchDiagnostics::default(),
        }
    }

    fn observe_events(&mut self, events: &[GameEvent]) {
        for ev in events {
            match *ev {
                GameEvent::RoundStarted { round } if round >= 3 => {
                    self.saw_round3 = true;
                }
                GameEvent::PlayerDied { seat, killer, role } => {
                    let v_idx = diag_role_index(role);
                    let k_idx = killer
                        .map(|ks| diag_role_index(self.roles[ks.index()]))
                        .unwrap_or(4);
                    self.diag.kills_by_role_pair[k_idx][v_idx] += 1;
                    self.alive[seat.index()] = false;

                    let mut alive_total = 0usize;
                    let mut alive_rebels = 0usize;
                    let mut alive_loyalists = 0usize;
                    let mut alive_renegade = false;
                    for s in 0..usize::from(SEAT_COUNT) {
                        if self.alive[s] {
                            alive_total += 1;
                            match self.roles[s] {
                                Role::Rebel => alive_rebels += 1,
                                Role::Loyalist => alive_loyalists += 1,
                                Role::Renegade => alive_renegade = true,
                                Role::Lord => {}
                            }
                        }
                    }

                    if role == Role::Renegade && alive_rebels > 0 {
                        self.diag.renegade_killed_while_rebels_alive = true;
                        if matches!(k_idx, 0 | 1) {
                            self.diag.renegade_killed_by_lord_team_while_rebels_alive = true;
                        }
                    }
                    if role == Role::Lord && k_idx == 3 && (alive_rebels > 0 || alive_loyalists > 0)
                    {
                        self.diag.renegade_kingmade_lord = true;
                    }
                    if alive_total == 2 && self.alive[Seat::LORD.index()] && alive_renegade {
                        self.diag.entered_renegade_1v1 = true;
                    }
                }
                _ => {}
            }
        }
    }

    fn finish(mut self) -> MatchDiagnostics {
        self.diag.early_finish_before_round3 = !self.saw_round3;
        self.diag
    }
}

struct FinalizeGameInput<'a> {
    state: &'a GameState,
    recorder: ReplayRecorder,
    seed: u64,
    step: usize,
    result: MatchResult,
    round2_belief: Option<Round2MatchBeliefSample>,
    diagnostics: MatchDiagnostics,
    draw_save: Option<(&'a Path, Option<&'a str>)>,
}

fn finalize_game_summary(input: FinalizeGameInput<'_>) -> Result<GameSummary, SmokeError> {
    let FinalizeGameInput {
        state,
        recorder,
        seed,
        step,
        result,
        round2_belief,
        diagnostics,
        draw_save,
    } = input;
    let final_state_hash = state.state_hash();
    let turns = state.turn_count;
    let generals = core::array::from_fn(|s| state.players[s].general);
    let roles = core::array::from_fn(|s| state.players[s].role);
    let replay = recorder.finish(state, result);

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

    let saved_draw_replay = if result == MatchResult::DrawByTurnLimit {
        if let Some((dir, draw_replay_tag)) = draw_save {
            std::fs::create_dir_all(dir).map_err(|err| SmokeError::DrawReplayWriteFailed {
                seed,
                path: dir.to_path_buf(),
                reason: err.to_string(),
            })?;
            let filename = match draw_replay_tag {
                Some(tag) if !tag.is_empty() => format!("draw_seed_{seed}_{tag}.json"),
                _ => format!("draw_seed_{seed}.json"),
            };
            let path = dir.join(filename);
            std::fs::write(&path, &json).map_err(|err| SmokeError::DrawReplayWriteFailed {
                seed,
                path: path.clone(),
                reason: err.to_string(),
            })?;
            Some(path)
        } else {
            None
        }
    } else {
        None
    };

    Ok(GameSummary {
        seed,
        result,
        turns,
        actions: step,
        final_state_hash,
        replay_bytes,
        generals,
        roles,
        round2_belief,
        saved_draw_replay,
        diagnostics,
    })
}

/// Run a single complete 8-player 32-general Junzheng match with full M5 options (runtime
/// `EvalWeights` override, Round-2-end belief snapshot capture, and optional `DrawByTurnLimit`
/// `Replay` JSON archival).
///
/// In AI-driven modes (`Heuristic`, `NoBeliefSearch`, `Ismcts`), eight stateful `AiSeat`
/// instances each receive ONLY their own `ViewerScope::Seat(seat)` emit-time `ViewEvent`s,
/// `PlayerView`, opaque `SeatDeterminizer`, and wall-clock-independent
/// `SearchBudget::FixedSimulations` (zero access to `&GameState`), and emitted `GameEvent`s are
/// audited via `verify_zero_leakage_with_events`.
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
pub fn run_single_game_detailed(options: &SingleGameOptions) -> Result<GameSummary, SmokeError> {
    if options.policy.ai_config().is_some() {
        let seat_cfg = SeatAgentConfig {
            policy: options.policy,
            sims_override: options.sims_override,
            weights: options.weights.clone(),
        };
        return run_mixed_game_detailed(&MixedGameOptions {
            seed: options.seed,
            seat_configs: core::array::from_fn(|_| seat_cfg.clone()),
            checkpoint_interval: options.checkpoint_interval,
            max_actions: options.max_actions,
            worker_threads: options.worker_threads,
            save_draws_dir: options.save_draws_dir.clone(),
            draw_replay_tag: None,
            turn_limit: options.turn_limit,
        });
    }

    let seed = options.seed;
    let turn_limit = options.turn_limit.unwrap_or(TURN_LIMIT);
    if turn_limit == 0 {
        return Err(SmokeError::InvalidTurnLimit { turn_limit });
    }
    let config = MatchConfig {
        seat_count: SEAT_COUNT,
        turn_limit,
    };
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

    let mut recorder = ReplayRecorder::new(config, seed, options.checkpoint_interval);
    let mut action_rng = ChaCha8Rng::seed_from_u64(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut noop_sink = NoopSink;
    let mut legal = Vec::with_capacity(64);
    let mut step = 0usize;

    let result = loop {
        match step_until_decision(&mut state, &mut noop_sink) {
            StepOutcome::NeedDecision(prompt) => {
                if step >= options.max_actions {
                    return Err(SmokeError::ActionLimitExceeded {
                        seed,
                        max_actions: options.max_actions,
                    });
                }

                // Verify invariants & zero-leakage while the active Prompt is live.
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

                validate_action(&state, &prompt, &action).map_err(|error| {
                    SmokeError::ValidationRejected {
                        seed,
                        step,
                        action: Box::new(action.clone()),
                        error,
                    }
                })?;

                apply_action(&mut state, action.clone(), &mut noop_sink).map_err(|error| {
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

    finalize_game_summary(FinalizeGameInput {
        state: &state,
        recorder,
        seed,
        step,
        result,
        round2_belief: None,
        diagnostics: MatchDiagnostics {
            early_finish_before_round3: state.round < 3,
            ..MatchDiagnostics::default()
        },
        draw_save: options.save_draws_dir.as_deref().map(|dir| (dir, None)),
    })
}

/// Deterministically advance an 8-player match via `HeuristicOnly` until a rich mid-game
/// `PlayPhase` decision is reached, then measure single-step Root-Parallel SO-ISMCTS throughput
/// (`sims/sec`) under `SearchBudget::FixedSimulations(config.sims)`.
pub fn run_single_step_bench(
    config: SingleStepBenchConfig,
) -> Result<SingleStepBenchReport, SmokeError> {
    run_single_step_bench_with_weights(config, None)
}

/// Same as [`run_single_step_bench`], with optional runtime `EvalWeights` override.
pub fn run_single_step_bench_with_weights(
    config: SingleStepBenchConfig,
    weights: Option<&EvalWeights>,
) -> Result<SingleStepBenchReport, SmokeError> {
    let Some((preset, engine_mode)) = config.policy.ai_config() else {
        return Err(SmokeError::BenchSetupFailed {
            seed: config.seed,
            reason: "single-step search benchmark requires an AI policy (ismcts or no-belief)",
        });
    };
    if engine_mode == AiEngineMode::HeuristicOnly || config.sims == 0 {
        return Err(SmokeError::BenchSetupFailed {
            seed: config.seed,
            reason: "single-step search benchmark requires sims > 0 and ismcts/no-belief policy",
        });
    }

    let match_config = MatchConfig::standard_eight_player();
    let mut state = GameState::new_match(match_config, config.seed);
    let mut action_rng = ChaCha8Rng::seed_from_u64(config.seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut rec_sink = RecordingSink::new();
    let mut ai_seats: [AiSeat; SEAT_COUNT as usize] = core::array::from_fn(|s| {
        let seat_ai = match weights {
            Some(w) => AiSeat::with_weights(Seat(s as u8), preset, w.clone()),
            None => AiSeat::new(Seat(s as u8), preset),
        };
        seat_ai.with_engine_mode(AiEngineMode::HeuristicOnly)
    });
    let mut step = 0usize;

    loop {
        match step_until_decision(&mut state, &mut rec_sink) {
            StepOutcome::NeedDecision(prompt) => {
                audit_and_observe_events(
                    &state,
                    &mut rec_sink,
                    &mut ai_seats,
                    None,
                    None,
                    config.seed,
                    step,
                )?;
                let view = project_view(&state, ViewerScope::Seat(prompt.seat));
                let determinizer = SeatDeterminizer::from_state(&state, prompt.seat);
                let step_seed = action_rng.next_u64();

                if matches!(prompt.kind, PromptKind::PlayPhase { .. })
                    && state.turn_count >= config.min_turn
                {
                    let seat_ai = &mut ai_seats[prompt.seat.index()];
                    let budget = SearchBudget::FixedSimulations(config.sims);
                    let root_candidates = seat_ai.top_k_candidates(&view, budget, step_seed).len();
                    let min_candidates = if state.turn_count >= config.min_turn.saturating_add(6) {
                        2
                    } else {
                        4
                    };
                    if root_candidates >= min_candidates {
                        seat_ai.set_engine_mode(engine_mode);
                        seat_ai.set_worker_threads(config.threads);
                        let worker_threads = seat_ai.effective_worker_threads_for(budget);

                        if config.warmup_sims > 0 {
                            let _ = seat_ai.decide(
                                &view,
                                Some(determinizer),
                                SearchBudget::FixedSimulations(config.warmup_sims),
                                step_seed ^ 0x5741_524D_0000_0001,
                            );
                        }

                        let started = Instant::now();
                        let chosen_action =
                            seat_ai.decide(&view, Some(determinizer), budget, step_seed);
                        let elapsed = started.elapsed();

                        validate_action(&state, &prompt, &chosen_action).map_err(|error| {
                            SmokeError::ValidationRejected {
                                seed: config.seed,
                                step,
                                action: Box::new(chosen_action.clone()),
                                error,
                            }
                        })?;

                        let secs = elapsed.as_secs_f64().max(1e-9);
                        return Ok(SingleStepBenchReport {
                            seed: config.seed,
                            policy: config.policy,
                            turn_count: state.turn_count,
                            seat: prompt.seat,
                            root_candidates,
                            sims: config.sims,
                            worker_threads,
                            elapsed,
                            sims_per_sec: f64::from(config.sims) / secs,
                            chosen_action,
                        });
                    }
                }

                let action = ai_seats[prompt.seat.index()].decide(
                    &view,
                    Some(determinizer),
                    SearchBudget::FixedSimulations(0),
                    step_seed,
                );
                apply_action(&mut state, action.clone(), &mut rec_sink).map_err(|error| {
                    SmokeError::ActionRejected {
                        seed: config.seed,
                        step,
                        action: Box::new(action),
                        error,
                    }
                })?;
                step += 1;
                audit_and_observe_events(
                    &state,
                    &mut rec_sink,
                    &mut ai_seats,
                    None,
                    None,
                    config.seed,
                    step,
                )?;
            }
            StepOutcome::Finished(_) => {
                return Err(SmokeError::BenchSetupFailed {
                    seed: config.seed,
                    reason: "match finished before reaching a multi-candidate mid-game PlayPhase",
                });
            }
        }
    }
}

fn observe_event_slice(
    state: &GameState,
    events: &[GameEvent],
    ai_seats: &mut [AiSeat; SEAT_COUNT as usize],
) {
    if events.is_empty() {
        return;
    }
    for s in 0..SEAT_COUNT {
        let projected = project_events(state, ViewerScope::Seat(Seat(s)), events);
        let seat_ai = &mut ai_seats[usize::from(s)];
        for ev in &projected {
            seat_ai.observe(ev);
        }
    }
}

fn capture_round2_snapshot(
    state: &GameState,
    ai_seats: &[AiSeat; SEAT_COUNT as usize],
) -> Round2MatchBeliefSample {
    let true_roles: [Role; SEAT_COUNT as usize] = core::array::from_fn(|s| state.players[s].role);
    let shadow = ai_seats[Seat::LORD.index()].board_shadow();
    let alive: [bool; SEAT_COUNT as usize] = core::array::from_fn(|s| shadow.seats()[s].alive);
    let revealed: [Option<Role>; SEAT_COUNT as usize] =
        core::array::from_fn(|s| shadow.seats()[s].revealed_role);
    let seat_public_beliefs: [[f64; ROLE_PERM_COUNT]; SEAT_COUNT as usize] =
        core::array::from_fn(|s| *ai_seats[s].public_belief());
    let seat_marginals: [[[f64; 4]; SEAT_COUNT as usize]; SEAT_COUNT as usize] =
        core::array::from_fn(|s| ai_seats[s].role_marginals(true_roles[s]));

    evaluate_round2_snapshot(&Round2MatchBeliefInput {
        true_roles,
        alive,
        revealed,
        seat_public_beliefs,
        seat_marginals,
    })
}

fn audit_and_observe_events(
    state: &GameState,
    rec_sink: &mut RecordingSink,
    ai_seats: &mut [AiSeat; SEAT_COUNT as usize],
    round2_slot: Option<&mut Option<Round2MatchBeliefSample>>,
    diag_tracker: Option<&mut DiagnosticsTracker>,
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
        if let Some(tracker) = diag_tracker {
            tracker.observe_events(raw);
        }
        // Split observation cleanly at the first `RoundStarted { round: 3 }` so the Round-2-end
        // snapshot sees every Round 1-2 event and zero Round 3 events.
        if let Some(slot) = round2_slot
            && slot.is_none()
            && let Some(r3_idx) = raw
                .iter()
                .position(|ev| matches!(ev, GameEvent::RoundStarted { round: 3 }))
        {
            observe_event_slice(state, &raw[..=r3_idx], ai_seats);
            *slot = Some(capture_round2_snapshot(state, ai_seats));
            observe_event_slice(state, &raw[r3_idx + 1..], ai_seats);
        } else {
            observe_event_slice(state, raw, ai_seats);
        }
    }
    rec_sink.clear();
    Ok(())
}

#[inline]
const fn seat_won_match(result: MatchResult, role: Role) -> bool {
    TargetFaction::from_role(role).won_match(result)
}

/// Run a deterministic batch of fixed-seed headless self-play smoke / Tier 1 matches.
///
/// Games are executed concurrently across available CPU threads while preserving
/// exact deterministic seed ordering in `SmokeReport::summaries`. Enforces configured
/// DoD assertions (`min_general_appearances`, `< max_draw_rate_percent%`, 100% replay,
/// and optional M5 Tier 1 ecology & Round-2-end hidden `Role` inference gates).
pub fn run_smoke_suite(config: SmokeConfig) -> Result<SmokeReport, SmokeError> {
    if let Some(dir) = config.save_draws_dir.as_deref() {
        std::fs::create_dir_all(dir).map_err(|err| SmokeError::DrawReplayWriteFailed {
            seed: config.base_seed,
            path: dir.to_path_buf(),
            reason: err.to_string(),
        })?;
    }

    let requested_threads = config.threads.map(|t| t.max(1));
    let workers = if config.games <= 1 {
        1
    } else {
        requested_threads
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(1)
            })
            .min(config.games)
            .max(1)
    };
    // When running a single game (`games == 1`), pass `--threads` directly to per-decision
    // Root Parallelization. When running multiple games concurrently, pin each AI decision to
    // 1 worker thread so game-level parallelism never oversubscribes CPU cores.
    let per_seat_threads = if config.games <= 1 {
        requested_threads
    } else {
        Some(1)
    };

    let results: Vec<Result<GameSummary, SmokeError>> = if workers <= 1 || config.games <= 1 {
        (0..config.games)
            .map(|i| {
                let seed = config.base_seed.wrapping_add(i as u64);
                run_single_game_detailed(&SingleGameOptions {
                    seed,
                    policy: config.policy,
                    checkpoint_interval: config.checkpoint_interval,
                    max_actions: config.max_actions_per_game,
                    sims_override: config.sims_override,
                    worker_threads: per_seat_threads,
                    weights: config.weights.clone(),
                    save_draws_dir: config.save_draws_dir.clone(),
                    turn_limit: config.turn_limit,
                })
            })
            .collect()
    } else {
        let chunk_size = config.games.div_ceil(workers);
        let cfg_ref = &config;
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for w in 0..workers {
                let start = w * chunk_size;
                let end = (start + chunk_size).min(cfg_ref.games);
                if start >= end {
                    break;
                }
                handles.push(scope.spawn(move || {
                    let mut local = Vec::with_capacity(end - start);
                    for i in start..end {
                        let seed = cfg_ref.base_seed.wrapping_add(i as u64);
                        local.push(run_single_game_detailed(&SingleGameOptions {
                            seed,
                            policy: cfg_ref.policy,
                            checkpoint_interval: cfg_ref.checkpoint_interval,
                            max_actions: cfg_ref.max_actions_per_game,
                            sims_override: cfg_ref.sims_override,
                            worker_threads: per_seat_threads,
                            weights: cfg_ref.weights.clone(),
                            save_draws_dir: cfg_ref.save_draws_dir.clone(),
                            turn_limit: cfg_ref.turn_limit,
                        }));
                    }
                    local
                }));
            }
            let mut combined = Vec::with_capacity(cfg_ref.games);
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
        general_wins: [0u32; GENERAL_COUNT],
        round2_belief: None,
        saved_draw_replays: Vec::new(),
        diagnostics: SmokeDiagnostics::default(),
        summaries: Vec::with_capacity(config.games),
    };

    let mut per_match_beliefs = Vec::with_capacity(config.games);

    for res in results {
        let summary = res?;
        report.games_run += 1;
        report.total_actions += summary.actions;
        report.replays_verified += 1;
        report
            .diagnostics
            .record_match(summary.result, &summary.diagnostics);
        for s in 0..usize::from(SEAT_COUNT) {
            let gen_idx = summary.generals[s].index();
            report.general_appearances[gen_idx] += 1;
            if seat_won_match(summary.result, summary.roles[s]) {
                report.general_wins[gen_idx] += 1;
            }
        }
        match summary.result {
            MatchResult::LordLoyalistWin => report.lord_loyalist_wins += 1,
            MatchResult::RebelWin => report.rebel_wins += 1,
            MatchResult::RenegadeWin => report.renegade_wins += 1,
            MatchResult::DrawByTurnLimit => report.draws_by_turn_limit += 1,
        }
        if let Some(path) = &summary.saved_draw_replay {
            report.saved_draw_replays.push(path.clone());
        }
        per_match_beliefs.push(summary.round2_belief.clone());
        report.summaries.push(summary);
    }

    if config.policy.ai_config().is_some() {
        report.round2_belief = Some(aggregate_round2_beliefs(&per_match_beliefs));
    }

    report.validate_gates(&config)?;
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
            general_wins: [0; GENERAL_COUNT],
            round2_belief: None,
            saved_draw_replays: Vec::new(),
            diagnostics: SmokeDiagnostics::default(),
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
        assert!(ok_report.validate_gates(&cfg).is_ok());
        assert_eq!(ok_report.min_general_appearances(), (GeneralId(13), 100));

        // 50/1000 = 5.0% (NOT strictly < 5%) -> FAIL
        let high_draw = synthetic_report(1_000, 50, 100);
        assert!(matches!(
            high_draw.validate_gates(&cfg),
            Err(SmokeError::DrawRateExceeded {
                draws: 50,
                games: 1_000,
                max_draw_rate_percent: 5
            })
        ));

        // GeneralId(13) appearances == 99 (< 100) -> FAIL
        let low_cov = synthetic_report(1_000, 10, 99);
        assert!(matches!(
            low_cov.validate_gates(&cfg),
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
            bad_replay.validate_gates(&cfg),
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
            sims_override: None,
            threads: None,
            ..SmokeConfig::default()
        };
        let r1 = run_smoke_suite(cfg.clone()).expect("4-game deterministic smoke suite must pass");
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
