use sgs_core::SEAT_COUNT;
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_MAX_DRAW_RATE_PERCENT,
    DEFAULT_SMOKE_BASE_SEED, SmokeConfig, run_single_random_game, run_smoke_suite,
    scaled_min_general_appearances,
};

const FAST_SMOKE_GAMES: usize = 100;

#[test]
fn smoke_100_games_fixed_seed_invariants_zero_leakage_and_replay_roundtrip() {
    let config = SmokeConfig {
        games: FAST_SMOKE_GAMES,
        base_seed: DEFAULT_SMOKE_BASE_SEED,
        min_general_appearances: scaled_min_general_appearances(FAST_SMOKE_GAMES),
        max_draw_rate_percent: Some(DEFAULT_MAX_DRAW_RATE_PERCENT),
        ..SmokeConfig::default()
    };

    let report = run_smoke_suite(config).expect("100-game fixed-seed headless smoke must succeed");

    assert_eq!(report.games_run, FAST_SMOKE_GAMES);
    assert_eq!(report.replays_verified, FAST_SMOKE_GAMES);
    assert_eq!(report.summaries.len(), FAST_SMOKE_GAMES);
    assert_eq!(
        report.lord_loyalist_wins
            + report.rebel_wins
            + report.renegade_wins
            + report.draws_by_turn_limit,
        FAST_SMOKE_GAMES
    );
    assert!(report.total_actions > FAST_SMOKE_GAMES * 8);
    assert_eq!(
        report.general_appearances.iter().sum::<u32>(),
        (FAST_SMOKE_GAMES as u32) * u32::from(SEAT_COUNT)
    );
    let (_, min_appearances) = report.min_general_appearances();
    assert!(
        min_appearances >= scaled_min_general_appearances(FAST_SMOKE_GAMES).unwrap_or(0),
        "all 32 generals must meet the scaled 100-game appearance floor, got min={min_appearances}"
    );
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
