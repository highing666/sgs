use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use sgs_ai::{AiPreset, choose_action};
use sgs_core::SEAT_COUNT;
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_SMOKE_BASE_SEED,
    DEFAULT_SMOKE_GAMES, SmokeConfig, run_smoke_suite,
};

#[derive(Parser, Debug)]
#[command(name = "sgs-sim", about = "Headless simulator & benchmark CLI for SGS")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run fixed-seed headless random self-play smoke with per-step invariants, zero-leakage,
    /// and JSON Replay round-trip bit-exact state_hash verification.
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
        } => {
            let _ = choose_action(AiPreset::Standard);
            let started = Instant::now();
            let config = SmokeConfig {
                games,
                base_seed,
                checkpoint_interval: (checkpoint_interval > 0).then_some(checkpoint_interval),
                max_actions_per_game: max_actions,
            };
            match run_smoke_suite(config) {
                Ok(report) => {
                    let elapsed = started.elapsed();
                    println!(
                        "sgs-sim smoke PASS: seats={SEAT_COUNT} games={} actions={} replays_verified={} \
                         (lord_loyalist={} rebel={} renegade={} draw_limit={}) in {:.2}s",
                        report.games_run,
                        report.total_actions,
                        report.replays_verified,
                        report.lord_loyalist_wins,
                        report.rebel_wins,
                        report.renegade_wins,
                        report.draws_by_turn_limit,
                        elapsed.as_secs_f64()
                    );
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
