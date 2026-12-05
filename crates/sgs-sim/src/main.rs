use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use sgs_ai::{AiPreset, choose_action};
use sgs_core::{GeneralId, SEAT_COUNT, general_def};
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_MAX_DRAW_RATE_PERCENT,
    DEFAULT_SMOKE_BASE_SEED, DEFAULT_SMOKE_GAMES, SmokeConfig, run_smoke_suite,
    scaled_min_general_appearances,
};

#[derive(Parser, Debug)]
#[command(name = "sgs-sim", about = "Headless simulator & benchmark CLI for SGS")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run fixed-seed headless 32-general random self-play smoke with per-step invariants,
    /// zero-leakage, 32-general coverage floor, draw-rate cap, and JSON Replay round-trip
    /// bit-exact state_hash verification.
    Smoke {
        /// Number of complete 8-player matches to simulate.
        #[arg(long, default_value_t = DEFAULT_SMOKE_GAMES)]
        games: usize,
        /// Base deterministic seed (game i uses base_seed + i).
        #[arg(long, default_value_t = DEFAULT_SMOKE_BASE_SEED)]
        base_seed: u64,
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
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Smoke {
            games,
            base_seed,
            checkpoint_interval,
            max_actions,
            min_general_appearances,
            max_draw_rate_percent,
        } => {
            let _ = choose_action(AiPreset::Standard);
            let started = Instant::now();
            let resolved_min_floor = match min_general_appearances {
                Some(0) => None,
                Some(n) => Some(n),
                None => scaled_min_general_appearances(games),
            };
            let resolved_max_draw_pct =
                (max_draw_rate_percent > 0).then_some(max_draw_rate_percent);
            let config = SmokeConfig {
                games,
                base_seed,
                checkpoint_interval: (checkpoint_interval > 0).then_some(checkpoint_interval),
                max_actions_per_game: max_actions,
                min_general_appearances: resolved_min_floor,
                max_draw_rate_percent: resolved_max_draw_pct,
            };
            match run_smoke_suite(config) {
                Ok(report) => {
                    let elapsed = started.elapsed();
                    let (min_gen, min_cnt) = report.min_general_appearances();
                    let (max_gen, max_cnt) = report.max_general_appearances();
                    println!(
                        "sgs-sim smoke PASS: seats={SEAT_COUNT} games={} actions={} replays_verified={}/{} \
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
    }
}
