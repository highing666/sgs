//! Structured Tier 1 ecology reports, M5 gate validation, JSON & Markdown formatters.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sgs_core::{GENERAL_COUNT, GeneralId, general_def};

use crate::belief_eval::{
    BeliefObserverMetrics, M5_BELIEF_ALPHA, M5_MIN_AUROC, MAJORITY_REBEL_BASELINE,
    Round2BeliefReport, UNIFORM_ROLE_BASELINE,
};
use crate::{SimPolicy, SingleStepBenchReport, SmokeReport};

/// M5 Tier 1 strict upper bound on `DrawByTurnLimit` percentage (`< 1.0%`).
pub const M5_MAX_DRAW_RATE_PCT: f64 = 1.0;

/// M5 Tier 1 `LordTeam` win-rate gate lower bound (`40.0%`).
pub const M5_LORD_TEAM_WIN_RATE_MIN_PCT: f64 = 40.0;

/// M5 Tier 1 `LordTeam` win-rate gate upper bound (`50.0%`).
pub const M5_LORD_TEAM_WIN_RATE_MAX_PCT: f64 = 50.0;

/// M5 Tier 1 `Rebel` win-rate gate lower bound (`45.0%`).
pub const M5_REBEL_WIN_RATE_MIN_PCT: f64 = 45.0;

/// M5 Tier 1 `Rebel` win-rate gate upper bound (`55.0%`).
pub const M5_REBEL_WIN_RATE_MAX_PCT: f64 = 55.0;

/// M5 Tier 1 `Renegade` win-rate gate lower bound (`5.0%`).
pub const M5_RENEGADE_WIN_RATE_MIN_PCT: f64 = 5.0;

/// M5 Tier 1 `Renegade` win-rate gate upper bound (`12.0%`).
pub const M5_RENEGADE_WIN_RATE_MAX_PCT: f64 = 12.0;

/// Three-`Faction` win rates and `DrawByTurnLimit` rate computed over total completed matches
/// (including draws).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FactionWinRates {
    pub lord_team_pct: f64,
    pub rebel_pct: f64,
    pub renegade_pct: f64,
    pub draw_pct: f64,
}

/// Per-`General` appearance, win, pick-rate, and win-rate diagnostic entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeneralDiagnostic {
    pub general_id: u8,
    pub code: String,
    pub appearances: u32,
    pub wins: u32,
    /// Fraction of matches in which this general was drafted (`appearances / games_run * 100`).
    pub pick_rate_pct: f64,
    /// Fraction of drafted matches won by this general's `Faction` (`wins / appearances * 100`).
    pub win_rate_pct: f64,
}

/// Single evaluated Tier 1 gate check with observed value and target threshold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateCheck {
    pub name: String,
    pub passed: bool,
    pub observed: String,
    pub threshold: String,
}

/// Format human-readable descriptions for every failed [`GateCheck`].
pub(crate) fn format_gate_failures(checks: &[GateCheck]) -> Vec<String> {
    checks
        .iter()
        .filter(|c| !c.passed)
        .map(|c| {
            format!(
                "{}: observed {} (required {})",
                c.name, c.observed, c.threshold
            )
        })
        .collect()
}

/// Full M5 Tier 1 ecology + 32-`General` + Round-2-end hidden `Role` inference gate evaluation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier1GateEvaluation {
    pub all_passed: bool,
    pub checks: Vec<GateCheck>,
}

impl Tier1GateEvaluation {
    /// Human-readable descriptions of all failed gate checks.
    pub fn failure_messages(&self) -> Vec<String> {
        format_gate_failures(&self.checks)
    }
}

/// Complete structured JSON Tier 1 self-play report (for CLI `--json-out` / `make eval-m5`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tier1JsonReport {
    pub policy: String,
    pub sims_override: Option<u32>,
    pub games_run: usize,
    pub total_actions: usize,
    pub replays_verified: usize,
    pub lord_loyalist_wins: usize,
    pub rebel_wins: usize,
    pub renegade_wins: usize,
    pub draws_by_turn_limit: usize,
    pub faction_win_rates: FactionWinRates,
    pub saved_draw_replays: Vec<String>,
    pub round2_belief: Option<Round2BeliefReport>,
    pub general_diagnostics: Vec<GeneralDiagnostic>,
    pub tier1_gates: Tier1GateEvaluation,
}

pub(crate) fn compute_faction_win_rates(report: &SmokeReport) -> FactionWinRates {
    if report.games_run == 0 {
        return FactionWinRates {
            lord_team_pct: 0.0,
            rebel_pct: 0.0,
            renegade_pct: 0.0,
            draw_pct: 0.0,
        };
    }
    let denom = report.games_run as f64;
    FactionWinRates {
        lord_team_pct: (report.lord_loyalist_wins as f64) * 100.0 / denom,
        rebel_pct: (report.rebel_wins as f64) * 100.0 / denom,
        renegade_pct: (report.renegade_wins as f64) * 100.0 / denom,
        draw_pct: (report.draws_by_turn_limit as f64) * 100.0 / denom,
    }
}

pub(crate) fn compute_general_diagnostics(report: &SmokeReport) -> Vec<GeneralDiagnostic> {
    let mut out = Vec::with_capacity(GENERAL_COUNT);
    for idx in 0..GENERAL_COUNT {
        let appearances = report.general_appearances[idx];
        let wins = report.general_wins[idx];
        let pick_rate_pct = if report.games_run > 0 {
            f64::from(appearances) * 100.0 / (report.games_run as f64)
        } else {
            0.0
        };
        let win_rate_pct = if appearances > 0 {
            f64::from(wins) * 100.0 / f64::from(appearances)
        } else {
            0.0
        };
        out.push(GeneralDiagnostic {
            general_id: idx as u8,
            code: general_def(GeneralId(idx as u8)).code.to_string(),
            appearances,
            wins,
            pick_rate_pct,
            win_rate_pct,
        });
    }
    out
}

pub(crate) fn evaluate_tier1_gates(report: &SmokeReport, policy: SimPolicy) -> Tier1GateEvaluation {
    let rates = compute_faction_win_rates(report);
    let mut checks = Vec::new();

    checks.push(GateCheck {
        name: "replays_verified".to_string(),
        passed: report.games_run > 0 && report.replays_verified == report.games_run,
        observed: format!("{}/{}", report.replays_verified, report.games_run),
        threshold: "100% of games".to_string(),
    });

    let draw_ok =
        report.games_run > 0 && report.draws_by_turn_limit.saturating_mul(100) < report.games_run;
    checks.push(GateCheck {
        name: "draw_rate".to_string(),
        passed: draw_ok,
        observed: format!(
            "{:.2}% ({}/{})",
            rates.draw_pct, report.draws_by_turn_limit, report.games_run
        ),
        threshold: format!("< {M5_MAX_DRAW_RATE_PCT:.1}%"),
    });

    checks.push(GateCheck {
        name: "lord_team_win_rate".to_string(),
        passed: (M5_LORD_TEAM_WIN_RATE_MIN_PCT..=M5_LORD_TEAM_WIN_RATE_MAX_PCT)
            .contains(&rates.lord_team_pct),
        observed: format!(
            "{:.2}% ({}/{})",
            rates.lord_team_pct, report.lord_loyalist_wins, report.games_run
        ),
        threshold: format!(
            "{M5_LORD_TEAM_WIN_RATE_MIN_PCT:.0}%..={M5_LORD_TEAM_WIN_RATE_MAX_PCT:.0}%"
        ),
    });

    checks.push(GateCheck {
        name: "rebel_win_rate".to_string(),
        passed: (M5_REBEL_WIN_RATE_MIN_PCT..=M5_REBEL_WIN_RATE_MAX_PCT).contains(&rates.rebel_pct),
        observed: format!(
            "{:.2}% ({}/{})",
            rates.rebel_pct, report.rebel_wins, report.games_run
        ),
        threshold: format!("{M5_REBEL_WIN_RATE_MIN_PCT:.0}%..={M5_REBEL_WIN_RATE_MAX_PCT:.0}%"),
    });

    checks.push(GateCheck {
        name: "renegade_win_rate".to_string(),
        passed: (M5_RENEGADE_WIN_RATE_MIN_PCT..=M5_RENEGADE_WIN_RATE_MAX_PCT)
            .contains(&rates.renegade_pct),
        observed: format!(
            "{:.2}% ({}/{})",
            rates.renegade_pct, report.renegade_wins, report.games_run
        ),
        threshold: format!(
            "{M5_RENEGADE_WIN_RATE_MIN_PCT:.0}%..={M5_RENEGADE_WIN_RATE_MAX_PCT:.0}%"
        ),
    });

    let (min_gen, min_cnt) = report.min_general_appearances();
    checks.push(GateCheck {
        name: "all_32_generals_nonzero".to_string(),
        passed: min_cnt >= 1,
        observed: format!("min={} ({min_cnt})", general_def(min_gen).code),
        threshold: ">= 1 for all 32 generals".to_string(),
    });

    if policy.ai_config().is_some() {
        if let Some(belief) = &report.round2_belief {
            let primary = &belief.primary_lord;
            let top1_ok = primary.evaluated_targets > 0
                && primary.top1_accuracy > MAJORITY_REBEL_BASELINE
                && primary.top1_p_value_vs_majority < M5_BELIEF_ALPHA;
            checks.push(GateCheck {
                name: "round2_lord_top1_vs_majority".to_string(),
                passed: top1_ok,
                observed: format!(
                    "{:.2}% ({}/{}, lift_maj={:+.2}%, p={:.4e})",
                    primary.top1_accuracy * 100.0,
                    primary.top1_correct,
                    primary.evaluated_targets,
                    primary.lift_vs_majority * 100.0,
                    primary.top1_p_value_vs_majority
                ),
                threshold: format!(
                    "> {:.2}% (4/7) with one-sided p < {M5_BELIEF_ALPHA}",
                    MAJORITY_REBEL_BASELINE * 100.0
                ),
            });

            let (auroc_ok, auroc_obs) = match primary.loyalist_vs_rebel_auroc {
                Some(a) => (
                    a.auroc >= M5_MIN_AUROC && a.p_value < M5_BELIEF_ALPHA,
                    format!(
                        "{:.4} (pos={}, neg={}, p={:.4e})",
                        a.auroc, a.positive_count, a.negative_count, a.p_value
                    ),
                ),
                None => (false, "N/A (missing Loyalist or Rebel samples)".to_string()),
            };
            checks.push(GateCheck {
                name: "round2_lord_loyalist_vs_rebel_auroc".to_string(),
                passed: auroc_ok,
                observed: auroc_obs,
                threshold: format!(">= {M5_MIN_AUROC:.2} with one-sided p < {M5_BELIEF_ALPHA}"),
            });

            checks.push(GateCheck {
                name: "round2_lord_perm105_log_likelihood".to_string(),
                passed: primary.perm_evaluations > 0 && primary.log_likelihood_gain > 0.0,
                observed: format!(
                    "{:.4} vs prior {:.4} (gain={:+.4})",
                    primary.mean_log_likelihood,
                    primary.prior_mean_log_likelihood,
                    primary.log_likelihood_gain
                ),
                threshold: "strictly > pre-game prior".to_string(),
            });

            checks.push(GateCheck {
                name: "round2_lord_perm105_brier".to_string(),
                passed: primary.perm_evaluations > 0 && primary.brier_improvement > 0.0,
                observed: format!(
                    "{:.4} vs prior {:.4} (improvement={:+.4})",
                    primary.mean_brier, primary.prior_mean_brier, primary.brier_improvement
                ),
                threshold: "strictly < pre-game prior".to_string(),
            });
        } else {
            checks.push(GateCheck {
                name: "round2_belief_present".to_string(),
                passed: false,
                observed: "missing".to_string(),
                threshold: "present for AI policy".to_string(),
            });
        }
    }

    let all_passed = checks.iter().all(|c| c.passed);
    Tier1GateEvaluation { all_passed, checks }
}

pub(crate) fn build_json_report(
    report: &SmokeReport,
    policy: SimPolicy,
    sims_override: Option<u32>,
) -> Tier1JsonReport {
    Tier1JsonReport {
        policy: format!("{policy:?}"),
        sims_override,
        games_run: report.games_run,
        total_actions: report.total_actions,
        replays_verified: report.replays_verified,
        lord_loyalist_wins: report.lord_loyalist_wins,
        rebel_wins: report.rebel_wins,
        renegade_wins: report.renegade_wins,
        draws_by_turn_limit: report.draws_by_turn_limit,
        faction_win_rates: compute_faction_win_rates(report),
        saved_draw_replays: report
            .saved_draw_replays
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        round2_belief: report.round2_belief.clone(),
        general_diagnostics: compute_general_diagnostics(report),
        tier1_gates: evaluate_tier1_gates(report, policy),
    }
}

pub(crate) fn format_general_table(report: &SmokeReport) -> String {
    let diags = compute_general_diagnostics(report);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "| ID | General | Appearances | Pick Rate | Wins | Win Rate |"
    );
    let _ = writeln!(
        out,
        "|---:|:--------|------------:|----------:|-----:|---------:|"
    );
    for d in &diags {
        let _ = writeln!(
            out,
            "| {:>2} | {:<14} | {:>11} | {:>8.2}% | {:>4} | {:>7.2}% |",
            d.general_id, d.code, d.appearances, d.pick_rate_pct, d.wins, d.win_rate_pct
        );
    }
    out
}

fn append_observer_markdown(out: &mut String, label: &str, m: &BeliefObserverMetrics) {
    let auroc_str = match m.loyalist_vs_rebel_auroc {
        Some(a) => format!(
            "{:.4} (pos={}, neg={}, p={:.3e})",
            a.auroc, a.positive_count, a.negative_count, a.p_value
        ),
        None => "N/A".to_string(),
    };
    let _ = writeln!(
        out,
        "| {label} | {}/{} ({:.2}%) | {:+.2}% | {:+.2}% (p={:.3e}) | {auroc_str} | {:.4} ({:+.4}) | {:.4} ({:+.4}) |",
        m.top1_correct,
        m.evaluated_targets,
        m.top1_accuracy * 100.0,
        m.lift_vs_uniform * 100.0,
        m.lift_vs_majority * 100.0,
        m.top1_p_value_vs_majority,
        m.mean_log_likelihood,
        m.log_likelihood_gain,
        m.mean_brier,
        m.brier_improvement,
    );
}

pub(crate) fn format_markdown(
    report: &SmokeReport,
    policy: SimPolicy,
    sims_override: Option<u32>,
) -> String {
    let rates = compute_faction_win_rates(report);
    let gates = evaluate_tier1_gates(report, policy);
    let mut out = String::new();

    let _ = writeln!(out, "# SGS Tier 1 Self-Play Evaluation Report");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- **Policy**: `{policy:?}` (sims override: `{sims_override:?}`)"
    );
    let _ = writeln!(
        out,
        "- **Matches**: {} completed, {} replays verified (100% bit-exact `state_hash`), {} total actions",
        report.games_run, report.replays_verified, report.total_actions
    );
    let _ = writeln!(
        out,
        "- **M5 Tier 1 Gates**: {}",
        if gates.all_passed { "PASS" } else { "FAIL" }
    );
    if !report.saved_draw_replays.is_empty() {
        let _ = writeln!(
            out,
            "- **Saved Draw Replays**: {}",
            report.saved_draw_replays.len()
        );
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "## Three-Faction Win Rates & Draw Rate");
    let _ = writeln!(out);
    let _ = writeln!(out, "| Outcome | Count | Rate (of Total) | M5 Gate |");
    let _ = writeln!(out, "|:--------|------:|----------------:|:--------|");
    let _ = writeln!(
        out,
        "| LordTeam | {} | {:.2}% | {:.0}%–{:.0}% |",
        report.lord_loyalist_wins,
        rates.lord_team_pct,
        M5_LORD_TEAM_WIN_RATE_MIN_PCT,
        M5_LORD_TEAM_WIN_RATE_MAX_PCT
    );
    let _ = writeln!(
        out,
        "| Rebel | {} | {:.2}% | {:.0}%–{:.0}% |",
        report.rebel_wins, rates.rebel_pct, M5_REBEL_WIN_RATE_MIN_PCT, M5_REBEL_WIN_RATE_MAX_PCT
    );
    let _ = writeln!(
        out,
        "| Renegade | {} | {:.2}% | {:.0}%–{:.0}% |",
        report.renegade_wins,
        rates.renegade_pct,
        M5_RENEGADE_WIN_RATE_MIN_PCT,
        M5_RENEGADE_WIN_RATE_MAX_PCT
    );
    let _ = writeln!(
        out,
        "| DrawByTurnLimit | {} | {:.2}% | < {:.1}% |",
        report.draws_by_turn_limit, rates.draw_pct, M5_MAX_DRAW_RATE_PCT
    );

    if let Some(belief) = &report.round2_belief {
        let _ = writeln!(out);
        let _ = writeln!(out, "## Round-2-End Hidden Role Inference");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "- **Evaluated Matches**: {} (skipped early finishes before Round 3: {})",
            belief.matches_evaluated, belief.early_finish_matches
        );
        let _ = writeln!(
            out,
            "- **Baselines**: uniform={:.2}% (`3/7`), majority-Rebel={:.2}% (`4/7`)",
            UNIFORM_ROLE_BASELINE * 100.0,
            MAJORITY_REBEL_BASELINE * 100.0
        );
        let _ = writeln!(out, "- **Pre-Game Prior**: {}", belief.prior_description);
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Observer | Top-1 Accuracy | Lift vs 42.9% | Lift vs 57.1% (p) | Loyalist vs Rebel AUROC | 105-Perm LL (Gain) | 105-Perm Brier (Improv) |"
        );
        let _ = writeln!(
            out,
            "|:---------|---------------:|--------------:|------------------:|:------------------------|-------------------:|------------------------:|"
        );
        append_observer_markdown(
            &mut out,
            "Primary (`Seat::LORD` public)",
            &belief.primary_lord,
        );
        append_observer_markdown(
            &mut out,
            "Secondary (alive non-Lord private)",
            &belief.secondary_non_lord,
        );
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "## M5 Tier 1 Gate Checklist");
    let _ = writeln!(out);
    let _ = writeln!(out, "| Gate | Status | Observed | Threshold |");
    let _ = writeln!(out, "|:-----|:------:|:---------|:----------|");
    for c in &gates.checks {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            c.name,
            if c.passed { "PASS" } else { "FAIL" },
            c.observed,
            c.threshold
        );
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "## 32-General Diagnostics");
    let _ = writeln!(out);
    out.push_str(&format_general_table(report));

    out
}

/// Online latency-bridge evaluation verifying whether measured single-step throughput stably
/// completes at least `min_sims` within the online `budget_ms` wall-clock cap (`ai_max_think_ms`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchLatencyBridge {
    pub budget_ms: u64,
    pub min_sims: u32,
    pub projected_sims_in_budget: f64,
    pub estimated_ms_for_min_sims: f64,
    pub headroom_ratio: f64,
    pub passed: bool,
}

/// Structured JSON report for `sgs-sim bench` (including optional online latency-bridge verdict).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchJsonReport {
    pub seed: u64,
    pub policy: String,
    pub turn_count: u16,
    pub seat: u8,
    pub root_candidates: usize,
    pub sims: u32,
    pub worker_threads: usize,
    pub elapsed_ms: f64,
    pub sims_per_sec: f64,
    pub chosen_action: String,
    pub latency_bridge: Option<BenchLatencyBridge>,
}

pub(crate) fn evaluate_bench_latency_bridge(
    report: &SingleStepBenchReport,
    budget_ms: u64,
    min_sims: u32,
) -> BenchLatencyBridge {
    let budget_secs = (budget_ms as f64) / 1000.0;
    let projected_sims_in_budget = report.sims_per_sec * budget_secs;
    let estimated_ms_for_min_sims = if report.sims_per_sec > 0.0 && report.sims_per_sec.is_finite()
    {
        (f64::from(min_sims) / report.sims_per_sec) * 1000.0
    } else {
        f64::INFINITY
    };
    let headroom_ratio = if min_sims > 0 {
        projected_sims_in_budget / f64::from(min_sims)
    } else {
        f64::INFINITY
    };
    let passed = budget_ms > 0
        && projected_sims_in_budget.is_finite()
        && projected_sims_in_budget >= f64::from(min_sims);
    BenchLatencyBridge {
        budget_ms,
        min_sims,
        projected_sims_in_budget,
        estimated_ms_for_min_sims,
        headroom_ratio,
        passed,
    }
}

pub(crate) fn build_bench_json_report(
    report: &SingleStepBenchReport,
    latency_bridge: Option<BenchLatencyBridge>,
) -> BenchJsonReport {
    BenchJsonReport {
        seed: report.seed,
        policy: format!("{:?}", report.policy),
        turn_count: report.turn_count,
        seat: report.seat.0,
        root_candidates: report.root_candidates,
        sims: report.sims,
        worker_threads: report.worker_threads,
        elapsed_ms: report.elapsed.as_secs_f64() * 1000.0,
        sims_per_sec: report.sims_per_sec,
        chosen_action: format!("{:?}", report.chosen_action),
        latency_bridge,
    }
}

pub(crate) fn format_bench_markdown(
    report: &SingleStepBenchReport,
    latency_bridge: Option<&BenchLatencyBridge>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# SGS Single-Step Search Throughput & Latency-Bridge Report"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "- **Policy**: `{:?}`", report.policy);
    let _ = writeln!(
        out,
        "- **Position**: seed `{}` (turn `{}`, seat `{}`, root candidates `{}`)",
        report.seed, report.turn_count, report.seat.0, report.root_candidates
    );
    let _ = writeln!(
        out,
        "- **Measurement**: `{}` simulations on `{}` worker thread(s) in `{:.1} ms` (`{:.1} sims/sec`)",
        report.sims,
        report.worker_threads,
        report.elapsed.as_secs_f64() * 1000.0,
        report.sims_per_sec
    );
    if let Some(b) = latency_bridge {
        let _ = writeln!(
            out,
            "- **Online Latency-Bridge Gate**: {}",
            if b.passed { "PASS" } else { "FAIL" }
        );
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Online Budget | Required Sims | Projected Sims in Budget | Est. Time for Required Sims | Headroom | Status |"
        );
        let _ = writeln!(
            out,
            "|--------------:|--------------:|-------------------------:|----------------------------:|---------:|:------:|"
        );
        let _ = writeln!(
            out,
            "| {} ms | {} | {:.1} | {:.1} ms | {:.2}x | {} |",
            b.budget_ms,
            b.min_sims,
            b.projected_sims_in_budget,
            b.estimated_ms_for_min_sims,
            b.headroom_ratio,
            if b.passed { "PASS" } else { "FAIL" }
        );
    }
    out
}
