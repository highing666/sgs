use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use sgs_ai::{
    AiEngineMode, AiPreset, AiSeat, EvalContext, Evaluator, FactionValues, MindsetAdvisor,
    NoopMindsetAdvisor, PolicyPrior, SearchBudget, StaticEvaluator,
};
use sgs_core::{
    Action, CardKind, CardSpec, EquipSlot, GeneralId, MatchConfig, Phase, PlayerView, PromptKind,
    Rank, RecordingSink, Role, ScenarioBuilder, Seat, SeatDeterminizer, SimWorld, SkillId,
    StepOutcome, Suit, ViewerScope, apply_action, card_def, project_events, project_view,
    step_until_decision, validate_action, verify_zero_leakage,
};

#[test]
fn presets_engine_mode_and_builder_seams_match_m4_contract() {
    // 1. Updated M4 simulation counts, wall-clock caps, and worker thread defaults.
    assert_eq!(AiPreset::Fast.default_simulations(), 128);
    assert_eq!(AiPreset::Standard.default_simulations(), 512);
    assert_eq!(AiPreset::Master.default_simulations(), 1536);

    assert_eq!(AiPreset::Fast.default_time_cap_ms(), 500);
    assert_eq!(AiPreset::Standard.default_time_cap_ms(), 2500);
    assert_eq!(AiPreset::Master.default_time_cap_ms(), 5000);

    let avail = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    assert_eq!(AiPreset::Fast.default_worker_threads(), 1);
    assert_eq!(
        AiPreset::Standard.default_worker_threads(),
        4usize.min(avail).max(1)
    );
    assert_eq!(
        AiPreset::Master.default_worker_threads(),
        6usize.min(avail).max(1)
    );

    // 2. Default engine mode is FullSearch, with builder/getter/setter + worker thread override.
    assert_eq!(AiEngineMode::default(), AiEngineMode::FullSearch);

    struct FlatEval;
    impl Evaluator for FlatEval {
        fn evaluate(&self, _world: &SimWorld) -> FactionValues {
            FactionValues {
                lord_team: 0.5,
                rebel: 0.5,
                renegade: 0.5,
            }
        }
    }

    let mut ai = AiSeat::new(Seat(1), AiPreset::Standard)
        .with_engine_mode(AiEngineMode::NoBeliefSearch)
        .with_worker_threads(Some(2))
        .with_evaluator(Box::new(FlatEval))
        .with_mindset_advisor(Box::new(NoopMindsetAdvisor));

    assert_eq!(ai.engine_mode(), AiEngineMode::NoBeliefSearch);
    assert_eq!(ai.worker_threads(), Some(2));

    ai.set_engine_mode(AiEngineMode::HeuristicOnly);
    assert_eq!(ai.engine_mode(), AiEngineMode::HeuristicOnly);

    ai.set_worker_threads(None);
    assert_eq!(ai.worker_threads(), None);

    ai.set_evaluator(Box::new(StaticEvaluator::default()));
    ai.set_mindset_advisor(Box::new(NoopMindsetAdvisor));
}

#[test]
fn fixed_simulations_is_bit_identical_across_repeated_runs_and_worker_thread_counts() {
    let mut runner = ScenarioBuilder::new(9501)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_hp(Seat(0), 3, 5)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::EightDiagram),
                CardSpec::kind(CardKind::Snatch),
                CardSpec::kind(CardKind::Indulgence),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    struct CountingEval {
        inner: StaticEvaluator,
        calls: Arc<AtomicU32>,
    }
    impl Evaluator for CountingEval {
        fn evaluate(&self, world: &SimWorld) -> FactionValues {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.inner.evaluate(world)
        }
    }

    for mode in [AiEngineMode::FullSearch, AiEngineMode::NoBeliefSearch] {
        for seed in [42u64, 1337u64, 99999u64] {
            let calls_t1 = Arc::new(AtomicU32::new(0));
            let calls_t4 = Arc::new(AtomicU32::new(0));

            let mut ai_t1_a = AiSeat::new(Seat(0), AiPreset::Standard)
                .with_engine_mode(mode)
                .with_worker_threads(Some(1))
                .with_evaluator(Box::new(CountingEval {
                    inner: StaticEvaluator::default(),
                    calls: Arc::clone(&calls_t1),
                }));
            let mut ai_t1_b = AiSeat::new(Seat(0), AiPreset::Standard)
                .with_engine_mode(mode)
                .with_worker_threads(Some(1));
            let mut ai_t2 = AiSeat::new(Seat(0), AiPreset::Standard)
                .with_engine_mode(mode)
                .with_worker_threads(Some(2));
            let mut ai_t4 = AiSeat::new(Seat(0), AiPreset::Standard)
                .with_engine_mode(mode)
                .with_worker_threads(Some(4))
                .with_evaluator(Box::new(CountingEval {
                    inner: StaticEvaluator::default(),
                    calls: Arc::clone(&calls_t4),
                }));

            let budget = SearchBudget::FixedSimulations(64);
            let act_t1_a = ai_t1_a.decide(&view, Some(det), budget, seed);
            let act_t1_b = ai_t1_b.decide(&view, Some(det), budget, seed);
            let act_t2 = ai_t2.decide(&view, Some(det), budget, seed);
            let act_t4 = ai_t4.decide(&view, Some(det), budget, seed);

            assert!(validate_action(runner.state(), &prompt, &act_t1_a).is_ok());
            assert_eq!(act_t1_a, act_t1_b, "repeated runs must be bit-identical");
            assert_eq!(
                act_t1_a, act_t2,
                "1 thread vs 2 threads must be bit-identical ({mode:?}, seed={seed})"
            );
            assert_eq!(
                act_t1_a, act_t4,
                "1 thread vs 4 threads must be bit-identical ({mode:?}, seed={seed})"
            );
            assert_eq!(
                calls_t1.load(Ordering::Relaxed),
                64,
                "FixedSimulations(64) must run all 64 simulations with zero wall-clock Early Stopping"
            );
            assert_eq!(
                calls_t4.load(Ordering::Relaxed),
                64,
                "FixedSimulations(64) across 4 threads must run exact 64 simulations"
            );
        }
    }
}

#[test]
fn custom_evaluator_mindset_advisor_and_engine_modes_steer_decisions() {
    struct PreferEndPlayPrior;
    impl PolicyPrior for PreferEndPlayPrior {
        fn score_action(&self, _ctx: &EvalContext, _view: &PlayerView, action: &Action) -> i32 {
            match action {
                Action::EndPlayPhase => 500,
                _ => 10,
            }
        }
    }

    struct RewardArmorEval {
        calls: Arc<AtomicU32>,
    }
    impl Evaluator for RewardArmorEval {
        fn evaluate(&self, world: &SimWorld) -> FactionValues {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let has_armor = world.equip(Seat(0), EquipSlot::Armor).is_some();
            FactionValues {
                lord_team: if has_armor { 1.0 } else { 0.0 },
                rebel: if has_armor { 0.0 } else { 1.0 },
                renegade: 0.2,
            }
        }
    }

    struct InvertMindset;
    impl MindsetAdvisor for InvertMindset {
        fn adjust_values(&self, _world: &SimWorld, values: FactionValues) -> FactionValues {
            FactionValues {
                lord_team: 1.0 - values.lord_team,
                rebel: 1.0 - values.rebel,
                renegade: values.renegade,
            }
        }
    }

    let mut runner = ScenarioBuilder::new(9502)
        .seat_role(Seat(0), Role::Lord)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::EightDiagram)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    // 1. HeuristicOnly uses PolicyPrior directly (0 evaluator calls) -> EndPlayPhase.
    let heur_calls = Arc::new(AtomicU32::new(0));
    let mut heur_ai = AiSeat::with_prior(Seat(0), AiPreset::Standard, Box::new(PreferEndPlayPrior))
        .with_engine_mode(AiEngineMode::HeuristicOnly)
        .with_evaluator(Box::new(RewardArmorEval {
            calls: Arc::clone(&heur_calls),
        }));
    let heur_act = heur_ai.decide(&view, Some(det), SearchBudget::FixedSimulations(64), 7);
    assert_eq!(heur_act, Action::EndPlayPhase);
    assert_eq!(heur_calls.load(Ordering::Relaxed), 0);

    // 2. FullSearch with RewardArmorEval overrides PreferEndPlayPrior -> equips EightDiagram!
    let search_calls = Arc::new(AtomicU32::new(0));
    let mut search_ai =
        AiSeat::with_prior(Seat(0), AiPreset::Standard, Box::new(PreferEndPlayPrior))
            .with_engine_mode(AiEngineMode::FullSearch)
            .with_evaluator(Box::new(RewardArmorEval {
                calls: Arc::clone(&search_calls),
            }));
    let search_act = search_ai.decide(&view, Some(det), SearchBudget::FixedSimulations(64), 7);
    assert!(validate_action(runner.state(), &prompt, &search_act).is_ok());
    assert!(
        matches!(&search_act, Action::UseCard { cards, .. } if card_def(cards[0]).kind == CardKind::EightDiagram),
        "FullSearch + RewardArmorEval must equip EightDiagram, got {search_act:?}"
    );
    assert_eq!(search_calls.load(Ordering::Relaxed), 64);

    // 3. Adding InvertMindset flips RewardArmorEval -> picks EndPlayPhase!
    let mut mindset_ai =
        AiSeat::with_prior(Seat(0), AiPreset::Standard, Box::new(PreferEndPlayPrior))
            .with_engine_mode(AiEngineMode::FullSearch)
            .with_evaluator(Box::new(RewardArmorEval {
                calls: Arc::new(AtomicU32::new(0)),
            }))
            .with_mindset_advisor(Box::new(InvertMindset));
    let mindset_act = mindset_ai.decide(&view, Some(det), SearchBudget::FixedSimulations(64), 7);
    assert_eq!(
        mindset_act,
        Action::EndPlayPhase,
        "MindsetAdvisor inverting armor value must steer search back to EndPlayPhase"
    );
}

#[test]
fn time_limit_returns_under_1ms_with_zero_sims_for_single_candidate_prompt() {
    struct CountingEval {
        inner: StaticEvaluator,
        calls: Arc<AtomicU32>,
    }
    impl Evaluator for CountingEval {
        fn evaluate(&self, world: &SimWorld) -> FactionValues {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.inner.evaluate(world)
        }
    }

    // Empty-hand PlayPhase -> sole legal candidate is `Action::EndPlayPhase`.
    let mut runner = ScenarioBuilder::new(9510)
        .seat_role(Seat(0), Role::Lord)
        .seat_hand(Seat(0), &[])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    let calls = Arc::new(AtomicU32::new(0));
    let mut ai = AiSeat::new(Seat(0), AiPreset::Master).with_evaluator(Box::new(CountingEval {
        inner: StaticEvaluator::default(),
        calls: Arc::clone(&calls),
    }));

    // Warm up allocator/cache once, then measure timed single-candidate instant return.
    let _ = ai.decide(
        &view,
        Some(det),
        SearchBudget::TimeLimit(Duration::from_secs(5)),
        1,
    );
    calls.store(0, Ordering::Relaxed);

    let t0 = Instant::now();
    let action = ai.decide(
        &view,
        Some(det),
        SearchBudget::TimeLimit(Duration::from_secs(5)),
        2,
    );
    let elapsed = t0.elapsed();

    assert_eq!(action, Action::EndPlayPhase);
    assert!(validate_action(runner.state(), &prompt, &action).is_ok());
    assert_eq!(
        calls.load(Ordering::Relaxed),
        0,
        "single-candidate prompt must execute 0 simulations"
    );
    assert!(
        elapsed < Duration::from_millis(1),
        "single-candidate prompt must return in < 1 ms, took {elapsed:?}"
    );
}

#[test]
fn time_limit_respects_min_cap_window_tiering_and_early_stopping() {
    struct RewardArmorEval {
        calls: Arc<AtomicU32>,
    }
    impl Evaluator for RewardArmorEval {
        fn evaluate(&self, world: &SimWorld) -> FactionValues {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let has_armor = world.equip(Seat(0), EquipSlot::Armor).is_some();
            FactionValues {
                lord_team: if has_armor { 1.0 } else { 0.0 },
                rebel: if has_armor { 0.0 } else { 1.0 },
                renegade: 0.2,
            }
        }
    }

    let mut runner = ScenarioBuilder::new(9511)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::EightDiagram)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    // 1. Tight room_cap (40ms) bounds Standard preset (2500ms) -> `min(preset_cap, room_cap)`.
    let tight_calls = Arc::new(AtomicU32::new(0));
    let mut tight_ai =
        AiSeat::new(Seat(0), AiPreset::Standard).with_evaluator(Box::new(RewardArmorEval {
            calls: Arc::clone(&tight_calls),
        }));
    let t0 = Instant::now();
    let tight_act = tight_ai.decide(
        &view,
        Some(det),
        SearchBudget::TimeLimit(Duration::from_millis(40)),
        77,
    );
    let tight_elapsed = t0.elapsed();
    assert!(validate_action(runner.state(), &prompt, &tight_act).is_ok());
    assert!(tight_calls.load(Ordering::Relaxed) > 0);
    assert!(
        tight_elapsed < Duration::from_millis(300),
        "room_cap=40ms must not wait for 2500ms preset cap, took {tight_elapsed:?}"
    );

    // 2. Clearly dominating root move (`1.0` vs `0.0`) under 1200ms TimeLimit triggers
    //    Early Stopping right after `>= 25%` time (300ms) and `>= 128` sims!
    let es_calls = Arc::new(AtomicU32::new(0));
    let mut es_ai =
        AiSeat::new(Seat(0), AiPreset::Standard).with_evaluator(Box::new(RewardArmorEval {
            calls: Arc::clone(&es_calls),
        }));
    let t1 = Instant::now();
    let es_act = es_ai.decide(
        &view,
        Some(det),
        SearchBudget::TimeLimit(Duration::from_millis(1200)),
        88,
    );
    let es_elapsed = t1.elapsed();
    assert!(
        matches!(&es_act, Action::UseCard { cards, .. } if card_def(cards[0]).kind == CardKind::EightDiagram),
        "dominating armor action must win Early Stopping search, got {es_act:?}"
    );
    assert!(
        es_calls.load(Ordering::Relaxed) >= 128,
        "Early Stopping must require >= 128 total sims, got {}",
        es_calls.load(Ordering::Relaxed)
    );
    assert!(
        es_elapsed >= Duration::from_millis(280),
        "Early Stopping must not fire before 25% allocated time (300ms), fired at {es_elapsed:?}"
    );
    assert!(
        es_elapsed < Duration::from_millis(900),
        "Early Stopping must finish well before full 1200ms deadline, took {es_elapsed:?}"
    );
}

#[test]
fn time_limit_window_tiering_caps_simple_trigger_at_twenty_percent_of_preset() {
    struct FlatEval {
        calls: Arc<AtomicU32>,
    }
    impl Evaluator for FlatEval {
        fn evaluate(&self, _world: &SimWorld) -> FactionValues {
            self.calls.fetch_add(1, Ordering::Relaxed);
            FactionValues {
                lord_team: 0.5,
                rebel: 0.5,
                renegade: 0.5,
            }
        }
    }

    // Trigger prompt (`ChooseTriggerSkill`): 20% window tier!
    // Under Fast preset (500ms cap) and room_cap=5000ms:
    // effective_cap = min(500ms, 5000ms) = 500ms -> 20% tier = 100ms!
    // FlatEval guarantees Early Stopping never triggers (0.0 value lead < 0.08).
    let mut runner = ScenarioBuilder::new(9512)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(4)) // Jie Zhen Ji (Luoshen at Prepare phase)
        .enable_all_general_skills()
        .start_at(Seat(0), Phase::Prepare)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::ChooseTriggerSkill { .. }));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    let calls = Arc::new(AtomicU32::new(0));
    let mut ai = AiSeat::new(Seat(0), AiPreset::Fast).with_evaluator(Box::new(FlatEval {
        calls: Arc::clone(&calls),
    }));

    let t0 = Instant::now();
    let act = ai.decide(
        &view,
        Some(det),
        SearchBudget::TimeLimit(Duration::from_secs(5)),
        99,
    );
    let elapsed = t0.elapsed();

    assert!(validate_action(runner.state(), &prompt, &act).is_ok());
    assert!(calls.load(Ordering::Relaxed) > 0);
    assert!(
        elapsed < Duration::from_millis(350),
        "Fast (500ms) x 20% simple trigger tier = 100ms must finish well under 350ms, took {elapsed:?}"
    );
}

#[test]
fn search_sequences_multi_card_play_phase_alcohol_slash_lethal_combo() {
    // Rebel Seat(1) holds `[Alcohol, Slash]` against 2-HP empty-hand Lord Seat(0).
    // Even under a PolicyPrior that strongly prefers playing `Slash` immediately (+300) over
    // `Alcohol` (+10), SO-ISMCTS must look ahead to depth 1 (`acting_seat == viewer`, exact
    // Action key) and discover `Alcohol -> Slash` = 2 damage lethal (`RebelWin` = 1.0)!
    struct PreferSlashFirstPrior;
    impl PolicyPrior for PreferSlashFirstPrior {
        fn score_action(&self, _ctx: &EvalContext, _view: &PlayerView, action: &Action) -> i32 {
            match action {
                Action::UseCard { cards, .. } if card_def(cards[0]).kind.is_slash() => 300,
                Action::UseCard { cards, .. } if card_def(cards[0]).kind == CardKind::Alcohol => 10,
                Action::EndPlayPhase => 0,
                _ => 5,
            }
        }
    }

    let mut runner = ScenarioBuilder::new(9520)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_hp(Seat(0), 2, 5)
        .seat_hand(Seat(0), &[])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Alcohol, Suit::Spade),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();

    let prompt1 = runner.expect_prompt(Seat(1));
    let view1 = project_view(runner.state(), ViewerScope::Seat(Seat(1)));
    let det1 = SeatDeterminizer::from_state(runner.state(), Seat(1));

    let mut ai = AiSeat::with_prior(Seat(1), AiPreset::Standard, Box::new(PreferSlashFirstPrior));
    let act1 = ai.decide(&view1, Some(det1), SearchBudget::FixedSimulations(96), 2026);
    assert!(validate_action(runner.state(), &prompt1, &act1).is_ok());
    assert!(
        matches!(&act1, Action::UseCard { cards, .. } if card_def(cards[0]).kind == CardKind::Alcohol),
        "SO-ISMCTS must play Alcohol BEFORE Slash to secure 2-damage lethal on Lord, got {act1:?}"
    );

    // Step 2: after drinking Alcohol, Rebel must follow up with Slash on Lord!
    runner.act(Seat(1), act1);
    let prompt2 = runner.expect_prompt(Seat(1));
    let view2 = project_view(runner.state(), ViewerScope::Seat(Seat(1)));
    let det2 = SeatDeterminizer::from_state(runner.state(), Seat(1));
    let act2 = ai.decide(&view2, Some(det2), SearchBudget::FixedSimulations(64), 2027);
    assert!(validate_action(runner.state(), &prompt2, &act2).is_ok());
    assert!(
        matches!(
            &act2,
            Action::UseCard { cards, targets, .. }
                if card_def(cards[0]).kind.is_slash() && targets.as_slice() == [Seat::LORD]
        ),
        "SO-ISMCTS must follow Alcohol with lethal Slash on Lord, got {act2:?}"
    );
}

#[test]
fn search_sequences_qinggang_equip_before_black_slash_vs_renwang_shield() {
    // Rebel Seat(1) holds `[QinggangSword, Black Slash]` against 1-HP empty-hand Lord wearing
    // `RenwangShield` (which blocks Black Slash unless QinggangSword is equipped first!).
    let mut runner = ScenarioBuilder::new(9521)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_hp(Seat(0), 1, 5)
        .seat_hand(Seat(0), &[])
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::RenwangShield, Suit::Club),
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::QinggangSword, Suit::Spade),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();

    let prompt1 = runner.expect_prompt(Seat(1));
    let view1 = project_view(runner.state(), ViewerScope::Seat(Seat(1)));
    let det1 = SeatDeterminizer::from_state(runner.state(), Seat(1));

    let mut ai = AiSeat::new(Seat(1), AiPreset::Standard);
    let act1 = ai.decide(&view1, Some(det1), SearchBudget::FixedSimulations(96), 3001);
    assert!(validate_action(runner.state(), &prompt1, &act1).is_ok());
    assert!(
        matches!(&act1, Action::UseCard { cards, .. } if card_def(cards[0]).kind == CardKind::QinggangSword),
        "SO-ISMCTS must equip QinggangSword first to bypass RenwangShield, got {act1:?}"
    );

    runner.act(Seat(1), act1);
    let prompt2 = runner.expect_prompt(Seat(1));
    let view2 = project_view(runner.state(), ViewerScope::Seat(Seat(1)));
    let det2 = SeatDeterminizer::from_state(runner.state(), Seat(1));
    let act2 = ai.decide(&view2, Some(det2), SearchBudget::FixedSimulations(64), 3002);
    assert!(validate_action(runner.state(), &prompt2, &act2).is_ok());
    assert!(
        matches!(
            &act2,
            Action::UseCard { cards, targets, .. }
                if card_def(cards[0]).kind.is_slash() && targets.as_slice() == [Seat::LORD]
        ),
        "After equipping QinggangSword, SO-ISMCTS must finish Lord with Black Slash, got {act2:?}"
    );
}

#[test]
fn renegade_search_avoids_kingmaking_in_phase_a_and_eliminates_lord_in_phase_b() {
    // Phase A: Lord is at 1 HP with empty hand while Rebels are alive.
    // Renegade Seat(1) holds `SavageAssault` — even with a naive PolicyPrior that favors
    // `SavageAssault`, SO-ISMCTS sees that casting it kills the Lord (`RebelWin` -> `renegade = 0.0`)
    // and MUST choose `EndPlayPhase` instead!
    struct NaiveAoePrior;
    impl PolicyPrior for NaiveAoePrior {
        fn score_action(&self, _ctx: &EvalContext, _view: &PlayerView, action: &Action) -> i32 {
            match action {
                Action::UseCard { cards, .. }
                    if card_def(cards[0]).kind == CardKind::SavageAssault =>
                {
                    250
                }
                Action::EndPlayPhase => 0,
                _ => 10,
            }
        }
    }

    let mut phase_a = ScenarioBuilder::new(9530)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Renegade)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Loyalist)
        .seat_role(Seat(7), Role::Loyalist)
        .seat_hp(Seat(0), 1, 5)
        .seat_hand(Seat(0), &[])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::SavageAssault)])
        .seat_hand(Seat(2), &[])
        .seat_hand(Seat(3), &[])
        .seat_hand(Seat(4), &[])
        .seat_hand(Seat(5), &[])
        .seat_hand(Seat(6), &[])
        .seat_hand(Seat(7), &[])
        .start_at(Seat(1), Phase::Play)
        .build();
    let prompt_a = phase_a.expect_prompt(Seat(1));
    let view_a = project_view(phase_a.state(), ViewerScope::Seat(Seat(1)));
    let det_a = SeatDeterminizer::from_state(phase_a.state(), Seat(1));

    let mut ren_a = AiSeat::with_prior(Seat(1), AiPreset::Standard, Box::new(NaiveAoePrior));
    let act_a = ren_a.decide(
        &view_a,
        Some(det_a),
        SearchBudget::FixedSimulations(96),
        4001,
    );
    assert!(validate_action(phase_a.state(), &prompt_a, &act_a).is_ok());
    assert_eq!(
        act_a,
        Action::EndPlayPhase,
        "Phase A Renegade must hold SavageAssault rather than Kingmaking Rebels by killing 1-HP Lord"
    );

    // Phase B (1v1 endgame): All Rebels & Loyalists dead; only 1-HP empty-hand Lord and
    // Renegade Seat(1) remain. Renegade holds `Slash` -> MUST kill Lord (`RenegadeWin` = 1.0)!
    let mut phase_b = ScenarioBuilder::new(9531)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Renegade)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Loyalist)
        .seat_role(Seat(7), Role::Loyalist)
        .seat_hp(Seat(0), 1, 5)
        .seat_hand(Seat(0), &[])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .start_at(Seat(1), Phase::Play)
        .build();
    let prompt_b = phase_b.expect_prompt(Seat(1));
    let view_b = project_view(phase_b.state(), ViewerScope::Seat(Seat(1)));
    let det_b = SeatDeterminizer::from_state(phase_b.state(), Seat(1));

    let mut ren_b = AiSeat::new(Seat(1), AiPreset::Standard);
    let act_b = ren_b.decide(
        &view_b,
        Some(det_b),
        SearchBudget::FixedSimulations(64),
        4002,
    );
    assert!(validate_action(phase_b.state(), &prompt_b, &act_b).is_ok());
    assert!(
        matches!(
            &act_b,
            Action::UseCard { cards, targets, .. }
                if card_def(cards[0]).kind.is_slash() && targets.as_slice() == [Seat::LORD]
        ),
        "Phase B 1v1 Renegade must eliminate 1-HP Lord for RenegadeWin, got {act_b:?}"
    );
}

#[test]
fn full_search_and_no_belief_search_maintain_100_percent_legality_across_real_match_steps() {
    for mode in [AiEngineMode::FullSearch, AiEngineMode::NoBeliefSearch] {
        let mut state = sgs_core::GameState::new_match(MatchConfig::standard_eight_player(), 8801);
        let mut seats: [AiSeat; 8] = std::array::from_fn(|s| {
            AiSeat::new(Seat(s as u8), AiPreset::Fast)
                .with_engine_mode(mode)
                .with_worker_threads(Some(2))
        });

        let mut decisions = 0usize;
        while decisions < 30 {
            let mut sink = RecordingSink::new();
            let outcome = step_until_decision(&mut state, &mut sink);
            for (s, seat_ai) in seats.iter_mut().enumerate() {
                let projected =
                    project_events(&state, ViewerScope::Seat(Seat(s as u8)), sink.events());
                for ev in &projected {
                    seat_ai.observe(ev);
                }
            }
            let prompt = match outcome {
                StepOutcome::NeedDecision(p) => p,
                StepOutcome::Finished(_) => break,
            };

            let view = project_view(&state, ViewerScope::Seat(prompt.seat));
            let det = SeatDeterminizer::from_state(&state, prompt.seat);
            let action = seats[prompt.seat.index()].decide(
                &view,
                Some(det),
                SearchBudget::FixedSimulations(24),
                9000 + decisions as u64,
            );
            assert!(
                validate_action(&state, &prompt, &action).is_ok(),
                "{mode:?} produced illegal action {action:?} at step {decisions} for {:?}",
                prompt.kind
            );

            let mut act_sink = RecordingSink::new();
            apply_action(&mut state, action, &mut act_sink).expect("apply_action");
            for (s, seat_ai) in seats.iter_mut().enumerate() {
                let projected =
                    project_events(&state, ViewerScope::Seat(Seat(s as u8)), act_sink.events());
                for ev in &projected {
                    seat_ai.observe(ev);
                }
            }
            assert!(state.verify_invariants().is_ok());
            assert!(verify_zero_leakage(&state).is_ok());
            decisions += 1;
        }
        assert!(
            decisions >= 12,
            "{mode:?} must progress cleanly past Drafting into real Playing decisions"
        );
    }
}

#[test]
fn full_search_uses_observed_beliefs_to_target_proven_rebel_over_suspected_ally() {
    // Lord Seat(0) holds a single `Slash` in PlayPhase; Seat(1) and Seat(7) are both at 1 HP
    // with empty hands and distance 1 from Lord.
    // Lord observes Seat(1) Slashing Lord (strongly raising P(Seat(1) = Rebel)) while Seat(7)
    // previously healed Lord with Peach (strongly raising P(Seat(7) = Loyalist)).
    // Even under a uniform PolicyPrior, `FullSearch` must target Seat(1) (killing Rebel = +3 cards
    // and Rebel eliminated) rather than Seat(7) (killing Loyalist = Lord discards all cards!).
    struct FlatPlayPrior;
    impl PolicyPrior for FlatPlayPrior {
        fn score_action(&self, _ctx: &EvalContext, _view: &PlayerView, action: &Action) -> i32 {
            match action {
                Action::UseCard { .. } => 100,
                Action::EndPlayPhase => 0,
                _ => 0,
            }
        }
    }

    let mut runner = ScenarioBuilder::new(9540)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(7), Role::Loyalist)
        .seat_hp(Seat(0), 3, 5)
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(7), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[])
        .seat_hand(Seat(7), &[])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    let mut lord_ai = AiSeat::with_prior(Seat(0), AiPreset::Standard, Box::new(FlatPlayPrior))
        .with_engine_mode(AiEngineMode::FullSearch);

    // Feed public ViewEvents: Seat(1) Slashed Lord; Seat(7) used Peach on Lord.
    lord_ai.observe(&sgs_core::ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Slash,
        cards: vec![sgs_core::CardId(0)],
        targets: vec![Seat::LORD],
    });
    lord_ai.observe(&sgs_core::ViewEvent::CardUsed {
        seat: Seat(7),
        kind: CardKind::Peach,
        cards: vec![sgs_core::CardId(30)],
        targets: vec![Seat::LORD],
    });

    let marginals = lord_ai.role_marginals(Role::Lord);
    assert!(
        marginals[1][2] > marginals[7][2],
        "belief filter must assign higher Rebel probability to Seat(1) than Seat(7)"
    );

    let act = lord_ai.decide(&view, Some(det), SearchBudget::FixedSimulations(96), 5001);
    assert!(validate_action(runner.state(), &prompt, &act).is_ok());
    assert!(
        matches!(
            &act,
            Action::UseCard { targets, .. } if targets.as_slice() == [Seat(1)]
        ),
        "FullSearch must exploit observed belief to Slash proven Rebel Seat(1) over Loyalist Seat(7), got {act:?}"
    );
}

#[test]
fn deep_tree_folding_does_not_suppress_active_tactical_trigger_skills() {
    use std::sync::Mutex;

    struct RecordingPrior {
        inner: sgs_ai::HeuristicPrior,
        seen_triggers: Arc<Mutex<Vec<sgs_core::SkillId>>>,
    }
    impl PolicyPrior for RecordingPrior {
        fn score_action(&self, ctx: &EvalContext, view: &PlayerView, action: &Action) -> i32 {
            if let Action::TriggerSkill { skill_id } = action {
                self.seen_triggers.lock().unwrap().push(*skill_id);
            }
            self.inner.score_action(ctx, view, action)
        }
    }

    // 1. IceSword at depth > 0: Lord Seat(0) equips IceSword & holds a Black Slash; neighbors
    //    Seat(2)/Seat(6) have DefensiveHorse (out of range 2) and Seat(7) has RenwangShield
    //    (immune to Black Slash), so `Slash(Seat(1))` is the sole offensive root move and enters
    //    interior MCTS expansion where `ChooseTriggerSkill(IceSword)` opens at depth > 0.
    let mut runner_ice = ScenarioBuilder::new(9560)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GeneralId(2)) // jie_guojia
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 3, 3)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::IceSword))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::Dilu))
        .seat_equip(Seat(6), CardSpec::kind(CardKind::Jueying))
        .seat_equip(Seat(7), CardSpec::kind(CardKind::RenwangShield))
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _prompt_ice = runner_ice.expect_prompt(Seat(0));
    let view_ice = project_view(runner_ice.state(), ViewerScope::Seat(Seat(0)));
    let det_ice = SeatDeterminizer::from_state(runner_ice.state(), Seat(0));
    let seen_ice = Arc::new(Mutex::new(Vec::new()));
    let mut ai_ice = AiSeat::with_prior(
        Seat(0),
        AiPreset::Standard,
        Box::new(RecordingPrior {
            inner: sgs_ai::HeuristicPrior,
            seen_triggers: Arc::clone(&seen_ice),
        }),
    )
    .with_worker_threads(Some(1));
    let _ = ai_ice.decide(
        &view_ice,
        Some(det_ice),
        SearchBudget::FixedSimulations(96),
        7001,
    );
    assert!(
        seen_ice
            .lock()
            .unwrap()
            .contains(&sgs_core::SkillId::IceSword),
        "MCTS depth > 0 must NOT fold tactical IceSword trigger to Pass; seen={:?}",
        *seen_ice.lock().unwrap()
    );

    // 2. Guanxing at depth > 0: Seat(0) ends PlayPhase with 0 cards -> Seat(1) is Zhuge Liang
    //    whose Prepare phase opens ChooseTriggerSkill(Guanxing) inside the 1-Round rollout!
    let mut runner_gx = ScenarioBuilder::new(9561)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GeneralId(13)) // zhugeliang (Guanxing)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 3, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _prompt_gx = runner_gx.expect_prompt(Seat(0));
    let view_gx = project_view(runner_gx.state(), ViewerScope::Seat(Seat(0)));
    let det_gx = SeatDeterminizer::from_state(runner_gx.state(), Seat(0));
    let seen_gx = Arc::new(Mutex::new(Vec::new()));
    let mut ai_gx = AiSeat::with_prior(
        Seat(0),
        AiPreset::Standard,
        Box::new(RecordingPrior {
            inner: sgs_ai::HeuristicPrior,
            seen_triggers: Arc::clone(&seen_gx),
        }),
    )
    .with_worker_threads(Some(1));
    let _ = ai_gx.decide(
        &view_gx,
        Some(det_gx),
        SearchBudget::FixedSimulations(32),
        7002,
    );
    assert!(
        seen_gx
            .lock()
            .unwrap()
            .contains(&sgs_core::SkillId::Guanxing),
        "MCTS depth > 0 must NOT fold tactical Guanxing trigger to Pass; seen={:?}",
        *seen_gx.lock().unwrap()
    );
}

#[test]
fn fixed_simulations_supports_six_workers_and_stays_bit_identical_across_1_4_6_threads() {
    let mut runner = ScenarioBuilder::new(9565)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_hp(Seat(0), 3, 5)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::Snatch),
                CardSpec::kind(CardKind::Indulgence),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    let budget = SearchBudget::FixedSimulations(72);
    let mut ai_t1 = AiSeat::new(Seat(0), AiPreset::Master).with_worker_threads(Some(1));
    let mut ai_t4 = AiSeat::new(Seat(0), AiPreset::Master).with_worker_threads(Some(4));
    let mut ai_t6 = AiSeat::new(Seat(0), AiPreset::Master).with_worker_threads(Some(6));

    assert_eq!(ai_t1.effective_worker_threads_for(budget), 1);
    assert_eq!(ai_t4.effective_worker_threads_for(budget), 4);
    assert_eq!(ai_t6.effective_worker_threads_for(budget), 6);

    let act_t1 = ai_t1.decide(&view, Some(det), budget, 2026);
    let act_t4 = ai_t4.decide(&view, Some(det), budget, 2026);
    let act_t6 = ai_t6.decide(&view, Some(det), budget, 2026);

    assert!(validate_action(runner.state(), &prompt, &act_t1).is_ok());
    assert_eq!(act_t1, act_t4, "1 vs 4 threads must be bit-identical");
    assert_eq!(act_t1, act_t6, "1 vs 6 threads must be bit-identical");
}

fn general_by_code(code: &str) -> GeneralId {
    (0..32u8)
        .map(GeneralId)
        .find(|&id| sgs_core::general_def(id).code == code)
        .unwrap_or_else(|| panic!("unknown general code {code}"))
}

#[test]
fn issue86_yiji_at_low_hp_with_lifesaving_cards_triggers_and_preserves_peach() {
    use sgs_core::{SkillId, Timing};

    // Mirrors #82/#86 match-3 frame 100: Rebel `jie_guojia` at 1/3 HP after taking AOE damage
    // from Lord while holding lifesaving defense (`Peach`, `Alcohol`, `RenwangShield`) plus
    // offensive/surplus cards. SO-ISMCTS must trigger `Yiji` (not `Pass`) and must not hand away
    // its lifesaving `Peach` to a healthier ally.
    let runner = ScenarioBuilder::new(9861)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Loyalist)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Loyalist)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), general_by_code("yuanshao"))
        .seat_general(Seat(2), general_by_code("jie_guojia"))
        .enable_all_general_skills()
        .seat_hp(Seat(0), 5, 5)
        .seat_hp(Seat(1), 3, 4)
        .seat_hp(Seat(2), 2, 3)
        .seat_hp(Seat(3), 3, 4)
        .seat_hp(Seat(4), 3, 4)
        .seat_hp(Seat(5), 3, 4)
        .seat_hp(Seat(6), 3, 4)
        .seat_hp(Seat(7), 3, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::ArcheryAttack),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::VineArmor),
                CardSpec::kind(CardKind::RenwangShield),
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(3),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(5),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(6),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(7),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let mut state = *runner.state();
    let mut sink = RecordingSink::new();
    let _ = step_until_decision(&mut state, &mut sink);
    let aoe = state.zones.hand(Seat(0))[0];
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![aoe],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut sink,
    )
    .unwrap();
    let trig_prompt = loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p)
                if p.seat == Seat(2)
                    && matches!(
                        p.kind,
                        PromptKind::ChooseTriggerSkill {
                            timing: Timing::Damaged,
                            ..
                        }
                    ) =>
            {
                break p;
            }
            StepOutcome::NeedDecision(_) => {
                apply_action(&mut state, Action::Pass, &mut sink).unwrap();
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    };
    assert_eq!(state.players[2].hp, 1, "jie_guojia must be at 1/3 HP");

    let view = project_view(&state, ViewerScope::Seat(Seat(2)));
    let det = SeatDeterminizer::from_state(&state, Seat(2));
    for seed in [1001u64, 2002, 3003, 4004, 5005] {
        let mut ai = AiSeat::new(Seat(2), AiPreset::Standard).with_worker_threads(Some(1));
        let act = ai.decide(&view, Some(det), SearchBudget::FixedSimulations(512), seed);
        assert!(validate_action(&state, &trig_prompt, &act).is_ok());
        assert_eq!(
            act,
            Action::TriggerSkill {
                skill_id: SkillId::Yiji
            },
            "low-HP jie_guojia must trigger Yiji across seeds (seed={seed})"
        );
    }

    // Verify follow-up DistributeCards at 1/3 HP preserves own Peach (does not suicide-gift it).
    apply_action(
        &mut state,
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
        &mut sink,
    )
    .unwrap();
    let dist_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected DistributeCards prompt, got {other:?}"),
    };
    assert!(matches!(
        dist_prompt.kind,
        PromptKind::DistributeCards { .. }
    ));
    let dist_view = project_view(&state, ViewerScope::Seat(Seat(2)));
    let dist_det = SeatDeterminizer::from_state(&state, Seat(2));
    let mut ai = AiSeat::new(Seat(2), AiPreset::Standard)
        .with_engine_mode(AiEngineMode::HeuristicOnly)
        .with_worker_threads(Some(1));
    let dist_act = ai.decide(
        &dist_view,
        Some(dist_det),
        SearchBudget::FixedSimulations(64),
        1001,
    );
    if let Action::SubmitDistribution { assignments } = &dist_act {
        assert!(
            assignments
                .iter()
                .all(|a| card_def(a.card_id).kind != CardKind::Peach),
            "1/3 HP jie_guojia must not give away lifesaving Peach to a healthier ally: {dist_act:?}"
        );
    }
}

#[test]
fn issue86_jieming_triggers_when_non_hostile_target_eligible_and_avoids_lord() {
    use sgs_core::{SkillId, Timing};

    // Mirrors #82/#86 match-3 frame 110: Rebel `xunyu` at full hand (4/3) damaged by Lord
    // (`hand=2/5`, draw=3) while unknown/ally `Seat(1)` (`hand=3/4`, draw=1) is also eligible.
    // SO-ISMCTS must trigger `Jieming` (without depth-1 UCB1 poisoning from feeding Lord 3 cards).
    let runner = ScenarioBuilder::new(9862)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Loyalist)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Loyalist)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), general_by_code("yuanshao"))
        .seat_general(Seat(1), general_by_code("jie_sunquan"))
        .seat_general(Seat(3), general_by_code("xunyu"))
        .enable_all_general_skills()
        .seat_hp(Seat(0), 5, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 2, 3)
        .seat_hp(Seat(3), 2, 3)
        .seat_hp(Seat(4), 2, 3)
        .seat_hp(Seat(5), 3, 4)
        .seat_hp(Seat(6), 3, 3)
        .seat_hp(Seat(7), 3, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::ArcheryAttack),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .seat_hand(Seat(1), &[])
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(3),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(5),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(6),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(7),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let mut state = *runner.state();
    let mut sink = RecordingSink::new();
    let _ = step_until_decision(&mut state, &mut sink);
    let aoe = state.zones.hand(Seat(0))[0];
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![aoe],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut sink,
    )
    .unwrap();
    let trig_prompt = loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p)
                if p.seat == Seat(3)
                    && matches!(
                        p.kind,
                        PromptKind::ChooseTriggerSkill {
                            timing: Timing::Damaged,
                            ..
                        }
                    ) =>
            {
                break p;
            }
            StepOutcome::NeedDecision(_) => {
                apply_action(&mut state, Action::Pass, &mut sink).unwrap();
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    };

    let view = project_view(&state, ViewerScope::Seat(Seat(3)));
    let det = SeatDeterminizer::from_state(&state, Seat(3));
    for seed in [1001u64, 2002, 3003, 4004, 5005] {
        let mut ai = AiSeat::new(Seat(3), AiPreset::Standard).with_worker_threads(Some(1));
        // Seat(1) previously attacked Lord -> Bayesian belief identifies Seat(1) as a Rebel ally,
        // while Lord Seat(0) (hand=2/5, draw=3) is still eligible in `SelectTargets(Jieming)`.
        // `Action::Pass` is NOT pruned here because Seat(1)'s role is unrevealed in `PlayerView`,
        // so this specifically verifies that depth-1 `SelectTargets` search is not poisoned by
        // exploring feeding Lord 3 cards.
        ai.observe(&sgs_core::ViewEvent::CardUsed {
            seat: Seat(1),
            kind: CardKind::Slash,
            cards: vec![sgs_core::CardId(0)],
            targets: vec![Seat::LORD],
        });
        let act = ai.decide(&view, Some(det), SearchBudget::FixedSimulations(512), seed);
        assert!(validate_action(&state, &trig_prompt, &act).is_ok());
        assert_eq!(
            act,
            Action::TriggerSkill {
                skill_id: SkillId::Jieming
            },
            "Rebel xunyu with believed-Rebel eligible Seat(1) must trigger Jieming (seed={seed})"
        );
    }

    // Also verify follow-up `SelectTargets(Jieming)` targets Seat(1), never Lord Seat(0).
    apply_action(
        &mut state,
        Action::TriggerSkill {
            skill_id: SkillId::Jieming,
        },
        &mut sink,
    )
    .unwrap();
    let target_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected SelectTargets(Jieming), got {other:?}"),
    };
    let target_view = project_view(&state, ViewerScope::Seat(Seat(3)));
    let target_det = SeatDeterminizer::from_state(&state, Seat(3));
    let mut ai = AiSeat::new(Seat(3), AiPreset::Standard).with_worker_threads(Some(1));
    ai.observe(&sgs_core::ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Slash,
        cards: vec![sgs_core::CardId(0)],
        targets: vec![Seat::LORD],
    });
    let target_act = ai.decide(
        &target_view,
        Some(target_det),
        SearchBudget::FixedSimulations(256),
        1001,
    );
    assert!(validate_action(&state, &target_prompt, &target_act).is_ok());
    assert_eq!(
        target_act,
        Action::ConfirmTargets {
            targets: vec![Seat(1)]
        },
        "Rebel xunyu Jieming must target believed-Rebel Seat(1), never Lord Seat(0)"
    );
}

#[test]
fn issue86_jieming_multi_point_damage_triggers_repeats_for_allies_and_passes_when_only_enemy_eligible()
 {
    use sgs_core::{SkillId, Timing};

    // Part A: Loyalist `xunyu` takes 2-point drunk `Slash` damage with `hand = 0/3`, while
    // Lord `Seat(0)` also has `hand = 2/5`. Both repeat #1 (self 0->3) and repeat #2 (Lord 2->5)
    // must trigger `Jieming` consistently across seeds.
    let runner_a = ScenarioBuilder::new(9863)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(2), general_by_code("xunyu"))
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(2), 3, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(Seat(2), &[])
        .start_at(Seat(1), Phase::Play)
        .build();

    let mut state = *runner_a.state();
    let mut sink = RecordingSink::new();
    let _ = step_until_decision(&mut state, &mut sink);
    let alc = state.zones.hand(Seat(1))[0];
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![alc],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut sink,
    )
    .unwrap();
    let _ = step_until_decision(&mut state, &mut sink);
    let slash = state.zones.hand(Seat(1))[0];
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut sink,
    )
    .unwrap();

    for repeat in 1..=2 {
        let trig_prompt = loop {
            match step_until_decision(&mut state, &mut sink) {
                StepOutcome::NeedDecision(p)
                    if p.seat == Seat(2)
                        && matches!(
                            p.kind,
                            PromptKind::ChooseTriggerSkill {
                                timing: Timing::Damaged,
                                ..
                            }
                        ) =>
                {
                    break p;
                }
                StepOutcome::NeedDecision(_) => {
                    apply_action(&mut state, Action::Pass, &mut sink).unwrap();
                }
                other => panic!("unexpected outcome on repeat {repeat}: {other:?}"),
            }
        };
        let view = project_view(&state, ViewerScope::Seat(Seat(2)));
        let det = SeatDeterminizer::from_state(&state, Seat(2));
        for seed in [1001u64, 2002, 3003] {
            let mut ai = AiSeat::new(Seat(2), AiPreset::Standard).with_worker_threads(Some(1));
            let act = ai.decide(&view, Some(det), SearchBudget::FixedSimulations(512), seed);
            assert!(validate_action(&state, &trig_prompt, &act).is_ok());
            assert_eq!(
                act,
                Action::TriggerSkill {
                    skill_id: SkillId::Jieming
                },
                "Loyalist xunyu must trigger Jieming on repeat #{repeat} (seed={seed})"
            );
        }
        apply_action(
            &mut state,
            Action::TriggerSkill {
                skill_id: SkillId::Jieming,
            },
            &mut sink,
        )
        .unwrap();
        let target_prompt = match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => p,
            other => panic!("expected SelectTargets(Jieming), got {other:?}"),
        };
        let target = if repeat == 1 { Seat(2) } else { Seat(0) };
        let pick = Action::ConfirmTargets {
            targets: vec![target],
        };
        assert!(validate_action(&state, &target_prompt, &pick).is_ok());
        apply_action(&mut state, pick, &mut sink).unwrap();
    }

    // Part B: When ONLY a hostile seat (Lord for Rebel `xunyu`) has `hand < max_hp.min(5)` and
    // every other seat is at/above cap, triggering `Jieming` forces feeding the enemy Lord.
    // Both `HeuristicOnly` and `Standard` SO-ISMCTS must choose `Action::Pass`.
    let make4 = || {
        vec![
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
        ]
    };
    let runner_b = ScenarioBuilder::new(9864)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), general_by_code("xunyu"))
        .enable_all_general_skills()
        .seat_hp(Seat(1), 2, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(1), &make4())
        .seat_hand(Seat(2), &make4())
        .seat_hand(Seat(3), &make4())
        .seat_hand(Seat(4), &make4())
        .seat_hand(Seat(5), &make4())
        .seat_hand(Seat(6), &make4())
        .seat_hand(Seat(7), &make4())
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut state_b = *runner_b.state();
    let mut sink_b = RecordingSink::new();
    let _ = step_until_decision(&mut state_b, &mut sink_b);
    let sl = state_b.zones.hand(Seat(0))[0];
    apply_action(
        &mut state_b,
        Action::UseCard {
            cards: vec![sl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut sink_b,
    )
    .unwrap();
    let trig_b = loop {
        match step_until_decision(&mut state_b, &mut sink_b) {
            StepOutcome::NeedDecision(p)
                if p.seat == Seat(1)
                    && matches!(
                        p.kind,
                        PromptKind::ChooseTriggerSkill {
                            timing: Timing::Damaged,
                            ..
                        }
                    ) =>
            {
                break p;
            }
            StepOutcome::NeedDecision(_) => {
                apply_action(&mut state_b, Action::Pass, &mut sink_b).unwrap();
            }
            other => panic!("unexpected outcome in Part B: {other:?}"),
        }
    };
    let view_b = project_view(&state_b, ViewerScope::Seat(Seat(1)));
    let det_b = SeatDeterminizer::from_state(&state_b, Seat(1));
    let mut h_ai = AiSeat::new(Seat(1), AiPreset::Standard)
        .with_engine_mode(AiEngineMode::HeuristicOnly)
        .with_worker_threads(Some(1));
    assert_eq!(
        h_ai.decide(
            &view_b,
            Some(det_b),
            SearchBudget::FixedSimulations(64),
            1001
        ),
        Action::Pass,
        "HeuristicOnly must pass Jieming when only hostile Lord can draw"
    );
    let mut s_ai = AiSeat::new(Seat(1), AiPreset::Standard).with_worker_threads(Some(1));
    let s_act = s_ai.decide(
        &view_b,
        Some(det_b),
        SearchBudget::FixedSimulations(256),
        1001,
    );
    assert!(validate_action(&state_b, &trig_b, &s_act).is_ok());
    assert_eq!(
        s_act,
        Action::Pass,
        "SO-ISMCTS must pass Jieming when only hostile Lord can draw"
    );
}

#[test]
fn mcts_xunyu_uses_quhu_with_high_rank_to_redirect_damage_to_hostile_seat() {
    let xunyu = general_by_code("xunyu");
    let zhangliao = general_by_code("jie_zhangliao");

    // Part A: Rebel xunyu at Seat(3) (3/3 HP) holding high ranks Q(12) and J(11).
    // No non-Lord roles are revealed, so Seat(1) and Seat(7) are neutral (hostility == 0),
    // yet both cover the enemy Lord Seat(0) (4/5 HP) in their attack range.
    // SO-ISMCTS must activate Quhu targeting Seat(1) or Seat(7) rather than ending PlayPhase.
    let runner_a = ScenarioBuilder::new(9871)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Loyalist)
        .seat_role(Seat(6), Role::Renegade)
        .seat_role(Seat(7), Role::Rebel)
        .seat_general(Seat(0), zhangliao)
        .seat_general(Seat(1), zhangliao)
        .seat_general(Seat(3), xunyu)
        .seat_general(Seat(7), zhangliao)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(3), 3, 3)
        .seat_hp(Seat(7), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(
            Seat(3),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(12)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(11)),
            ],
        )
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(3), Phase::Play)
        .build();
    let mut state_a = *runner_a.state();
    let mut sink_a = RecordingSink::new();
    let prompt_a = match step_until_decision(&mut state_a, &mut sink_a) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected PlayPhase for Seat(3), got {other:?}"),
    };
    let view_a = project_view(&state_a, ViewerScope::Seat(Seat(3)));
    let det_a = SeatDeterminizer::from_state(&state_a, Seat(3));

    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(3), AiPreset::Standard).with_worker_threads(Some(1));
        let act = ai.decide(
            &view_a,
            Some(det_a),
            SearchBudget::FixedSimulations(512),
            seed,
        );
        assert!(validate_action(&state_a, &prompt_a, &act).is_ok());
        assert!(
            matches!(
                &act,
                Action::UseActiveSkill {
                    skill_id: SkillId::Quhu,
                    targets,
                    ..
                } if targets.len() == 1 && (targets[0] == Seat(1) || targets[0] == Seat(7))
            ),
            "Rebel xunyu holding Q/J must Quhu Seat(1) or Seat(7) to redirect damage onto Lord Seat(0) (seed={seed}); got {act:?}"
        );
    }

    // Part B: Loyalist xunyu at Seat(2) (3/3 HP) holding Q(12) + J(11).
    // Higher-HP Seat(4) (4/4 HP, 1 card) is adjacent to 2-HP enemy Seat(5) (2/4 HP, 0 cards).
    // (Using 2 HP avoids handing Rebel Seat(4) a +3 Rebel-kill reward.)
    // SO-ISMCTS must activate Quhu on Seat(4) rather than ending PlayPhase.
    let runner_b = ScenarioBuilder::new(9872)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Renegade)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Rebel)
        .seat_general(Seat(2), xunyu)
        .seat_general(Seat(4), zhangliao)
        .seat_general(Seat(5), zhangliao)
        .enable_all_general_skills()
        .seat_hp(Seat(2), 3, 3)
        .seat_hp(Seat(4), 4, 4)
        .seat_hp(Seat(5), 2, 4)
        .seat_hand(
            Seat(2),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(12)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(11)),
            ],
        )
        .seat_hand(
            Seat(4),
            &[CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(3))],
        )
        .seat_hand(Seat(5), &[])
        .start_at(Seat(2), Phase::Play)
        .build();
    let mut state_b = *runner_b.state();
    let mut sink_b = RecordingSink::new();
    let prompt_b = match step_until_decision(&mut state_b, &mut sink_b) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected PlayPhase for Seat(2), got {other:?}"),
    };
    let view_b = project_view(&state_b, ViewerScope::Seat(Seat(2)));
    let det_b = SeatDeterminizer::from_state(&state_b, Seat(2));
    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(2), AiPreset::Standard).with_worker_threads(Some(1));
        let act = ai.decide(
            &view_b,
            Some(det_b),
            SearchBudget::FixedSimulations(512),
            seed,
        );
        assert!(validate_action(&state_b, &prompt_b, &act).is_ok());
        assert_eq!(
            act,
            Action::UseActiveSkill {
                skill_id: SkillId::Quhu,
                cards: Vec::new(),
                targets: vec![Seat(4)],
                option: None,
            },
            "Loyalist xunyu holding Q/J must Quhu Seat(4) to damage 2-HP enemy Seat(5) (seed={seed})"
        );
    }
}

#[test]
fn mcts_xunyu_uses_low_rank_quhu_for_jieming_refill_when_hp_is_safe() {
    let xunyu = general_by_code("xunyu");
    let zhangliao = general_by_code("jie_zhangliao");

    // Healthy, well-defended Loyalist xunyu at Seat(7) (3/3 HP, RenwangShield + Jueying +1 Horse,
    // acting right before Lord Seat(0)) holding only low ranks [3, 2] (max_rank < 9), while
    // Lord Seat(0) (4/5 HP) is empty-handed (0/5 cards -> immediate +5 Jieming refill!) and
    // Rebel Seat(4) (4/4 HP) holds 3 cards.
    // SO-ISMCTS must activate Quhu (not EndPlayPhase), submit a low card in Pindian, and on loss
    // trigger Jieming to refill Lord Seat(0).
    let runner = ScenarioBuilder::new(9873)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Renegade)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Loyalist)
        .seat_general(Seat(0), zhangliao)
        .seat_general(Seat(4), zhangliao)
        .seat_general(Seat(7), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(4), 4, 4)
        .seat_hp(Seat(7), 3, 3)
        .seat_equip(Seat(7), CardSpec::kind(CardKind::RenwangShield))
        .seat_equip(Seat(7), CardSpec::kind(CardKind::Jueying))
        .seat_hand(Seat(0), &[])
        .seat_hand(
            Seat(4),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(10)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(9)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(8)),
            ],
        )
        .seat_hand(
            Seat(7),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(3)),
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(2)),
            ],
        )
        .start_at(Seat(7), Phase::Play)
        .build();
    let mut state = *runner.state();
    let mut sink = RecordingSink::new();
    let play_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected PlayPhase for Seat(7), got {other:?}"),
    };
    let view = project_view(&state, ViewerScope::Seat(Seat(7)));
    let det = SeatDeterminizer::from_state(&state, Seat(7));

    let mut chosen_quhu: Option<Action> = None;
    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(7), AiPreset::Standard).with_worker_threads(Some(1));
        let act = ai.decide(&view, Some(det), SearchBudget::FixedSimulations(512), seed);
        assert!(validate_action(&state, &play_prompt, &act).is_ok());
        assert!(
            matches!(
                act,
                Action::UseActiveSkill {
                    skill_id: SkillId::Quhu,
                    ..
                }
            ),
            "Healthy 3-HP Loyalist xunyu with low ranks and 0-card Lord acting next must activate Quhu -> Jieming (seed={seed}); got {act:?}"
        );
        if chosen_quhu.is_none() {
            chosen_quhu = Some(act);
        }
    }

    // Drive the chosen Quhu through Pindian -> Damage -> Jieming to verify full line coherence.
    let quhu_act = chosen_quhu.unwrap();
    let pindian_target = match &quhu_act {
        Action::UseActiveSkill { targets, .. } => targets[0],
        _ => unreachable!(),
    };
    apply_action(&mut state, quhu_act, &mut sink).unwrap();
    let pindian_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected Pindian prompt for Seat(7), got {other:?}"),
    };
    let pview = project_view(&state, ViewerScope::Seat(Seat(7)));
    let pdet = SeatDeterminizer::from_state(&state, Seat(7));
    let mut ai = AiSeat::new(Seat(7), AiPreset::Standard).with_worker_threads(Some(1));
    let p_act = ai.decide(
        &pview,
        Some(pdet),
        SearchBudget::FixedSimulations(256),
        1001,
    );
    assert!(validate_action(&state, &pindian_prompt, &p_act).is_ok());
    apply_action(&mut state, p_act, &mut sink).unwrap();

    // Target submits its highest card so xunyu loses Pindian and enters Jieming.
    let opp_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) if p.seat == pindian_target => p,
        other => panic!("expected Pindian prompt for {pindian_target:?}, got {other:?}"),
    };
    let opp_card = match &opp_prompt.kind {
        PromptKind::SelectCards {
            selectable_cards, ..
        } => *selectable_cards
            .iter()
            .max_by_key(|&&cid| card_def(cid).rank.value())
            .unwrap(),
        other => panic!("expected SelectCards for {pindian_target:?}, got {other:?}"),
    };
    apply_action(
        &mut state,
        Action::ConfirmCards {
            cards: vec![opp_card],
        },
        &mut sink,
    )
    .unwrap();

    let trig_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected ChooseTriggerSkill(Jieming), got {other:?}"),
    };
    let tview = project_view(&state, ViewerScope::Seat(Seat(7)));
    let tdet = SeatDeterminizer::from_state(&state, Seat(7));
    let trig_act = ai.decide(
        &tview,
        Some(tdet),
        SearchBudget::FixedSimulations(256),
        1001,
    );
    assert!(validate_action(&state, &trig_prompt, &trig_act).is_ok());
    assert_eq!(
        trig_act,
        Action::TriggerSkill {
            skill_id: SkillId::Jieming
        },
        "xunyu must trigger Jieming after intentional Quhu Pindian loss"
    );
    apply_action(&mut state, trig_act, &mut sink).unwrap();

    let jieming_target_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected SelectTargets(Jieming), got {other:?}"),
    };
    let jview = project_view(&state, ViewerScope::Seat(Seat(7)));
    let jdet = SeatDeterminizer::from_state(&state, Seat(7));
    let j_act = ai.decide(
        &jview,
        Some(jdet),
        SearchBudget::FixedSimulations(256),
        1001,
    );
    assert!(validate_action(&state, &jieming_target_prompt, &j_act).is_ok());
    assert_eq!(
        j_act,
        Action::ConfirmTargets {
            targets: vec![Seat(0)]
        },
        "Loyalist xunyu must Jieming-refill 0-card Lord Seat(0)"
    );
}

#[test]
fn mcts_xunyu_does_not_quhu_suicide_at_1hp_without_safe_recovery() {
    let xunyu = general_by_code("xunyu");
    let zhangliao = general_by_code("jie_zhangliao");

    // 1-HP Rebel xunyu at Seat(3) without Peach/Alcohol recovery holding [9, 4] against
    // 4-HP seats holding 3 cards each. Both HeuristicOnly and Standard SO-ISMCTS must end
    // PlayPhase rather than recklessly suiciding via Quhu.
    let runner = ScenarioBuilder::new(9874)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Loyalist)
        .seat_role(Seat(6), Role::Renegade)
        .seat_role(Seat(7), Role::Rebel)
        .seat_general(Seat(0), zhangliao)
        .seat_general(Seat(1), zhangliao)
        .seat_general(Seat(3), xunyu)
        .seat_general(Seat(7), zhangliao)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(3), 1, 3)
        .seat_hp(Seat(7), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(3),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(9)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(4)),
            ],
        )
        .seat_hand(
            Seat(7),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(3), Phase::Play)
        .build();
    let mut state = *runner.state();
    let mut sink = RecordingSink::new();
    let prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected PlayPhase for Seat(3), got {other:?}"),
    };
    let view = project_view(&state, ViewerScope::Seat(Seat(3)));
    let det = SeatDeterminizer::from_state(&state, Seat(3));

    let mut h_ai = AiSeat::new(Seat(3), AiPreset::Standard)
        .with_engine_mode(AiEngineMode::HeuristicOnly)
        .with_worker_threads(Some(1));
    assert_eq!(
        h_ai.decide(&view, Some(det), SearchBudget::FixedSimulations(64), 1001),
        Action::EndPlayPhase,
        "HeuristicOnly 1-HP xunyu without recovery must not suicide with Quhu"
    );

    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(3), AiPreset::Standard).with_worker_threads(Some(1));
        let act = ai.decide(&view, Some(det), SearchBudget::FixedSimulations(512), seed);
        assert!(validate_action(&state, &prompt, &act).is_ok());
        assert_eq!(
            act,
            Action::EndPlayPhase,
            "SO-ISMCTS 1-HP xunyu without safe recovery must choose EndPlayPhase, never Quhu-suicide (seed={seed})"
        );
    }
}

/// Shared 4-player (`Lord + Loyalist + lone Rebel + cooperative Renegade`) endgame prelude
/// used by #88 regression tests: dead Seat(1) Loyalist and Seats(2..=4) Rebels, then Renegade
/// Seat(5) visibly opposes LordTeam (Dismantlement + Slash on Loyalist Seat(7)) before
/// advancing to lone Rebel Seat(6)'s turn.
fn build_4p_lone_rebel_cooperative_renegade_endgame(
    seed: u64,
    lord_hp: i8,
    lord_hand: &[CardSpec],
    rebel_hand: &[CardSpec],
    rebel_equips: &[CardSpec],
    stop_at_tuxi: bool,
) -> (
    sgs_core::GameState,
    Vec<sgs_core::ViewEvent>,
    sgs_core::Prompt,
) {
    use sgs_core::{SelectTargetsReason, ViewEvent, project_events};

    let sunquan = general_by_code("jie_sunquan");
    let zhangliao = general_by_code("jie_zhangliao");
    let zhaoyun = general_by_code("jie_zhaoyun");
    let zhouyu = general_by_code("jie_zhouyu");
    let guanyu = general_by_code("jie_guanyu");
    let zhangfei = general_by_code("jie_zhangfei");
    let ganning = general_by_code("jie_ganning");
    let huanggai = general_by_code("jie_huanggai");

    let mut builder = ScenarioBuilder::new(seed)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Renegade)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Loyalist)
        .seat_general(Seat(0), sunquan)
        .seat_general(Seat(1), guanyu)
        .seat_general(Seat(2), zhangfei)
        .seat_general(Seat(3), ganning)
        .seat_general(Seat(4), huanggai)
        .seat_general(Seat(5), zhaoyun)
        .seat_general(Seat(6), zhangliao)
        .seat_general(Seat(7), zhouyu)
        .enable_all_general_skills()
        .seat_dead(Seat(1))
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_hp(Seat(0), lord_hp, 5)
        .seat_hp(Seat(5), 2, 4)
        .seat_hp(Seat(6), 3, 4)
        .seat_hp(Seat(7), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(5), CardSpec::kind(CardKind::QinggangSword))
        .seat_equip(Seat(5), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(7), CardSpec::kind(CardKind::RenwangShield))
        .seat_hand(Seat(0), lord_hand)
        .seat_hand(
            Seat(5),
            &[
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(6), rebel_hand)
        .seat_hand(
            Seat(7),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ])
        .start_at(Seat(5), Phase::Play);
    for eq in rebel_equips {
        builder = builder.seat_equip(Seat(6), *eq);
    }

    let runner = builder.build();
    let mut state = *runner.state();
    let mut history: Vec<ViewEvent> = Vec::new();
    let init_generals = core::array::from_fn(|i| state.players[i].general);
    let init_max_hps = core::array::from_fn(|i| state.players[i].max_hp);
    history.push(ViewEvent::GeneralsRevealed {
        generals: init_generals,
        max_hps: init_max_hps,
    });
    for dead_s in [Seat(1), Seat(2), Seat(3), Seat(4)] {
        history.push(ViewEvent::PlayerDied {
            seat: dead_s,
            role: state.players[dead_s.index()].role,
            killer: None,
        });
    }

    let mut sink = RecordingSink::new();
    let drain =
        |history: &mut Vec<ViewEvent>, state: &sgs_core::GameState, sink: &mut RecordingSink| {
            history.extend(project_events(
                state,
                ViewerScope::Seat(Seat(6)),
                sink.events(),
            ));
            *sink = RecordingSink::new();
        };

    let _ = step_until_decision(&mut state, &mut sink);
    drain(&mut history, &state, &mut sink);

    // Renegade Seat(5) Dismantles Lord Seat(0)'s armor (ruling out Loyalist under Bayesian
    // inverse planning) and Loyalist Seat(7)'s RenwangShield, then Slashes Seat(7).
    let dismantle_armor = |state: &mut sgs_core::GameState,
                           history: &mut Vec<ViewEvent>,
                           sink: &mut RecordingSink,
                           target: Seat| {
        let dis_card = state
            .zones
            .hand(Seat(5))
            .iter()
            .copied()
            .find(|&c| card_def(c).kind == CardKind::Dismantlement)
            .expect("Renegade holds Dismantlement");
        apply_action(
            state,
            Action::UseCard {
                cards: vec![dis_card],
                targets: vec![target],
                as_card: None,
                recast: false,
                skill_id: None,
            },
            sink,
        )
        .expect("Renegade dismantles target armor");
        drain(history, state, sink);
        loop {
            match step_until_decision(state, sink) {
                StepOutcome::NeedDecision(p) => {
                    drain(history, state, sink);
                    if p.seat == Seat(5) && matches!(p.kind, PromptKind::PlayPhase { .. }) {
                        break;
                    }
                    if matches!(p.kind, PromptKind::ChooseZoneCard { .. }) {
                        apply_action(
                            state,
                            Action::PickZoneCard {
                                pick: sgs_core::ZoneCardPick::Equip {
                                    slot: sgs_core::EquipSlot::Armor,
                                },
                            },
                            sink,
                        )
                        .unwrap();
                    } else {
                        apply_action(state, Action::Pass, sink).unwrap();
                    }
                    drain(history, state, sink);
                }
                StepOutcome::Finished(res) => panic!("unexpected finish: {res:?}"),
            }
        }
    };
    dismantle_armor(&mut state, &mut history, &mut sink, Seat(0));
    dismantle_armor(&mut state, &mut history, &mut sink, Seat(7));

    // Renegade Seat(5) Slashes Loyalist Seat(7) (dealing 1 damage, Loyalist 4 -> 3 HP).
    let ren_slash = state
        .zones
        .hand(Seat(5))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Slash)
        .expect("Renegade holds Slash");
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![ren_slash],
            targets: vec![Seat(7)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut sink,
    )
    .expect("Renegade slashes Loyalist");
    drain(&mut history, &state, &mut sink);

    // Advance into lone Rebel Seat(6)'s turn (either Tuxi SelectTargets or PlayPhase).
    let target_prompt = loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => {
                drain(&mut history, &state, &mut sink);
                if p.seat == Seat(5) && matches!(p.kind, PromptKind::PlayPhase { .. }) {
                    apply_action(&mut state, Action::EndPlayPhase, &mut sink).unwrap();
                    drain(&mut history, &state, &mut sink);
                } else if p.seat == Seat(6)
                    && let PromptKind::ChooseTriggerSkill { options, .. } = &p.kind
                    && options.iter().any(|o| o.skill_id == SkillId::Tuxi)
                {
                    if stop_at_tuxi {
                        apply_action(
                            &mut state,
                            Action::TriggerSkill {
                                skill_id: SkillId::Tuxi,
                            },
                            &mut sink,
                        )
                        .unwrap();
                    } else {
                        apply_action(&mut state, Action::Pass, &mut sink).unwrap();
                    }
                    drain(&mut history, &state, &mut sink);
                } else if p.seat == Seat(6)
                    && ((stop_at_tuxi
                        && matches!(
                            p.kind,
                            PromptKind::SelectTargets {
                                reason: SelectTargetsReason::Tuxi,
                                ..
                            }
                        ))
                        || (!stop_at_tuxi && matches!(p.kind, PromptKind::PlayPhase { .. })))
                {
                    break p;
                } else {
                    apply_action(&mut state, Action::Pass, &mut sink).unwrap();
                    drain(&mut history, &state, &mut sink);
                }
            }
            StepOutcome::Finished(res) => panic!("unexpected finish: {res:?}"),
        }
    };

    (state, history, target_prompt)
}

#[test]
fn mcts_lone_rebel_tuxi_prioritizes_lord_and_loyalist_over_cooperative_renegade() {
    // Case A: Lord(Seat 0), Loyalist(Seat 7), and Renegade(Seat 5) all hold cards.
    // Lone Rebel jie_zhangliao MUST Tuxi [Seat(0), Seat(7)] (Lord + Loyalist), never Renegade.
    let (state_a, history_a, prompt_a) = build_4p_lone_rebel_cooperative_renegade_endgame(
        9881,
        4,
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
        ],
        &[CardSpec::kind(CardKind::Slash)],
        &[],
        true,
    );
    let view_a = project_view(&state_a, ViewerScope::Seat(Seat(6)));
    let det_a = SeatDeterminizer::from_state(&state_a, Seat(6));
    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(6), AiPreset::Standard).with_worker_threads(Some(1));
        ai.rebuild_from_history(&history_a);
        let act = ai.decide(
            &view_a,
            Some(det_a),
            SearchBudget::FixedSimulations(512),
            seed,
        );
        assert!(validate_action(&state_a, &prompt_a, &act).is_ok());
        match act {
            Action::ConfirmTargets { targets } => assert!(
                !targets.is_empty() && targets.iter().all(|&t| t == Seat(0) || t == Seat(7)),
                "SO-ISMCTS lone Rebel Tuxi must target only Lord/Loyalist ({{Seat(0), Seat(7)}}), never cooperative Renegade Seat(5) (seed={seed}, m5={:?}, m7={:?}); got {targets:?}",
                ai.role_marginals(Role::Rebel)[5],
                ai.role_marginals(Role::Rebel)[7],
            ),
            other => panic!("Expected Tuxi targets on Lord/Loyalist (seed={seed}), got {other:?}"),
        }
    }

    // Case B: Lord(Seat 0) has 0 hand cards while Loyalist(Seat 7) and low-HP Renegade(Seat 5)
    // both hold cards. Lone Rebel MUST Tuxi only [Seat(7)] (drawing 1 from deck) and spare Renegade!
    let (state_b, history_b, prompt_b) = build_4p_lone_rebel_cooperative_renegade_endgame(
        9882,
        4,
        &[],
        &[CardSpec::kind(CardKind::Slash)],
        &[],
        true,
    );
    let view_b = project_view(&state_b, ViewerScope::Seat(Seat(6)));
    let det_b = SeatDeterminizer::from_state(&state_b, Seat(6));
    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(6), AiPreset::Standard).with_worker_threads(Some(1));
        ai.rebuild_from_history(&history_b);
        let act = ai.decide(
            &view_b,
            Some(det_b),
            SearchBudget::FixedSimulations(512),
            seed,
        );
        assert!(validate_action(&state_b, &prompt_b, &act).is_ok());
        assert_eq!(
            act,
            Action::ConfirmTargets {
                targets: vec![Seat(7)],
            },
            "SO-ISMCTS lone Rebel Tuxi with 0-card Lord must steal only from Loyalist Seat(7) and spare cooperative Renegade Seat(5) (seed={seed}); got {act:?}"
        );
    }
}

#[test]
fn mcts_lone_rebel_play_phase_prioritizes_lord_team_over_cooperative_renegade_and_keeps_lord_kill()
{
    // 1. Slash: both Loyalist(Seat 7, 3 HP) and Renegade(Seat 5, 2 HP) are at distance 1,
    //    while Lord(Seat 0, 4 HP) is out of range (dist 2). Lone Rebel must Slash Loyalist Seat(7).
    let (state_slash, history_slash, prompt_slash) =
        build_4p_lone_rebel_cooperative_renegade_endgame(
            9883,
            4,
            &[CardSpec::kind(CardKind::Jink)],
            &[CardSpec::kind(CardKind::Slash)],
            &[],
            false,
        );
    let view_slash = project_view(&state_slash, ViewerScope::Seat(Seat(6)));
    let det_slash = SeatDeterminizer::from_state(&state_slash, Seat(6));
    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(6), AiPreset::Standard).with_worker_threads(Some(1));
        ai.rebuild_from_history(&history_slash);
        let act = ai.decide(
            &view_slash,
            Some(det_slash),
            SearchBudget::FixedSimulations(512),
            seed,
        );
        assert!(validate_action(&state_slash, &prompt_slash, &act).is_ok());
        match act {
            Action::UseCard { targets, .. } => assert_eq!(
                targets,
                vec![Seat(7)],
                "SO-ISMCTS lone Rebel must Slash Loyalist Seat(7), not lower-HP cooperative Renegade Seat(5) (seed={seed})"
            ),
            other => panic!("Expected Slash on Loyalist Seat(7) (seed={seed}), got {other:?}"),
        }
    }

    // 2. Control trick (Dismantlement + Indulgence over hand limit): Lord(Seat 0),
    //    Loyalist(Seat 7, equipped with RenwangShield), and Renegade(Seat 5, equipped with
    //    EightDiagram + QinggangSword) are all legal targets. Lone Rebel must target Lord
    //    Seat(0) or Loyalist Seat(7), never cooperative Renegade Seat(5).
    let (state_ctrl, history_ctrl, prompt_ctrl) = build_4p_lone_rebel_cooperative_renegade_endgame(
        9884,
        4,
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
        ],
        &[
            CardSpec::kind(CardKind::Dismantlement),
            CardSpec::kind(CardKind::Indulgence),
        ],
        &[],
        false,
    );
    let view_ctrl = project_view(&state_ctrl, ViewerScope::Seat(Seat(6)));
    let det_ctrl = SeatDeterminizer::from_state(&state_ctrl, Seat(6));
    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(6), AiPreset::Standard).with_worker_threads(Some(1));
        ai.rebuild_from_history(&history_ctrl);
        let act = ai.decide(
            &view_ctrl,
            Some(det_ctrl),
            SearchBudget::FixedSimulations(512),
            seed,
        );
        assert!(validate_action(&state_ctrl, &prompt_ctrl, &act).is_ok());
        match act {
            Action::UseCard { targets, .. } => assert!(
                targets == vec![Seat(0)] || targets == vec![Seat(7)],
                "SO-ISMCTS lone Rebel control tricks must target Lord or Loyalist, never cooperative Renegade Seat(5) (seed={seed}); got {targets:?}"
            ),
            other => {
                let cands =
                    ai.top_k_candidates(&view_ctrl, SearchBudget::FixedSimulations(512), seed);
                panic!(
                    "Expected control trick on Lord or Loyalist (seed={seed}), got {other:?}; m5={:?}, m7={:?}, cands={cands:?}",
                    ai.role_marginals(Role::Rebel)[5],
                    ai.role_marginals(Role::Rebel)[7],
                )
            }
        }
    }

    // 3. Clear Lord-kill line preservation: Lord(Seat 0) is at 1 HP with 0 cards and in range
    //    via Chitu (-1 horse). Lone Rebel must immediately Slash Lord Seat(0) for the win!
    let (state_kill, history_kill, prompt_kill) = build_4p_lone_rebel_cooperative_renegade_endgame(
        9885,
        1,
        &[],
        &[CardSpec::kind(CardKind::Slash)],
        &[CardSpec::kind(CardKind::Chitu)],
        false,
    );
    let view_kill = project_view(&state_kill, ViewerScope::Seat(Seat(6)));
    let det_kill = SeatDeterminizer::from_state(&state_kill, Seat(6));
    for seed in [1001u64, 2002, 3003] {
        let mut ai = AiSeat::new(Seat(6), AiPreset::Standard).with_worker_threads(Some(1));
        ai.rebuild_from_history(&history_kill);
        let act = ai.decide(
            &view_kill,
            Some(det_kill),
            SearchBudget::FixedSimulations(512),
            seed,
        );
        assert!(validate_action(&state_kill, &prompt_kill, &act).is_ok());
        match act {
            Action::UseCard { targets, .. } => assert_eq!(
                targets,
                vec![Seat(0)],
                "SO-ISMCTS lone Rebel must immediately finish 1-HP Lord Seat(0) (seed={seed})"
            ),
            other => panic!("Expected lethal Slash on Lord Seat(0) (seed={seed}), got {other:?}"),
        }
    }
}
