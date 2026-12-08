use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use sgs_ai::AiPreset;
use sgs_core::{GeneralId, SEAT_COUNT, general_def};
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_MAX_DRAW_RATE_PERCENT,
    DEFAULT_SMOKE_BASE_SEED, DEFAULT_SMOKE_GAMES, SimPolicy, SingleStepBenchConfig, SmokeConfig,
    run_single_step_bench, run_smoke_suite, scaled_min_general_appearances,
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
    /// Run fixed-seed headless 32-general self-play smoke with per-step invariants,
    /// zero-leakage, 32-general coverage floor, draw-rate cap, and JSON Replay round-trip
    /// bit-exact state_hash verification.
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
        /// Minimum appearance floor for each of the 32 generals (0 disables; omitted scales with --games).
        #[arg(long)]
        min_general_appearances: Option<u32>,
        /// Strict upper bound on DrawByTurnLimit percentage (0 disables; default 5 => strictly < 5%).
        #[arg(long, default_value_t = DEFAULT_MAX_DRAW_RATE_PERCENT)]
        max_draw_rate_percent: u8,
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
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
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
        } => {
            let ai_preset: AiPreset = preset.into();
            let sim_policy = match policy {
                CliPolicy::Random => SimPolicy::Random,
                CliPolicy::Heuristic => SimPolicy::Heuristic(ai_preset),
                CliPolicy::NoBelief => SimPolicy::NoBeliefSearch(ai_preset),
                CliPolicy::Ismcts => SimPolicy::Ismcts(ai_preset),
            };
            let started = Instant::now();
            let resolved_min_floor = match min_general_appearances {
                Some(0) => None,
                Some(n) => Some(n),
                None => match sim_policy {
                    SimPolicy::Random => scaled_min_general_appearances(games),
                    SimPolicy::Heuristic(_)
                    | SimPolicy::NoBeliefSearch(_)
                    | SimPolicy::Ismcts(_) => None,
                },
            };
            let resolved_max_draw_pct =
                (max_draw_rate_percent > 0).then_some(max_draw_rate_percent);
            let config = SmokeConfig {
                games,
                base_seed,
                policy: sim_policy,
                checkpoint_interval: (checkpoint_interval > 0).then_some(checkpoint_interval),
                max_actions_per_game: max_actions,
                min_general_appearances: resolved_min_floor,
                max_draw_rate_percent: resolved_max_draw_pct,
                sims_override: sims,
                threads,
            };
            match run_smoke_suite(config) {
                Ok(report) => {
                    let elapsed = started.elapsed();
                    let (min_gen, min_cnt) = report.min_general_appearances();
                    let (max_gen, max_cnt) = report.max_general_appearances();
                    println!(
                        "sgs-sim smoke PASS: policy={sim_policy:?} sims={:?} threads={:?} seats={SEAT_COUNT} games={} actions={} replays_verified={}/{} \
                         (lord_loyalist={} rebel={} renegade={} draw_limit={} [{:.2}%]) \
                         generals_min={}:{} generals_max={}:{} in {:.2}s",
                        sims,
                        threads,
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
                        elapsed.as_secs_f64()
                    );
                    let breakdown: Vec<String> = report
                        .general_appearances
                        .iter()
                        .enumerate()
                        .map(|(i, &cnt)| format!("{}={cnt}", general_def(GeneralId(i as u8)).code))
                        .collect();
                    println!("32-general appearances: {}", breakdown.join(", "));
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
        } => {
            let ai_preset: AiPreset = preset.into();
            let sim_policy = match policy {
                CliBenchPolicy::NoBelief => SimPolicy::NoBeliefSearch(ai_preset),
                CliBenchPolicy::Ismcts => SimPolicy::Ismcts(ai_preset),
            };
            let config = SingleStepBenchConfig {
                seed,
                policy: sim_policy,
                sims,
                warmup_sims,
                threads,
                min_turn,
            };
            match run_single_step_bench(config) {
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
