use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use sgs_ai::AiPreset;
use sgs_core::{GeneralId, SEAT_COUNT, general_def};
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_MAX_DRAW_RATE_PERCENT,
    DEFAULT_SMOKE_BASE_SEED, DEFAULT_SMOKE_GAMES, SimPolicy, SingleStepBenchConfig, SmokeConfig,
    SmokeReport, default_min_general_appearances, default_weights_json, load_weights_from_path,
    run_single_step_bench_with_weights, run_smoke_suite,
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
    /// Measure deterministic single-step Root-Parallel SO-ISMCTS throughput (`sims/sec`) on a
    /// real mid-game `PlayPhase` decision reached from `--seed`.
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
        Command::Bench {
            seed,
            policy,
            preset,
            sims,
            warmup_sims,
            threads,
            min_turn,
            weights,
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
