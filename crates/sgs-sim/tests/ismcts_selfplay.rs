use sgs_ai::AiPreset;
use sgs_core::SEAT_COUNT;
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, SimPolicy, SingleStepBenchConfig,
    SmokeConfig, run_single_game_with_options, run_single_step_bench, run_smoke_suite,
};

#[test]
fn ismcts_and_no_belief_fixed_seed_selfplay_enforces_invariants_zero_leakage_and_replay_parity() {
    for policy in [
        SimPolicy::Ismcts(AiPreset::Fast),
        SimPolicy::NoBeliefSearch(AiPreset::Fast),
    ] {
        let cfg = SmokeConfig {
            games: 2,
            base_seed: 2026_4600,
            policy,
            checkpoint_interval: Some(25),
            max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
            min_general_appearances: None,
            max_draw_rate_percent: None,
            sims_override: Some(16),
            threads: Some(2),
            ..SmokeConfig::default()
        };
        let report = run_smoke_suite(cfg)
            .unwrap_or_else(|err| panic!("fixed-seed self-play failed for {policy:?}: {err}"));
        assert_eq!(report.games_run, 2);
        assert_eq!(report.replays_verified, 2);
        assert_eq!(report.summaries.len(), 2);
        assert_eq!(
            report.general_appearances.iter().sum::<u32>(),
            2 * u32::from(SEAT_COUNT)
        );
        for (idx, summary) in report.summaries.iter().enumerate() {
            assert_eq!(summary.seed, 2026_4600 + idx as u64);
            assert!(summary.actions > 8);
            assert!(summary.replay_bytes > 0);
        }
    }
}

#[test]
fn ismcts_fixed_simulations_is_bit_exact_identical_across_1_vs_4_worker_threads() {
    let seed = 2026_4611;
    let policy = SimPolicy::Ismcts(AiPreset::Standard);
    let single_thread = run_single_game_with_options(
        seed,
        policy,
        DEFAULT_CHECKPOINT_INTERVAL,
        DEFAULT_MAX_ACTIONS_PER_GAME,
        Some(24),
        Some(1),
    )
    .expect("single-thread ISMCTS match must succeed");

    let multi_thread = run_single_game_with_options(
        seed,
        policy,
        DEFAULT_CHECKPOINT_INTERVAL,
        DEFAULT_MAX_ACTIONS_PER_GAME,
        Some(24),
        Some(4),
    )
    .expect("4-thread Root-Parallel ISMCTS match must succeed");

    assert_eq!(
        single_thread, multi_thread,
        "FixedSimulations full 8-player ISMCTS match must be 100% bit-identical across --threads 1 vs 4"
    );

    // Also verify the same cross-thread bit-exactness through SmokeConfig (games=1 passes threads to AiSeat).
    let cfg_t1 = SmokeConfig {
        games: 1,
        base_seed: seed,
        policy,
        checkpoint_interval: DEFAULT_CHECKPOINT_INTERVAL,
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        min_general_appearances: None,
        max_draw_rate_percent: None,
        sims_override: Some(24),
        threads: Some(1),
        ..SmokeConfig::default()
    };
    let cfg_t4 = SmokeConfig {
        threads: Some(4),
        ..cfg_t1.clone()
    };
    let r1 = run_smoke_suite(cfg_t1).expect("suite t=1 must pass");
    let r4 = run_smoke_suite(cfg_t4).expect("suite t=4 must pass");
    assert_eq!(r1, r4);
    assert_eq!(r1.summaries[0], single_thread);
}

#[test]
fn single_step_bench_measures_midgame_root_parallel_throughput_deterministically() {
    let base = SingleStepBenchConfig {
        seed: 2026_4622,
        policy: SimPolicy::Ismcts(AiPreset::Standard),
        sims: 64,
        warmup_sims: 8,
        threads: Some(1),
        min_turn: 4,
    };
    let b1 = run_single_step_bench(base).expect("1-thread single-step bench must succeed");
    let b4 = run_single_step_bench(SingleStepBenchConfig {
        threads: Some(4),
        ..base
    })
    .expect("4-thread single-step bench must succeed");

    assert!(b1.root_candidates >= 2);
    assert_eq!(b1.sims, 64);
    assert_eq!(b1.worker_threads, 1);
    assert_eq!(b4.worker_threads, 4);
    assert!(b1.sims_per_sec > 0.0 && b1.sims_per_sec.is_finite());
    assert!(b4.sims_per_sec > 0.0 && b4.sims_per_sec.is_finite());
    assert_eq!(
        b1.chosen_action, b4.chosen_action,
        "FixedSimulations single-step bench must choose bit-identical Action across 1 vs 4 threads"
    );
}

#[test]
fn cli_supports_ismcts_no_belief_sims_threads_and_bench_subcommand() {
    let bin = env!("CARGO_BIN_EXE_sgs-sim");

    let help_out = std::process::Command::new(bin)
        .args(["smoke", "--help"])
        .output()
        .expect("run sgs-sim smoke --help");
    assert!(help_out.status.success());
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    for needle in [
        "--policy",
        "--sims",
        "--threads",
        "random",
        "heuristic",
        "no-belief",
        "ismcts",
    ] {
        assert!(
            help_stdout.contains(needle),
            "expected `{needle}` in `sgs-sim smoke --help`:\n{help_stdout}"
        );
    }

    let smoke_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "1",
            "--base-seed",
            "20264633",
            "--policy",
            "no-belief",
            "--preset",
            "fast",
            "--sims",
            "8",
            "--threads",
            "2",
            "--max-draw-rate-percent",
            "0",
        ])
        .output()
        .expect("run sgs-sim smoke --policy no-belief");
    assert!(
        smoke_out.status.success(),
        "sgs-sim smoke failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&smoke_out.stdout),
        String::from_utf8_lossy(&smoke_out.stderr)
    );
    let smoke_stdout = String::from_utf8_lossy(&smoke_out.stdout);
    assert!(
        smoke_stdout.contains("sgs-sim smoke PASS:")
            && smoke_stdout.contains("NoBeliefSearch(Fast)")
            && smoke_stdout.contains("replays_verified=1/1"),
        "unexpected smoke output:\n{smoke_stdout}"
    );

    let bench_out = std::process::Command::new(bin)
        .args([
            "bench",
            "--seed",
            "20264622",
            "--policy",
            "ismcts",
            "--preset",
            "standard",
            "--sims",
            "32",
            "--warmup-sims",
            "4",
            "--threads",
            "2",
        ])
        .output()
        .expect("run sgs-sim bench");
    assert!(
        bench_out.status.success(),
        "sgs-sim bench failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&bench_out.stdout),
        String::from_utf8_lossy(&bench_out.stderr)
    );
    let bench_stdout = String::from_utf8_lossy(&bench_out.stdout);
    assert!(
        bench_stdout.contains("sgs-sim bench PASS:")
            && bench_stdout.contains("Ismcts(Standard)")
            && bench_stdout.contains("sims/sec"),
        "unexpected bench output:\n{bench_stdout}"
    );
}
