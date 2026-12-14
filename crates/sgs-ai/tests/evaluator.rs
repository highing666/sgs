use sgs_ai::{
    EvalWeights, Evaluator, FactionValues, MindsetAdvisor, NoopMindsetAdvisor, StaticEvaluator,
};
use sgs_core::{
    Action, CardKind, CardSpec, GameRng, HandNegEvidence, MatchResult, MatchStatus, NoopSink,
    Phase, PromptKind, Role, ScenarioBuilder, Seat, SeatDeterminizer, StepOutcome, apply_action,
    card_def, step_until_decision,
};

fn sample_world(state: &sgs_core::GameState, viewer: Seat, seed: u64) -> sgs_core::SimWorld {
    let roles = core::array::from_fn(|i| state.players[i].role);
    let det = SeatDeterminizer::from_state(state, viewer);
    let mut rng = GameRng::from_u64_seed(seed);
    det.sample(roles, &HandNegEvidence::neutral(), &mut rng)
}

#[test]
fn eval_weights_round_trips_through_json_and_supports_partial_override() {
    let defaults = EvalWeights::default();
    let json = serde_json::to_string_pretty(&defaults).expect("serialize EvalWeights");
    let parsed: EvalWeights = serde_json::from_str(&json).expect("deserialize EvalWeights");
    assert_eq!(parsed, defaults);

    // Partial JSON override should inherit defaults for omitted fields.
    let partial = r#"{ "limited_niepan_residual": 4.25, "anti_deception_epsilon": 0.12 }"#;
    let overridden: EvalWeights =
        serde_json::from_str(partial).expect("deserialize partial EvalWeights");
    assert_eq!(overridden.limited_niepan_residual, 4.25);
    assert_eq!(overridden.anti_deception_epsilon, 0.12);
    assert_eq!(
        overridden.renegade_balance_lambda,
        defaults.renegade_balance_lambda
    );
}

#[test]
fn evaluator_maps_terminal_states_to_exact_faction_values() {
    // 1. LordLoyalistWin: Lord kills the last surviving Rebel.
    let runner = ScenarioBuilder::new(70_001)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut state = *runner.state();
    let slash = state.zones.hand(Seat(0))[0];
    assert!(matches!(
        step_until_decision(&mut state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut NoopSink,
    )
    .unwrap();
    loop {
        match step_until_decision(&mut state, &mut NoopSink) {
            StepOutcome::NeedDecision(_) => {
                apply_action(&mut state, Action::Pass, &mut NoopSink).unwrap();
            }
            StepOutcome::Finished(res) => {
                assert_eq!(res, MatchResult::LordLoyalistWin);
                break;
            }
        }
    }
    assert_eq!(state.status, MatchStatus::Finished);

    let world = sample_world(&state, Seat(0), 1);
    let eval = StaticEvaluator::default();
    let vals = eval.evaluate(&world);
    assert_eq!(
        vals,
        FactionValues {
            lord_team: 1.0,
            rebel: 0.0,
            renegade: 0.0,
        }
    );
    assert_eq!(vals.for_role(Role::Lord), 1.0);
    assert_eq!(vals.for_role(Role::Loyalist), 1.0);
    assert_eq!(vals.for_role(Role::Rebel), 0.0);
    assert_eq!(vals.for_role(Role::Renegade), 0.0);

    // 2. RenegadeWin: Renegade kills the Lord as the sole survivor.
    let mut ren_state = *ScenarioBuilder::new(70_002)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(7), Role::Renegade)
        .seat_dead(Seat(1))
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_hp(Seat(0), 1, 5)
        .seat_hp(Seat(7), 3, 4)
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(7), Phase::Play)
        .build()
        .state();
    let ren_slash = ren_state.zones.hand(Seat(7))[0];
    assert!(matches!(
        step_until_decision(&mut ren_state, &mut NoopSink),
        StepOutcome::NeedDecision(p) if matches!(p.kind, PromptKind::PlayPhase { .. })
    ));
    apply_action(
        &mut ren_state,
        Action::UseCard {
            cards: vec![ren_slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut NoopSink,
    )
    .unwrap();
    loop {
        match step_until_decision(&mut ren_state, &mut NoopSink) {
            StepOutcome::NeedDecision(_) => {
                apply_action(&mut ren_state, Action::Pass, &mut NoopSink).unwrap();
            }
            StepOutcome::Finished(res) => {
                assert_eq!(res, MatchResult::RenegadeWin);
                break;
            }
        }
    }
    let ren_world = sample_world(&ren_state, Seat(7), 2);
    assert_eq!(
        eval.evaluate(&ren_world),
        FactionValues {
            lord_team: 0.0,
            rebel: 0.0,
            renegade: 1.0,
        }
    );

    // 3. RebelWin: Rebel kills the Lord.
    let mut reb_state = *ScenarioBuilder::new(70_003)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 1, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build()
        .state();
    let reb_slash = reb_state
        .zones
        .hand(Seat(1))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Slash)
        .unwrap();
    assert!(matches!(
        step_until_decision(&mut reb_state, &mut NoopSink),
        StepOutcome::NeedDecision(_)
    ));
    apply_action(
        &mut reb_state,
        Action::UseCard {
            cards: vec![reb_slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut NoopSink,
    )
    .unwrap();
    loop {
        match step_until_decision(&mut reb_state, &mut NoopSink) {
            StepOutcome::NeedDecision(_) => {
                apply_action(&mut reb_state, Action::Pass, &mut NoopSink).unwrap();
            }
            StepOutcome::Finished(res) => {
                assert_eq!(res, MatchResult::RebelWin);
                break;
            }
        }
    }
    let reb_world = sample_world(&reb_state, Seat(1), 3);
    assert_eq!(
        eval.evaluate(&reb_world),
        FactionValues {
            lord_team: 0.0,
            rebel: 1.0,
            renegade: 0.0,
        }
    );

    // 4. DrawByTurnLimit: exact 0.33 across all three factions.
    let mut draw_state = *ScenarioBuilder::new(70_004)
        .turn_limit(1)
        .turn_count(1)
        .start_turn_at(Seat(0))
        .build()
        .state();
    match step_until_decision(&mut draw_state, &mut NoopSink) {
        StepOutcome::Finished(res) => assert_eq!(res, MatchResult::DrawByTurnLimit),
        other => panic!("expected DrawByTurnLimit, got {other:?}"),
    }
    let draw_world = sample_world(&draw_state, Seat(0), 4);
    let draw_vals = eval.evaluate(&draw_world);
    assert_eq!(
        draw_vals,
        FactionValues {
            lord_team: 0.33,
            rebel: 0.33,
            renegade: 0.33,
        }
    );

    // 5. NoopMindsetAdvisor preserves values unchanged.
    let noop = NoopMindsetAdvisor;
    assert_eq!(noop.adjust_values(&draw_world, draw_vals), draw_vals);
}

#[test]
fn non_terminal_eval_is_bounded_and_responds_to_custom_weights() {
    let runner = ScenarioBuilder::new(70_010)
        .seat_general(Seat(0), sgs_core::GeneralId(17)) // jie_sunquan (Lord)
        .seat_general(Seat(1), sgs_core::GeneralId(2)) // jie_guojia (Loyalist)
        .seat_general(Seat(2), sgs_core::GeneralId(11)) // jie_zhaoyun (Loyalist)
        .seat_general(Seat(3), sgs_core::GeneralId(10)) // jie_zhangfei (Rebel)
        .seat_general(Seat(4), sgs_core::GeneralId(18)) // jie_ganning (Rebel)
        .seat_general(Seat(5), sgs_core::GeneralId(24)) // lusu (Rebel)
        .seat_general(Seat(6), sgs_core::GeneralId(19)) // jie_huanggai (Rebel)
        .seat_general(Seat(7), sgs_core::GeneralId(31)) // jiaxu (Renegade)
        .seat_hp(Seat(0), 5, 5)
        .seat_hp(Seat(3), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Nullification),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .start_at(Seat(0), Phase::Play)
        .build();
    let world = sample_world(runner.state(), Seat(0), 10);

    let default_eval = StaticEvaluator::default();
    let v_default = default_eval.evaluate(&world);
    for v in [v_default.lord_team, v_default.rebel, v_default.renegade] {
        assert!(v.is_finite(), "value must be finite: {v_default:?}");
        assert!(
            (0.0..=1.0).contains(&v),
            "value must stay in [0.0, 1.0]: {v_default:?}"
        );
    }
    assert!(
        v_default.lord_team > v_default.rebel,
        "healthy Lord + equips + Peach vs 1-HP Rebel should favor LordTeam: {v_default:?}"
    );

    // Custom EvalWeights must observably alter evaluation output.
    let mut custom_weights = EvalWeights::default();
    custom_weights.equip_armor_weight *= 4.0;
    custom_weights.faction_sigmoid_scale *= 2.0;
    let custom_eval = StaticEvaluator::new(custom_weights);
    let v_custom = custom_eval.evaluate(&world);
    assert_ne!(
        v_custom, v_default,
        "custom EvalWeights must observably alter StaticEvaluator::evaluate"
    );
}

#[test]
fn base_dimensions_concave_hp_hand_overflow_exempt_retrial_turned_over_chained_and_initiative() {
    let eval = StaticEvaluator::default();

    // 1. Concave effective HP with hp == 1 danger cliff.
    let make_hp_world = |hp: i8| {
        let r = ScenarioBuilder::new(70_020)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(3), sgs_core::GeneralId(11))
            .seat_hp(Seat(3), hp, 4)
            .start_at(Seat(0), Phase::Play)
            .build();
        sample_world(r.state(), Seat(0), 20)
    };
    let s1 = eval.evaluate_seat_strengths(&make_hp_world(1))[3];
    let s2 = eval.evaluate_seat_strengths(&make_hp_world(2))[3];
    let s3 = eval.evaluate_seat_strengths(&make_hp_world(3))[3];
    let s4 = eval.evaluate_seat_strengths(&make_hp_world(4))[3];
    let d12 = s2 - s1;
    let d23 = s3 - s2;
    let d34 = s4 - s3;
    assert!(
        d12 > d23 && d23 > d34 && d34 > 0.0,
        "HP strength must be strictly concave with hp==1 cliff: s1={s1}, s2={s2}, s3={s3}, s4={s4}"
    );

    // 2. Hand quality & half-price overflow discount respecting exempt cards (Luoshen).
    let base_hand_runner = ScenarioBuilder::new(70_021)
        .seat_general(Seat(0), sgs_core::GeneralId(4)) // jie_zhenji
        .seat_hp(Seat(0), 2, 4) // max_hand_size = 2
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, sgs_core::Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, sgs_core::Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, sgs_core::Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, sgs_core::Suit::Diamond),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut overflow_state = *base_hand_runner.state();
    let mut exempt_state = overflow_state;
    // Mark the 2 overflow Slashes as exempt from hand limit (as Luoshen does).
    let s0_hand: Vec<_> = exempt_state.zones.hand(Seat(0)).to_vec();
    exempt_state.players[0]
        .exempt_from_hand_limit
        .insert(s0_hand[2]);
    exempt_state.players[0]
        .exempt_from_hand_limit
        .insert(s0_hand[3]);
    // Also compare against a 2-card hand (no overflow).
    let two_card_runner = ScenarioBuilder::new(70_021)
        .seat_general(Seat(0), sgs_core::GeneralId(4))
        .seat_hp(Seat(0), 2, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, sgs_core::Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, sgs_core::Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let two_str =
        eval.evaluate_seat_strengths(&sample_world(two_card_runner.state(), Seat(0), 21))[0];
    let overflow_str = eval.evaluate_seat_strengths(&sample_world(&overflow_state, Seat(0), 21))[0];
    let exempt_str = eval.evaluate_seat_strengths(&sample_world(&exempt_state, Seat(0), 21))[0];
    let gain_overflow = overflow_str - two_str;
    let gain_exempt = exempt_str - two_str;
    assert!(
        gain_overflow > 0.0 && gain_exempt > gain_overflow,
        "exempt cards must avoid overflow discount: two={two_str}, overflow={overflow_str}, exempt={exempt_str}"
    );
    // Overflow cards should be discounted to ~50% of exempt full value.
    let ratio = gain_overflow / gain_exempt;
    assert!(
        (ratio - 0.5).abs() < 0.08,
        "overflow discount ratio should be ~0.5, got {ratio} (gain_overflow={gain_overflow}, gain_exempt={gain_exempt})"
    );
    // Verify high-quality hand (Peach + Nullification) outscores junk hand (Slash + Lightning).
    let good_hand_runner = ScenarioBuilder::new(70_022)
        .seat_general(Seat(0), sgs_core::GeneralId(17))
        .seat_hp(Seat(0), 4, 5)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let weak_hand_runner = ScenarioBuilder::new(70_022)
        .seat_general(Seat(0), sgs_core::GeneralId(17))
        .seat_hp(Seat(0), 4, 5)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Lightning),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    assert!(
        eval.evaluate_seat_strengths(&sample_world(good_hand_runner.state(), Seat(0), 22))[0]
            > eval.evaluate_seat_strengths(&sample_world(weak_hand_runner.state(), Seat(0), 22))[0],
        "Peach+Nullification must outscore Slash+Lightning"
    );

    // 3. Judge Zone penalty halved when an allied Retrial general (jie_simayi) is alive.
    let make_judge_world = |with_indulgence: bool, allied_retrial_alive: bool| {
        let mut b = ScenarioBuilder::new(70_023)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(1)) // jie_simayi (Retrial)
            .seat_hp(Seat(0), 4, 5)
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Peach),
                ],
            )
            .start_at(Seat(0), Phase::Play);
        if with_indulgence {
            b = b.seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None);
        }
        if !allied_retrial_alive {
            b = b.seat_dead(Seat(1));
        }
        sample_world(b.build().state(), Seat(0), 23)
    };
    let pen_no_retrial = eval.evaluate_seat_strengths(&make_judge_world(false, false))[0]
        - eval.evaluate_seat_strengths(&make_judge_world(true, false))[0];
    let pen_with_retrial = eval.evaluate_seat_strengths(&make_judge_world(false, true))[0]
        - eval.evaluate_seat_strengths(&make_judge_world(true, true))[0];
    assert!(
        pen_no_retrial > 1.0 && pen_with_retrial > 0.0,
        "Indulgence must incur a substantial penalty: no_retrial={pen_no_retrial}, with_retrial={pen_with_retrial}"
    );
    let retrial_ratio = pen_with_retrial / pen_no_retrial;
    assert!(
        (retrial_ratio - 0.5).abs() < 0.05,
        "allied Retrial general must halve Indulgence penalty, got ratio={retrial_ratio}"
    );

    // 4. Turned Over heavy penalty.
    let normal_turn = ScenarioBuilder::new(70_024)
        .seat_general(Seat(0), sgs_core::GeneralId(11))
        .start_at(Seat(0), Phase::Play)
        .build();
    let flipped_turn = ScenarioBuilder::new(70_024)
        .seat_general(Seat(0), sgs_core::GeneralId(11))
        .seat_turned_over(Seat(0))
        .start_at(Seat(0), Phase::Play)
        .build();
    let flip_delta = eval.evaluate_seat_strengths(&sample_world(normal_turn.state(), Seat(0), 24))
        [0]
        - eval.evaluate_seat_strengths(&sample_world(flipped_turn.state(), Seat(0), 24))[0];
    assert!(
        flip_delta >= 2.0,
        "Turned Over must apply a heavy full-turn penalty, got {flip_delta}"
    );

    // 5. Chained penalty activates ONLY under elemental threats.
    let make_chain_world = |chained: bool, with_fire_threat: bool| {
        let mut b = ScenarioBuilder::new(70_025)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(3), Role::Rebel)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(3), sgs_core::GeneralId(10))
            .seat_dead(Seat(2))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_dead(Seat(6))
            .seat_dead(Seat(7))
            .start_at(Seat(0), Phase::Play);
        if chained {
            b = b.seat_chained(Seat(0)).seat_chained(Seat(1));
        }
        if with_fire_threat {
            b = b.seat_equip(Seat(3), CardSpec::kind(CardKind::Fan));
        }
        // Sample from Seat(0) with empty hands on Seat(0)/(1)/(3) so no random hidden elemental card appears.
        sample_world(b.build().state(), Seat(0), 25)
    };
    let unchained_no_elem = eval.evaluate_seat_strengths(&make_chain_world(false, false))[0];
    let chained_no_elem = eval.evaluate_seat_strengths(&make_chain_world(true, false))[0];
    assert!(
        (unchained_no_elem - chained_no_elem).abs() < 1e-5,
        "Chained penalty must be strictly 0 without elemental threats: unchained={unchained_no_elem}, chained={chained_no_elem}"
    );
    let unchained_elem = eval.evaluate_seat_strengths(&make_chain_world(false, true))[0];
    let chained_elem = eval.evaluate_seat_strengths(&make_chain_world(true, true))[0];
    assert!(
        unchained_elem - chained_elem > 0.5,
        "Chained penalty must activate under elemental threats: unchained={unchained_elem}, chained={chained_elem}"
    );

    // 6. Seat Order initiative: acting next beats having just finished.
    let init_runner = ScenarioBuilder::new(70_026)
        .seat_general(Seat(1), sgs_core::GeneralId(11))
        .seat_general(Seat(6), sgs_core::GeneralId(11))
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(6), 4, 4)
        .start_at(Seat(0), Phase::Play)
        .build();
    let init_world = sample_world(init_runner.state(), Seat(0), 26);
    let init_s = eval.evaluate_seat_strengths(&init_world);
    assert!(
        init_s[1] > init_s[6],
        "Seat(1) acting immediately after Seat(0) should have stronger initiative than Seat(6): s1={}, s6={}",
        init_s[1],
        init_s[6]
    );

    // Suppress unused mut warning in test setup.
    let _ = &mut overflow_state;
}

#[test]
fn archetypes_cover_all_32_generals_with_masochism_cliff_and_limited_skill_residual() {
    let eval = StaticEvaluator::default();

    // 1. All 32 generals evaluate cleanly to finite [0.0, 1.0] values.
    for g in 0..sgs_core::GENERAL_COUNT {
        let runner = ScenarioBuilder::new(70_100 + g as u64)
            .seat_general(Seat(0), sgs_core::GeneralId(g as u8))
            .start_at(Seat(0), Phase::Play)
            .build();
        let w = sample_world(runner.state(), Seat(0), 100 + g as u64);
        let v = eval.evaluate(&w);
        assert!(
            v.lord_team.is_finite()
                && v.rebel.is_finite()
                && v.renegade.is_finite()
                && (0.0..=1.0).contains(&v.lord_team)
                && (0.0..=1.0).contains(&v.rebel)
                && (0.0..=1.0).contains(&v.renegade),
            "GeneralId({g}) produced invalid FactionValues: {v:?}"
        );
    }

    // 2. Masochism hp == 1 cliff: jie_guojia (2) loses strictly MORE strength from hp 2 -> 1
    //    than a non-masochism general (jie_zhaoyun, 11) of the same HP!
    let make_seat3_hp = |gid: u8, hp: i8| {
        let r = ScenarioBuilder::new(70_110)
            .seat_general(Seat(3), sgs_core::GeneralId(gid))
            .seat_hp(Seat(3), hp, 3)
            .start_at(Seat(0), Phase::Play)
            .build();
        sample_world(r.state(), Seat(0), 110)
    };
    let guojia_drop = eval.evaluate_seat_strengths(&make_seat3_hp(2, 2))[3]
        - eval.evaluate_seat_strengths(&make_seat3_hp(2, 1))[3];
    let zhaoyun_drop = eval.evaluate_seat_strengths(&make_seat3_hp(11, 2))[3]
        - eval.evaluate_seat_strengths(&make_seat3_hp(11, 1))[3];
    assert!(
        guojia_drop > zhaoyun_drop + 1.0,
        "masochism general must suffer a steeper hp 2->1 cliff: guojia_drop={guojia_drop}, zhaoyun_drop={zhaoyun_drop}"
    );

    // 3. Unused vs used Limited Skill residual value for Niepan, Luanwu, Fenwei.
    for (gid, skill, min_delta) in [
        (16u8, sgs_core::SkillId::Niepan, 2.0f32),
        (31u8, sgs_core::SkillId::Luanwu, 1.0f32),
        (18u8, sgs_core::SkillId::Fenwei, 1.0f32),
    ] {
        let runner = ScenarioBuilder::new(70_120 + u64::from(gid))
            .seat_general(Seat(3), sgs_core::GeneralId(gid))
            .start_at(Seat(0), Phase::Play)
            .build();
        let unused_state = *runner.state();
        let mut used_state = unused_state;
        used_state.players[3].limited_used_mask |= sgs_core::limited_skill_bit(skill).unwrap();

        let s_unused = eval.evaluate_seat_strengths(&sample_world(&unused_state, Seat(0), 120))[3];
        let s_used = eval.evaluate_seat_strengths(&sample_world(&used_state, Seat(0), 120))[3];
        let delta = s_unused - s_used;
        assert!(
            delta >= min_delta,
            "unused Limited Skill {skill:?} on GeneralId({gid}) must add >= {min_delta}, got delta={delta}"
        );
    }

    // 4. Burst weapon multiplier (jie_zhangfei gains more from Crossbow than jie_liubei)
    //    and paoxiao_pending_bonus increases jie_zhangfei's strength.
    let equip_gain = |gid: u8| {
        let bare = ScenarioBuilder::new(70_130)
            .seat_general(Seat(3), sgs_core::GeneralId(gid))
            .start_at(Seat(0), Phase::Play)
            .build();
        let armed = ScenarioBuilder::new(70_130)
            .seat_general(Seat(3), sgs_core::GeneralId(gid))
            .seat_equip(Seat(3), CardSpec::kind(CardKind::ZhugeCrossbow))
            .start_at(Seat(0), Phase::Play)
            .build();
        eval.evaluate_seat_strengths(&sample_world(armed.state(), Seat(0), 130))[3]
            - eval.evaluate_seat_strengths(&sample_world(bare.state(), Seat(0), 130))[3]
    };
    assert!(
        equip_gain(10) > equip_gain(8) * 1.5,
        "BurstWeapon core (jie_zhangfei) must gain ~2x weapon value over sustain general (jie_liubei)"
    );

    // 5. Archetype-specific features: Kongcheng empty hand, Qianxun Special Pile, Xiaoji equips.
    let zgl_empty = ScenarioBuilder::new(70_135)
        .seat_general(Seat(3), sgs_core::GeneralId(13)) // zhugeliang
        .seat_hp(Seat(3), 3, 3)
        .start_at(Seat(0), Phase::Play)
        .build();
    let lb_empty = ScenarioBuilder::new(70_135)
        .seat_general(Seat(3), sgs_core::GeneralId(8)) // jie_liubei
        .seat_hp(Seat(3), 3, 3)
        .start_at(Seat(0), Phase::Play)
        .build();
    assert!(
        eval.evaluate_seat_strengths(&sample_world(zgl_empty.state(), Seat(0), 135))[3]
            > eval.evaluate_seat_strengths(&sample_world(lb_empty.state(), Seat(0), 135))[3],
        "empty-hand zhugeliang (Kongcheng) must outscore empty-hand jie_liubei"
    );

    let luxun_no_pile = ScenarioBuilder::new(70_136)
        .seat_general(Seat(3), sgs_core::GeneralId(22)) // jie_luxun
        .start_at(Seat(0), Phase::Play)
        .build();
    let luxun_with_pile = ScenarioBuilder::new(70_136)
        .seat_general(Seat(3), sgs_core::GeneralId(22))
        .seat_special_pile(
            Seat(3),
            sgs_core::SpecialPileKind::Qianxun,
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    assert!(
        eval.evaluate_seat_strengths(&sample_world(luxun_with_pile.state(), Seat(0), 136))[3]
            > eval.evaluate_seat_strengths(&sample_world(luxun_no_pile.state(), Seat(0), 136))[3]
                + 0.8,
        "Qianxun Special Pile cards must add strength to jie_luxun"
    );
}

#[test]
fn renegade_two_phase_utility_protects_lord_in_phase_a_and_eliminates_lord_in_phase_b() {
    let eval = StaticEvaluator::default();

    // Phase A: 8 players alive (1 Lord, 2 Loyalists, 4 Rebels, 1 Renegade).
    // Dropping Lord from hp 4 -> 2 -> 1 while Rebels live must steeply penalize Renegade utility!
    let make_phase_a = |lord_hp: i8, loyalist_hp: i8, rebel_hp: i8| {
        let r = ScenarioBuilder::new(70_200)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(2), Role::Loyalist)
            .seat_role(Seat(3), Role::Rebel)
            .seat_role(Seat(4), Role::Rebel)
            .seat_role(Seat(5), Role::Rebel)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_hp(Seat(0), lord_hp, 5)
            .seat_hp(Seat(1), loyalist_hp, 4)
            .seat_hp(Seat(2), loyalist_hp, 4)
            .seat_hp(Seat(3), rebel_hp, 4)
            .seat_hp(Seat(4), rebel_hp, 4)
            .seat_hp(Seat(5), rebel_hp, 4)
            .seat_hp(Seat(6), rebel_hp, 4)
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(7), Phase::Play)
            .build();
        sample_world(r.state(), Seat(7), 200)
    };
    let ren_lord_hp4 = eval.evaluate(&make_phase_a(4, 3, 3)).renegade;
    let ren_lord_hp2 = eval.evaluate(&make_phase_a(2, 3, 3)).renegade;
    let ren_lord_hp1 = eval.evaluate(&make_phase_a(1, 3, 3)).renegade;
    assert!(
        ren_lord_hp4 > ren_lord_hp2 && ren_lord_hp2 > ren_lord_hp1,
        "Phase A Renegade must penalize Lord endangerment while Rebels live: hp4={ren_lord_hp4}, hp2={ren_lord_hp2}, hp1={ren_lord_hp1}"
    );
    assert!(
        ren_lord_hp4 - ren_lord_hp1 > 0.25,
        "Phase A anti-Kingmaking cliff should be steep: hp4={ren_lord_hp4}, hp1={ren_lord_hp1}"
    );

    // Phase A balance term: balanced LordTeam vs Rebel beats heavily lopsided board (Lord safe in both).
    let ren_balanced = eval.evaluate(&make_phase_a(4, 4, 3)).renegade;
    let ren_lopsided = eval.evaluate(&make_phase_a(4, 1, 4)).renegade;
    assert!(
        ren_balanced > ren_lopsided,
        "Phase A Renegade must prefer balanced LordTeam vs Rebel over lopsided Rebel dominance: balanced={ren_balanced}, lopsided={ren_lopsided}"
    );

    // Phase B (Trigger 1): 1v1 Lord vs Renegade (alive_rebels == 0 && alive_loyalists == 0).
    // Weakening Lord from hp 4 -> 1 must STRICTLY INCREASE Renegade utility!
    let make_phase_b_1v1 = |lord_hp: i8| {
        let r = ScenarioBuilder::new(70_201)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_dead(Seat(1))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_dead(Seat(6))
            .seat_hp(Seat(0), lord_hp, 5)
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(7), Phase::Play)
            .build();
        sample_world(r.state(), Seat(7), 201)
    };
    let pb_lord_hp4 = eval.evaluate(&make_phase_b_1v1(4)).renegade;
    let pb_lord_hp1 = eval.evaluate(&make_phase_b_1v1(1)).renegade;
    assert!(
        pb_lord_hp1 > pb_lord_hp4 + 0.15,
        "Phase B 1v1 Renegade must strongly prefer Lord elimination: lord_hp1={pb_lord_hp1}, lord_hp4={pb_lord_hp4}"
    );

    // Phase B (Trigger 2): alive_count == 3 (Lord + Loyalist + Renegade, alive_rebels == 0 && alive_loyalists <= 1).
    // Weakening Lord also increases Renegade utility (Lord safety cushion dropped).
    let make_phase_b_3p = |lord_hp: i8| {
        let r = ScenarioBuilder::new(70_202)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_dead(Seat(6))
            .seat_hp(Seat(0), lord_hp, 5)
            .seat_hp(Seat(1), 2, 4)
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(7), Phase::Play)
            .build();
        sample_world(r.state(), Seat(7), 202)
    };
    let pb3_lord_hp4 = eval.evaluate(&make_phase_b_3p(4)).renegade;
    let pb3_lord_hp1 = eval.evaluate(&make_phase_b_3p(1)).renegade;
    assert!(
        pb3_lord_hp1 > pb3_lord_hp4,
        "Phase B 3-player endgame must drop Lord safety cushion: lord_hp1={pb3_lord_hp1}, lord_hp4={pb3_lord_hp4}"
    );
}

#[test]
fn choose_draft_is_deterministic_and_sensitive_to_seat_distance_role_and_lord_general() {
    use sgs_ai::{AiPreset, AiSeat};
    use sgs_core::GeneralId;

    // 1. Relative seat distance to Seat::LORD changes Rebel pick between melee burst (jie_guanyu, 9)
    //    and long-reach horse attacker (jie_machao, 12).
    let rebel_candidates = [GeneralId(9), GeneralId(12)]; // both base Rebel score = 84
    let near_lord_rebel = AiSeat::new(Seat(1), AiPreset::Master); // dist 1 from Lord
    let near_lord_pre_rebel = AiSeat::new(Seat(7), AiPreset::Master); // dist 1 from Lord
    let far_seat_rebel = AiSeat::new(Seat(4), AiPreset::Master); // dist 4 from Lord

    let pick_near =
        near_lord_rebel.choose_draft(Role::Rebel, &rebel_candidates, Some(GeneralId(17)), 99);
    let pick_near_repeat =
        near_lord_rebel.choose_draft(Role::Rebel, &rebel_candidates, Some(GeneralId(17)), 99);
    let pick_near_pre =
        near_lord_pre_rebel.choose_draft(Role::Rebel, &rebel_candidates, Some(GeneralId(17)), 99);
    let pick_far =
        far_seat_rebel.choose_draft(Role::Rebel, &rebel_candidates, Some(GeneralId(17)), 99);

    assert_eq!(
        pick_near, pick_near_repeat,
        "choose_draft must be deterministic"
    );
    assert_eq!(
        pick_near,
        GeneralId(9),
        "near-Lord Rebel (Seat 1) should favor melee burst jie_guanyu over Mashu jie_machao"
    );
    assert_eq!(
        pick_near_pre,
        GeneralId(9),
        "near-Lord Rebel (Seat 7) should also favor melee burst jie_guanyu"
    );
    assert_eq!(
        pick_far,
        GeneralId(12),
        "far-seat Rebel (Seat 4) should favor long-reach jie_machao over melee jie_guanyu"
    );

    // 2. Relative seat distance changes Loyalist pick between near-Lord tank/defender (jie_zhaoyun, 11)
    //    and far-seat global disruptor/support (lusu, 24).
    let loyal_candidates = [GeneralId(11), GeneralId(24)];
    let near_loyalist = AiSeat::new(Seat(1), AiPreset::Master);
    let far_loyalist = AiSeat::new(Seat(4), AiPreset::Master);
    let pick_loyal_near =
        near_loyalist.choose_draft(Role::Loyalist, &loyal_candidates, Some(GeneralId(0)), 42);
    let pick_loyal_far =
        far_loyalist.choose_draft(Role::Loyalist, &loyal_candidates, Some(GeneralId(0)), 42);
    assert_eq!(
        pick_loyal_near,
        GeneralId(11),
        "near-Lord Loyalist should favor durable front-line defender jie_zhaoyun"
    );
    assert_eq!(
        pick_loyal_far,
        GeneralId(24),
        "far-seat Loyalist should favor global hand-swing engine lusu"
    );

    // 3. Revealed Lord General synergy changes Loyalist pick (Wei vs Shu kingdom + skill synergy).
    let synergy_candidates = [GeneralId(1), GeneralId(13)]; // jie_simayi (Wei) vs zhugeliang (Shu)
    let seat2 = AiSeat::new(Seat(2), AiPreset::Master);
    let pick_for_caocao =
        seat2.choose_draft(Role::Loyalist, &synergy_candidates, Some(GeneralId(0)), 17);
    let pick_for_liubei =
        seat2.choose_draft(Role::Loyalist, &synergy_candidates, Some(GeneralId(8)), 17);
    assert_eq!(
        pick_for_caocao,
        GeneralId(1),
        "Loyalist under Wei Lord jie_caocao should prefer Wei jie_simayi"
    );
    assert_eq!(
        pick_for_liubei,
        GeneralId(13),
        "Loyalist under Shu Lord jie_liubei should prefer Shu zhugeliang"
    );

    // 4. Role sensitivity on identical candidates & seat: Rebel vs Renegade.
    let role_candidates = [GeneralId(19), GeneralId(11)]; // jie_huanggai (Rebel burst) vs jie_zhaoyun (Renegade sustain)
    let seat1 = AiSeat::new(Seat(1), AiPreset::Master);
    let as_rebel = seat1.choose_draft(Role::Rebel, &role_candidates, Some(GeneralId(17)), 55);
    let as_renegade = seat1.choose_draft(Role::Renegade, &role_candidates, Some(GeneralId(17)), 55);
    assert_eq!(as_rebel, GeneralId(19));
    assert_eq!(as_renegade, GeneralId(11));

    // 5. AiSeat runtime EvalWeights override seam.
    let custom = EvalWeights {
        limited_niepan_residual: 3.75,
        ..EvalWeights::default()
    };
    let mut ai = AiSeat::with_weights(Seat(1), AiPreset::Standard, custom);
    assert_eq!(ai.weights().limited_niepan_residual, 3.75);
    ai.set_weights(EvalWeights::default());
    assert_eq!(ai.weights(), &EvalWeights::default());

    // 6. Clamped role_prior_multipliers stay strictly within [0.7, 1.5] across all 32 generals x 7 seats.
    let w = EvalWeights::default();
    for s in 1..8u8 {
        for g in 0..sgs_core::GENERAL_COUNT {
            let mults = sgs_ai::role_prior_multipliers(
                Seat(s),
                GeneralId(g as u8),
                Some(GeneralId(0)),
                w.prior_clamp_min,
                w.prior_clamp_max,
            );
            for m in mults {
                assert!(
                    (w.prior_clamp_min..=w.prior_clamp_max).contains(&m),
                    "prior multiplier out of clamp bounds [{}, {}]: {m} for seat={s} general={g}",
                    w.prior_clamp_min,
                    w.prior_clamp_max
                );
            }
        }
    }
}

#[test]
fn mindset_advisor_and_retrial_seal_and_3p_rebel_phase_b_behave_cleanly() {
    struct ShiftRenegadeAdvisor(f32);
    impl MindsetAdvisor for ShiftRenegadeAdvisor {
        fn adjust_values(
            &self,
            _world: &sgs_core::SimWorld,
            mut values: FactionValues,
        ) -> FactionValues {
            values.renegade = (values.renegade + self.0).clamp(0.0, 1.0);
            values
        }
    }

    let eval = StaticEvaluator::default();

    // 1. Sealed allied Retrial general does NOT halve SupplyShortage penalty.
    let make_shortage = |sealed: bool, with_shortage: bool| {
        let mut b = ScenarioBuilder::new(70_301)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(30)) // zhangjiao (Guidao)
            .start_at(Seat(0), Phase::Play);
        if sealed {
            b = b.seat_skills_sealed(Seat(1));
        }
        if with_shortage {
            b = b.seat_judge(Seat(0), CardSpec::kind(CardKind::SupplyShortage), None);
        }
        sample_world(b.build().state(), Seat(0), 301)
    };
    let pen_active = eval.evaluate_seat_strengths(&make_shortage(false, false))[0]
        - eval.evaluate_seat_strengths(&make_shortage(false, true))[0];
    let pen_sealed = eval.evaluate_seat_strengths(&make_shortage(true, false))[0]
        - eval.evaluate_seat_strengths(&make_shortage(true, true))[0];
    assert!(
        pen_sealed > pen_active * 1.8,
        "sealed allied Retrial general must not halve SupplyShortage penalty: active={pen_active}, sealed={pen_sealed}"
    );

    // 2. Phase B Trigger 2: alive_count == 3 (Lord + 1 Rebel + 1 Renegade) activates Phase B.
    let make_3p_rebel = |lord_hp: i8| {
        let r = ScenarioBuilder::new(70_302)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(3), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(3), sgs_core::GeneralId(10))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_dead(Seat(1))
            .seat_dead(Seat(2))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_dead(Seat(6))
            .seat_hp(Seat(0), lord_hp, 5)
            .seat_hp(Seat(3), 1, 4)
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(7), Phase::Play)
            .build();
        sample_world(r.state(), Seat(7), 302)
    };
    let w_hp4 = make_3p_rebel(4);
    let w_hp1 = make_3p_rebel(1);
    let v_hp4 = eval.evaluate(&w_hp4);
    let v_hp1 = eval.evaluate(&w_hp1);
    assert!(
        v_hp1.renegade > v_hp4.renegade,
        "Phase B (alive_count <= 3 && lord_alive && renegade_alive) must drop Lord safety cushion: hp1={}, hp4={}",
        v_hp1.renegade,
        v_hp4.renegade
    );

    // 3. Custom MindsetAdvisor plugs cleanly into FactionValues pipeline.
    let advisor = ShiftRenegadeAdvisor(0.05);
    let adjusted = advisor.adjust_values(&w_hp4, v_hp4);
    assert!((adjusted.renegade - (v_hp4.renegade + 0.05).clamp(0.0, 1.0)).abs() < 1e-6);
}

#[test]
fn renegade_transition_from_4p_phase_a_to_3p_1v1v1_has_no_value_cliff() {
    let eval = StaticEvaluator::default();

    // 4 players alive: healthy 5-HP Lord + 1-HP Loyalist + 3-HP Rebel + 3-HP Renegade.
    let w_4p = sample_world(
        ScenarioBuilder::new(70_310)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(6), sgs_core::GeneralId(10))
            .seat_general(Seat(7), sgs_core::GeneralId(9))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), 5, 5)
            .seat_hp(Seat(1), 1, 4)
            .seat_hp(Seat(6), 3, 4)
            .seat_hp(Seat(7), 3, 4)
            .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Jink)])
            .start_at(Seat(7), Phase::Play)
            .build()
            .state(),
        Seat(7),
        310,
    );

    // Same board after the 1-HP Loyalist dies, entering 1v1v1 (Lord + Rebel + Renegade) while
    // Renegade also retains its Peach.
    let w_3p = sample_world(
        ScenarioBuilder::new(70_310)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(6), sgs_core::GeneralId(10))
            .seat_general(Seat(7), sgs_core::GeneralId(9))
            .seat_dead(Seat(1))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), 5, 5)
            .seat_hp(Seat(6), 3, 4)
            .seat_hp(Seat(7), 3, 4)
            .seat_hand(
                Seat(7),
                &[
                    CardSpec::kind(CardKind::Peach),
                    CardSpec::kind(CardKind::Jink),
                ],
            )
            .start_at(Seat(7), Phase::Play)
            .build()
            .state(),
        Seat(7),
        310,
    );

    let v4 = eval.evaluate(&w_4p).renegade;
    let v3 = eval.evaluate(&w_3p).renegade;
    assert!(
        v3 > v4,
        "Renegade must prefer entering 1v1v1 (keeping Peach) over keeping an enemy Loyalist alive against a 5-HP Lord: v3={v3}, v4={v4}"
    );

    // In 1v1v1 (Lord + 1 Rebel + Renegade) with equal Lord/Rebel strength, damaging EITHER
    // opponent must strictly increase Renegade utility (never reward stalling to keep |L - R| == 0).
    let make_1v1v1 = |lord_hp: i8, rebel_hp: i8| {
        sample_world(
            ScenarioBuilder::new(70_313)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(6), Role::Rebel)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(11))
                .seat_general(Seat(6), sgs_core::GeneralId(11))
                .seat_general(Seat(7), sgs_core::GeneralId(9))
                .seat_dead(Seat(1))
                .seat_dead(Seat(2))
                .seat_dead(Seat(3))
                .seat_dead(Seat(4))
                .seat_dead(Seat(5))
                .seat_hp(Seat(0), lord_hp, 5)
                .seat_hp(Seat(6), rebel_hp, 4)
                .seat_hp(Seat(7), 3, 4)
                .start_at(Seat(7), Phase::Play)
                .build()
                .state(),
            Seat(7),
            313,
        )
    };
    let v_eq = eval.evaluate(&make_1v1v1(3, 3)).renegade;
    let v_hit_reb = eval.evaluate(&make_1v1v1(3, 2)).renegade;
    let v_hit_lord = eval.evaluate(&make_1v1v1(2, 3)).renegade;
    assert!(
        v_hit_reb > v_eq && v_hit_lord > v_eq,
        "1v1v1 Renegade utility must strictly reward weakening either opponent rather than stalling at |L-R|=0: eq={v_eq}, hit_reb={v_hit_reb}, hit_lord={v_hit_lord}"
    );
}

#[test]
fn renegade_phase_a_balance_recognizes_4_rebels_outnumbering_3_lord_team() {
    let eval = StaticEvaluator::default();

    // Realistic early-game 4v3 board: 4 alive 3-HP Rebels (each 4 cards) vs 5-HP Lord + 2 3-HP Loyalists
    // (each 4 cards) + Renegade. Rebels clearly hold a 4-seat vs 3-seat advantage; damaging a Rebel
    // must improve Phase A balance for Renegade rather than being penalized as "making Rebels weaker".
    let build_board = |rebel_hp: i8, loyalist_hp: i8| {
        sample_world(
            ScenarioBuilder::new(70_311)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(1), Role::Loyalist)
                .seat_role(Seat(2), Role::Loyalist)
                .seat_role(Seat(3), Role::Rebel)
                .seat_role(Seat(4), Role::Rebel)
                .seat_role(Seat(5), Role::Rebel)
                .seat_role(Seat(6), Role::Rebel)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(17))
                .seat_general(Seat(1), sgs_core::GeneralId(11))
                .seat_general(Seat(2), sgs_core::GeneralId(12))
                .seat_general(Seat(3), sgs_core::GeneralId(20))
                .seat_general(Seat(4), sgs_core::GeneralId(24))
                .seat_general(Seat(5), sgs_core::GeneralId(28))
                .seat_general(Seat(6), sgs_core::GeneralId(14))
                .seat_general(Seat(7), sgs_core::GeneralId(9))
                .seat_hp(Seat(0), 5, 5)
                .seat_hp(Seat(1), loyalist_hp, 4)
                .seat_hp(Seat(2), 4, 4)
                .seat_hp(Seat(3), rebel_hp, 3)
                .seat_hp(Seat(4), 3, 3)
                .seat_hp(Seat(5), 3, 3)
                .seat_hp(Seat(6), 3, 3)
                .seat_hp(Seat(7), 4, 4)
                .start_at(Seat(7), Phase::Play)
                .build()
                .state(),
            Seat(7),
            311,
        )
    };

    let v_base = eval.evaluate(&build_board(3, 4)).renegade;
    let v_hit_rebel = eval.evaluate(&build_board(2, 4)).renegade;
    let v_hit_loyalist = eval.evaluate(&build_board(3, 3)).renegade;
    assert!(
        v_hit_rebel > v_base && v_hit_rebel > v_hit_loyalist,
        "With 4 full Rebels vs 3 LordTeam, hitting a Rebel must beat hitting a Loyalist for Renegade: base={v_base}, hit_rebel={v_hit_rebel}, hit_loyalist={v_hit_loyalist}"
    );

    // Even after two Rebels have been chipped to 2 HP (still 4 alive Rebels vs 3 LordTeam!),
    // Rebels retain a +1 seat action-economy edge, so Renegade must still prefer pressuring a Rebel
    // over attacking a Loyalist.
    let build_chipped = |rebel_hp: i8, loyalist_hp: i8| {
        sample_world(
            ScenarioBuilder::new(70_312)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(1), Role::Loyalist)
                .seat_role(Seat(2), Role::Loyalist)
                .seat_role(Seat(3), Role::Rebel)
                .seat_role(Seat(4), Role::Rebel)
                .seat_role(Seat(5), Role::Rebel)
                .seat_role(Seat(6), Role::Rebel)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(17))
                .seat_general(Seat(1), sgs_core::GeneralId(11))
                .seat_general(Seat(2), sgs_core::GeneralId(12))
                .seat_general(Seat(3), sgs_core::GeneralId(10))
                .seat_general(Seat(4), sgs_core::GeneralId(9))
                .seat_general(Seat(5), sgs_core::GeneralId(18))
                .seat_general(Seat(6), sgs_core::GeneralId(19))
                .seat_general(Seat(7), sgs_core::GeneralId(20))
                .seat_hp(Seat(0), 5, 5)
                .seat_hp(Seat(1), loyalist_hp, 4)
                .seat_hp(Seat(2), 4, 4)
                .seat_hp(Seat(3), rebel_hp, 4)
                .seat_hp(Seat(4), 2, 4)
                .seat_hp(Seat(5), 3, 4)
                .seat_hp(Seat(6), 3, 4)
                .seat_hp(Seat(7), 3, 3)
                .start_at(Seat(7), Phase::Play)
                .build()
                .state(),
            Seat(7),
            312,
        )
    };
    let v_chipped_base = eval.evaluate(&build_chipped(2, 4)).renegade;
    let v_chipped_hit_reb = eval.evaluate(&build_chipped(1, 4)).renegade;
    let v_chipped_hit_loy = eval.evaluate(&build_chipped(2, 3)).renegade;
    assert!(
        v_chipped_hit_reb > v_chipped_base && v_chipped_hit_reb > v_chipped_hit_loy,
        "With 4 alive Rebels (two at 2 HP) vs 3 LordTeam, Renegade must still prefer pressuring Rebels over Loyalists: base={v_chipped_base}, hit_reb={v_chipped_hit_reb}, hit_loy={v_chipped_hit_loy}"
    );
}

#[test]
fn lord_team_eliminating_last_rebel_while_renegade_lives_has_no_value_cliff() {
    let eval = StaticEvaluator::default();

    // 1v1v1: Lord (3 HP) + 1-HP empty-hand Rebel + healthy 4-HP Renegade.
    let w_before_kill = sample_world(
        ScenarioBuilder::new(70_314)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(6), sgs_core::GeneralId(10))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_dead(Seat(1))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), 3, 5)
            .seat_hp(Seat(6), 1, 4)
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(0), Phase::Play)
            .build()
            .state(),
        Seat(0),
        314,
    );

    // Same board after the 1-HP Rebel is eliminated (now 1v1 Lord vs Renegade).
    let w_after_kill = sample_world(
        ScenarioBuilder::new(70_314)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(6), sgs_core::GeneralId(10))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_dead(Seat(1))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_dead(Seat(6))
            .seat_hp(Seat(0), 3, 5)
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(0), Phase::Play)
            .build()
            .state(),
        Seat(0),
        314,
    );

    let v_before = eval.evaluate(&w_before_kill).lord_team;
    let v_after = eval.evaluate(&w_after_kill).lord_team;
    assert!(
        v_after > v_before,
        "Eliminating the last 1-HP Rebel while Renegade lives must increase LordTeam utility rather than dropping into a discontinuity cliff: before={v_before}, after={v_after}"
    );
}

#[test]
fn masochism_five_hp_lord_loses_potential_when_damaged_to_four_hp() {
    let eval = StaticEvaluator::default();
    let build = |lord_hp: i8| {
        sample_world(
            ScenarioBuilder::new(70_315)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(0)) // jie_caocao (Masochism)
                .seat_general(Seat(7), sgs_core::GeneralId(4)) // jie_zhenji
                .seat_dead(Seat(1))
                .seat_dead(Seat(2))
                .seat_dead(Seat(3))
                .seat_dead(Seat(4))
                .seat_dead(Seat(5))
                .seat_dead(Seat(6))
                .seat_hp(Seat(0), lord_hp, 5)
                .seat_hp(Seat(7), 3, 3)
                .start_at(Seat(7), Phase::Play)
                .build()
                .state(),
            Seat(7),
            315,
        )
    };
    let s5 = eval.evaluate_seat_strengths(&build(5))[0];
    let s4 = eval.evaluate_seat_strengths(&build(4))[0];
    assert!(
        s5 - s4 > 1.0,
        "5-HP masochism Lord damaged to 4 HP must lose > 1.0 static strength (HP + masochism headroom) to avoid 1v1 Jianxiong stall loops: s5={s5}, s4={s4}"
    );
}

#[test]
fn renegade_phase_a_values_equipping_weapon_and_penalizes_self_indulgence() {
    let eval = StaticEvaluator::default();
    let make_base = |weapon_equipped: bool, self_indulged: bool| {
        let mut b = ScenarioBuilder::new(70_316)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(2), Role::Loyalist)
            .seat_role(Seat(3), Role::Rebel)
            .seat_role(Seat(4), Role::Rebel)
            .seat_role(Seat(5), Role::Rebel)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_hp(Seat(0), 4, 5)
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(7), Phase::Play);
        if weapon_equipped {
            b = b.seat_equip(Seat(7), CardSpec::kind(CardKind::QinggangSword));
        } else {
            b = b.seat_hand(Seat(7), &[CardSpec::kind(CardKind::QinggangSword)]);
        }
        if self_indulged {
            b = b.seat_judge(Seat(7), CardSpec::kind(CardKind::Indulgence), None);
        }
        sample_world(b.build().state(), Seat(7), 316)
    };
    let v_in_hand = eval.evaluate(&make_base(false, false)).renegade;
    let v_equipped = eval.evaluate(&make_base(true, false)).renegade;
    let v_indulged = eval.evaluate(&make_base(true, true)).renegade;
    assert!(
        v_equipped > v_in_hand,
        "Phase A Renegade must value equipping a Weapon rather than penalizing it leaving hand: equipped={v_equipped}, in_hand={v_in_hand}"
    );
    assert!(
        v_equipped > v_indulged,
        "Phase A Renegade must penalize Indulgence in its own Judge Zone: clean={v_equipped}, indulged={v_indulged}"
    );
}

#[test]
fn renegade_phase_b_with_one_loyalist_retains_strong_attack_gradient() {
    let eval = StaticEvaluator::default();
    let build = |loy_hp: i8| {
        sample_world(
            ScenarioBuilder::new(70_317)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(1), Role::Loyalist)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(17))
                .seat_general(Seat(1), sgs_core::GeneralId(11))
                .seat_general(Seat(7), sgs_core::GeneralId(9))
                .seat_dead(Seat(2))
                .seat_dead(Seat(3))
                .seat_dead(Seat(4))
                .seat_dead(Seat(5))
                .seat_dead(Seat(6))
                .seat_hp(Seat(0), 4, 5)
                .seat_hp(Seat(1), loy_hp, 4)
                .seat_hp(Seat(7), 3, 4)
                .seat_hand(
                    Seat(0),
                    &[
                        CardSpec::kind(CardKind::Jink),
                        CardSpec::kind(CardKind::Slash),
                        CardSpec::kind(CardKind::Peach),
                    ],
                )
                .seat_hand(
                    Seat(1),
                    &[
                        CardSpec::kind(CardKind::Jink),
                        CardSpec::kind(CardKind::Slash),
                        CardSpec::kind(CardKind::Jink),
                    ],
                )
                .seat_hand(
                    Seat(7),
                    &[
                        CardSpec::kind(CardKind::Jink),
                        CardSpec::kind(CardKind::Slash),
                    ],
                )
                .start_at(Seat(7), Phase::Play)
                .build()
                .state(),
            Seat(7),
            317,
        )
    };
    let v3 = eval.evaluate(&build(3)).renegade;
    let v2 = eval.evaluate(&build(2)).renegade;
    assert!(
        v2 - v3 > 0.025,
        "Phase B Lord+Loyalist+Renegade must not saturate sigmoid: damaging Loyalist 3->2 HP should lift Renegade utility by > 0.025 (v3={v3}, v2={v2}, diff={})",
        v2 - v3
    );
}

#[test]
fn three_player_endgame_rewards_damaging_weaker_opponent_over_hoarding_slash() {
    let eval = StaticEvaluator::default();
    let build = |ren_has_slash: bool, rebel_hp: i8| {
        let mut b = ScenarioBuilder::new(70_318)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(6), sgs_core::GeneralId(10))
            .seat_general(Seat(7), sgs_core::GeneralId(11))
            .seat_dead(Seat(1))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), 5, 5) // stronger opponent
            .seat_hp(Seat(6), rebel_hp, 4) // weaker opponent
            .seat_hp(Seat(7), 4, 4)
            .start_at(Seat(7), Phase::Play);
        if ren_has_slash {
            b = b.seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)]);
        }
        sample_world(b.build().state(), Seat(7), 318)
    };
    let before = eval.evaluate(&build(true, 4)).renegade;
    let after = eval.evaluate(&build(false, 3)).renegade;
    assert!(
        after > before,
        "In 1v1v1, spending a Slash to deal 1 HP damage to the weaker opponent must strictly improve Renegade utility to avoid stall loops: before={before}, after={after}"
    );
}

#[test]
fn lord_team_prioritizes_damaging_last_rebel_over_stronger_renegade() {
    let eval = StaticEvaluator::default();
    let build = |reb_hp: i8, ren_hp: i8| {
        sample_world(
            ScenarioBuilder::new(70_319)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(1), Role::Loyalist)
                .seat_role(Seat(6), Role::Rebel)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(17))
                .seat_general(Seat(1), sgs_core::GeneralId(11))
                .seat_general(Seat(6), sgs_core::GeneralId(10))
                .seat_general(Seat(7), sgs_core::GeneralId(20))
                .seat_dead(Seat(2))
                .seat_dead(Seat(3))
                .seat_dead(Seat(4))
                .seat_dead(Seat(5))
                .seat_hp(Seat(0), 4, 5)
                .seat_hp(Seat(1), 3, 4)
                .seat_hp(Seat(6), reb_hp, 4)
                .seat_hp(Seat(7), ren_hp, 4)
                .seat_hand(
                    Seat(7),
                    &[
                        CardSpec::kind(CardKind::Jink),
                        CardSpec::kind(CardKind::Peach),
                        CardSpec::kind(CardKind::Slash),
                    ],
                )
                .start_at(Seat(0), Phase::Play)
                .build()
                .state(),
            Seat(0),
            319,
        )
    };
    // Rebel (2 HP, empty hand) has lower individual strength than Renegade (4 HP, 3 cards).
    let base = eval.evaluate(&build(2, 4)).lord_team;
    let hit_rebel = eval.evaluate(&build(1, 4)).lord_team;
    let hit_renegade = eval.evaluate(&build(2, 3)).lord_team;
    assert!(
        hit_rebel > hit_renegade && hit_rebel > base,
        "While Rebels live, LordTeam must value damaging a Rebel strictly more than chipping a stronger Renegade: base={base}, hit_rebel={hit_rebel}, hit_renegade={hit_renegade}"
    );
}

#[test]
fn renegade_phase_a_four_player_two_loyalists_penalizes_endangering_lord_to_one_hp() {
    let eval = StaticEvaluator::default();
    // 4-player Phase A with 0 Rebels and 2 Loyalists (`Lord + 2 Loyalists + Renegade`):
    // Killing Lord still hands immediate victory to Rebels, so Phase A must keep Lord danger!
    let build_loy_4p = |lord_hp: i8| {
        sample_world(
            ScenarioBuilder::new(70_320)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(1), Role::Loyalist)
                .seat_role(Seat(2), Role::Loyalist)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(17))
                .seat_general(Seat(1), sgs_core::GeneralId(11))
                .seat_general(Seat(2), sgs_core::GeneralId(9))
                .seat_general(Seat(7), sgs_core::GeneralId(20))
                .seat_dead(Seat(3))
                .seat_dead(Seat(4))
                .seat_dead(Seat(5))
                .seat_dead(Seat(6))
                .seat_hp(Seat(0), lord_hp, 5)
                .seat_hp(Seat(1), 3, 4)
                .seat_hp(Seat(2), 3, 4)
                .seat_hp(Seat(7), 3, 4)
                .start_at(Seat(7), Phase::Play)
                .build()
                .state(),
            Seat(7),
            320,
        )
    };
    let hp3 = eval.evaluate(&build_loy_4p(3)).renegade;
    let hp1 = eval.evaluate(&build_loy_4p(1)).renegade;
    assert!(
        hp3 > hp1,
        "In 4-player Phase A (Lord+2 Loyalists+Renegade), dropping Lord to 1 HP risks Rebel Kingmaking and must lower Renegade utility: hp3={hp3}, hp1={hp1}"
    );
}

#[test]
fn renegade_phase_a_differentiates_resource_cards_and_rewards_4p_to_1v1v1_loyalist_elimination() {
    let eval = StaticEvaluator::default();
    let make_hand_state = |card: CardKind| {
        sample_world(
            ScenarioBuilder::new(70_322)
                .seat_role(Seat(0), Role::Lord)
                .seat_role(Seat(1), Role::Loyalist)
                .seat_role(Seat(2), Role::Loyalist)
                .seat_role(Seat(3), Role::Rebel)
                .seat_role(Seat(4), Role::Rebel)
                .seat_role(Seat(5), Role::Rebel)
                .seat_role(Seat(6), Role::Rebel)
                .seat_role(Seat(7), Role::Renegade)
                .seat_general(Seat(0), sgs_core::GeneralId(17))
                .seat_general(Seat(7), sgs_core::GeneralId(11))
                .seat_hp(Seat(0), 4, 5)
                .seat_hp(Seat(7), 4, 4)
                .seat_hand(Seat(7), &[CardSpec::kind(card)])
                .start_at(Seat(7), Phase::Play)
                .build()
                .state(),
            Seat(7),
            322,
        )
    };
    let v_ex = eval.evaluate(&make_hand_state(CardKind::ExNihilo)).renegade;
    let v_ind = eval
        .evaluate(&make_hand_state(CardKind::Indulgence))
        .renegade;
    let v_lgt = eval
        .evaluate(&make_hand_state(CardKind::Lightning))
        .renegade;
    assert!(
        v_ex > v_ind && v_ind > v_lgt,
        "Phase A Renegade must differentiate ExNihilo > Indulgence > Lightning in hand sustain: ex={v_ex}, ind={v_ind}, lgt={v_lgt}"
    );

    // 4p -> 1v1v1 balanced transition: eliminating the Loyalist must strictly increase Renegade utility!
    let make_endgame = |loyalist_alive: bool| {
        let mut b = ScenarioBuilder::new(70_323)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(6), sgs_core::GeneralId(10))
            .seat_general(Seat(7), sgs_core::GeneralId(20))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), 4, 5)
            .seat_hp(Seat(1), 3, 4)
            .seat_hp(Seat(6), 3, 4)
            .seat_hp(Seat(7), 4, 4)
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::kind(CardKind::Jink),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(6),
                &[
                    CardSpec::kind(CardKind::Jink),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(7),
                &[
                    CardSpec::kind(CardKind::Peach),
                    CardSpec::kind(CardKind::Jink),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .start_at(Seat(7), Phase::Play);
        if !loyalist_alive {
            b = b.seat_dead(Seat(1));
        } else {
            b = b.seat_hand(
                Seat(1),
                &[
                    CardSpec::kind(CardKind::Jink),
                    CardSpec::kind(CardKind::Slash),
                ],
            );
        }
        sample_world(b.build().state(), Seat(7), 323)
    };
    let v_4p = eval.evaluate(&make_endgame(true)).renegade;
    let v_3p = eval.evaluate(&make_endgame(false)).renegade;
    assert!(
        v_3p > v_4p + 0.03,
        "Eliminating the last Loyalist in 4p (Lord+Loy+Reb+Ren) to enter 1v1v1 must meaningfully increase Renegade utility: v_4p={v_4p}, v_3p={v_3p}"
    );
}

#[test]
fn renegade_prefers_trimming_second_loyalist_over_killing_rebel_in_two_vs_two_midgame() {
    let eval = StaticEvaluator::default();
    // 6-player midgame: Lord + 2 Loyalists vs 2 Rebels + Renegade.
    // Eliminating 1 Loyalist (leaving 1 Loy vs 2 Reb) is strictly better for Renegade than
    // eliminating 1 Rebel (leaving 2 Loy vs 1 Reb, which traps Renegade against 2 Loyalists).
    let build = |loy2_alive: bool, reb2_alive: bool| {
        let mut b = ScenarioBuilder::new(70_324)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(2), Role::Loyalist)
            .seat_role(Seat(3), Role::Rebel)
            .seat_role(Seat(4), Role::Rebel)
            .seat_role(Seat(5), Role::Rebel)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(2), sgs_core::GeneralId(9))
            .seat_general(Seat(5), sgs_core::GeneralId(10))
            .seat_general(Seat(6), sgs_core::GeneralId(12))
            .seat_general(Seat(7), sgs_core::GeneralId(20))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_hp(Seat(0), 4, 5)
            .seat_hp(Seat(1), 3, 4)
            .seat_hp(Seat(2), 1, 4)
            .seat_hp(Seat(5), 3, 4)
            .seat_hp(Seat(6), 1, 4)
            .seat_hp(Seat(7), 3, 3)
            .start_at(Seat(7), Phase::Play);
        if !loy2_alive {
            b = b.seat_dead(Seat(2));
        }
        if !reb2_alive {
            b = b.seat_dead(Seat(6));
        }
        sample_world(b.build().state(), Seat(7), 324)
    };
    let v_base = eval.evaluate(&build(true, true)).renegade;
    let v_trim_loy = eval.evaluate(&build(false, true)).renegade;
    let v_trim_reb = eval.evaluate(&build(true, false)).renegade;
    assert!(
        v_trim_loy > v_base + 0.06 && v_trim_loy > v_trim_reb + 0.15,
        "In 6p (Lord+2 Loy vs 2 Reb+Ren), trimming the 2nd Loyalist must strongly beat base and killing a Rebel: base={v_base}, trim_loy={v_trim_loy}, trim_reb={v_trim_reb}"
    );
}

#[test]
fn rebel_value_reflects_renegade_counterbalancing_when_behind_lord_team() {
    use sgs_ai::{BoardFactionInput, aggregate_faction_values};

    let eval = StaticEvaluator::default();
    // Keep non-viewer hands empty in the `SimWorld` probe so `SeatDeterminizer` does not
    // re-shuffle hidden opponent hands when `Seat(6)` spends a `Slash`.
    let build = |lord_hp: i8, loy_hp: i8, ren_hp: i8, reb_has_slash: bool| {
        let mut b = ScenarioBuilder::new(70_325)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(6), sgs_core::GeneralId(3))
            .seat_general(Seat(7), sgs_core::GeneralId(20))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), lord_hp, 5)
            .seat_hp(Seat(1), loy_hp, 4)
            .seat_hp(Seat(6), 3, 4)
            .seat_hp(Seat(7), ren_hp, 4)
            .seat_hand(Seat(0), &[])
            .seat_hand(Seat(1), &[])
            .seat_hand(Seat(7), &[])
            .start_at(Seat(6), Phase::Play);
        if reb_has_slash {
            b = b.seat_hand(
                Seat(6),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Jink),
                ],
            );
        } else {
            b = b.seat_hand(Seat(6), &[CardSpec::kind(CardKind::Jink)]);
        }
        sample_world(b.build().state(), Seat(6), 325)
    };

    // Baseline 4p endgame: Lord(4 HP) + Loyalist(3 HP) vs lone Rebel(3 HP) + Renegade(3 HP).
    let base = eval.evaluate(&build(4, 3, 3, true)).rebel;
    let damage_ren = eval.evaluate(&build(4, 3, 2, true)).rebel;
    let slash_loyalist = eval.evaluate(&build(4, 2, 3, false)).rebel;
    let slash_lord = eval.evaluate(&build(3, 3, 3, false)).rebel;
    let slash_ren = eval.evaluate(&build(4, 3, 2, false)).rebel;

    assert!(
        damage_ren < base,
        "Damaging cooperative Renegade while behind LordTeam must strictly reduce Rebel utility: base={base}, damage_ren={damage_ren}"
    );
    assert!(
        slash_lord > slash_loyalist && slash_loyalist > base && base > slash_ren,
        "Priority order for lone Rebel must be Slash Lord > Slash Loyalist > Pass > Slash Renegade: lord={slash_lord}, loy={slash_loyalist}, base={base}, ren={slash_ren}"
    );

    // Direct `aggregate_faction_values` check (zero sampling noise): stealing 1 card (~0.8 strength)
    // from Renegade (`Tuxi` [Loyalist, Renegade] vs [Loyalist]) must strictly decrease `rebel`,
    // and `EvalWeights::rebel_renegade_counter_weight` must control the effect cleanly.
    let mut roles = [Role::Rebel; 8];
    roles[0] = Role::Lord;
    roles[1] = Role::Loyalist;
    roles[2] = Role::Loyalist;
    roles[7] = Role::Renegade;
    let alive = [true, true, false, false, false, false, true, true];
    let make_input = |ren_str: f32| BoardFactionInput {
        roles,
        alive,
        strengths: [7.0, 6.0, 0.0, 0.0, 0.0, 0.0, 6.0, ren_str],
        lord_hp: 4,
        lord_hand_len: 2,
        renegade_sustain: 4.0,
        renegade_early_exposure: 0.0,
    };
    let w_default = EvalWeights::default();
    let v_keep_ren = aggregate_faction_values(&make_input(6.0), &w_default).rebel;
    let v_steal_ren = aggregate_faction_values(&make_input(5.2), &w_default).rebel;
    assert!(
        v_steal_ren < v_keep_ren,
        "Stripping 1 card from Renegade in 4p endgame must strictly lower FactionValues.rebel: keep={v_keep_ren}, steal={v_steal_ren}"
    );

    let w_zero = EvalWeights {
        rebel_renegade_counter_weight: 0.0,
        ..EvalWeights::default()
    };
    let v_zero_keep = aggregate_faction_values(&make_input(6.0), &w_zero).rebel;
    let v_zero_steal = aggregate_faction_values(&make_input(5.2), &w_zero).rebel;
    assert!(
        (v_zero_keep - v_zero_steal).abs() < 1e-6 && v_keep_ren > v_zero_keep,
        "Custom rebel_renegade_counter_weight=0 must disable counterbalancing cleanly: keep={v_keep_ren}, zero_keep={v_zero_keep}, zero_steal={v_zero_steal}"
    );
}

#[test]
fn rebel_value_stays_continuous_across_loyalist_elimination_and_preserves_lord_kill_lines() {
    let eval = StaticEvaluator::default();

    // 1. Eliminating the last 1-HP Loyalist while Renegade is healthy must strictly improve
    //    Rebel utility (zero discontinuity cliff as loyalist_str -> 0).
    let build_loy_kill = |loy_alive: bool| {
        let mut b = ScenarioBuilder::new(70_326)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(6), sgs_core::GeneralId(3))
            .seat_general(Seat(7), sgs_core::GeneralId(20))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), 4, 5)
            .seat_hp(Seat(1), 1, 4)
            .seat_hp(Seat(6), 3, 4)
            .seat_hp(Seat(7), 4, 4)
            .seat_hand(Seat(1), &[])
            .seat_hand(
                Seat(7),
                &[
                    CardSpec::kind(CardKind::Jink),
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Peach),
                ],
            )
            .start_at(Seat(6), Phase::Play);
        if !loy_alive {
            b = b.seat_dead(Seat(1));
        }
        sample_world(b.build().state(), Seat(6), 326)
    };
    let v_before_kill = eval.evaluate(&build_loy_kill(true)).rebel;
    let v_after_kill = eval.evaluate(&build_loy_kill(false)).rebel;
    assert!(
        v_after_kill > v_before_kill,
        "Killing the last 1-HP Loyalist while Renegade is healthy must strictly increase Rebel utility without a discontinuity cliff: before={v_before_kill}, after={v_after_kill}"
    );

    let build_endgame = |seed: u64, loy_hp: Option<i8>, lord_hp: i8, reb_hp: i8, ren_hp: i8| {
        let mut b = ScenarioBuilder::new(seed)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), Role::Loyalist)
            .seat_role(Seat(6), Role::Rebel)
            .seat_role(Seat(7), Role::Renegade)
            .seat_general(Seat(0), sgs_core::GeneralId(17))
            .seat_general(Seat(1), sgs_core::GeneralId(11))
            .seat_general(Seat(6), sgs_core::GeneralId(3))
            .seat_general(Seat(7), sgs_core::GeneralId(20))
            .seat_dead(Seat(2))
            .seat_dead(Seat(3))
            .seat_dead(Seat(4))
            .seat_dead(Seat(5))
            .seat_hp(Seat(0), lord_hp, 5)
            .seat_hp(Seat(6), reb_hp, 4)
            .seat_hp(Seat(7), ren_hp, 4)
            .start_at(Seat(6), Phase::Play);
        if let Some(hp) = loy_hp {
            b = b.seat_hp(Seat(1), hp, 4);
        } else {
            b = b.seat_dead(Seat(1));
        }
        sample_world(b.build().state(), Seat(6), seed)
    };

    // 2. When Lord is at 1 HP (near death), Renegade counterbalancing bonus must vanish so
    //    Rebel focuses purely on killing Lord without distorting lethal lines.
    let v_crit_ren4 = eval
        .evaluate(&build_endgame(70_327, Some(4), 1, 3, 4))
        .rebel;
    let v_crit_ren1 = eval
        .evaluate(&build_endgame(70_327, Some(4), 1, 3, 1))
        .rebel;
    assert!(
        (v_crit_ren4 - v_crit_ren1).abs() < 1e-6,
        "At Lord 1 HP, Renegade counterbalancing must vanish so lethal Lord lines are undistorted: ren4={v_crit_ren4}, ren1={v_crit_ren1}"
    );

    // 3. When Rebels are even or ahead in raw board strength (e.g. healthy Rebel vs equal Lord
    //    with no Loyalists), Renegade counterbalancing must vanish cleanly (zero distortion).
    let v_ahead_ren4 = eval.evaluate(&build_endgame(70_328, None, 3, 4, 4)).rebel;
    let v_ahead_ren2 = eval.evaluate(&build_endgame(70_328, None, 3, 4, 2)).rebel;
    assert!(
        (v_ahead_ren4 - v_ahead_ren2).abs() < 1e-6,
        "When Rebel outweighs LordTeam, Renegade counterbalancing must vanish: ren4={v_ahead_ren4}, ren2={v_ahead_ren2}"
    );

    // 4. In 3p 1v1v1 (0 Loyalists alive), even if Lord outweighs Rebel, Renegade is in Phase B
    //    (a free-for-all rival), so counterbalancing must vanish to avoid 3p stall loops.
    let v_3p_ren4 = eval.evaluate(&build_endgame(70_329, None, 5, 2, 4)).rebel;
    let v_3p_ren2 = eval.evaluate(&build_endgame(70_329, None, 5, 2, 2)).rebel;
    assert!(
        (v_3p_ren4 - v_3p_ren2).abs() < 1e-6,
        "In 3p 1v1v1 (0 Loyalists alive), Renegade counterbalancing must vanish: ren4={v_3p_ren4}, ren2={v_3p_ren2}"
    );
}
