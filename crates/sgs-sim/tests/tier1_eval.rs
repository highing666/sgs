use std::path::PathBuf;

use sgs_ai::{AiPreset, EvalWeights, ROLE_PERM_COUNT, perm_full_roles};
use sgs_core::{MatchResult, Replay, Role, SEAT_COUNT};
use sgs_sim::{
    DEFAULT_MAX_ACTIONS_PER_GAME, MAJORITY_REBEL_BASELINE, Round2MatchBeliefInput, SimPolicy,
    SmokeConfig, SmokeDiagnostics, SmokeError, UNIFORM_ROLE_BASELINE, aggregate_round2_beliefs,
    compute_binary_auroc, default_min_general_appearances, default_weights_json,
    evaluate_round2_snapshot, exact_binomial_upper_tail_p, load_weights_from_path,
    parse_weights_json, perm_105_log_likelihood_and_brier, run_smoke_suite, wilson_ci_95,
};

#[test]
fn stats_exact_binomial_upper_tail_matches_known_analytic_values() {
    // Binomial(4, 0.5): P(X >= 4) = 1/16 = 0.0625; P(X >= 3) = 5/16 = 0.3125; P(X >= 0) = 1.0
    assert!((exact_binomial_upper_tail_p(4, 4, 0.5) - 0.0625).abs() < 1e-12);
    assert!((exact_binomial_upper_tail_p(3, 4, 0.5) - 0.3125).abs() < 1e-12);
    assert!((exact_binomial_upper_tail_p(2, 4, 0.5) - 0.6875).abs() < 1e-12);
    assert!((exact_binomial_upper_tail_p(0, 4, 0.5) - 1.0).abs() < 1e-12);
    assert_eq!(exact_binomial_upper_tail_p(5, 4, 0.5), 0.0);

    // Binomial(10, 4/7): P(X >= 10) = (4/7)^10
    let p0: f64 = 4.0 / 7.0;
    let expected_all_10 = p0.powi(10);
    assert!((exact_binomial_upper_tail_p(10, 10, p0) - expected_all_10).abs() < 1e-12);

    // Large n = 7000 (1,000 games * 7 seats): 60% accuracy vs 57.14% majority baseline must be p < 0.01
    let p_large_sig = exact_binomial_upper_tail_p(4_200, 7_000, p0);
    assert!(
        p_large_sig < 1e-5 && p_large_sig > 0.0,
        "expected strong significance for 4200/7000 vs 4/7, got {p_large_sig}"
    );
    // At exact null mean (4000/7000 = 4/7), one-sided p must be around 0.5
    let p_null = exact_binomial_upper_tail_p(4_000, 7_000, p0);
    assert!(
        (0.45..=0.55).contains(&p_null),
        "expected ~0.5 at null mean, got {p_null}"
    );
}

#[test]
fn stats_binary_auroc_and_mann_whitney_handle_perfect_random_inverted_and_ties() {
    // Perfect separation: all positives above all negatives -> AUROC = 1.0, p < 0.01
    let perfect: Vec<(f64, bool)> = (0..10)
        .map(|i| (0.1 + 0.02 * i as f64, false))
        .chain((0..10).map(|i| (0.7 + 0.02 * i as f64, true)))
        .collect();
    let res = compute_binary_auroc(&perfect).expect("non-empty classes");
    assert!((res.auroc - 1.0).abs() < 1e-12);
    assert_eq!(res.positive_count, 10);
    assert_eq!(res.negative_count, 10);
    assert!(
        res.p_value < 0.001,
        "perfect 10v10 must have p < 0.001, got {}",
        res.p_value
    );

    // Inverted separation -> AUROC = 0.0, one-sided p > 0.99
    let inverted: Vec<(f64, bool)> = perfect.iter().map(|&(s, y)| (s, !y)).collect();
    let res_inv = compute_binary_auroc(&inverted).expect("non-empty classes");
    assert!((res_inv.auroc - 0.0).abs() < 1e-12);
    assert!(res_inv.p_value > 0.99);

    // All tied scores -> AUROC = 0.5, p = 1.0 (zero variance under ties -> no evidence)
    let all_tied = vec![(0.5, true), (0.5, false), (0.5, true), (0.5, false)];
    let res_tied = compute_binary_auroc(&all_tied).expect("non-empty classes");
    assert!((res_tied.auroc - 0.5).abs() < 1e-12);
    assert!((res_tied.p_value - 1.0).abs() < 1e-12);

    // Worked tie example: negs=[0.2, 0.5], pos=[0.5, 0.8]
    // Sorted: (0.2,F,r=1), (0.5,F,r=2.5), (0.5,T,r=2.5), (0.8,T,r=4)
    // R1 = 2.5 + 4 = 6.5, U = 6.5 - 2*3/2 = 3.5, AUROC = 3.5 / 4 = 0.875
    let partial_ties = vec![(0.2, false), (0.5, false), (0.5, true), (0.8, true)];
    let res_pt = compute_binary_auroc(&partial_ties).expect("non-empty classes");
    assert!((res_pt.auroc - 0.875).abs() < 1e-12);
    assert!((res_pt.mann_whitney_u - 3.5).abs() < 1e-12);

    // Missing one class returns None
    assert!(compute_binary_auroc(&[(0.9, true), (0.2, true)]).is_none());
    assert!(compute_binary_auroc(&[]).is_none());
}

#[test]
fn stats_perm_105_log_likelihood_and_brier_match_exact_proper_scoring_rules() {
    // Uniform prior 1/105 -> LL = -ln(105), Brier = 104/105
    let uniform = [1.0 / (ROLE_PERM_COUNT as f64); ROLE_PERM_COUNT];
    let (ll_u, brier_u) = perm_105_log_likelihood_and_brier(&uniform, 42);
    assert!((ll_u - -(ROLE_PERM_COUNT as f64).ln()).abs() < 1e-12);
    assert!((brier_u - (104.0 / 105.0)).abs() < 1e-12);

    // Perfect oracle -> LL = 0.0, Brier = 0.0
    let mut oracle = [0.0; ROLE_PERM_COUNT];
    oracle[42] = 1.0;
    let (ll_o, brier_o) = perm_105_log_likelihood_and_brier(&oracle, 42);
    assert!(ll_o.abs() < 1e-12);
    assert!(brier_o.abs() < 1e-12);

    // Wrong degenerate prediction -> Brier = 2.0, LL finite (floored)
    let mut wrong = [0.0; ROLE_PERM_COUNT];
    wrong[0] = 1.0;
    let (ll_w, brier_w) = perm_105_log_likelihood_and_brier(&wrong, 42);
    assert!((brier_w - 2.0).abs() < 1e-12);
    assert!(ll_w.is_finite() && ll_w < -20.0);
}

#[test]
fn belief_eval_excludes_lord_dead_revealed_and_observer_self_and_excludes_renegade_from_auroc() {
    let true_roles = [
        Role::Lord,
        Role::Loyalist,
        Role::Loyalist,
        Role::Rebel,
        Role::Rebel,
        Role::Rebel,
        Role::Rebel,
        Role::Renegade,
    ];
    let true_perm_idx = (0..ROLE_PERM_COUNT)
        .find(|&pi| perm_full_roles(pi) == true_roles)
        .expect("standard 8p roles must exist in ROLE_PERMS");

    // Seat 1 (Loyalist) died and was revealed in Round 1; Seats 2..=7 are alive & hidden.
    let mut alive = [true; SEAT_COUNT as usize];
    alive[1] = false;
    let mut revealed = [None; SEAT_COUNT as usize];
    revealed[0] = Some(Role::Lord);
    revealed[1] = Some(Role::Loyalist);

    // Build a sharper-than-prior 105-dim public belief placing 0.50 mass on true_perm_idx
    // and splitting the remaining 0.50 uniformly across all 105 permutations.
    let mut public_belief = [0.50 / (ROLE_PERM_COUNT as f64); ROLE_PERM_COUNT];
    public_belief[true_perm_idx] += 0.50;
    let seat_public_beliefs = [public_belief; SEAT_COUNT as usize];

    // Craft explicit marginals for every observer:
    // - Deliberately put garbage on Seat 0 (Lord) and dead Seat 1 (revealed) and self-seat
    //   to prove they are never included in metrics!
    // - Give alive Loyalist Seat 2 P(Loy)=0.80, P(Reb)=0.15, P(Ren)=0.05 (score = 0.15/0.95)
    // - Give alive Rebels Seats 3..=6 P(Loy)=0.10, P(Reb)=0.85, P(Ren)=0.05 (score = 0.85/0.95)
    // - Give alive Renegade Seat 7 P(Loy)=0.05, P(Reb)=0.90, P(Ren)=0.05 (wrong Top-1, high Rebel score —
    //   must count as wrong in Top-1, and MUST be excluded from Loyalist-vs-Rebel AUROC!)
    let mut base_marginals = [[0.0f64; 4]; SEAT_COUNT as usize];
    base_marginals[0] = [0.0, 0.0, 1.0, 0.0]; // garbage on Lord (must be ignored)
    base_marginals[1] = [0.0, 0.0, 1.0, 0.0]; // wrong on dead revealed Seat 1 (must be ignored)
    base_marginals[2] = [0.0, 0.80, 0.15, 0.05]; // correct Loyalist
    for row in base_marginals.iter_mut().take(7).skip(3) {
        *row = [0.0, 0.10, 0.85, 0.05]; // correct Rebel
    }
    base_marginals[7] = [0.0, 0.05, 0.90, 0.05]; // wrong Renegade (predicted Rebel)

    let mut seat_marginals = [base_marginals; SEAT_COUNT as usize];
    for (obs, rows) in seat_marginals.iter_mut().enumerate().skip(1) {
        // Put intentionally wrong self-marginal to prove observer self is excluded.
        rows[obs] = [0.0, 0.0, 0.0, 1.0];
    }

    let input = Round2MatchBeliefInput {
        true_roles,
        alive,
        revealed,
        seat_public_beliefs,
        seat_marginals,
    };
    let sample = evaluate_round2_snapshot(&input);
    let report = aggregate_round2_beliefs(&[Some(sample), None]);

    assert_eq!(report.matches_evaluated, 1);
    assert_eq!(report.early_finish_matches, 1);

    // Primary (Lord): evaluates 6 alive hidden seats (2..=7), gets 5/6 correct (Seat 7 wrong).
    assert_eq!(report.primary_lord.evaluated_targets, 6);
    assert_eq!(report.primary_lord.top1_correct, 5);
    assert!((report.primary_lord.top1_accuracy - (5.0 / 6.0)).abs() < 1e-12);
    assert!(
        (report.primary_lord.lift_vs_uniform - (5.0 / 6.0 - UNIFORM_ROLE_BASELINE)).abs() < 1e-12
    );
    assert!(
        (report.primary_lord.lift_vs_majority - (5.0 / 6.0 - MAJORITY_REBEL_BASELINE)).abs()
            < 1e-12
    );

    // Primary AUROC: 1 alive Loyalist (Seat 2) vs 4 alive Rebels (Seats 3..=6); Seat 7 Renegade excluded!
    let lord_auroc = report
        .primary_lord
        .loyalist_vs_rebel_auroc
        .expect("AUROC present");
    assert_eq!(lord_auroc.negative_count, 1);
    assert_eq!(lord_auroc.positive_count, 4);
    assert!((lord_auroc.auroc - 1.0).abs() < 1e-12);

    // Primary 105-perm calibration must strictly improve over uniform 1/105 prior.
    assert!(report.primary_lord.log_likelihood_gain > 0.0);
    assert!(report.primary_lord.brier_improvement > 0.0);

    // Secondary (6 alive non-Lord observers, each evaluating 5 other alive hidden seats = 30):
    // - Seat 2 (Loyalist) evaluates 3,4,5,6 (4 ok) + 7 (wrong) -> 4/5
    // - Seats 3,4,5,6 (4 Rebels) each evaluate 2 (ok) + 3 other rebels (ok) + 7 (wrong) -> 4/5 each = 16/20
    // - Seat 7 (Renegade) evaluates 2 (ok) + 3,4,5,6 (4 ok) -> 5/5
    // Total: 25/30 correct!
    assert_eq!(report.secondary_non_lord.evaluated_targets, 30);
    assert_eq!(report.secondary_non_lord.top1_correct, 25);
    let sec_auroc = report
        .secondary_non_lord
        .loyalist_vs_rebel_auroc
        .expect("secondary AUROC present");
    assert_eq!(sec_auroc.positive_count, 20);
    assert_eq!(sec_auroc.negative_count, 5);
    assert!((sec_auroc.auroc - 1.0).abs() < 1e-12);
    assert_eq!(report.secondary_non_lord.perm_evaluations, 6);
    assert!(report.secondary_non_lord.log_likelihood_gain > 0.0);
    assert!(report.secondary_non_lord.brier_improvement > 0.0);
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sgs_sim_tier1_{label}_{}_{}",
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
fn weights_json_dump_roundtrips_and_partial_override_inherits_defaults() {
    let json = default_weights_json().expect("default weights serialize");
    let roundtripped = parse_weights_json(&json).expect("default weights deserialize");
    assert_eq!(roundtripped, EvalWeights::default());

    // Partial JSON overrides only specified fields while inheriting EvalWeights::default() for the rest.
    let partial = r#"{"hand_card_scale": 1.25, "lord_survival_weight": 0.90}"#;
    let parsed = parse_weights_json(partial).expect("partial JSON parses");
    let expected = EvalWeights {
        hand_card_scale: 1.25,
        lord_survival_weight: 0.90,
        ..EvalWeights::default()
    };
    assert_eq!(parsed, expected);

    // File loading path
    let tmp = unique_temp_dir("weights");
    let path = tmp.join("partial_weights.json");
    std::fs::write(&path, partial).expect("write partial weights");
    let loaded = load_weights_from_path(&path).expect("load weights from file");
    assert_eq!(loaded, expected);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn save_draws_writes_reproducible_replay_json_only_for_draw_matches() {
    let tmp = unique_temp_dir("save_draws");

    // 1. Force a DrawByTurnLimit cleanly with turn_limit = Some(2) -> must write draw Replay JSON.
    let draw_cfg = SmokeConfig {
        games: 2,
        base_seed: 2026_7600,
        policy: SimPolicy::Heuristic(AiPreset::Fast),
        checkpoint_interval: Some(10),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        min_general_appearances: None,
        max_draw_rate_percent: None,
        sims_override: None,
        threads: Some(2),
        weights: None,
        save_draws_dir: Some(tmp.clone()),
        turn_limit: Some(2),
        enforce_tier1_gates: false,
    };
    let report = run_smoke_suite(draw_cfg).expect("short turn_limit draw suite must succeed");
    assert_eq!(report.draws_by_turn_limit, 2);
    assert_eq!(report.saved_draw_replays.len(), 2);

    // Every saved draw file must deserialize via Replay::from_json and reproduce DrawByTurnLimit
    // with 100% bit-exact final_state_hash!
    for (summary, saved_path) in report
        .summaries
        .iter()
        .zip(report.saved_draw_replays.iter())
    {
        assert_eq!(summary.result, MatchResult::DrawByTurnLimit);
        assert!(
            saved_path.exists(),
            "expected saved draw replay at {saved_path:?}"
        );
        let raw = std::fs::read_to_string(saved_path).expect("read saved draw replay");
        let replay = Replay::from_json(&raw).expect("parse saved draw replay");
        let trace = replay
            .verify_and_replay()
            .expect("verify saved draw replay");
        assert_eq!(trace.result, MatchResult::DrawByTurnLimit);
        assert_eq!(trace.final_state_hash, summary.final_state_hash);
    }

    // Because turn_limit = 2 ends before Round 3 starts, both matches must be counted as early finishes.
    let belief = report
        .round2_belief
        .as_ref()
        .expect("AI policy produces Round2BeliefReport");
    assert_eq!(belief.matches_evaluated, 0);
    assert_eq!(belief.early_finish_matches, 2);

    // 2. Non-draw match with save_draws_dir configured must NOT write any draw Replay files.
    let non_draw_dir = unique_temp_dir("no_draws");
    let decisive_cfg = SmokeConfig {
        games: 1,
        base_seed: 2026_7620,
        policy: SimPolicy::Heuristic(AiPreset::Fast),
        checkpoint_interval: Some(25),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        min_general_appearances: None,
        max_draw_rate_percent: None,
        sims_override: None,
        threads: Some(1),
        weights: None,
        save_draws_dir: Some(non_draw_dir.clone()),
        turn_limit: None,
        enforce_tier1_gates: false,
    };
    let decisive_report = run_smoke_suite(decisive_cfg).expect("decisive game must succeed");
    if decisive_report.draws_by_turn_limit == 0 {
        assert!(decisive_report.saved_draw_replays.is_empty());
        let entries: Vec<_> = std::fs::read_dir(&non_draw_dir)
            .expect("read non_draw_dir")
            .collect();
        assert!(
            entries.is_empty(),
            "non-draw matches must not write files to --save-draws dir"
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::remove_dir_all(&non_draw_dir);
}

#[test]
fn heuristic_selfplay_captures_round2_belief_general_diagnostics_and_weights_override() {
    // Run 4 Heuristic games with default weights vs a strongly perturbed weight override.
    let base_cfg = SmokeConfig {
        games: 4,
        base_seed: 2026_7620,
        policy: SimPolicy::Heuristic(AiPreset::Fast),
        checkpoint_interval: Some(25),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        min_general_appearances: None,
        max_draw_rate_percent: None,
        sims_override: None,
        threads: Some(2),
        weights: None,
        save_draws_dir: None,
        turn_limit: None,
        enforce_tier1_gates: false,
    };
    let report = run_smoke_suite(base_cfg.clone()).expect("4-game heuristic suite must succeed");
    assert_eq!(report.games_run, 4);
    assert_eq!(report.replays_verified, 4);

    // Three-faction win rates + draw rate must sum to 100%.
    let rates = report.faction_win_rates();
    let total_pct = rates.lord_team_pct + rates.rebel_pct + rates.renegade_pct + rates.draw_pct;
    assert!((total_pct - 100.0).abs() < 1e-9);

    // 32-general diagnostics: 32 entries, appearances sum to 4 * 8 = 32, wins <= appearances.
    let diags = report.general_diagnostics();
    assert_eq!(diags.len(), 32);
    let total_app: u32 = diags.iter().map(|d| d.appearances).sum();
    assert_eq!(total_app, 4 * u32::from(SEAT_COUNT));
    for d in &diags {
        assert!(d.wins <= d.appearances);
        if d.appearances == 0 {
            assert_eq!(d.win_rate_pct, 0.0);
        }
    }

    // Round-2-end belief report must account for all 4 matches (evaluated + early_finish == 4),
    // and at least one full game should reach Round 3 with valid Primary & Secondary metrics.
    let belief = report
        .round2_belief
        .as_ref()
        .expect("AI policy must emit Round2BeliefReport");
    assert_eq!(belief.matches_evaluated + belief.early_finish_matches, 4);
    assert!(
        belief.matches_evaluated >= 1,
        "expected at least one of 4 full games to reach Round 3"
    );
    assert!(belief.primary_lord.evaluated_targets >= belief.matches_evaluated);
    assert!(belief.secondary_non_lord.evaluated_targets >= belief.primary_lord.evaluated_targets);
    assert_eq!(
        belief.primary_lord.perm_evaluations,
        belief.matches_evaluated
    );

    // Structured JSON & Markdown rendering must succeed and contain key diagnostics.
    let json_report = report.to_json_report(base_cfg.policy, base_cfg.sims_override);
    let serialized = serde_json::to_string_pretty(&json_report).expect("serialize Tier1JsonReport");
    assert!(serialized.contains("\"faction_win_rates\""));
    assert!(serialized.contains("\"round2_belief\""));
    assert!(serialized.contains("\"general_diagnostics\""));
    let md = report.format_markdown(base_cfg.policy, base_cfg.sims_override);
    assert!(md.contains("LordTeam"));
    assert!(md.contains("Round-2-End Hidden Role Inference"));
    assert!(md.contains("32-General Diagnostics"));

    // Custom weights override must execute cleanly and deterministically.
    let custom = EvalWeights {
        lord_survival_weight: 1.60,
        hand_card_scale: 0.35,
        renegade_lord_danger_penalty: 6.0,
        ..EvalWeights::default()
    };
    let custom_cfg = SmokeConfig {
        weights: Some(custom),
        ..base_cfg.clone()
    };
    let r_custom_a = run_smoke_suite(custom_cfg.clone()).expect("custom weights run A");
    let r_custom_b = run_smoke_suite(custom_cfg).expect("custom weights run B");
    assert_eq!(
        r_custom_a, r_custom_b,
        "custom weights run must remain bit-exact deterministic"
    );

    // Verify default_min_general_appearances policy split:
    // Random keeps strict floor; AI enforces > 0 (1) at games >= 100 and None for small smoke (< 100).
    assert_eq!(
        default_min_general_appearances(SimPolicy::Random, 1_000),
        Some(100)
    );
    assert_eq!(
        default_min_general_appearances(SimPolicy::Random, 100),
        Some(10)
    );
    assert_eq!(
        default_min_general_appearances(SimPolicy::Ismcts(AiPreset::Standard), 1_000),
        Some(1)
    );
    assert_eq!(
        default_min_general_appearances(SimPolicy::Heuristic(AiPreset::Standard), 100),
        Some(1)
    );
    assert_eq!(
        default_min_general_appearances(SimPolicy::Ismcts(AiPreset::Fast), 8),
        None
    );

    // Enforcing Tier 1 gates on a tiny 4-game run with missing generals must return Tier1GateFailed.
    let failing_gate_cfg = SmokeConfig {
        enforce_tier1_gates: true,
        ..base_cfg
    };
    let gate_res = report.validate_gates(&failing_gate_cfg);
    assert!(
        matches!(gate_res, Err(SmokeError::Tier1GateFailed { .. })),
        "expected Tier1GateFailed on 4-game report, got {gate_res:?}"
    );
}

#[test]
fn tier1_gate_evaluation_enforces_exact_m5_ecology_and_belief_boundaries() {
    use sgs_core::GENERAL_COUNT;
    use sgs_sim::{AurocResult, BeliefObserverMetrics, Round2BeliefReport, SmokeReport};

    let passing_observer = BeliefObserverMetrics {
        evaluated_targets: 6_000,
        top1_correct: 3_700, // 61.67% > 57.14%, p < 1e-12
        top1_accuracy: 3_700.0 / 6_000.0,
        lift_vs_uniform: 3_700.0 / 6_000.0 - UNIFORM_ROLE_BASELINE,
        lift_vs_majority: 3_700.0 / 6_000.0 - MAJORITY_REBEL_BASELINE,
        top1_p_value_vs_majority: exact_binomial_upper_tail_p(
            3_700,
            6_000,
            MAJORITY_REBEL_BASELINE,
        ),
        loyalist_vs_rebel_auroc: Some(AurocResult {
            auroc: 0.78,
            mann_whitney_u: 100_000.0,
            p_value: 1e-10,
            positive_count: 3_500,
            negative_count: 1_700,
        }),
        perm_evaluations: 1_000,
        mean_log_likelihood: -3.80,
        prior_mean_log_likelihood: -(ROLE_PERM_COUNT as f64).ln(),
        log_likelihood_gain: -3.80 - (-(ROLE_PERM_COUNT as f64).ln()),
        mean_brier: 0.94,
        prior_mean_brier: 104.0 / 105.0,
        brier_improvement: (104.0 / 105.0) - 0.94,
    };

    let passing_report = SmokeReport {
        games_run: 1_000,
        total_actions: 200_000,
        lord_loyalist_wins: 430, // 43.0% in 40..=50
        rebel_wins: 480,         // 48.0% in 45..=55
        renegade_wins: 81,       // 8.1% in 5..=12
        draws_by_turn_limit: 9,  // 0.9% < 1.0%
        replays_verified: 1_000,
        general_appearances: [250; GENERAL_COUNT],
        general_wins: [120; GENERAL_COUNT],
        round2_belief: Some(Round2BeliefReport {
            matches_evaluated: 980,
            early_finish_matches: 20,
            prior_description: "test".to_string(),
            primary_lord: passing_observer.clone(),
            secondary_non_lord: passing_observer,
        }),
        saved_draw_replays: Vec::new(),
        diagnostics: SmokeDiagnostics::default(),
        summaries: Vec::new(),
    };

    let ai_policy = SimPolicy::Ismcts(AiPreset::Standard);
    let eval = passing_report.evaluate_tier1_gates(ai_policy);
    assert!(
        eval.all_passed,
        "healthy 1000-game M5 report must pass all Tier 1 gates: {:?}",
        eval.failure_messages()
    );

    // 1. Draw rate == 1.0% (10/1000) must FAIL (gate is strictly < 1%).
    let mut bad_draw = passing_report.clone();
    bad_draw.draws_by_turn_limit = 10;
    bad_draw.lord_loyalist_wins = 429;
    let e_draw = bad_draw.evaluate_tier1_gates(ai_policy);
    assert!(!e_draw.all_passed);
    assert!(
        e_draw
            .failure_messages()
            .iter()
            .any(|m| m.contains("draw_rate"))
    );

    // 2. Renegade win rate == 4.9% (49/1000) must FAIL (gate is 5%..=12%).
    let mut bad_ren = passing_report.clone();
    bad_ren.renegade_wins = 49;
    bad_ren.rebel_wins = 512;
    let e_ren = bad_ren.evaluate_tier1_gates(ai_policy);
    assert!(!e_ren.all_passed);
    assert!(
        e_ren
            .failure_messages()
            .iter()
            .any(|m| m.contains("renegade_win_rate"))
    );

    // 3. Any general with 0 appearances must FAIL.
    let mut bad_gen = passing_report.clone();
    bad_gen.general_appearances[7] = 0;
    let e_gen = bad_gen.evaluate_tier1_gates(ai_policy);
    assert!(!e_gen.all_passed);
    assert!(
        e_gen
            .failure_messages()
            .iter()
            .any(|m| m.contains("all_32_generals_nonzero"))
    );

    // 4. AUROC below 0.72 must FAIL.
    let mut bad_auroc = passing_report.clone();
    bad_auroc
        .round2_belief
        .as_mut()
        .unwrap()
        .primary_lord
        .loyalist_vs_rebel_auroc
        .as_mut()
        .unwrap()
        .auroc = 0.719;
    let e_auroc = bad_auroc.evaluate_tier1_gates(ai_policy);
    assert!(!e_auroc.all_passed);
    assert!(
        e_auroc
            .failure_messages()
            .iter()
            .any(|m| m.contains("auroc"))
    );

    // 5. No Brier improvement over prior must FAIL.
    let mut bad_brier = passing_report.clone();
    bad_brier
        .round2_belief
        .as_mut()
        .unwrap()
        .primary_lord
        .brier_improvement = 0.0;
    let e_brier = bad_brier.evaluate_tier1_gates(ai_policy);
    assert!(!e_brier.all_passed);
    assert!(
        e_brier
            .failure_messages()
            .iter()
            .any(|m| m.contains("brier"))
    );
}

#[test]
fn cli_dump_weights_override_save_draws_and_structured_tier1_outputs() {
    let bin = env!("CARGO_BIN_EXE_sgs-sim");
    let tmp = unique_temp_dir("cli_tier1");

    // 1. `sgs-sim dump-weights` outputs valid EvalWeights JSON matching EvalWeights::default().
    let dump_out = std::process::Command::new(bin)
        .args(["dump-weights"])
        .output()
        .expect("run sgs-sim dump-weights");
    assert!(
        dump_out.status.success(),
        "dump-weights failed: stderr={}",
        String::from_utf8_lossy(&dump_out.stderr)
    );
    let dumped_json = String::from_utf8_lossy(&dump_out.stdout);
    let dumped_weights =
        parse_weights_json(&dumped_json).expect("dump-weights stdout must parse as EvalWeights");
    assert_eq!(dumped_weights, EvalWeights::default());

    // 2. Write a partial weights JSON overriding inverse_planning_beta & hand_card_scale.
    let weights_path = tmp.join("override_weights.json");
    std::fs::write(
        &weights_path,
        r#"{"inverse_planning_beta": 2.40, "hand_card_scale": 0.90}"#,
    )
    .expect("write partial override weights");

    // 3. Run `sgs-sim smoke` with `--weights`, `--json-out`, `--markdown-out` on 2 Heuristic games.
    let json_out_path = tmp.join("tier1.json");
    let md_out_path = tmp.join("tier1.md");
    let smoke_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "2",
            "--base-seed",
            "20267650",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--threads",
            "2",
            "--max-draw-rate-percent",
            "0",
            "--weights",
            weights_path.to_str().unwrap(),
            "--json-out",
            json_out_path.to_str().unwrap(),
            "--markdown-out",
            md_out_path.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim smoke with --weights");
    assert!(
        smoke_out.status.success(),
        "smoke with --weights failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&smoke_out.stdout),
        String::from_utf8_lossy(&smoke_out.stderr)
    );
    let smoke_stdout = String::from_utf8_lossy(&smoke_out.stdout);
    assert!(smoke_stdout.contains("sgs-sim smoke PASS:"));
    assert!(smoke_stdout.contains("LordTeam="));
    assert!(smoke_stdout.contains("round2_belief:"));
    assert!(smoke_stdout.contains("| General |"));

    // Verify JSON & Markdown output files were written and parse cleanly.
    let json_text = std::fs::read_to_string(&json_out_path).expect("read tier1.json");
    let parsed_json: serde_json::Value =
        serde_json::from_str(&json_text).expect("tier1.json must be valid JSON");
    assert_eq!(parsed_json["games_run"], 2);
    assert_eq!(
        parsed_json["general_diagnostics"].as_array().unwrap().len(),
        32
    );
    assert!(parsed_json["round2_belief"].is_object());
    let md_text = std::fs::read_to_string(&md_out_path).expect("read tier1.md");
    assert!(md_text.contains("# SGS Tier 1 Self-Play Evaluation Report"));
    assert!(md_text.contains("## Round-2-End Hidden Role Inference"));

    // 4. Verify `--weights` actually affects AI behavior (changing inverse_planning_beta changes
    //    Round-2-end posterior on the same seed vs default weights).
    let default_json_path = tmp.join("tier1_default.json");
    let smoke_default_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "2",
            "--base-seed",
            "20267650",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--threads",
            "2",
            "--max-draw-rate-percent",
            "0",
            "--json-out",
            default_json_path.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim smoke default weights");
    assert!(smoke_default_out.status.success());
    let default_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&default_json_path).unwrap()).unwrap();
    assert_ne!(
        parsed_json["round2_belief"]["primary_lord"]["mean_log_likelihood"],
        default_json["round2_belief"]["primary_lord"]["mean_log_likelihood"],
        "--weights override must measurably alter AI seat evaluation/belief behavior"
    );

    // 5. Verify `--save-draws <dir>` writes reproducible Replay JSON on DrawByTurnLimit.
    let draws_dir = tmp.join("draws");
    let draw_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "1",
            "--base-seed",
            "20267660",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--turn-limit",
            "2",
            "--max-draw-rate-percent",
            "0",
            "--save-draws",
            draws_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim smoke --save-draws");
    assert!(
        draw_out.status.success(),
        "smoke --save-draws failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&draw_out.stdout),
        String::from_utf8_lossy(&draw_out.stderr)
    );
    let saved_file = draws_dir.join("draw_seed_20267660.json");
    assert!(
        saved_file.exists(),
        "expected draw replay at {saved_file:?}"
    );
    let replay = Replay::from_json(&std::fs::read_to_string(&saved_file).unwrap())
        .expect("saved draw JSON parses as Replay");
    let trace = replay
        .verify_and_replay()
        .expect("saved draw replay verifies");
    assert_eq!(trace.result, MatchResult::DrawByTurnLimit);

    // 6. Verify `--tier1-gate` fails with non-zero exit code when gates are violated AND still
    //    writes `--json-out` for post-mortem diagnosis.
    let fail_json_path = tmp.join("tier1_fail.json");
    let gate_fail_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "1",
            "--base-seed",
            "20267660",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--max-draw-rate-percent",
            "0",
            "--tier1-gate",
            "--json-out",
            fail_json_path.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim smoke --tier1-gate");
    assert!(
        !gate_fail_out.status.success(),
        "expected non-zero exit when --tier1-gate fails on 1-game run"
    );
    assert!(
        !String::from_utf8_lossy(&gate_fail_out.stdout).contains("sgs-sim smoke PASS:"),
        "must not print PASS line when --tier1-gate fails"
    );
    assert!(
        String::from_utf8_lossy(&gate_fail_out.stderr).contains("sgs-sim smoke FAIL:"),
        "must report FAIL on stderr when --tier1-gate fails"
    );
    assert!(
        fail_json_path.exists(),
        "expected --json-out diagnostic artifact even when --tier1-gate fails"
    );

    // 7. Verify `--format json` and `--format markdown` stdout modes and invalid `--weights` error.
    let fmt_json_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "1",
            "--base-seed",
            "20267661",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--max-draw-rate-percent",
            "0",
            "--format",
            "json",
        ])
        .output()
        .expect("run sgs-sim smoke --format json");
    assert!(fmt_json_out.status.success());
    let stdout_json: serde_json::Value =
        serde_json::from_slice(&fmt_json_out.stdout).expect("--format json must output valid JSON");
    assert_eq!(stdout_json["games_run"], 1);

    let fmt_md_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "1",
            "--base-seed",
            "20267661",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--max-draw-rate-percent",
            "0",
            "--format",
            "markdown",
        ])
        .output()
        .expect("run sgs-sim smoke --format markdown");
    assert!(fmt_md_out.status.success());
    assert!(
        String::from_utf8_lossy(&fmt_md_out.stdout)
            .contains("# SGS Tier 1 Self-Play Evaluation Report")
    );

    let bad_weights_path = tmp.join("bad_weights.json");
    std::fs::write(&bad_weights_path, "{ not valid json").expect("write bad json");
    let bad_weights_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "1",
            "--policy",
            "heuristic",
            "--weights",
            bad_weights_path.to_str().unwrap(),
        ])
        .output()
        .expect("run sgs-sim smoke with invalid weights");
    assert!(!bad_weights_out.status.success());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn ismcts_selfplay_captures_round2_belief_with_weights_override() {
    let custom = EvalWeights {
        lord_survival_weight: 0.70,
        ..EvalWeights::default()
    };
    let cfg = SmokeConfig {
        games: 2,
        base_seed: 2026_7680,
        policy: SimPolicy::Ismcts(AiPreset::Fast),
        checkpoint_interval: Some(25),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        min_general_appearances: None,
        max_draw_rate_percent: None,
        sims_override: Some(16),
        threads: Some(2),
        weights: Some(custom),
        save_draws_dir: None,
        turn_limit: None,
        enforce_tier1_gates: false,
    };
    let report = run_smoke_suite(cfg).expect("2-game ISMCTS with custom weights must succeed");
    assert_eq!(report.games_run, 2);
    assert_eq!(report.replays_verified, 2);
    let belief = report
        .round2_belief
        .as_ref()
        .expect("ISMCTS must emit Round2BeliefReport");
    assert_eq!(belief.matches_evaluated + belief.early_finish_matches, 2);
    assert!(belief.primary_lord.mean_log_likelihood.is_finite());
    assert!(belief.primary_lord.mean_brier.is_finite());
}

#[test]
fn wilson_ci_95_matches_analytic_bounds_and_handles_edge_cases() {
    let empty = wilson_ci_95(0, 0);
    assert_eq!(empty.low_pct, 0.0);
    assert_eq!(empty.high_pct, 0.0);

    // 11 / 200 = 5.5% -> 95% Wilson CI is approximately [3.10%, 9.58%]
    let ren = wilson_ci_95(11, 200);
    assert!((ren.low_pct - 3.10).abs() < 0.05, "got {:?}", ren);
    assert!((ren.high_pct - 9.58).abs() < 0.05, "got {:?}", ren);
    assert!(ren.low_pct < 5.5 && 5.5 < ren.high_pct);

    // 500 / 1000 = 50% -> symmetric around 50% (~[46.91%, 53.09%])
    let half = wilson_ci_95(500, 1_000);
    assert!((half.low_pct + half.high_pct - 100.0).abs() < 1e-9);
    assert!((half.low_pct - 46.91).abs() < 0.05, "got {:?}", half);

    // Boundary proportions stay clamped in [0, 100] with non-zero width for n > 0
    let zero = wilson_ci_95(0, 100);
    assert_eq!(zero.low_pct, 0.0);
    assert!(zero.high_pct > 3.0 && zero.high_pct < 4.5);

    let full = wilson_ci_95(100, 100);
    assert_eq!(full.high_pct, 100.0);
    assert!(full.low_pct > 95.5 && full.low_pct < 97.0);
}

#[test]
fn smoke_diagnostics_tracks_kills_early_finishes_and_cli_renders_cis_and_forensics() {
    let cfg = SmokeConfig {
        games: 4,
        base_seed: 2026_7690,
        policy: SimPolicy::Heuristic(AiPreset::Fast),
        checkpoint_interval: Some(50),
        max_actions_per_game: DEFAULT_MAX_ACTIONS_PER_GAME,
        min_general_appearances: None,
        max_draw_rate_percent: None,
        sims_override: None,
        threads: Some(2),
        weights: None,
        save_draws_dir: None,
        turn_limit: None,
        enforce_tier1_gates: false,
    };
    let report = run_smoke_suite(cfg).expect("4-game heuristic suite must pass");
    assert_eq!(report.diagnostics.games_run, 4);

    let belief = report
        .round2_belief
        .as_ref()
        .expect("heuristic suite has round2 belief");
    assert_eq!(
        report.diagnostics.early_finishes_total, belief.early_finish_matches,
        "diagnostics early finishes must match Round2BeliefReport early_finish_matches"
    );
    assert_eq!(
        report.diagnostics.early_finishes_lord_team
            + report.diagnostics.early_finishes_rebel
            + report.diagnostics.early_finishes_renegade
            + report.diagnostics.early_finishes_draw,
        report.diagnostics.early_finishes_total
    );

    let total_kills: u32 = report
        .diagnostics
        .kills_by_role_pair
        .iter()
        .flat_map(|row| row.iter())
        .sum();
    assert!(
        total_kills >= 4,
        "4 completed matches must record at least 4 player deaths, got {total_kills}"
    );
    assert!(
        report.diagnostics.renegade_1v1_wins <= report.diagnostics.renegade_1v1_entries,
        "1v1 wins cannot exceed 1v1 entries"
    );
    assert!(
        report
            .diagnostics
            .renegade_killed_by_lord_team_while_rebels_alive
            <= report.diagnostics.renegade_killed_while_rebels_alive
    );

    let cis = report.faction_win_rate_cis();
    let rates = report.faction_win_rates();
    assert!(
        cis.lord_team.low_pct <= rates.lord_team_pct
            && rates.lord_team_pct <= cis.lord_team.high_pct
    );
    assert!(cis.rebel.low_pct <= rates.rebel_pct && rates.rebel_pct <= cis.rebel.high_pct);
    assert!(
        cis.renegade.low_pct <= rates.renegade_pct && rates.renegade_pct <= cis.renegade.high_pct
    );

    let bin = env!("CARGO_BIN_EXE_sgs-sim");
    let text_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "2",
            "--base-seed",
            "20267690",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--max-draw-rate-percent",
            "0",
            "--diagnostics",
        ])
        .output()
        .expect("run sgs-sim smoke --diagnostics");
    assert!(text_out.status.success());
    let text = String::from_utf8_lossy(&text_out.stdout);
    assert!(text.contains("95% Wilson CI"), "missing CI in text: {text}");
    assert!(
        text.contains("match_diagnostics (games=2):"),
        "missing diagnostics block in text: {text}"
    );
    assert!(
        text.contains("kills_by_role_pair"),
        "missing kill matrix in text: {text}"
    );

    let md_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "2",
            "--base-seed",
            "20267690",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--max-draw-rate-percent",
            "0",
            "--diagnostics",
            "--format",
            "markdown",
        ])
        .output()
        .expect("run sgs-sim smoke --diagnostics --format markdown");
    assert!(md_out.status.success());
    let md = String::from_utf8_lossy(&md_out.stdout);
    assert!(md.contains("95% Wilson CI"));
    assert!(md.contains("## Match Forensics & Role Diagnostics"));

    let json_out = std::process::Command::new(bin)
        .args([
            "smoke",
            "--games",
            "2",
            "--base-seed",
            "20267690",
            "--policy",
            "heuristic",
            "--preset",
            "fast",
            "--max-draw-rate-percent",
            "0",
            "--format",
            "json",
        ])
        .output()
        .expect("run sgs-sim smoke --format json");
    assert!(json_out.status.success());
    let parsed: serde_json::Value =
        serde_json::from_slice(&json_out.stdout).expect("valid JSON output");
    assert!(parsed["faction_win_rate_cis"]["renegade"]["low_pct"].is_number());
    assert_eq!(parsed["diagnostics"]["games_run"], 2);
}
