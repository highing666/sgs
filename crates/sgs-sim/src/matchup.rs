//! Controlled `3:4:1` seat-proportional faction-swap mirror matchup engine (M5 Tier 2).

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};
use sgs_ai::Faction;
use sgs_core::{GameState, GeneralId, MatchConfig, MatchResult, Role, SEAT_COUNT, TURN_LIMIT};

use crate::report::{GateCheck, format_gate_failures};
use crate::stats::{exact_mcnemar_one_sided_p, exact_mcnemar_regression_p};
use crate::{GameSummary, MixedGameOptions, SeatAgentConfig, SmokeError, run_mixed_game_detailed};

/// Default M5 Tier 2 mirror pair count (`400` pairs = `800` matches in `3:4:1` ratio).
pub const DEFAULT_MATCHUP_PAIRS: usize = 400;

/// Locked M5 Holdout seed start for Tier 1 1,000-game self-play (`2026_90_0000..=2026_90_0999`).
pub const M5_HOLDOUT_TIER1_SEED_START: u64 = 2_026_900_000;

/// Locked M5 Holdout seed start for Tier 2 vs `HeuristicOnly` (`2026_91_0000..=2026_91_0399`).
pub const M5_HOLDOUT_TIER2_HEURISTIC_SEED_START: u64 = 2_026_910_000;

/// Locked M5 Holdout seed start for Tier 2 vs `NoBeliefSearch` (`2026_92_0000..=2026_92_0399`).
pub const M5_HOLDOUT_TIER2_NO_BELIEF_SEED_START: u64 = 2_026_920_000;

/// M5 Tier 2 vs `HeuristicOnly` minimum pooled net win-rate lift (`+10.0%`).
pub const M5_TIER2_VS_HEURISTIC_MIN_POOLED_DELTA: f64 = 0.10;

/// M5 Tier 2 vs `HeuristicOnly` one-sided significance threshold (`p < 0.01`).
pub const M5_TIER2_VS_HEURISTIC_ALPHA: f64 = 0.01;

/// M5 Tier 2 vs `HeuristicOnly` `LordTeam` guardrail (`>= +8.0%`).
pub const M5_TIER2_VS_HEURISTIC_MIN_LORD_DELTA: f64 = 0.08;

/// M5 Tier 2 vs `HeuristicOnly` `Rebel` guardrail (`>= +8.0%`).
pub const M5_TIER2_VS_HEURISTIC_MIN_REBEL_DELTA: f64 = 0.08;

/// M5 Tier 2 vs `HeuristicOnly` `Renegade` guardrail (`>= 0.0%`).
pub const M5_TIER2_VS_HEURISTIC_MIN_RENEGADE_DELTA: f64 = 0.0;

/// M5 Tier 2 vs `NoBeliefSearch` required one-sided significance threshold (`p < 0.05`).
pub const M5_TIER2_VS_NO_BELIEF_ALPHA: f64 = 0.05;

/// M5 Tier 2 vs `NoBeliefSearch` stretch significance target (`p < 0.01`).
pub const M5_TIER2_VS_NO_BELIEF_TARGET_ALPHA: f64 = 0.01;

/// M5 Tier 2 per-faction regression significance threshold (`p_reg < 0.05` with `delta < 0`).
pub const M5_TIER2_REGRESSION_ALPHA: f64 = 0.05;

/// Target `Faction` swapped between Candidate and Baseline within a mirror pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TargetFaction {
    /// Lord + 2 Loyalists (3 seats vs 5 other seats).
    LordTeam,
    /// 4 Rebels (4 seats vs 4 other seats).
    Rebel,
    /// 1 Renegade (1 seat vs 7 other seats).
    Renegade,
}

impl TargetFaction {
    /// Map any [`Role`] onto its logical [`TargetFaction`] via `sgs_ai::Faction`.
    #[inline]
    pub const fn from_role(role: Role) -> Self {
        match Faction::from_role(role) {
            Faction::LordTeam => Self::LordTeam,
            Faction::Rebel => Self::Rebel,
            Faction::Renegade => Self::Renegade,
        }
    }

    /// Convert into `sgs_ai::Faction`.
    #[inline]
    pub const fn to_faction(self) -> Faction {
        match self {
            Self::LordTeam => Faction::LordTeam,
            Self::Rebel => Faction::Rebel,
            Self::Renegade => Faction::Renegade,
        }
    }

    /// Return the winning `TargetFaction` for `result`, or `None` for `DrawByTurnLimit`.
    #[inline]
    pub const fn winning_faction(result: MatchResult) -> Option<Self> {
        match result {
            MatchResult::LordLoyalistWin => Some(Self::LordTeam),
            MatchResult::RebelWin => Some(Self::Rebel),
            MatchResult::RenegadeWin => Some(Self::Renegade),
            MatchResult::DrawByTurnLimit => None,
        }
    }

    /// Return whether `role` belongs to this `Faction`.
    #[inline]
    pub const fn contains_role(self, role: Role) -> bool {
        self.to_faction().index() == Faction::from_role(role).index()
    }

    /// Return whether `result` is a win for this `Faction` (`DrawByTurnLimit` is ALWAYS `false`).
    #[inline]
    pub const fn won_match(self, result: MatchResult) -> bool {
        match Self::winning_faction(result) {
            Some(winner) => winner.to_faction().index() == self.to_faction().index(),
            None => false,
        }
    }

    /// Human-readable display label matching `GLOSSARY.md` (`Faction`).
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::LordTeam => "LordTeam",
            Self::Rebel => "Rebel",
            Self::Renegade => "Renegade",
        }
    }

    /// Lowercase ASCII slug for filenames (e.g. saved draw replay tags).
    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::LordTeam => "lord_team",
            Self::Rebel => "rebel",
            Self::Renegade => "renegade",
        }
    }
}

/// Built-in M5 Tier 2 acceptance gate profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tier2GateMode {
    /// Candidate (`Standard=512`) vs `HeuristicOnly`:
    /// `delta_all >= +10%`, one-sided `p < 0.01`, `LordTeam >= +8%`, `Rebel >= +8%`, `Renegade >= 0%`.
    VsHeuristic,
    /// Candidate (`Standard=512`) vs `NoBeliefSearch` (`Standard=512`):
    /// `delta_all > 0%`, one-sided `p < 0.05` (also reports `p < 0.01` target), and neither
    /// `LordTeam` nor `Rebel` shows statistically significant regression (`delta < 0 && p_reg < 0.05`).
    VsNoBelief,
}

impl Tier2GateMode {
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::VsHeuristic => "vs_heuristic",
            Self::VsNoBelief => "vs_no_belief",
        }
    }
}

/// Allocation of mirror pairs across the three `Faction`s (`LordTeam`, `Rebel`, `Renegade`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchupAllocation {
    pub lord_team_pairs: usize,
    pub rebel_pairs: usize,
    pub renegade_pairs: usize,
}

impl MatchupAllocation {
    /// Default M5 Tier 2 allocation: `400` mirror pairs (`800` matches) = `150` `LordTeam` +
    /// `200` `Rebel` + `50` `Renegade` (exact `3:4:1` seat-proportional ratio).
    #[inline]
    pub const fn default_400() -> Self {
        Self {
            lord_team_pairs: 150,
            rebel_pairs: 200,
            renegade_pairs: 50,
        }
    }

    /// Allocate `total_pairs` strictly in `3:4:1` seat-proportional ratio (`total_pairs` must be
    /// a positive multiple of `8`).
    pub fn proportional(total_pairs: usize) -> Result<Self, SmokeError> {
        if total_pairs == 0 || !total_pairs.is_multiple_of(8) {
            return Err(SmokeError::InvalidMatchupConfig {
                reason: format!(
                    "proportional matchup pairs ({total_pairs}) must be a positive multiple of 8 to preserve exact 3:4:1 seat-proportional allocation"
                ),
            });
        }
        let unit = total_pairs / 8;
        Ok(Self {
            lord_team_pairs: unit * 3,
            rebel_pairs: unit * 4,
            renegade_pairs: unit,
        })
    }

    /// Build an explicit per-faction mirror pair allocation (total pairs must be `>= 1`).
    pub fn custom(
        lord_team_pairs: usize,
        rebel_pairs: usize,
        renegade_pairs: usize,
    ) -> Result<Self, SmokeError> {
        let total = lord_team_pairs
            .saturating_add(rebel_pairs)
            .saturating_add(renegade_pairs);
        if total == 0 {
            return Err(SmokeError::InvalidMatchupConfig {
                reason: "matchup must allocate at least 1 mirror pair".to_string(),
            });
        }
        Ok(Self {
            lord_team_pairs,
            rebel_pairs,
            renegade_pairs,
        })
    }

    /// Total number of mirror pairs (`lord_team_pairs + rebel_pairs + renegade_pairs`).
    #[inline]
    pub const fn total_pairs(&self) -> usize {
        self.lord_team_pairs + self.rebel_pairs + self.renegade_pairs
    }

    /// Total number of complete 8-player matches (`2 * total_pairs`).
    #[inline]
    pub const fn total_games(&self) -> usize {
        self.total_pairs() * 2
    }

    /// Whether this allocation satisfies exact `3:4:1` seat-proportional counts.
    #[inline]
    pub const fn is_seat_proportional(&self) -> bool {
        let total = self.total_pairs();
        total > 0
            && self.lord_team_pairs * 8 == total * 3
            && self.rebel_pairs * 8 == total * 4
            && self.renegade_pairs * 8 == total
    }

    fn target_faction_for_pair(&self, pair_index: usize) -> TargetFaction {
        if pair_index < self.lord_team_pairs {
            TargetFaction::LordTeam
        } else if pair_index < self.lord_team_pairs + self.rebel_pairs {
            TargetFaction::Rebel
        } else {
            TargetFaction::Renegade
        }
    }
}

impl Default for MatchupAllocation {
    fn default() -> Self {
        Self::default_400()
    }
}

/// Configuration for running a controlled faction-swap mirror matchup suite.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchupConfig {
    pub candidate: SeatAgentConfig,
    pub baseline: SeatAgentConfig,
    pub allocation: MatchupAllocation,
    pub seed_start: u64,
    pub threads: Option<usize>,
    pub checkpoint_interval: Option<u32>,
    pub max_actions_per_game: usize,
    pub save_draws_dir: Option<PathBuf>,
    pub turn_limit: Option<u16>,
    pub tier2_gate: Option<Tier2GateMode>,
}

/// Paired McNemar contingency counts and exact one-sided significance statistics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairedOutcomeStats {
    pub pairs: usize,
    /// Pairs where ONLY Candidate won the target `Faction`.
    pub n10: usize,
    /// Pairs where ONLY Baseline won the target `Faction`.
    pub n01: usize,
    /// Pairs where BOTH Candidate and Baseline won the target `Faction`.
    pub n11: usize,
    /// Pairs where NEITHER side won the target `Faction` (including `DrawByTurnLimit`).
    pub n00: usize,
    pub candidate_wins: usize,
    pub baseline_wins: usize,
    pub candidate_draws: usize,
    pub baseline_draws: usize,
    pub candidate_win_rate: f64,
    pub baseline_win_rate: f64,
    /// Exact paired net win-rate delta `(n10 - n01) / pairs`.
    pub net_delta: f64,
    /// Exact one-sided paired McNemar / binomial sign test p-value (`H1: candidate > baseline`).
    pub p_value: f64,
    /// Exact one-sided regression p-value (`H1: baseline > candidate`).
    pub regression_p_value: f64,
}

impl PairedOutcomeStats {
    /// Compute paired statistics from exact `(n10, n01, n11, n00)` contingency counts and draw counts.
    pub fn from_counts(
        n10: usize,
        n01: usize,
        n11: usize,
        n00: usize,
        candidate_draws: usize,
        baseline_draws: usize,
    ) -> Self {
        let pairs = n10 + n01 + n11 + n00;
        let candidate_wins = n10 + n11;
        let baseline_wins = n01 + n11;
        let (candidate_win_rate, baseline_win_rate, net_delta) = if pairs > 0 {
            let denom = pairs as f64;
            (
                (candidate_wins as f64) / denom,
                (baseline_wins as f64) / denom,
                ((n10 as f64) - (n01 as f64)) / denom,
            )
        } else {
            (0.0, 0.0, 0.0)
        };
        Self {
            pairs,
            n10,
            n01,
            n11,
            n00,
            candidate_wins,
            baseline_wins,
            candidate_draws,
            baseline_draws,
            candidate_win_rate,
            baseline_win_rate,
            net_delta,
            p_value: exact_mcnemar_one_sided_p(n10, n01),
            regression_p_value: exact_mcnemar_regression_p(n10, n01),
        }
    }
}

/// Completed outcome for one faction-swap mirror pair (Game A + Game B on identical `seed`).
#[derive(Clone, Debug, PartialEq)]
pub struct MirrorPairSummary {
    pub pair_index: usize,
    pub seed: u64,
    pub target_faction: TargetFaction,
    pub candidate_won: bool,
    pub baseline_won: bool,
    pub draft_identical: bool,
    pub game_a: GameSummary,
    pub game_b: GameSummary,
}

/// Evaluation of a built-in M5 Tier 2 matchup gate (`VsHeuristic` or `VsNoBelief`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier2GateEvaluation {
    pub mode: Tier2GateMode,
    pub all_passed: bool,
    /// For `Tier2GateMode::VsNoBelief`, whether the tighter `p < 0.01` stretch target was met
    /// (`None` for `VsHeuristic`, where `p < 0.01` is already a hard gate).
    pub target_p01_met: Option<bool>,
    pub checks: Vec<GateCheck>,
}

impl Tier2GateEvaluation {
    /// Human-readable descriptions of all failed gate checks.
    pub fn failure_messages(&self) -> Vec<String> {
        format_gate_failures(&self.checks)
    }
}

/// Complete structured JSON Tier 2 mirror matchup report (for CLI `--json-out` / `make eval-m5`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchupJsonReport {
    pub candidate_policy: String,
    pub candidate_sims_override: Option<u32>,
    pub candidate_weights_overridden: bool,
    pub baseline_policy: String,
    pub baseline_sims_override: Option<u32>,
    pub baseline_weights_overridden: bool,
    pub allocation: MatchupAllocation,
    pub is_seat_proportional_3_4_1: bool,
    pub seed_start: u64,
    pub total_pairs: usize,
    pub total_games: usize,
    pub total_actions: usize,
    pub replays_verified: usize,
    pub identical_draft_pairs: usize,
    pub overall: PairedOutcomeStats,
    pub lord_team: PairedOutcomeStats,
    pub rebel: PairedOutcomeStats,
    pub renegade: PairedOutcomeStats,
    pub saved_draw_replays: Vec<String>,
    pub tier2_gate: Option<Tier2GateEvaluation>,
}

/// Aggregate report across all mirror pairs in a controlled Tier 2 matchup suite.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchupReport {
    pub allocation: MatchupAllocation,
    pub seed_start: u64,
    pub total_pairs: usize,
    pub total_games: usize,
    pub total_actions: usize,
    pub replays_verified: usize,
    pub identical_draft_pairs: usize,
    pub overall: PairedOutcomeStats,
    pub lord_team: PairedOutcomeStats,
    pub rebel: PairedOutcomeStats,
    pub renegade: PairedOutcomeStats,
    pub saved_draw_replays: Vec<PathBuf>,
    pub pairs: Vec<MirrorPairSummary>,
}

/// Exact integer cross-multiplication test for `(n10 - n01) / pairs >= min_pct / 100`.
#[inline]
const fn delta_meets_min_pct(stats: &PairedOutcomeStats, min_pct: i128) -> bool {
    if stats.pairs == 0 {
        return false;
    }
    let diff = (stats.n10 as i128) - (stats.n01 as i128);
    diff * 100 >= min_pct * (stats.pairs as i128)
}

impl MatchupReport {
    /// Evaluate a built-in M5 Tier 2 acceptance gate (`VsHeuristic` or `VsNoBelief`).
    pub fn evaluate_tier2_gate(&self, mode: Tier2GateMode) -> Tier2GateEvaluation {
        let mut checks = Vec::new();
        checks.push(GateCheck {
            name: "replays_verified".to_string(),
            passed: self.total_games > 0 && self.replays_verified == self.total_games,
            observed: format!("{}/{}", self.replays_verified, self.total_games),
            threshold: "100% of matches".to_string(),
        });
        checks.push(GateCheck {
            name: "seat_proportional_3_4_1".to_string(),
            passed: self.allocation.is_seat_proportional(),
            observed: format!(
                "LordTeam={}, Rebel={}, Renegade={} (total={})",
                self.allocation.lord_team_pairs,
                self.allocation.rebel_pairs,
                self.allocation.renegade_pairs,
                self.allocation.total_pairs()
            ),
            threshold: "exact 3:4:1 seat-proportional pair allocation".to_string(),
        });

        let target_p01_met = match mode {
            Tier2GateMode::VsHeuristic => {
                checks.push(GateCheck {
                    name: "pooled_net_delta".to_string(),
                    passed: delta_meets_min_pct(&self.overall, 10),
                    observed: format!(
                        "{:+.2}% (n10={}, n01={}, pairs={})",
                        self.overall.net_delta * 100.0,
                        self.overall.n10,
                        self.overall.n01,
                        self.overall.pairs
                    ),
                    threshold: format!(
                        ">= +{:.0}%",
                        M5_TIER2_VS_HEURISTIC_MIN_POOLED_DELTA * 100.0
                    ),
                });
                checks.push(GateCheck {
                    name: "pooled_mcnemar_p".to_string(),
                    passed: self.overall.pairs > 0
                        && self.overall.p_value < M5_TIER2_VS_HEURISTIC_ALPHA,
                    observed: format!(
                        "p={:.4e} (n10={}, n01={})",
                        self.overall.p_value, self.overall.n10, self.overall.n01
                    ),
                    threshold: format!("one-sided p < {M5_TIER2_VS_HEURISTIC_ALPHA}"),
                });
                checks.push(GateCheck {
                    name: "lord_team_guardrail".to_string(),
                    passed: delta_meets_min_pct(&self.lord_team, 8),
                    observed: format!(
                        "{:+.2}% (n10={}, n01={}, pairs={})",
                        self.lord_team.net_delta * 100.0,
                        self.lord_team.n10,
                        self.lord_team.n01,
                        self.lord_team.pairs
                    ),
                    threshold: format!(">= +{:.0}%", M5_TIER2_VS_HEURISTIC_MIN_LORD_DELTA * 100.0),
                });
                checks.push(GateCheck {
                    name: "rebel_guardrail".to_string(),
                    passed: delta_meets_min_pct(&self.rebel, 8),
                    observed: format!(
                        "{:+.2}% (n10={}, n01={}, pairs={})",
                        self.rebel.net_delta * 100.0,
                        self.rebel.n10,
                        self.rebel.n01,
                        self.rebel.pairs
                    ),
                    threshold: format!(">= +{:.0}%", M5_TIER2_VS_HEURISTIC_MIN_REBEL_DELTA * 100.0),
                });
                checks.push(GateCheck {
                    name: "renegade_guardrail".to_string(),
                    passed: delta_meets_min_pct(&self.renegade, 0),
                    observed: format!(
                        "{:+.2}% (n10={}, n01={}, pairs={})",
                        self.renegade.net_delta * 100.0,
                        self.renegade.n10,
                        self.renegade.n01,
                        self.renegade.pairs
                    ),
                    threshold: format!(
                        ">= {:+.0}%",
                        M5_TIER2_VS_HEURISTIC_MIN_RENEGADE_DELTA * 100.0
                    ),
                });
                None
            }
            Tier2GateMode::VsNoBelief => {
                checks.push(GateCheck {
                    name: "pooled_net_delta".to_string(),
                    passed: self.overall.pairs > 0 && self.overall.n10 > self.overall.n01,
                    observed: format!(
                        "{:+.2}% (n10={}, n01={}, pairs={})",
                        self.overall.net_delta * 100.0,
                        self.overall.n10,
                        self.overall.n01,
                        self.overall.pairs
                    ),
                    threshold: "> 0.0%".to_string(),
                });
                checks.push(GateCheck {
                    name: "pooled_mcnemar_p".to_string(),
                    passed: self.overall.pairs > 0
                        && self.overall.p_value < M5_TIER2_VS_NO_BELIEF_ALPHA,
                    observed: format!(
                        "p={:.4e} (n10={}, n01={}; target p < {} {})",
                        self.overall.p_value,
                        self.overall.n10,
                        self.overall.n01,
                        M5_TIER2_VS_NO_BELIEF_TARGET_ALPHA,
                        if self.overall.p_value < M5_TIER2_VS_NO_BELIEF_TARGET_ALPHA {
                            "MET"
                        } else {
                            "not met"
                        }
                    ),
                    threshold: format!(
                        "one-sided p < {M5_TIER2_VS_NO_BELIEF_ALPHA} (target < {M5_TIER2_VS_NO_BELIEF_TARGET_ALPHA})"
                    ),
                });

                let lord_sig_reg = self.lord_team.n01 > self.lord_team.n10
                    && self.lord_team.regression_p_value < M5_TIER2_REGRESSION_ALPHA;
                checks.push(GateCheck {
                    name: "lord_team_no_regression".to_string(),
                    passed: self.lord_team.pairs > 0 && !lord_sig_reg,
                    observed: format!(
                        "{:+.2}% (n10={}, n01={}, p_reg={:.4e})",
                        self.lord_team.net_delta * 100.0,
                        self.lord_team.n10,
                        self.lord_team.n01,
                        self.lord_team.regression_p_value
                    ),
                    threshold: format!(
                        "no significant regression (not delta < 0 with p_reg < {M5_TIER2_REGRESSION_ALPHA})"
                    ),
                });

                let rebel_sig_reg = self.rebel.n01 > self.rebel.n10
                    && self.rebel.regression_p_value < M5_TIER2_REGRESSION_ALPHA;
                checks.push(GateCheck {
                    name: "rebel_no_regression".to_string(),
                    passed: self.rebel.pairs > 0 && !rebel_sig_reg,
                    observed: format!(
                        "{:+.2}% (n10={}, n01={}, p_reg={:.4e})",
                        self.rebel.net_delta * 100.0,
                        self.rebel.n10,
                        self.rebel.n01,
                        self.rebel.regression_p_value
                    ),
                    threshold: format!(
                        "no significant regression (not delta < 0 with p_reg < {M5_TIER2_REGRESSION_ALPHA})"
                    ),
                });

                Some(
                    self.overall.pairs > 0
                        && self.overall.p_value < M5_TIER2_VS_NO_BELIEF_TARGET_ALPHA,
                )
            }
        };

        let all_passed = checks.iter().all(|c| c.passed);
        Tier2GateEvaluation {
            mode,
            all_passed,
            target_p01_met,
            checks,
        }
    }

    /// Enforce `mode` acceptance gate, returning `Err(SmokeError::Tier2GateFailed)` if any check fails.
    pub fn validate_gate(&self, mode: Tier2GateMode) -> Result<Tier2GateEvaluation, SmokeError> {
        let eval = self.evaluate_tier2_gate(mode);
        if !eval.all_passed {
            return Err(SmokeError::Tier2GateFailed {
                mode,
                failures: eval.failure_messages(),
            });
        }
        Ok(eval)
    }

    /// Build a structured serializable Tier 2 JSON report.
    pub fn to_json_report(&self, config: &MatchupConfig) -> MatchupJsonReport {
        MatchupJsonReport {
            candidate_policy: format!("{:?}", config.candidate.policy),
            candidate_sims_override: config.candidate.sims_override,
            candidate_weights_overridden: config.candidate.weights.is_some(),
            baseline_policy: format!("{:?}", config.baseline.policy),
            baseline_sims_override: config.baseline.sims_override,
            baseline_weights_overridden: config.baseline.weights.is_some(),
            allocation: self.allocation,
            is_seat_proportional_3_4_1: self.allocation.is_seat_proportional(),
            seed_start: self.seed_start,
            total_pairs: self.total_pairs,
            total_games: self.total_games,
            total_actions: self.total_actions,
            replays_verified: self.replays_verified,
            identical_draft_pairs: self.identical_draft_pairs,
            overall: self.overall.clone(),
            lord_team: self.lord_team.clone(),
            rebel: self.rebel.clone(),
            renegade: self.renegade.clone(),
            saved_draw_replays: self
                .saved_draw_replays
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            tier2_gate: config.tier2_gate.map(|m| self.evaluate_tier2_gate(m)),
        }
    }

    /// Render a full Markdown Tier 2 mirror matchup report (pooled + per-faction contingency table,
    /// exact one-sided McNemar `p`-values, draft symmetry diagnostic, and gate checklist).
    pub fn format_markdown(&self, config: &MatchupConfig) -> String {
        let mut out = String::new();
        let gate_eval = config.tier2_gate.map(|m| self.evaluate_tier2_gate(m));

        let _ = writeln!(out, "# SGS Tier 2 Mirror Matchup Report");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "- **Candidate**: `{:?}` (sims: `{:?}`, custom weights: `{}`)",
            config.candidate.policy,
            config.candidate.sims_override,
            config.candidate.weights.is_some()
        );
        let _ = writeln!(
            out,
            "- **Baseline**: `{:?}` (sims: `{:?}`, custom weights: `{}`)",
            config.baseline.policy,
            config.baseline.sims_override,
            config.baseline.weights.is_some()
        );
        let _ = writeln!(
            out,
            "- **Seeds & Allocation**: `{}..={}` ({} mirror pairs = {} matches; LordTeam={}, Rebel={}, Renegade={}, 3:4:1 proportional={})",
            self.seed_start,
            self.seed_start
                .wrapping_add(self.total_pairs.saturating_sub(1) as u64),
            self.total_pairs,
            self.total_games,
            self.allocation.lord_team_pairs,
            self.allocation.rebel_pairs,
            self.allocation.renegade_pairs,
            self.allocation.is_seat_proportional()
        );
        let _ = writeln!(
            out,
            "- **Integrity**: replays verified `{}/{}` (100% bit-exact `state_hash`), identical 8-seat drafts `{}/{}` pairs, total actions `{}`",
            self.replays_verified,
            self.total_games,
            self.identical_draft_pairs,
            self.total_pairs,
            self.total_actions
        );
        if let Some(eval) = &gate_eval {
            let status = if eval.all_passed { "PASS" } else { "FAIL" };
            if let Some(p01) = eval.target_p01_met {
                let _ = writeln!(
                    out,
                    "- **Tier 2 Gate (`{}`)**: {} (stretch target `p < 0.01`: {})",
                    eval.mode.label(),
                    status,
                    if p01 { "MET" } else { "not met" }
                );
            } else {
                let _ = writeln!(
                    out,
                    "- **Tier 2 Gate (`{}`)**: {}",
                    eval.mode.label(),
                    status
                );
            }
        }
        if !self.saved_draw_replays.is_empty() {
            let _ = writeln!(
                out,
                "- **Saved Draw Replays**: {}",
                self.saved_draw_replays.len()
            );
        }

        let _ = writeln!(out);
        let _ = writeln!(out, "## Paired Mirror Results (Exact One-Sided McNemar)");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Scope | Pairs | n10 (Cand Only) | n01 (Base Only) | n11 | n00 | Cand Win | Base Win | Net Delta | One-Sided p | Reg p |"
        );
        let _ = writeln!(
            out,
            "|:------|------:|----------------:|----------------:|----:|----:|---------:|---------:|----------:|------------:|------:|"
        );
        for (label, s) in [
            ("**Pooled**", &self.overall),
            ("LordTeam", &self.lord_team),
            ("Rebel", &self.rebel),
            ("Renegade", &self.renegade),
        ] {
            let _ = writeln!(
                out,
                "| {label} | {} | {} | {} | {} | {} | {:.2}% | {:.2}% | {:+.2}% | {:.4e} | {:.4e} |",
                s.pairs,
                s.n10,
                s.n01,
                s.n11,
                s.n00,
                s.candidate_win_rate * 100.0,
                s.baseline_win_rate * 100.0,
                s.net_delta * 100.0,
                s.p_value,
                s.regression_p_value,
            );
        }

        if let Some(eval) = &gate_eval {
            let _ = writeln!(out);
            let _ = writeln!(out, "## M5 Tier 2 Gate Checklist (`{}`)", eval.mode.label());
            let _ = writeln!(out);
            let _ = writeln!(out, "| Gate | Status | Observed | Threshold |");
            let _ = writeln!(out, "|:-----|:------:|:---------|:----------|");
            for c in &eval.checks {
                let _ = writeln!(
                    out,
                    "| `{}` | {} | {} | {} |",
                    c.name,
                    if c.passed { "PASS" } else { "FAIL" },
                    c.observed,
                    c.threshold
                );
            }
        }

        out
    }
}

fn roles_for_seed(seed: u64, turn_limit: u16) -> [Role; SEAT_COUNT as usize] {
    let config = MatchConfig {
        seat_count: SEAT_COUNT,
        turn_limit,
    };
    let state = GameState::new_match(config, seed);
    core::array::from_fn(|s| state.players[s].role)
}

fn seat_configs_for_half(
    roles: &[Role; SEAT_COUNT as usize],
    faction: TargetFaction,
    candidate_on_target: bool,
    candidate: &SeatAgentConfig,
    baseline: &SeatAgentConfig,
) -> [SeatAgentConfig; SEAT_COUNT as usize] {
    core::array::from_fn(|s| {
        let on_target = faction.contains_role(roles[s]);
        let use_candidate = if candidate_on_target {
            on_target
        } else {
            !on_target
        };
        if use_candidate {
            candidate.clone()
        } else {
            baseline.clone()
        }
    })
}

fn validate_matchup_config(config: &MatchupConfig) -> Result<bool, SmokeError> {
    if config.allocation.total_pairs() == 0 {
        return Err(SmokeError::InvalidMatchupConfig {
            reason: "matchup allocation must have at least 1 pair".to_string(),
        });
    }
    let Some((cand_preset, _)) = config.candidate.policy.ai_config() else {
        return Err(SmokeError::InvalidMatchupConfig {
            reason: format!(
                "candidate policy {:?} is not an AI policy (expected heuristic, no-belief, or ismcts)",
                config.candidate.policy
            ),
        });
    };
    let Some((base_preset, _)) = config.baseline.policy.ai_config() else {
        return Err(SmokeError::InvalidMatchupConfig {
            reason: format!(
                "baseline policy {:?} is not an AI policy (expected heuristic, no-belief, or ismcts)",
                config.baseline.policy
            ),
        });
    };
    if let Some(turn_limit) = config.turn_limit
        && turn_limit == 0
    {
        return Err(SmokeError::InvalidTurnLimit { turn_limit });
    }
    Ok(cand_preset == base_preset)
}

/// Run a deterministic batch of faction-swap mirror pairs (`2 * allocation.total_pairs()` matches).
///
/// Within each mirror pair:
/// - Game A assigns `config.candidate` to the target `Faction` and `config.baseline` to all other seats;
/// - Game B swaps them with the exact same initial `seed`;
/// - When both sides use the same `AiPreset`, asserts identical 8-seat drafted `General`s between
///   Game A and Game B;
/// - `DrawByTurnLimit` scores `0` wins for both sides;
/// - Preserves 100% bit-exact determinism regardless of `config.threads`.
pub fn run_matchup_suite(config: MatchupConfig) -> Result<MatchupReport, SmokeError> {
    let expect_identical_draft = validate_matchup_config(&config)?;
    let turn_limit = config.turn_limit.unwrap_or(TURN_LIMIT);

    if let Some(dir) = config.save_draws_dir.as_deref() {
        std::fs::create_dir_all(dir).map_err(|err| SmokeError::DrawReplayWriteFailed {
            seed: config.seed_start,
            path: dir.to_path_buf(),
            reason: err.to_string(),
        })?;
    }

    let total_pairs = config.allocation.total_pairs();
    let total_games = config.allocation.total_games();
    let requested_threads = config.threads.map(|t| t.max(1));
    let workers = requested_threads
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
        })
        .min(total_games)
        .max(1);

    let run_half_game = |game_idx: usize| -> Result<GameSummary, SmokeError> {
        let pair_index = game_idx / 2;
        let is_game_a = game_idx.is_multiple_of(2);
        let seed = config.seed_start.wrapping_add(pair_index as u64);
        let faction = config.allocation.target_faction_for_pair(pair_index);
        let roles = roles_for_seed(seed, turn_limit);
        let seat_configs = seat_configs_for_half(
            &roles,
            faction,
            is_game_a,
            &config.candidate,
            &config.baseline,
        );
        let half_tag = if is_game_a { "a" } else { "b" };
        let draw_replay_tag = Some(format!("{}_pair{pair_index}_{half_tag}", faction.slug()));
        run_mixed_game_detailed(&MixedGameOptions {
            seed,
            seat_configs,
            checkpoint_interval: config.checkpoint_interval,
            max_actions: config.max_actions_per_game,
            worker_threads: Some(1),
            save_draws_dir: config.save_draws_dir.clone(),
            draw_replay_tag,
            turn_limit: config.turn_limit,
        })
    };

    let mut game_results: Vec<(usize, Result<GameSummary, SmokeError>)> = if workers <= 1 {
        (0..total_games).map(|i| (i, run_half_game(i))).collect()
    } else {
        let next_idx = AtomicUsize::new(0);
        let next_ref = &next_idx;
        let run_ref = &run_half_game;
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                handles.push(scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= total_games {
                            break;
                        }
                        local.push((idx, run_ref(idx)));
                    }
                    local
                }));
            }
            let mut combined = Vec::with_capacity(total_games);
            for handle in handles {
                combined.extend(handle.join().expect("matchup worker thread panicked"));
            }
            combined
        })
    };
    game_results.sort_by_key(|(idx, _)| *idx);

    let mut ordered_games = Vec::with_capacity(total_games);
    for (_, res) in game_results {
        ordered_games.push(res?);
    }

    let mut pairs = Vec::with_capacity(total_pairs);
    let mut total_actions = 0usize;
    let mut identical_draft_pairs = 0usize;
    let mut saved_draw_replays = Vec::new();

    #[derive(Default)]
    struct Counts {
        n10: usize,
        n01: usize,
        n11: usize,
        n00: usize,
        cand_draws: usize,
        base_draws: usize,
    }
    impl Counts {
        fn record(&mut self, cand_won: bool, base_won: bool, cand_draw: bool, base_draw: bool) {
            match (cand_won, base_won) {
                (true, false) => self.n10 += 1,
                (false, true) => self.n01 += 1,
                (true, true) => self.n11 += 1,
                (false, false) => self.n00 += 1,
            }
            if cand_draw {
                self.cand_draws += 1;
            }
            if base_draw {
                self.base_draws += 1;
            }
        }
        fn finish(self) -> PairedOutcomeStats {
            PairedOutcomeStats::from_counts(
                self.n10,
                self.n01,
                self.n11,
                self.n00,
                self.cand_draws,
                self.base_draws,
            )
        }
    }

    let mut overall_c = Counts::default();
    let mut lord_c = Counts::default();
    let mut rebel_c = Counts::default();
    let mut renegade_c = Counts::default();

    let mut iter = ordered_games.into_iter();
    for pair_index in 0..total_pairs {
        let game_a = iter.next().expect("Game A present");
        let game_b = iter.next().expect("Game B present");
        let seed = config.seed_start.wrapping_add(pair_index as u64);
        let target_faction = config.allocation.target_faction_for_pair(pair_index);
        let draft_identical = game_a.generals == game_b.generals;

        if expect_identical_draft && !draft_identical {
            return Err(SmokeError::MirrorDraftMismatch {
                seed,
                faction: target_faction,
                game_a_generals: game_a.generals,
                game_b_generals: game_b.generals,
            });
        }
        if draft_identical {
            identical_draft_pairs += 1;
        }

        total_actions += game_a.actions + game_b.actions;
        if let Some(path) = &game_a.saved_draw_replay {
            saved_draw_replays.push(path.clone());
        }
        if let Some(path) = &game_b.saved_draw_replay {
            saved_draw_replays.push(path.clone());
        }

        let candidate_won = target_faction.won_match(game_a.result);
        let baseline_won = target_faction.won_match(game_b.result);
        let cand_draw = game_a.result == MatchResult::DrawByTurnLimit;
        let base_draw = game_b.result == MatchResult::DrawByTurnLimit;

        overall_c.record(candidate_won, baseline_won, cand_draw, base_draw);
        match target_faction {
            TargetFaction::LordTeam => {
                lord_c.record(candidate_won, baseline_won, cand_draw, base_draw);
            }
            TargetFaction::Rebel => {
                rebel_c.record(candidate_won, baseline_won, cand_draw, base_draw);
            }
            TargetFaction::Renegade => {
                renegade_c.record(candidate_won, baseline_won, cand_draw, base_draw);
            }
        }

        pairs.push(MirrorPairSummary {
            pair_index,
            seed,
            target_faction,
            candidate_won,
            baseline_won,
            draft_identical,
            game_a,
            game_b,
        });
    }

    let report = MatchupReport {
        allocation: config.allocation,
        seed_start: config.seed_start,
        total_pairs,
        total_games,
        total_actions,
        replays_verified: total_games,
        identical_draft_pairs,
        overall: overall_c.finish(),
        lord_team: lord_c.finish(),
        rebel: rebel_c.finish(),
        renegade: renegade_c.finish(),
        saved_draw_replays,
        pairs,
    };

    if let Some(mode) = config.tier2_gate {
        report.validate_gate(mode)?;
    }

    Ok(report)
}

#[allow(dead_code)]
pub(crate) fn format_generals_short(generals: &[GeneralId; SEAT_COUNT as usize]) -> String {
    let codes: Vec<&str> = generals
        .iter()
        .map(|g| sgs_core::general_def(*g).code)
        .collect();
    codes.join(",")
}
