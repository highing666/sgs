use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_SMOKE_BASE_SEED,
    DEFAULT_SMOKE_GAMES, SmokeConfig, run_single_random_game, run_smoke_suite,
};

#[test]
fn smoke_100_games_fixed_seed_invariants_zero_leakage_and_replay_roundtrip() {
    let config = SmokeConfig {
        games: DEFAULT_SMOKE_GAMES,
        base_seed: DEFAULT_SMOKE_BASE_SEED,
        ..SmokeConfig::default()
    };

    let report = run_smoke_suite(config).expect("100-game fixed-seed headless smoke must succeed");

    assert_eq!(report.games_run, DEFAULT_SMOKE_GAMES);
    assert_eq!(report.replays_verified, DEFAULT_SMOKE_GAMES);
    assert_eq!(report.summaries.len(), DEFAULT_SMOKE_GAMES);
    assert_eq!(
        report.lord_loyalist_wins
            + report.rebel_wins
            + report.renegade_wins
            + report.draws_by_turn_limit,
        DEFAULT_SMOKE_GAMES
    );
    assert!(report.total_actions > DEFAULT_SMOKE_GAMES * 8);
    // Verify deterministic seed ordering in summaries
    for (idx, summary) in report.summaries.iter().enumerate() {
        assert_eq!(
            summary.seed,
            DEFAULT_SMOKE_BASE_SEED.wrapping_add(idx as u64)
        );
        assert!(summary.replay_bytes > 0);
    }
}

#[test]
fn single_random_game_is_bit_exact_deterministic_across_runs() {
    let a = run_single_random_game(
        DEFAULT_SMOKE_BASE_SEED,
        DEFAULT_CHECKPOINT_INTERVAL,
        DEFAULT_MAX_ACTIONS_PER_GAME,
    )
    .expect("first run succeeds");
    let b = run_single_random_game(
        DEFAULT_SMOKE_BASE_SEED,
        DEFAULT_CHECKPOINT_INTERVAL,
        DEFAULT_MAX_ACTIONS_PER_GAME,
    )
    .expect("second run succeeds");
    assert_eq!(a, b);
}
