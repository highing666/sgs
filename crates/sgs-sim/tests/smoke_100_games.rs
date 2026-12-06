use sgs_ai::AiPreset;
use sgs_core::SEAT_COUNT;
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_MAX_DRAW_RATE_PERCENT,
    DEFAULT_SMOKE_BASE_SEED, SimPolicy, SmokeConfig, run_single_game, run_single_random_game,
    run_smoke_suite, scaled_min_general_appearances,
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

#[test]
fn heuristic_100_games_fixed_seed_zero_cheat_replay_bit_exact_and_low_draw_rate() {
    let heuristic_cfg = SmokeConfig {
        games: FAST_SMOKE_GAMES,
        base_seed: DEFAULT_SMOKE_BASE_SEED,
        policy: SimPolicy::Heuristic(AiPreset::Standard),
        min_general_appearances: None,
        max_draw_rate_percent: Some(DEFAULT_MAX_DRAW_RATE_PERCENT),
        ..SmokeConfig::default()
    };

    let heuristic_report = run_smoke_suite(heuristic_cfg)
        .expect("100-game fixed-seed 8x Heuristic AI suite must succeed");

    assert_eq!(heuristic_report.games_run, FAST_SMOKE_GAMES);
    assert_eq!(heuristic_report.replays_verified, FAST_SMOKE_GAMES);
    assert_eq!(heuristic_report.summaries.len(), FAST_SMOKE_GAMES);
    assert_eq!(
        heuristic_report.lord_loyalist_wins
            + heuristic_report.rebel_wins
            + heuristic_report.renegade_wins
            + heuristic_report.draws_by_turn_limit,
        FAST_SMOKE_GAMES
    );
    assert_eq!(
        heuristic_report.general_appearances.iter().sum::<u32>(),
        (FAST_SMOKE_GAMES as u32) * u32::from(SEAT_COUNT)
    );
    // Every one of the 32 generals should be exercised across the 100-game suite
    let (min_gen, min_cnt) = heuristic_report.min_general_appearances();
    assert!(
        min_cnt >= 1,
        "all 32 generals must appear in 100 Heuristic games; {min_gen:?} appeared {min_cnt} times"
    );

    // Compare draw rate against Random baseline on the exact same 100 seeds
    let random_cfg = SmokeConfig {
        games: FAST_SMOKE_GAMES,
        base_seed: DEFAULT_SMOKE_BASE_SEED,
        policy: SimPolicy::Random,
        min_general_appearances: None,
        max_draw_rate_percent: None,
        ..SmokeConfig::default()
    };
    let random_report = run_smoke_suite(random_cfg).expect("100-game random baseline must succeed");

    assert!(
        heuristic_report.draws_by_turn_limit < random_report.draws_by_turn_limit
            || heuristic_report.draws_by_turn_limit == 0,
        "Heuristic AI draw rate ({}/{} = {:.2}%) must be strictly lower than Random ({}/{} = {:.2}%) or 0%",
        heuristic_report.draws_by_turn_limit,
        FAST_SMOKE_GAMES,
        heuristic_report.draw_rate_pct(),
        random_report.draws_by_turn_limit,
        FAST_SMOKE_GAMES,
        random_report.draw_rate_pct(),
    );

    // Verify bit-exact determinism for Heuristic single-game runs
    let h1 = run_single_game(
        DEFAULT_SMOKE_BASE_SEED,
        SimPolicy::Heuristic(AiPreset::Standard),
        DEFAULT_CHECKPOINT_INTERVAL,
        DEFAULT_MAX_ACTIONS_PER_GAME,
    )
    .expect("first heuristic run succeeds");
    let h2 = run_single_game(
        DEFAULT_SMOKE_BASE_SEED,
        SimPolicy::Heuristic(AiPreset::Standard),
        DEFAULT_CHECKPOINT_INTERVAL,
        DEFAULT_MAX_ACTIONS_PER_GAME,
    )
    .expect("second heuristic run succeeds");
    assert_eq!(h1, h2);
}
