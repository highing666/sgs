use clap::{Parser, Subcommand};
use sgs_ai::{AiPreset, choose_action};
use sgs_core::SEAT_COUNT;

#[derive(Parser, Debug)]
#[command(name = "sgs-sim", about = "Headless simulator & benchmark CLI for SGS")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run a minimal M0 wiring smoke check across sgs-core and sgs-ai.
    Smoke,
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Smoke => {
            let action = choose_action(AiPreset::Standard);
            println!(
                "sgs-sim smoke ok (seats={}, sample_action={action:?})",
                SEAT_COUNT
            );
        }
    }
}
