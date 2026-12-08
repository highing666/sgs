use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use sgs_ai::AiPreset;
use sgs_core::{GeneralId, SEAT_COUNT, general_def};
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MATCHUP_PAIRS, DEFAULT_MAX_ACTIONS_PER_GAME,
    DEFAULT_MAX_DRAW_RATE_PERCENT, DEFAULT_SMOKE_BASE_SEED, DEFAULT_SMOKE_GAMES,
    M5_HOLDOUT_TIER2_HEURISTIC_SEED_START, MatchupAllocation, MatchupConfig, MatchupReport,
    SeatAgentConfig, SimPolicy, SingleStepBenchConfig, SmokeConfig, SmokeReport, Tier2GateMode,
    default_min_general_appearances, default_weights_json, load_weights_from_path,
    run_matchup_suite, run_single_step_bench_with_weights, run_smoke_suite,
};

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliPolicy {
    Random,
    Heuristic,
    #[value(name = "no-belief")]
    NoBelief,
    Ismcts,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliAiPolicy {
    Heuristic,
    #[value(name = "no-belief")]
    NoBelief,
    Ismcts,
}

impl CliAiPolicy {
    fn to_sim_policy(self, preset: AiPreset) -> SimPolicy {
        match self {
            Self::Heuristic => SimPolicy::Heuristic(preset),
            Self::NoBelief => SimPolicy::NoBeliefSearch(preset),
            Self::Ismcts => SimPolicy::Ismcts(preset),
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliTier2Gate {
    Heuristic,
    #[value(name = "no-belief")]
    NoBelief,
}

impl From<CliTier2Gate> for Tier2GateMode {
    fn from(value: CliTier2Gate) -> Self {
        match value {
            CliTier2Gate::Heuristic => Tier2GateMode::VsHeuristic,
            CliTier2Gate::NoBelief => Tier2GateMode::VsNoBelief,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliBenchPolicy {
    #[value(name = "no-belief")]
    NoBelief,
    Ismcts,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliPreset {
    Fast,
    Standard,
    Master,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliOutputFormat {
    Text,
    Json,
    Markdown,
}

impl From<CliPreset> for AiPreset {
    fn from(value: CliPreset) -> Self {
        match value {
            CliPreset::Fast => AiPreset::Fast,
            CliPreset::Standard => AiPreset::Standard,
            CliPreset::Master => AiPreset::Master,
        }
    }
}

#[derive(Parser, Debug)]
#[command(name = "sgs-sim", about = "Headless simulator & benchmark CLI for SGS")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Output the compiled default `EvalWeights` JSON template (for `--weights` overrides).
    DumpWeights {
        /// Optional output file path (omitted prints pretty JSON to stdout).
        #[arg(long, short = 'o')]
        output: Option<PathBuf>,
    },
    /// Run fixed-seed headless 32-general self-play smoke / Tier 1 evaluation with per-step
    /// invariants, zero-leakage, 32-general coverage, three-faction win rates, Round-2-end hidden
    /// Role inference metrics, optional DrawByTurnLimit Replay archival, and JSON Replay
    /// round-trip bit-exact state_hash verification.
    Smoke {
        /// Number of complete 8-player matches to simulate.
        #[arg(long, default_value_t = DEFAULT_SMOKE_GAMES)]
        games: usize,
        /// Base deterministic seed (game i uses base_seed + i).
        #[arg(long, default_value_t = DEFAULT_SMOKE_BASE_SEED)]
        base_seed: u64,
        /// Action-selection policy (`random`, `heuristic`, `no-belief`, or `ismcts`).
        #[arg(long, value_enum, default_value_t = CliPolicy::Random)]
        policy: CliPolicy,
        /// AI preset when an AI policy (`heuristic`, `no-belief`, `ismcts`) is selected.
        #[arg(long, value_enum, default_value_t = CliPreset::Standard)]
        preset: CliPreset,
        /// Optional `FixedSimulations` override per AI decision (omitted uses preset default).
        #[arg(long)]
        sims: Option<u32>,
        /// Optional thread count override (per-decision Root-Parallel threads when `--games 1`,
        /// or game-level concurrent workers when `--games > 1`).
        #[arg(long)]
        threads: Option<usize>,
        /// Optional checkpoint hash interval in actions (0 disables checkpoints).
        #[arg(long, default_value_t = DEFAULT_CHECKPOINT_INTERVAL.unwrap_or(0))]
        checkpoint_interval: u32,
        /// Maximum action steps per match before flagging an infinite loop.
        #[arg(long, default_value_t = DEFAULT_MAX_ACTIONS_PER_GAME)]
        max_actions: usize,
        /// Minimum appearance floor for each of the 32 generals (0 disables; omitted uses strict
        /// floor for Random and `>= 1` for AI when `games >= 100`).
        #[arg(long)]
        min_general_appearances: Option<u32>,
        /// Strict upper bound on DrawByTurnLimit percentage (0 disables; default 5 => strictly < 5%).
        #[arg(long, default_value_t = DEFAULT_MAX_DRAW_RATE_PERCENT)]
        max_draw_rate_percent: u8,
        /// Optional path to a JSON file overriding `EvalWeights` for all 8 AI seats
        /// (missing fields inherit `EvalWeights::default()`).
        #[arg(long)]
        weights: Option<PathBuf>,
        /// Optional directory where any match ending in `DrawByTurnLimit` saves its full
        /// reproducible `Replay` JSON archive.
        #[arg(long)]
        save_draws: Option<PathBuf>,
        /// Optional `MatchConfig::turn_limit` override (omitted uses standard 200 turns).
        #[arg(long)]
        turn_limit: Option<u16>,
        /// Enforce all M5 Tier 1 ecology (`draw < 1%`, `LordTeam 40–50%`, `Rebel 45–55%`,
        /// `Renegade 5–12%`), 32-general (`> 0`), and Round-2-end hidden Role inference gates.
        #[arg(long)]
        tier1_gate: bool,
        /// Optional path to write the structured Tier 1 JSON report.
        #[arg(long)]
        json_out: Option<PathBuf>,
        /// Optional path to write the Tier 1 Markdown report.
        #[arg(long)]
        markdown_out: Option<PathBuf>,
        /// Stdout output format (`text`, `json`, or `markdown`).
        #[arg(long, value_enum, default_value_t = CliOutputFormat::Text)]
        format: CliOutputFormat,
    },
    /// Run controlled `3:4:1` seat-proportional faction-swap mirror matchups (M5 Tier 2) comparing
    /// Candidate vs Baseline across `LordTeam`, `Rebel`, and `Renegade` with exact one-sided
    /// paired McNemar / binomial sign testing and built-in Tier 2 acceptance gates.
    Matchup {
        /// Candidate policy (`ismcts`, `no-belief`, or `heuristic`).
        #[arg(long, value_enum, default_value_t = CliAiPolicy::Ismcts)]
        candidate: CliAiPolicy,
        /// Baseline policy (`ismcts`, `no-belief`, or `heuristic`).
        #[arg(long, value_enum, default_value_t = CliAiPolicy::Heuristic)]
        baseline: CliAiPolicy,
        /// Shared default AI preset for both Candidate and Baseline.
        #[arg(long, value_enum, default_value_t = CliPreset::Standard)]
        preset: CliPreset,
        /// Optional AI preset override for Candidate (omitted uses `--preset`).
        #[arg(long, value_enum)]
        candidate_preset: Option<CliPreset>,
        /// Optional AI preset override for Baseline (omitted uses `--preset`).
        #[arg(long, value_enum)]
        baseline_preset: Option<CliPreset>,
        /// Optional shared `FixedSimulations` override for both sides.
        #[arg(long)]
        sims: Option<u32>,
        /// Optional `FixedSimulations` override for Candidate (overrides `--sims`).
        #[arg(long)]
        candidate_sims: Option<u32>,
        /// Optional `FixedSimulations` override for Baseline (overrides `--sims`).
        #[arg(long)]
        baseline_sims: Option<u32>,
        /// Optional path to a JSON file overriding `EvalWeights` for Candidate seats.
        #[arg(long)]
        candidate_weights: Option<PathBuf>,
        /// Optional path to a JSON file overriding `EvalWeights` for Baseline seats.
        #[arg(long)]
        baseline_weights: Option<PathBuf>,
        /// Starting deterministic seed (pair `i` runs Game A and Game B on `seed_start + i`).
        #[arg(long, default_value_t = M5_HOLDOUT_TIER2_HEURISTIC_SEED_START)]
        seed_start: u64,
        /// Total mirror pairs allocated strictly in `3:4:1` ratio (must be a positive multiple of 8;
        /// default `400` => 150 LordTeam + 200 Rebel + 50 Renegade = 800 matches).
        #[arg(long)]
        pairs: Option<usize>,
        /// Explicit `LordTeam` mirror pair count (use instead of `--pairs`).
        #[arg(long)]
        lord_pairs: Option<usize>,
        /// Explicit `Rebel` mirror pair count (use instead of `--pairs`).
        #[arg(long)]
        rebel_pairs: Option<usize>,
        /// Explicit `Renegade` mirror pair count (use instead of `--pairs`).
        #[arg(long)]
        renegade_pairs: Option<usize>,
        /// Optional concurrent worker thread count.
        #[arg(long)]
        threads: Option<usize>,
        /// Optional checkpoint hash interval in actions (0 disables checkpoints).
        #[arg(long, default_value_t = DEFAULT_CHECKPOINT_INTERVAL.unwrap_or(0))]
        checkpoint_interval: u32,
        /// Maximum action steps per match before flagging an infinite loop.
        #[arg(long, default_value_t = DEFAULT_MAX_ACTIONS_PER_GAME)]
        max_actions: usize,
        /// Optional `MatchConfig::turn_limit` override (omitted uses standard 200 turns).
        #[arg(long)]
        turn_limit: Option<u16>,
        /// Optional directory where any match ending in `DrawByTurnLimit` saves its full
        /// reproducible `Replay` JSON archive.
        #[arg(long)]
        save_draws: Option<PathBuf>,
        /// Enforce built-in M5 Tier 2 acceptance gate (`heuristic` or `no-belief`).
        #[arg(long, value_enum)]
        tier2_gate: Option<CliTier2Gate>,
        /// Optional path to write the structured Tier 2 JSON report.
        #[arg(long)]
        json_out: Option<PathBuf>,
        /// Optional path to write the Tier 2 Markdown report.
        #[arg(long)]
        markdown_out: Option<PathBuf>,
        /// Stdout output format (`text`, `json`, or `markdown`).
        #[arg(long, value_enum, default_value_t = CliOutputFormat::Text)]
        format: CliOutputFormat,
    },
    /// Measure deterministic single-step Root-Parallel SO-ISMCTS throughput (`sims/sec`) on a
    /// real mid-game `PlayPhase` decision reached from `--seed`, with optional online
    /// `ai_max_think_ms` latency-bridge assertion.
    Bench {
        /// Deterministic seed for advancing to the mid-game benchmark position.
        #[arg(long, default_value_t = DEFAULT_SMOKE_BASE_SEED)]
        seed: u64,
        /// Search policy (`ismcts` or `no-belief`).
        #[arg(long, value_enum, default_value_t = CliBenchPolicy::Ismcts)]
        policy: CliBenchPolicy,
        /// AI preset controlling Top-K breadth and default worker thread count.
        #[arg(long, value_enum, default_value_t = CliPreset::Standard)]
        preset: CliPreset,
        /// Number of `FixedSimulations` to time in the benchmark decision.
        #[arg(long, default_value_t = 4_096)]
        sims: u32,
        /// Warmup simulations run before timing starts.
        #[arg(long, default_value_t = 128)]
        warmup_sims: u32,
        /// Optional per-decision Root-Parallel worker thread count override.
        #[arg(long)]
        threads: Option<usize>,
        /// Minimum turn counter before selecting a multi-candidate `PlayPhase` position.
        #[arg(long, default_value_t = 4)]
        min_turn: u16,
        /// Optional path to a JSON file overriding `EvalWeights`.
        #[arg(long)]
        weights: Option<PathBuf>,
        /// Online wall-clock budget in milliseconds (`ai_max_think_ms`, e.g. `2500` for `Standard`).
        /// Setting `--budget-ms`, `--min-sims`, or `--assert-bridge` enables the latency-bridge gate.
        #[arg(long)]
        budget_ms: Option<u64>,
        /// Minimum simulations required to complete within `--budget-ms` (e.g. `512` for `Standard`).
        #[arg(long)]
        min_sims: Option<u32>,
        /// Enforce the preset's default online latency bridge (`default_time_cap_ms` / `default_simulations`).
        #[arg(long)]
        assert_bridge: bool,
        /// Optional path to write the structured JSON benchmark report.
        #[arg(long)]
        json_out: Option<PathBuf>,
        /// Optional path to write the Markdown benchmark report.
        #[arg(long)]
        markdown_out: Option<PathBuf>,
        /// Stdout output format (`text`, `json`, or `markdown`).
        #[arg(long, value_enum, default_value_t = CliOutputFormat::Text)]
        format: CliOutputFormat,
    },
}

fn write_file_with_parent(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create directory {}: {err}", parent.display()))?;
    }
    std::fs::write(path, content)
        .map_err(|err| format!("failed to write {}: {err}", path.display()))
}

fn print_text_smoke_report(
    report: &SmokeReport,
    sim_policy: SimPolicy,
    sims: Option<u32>,
    threads: Option<usize>,
    elapsed_secs: f64,
) {
    let (min_gen, min_cnt) = report.min_general_appearances();
    let (max_gen, max_cnt) = report.max_general_appearances();
    let rates = report.faction_win_rates();
    println!(
        "sgs-sim smoke PASS: policy={sim_policy:?} sims={sims:?} threads={threads:?} seats={SEAT_COUNT} games={} actions={} replays_verified={}/{} \
         (lord_loyalist={} rebel={} renegade={} draw_limit={} [{:.2}%]) \
         generals_min={}:{} generals_max={}:{} in {:.2}s",
        report.games_run,
        report.total_actions,
        report.replays_verified,
        report.games_run,
        report.lord_loyalist_wins,
        report.rebel_wins,
        report.renegade_wins,
        report.draws_by_turn_limit,
        report.draw_rate_pct(),
        general_def(min_gen).code,
        min_cnt,
        general_def(max_gen).code,
        max_cnt,
        elapsed_secs
    );
    println!(
        "faction_win_rates (of total={}): LordTeam={:.2}% Rebel={:.2}% Renegade={:.2}% Draw={:.2}%",
        report.games_run, rates.lord_team_pct, rates.rebel_pct, rates.renegade_pct, rates.draw_pct
    );
    if !report.saved_draw_replays.is_empty() {
        println!(
            "saved_draw_replays: {} file(s)",
            report.saved_draw_replays.len()
        );
    }
    if let Some(belief) = &report.round2_belief {
        let p = &belief.primary_lord;
        let s = &belief.secondary_non_lord;
        let p_auroc = p
            .loyalist_vs_rebel_auroc
            .map(|a| format!("{:.4} (p={:.3e})", a.auroc, a.p_value))
            .unwrap_or_else(|| "N/A".to_string());
        let s_auroc = s
            .loyalist_vs_rebel_auroc
            .map(|a| format!("{:.4} (p={:.3e})", a.auroc, a.p_value))
            .unwrap_or_else(|| "N/A".to_string());
        println!(
            "round2_belief: evaluated={} early_finish={}",
            belief.matches_evaluated, belief.early_finish_matches
        );
        println!(
            "  primary_lord: top1={}/{} ({:.2}%, lift_unif={:+.2}%, lift_maj={:+.2}%, p={:.3e}) auroc={} perm105_ll={:.4} ({:+.4}) brier={:.4} ({:+.4})",
            p.top1_correct,
            p.evaluated_targets,
            p.top1_accuracy * 100.0,
            p.lift_vs_uniform * 100.0,
            p.lift_vs_majority * 100.0,
            p.top1_p_value_vs_majority,
            p_auroc,
            p.mean_log_likelihood,
            p.log_likelihood_gain,
            p.mean_brier,
            p.brier_improvement
        );
        println!(
            "  secondary_non_lord: top1={}/{} ({:.2}%, lift_unif={:+.2}%, lift_maj={:+.2}%, p={:.3e}) auroc={} perm105_ll={:.4} ({:+.4}) brier={:.4} ({:+.4})",
            s.top1_correct,
            s.evaluated_targets,
            s.top1_accuracy * 100.0,
            s.lift_vs_uniform * 100.0,
            s.lift_vs_majority * 100.0,
            s.top1_p_value_vs_majority,
            s_auroc,
            s.mean_log_likelihood,
            s.log_likelihood_gain,
            s.mean_brier,
            s.brier_improvement
        );
    }
    let breakdown: Vec<String> = report
        .general_appearances
        .iter()
        .enumerate()
        .map(|(i, &cnt)| format!("{}={cnt}", general_def(GeneralId(i as u8)).code))
        .collect();
    println!("32-general appearances: {}", breakdown.join(", "));
    if sim_policy.ai_config().is_some() {
        println!("\n32-general pick-rate & win-rate diagnostics:");
        print!("{}", report.format_general_table());
    }
}

fn print_text_matchup_report(report: &MatchupReport, cfg: &MatchupConfig, elapsed_secs: f64) {
    println!(
        "sgs-sim matchup PASS: candidate={:?} (sims={:?}) vs baseline={:?} (sims={:?}) pairs={} games={} replays_verified={}/{} identical_drafts={}/{} in {:.2}s",
        cfg.candidate.policy,
        cfg.candidate.sims_override,
        cfg.baseline.policy,
        cfg.baseline.sims_override,
        report.total_pairs,
        report.total_games,
        report.replays_verified,
        report.total_games,
        report.identical_draft_pairs,
        report.total_pairs,
        elapsed_secs
    );
    for (label, s) in [
        ("Pooled  ", &report.overall),
        ("LordTeam", &report.lord_team),
        ("Rebel   ", &report.rebel),
        ("Renegade", &report.renegade),
    ] {
        println!(
            "  {label}: pairs={:>3} n10={:>3} n01={:>3} n11={:>3} n00={:>3} cand={:>6.2}% base={:>6.2}% delta={:>+6.2}% p={:.4e} p_reg={:.4e}",
            s.pairs,
            s.n10,
            s.n01,
            s.n11,
            s.n00,
            s.candidate_win_rate * 100.0,
            s.baseline_win_rate * 100.0,
            s.net_delta * 100.0,
            s.p_value,
            s.regression_p_value
        );
    }
    if let Some(mode) = cfg.tier2_gate {
        let eval = report.evaluate_tier2_gate(mode);
        if let Some(p01) = eval.target_p01_met {
            println!(
                "tier2_gate ({}): {} (target p < 0.01: {})",
                mode.label(),
                if eval.all_passed { "PASS" } else { "FAIL" },
                if p01 { "MET" } else { "not met" }
            );
        } else {
            println!(
                "tier2_gate ({}): {}",
                mode.label(),
                if eval.all_passed { "PASS" } else { "FAIL" }
            );
        }
    }
    if !report.saved_draw_replays.is_empty() {
        println!(
            "saved_draw_replays: {} file(s)",
            report.saved_draw_replays.len()
        );
    }
}

fn resolve_matchup_allocation(
    pairs: Option<usize>,
    lord_pairs: Option<usize>,
    rebel_pairs: Option<usize>,
    renegade_pairs: Option<usize>,
) -> Result<MatchupAllocation, String> {
    let any_explicit = lord_pairs.is_some() || rebel_pairs.is_some() || renegade_pairs.is_some();
    if pairs.is_some() && any_explicit {
        return Err(
            "cannot combine `--pairs` with explicit `--lord-pairs`/`--rebel-pairs`/`--renegade-pairs`"
                .to_string(),
        );
    }
    if any_explicit {
        MatchupAllocation::custom(
            lord_pairs.unwrap_or(0),
            rebel_pairs.unwrap_or(0),
            renegade_pairs.unwrap_or(0),
        )
        .map_err(|err| err.to_string())
    } else {
        MatchupAllocation::proportional(pairs.unwrap_or(DEFAULT_MATCHUP_PAIRS))
            .map_err(|err| err.to_string())
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::DumpWeights { output } => match default_weights_json() {
            Ok(json) => {
                if let Some(path) = output {
                    if let Err(err) = write_file_with_parent(&path, &format!("{json}\n")) {
                        eprintln!("sgs-sim dump-weights FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                } else {
                    println!("{json}");
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("sgs-sim dump-weights FAIL: {err}");
                ExitCode::FAILURE
            }
        },
        Command::Smoke {
            games,
            base_seed,
            policy,
            preset,
            sims,
            threads,
            checkpoint_interval,
            max_actions,
            min_general_appearances,
            max_draw_rate_percent,
            weights,
            save_draws,
            turn_limit,
            tier1_gate,
            json_out,
            markdown_out,
            format,
        } => {
            let ai_preset: AiPreset = preset.into();
            let sim_policy = match policy {
                CliPolicy::Random => SimPolicy::Random,
                CliPolicy::Heuristic => SimPolicy::Heuristic(ai_preset),
                CliPolicy::NoBelief => SimPolicy::NoBeliefSearch(ai_preset),
                CliPolicy::Ismcts => SimPolicy::Ismcts(ai_preset),
            };
            let loaded_weights = match weights.as_deref() {
                Some(path) => match load_weights_from_path(path) {
                    Ok(w) => Some(w),
                    Err(err) => {
                        eprintln!("sgs-sim smoke FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };
            let started = Instant::now();
            let resolved_min_floor = match min_general_appearances {
                Some(0) => None,
                Some(n) => Some(n),
                None => default_min_general_appearances(sim_policy, games),
            };
            let resolved_max_draw_pct =
                (max_draw_rate_percent > 0).then_some(max_draw_rate_percent);
            // Run matches with post-suite gates deferred until after optional JSON/Markdown
            // diagnostic artifacts are written so operators always keep auditable reports on failure.
            let run_config = SmokeConfig {
                games,
                base_seed,
                policy: sim_policy,
                checkpoint_interval: (checkpoint_interval > 0).then_some(checkpoint_interval),
                max_actions_per_game: max_actions,
                min_general_appearances: None,
                max_draw_rate_percent: None,
                sims_override: sims,
                threads,
                weights: loaded_weights,
                save_draws_dir: save_draws,
                turn_limit,
                enforce_tier1_gates: false,
            };
            let gate_config = SmokeConfig {
                min_general_appearances: resolved_min_floor,
                max_draw_rate_percent: resolved_max_draw_pct,
                enforce_tier1_gates: tier1_gate,
                ..run_config.clone()
            };
            match run_smoke_suite(run_config) {
                Ok(report) => {
                    let elapsed = started.elapsed();
                    let json_report = report.to_json_report(sim_policy, sims);
                    let json_pretty = match serde_json::to_string_pretty(&json_report) {
                        Ok(s) => s,
                        Err(err) => {
                            eprintln!("sgs-sim smoke FAIL: failed to serialize JSON report: {err}");
                            return ExitCode::FAILURE;
                        }
                    };
                    let markdown_text = report.format_markdown(sim_policy, sims);

                    if let Some(path) = json_out.as_deref()
                        && let Err(err) = write_file_with_parent(path, &format!("{json_pretty}\n"))
                    {
                        eprintln!("sgs-sim smoke FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                    if let Some(path) = markdown_out.as_deref()
                        && let Err(err) = write_file_with_parent(path, &markdown_text)
                    {
                        eprintln!("sgs-sim smoke FAIL: {err}");
                        return ExitCode::FAILURE;
                    }

                    if let Err(err) = report.validate_gates(&gate_config) {
                        match format {
                            CliOutputFormat::Json => println!("{json_pretty}"),
                            CliOutputFormat::Markdown => print!("{markdown_text}"),
                            CliOutputFormat::Text => {}
                        }
                        eprintln!("sgs-sim smoke FAIL: {err}");
                        return ExitCode::FAILURE;
                    }

                    match format {
                        CliOutputFormat::Text => print_text_smoke_report(
                            &report,
                            sim_policy,
                            sims,
                            threads,
                            elapsed.as_secs_f64(),
                        ),
                        CliOutputFormat::Json => println!("{json_pretty}"),
                        CliOutputFormat::Markdown => print!("{markdown_text}"),
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("sgs-sim smoke FAIL: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Matchup {
            candidate,
            baseline,
            preset,
            candidate_preset,
            baseline_preset,
            sims,
            candidate_sims,
            baseline_sims,
            candidate_weights,
            baseline_weights,
            seed_start,
            pairs,
            lord_pairs,
            rebel_pairs,
            renegade_pairs,
            threads,
            checkpoint_interval,
            max_actions,
            turn_limit,
            save_draws,
            tier2_gate,
            json_out,
            markdown_out,
            format,
        } => {
            let allocation =
                match resolve_matchup_allocation(pairs, lord_pairs, rebel_pairs, renegade_pairs) {
                    Ok(a) => a,
                    Err(err) => {
                        eprintln!("sgs-sim matchup FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                };
            let cand_w = match candidate_weights.as_deref() {
                Some(path) => match load_weights_from_path(path) {
                    Ok(w) => Some(w),
                    Err(err) => {
                        eprintln!("sgs-sim matchup FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };
            let base_w = match baseline_weights.as_deref() {
                Some(path) => match load_weights_from_path(path) {
                    Ok(w) => Some(w),
                    Err(err) => {
                        eprintln!("sgs-sim matchup FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };

            let shared_preset: AiPreset = preset.into();
            let cand_preset: AiPreset = candidate_preset.map(Into::into).unwrap_or(shared_preset);
            let base_preset: AiPreset = baseline_preset.map(Into::into).unwrap_or(shared_preset);
            let gate_mode: Option<Tier2GateMode> = tier2_gate.map(Into::into);

            // Defer gate failure until after JSON/Markdown diagnostic artifacts are written.
            let run_cfg = MatchupConfig {
                candidate: SeatAgentConfig {
                    policy: candidate.to_sim_policy(cand_preset),
                    sims_override: candidate_sims.or(sims),
                    weights: cand_w,
                },
                baseline: SeatAgentConfig {
                    policy: baseline.to_sim_policy(base_preset),
                    sims_override: baseline_sims.or(sims),
                    weights: base_w,
                },
                allocation,
                seed_start,
                threads,
                checkpoint_interval: (checkpoint_interval > 0).then_some(checkpoint_interval),
                max_actions_per_game: max_actions,
                save_draws_dir: save_draws,
                turn_limit,
                tier2_gate: None,
            };
            let report_cfg = MatchupConfig {
                tier2_gate: gate_mode,
                ..run_cfg.clone()
            };

            let started = Instant::now();
            match run_matchup_suite(run_cfg) {
                Ok(report) => {
                    let elapsed = started.elapsed();
                    let json_report = report.to_json_report(&report_cfg);
                    let json_pretty = match serde_json::to_string_pretty(&json_report) {
                        Ok(s) => s,
                        Err(err) => {
                            eprintln!(
                                "sgs-sim matchup FAIL: failed to serialize JSON report: {err}"
                            );
                            return ExitCode::FAILURE;
                        }
                    };
                    let markdown_text = report.format_markdown(&report_cfg);

                    if let Some(path) = json_out.as_deref()
                        && let Err(err) = write_file_with_parent(path, &format!("{json_pretty}\n"))
                    {
                        eprintln!("sgs-sim matchup FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                    if let Some(path) = markdown_out.as_deref()
                        && let Err(err) = write_file_with_parent(path, &markdown_text)
                    {
                        eprintln!("sgs-sim matchup FAIL: {err}");
                        return ExitCode::FAILURE;
                    }

                    if let Some(mode) = gate_mode
                        && let Err(err) = report.validate_gate(mode)
                    {
                        match format {
                            CliOutputFormat::Json => println!("{json_pretty}"),
                            CliOutputFormat::Markdown => print!("{markdown_text}"),
                            CliOutputFormat::Text => {}
                        }
                        eprintln!("sgs-sim matchup FAIL: {err}");
                        return ExitCode::FAILURE;
                    }

                    match format {
                        CliOutputFormat::Text => {
                            print_text_matchup_report(&report, &report_cfg, elapsed.as_secs_f64());
                        }
                        CliOutputFormat::Json => println!("{json_pretty}"),
                        CliOutputFormat::Markdown => print!("{markdown_text}"),
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("sgs-sim matchup FAIL: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Bench {
            seed,
            policy,
            preset,
            sims,
            warmup_sims,
            threads,
            min_turn,
            weights,
            budget_ms,
            min_sims,
            assert_bridge,
            json_out,
            markdown_out,
            format,
        } => {
            let ai_preset: AiPreset = preset.into();
            let sim_policy = match policy {
                CliBenchPolicy::NoBelief => SimPolicy::NoBeliefSearch(ai_preset),
                CliBenchPolicy::Ismcts => SimPolicy::Ismcts(ai_preset),
            };
            let loaded_weights = match weights.as_deref() {
                Some(path) => match load_weights_from_path(path) {
                    Ok(w) => Some(w),
                    Err(err) => {
                        eprintln!("sgs-sim bench FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };
            let bridge_spec = if assert_bridge || budget_ms.is_some() || min_sims.is_some() {
                Some((
                    budget_ms.unwrap_or_else(|| ai_preset.default_time_cap_ms()),
                    min_sims.unwrap_or_else(|| ai_preset.default_simulations()),
                ))
            } else {
                None
            };
            let config = SingleStepBenchConfig {
                seed,
                policy: sim_policy,
                sims,
                warmup_sims,
                threads,
                min_turn,
            };
            match run_single_step_bench_with_weights(config, loaded_weights.as_ref()) {
                Ok(report) => {
                    let bridge = bridge_spec
                        .map(|(b_ms, m_sims)| report.evaluate_latency_bridge(b_ms, m_sims));
                    let json_report = report.to_json_report(bridge.clone());
                    let json_pretty = match serde_json::to_string_pretty(&json_report) {
                        Ok(s) => s,
                        Err(err) => {
                            eprintln!("sgs-sim bench FAIL: failed to serialize JSON report: {err}");
                            return ExitCode::FAILURE;
                        }
                    };
                    let markdown_text = report.format_markdown(bridge.as_ref());

                    if let Some(path) = json_out.as_deref()
                        && let Err(err) = write_file_with_parent(path, &format!("{json_pretty}\n"))
                    {
                        eprintln!("sgs-sim bench FAIL: {err}");
                        return ExitCode::FAILURE;
                    }
                    if let Some(path) = markdown_out.as_deref()
                        && let Err(err) = write_file_with_parent(path, &markdown_text)
                    {
                        eprintln!("sgs-sim bench FAIL: {err}");
                        return ExitCode::FAILURE;
                    }

                    if let Some((b_ms, m_sims)) = bridge_spec
                        && let Err(err) = report.validate_latency_bridge(b_ms, m_sims)
                    {
                        match format {
                            CliOutputFormat::Json => println!("{json_pretty}"),
                            CliOutputFormat::Markdown => print!("{markdown_text}"),
                            CliOutputFormat::Text => {}
                        }
                        eprintln!("sgs-sim bench FAIL: {err}");
                        return ExitCode::FAILURE;
                    }

                    match format {
                        CliOutputFormat::Text => {
                            if let Some(b) = &bridge {
                                println!(
                                    "sgs-sim bench PASS: policy={:?} seed={} turn={} seat={} root_candidates={} sims={} threads={} elapsed={:.3}s throughput={:.1} sims/sec bridge={:.1}/{} sims in {}ms ({:.2}x headroom) action={:?}",
                                    report.policy,
                                    report.seed,
                                    report.turn_count,
                                    report.seat.0,
                                    report.root_candidates,
                                    report.sims,
                                    report.worker_threads,
                                    report.elapsed.as_secs_f64(),
                                    report.sims_per_sec,
                                    b.projected_sims_in_budget,
                                    b.min_sims,
                                    b.budget_ms,
                                    b.headroom_ratio,
                                    report.chosen_action
                                );
                            } else {
                                println!(
                                    "sgs-sim bench PASS: policy={:?} seed={} turn={} seat={} root_candidates={} sims={} threads={} elapsed={:.3}s throughput={:.1} sims/sec action={:?}",
                                    report.policy,
                                    report.seed,
                                    report.turn_count,
                                    report.seat.0,
                                    report.root_candidates,
                                    report.sims,
                                    report.worker_threads,
                                    report.elapsed.as_secs_f64(),
                                    report.sims_per_sec,
                                    report.chosen_action
                                );
                            }
                        }
                        CliOutputFormat::Json => println!("{json_pretty}"),
                        CliOutputFormat::Markdown => print!("{markdown_text}"),
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("sgs-sim bench FAIL: {err}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
