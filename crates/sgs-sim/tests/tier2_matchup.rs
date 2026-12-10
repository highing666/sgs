use std::path::PathBuf;
use std::time::Duration;

use sgs_ai::{AiPreset, EvalWeights};
use sgs_core::{Action, MatchResult, Replay, Seat};
use sgs_sim::{
    DEFAULT_CHECKPOINT_INTERVAL, DEFAULT_MAX_ACTIONS_PER_GAME, DEFAULT_SMOKE_BASE_SEED,
    M5_HOLDOUT_TIER2_HEURISTIC_SEED_START, MatchupAllocation, MatchupConfig, MatchupReport,
    MixedGameOptions, PairedOutcomeStats, SeatAgentConfig, SimPolicy, SingleStepBenchReport,
    SmokeError, TargetFaction, Tier2GateMode, exact_mcnemar_one_sided_p,
    exact_mcnemar_regression_p, run_matchup_suite, run_mixed_game_detailed,
};

#[test]
fn stats_exact_mcnemar_one_sided_and_regression_match_analytic_binomial_sign_test() {
    // Zero discordant pairs -> no evidence of lift -> p = 1.0
    assert_eq!(exact_mcnemar_one_sided_p(0, 0), 1.0);
    assert_eq!(exact_mcnemar_regression_p(0, 0), 1.0);

    // n10 = 4, n01 = 0 -> P(Binomial(4, 0.5) >= 4) = 1/16 = 0.0625
    assert!((exact_mcnemar_one_sided_p(4, 0) - 0.0625).abs() < 1e-12);
    // Reverse direction (regression): P(Binomial(4, 0.5) >= 0) = 1.0
    assert!((exact_mcnemar_regression_p(4, 0) - 1.0).abs() < 1e-12);

    // n10 = 10, n01 = 0 -> P(Binomial(10, 0.5) >= 10) = 1/1024
    assert!((exact_mcnemar_one_sided_p(10, 0) - (1.0 / 1024.0)).abs() < 1e-12);

    // n10 = 3, n01 = 1 -> P(Binomial(4, 0.5) >= 3) = 5/16 = 0.3125
    assert!((exact_mcnemar_one_sided_p(3, 1) - 0.3125).abs() < 1e-12);

    // Symmetric tie n10 = 5, n01 = 5 -> P(Binomial(10, 0.5) >= 5) = 638/1024
    assert!((exact_mcnemar_one_sided_p(5, 5) - (638.0 / 1024.0)).abs() < 1e-12);
    assert!((exact_mcnemar_regression_p(5, 5) - (638.0 / 1024.0)).abs() < 1e-12);

    // Symmetry: regression_p(n10, n01) == one_sided_p(n01, n10)
    assert!((exact_mcnemar_regression_p(12, 28) - exact_mcnemar_one_sided_p(28, 12)).abs() < 1e-12);
    assert!(
        exact_mcnemar_regression_p(12, 28) < 0.01,
        "12 vs 28 discordant pairs must indicate statistically significant regression"
    );

    // Large discordant sample (400-pair matchup scale): n10 = 180, n01 = 120 -> strong p < 0.001
    let p_large = exact_mcnemar_one_sided_p(180, 120);
    assert!(
        p_large > 0.0 && p_large < 0.001,
        "expected strong significance for 180 vs 120, got {p_large}"
    );
}

#[test]
fn mixed_seat_match_enforces_zero_cheating_isolation_and_bit_exact_1_vs_4_thread_determinism() {
    let custom_weights = EvalWeights {
        lord_survival_weight: 0.90,
        hand_card_scale: 0.85,
        ..EvalWeights::default()
    };
    let seat_configs = [
        SeatAgentConfig {
            policy: SimPolicy::Ismcts(AiPreset::Standard),
            sims_override: Some(16),
            weights: Some(custom_weights.clone()),
        },
        SeatAgentConfig {
            policy: SimPolicy::NoBeliefSearch(AiPreset::Standard),
            sims_override: Some(16),
            weights: None,
        },
        SeatAgentConfig {
            policy: SimPolicy::Heuristic(AiPreset::Standard),
            sims_override: None,
            weights: None,
        },
        SeatAgentConfig {
            policy: SimPolicy::Ismcts(AiPreset::Standard),
            sims_override: Some(12),
            weights: None,
        },
        SeatAgentConfig {
            policy: SimPolicy::NoBeliefSearch(AiPreset::Standard),
            sims_override: Some(12),
            weights: Some(custom_weights),
        },
        SeatAgentConfig {
            policy: SimPolicy::Heuristic(AiPreset::Standard),
            sims_override: None,
            weights: None,
        },
        SeatAgentConfig {
            policy: SimPolicy::Ismcts(AiPreset::Standard),
            sims_override: Some(16),
            weights: None,
        },
        SeatAgentConfig {
            policy: SimPolicy::Heuristic(AiPreset::Standard),
            sims_override: None,
            weights: None,
        },
    ];

    let opts_t1 = MixedGameOptions {
        seed: 2026_7801,
        seat_configs: seat_configs.clone(),
        checkpoint_interval: DEFAULT_CHECKPOINT_INTERVAL,
        max_actions: DEFAULT_MAX_ACTIONS_PER_GAME,
        worker_threads: Some(1),
        save_draws_dir: None,
        draw_replay_tag: None,
        turn_limit: None,
    };
    let opts_t4 = MixedGameOptions {
        worker_threads: Some(4),
        ..opts_t1.clone()
    };

    let s1 = run_mixed_game_detailed(&opts_t1).expect("1-thread mixed-seat match must succeed");
    let s4 = run_mixed_game_detailed(&opts_t4).expect("4-thread mixed-seat match must succeed");
    assert_eq!(
        s1, s4,
        "mixed-seat FixedSimulations match must be 100% bit-identical across 1 vs 4 threads"
    );
    assert!(s1.actions > 8);
    assert!(s1.replay_bytes > 0);

    // Random policy in mixed AI matchup must be rejected explicitly.
    let mut bad_configs = seat_configs;
    bad_configs[3].policy = SimPolicy::Random;
    let bad_res = run_mixed_game_detailed(&MixedGameOptions {
        seat_configs: bad_configs,
        ..opts_t1
    });
    assert!(matches!(
        bad_res,
        Err(SmokeError::InvalidMatchupConfig { .. })
    ));
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sgs_sim_tier2_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn matchup_allocation_enforces_exact_3_4_1_seat_proportional_ratios() {
    let default_alloc = MatchupAllocation::default_400();
    assert_eq!(default_alloc.lord_team_pairs, 150);
    assert_eq!(default_alloc.rebel_pairs, 200);
    assert_eq!(default_alloc.renegade_pairs, 50);
    assert_eq!(default_alloc.total_pairs(), 400);
    assert_eq!(default_alloc.total_games(), 800);
    assert!(default_alloc.is_seat_proportional());

    let small = MatchupAllocation::proportional(8).expect("8 pairs is 3:4:1");
    assert_eq!(
        small,
        MatchupAllocation {
            lord_team_pairs: 3,
            rebel_pairs: 4,
            renegade_pairs: 1,
        }
    );
    assert!(small.is_seat_proportional());

    assert!(matches!(
        MatchupAllocation::proportional(0),
        Err(SmokeError::InvalidMatchupConfig { .. })
    ));
    assert!(matches!(
        MatchupAllocation::proportional(10),
        Err(SmokeError::InvalidMatchupConfig { .. })
    ));

    let custom = MatchupAllocation::custom(2, 1, 0).expect("non-empty custom allocation");
    assert_eq!(custom.total_pairs(), 3);
    assert!(!custom.is_seat_proportional());
    assert!(matches!(
        MatchupAllocation::custom(0, 0, 0),
        Err(SmokeError::InvalidMatchupConfig { .. })
    ));
}

#[test]
fn matchup_3_4_1_mirror_suite_verifies_draft_symmetry_weighted_delta_and_1_vs_4_thread_parity() {
    // 1. Full 8-pair (3:4:1) mirror suite verifying exact seat-weighted delta, draft symmetry,
    //    seed ordering, and 1-vs-4 thread bit-exact parity.
    let base_cfg = MatchupConfig {
        candidate: SeatAgentConfig {
            policy: SimPolicy::Heuristic(AiPreset::Fast),
            sims_override: None,
            weights: Some(EvalWeights {
                lord_survival_weight: 0.75,
                ..EvalWeights::default()
            }),
        },
        baseline: SeatAgentConfig {
            policy: SimPolicy::Heuristic(AiPreset::Fast),
            sims_override: None,
            weights: None,
        },
        allocation: MatchupAllocation::proportional(8).expect("8 pairs = 3:4:1"),
        seed_start: 2026_7810,
        threads: Some(1),
        checkpoint_interval: Some(25),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        save_draws_dir: None,
        turn_limit: None,
        tier2_gate: None,
    };

    let r1 = run_matchup_suite(base_cfg.clone()).expect("1-thread 8-pair matchup must pass");
    let r4 = run_matchup_suite(MatchupConfig {
        threads: Some(4),
        ..base_cfg
    })
    .expect("4-thread 8-pair matchup must pass");

    assert_eq!(
        r1, r4,
        "matchup suite must be 100% bit-exact identical across 1 vs 4 threads"
    );

    assert_eq!(r1.total_pairs, 8);
    assert_eq!(r1.total_games, 16);
    assert_eq!(r1.replays_verified, 16);
    assert_eq!(
        r1.identical_draft_pairs, 8,
        "same AiPreset across Game A and Game B must draft identical 8 generals in every mirror pair"
    );
    assert_eq!(r1.lord_team.pairs, 3);
    assert_eq!(r1.rebel.pairs, 4);
    assert_eq!(r1.renegade.pairs, 1);

    // Verify per-pair seed ordering, target faction order, and mirror drafting/role symmetry.
    for (i, pair) in r1.pairs.iter().enumerate() {
        assert_eq!(pair.pair_index, i);
        assert_eq!(pair.seed, 2026_7810 + i as u64);
        let expected_faction = if i < 3 {
            TargetFaction::LordTeam
        } else if i < 7 {
            TargetFaction::Rebel
        } else {
            TargetFaction::Renegade
        };
        assert_eq!(pair.target_faction, expected_faction);
        assert_eq!(pair.game_a.seed, pair.seed);
        assert_eq!(pair.game_b.seed, pair.seed);
        assert_eq!(pair.game_a.roles, pair.game_b.roles);
        assert_eq!(pair.game_a.generals, pair.game_b.generals);
        assert!(pair.draft_identical);
    }

    // Verify exact pooled counts and seat-weighted net win-rate delta identity:
    // delta_all == (n10 - n01) / total_pairs == (3*delta_lord + 4*delta_rebel + 1*delta_renegade) / 8
    assert_eq!(
        r1.overall.n10,
        r1.lord_team.n10 + r1.rebel.n10 + r1.renegade.n10
    );
    assert_eq!(
        r1.overall.n01,
        r1.lord_team.n01 + r1.rebel.n01 + r1.renegade.n01
    );
    assert_eq!(
        r1.overall.n11,
        r1.lord_team.n11 + r1.rebel.n11 + r1.renegade.n11
    );
    assert_eq!(
        r1.overall.n00,
        r1.lord_team.n00 + r1.rebel.n00 + r1.renegade.n00
    );
    let weighted_delta =
        (3.0 * r1.lord_team.net_delta + 4.0 * r1.rebel.net_delta + r1.renegade.net_delta) / 8.0;
    assert!(
        (r1.overall.net_delta - weighted_delta).abs() < 1e-12,
        "pooled delta {} must equal exact 3:4:1 weighted delta {}",
        r1.overall.net_delta,
        weighted_delta
    );
    assert!(
        (r1.overall.p_value - exact_mcnemar_one_sided_p(r1.overall.n10, r1.overall.n01)).abs()
            < 1e-12
    );

    // 2. Mixed FullSearch vs NoBeliefSearch mirror pair verifying search-policy draft symmetry
    //    and 1-vs-4 thread bit-exact parity.
    let search_cfg = MatchupConfig {
        candidate: SeatAgentConfig {
            policy: SimPolicy::Ismcts(AiPreset::Fast),
            sims_override: Some(4),
            weights: None,
        },
        baseline: SeatAgentConfig {
            policy: SimPolicy::NoBeliefSearch(AiPreset::Fast),
            sims_override: Some(4),
            weights: None,
        },
        allocation: MatchupAllocation::custom(1, 0, 0).expect("1 pair"),
        seed_start: 2026_7820,
        threads: Some(1),
        checkpoint_interval: Some(25),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        save_draws_dir: None,
        turn_limit: None,
        tier2_gate: None,
    };
    let s1 = run_matchup_suite(search_cfg.clone()).expect("1-thread search matchup must pass");
    let s4 = run_matchup_suite(MatchupConfig {
        threads: Some(4),
        ..search_cfg
    })
    .expect("4-thread search matchup must pass");
    assert_eq!(s1, s4);
    assert_eq!(s1.identical_draft_pairs, 1);
    assert_eq!(s1.replays_verified, 2);
}

#[test]
fn matchup_scores_draw_by_turn_limit_as_zero_wins_for_both_sides_and_saves_distinct_replays() {
    let tmp = unique_temp_dir("matchup_draws");
    let cfg = MatchupConfig {
        candidate: SeatAgentConfig {
            policy: SimPolicy::Heuristic(AiPreset::Fast),
            sims_override: None,
            weights: None,
        },
        baseline: SeatAgentConfig {
            policy: SimPolicy::Heuristic(AiPreset::Fast),
            sims_override: None,
            weights: Some(EvalWeights {
                hand_card_scale: 0.90,
                ..EvalWeights::default()
            }),
        },
        allocation: MatchupAllocation::custom(1, 1, 0).expect("2 pairs"),
        seed_start: 2026_7830,
        threads: Some(2),
        checkpoint_interval: Some(10),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        save_draws_dir: Some(tmp.clone()),
        turn_limit: Some(2),
        tier2_gate: None,
    };

    let report = run_matchup_suite(cfg).expect("short turn_limit draw matchup must succeed");
    assert_eq!(report.total_pairs, 2);
    assert_eq!(report.total_games, 4);
    assert_eq!(report.overall.n10, 0);
    assert_eq!(report.overall.n01, 0);
    assert_eq!(report.overall.n11, 0);
    assert_eq!(report.overall.n00, 2);
    assert_eq!(report.overall.candidate_wins, 0);
    assert_eq!(report.overall.baseline_wins, 0);
    assert_eq!(report.overall.candidate_draws, 2);
    assert_eq!(report.overall.baseline_draws, 2);
    assert_eq!(report.overall.net_delta, 0.0);
    assert_eq!(report.overall.p_value, 1.0);

    // All 4 draw matches (Game A & Game B for 2 pairs) must save distinct, verifiable Replay files.
    assert_eq!(report.saved_draw_replays.len(), 4);
    let mut unique_paths = std::collections::HashSet::new();
    for path in &report.saved_draw_replays {
        assert!(path.exists(), "expected draw replay file at {path:?}");
        assert!(
            unique_paths.insert(path.clone()),
            "Game A and Game B draw replays must not collide on filename: {path:?}"
        );
        let replay =
            Replay::from_json(&std::fs::read_to_string(path).unwrap()).expect("parse draw replay");
        let trace = replay.verify_and_replay().expect("verify draw replay");
        assert_eq!(trace.result, MatchResult::DrawByTurnLimit);
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

fn synthetic_matchup_report(
    lord: (usize, usize, usize, usize),
    rebel: (usize, usize, usize, usize),
    renegade: (usize, usize, usize, usize),
) -> MatchupReport {
    let lord_stats = PairedOutcomeStats::from_counts(lord.0, lord.1, lord.2, lord.3, 0, 0);
    let rebel_stats = PairedOutcomeStats::from_counts(rebel.0, rebel.1, rebel.2, rebel.3, 0, 0);
    let ren_stats =
        PairedOutcomeStats::from_counts(renegade.0, renegade.1, renegade.2, renegade.3, 0, 0);
    let overall = PairedOutcomeStats::from_counts(
        lord.0 + rebel.0 + renegade.0,
        lord.1 + rebel.1 + renegade.1,
        lord.2 + rebel.2 + renegade.2,
        lord.3 + rebel.3 + renegade.3,
        0,
        0,
    );
    let allocation = MatchupAllocation {
        lord_team_pairs: lord_stats.pairs,
        rebel_pairs: rebel_stats.pairs,
        renegade_pairs: ren_stats.pairs,
    };
    let total_pairs = allocation.total_pairs();
    let total_games = allocation.total_games();
    MatchupReport {
        allocation,
        seed_start: 2_026_910_000,
        total_pairs,
        total_games,
        total_actions: total_games * 100,
        replays_verified: total_games,
        identical_draft_pairs: total_pairs,
        overall,
        lord_team: lord_stats,
        rebel: rebel_stats,
        renegade: ren_stats,
        saved_draw_replays: Vec::new(),
        pairs: Vec::new(),
    }
}

#[test]
fn tier2_gate_vs_heuristic_enforces_pooled_delta_p01_and_per_faction_guardrails() {
    // Passing 400-pair (150/200/50) report:
    // LordTeam: n10=45, n01=25 -> +20/150 = +13.33% (>= +8%)
    // Rebel:    n10=65, n01=35 -> +30/200 = +15.00% (>= +8%)
    // Renegade: n10=12, n01=10 ->  +2/50  =  +4.00% (>=  0%)
    // Pooled:   n10=122, n01=70 -> +52/400 = +13.00% (>= +10%), p < 0.0002
    let passing = synthetic_matchup_report((45, 25, 40, 40), (65, 35, 50, 50), (12, 10, 5, 23));
    let eval = passing.evaluate_tier2_gate(Tier2GateMode::VsHeuristic);
    assert!(
        eval.all_passed,
        "expected passing vs-heuristic gate, failures={:?}",
        eval.failure_messages()
    );
    assert_eq!(eval.target_p01_met, None);
    assert!(passing.validate_gate(Tier2GateMode::VsHeuristic).is_ok());

    // Exact boundary PASS: Lord +12/150 (+8.0%), Rebel +28/200 (+14.0%), Ren 0/50 (0.0%),
    // Pooled +40/400 (+10.0%) with small discordant variance -> n10=50, n01=10 -> p << 0.01
    let exact_boundary = synthetic_matchup_report((16, 4, 65, 65), (32, 4, 82, 82), (2, 2, 2, 44));
    assert!(
        exact_boundary
            .evaluate_tier2_gate(Tier2GateMode::VsHeuristic)
            .all_passed,
        "exact +10% / +8% / +8% / 0% boundary with p < 0.01 must PASS"
    );

    // Fail pooled delta < +10%: +39/400 = +9.75% (even though Lord +8%, Rebel +13.5%, Ren 0%)
    let low_pooled = synthetic_matchup_report((16, 4, 65, 65), (31, 4, 82, 83), (2, 2, 2, 44));
    let e_pooled = low_pooled.evaluate_tier2_gate(Tier2GateMode::VsHeuristic);
    assert!(!e_pooled.all_passed);
    assert!(
        e_pooled
            .failure_messages()
            .iter()
            .any(|m| m.contains("pooled_net_delta"))
    );

    // Fail LordTeam < +8%: +11/150 = +7.33% (even though pooled +12.75% and p < 0.01)
    let low_lord = synthetic_matchup_report((31, 20, 50, 49), (70, 30, 50, 50), (10, 10, 5, 25));
    let e_lord = low_lord.evaluate_tier2_gate(Tier2GateMode::VsHeuristic);
    assert!(!e_lord.all_passed);
    assert!(
        e_lord
            .failure_messages()
            .iter()
            .any(|m| m.contains("lord_team_guardrail"))
    );

    // Fail Rebel < +8%: +15/200 = +7.5%
    let low_rebel = synthetic_matchup_report((60, 20, 35, 35), (35, 20, 75, 70), (10, 10, 5, 25));
    let e_rebel = low_rebel.evaluate_tier2_gate(Tier2GateMode::VsHeuristic);
    assert!(!e_rebel.all_passed);
    assert!(
        e_rebel
            .failure_messages()
            .iter()
            .any(|m| m.contains("rebel_guardrail"))
    );

    // Fail Renegade < 0%: -1/50 = -2.0%
    let neg_renegade = synthetic_matchup_report((45, 25, 40, 40), (65, 35, 50, 50), (9, 10, 5, 26));
    let e_ren = neg_renegade.evaluate_tier2_gate(Tier2GateMode::VsHeuristic);
    assert!(!e_ren.all_passed);
    assert!(
        e_ren
            .failure_messages()
            .iter()
            .any(|m| m.contains("renegade_guardrail"))
    );

    // Fail p >= 0.01 even when delta >= +10%: tiny 8-pair run where n10=4, n01=0 -> delta=+50%, p=0.0625
    let weak_p = synthetic_matchup_report((1, 0, 1, 1), (2, 0, 1, 1), (1, 0, 0, 0));
    let e_p = weak_p.evaluate_tier2_gate(Tier2GateMode::VsHeuristic);
    assert!(!e_p.all_passed);
    assert!(
        e_p.failure_messages()
            .iter()
            .any(|m| m.contains("pooled_mcnemar_p"))
    );
}

#[test]
fn tier2_gate_vs_no_belief_enforces_positive_lift_p05_target_p01_and_no_faction_regression() {
    // Case 1: Strong pass meeting BOTH p < 0.05 gate AND p < 0.01 stretch target.
    // Pooled: n10=115, n01=75 -> delta=+10.0%, p ~ 0.0022 (< 0.01)
    // LordTeam slight non-significant dip: n10=30, n01=33 -> delta=-2%, p_reg ~ 0.40 (NOT significant -> PASS!)
    let strong_pass = synthetic_matchup_report((30, 33, 45, 42), (75, 35, 45, 45), (10, 7, 5, 28));
    let e_strong = strong_pass.evaluate_tier2_gate(Tier2GateMode::VsNoBelief);
    assert!(
        e_strong.all_passed,
        "non-significant LordTeam fluctuation with strong pooled lift must PASS: {:?}",
        e_strong.failure_messages()
    );
    assert_eq!(e_strong.target_p01_met, Some(true));

    // Case 2: Passes p < 0.05 gate, does NOT meet p < 0.01 stretch target (0.01 <= p < 0.05).
    // Pooled: n10=65, n01=45 -> discordant=110, p ~ 0.034 (< 0.05, >= 0.01)
    let p05_only = synthetic_matchup_report((25, 18, 55, 52), (35, 23, 70, 72), (5, 4, 5, 36));
    let e_p05 = p05_only.evaluate_tier2_gate(Tier2GateMode::VsNoBelief);
    assert!(
        e_p05.all_passed,
        "p in [0.01, 0.05) must PASS VsNoBelief gate: {:?}",
        e_p05.failure_messages()
    );
    assert_eq!(e_p05.target_p01_met, Some(false));

    // Case 3: Statistically significant LordTeam regression (n10=20, n01=40 -> p_reg ~ 0.0067 < 0.05)
    // must FAIL even if Rebel carries pooled delta > 0 and p < 0.01!
    let lord_reg = synthetic_matchup_report((20, 40, 45, 45), (100, 35, 35, 30), (10, 5, 5, 30));
    let e_lreg = lord_reg.evaluate_tier2_gate(Tier2GateMode::VsNoBelief);
    assert!(!e_lreg.all_passed);
    assert!(
        e_lreg
            .failure_messages()
            .iter()
            .any(|m| m.contains("lord_team_no_regression"))
    );

    // Case 4: Statistically significant Rebel regression must FAIL.
    let rebel_reg = synthetic_matchup_report((80, 15, 30, 25), (25, 48, 65, 62), (10, 5, 5, 30));
    let e_rreg = rebel_reg.evaluate_tier2_gate(Tier2GateMode::VsNoBelief);
    assert!(!e_rreg.all_passed);
    assert!(
        e_rreg
            .failure_messages()
            .iter()
            .any(|m| m.contains("rebel_no_regression"))
    );

    // Case 5: Non-positive delta (n10 == n01) must FAIL.
    let zero_lift = synthetic_matchup_report((30, 30, 45, 45), (40, 40, 60, 60), (5, 5, 5, 35));
    assert!(matches!(
        zero_lift.validate_gate(Tier2GateMode::VsNoBelief),
        Err(SmokeError::Tier2GateFailed {
            mode: Tier2GateMode::VsNoBelief,
            ..
        })
    ));

    // Verify JSON & Markdown rendering on MatchupReport.
    let cfg = MatchupConfig {
        candidate: SeatAgentConfig {
            policy: SimPolicy::Ismcts(AiPreset::Standard),
            sims_override: Some(512),
            weights: None,
        },
        baseline: SeatAgentConfig {
            policy: SimPolicy::NoBeliefSearch(AiPreset::Standard),
            sims_override: Some(512),
            weights: None,
        },
        allocation: MatchupAllocation::default_400(),
        seed_start: 2_026_920_000,
        threads: Some(4),
        checkpoint_interval: Some(50),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        save_draws_dir: None,
        turn_limit: None,
        tier2_gate: Some(Tier2GateMode::VsNoBelief),
    };
    let json_report = p05_only.to_json_report(&cfg);
    let json_text =
        serde_json::to_string_pretty(&json_report).expect("serialize MatchupJsonReport");
    assert!(json_text.contains("\"overall\""));
    assert!(json_text.contains("\"target_p01_met\": false"));
    assert!(json_text.contains("\"identical_draft_pairs\": 400"));

    let md = p05_only.format_markdown(&cfg);
    assert!(md.contains("# SGS Tier 2 Mirror Matchup Report"));
    assert!(md.contains("LordTeam"));
    assert!(md.contains("Rebel"));
    assert!(md.contains("Renegade"));
    assert!(md.contains("p < 0.01"));
}

#[test]
fn tier2_gate_rejects_skewed_non_3_4_1_custom_pair_allocations() {
    // 400 total pairs with skewed 300:50:50 counts (NOT 3:4:1 = 150:200:50).
    // Every other metric easily passes BOTH VsHeuristic and VsNoBelief:
    // LordTeam: +90/300 (+30%), Rebel: +15/50 (+30%), Renegade: +5/50 (+10%), Pooled: +110/400 (+27.5%, p << 1e-10).
    let skewed = synthetic_matchup_report((110, 20, 85, 85), (20, 5, 12, 13), (10, 5, 5, 30));
    assert_eq!(skewed.total_pairs, 400);
    assert!(!skewed.allocation.is_seat_proportional());

    for mode in [Tier2GateMode::VsHeuristic, Tier2GateMode::VsNoBelief] {
        let eval = skewed.evaluate_tier2_gate(mode);
        assert!(
            !eval.all_passed,
            "skewed non-3:4:1 custom allocation must FAIL evaluate_tier2_gate({mode:?})"
        );
        let failures = eval.failure_messages();
        assert_eq!(
            failures.len(),
            1,
            "only seat_proportional_3_4_1 should fail on strong skewed report ({mode:?}), got: {failures:?}"
        );
        assert!(
            failures[0].contains("seat_proportional_3_4_1"),
            "expected seat_proportional_3_4_1 failure message, got: {failures:?}"
        );
        assert!(matches!(
            skewed.validate_gate(mode),
            Err(SmokeError::Tier2GateFailed { mode: m, .. }) if m == mode
        ));
    }
}

#[test]
fn bench_latency_bridge_evaluates_exact_throughput_cap_and_renders_json_markdown() {
    let make_report = |sims_per_sec: f64| SingleStepBenchReport {
        seed: 2_026_900_000,
        policy: SimPolicy::Ismcts(AiPreset::Standard),
        turn_count: 5,
        seat: Seat(2),
        root_candidates: 10,
        sims: 4_096,
        worker_threads: 4,
        elapsed: Duration::from_secs_f64(4_096.0 / sims_per_sec),
        sims_per_sec,
        chosen_action: Action::Pass,
    };

    // 400 sims/s over 2500 ms -> 1000 projected sims >= 512 (headroom ~ 1.953x, 1280 ms for 512 sims) -> PASS
    let fast = make_report(400.0);
    let bridge_ok = fast
        .validate_latency_bridge(2_500, 512)
        .expect("400 sims/sec must satisfy 512 sims in 2500ms");
    assert!(bridge_ok.passed);
    assert!((bridge_ok.projected_sims_in_budget - 1000.0).abs() < 1e-9);
    assert!((bridge_ok.estimated_ms_for_min_sims - 1280.0).abs() < 1e-9);
    assert!((bridge_ok.headroom_ratio - (1000.0 / 512.0)).abs() < 1e-9);

    // Exact boundary: 204.8 sims/s * 2.5 s = 512.0 sims -> PASS
    let exact = make_report(204.8);
    assert!(exact.evaluate_latency_bridge(2_500, 512).passed);

    // Slow: 200 sims/s * 2.5 s = 500 sims < 512 -> FAIL
    let slow = make_report(200.0);
    let bridge_fail = slow.evaluate_latency_bridge(2_500, 512);
    assert!(!bridge_fail.passed);
    assert!((bridge_fail.projected_sims_in_budget - 500.0).abs() < 1e-9);
    assert!(matches!(
        slow.validate_latency_bridge(2_500, 512),
        Err(SmokeError::BenchLatencyBridgeFailed {
            budget_ms: 2_500,
            min_sims: 512,
            ..
        })
    ));

    // JSON & Markdown output
    let json_report = fast.to_json_report(Some(bridge_ok.clone()));
    let json_str = serde_json::to_string_pretty(&json_report).expect("serialize BenchJsonReport");
    assert!(json_str.contains("\"projected_sims_in_budget\""));
    assert!(json_str.contains("\"passed\": true"));

    let md = fast.format_markdown(Some(&bridge_ok));
    assert!(md.contains("# SGS Single-Step Search Throughput & Latency-Bridge Report"));
    assert!(md.contains("2500 ms"));
    assert!(md.contains("512"));
    assert!(md.contains("PASS"));
}

#[test]
fn cli_matchup_and_bench_latency_bridge_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_sgs-sim");
    let tmp = unique_temp_dir("cli_tier2");

    // 1. `sgs-sim matchup --help` exposes all required flags.
    let help_out = std::process::Command::new(bin)
        .args(["matchup", "--help"])
        .output()
        .expect("run sgs-sim matchup --help");
    assert!(help_out.status.success(), "matchup --help must succeed");
    let help_text = String::from_utf8_lossy(&help_out.stdout);
    for needle in [
        "--candidate",
        "--baseline",
        "--candidate-weights",
        "--baseline-weights",
        "--sims",
        "--candidate-sims",
        "--baseline-sims",
        "--preset",
        "--threads",
        "--seed-start",
        "--pairs",
        "--lord-pairs",
        "--rebel-pairs",
        "--renegade-pairs",
        "--tier2-gate",
        "--save-draws",
        "--json-out",
        "--markdown-out",
        "--format",
    ] {
        assert!(
            help_text.contains(needle),
            "expected `{needle}` in `sgs-sim matchup --help`:\n{help_text}"
        );
    }

    // 2. Non-multiple-of-8 `--pairs` must be rejected with non-zero exit code.
    let bad_pairs_out = std::process::Command::new(bin)
        .args([
            "matchup",
            "--candidate",
            "heuristic",
            "--baseline",
            "heuristic",
            "--pairs",
            "10",
        ])
        .output()
        .expect("run sgs-sim matchup --pairs 10");
    assert!(
        !bad_pairs_out.status.success(),
        "expected non-zero exit for --pairs 10"
    );
    assert!(
        String::from_utf8_lossy(&bad_pairs_out.stderr).contains("multiple of 8"),
        "stderr must explain multiple-of-8 3:4:1 requirement: {}",
        String::from_utf8_lossy(&bad_pairs_out.stderr)
    );

    // 3. End-to-end 8-pair (3:4:1) matchup with independent --candidate-weights / --baseline-weights
    //    and JSON + Markdown output files.
    let cand_w_path = tmp.join("cand_weights.json");
    let base_w_path = tmp.join("base_weights.json");
    std::fs::write(&cand_w_path, r#"{"hand_card_scale": 0.85}"#).expect("write cand weights");
    std::fs::write(&base_w_path, r#"{"hand_card_scale": 0.60}"#).expect("write base weights");
    let matchup_json = tmp.join("matchup.json");
    let matchup_md = tmp.join("matchup.md");

    let run_out = std::process::Command::new(bin)
        .args([
            "matchup",
            "--candidate",
            "heuristic",
            "--baseline",
            "heuristic",
            "--preset",
            "fast",
            "--candidate-weights",
            cand_w_path.to_str().unwrap(),
            "--baseline-weights",
            base_w_path.to_str().unwrap(),
            "--seed-start",
            "20267850",
            "--pairs",
            "8",
            "--threads",
            "4",
            "--json-out",
            matchup_json.to_str().unwrap(),
            "--markdown-out",
            matchup_md.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim matchup");
    assert!(
        run_out.status.success(),
        "matchup failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&run_out.stdout),
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout_text = String::from_utf8_lossy(&run_out.stdout);
    assert!(stdout_text.contains("sgs-sim matchup PASS:"));
    assert!(stdout_text.contains("LordTeam"));
    assert!(stdout_text.contains("Rebel"));
    assert!(stdout_text.contains("Renegade"));

    let parsed_matchup: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&matchup_json).unwrap())
            .expect("matchup.json must parse");
    assert_eq!(parsed_matchup["total_pairs"], 8);
    assert_eq!(parsed_matchup["total_games"], 16);
    assert_eq!(parsed_matchup["identical_draft_pairs"], 8);
    assert_eq!(parsed_matchup["is_seat_proportional_3_4_1"], true);
    assert_eq!(parsed_matchup["candidate_weights_overridden"], true);
    assert_eq!(parsed_matchup["baseline_weights_overridden"], true);
    let md_text = std::fs::read_to_string(&matchup_md).unwrap();
    assert!(md_text.contains("# SGS Tier 2 Mirror Matchup Report"));
    assert!(md_text.contains("LordTeam"));

    // 4. Failing `--tier2-gate heuristic` exits non-zero while STILL writing JSON & Markdown artifacts.
    let fail_json = tmp.join("matchup_fail.json");
    let fail_md = tmp.join("matchup_fail.md");
    let gate_fail_out = std::process::Command::new(bin)
        .args([
            "matchup",
            "--candidate",
            "heuristic",
            "--baseline",
            "heuristic",
            "--preset",
            "fast",
            "--seed-start",
            "20267860",
            "--lord-pairs",
            "1",
            "--rebel-pairs",
            "1",
            "--renegade-pairs",
            "0",
            "--tier2-gate",
            "heuristic",
            "--json-out",
            fail_json.to_str().unwrap(),
            "--markdown-out",
            fail_md.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim matchup --tier2-gate heuristic");
    assert!(
        !gate_fail_out.status.success(),
        "identical Heuristic vs Heuristic on 2 pairs must fail --tier2-gate heuristic"
    );
    assert!(
        String::from_utf8_lossy(&gate_fail_out.stderr).contains("sgs-sim matchup FAIL:"),
        "stderr must contain FAIL message"
    );
    assert!(
        fail_json.exists(),
        "must still write --json-out on gate fail"
    );
    assert!(
        fail_md.exists(),
        "must still write --markdown-out on gate fail"
    );

    // 5. `sgs-sim matchup --format json` without `--seed-start` defaults to non-Holdout
    //    `DEFAULT_SMOKE_BASE_SEED` (20260100), never accidentally running on locked Holdout seeds.
    let fmt_json_out = std::process::Command::new(bin)
        .args([
            "matchup",
            "--candidate",
            "heuristic",
            "--baseline",
            "heuristic",
            "--preset",
            "fast",
            "--lord-pairs",
            "1",
            "--rebel-pairs",
            "0",
            "--renegade-pairs",
            "0",
            "--format",
            "json",
        ])
        .output()
        .expect("run sgs-sim matchup --format json");
    assert!(fmt_json_out.status.success());
    let stdout_json: serde_json::Value =
        serde_json::from_slice(&fmt_json_out.stdout).expect("--format json must output valid JSON");
    assert_eq!(stdout_json["total_pairs"], 1);
    assert_eq!(
        stdout_json["seed_start"], DEFAULT_SMOKE_BASE_SEED,
        "bare `sgs-sim matchup` must default to DEFAULT_SMOKE_BASE_SEED, not Holdout ({M5_HOLDOUT_TIER2_HEURISTIC_SEED_START})"
    );
    assert_ne!(
        stdout_json["seed_start"], M5_HOLDOUT_TIER2_HEURISTIC_SEED_START,
        "bare `sgs-sim matchup` must never default to locked Holdout seeds"
    );

    // 6. `sgs-sim bench` online latency-bridge PASS and FAIL + JSON/Markdown export.
    let bench_ok_json = tmp.join("bench_ok.json");
    let bench_ok_md = tmp.join("bench_ok.md");
    let bench_ok_out = std::process::Command::new(bin)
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
            "--budget-ms",
            "2500",
            "--min-sims",
            "1",
            "--json-out",
            bench_ok_json.to_str().unwrap(),
            "--markdown-out",
            bench_ok_md.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim bench with passing bridge");
    assert!(
        bench_ok_out.status.success(),
        "bench bridge PASS failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&bench_ok_out.stdout),
        String::from_utf8_lossy(&bench_ok_out.stderr)
    );
    let parsed_bench: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&bench_ok_json).unwrap())
            .expect("bench_ok.json must parse");
    assert_eq!(parsed_bench["latency_bridge"]["passed"], true);
    assert_eq!(parsed_bench["latency_bridge"]["budget_ms"], 2500);
    assert_eq!(parsed_bench["latency_bridge"]["min_sims"], 1);
    assert!(
        std::fs::read_to_string(&bench_ok_md)
            .unwrap()
            .contains("Online Latency-Bridge Gate**: PASS")
    );

    let bench_fail_json = tmp.join("bench_fail.json");
    let bench_fail_out = std::process::Command::new(bin)
        .args([
            "bench",
            "--seed",
            "20264622",
            "--policy",
            "ismcts",
            "--preset",
            "standard",
            "--sims",
            "16",
            "--warmup-sims",
            "4",
            "--threads",
            "2",
            "--budget-ms",
            "1",
            "--min-sims",
            "999999",
            "--json-out",
            bench_fail_json.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim bench with failing bridge");
    assert!(
        !bench_fail_out.status.success(),
        "impossible latency-bridge target must exit non-zero"
    );
    assert!(
        String::from_utf8_lossy(&bench_fail_out.stderr).contains("sgs-sim bench FAIL:"),
        "stderr must report bench FAIL"
    );
    let parsed_bench_fail: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&bench_fail_json).unwrap())
            .expect("bench_fail.json must still be written on failure");
    assert_eq!(parsed_bench_fail["latency_bridge"]["passed"], false);

    let _ = std::fs::remove_dir_all(&tmp);
}
