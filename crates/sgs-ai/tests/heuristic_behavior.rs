use sgs_ai::{AiEngineMode, AiPreset, AiSeat, SearchBudget};
use sgs_core::{
    Action, CardKind, CardSpec, EquipSlot, GeneralId, MatchConfig, MatchStatus, NoopSink, Phase,
    PromptKind, Role, ScenarioBuilder, Seat, SeatDeterminizer, SkillId, StepOutcome, Suit,
    ViewerScope, ZoneCardPick, apply_action, card_def, project_view, step_until_decision,
    validate_action,
};

fn assert_legal_heuristic_action(
    state: &sgs_core::GameState,
    prompt: &sgs_core::Prompt,
    seed: u64,
) -> Action {
    let view = project_view(state, ViewerScope::Seat(prompt.seat));
    let determinizer = SeatDeterminizer::from_state(state, prompt.seat);
    let mut ai =
        AiSeat::new(prompt.seat, AiPreset::Standard).with_engine_mode(AiEngineMode::HeuristicOnly);
    let action = ai.decide(
        &view,
        Some(determinizer),
        SearchBudget::default_for_preset(AiPreset::Standard),
        seed,
    );
    validate_action(state, prompt, &action).unwrap_or_else(|err| {
        panic!(
            "Heuristic AI produced illegal action {action:?} for {:?} ({:?}): {err:?}",
            prompt.seat, prompt.kind
        )
    });
    action
}

#[test]
fn draft_prefers_role_appropriate_generals_and_is_deterministic() {
    // Lord should prefer Jie Sun Quan (17) over weaker non-Lord candidates even when not at index 0
    let lord_candidates = [
        GeneralId(10), // Jie Zhang Fei
        GeneralId(25), // Taishi Ci
        GeneralId(17), // Jie Sun Quan (top Lord general)
        GeneralId(7),  // Zhang He
        GeneralId(12), // Jie Ma Chao
    ];
    let lord_ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let pick1 = lord_ai.choose_draft(Role::Lord, &lord_candidates, None, 42);
    let pick2 = lord_ai.choose_draft(Role::Lord, &lord_candidates, None, 42);
    assert_eq!(pick1, pick2);
    assert_eq!(pick1, GeneralId(17));

    // Among 8-player Lord generals, defensive multi-target Lord `jie_caocao` (0) ranks above
    // single-target `jie_sunquan` (17) and `jie_liubei` (8).
    let base_caocao = sgs_ai::draft_general_base_score(Seat::LORD, Role::Lord, GeneralId(0), None);
    let base_sunquan =
        sgs_ai::draft_general_base_score(Seat::LORD, Role::Lord, GeneralId(17), None);
    let base_liubei = sgs_ai::draft_general_base_score(Seat::LORD, Role::Lord, GeneralId(8), None);
    assert!(
        base_caocao > base_sunquan && base_sunquan > base_liubei,
        "Expected 8-player Lord draft ordering jie_caocao > jie_sunquan > jie_liubei, got ({base_caocao}, {base_sunquan}, {base_liubei})"
    );

    // Through full PlayerView DraftLord prompt
    let mut state = sgs_core::GameState::new_match(MatchConfig::standard_eight_player(), 12345);
    let mut sink = NoopSink;
    let prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected DraftLord, got {other:?}"),
    };
    let action = assert_legal_heuristic_action(&state, &prompt, 77);
    assert!(matches!(action, Action::PickGeneral { .. }));
    apply_action(&mut state, action, &mut sink).expect("apply DraftLord");

    // DraftOther prompt for Seat(1)
    let p1 = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected DraftOther, got {other:?}"),
    };
    assert!(matches!(p1.kind, PromptKind::DraftOther { .. }));
    let a1 = assert_legal_heuristic_action(&state, &p1, 78);
    assert!(matches!(a1, Action::PickGeneral { .. }));
}

#[test]
fn dying_ai_always_saves_self_and_loyalist_saves_lord_while_rebel_refuses() {
    // 1. Dying seat with Alcohol & Peach saves self (preferring Alcohol!)
    let mut self_save = ScenarioBuilder::new(7001)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = self_save.state().zones.hand(Seat(0))[0];
    self_save.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    self_save.act(Seat(1), Action::Pass); // take slash -> dying
    let dying_prompt = self_save.pass_until(|p| p.seat == Seat(1));
    assert!(matches!(
        dying_prompt.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    let action = assert_legal_heuristic_action(self_save.state(), &dying_prompt, 1);
    match action {
        Action::SubmitResponse { cards, .. } => {
            assert_eq!(cards.len(), 1);
            assert!(matches!(
                card_def(cards[0]).kind,
                CardKind::Alcohol | CardKind::Peach
            ));
        }
        other => panic!("dying seat must save self with Alcohol/Peach, got {other:?}"),
    }

    // 2. Loyalist saves dying Lord; Rebel passes on dying Lord
    let mut lord_dying = ScenarioBuilder::new(7002)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_hp(Seat(0), 1, 5)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let slash = lord_dying.state().zones.hand(Seat(1))[0];
    lord_dying.act(
        Seat(1),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    lord_dying.act(Seat(0), Action::Pass); // take slash -> dying

    // Dying asks starting from active_turn_seat (Seat(1)): Rebel Seat(1) is asked first -> MUST NOT save Lord!
    let rebel_prompt = lord_dying.expect_prompt(Seat(1));
    let rebel_action = assert_legal_heuristic_action(lord_dying.state(), &rebel_prompt, 2);
    assert_eq!(rebel_action, Action::Pass, "Rebel must not heal dying Lord");
    lord_dying.apply(rebel_action).unwrap();

    // Loyalist Seat(2) is asked next -> MUST save Lord with Peach!
    let loyalist_prompt = lord_dying.expect_prompt(Seat(2));
    let loyalist_action = assert_legal_heuristic_action(lord_dying.state(), &loyalist_prompt, 3);
    assert!(
        matches!(loyalist_action, Action::SubmitResponse { .. }),
        "Loyalist must save dying Lord with Peach, got {loyalist_action:?}"
    );
}

#[test]
fn respond_card_handles_yijue_hand_ban_legally_without_validation_error() {
    // Guan Yu uses Yijue on Seat(1) who shows a Black card -> Seat(1)'s hand cards are banned until TurnEnd.
    // Then Guan Yu slashes Seat(1) who holds a Jink in hand -> AI MUST return Pass (legal!), not SubmitResponse!
    let mut runner = ScenarioBuilder::new(7003)
        .seat_general(Seat(0), GeneralId(9)) // Jie Guan Yu
        .enable_all_general_skills()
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
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let cost = runner.state().zones.hand(Seat(0))[1];
    let slash = runner.state().zones.hand(Seat(0))[0];
    let black_card = runner.state().zones.hand(Seat(1))[0];
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Yijue,
            cards: vec![cost],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![black_card],
        },
    );
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let respond_prompt = runner.expect_prompt(Seat(1));
    assert!(matches!(
        respond_prompt.kind,
        PromptKind::RespondCard { .. }
    ));
    let action = assert_legal_heuristic_action(runner.state(), &respond_prompt, 9);
    assert_eq!(action, Action::Pass);
}

#[test]
fn discard_phase_preserves_peach_jink_nullification_over_junk() {
    let mut runner = ScenarioBuilder::new(7004)
        .seat_hp(Seat(0), 3, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Nullification),
                CardSpec::kind(CardKind::Lightning),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(0), Phase::Discard)
        .build();

    let prompt = runner.expect_prompt(Seat(0));
    let action = assert_legal_heuristic_action(runner.state(), &prompt, 10);
    let discarded = match action {
        Action::ConfirmCards { cards } => cards,
        other => panic!("expected ConfirmCards in DiscardPhase, got {other:?}"),
    };
    assert_eq!(discarded.len(), 2);
    for cid in discarded {
        let kind = card_def(cid).kind;
        assert!(
            !matches!(
                kind,
                CardKind::Peach | CardKind::Jink | CardKind::Nullification
            ),
            "DiscardPhase should preserve Peach/Jink/Nullification, but discarded {kind:?}"
        );
    }
}

#[test]
fn play_phase_equips_plays_ex_nihilo_heals_and_attacks_hostile_targets() {
    // 1. ExNihilo + Equipment + Peach priority
    let mut eco = ScenarioBuilder::new(7005)
        .seat_hp(Seat(0), 3, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::EightDiagram),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = eco.expect_prompt(Seat(0));
    let action = assert_legal_heuristic_action(eco.state(), &prompt, 11);
    match action {
        Action::UseCard { cards, .. } => {
            let kind = card_def(cards[0]).kind;
            assert!(
                matches!(kind, CardKind::ExNihilo | CardKind::EightDiagram),
                "expected ExNihilo or EightDiagram first, got {kind:?}"
            );
        }
        other => panic!("expected UseCard in PlayPhase, got {other:?}"),
    }

    // 2. Rebel at Seat(1) slashes Lord Seat(0) rather than unknown Seat(2)
    let mut rebel = ScenarioBuilder::new(7006)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let prompt = rebel.expect_prompt(Seat(1));
    let action = assert_legal_heuristic_action(rebel.state(), &prompt, 12);
    match action {
        Action::UseCard { targets, .. } => {
            assert_eq!(targets, vec![Seat(0)], "Rebel should focus Slash on Lord");
        }
        other => panic!("expected Rebel to Slash Lord, got {other:?}"),
    }

    // 3. Loyalist at Seat(1) must NOT Slash Lord Seat(0), should target Seat(2) instead
    let mut loyalist = ScenarioBuilder::new(7007)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let prompt = loyalist.expect_prompt(Seat(1));
    let action = assert_legal_heuristic_action(loyalist.state(), &prompt, 13);
    match action {
        Action::UseCard { targets, .. } => {
            assert_eq!(targets, vec![Seat(2)], "Loyalist must not Slash Lord");
        }
        other => panic!("expected Loyalist to Slash Seat(2), got {other:?}"),
    }

    // 4. IronChain with no elemental cards should Recast (or chain enemies) rather than EndPlayPhase
    let mut chain = ScenarioBuilder::new(7008)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::IronChain)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = chain.expect_prompt(Seat(0));
    let action = assert_legal_heuristic_action(chain.state(), &prompt, 14);
    assert!(
        matches!(action, Action::UseCard { recast: true, .. }),
        "IronChain without elemental synergy should Recast, got {action:?}"
    );
}

#[test]
fn choose_zone_guanxing_distribute_targets_triggers_and_options_produce_non_degenerate_legal_actions()
 {
    // 1. ChooseZoneCard: strip enemy armor over wounded SilverLion, or pick equip/hand legally
    let mut cz = ScenarioBuilder::new(7010)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Snatch)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let sn = cz.state().zones.hand(Seat(1))[0];
    cz.act(
        Seat(1),
        Action::UseCard {
            cards: vec![sn],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let cz_p = cz.pass_until(|p| matches!(p.kind, PromptKind::ChooseZoneCard { .. }));
    let cz_act = assert_legal_heuristic_action(cz.state(), &cz_p, 20);
    assert_eq!(
        cz_act,
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor
            }
        }
    );

    // 2. GuanxingArrange: puts Heart on top when Indulgence is in judge zone
    let mut gx = ScenarioBuilder::new(7011)
        .seat_general(Seat(0), GeneralId(13)) // Zhuge Liang
        .enable_all_general_skills()
        .seat_judge(
            Seat(0),
            CardSpec::kind(CardKind::Indulgence),
            Some(CardKind::Indulgence),
        )
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            CardSpec::kind(CardKind::Lightning),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();
    let gx_trig = gx.expect_prompt(Seat(0));
    let trig_act = assert_legal_heuristic_action(gx.state(), &gx_trig, 21);
    assert_eq!(
        trig_act,
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing
        }
    );
    gx.apply(trig_act).unwrap();
    let gx_arr = gx.expect_prompt(Seat(0));
    let gx_act = assert_legal_heuristic_action(gx.state(), &gx_arr, 22);
    match gx_act {
        Action::SubmitGuanxing { ref top, .. } => {
            assert!(!top.is_empty(), "Guanxing should place Heart card on top");
            assert_eq!(card_def(top[0]).suit, Suit::Heart);
        }
        other => panic!("expected SubmitGuanxing, got {other:?}"),
    }

    // 3. DistributeCards (Yiji): Loyalist Guo Jia gives cards to Lord!
    let mut yiji = ScenarioBuilder::new(7012)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_general(Seat(1), GeneralId(2)) // Jie Guo Jia
        .enable_all_general_skills()
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(2), Phase::Play)
        .build();
    let sl = yiji.state().zones.hand(Seat(2))[0];
    yiji.act(
        Seat(2),
        Action::UseCard {
            cards: vec![sl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    yiji.act(Seat(1), Action::Pass);
    let yiji_trig = yiji.expect_prompt(Seat(1));
    let yiji_t_act = assert_legal_heuristic_action(yiji.state(), &yiji_trig, 23);
    assert_eq!(
        yiji_t_act,
        Action::TriggerSkill {
            skill_id: SkillId::Yiji
        }
    );
    yiji.apply(yiji_t_act).unwrap();
    let dist_p = yiji.expect_prompt(Seat(1));
    let dist_act = assert_legal_heuristic_action(yiji.state(), &dist_p, 24);
    match dist_act {
        Action::SubmitDistribution { ref assignments } => {
            assert!(!assignments.is_empty(), "Loyalist Yiji should feed Lord");
            assert!(assignments.iter().all(|a| a.target == Seat(0)));
        }
        other => panic!("expected SubmitDistribution, got {other:?}"),
    }

    // 4. SelectTargets (Tuxi): Rebel targets Lord
    let mut tuxi = ScenarioBuilder::new(7013)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GeneralId(3)) // Jie Zhang Liao
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Draw)
        .build();
    let tx_trig = tuxi.expect_prompt(Seat(1));
    let tx_t_act = assert_legal_heuristic_action(tuxi.state(), &tx_trig, 25);
    assert_eq!(
        tx_t_act,
        Action::TriggerSkill {
            skill_id: SkillId::Tuxi
        }
    );
    tuxi.apply(tx_t_act).unwrap();
    let tx_tgt = tuxi.expect_prompt(Seat(1));
    let tx_act = assert_legal_heuristic_action(tuxi.state(), &tx_tgt, 26);
    match tx_act {
        Action::ConfirmTargets { ref targets } => {
            assert!(targets.contains(&Seat(0)), "Rebel Tuxi should target Lord");
        }
        other => panic!("expected ConfirmTargets, got {other:?}"),
    }

    // 5. ChooseOption (FanjianChoice at 1 HP must choose option 0 instead of suiciding via LoseHp!)
    let mut fj = ScenarioBuilder::new(7014)
        .seat_general(Seat(0), GeneralId(20)) // Jie Zhou Yu
        .enable_all_general_skills()
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fjc = fj.state().zones.hand(Seat(0))[0];
    fj.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Fanjian,
            cards: vec![fjc],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    let fj_opt = fj.expect_prompt(Seat(1));
    assert!(matches!(fj_opt.kind, PromptKind::ChooseOption { .. }));
    let fj_act = assert_legal_heuristic_action(fj.state(), &fj_opt, 27);
    assert_eq!(
        fj_act,
        Action::SelectOption { option_index: 0 },
        "1-HP target of Fanjian must choose show+discard rather than LoseHp suicide"
    );

    // Ensure status check compiles and tests stay clean
    assert_eq!(fj.state().status, MatchStatus::Playing);
}

#[test]
fn respond_card_nullifies_enemy_ex_nihilo_and_protects_self_and_huatuo_jijiu_saves_outside_turn() {
    // 1. Loyalist nullifies Rebel's ExNihilo
    let mut nul = ScenarioBuilder::new(7020)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let ex = nul.state().zones.hand(Seat(1))[0];
    nul.act(
        Seat(1),
        Action::UseCard {
            cards: vec![ex],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let nul_p = nul.pass_until(|p| p.seat == Seat(2));
    assert!(matches!(
        nul_p.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(_),
            ..
        }
    ));
    let nul_act = assert_legal_heuristic_action(nul.state(), &nul_p, 30);
    assert!(
        matches!(nul_act, Action::SubmitResponse { .. }),
        "Loyalist should nullify hostile ExNihilo, got {nul_act:?}"
    );

    // 2. Hua Tuo uses Jijiu (Red card -> Peach) outside own turn to save self when dying!
    let mut ht = ScenarioBuilder::new(7021)
        .seat_general(Seat(1), GeneralId(26)) // Hua Tuo
        .enable_all_general_skills()
        .seat_hp(Seat(1), 1, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Heart)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl = ht.state().zones.hand(Seat(0))[0];
    ht.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    ht.act(Seat(1), Action::Pass); // take slash -> dying
    let dying_p = ht.pass_until(|p| p.seat == Seat(1));
    let ht_act = assert_legal_heuristic_action(ht.state(), &dying_p, 31);
    assert!(
        matches!(
            ht_act,
            Action::SubmitResponse {
                skill_id: Some(SkillId::Jijiu),
                as_card: Some(CardKind::Peach),
                ..
            }
        ),
        "Hua Tuo must use Jijiu to save self when dying outside own turn, got {ht_act:?}"
    );

    // 3. All 3 AiPreset variants produce legal actions
    for preset in [AiPreset::Fast, AiPreset::Standard, AiPreset::Master] {
        let view = project_view(ht.state(), ViewerScope::Seat(dying_p.seat));
        let determinizer = SeatDeterminizer::from_state(ht.state(), dying_p.seat);
        let mut ai =
            AiSeat::new(dying_p.seat, preset).with_engine_mode(AiEngineMode::HeuristicOnly);
        let act = ai.decide(
            &view,
            Some(determinizer),
            SearchBudget::default_for_preset(preset),
            99,
        );
        assert!(validate_action(ht.state(), &dying_p, &act).is_ok());
    }
}

#[test]
fn hujia_and_reactive_jijiang_respect_hostility_via_respond_reason() {
    // 1. Rebel Wei general asked by Lord Cao Cao's Hujia MUST Pass (never donate Jink to enemy Lord!)
    let mut hujia_rebel = ScenarioBuilder::new(7030)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // Lord Cao Cao (Hujia)
        .seat_general(Seat(1), GeneralId(1)) // Wei Rebel
        .seat_general(Seat(2), GeneralId(18)) // Wu attacker
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .seat_hand(
            Seat(2),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_equip(Seat(2), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_equip(
            Seat(2),
            CardSpec::with_suit(CardKind::QinggangSword, Suit::Spade),
        )
        .start_at(Seat(2), Phase::Play)
        .build();
    let atk_slash = hujia_rebel.state().zones.hand(Seat(2))[0];
    hujia_rebel.act(
        Seat(2),
        Action::UseCard {
            cards: vec![atk_slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    hujia_rebel.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Hujia,
        },
    );
    let p_rebel = hujia_rebel.expect_prompt(Seat(1));
    let act_rebel = assert_legal_heuristic_action(hujia_rebel.state(), &p_rebel, 41);
    assert_eq!(
        act_rebel,
        Action::Pass,
        "Rebel Wei general must NEVER donate Jink to enemy Lord via Hujia"
    );

    // 2. Loyalist Wei general asked by Lord Cao Cao's Hujia DOES donate Jink
    let mut hujia_loyal = ScenarioBuilder::new(7031)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // Lord Cao Cao (Hujia)
        .seat_general(Seat(1), GeneralId(1)) // Wei Loyalist
        .seat_general(Seat(2), GeneralId(18)) // Wu attacker
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .seat_hand(
            Seat(2),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_equip(Seat(2), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_equip(
            Seat(2),
            CardSpec::with_suit(CardKind::QinggangSword, Suit::Spade),
        )
        .start_at(Seat(2), Phase::Play)
        .build();
    let atk_slash2 = hujia_loyal.state().zones.hand(Seat(2))[0];
    hujia_loyal.act(
        Seat(2),
        Action::UseCard {
            cards: vec![atk_slash2],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    hujia_loyal.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Hujia,
        },
    );
    let p_loyal = hujia_loyal.expect_prompt(Seat(1));
    let act_loyal = assert_legal_heuristic_action(hujia_loyal.state(), &p_loyal, 42);
    assert!(
        matches!(act_loyal, Action::SubmitResponse { .. }),
        "Loyalist Wei general should donate Jink to Lord via Hujia, got {act_loyal:?}"
    );

    // 3. Rebel Shu general asked by reactive Jijiang during enemy Duel outside Lord's turn MUST Pass
    let mut jj_rebel = ScenarioBuilder::new(7032)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(0), GeneralId(8)) // Lord Liu Bei (Jijiang)
        .seat_general(Seat(1), GeneralId(9)) // Shu Rebel
        .seat_general(Seat(2), GeneralId(18)) // Wu Duel user
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(Seat(2), &[CardSpec::with_suit(CardKind::Duel, Suit::Spade)])
        .start_at(Seat(2), Phase::Play)
        .build();
    let duel_card = jj_rebel.state().zones.hand(Seat(2))[0];
    jj_rebel.act(
        Seat(2),
        Action::UseCard {
            cards: vec![duel_card],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = jj_rebel.pass_until(|p| {
        p.seat == Seat(0) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    jj_rebel.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Jijiang,
        },
    );
    let p_jj_rebel = jj_rebel.expect_prompt(Seat(1));
    let act_jj_rebel = assert_legal_heuristic_action(jj_rebel.state(), &p_jj_rebel, 43);
    assert_eq!(
        act_jj_rebel,
        Action::Pass,
        "Rebel Shu general must NEVER donate Slash to enemy Lord via reactive Jijiang"
    );
}

#[test]
fn respond_card_under_hand_ban_uses_red_equipment_jijiu_instead_of_banned_hand() {
    let mut ht = ScenarioBuilder::new(7033)
        .seat_general(Seat(0), GeneralId(18))
        .seat_general(Seat(1), GeneralId(26)) // Hua Tuo (Jijiu)
        .seat_hp(Seat(1), 1, 3)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
        )
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl = ht.state().zones.hand(Seat(0))[0];
    let chitu = ht
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .unwrap();
    ht.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    ht.act(Seat(1), Action::Pass); // take Slash -> Dying
    let dying_p = ht.pass_until(|p| p.seat == Seat(1));
    // Apply Hand Ban (keeping skills unsealed): physical Peach is banned, Red Equip Chitu via Jijiu is legal!
    ht.state_mut().players[1].hand_cards_banned_until_turn_end = true;
    let act = assert_legal_heuristic_action(ht.state(), &dying_p, 44);
    assert_eq!(
        act,
        Action::SubmitResponse {
            cards: vec![chitu],
            as_card: Some(CardKind::Peach),
            skill_id: Some(SkillId::Jijiu),
        }
    );
}

#[test]
fn qixi_ai_considers_black_equipment_cards_and_honors_hint_targets() {
    // Rebel Gan Ning at Seat(1) with NO hand cards and a Black Weapon (Spear Spade) equipped.
    // Lord Seat(0) has hand cards; Seat(2) is Jia Xu (Weimu).
    // AI MUST use Qixi with the Black Equipment card against Lord Seat(0)!
    let mut qx = ScenarioBuilder::new(7040)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(18)) // Jie Ganning (Qixi)
        .seat_general(Seat(2), GeneralId(31)) // Jia Xu (Weimu)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(1), &[])
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Spear, Suit::Spade))
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let prompt = qx.expect_prompt(Seat(1));
    let spear_id = qx
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Weapon)
        .expect("Spear equipped");
    let action = assert_legal_heuristic_action(qx.state(), &prompt, 11);
    assert_eq!(
        action,
        Action::UseCard {
            cards: vec![spear_id],
            targets: vec![Seat(0)],
            as_card: Some(CardKind::Dismantlement),
            recast: false,
            skill_id: Some(SkillId::Qixi),
        },
        "Qixi AI must consider Black Equipment Zone cards from UsableSkillHint::eligible_cards"
    );
}

#[test]
fn lianhuan_ai_supports_both_cast_and_recast_from_hint() {
    // Part A: Pang Tong (Rebel at Seat(1)) holds a Club Jink? No, Club Slash + FireAttack (elemental damage!)
    // Use Club Alcohol + FireAttack (no physical Slash target issue, FireAttack is elemental and we want to cast Lianhuan first?
    // Even cleaner: hold FireSlash (unplayable because Slash quota already used? No, hold FireAttack and targets have 0 hand so FireAttack isn't playable yet, OR hold FireSlash with no enemy in range 1 while Lord Seat(0) & Seat(2) are unchained? Wait: Seat(0) IS in range 1 of Seat(1)!).
    // Even simpler: Pang Tong at Seat(3) (Rebel) holding FireSlash (Diamond, out of range of Lord Seat(0) and Loyalists?) + Club Slash (out of range of Lord Seat(0) if unarmed, wait Seat(2) and Seat(4) are in range 1).
    // Let's set slash_used_in_play = 1 so FireSlash is in hand (has_elemental_damage = true) but NOT playable itself, and Club Jink? No, Club Slash is not playable either, ONLY Lianhuan is usable!
    let mut lh_cast = ScenarioBuilder::new(7041)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(16)) // Pang Tong (Lianhuan)
        .seat_general(Seat(2), GeneralId(31)) // Jia Xu (Weimu - excluded from Black IronChain!)
        .seat_general(Seat(3), GeneralId(8))
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::FireSlash, Suit::Heart),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = lh_cast.expect_prompt(Seat(1));
    // Exhaust Slash quota so FireSlash stays in hand (elemental damage) while Lianhuan is the play!
    lh_cast.state_mut().players[1].slash_used_in_play = 1;
    // Also chain Seat(0) already? No, leave Seat(0) & Seat(3) unchained; make Seat(3) known Loyalist?
    // Or make Seat(0) (Lord, hostility=145) & Seat(3) (hostile) — wait, Rebel has hostility > 0 ONLY for Lord when others are hidden!
    // Make Pang Tong be Lord (Seat(0)) with 2 dead Loyalists so ALL alive non-Lord seats are known Rebel/Renegade (hostility >= 40)!
    let mut lh_lord = ScenarioBuilder::new(7042)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_dead(Seat(1))
        .seat_dead(Seat(2))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_general(Seat(0), GeneralId(16)) // Lord Pang Tong (Lianhuan)
        .seat_general(Seat(3), GeneralId(8)) // Alive Rebel #1
        .seat_general(Seat(4), GeneralId(9)) // Alive Rebel #2
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::FireSlash, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lh_lord.expect_prompt(Seat(0));
    lh_lord.state_mut().players[0].slash_used_in_play = 1;
    let prompt_cast = sgs_core::current_prompt(lh_lord.state()).unwrap();
    let club_card = lh_lord.state().zones.hand(Seat(0))[0];
    let action_cast = assert_legal_heuristic_action(lh_lord.state(), &prompt_cast, 21);
    assert_eq!(
        action_cast,
        Action::UseCard {
            cards: vec![club_card],
            targets: vec![Seat(3), Seat(4)],
            as_card: Some(CardKind::IronChain),
            recast: false,
            skill_id: Some(SkillId::Lianhuan),
        },
        "Lianhuan AI must cast IronChain on 2 hostile unchained targets when holding elemental damage"
    );

    // Part B: Without elemental damage and no chained ally, Pang Tong recasts Club card via Lianhuan!
    let mut lh_recast = ScenarioBuilder::new(7043)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GeneralId(16)) // Pang Tong (Lianhuan)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lh_recast.expect_prompt(Seat(0));
    lh_recast.state_mut().players[0].slash_used_in_play = 1;
    let prompt_recast = sgs_core::current_prompt(lh_recast.state()).unwrap();
    let club_recast = lh_recast.state().zones.hand(Seat(0))[0];
    let action_recast = assert_legal_heuristic_action(lh_recast.state(), &prompt_recast, 22);
    assert_eq!(
        action_recast,
        Action::UseCard {
            cards: vec![club_recast],
            targets: vec![],
            as_card: Some(CardKind::IronChain),
            recast: true,
            skill_id: Some(SkillId::Lianhuan),
        },
        "Lianhuan AI must recast Club card when cast is not advantageous"
    );
}

#[test]
fn play_phase_ai_uses_server_range_bypass_and_hand_ban_options() {
    // 1. Taishici (Rebel at Seat(4)) with Tianyi::Won + Spear hits out-of-range Lord Seat(0)!
    let mut sp = ScenarioBuilder::new(7044)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(4), Role::Rebel)
        .seat_general(Seat(4), GeneralId(25)) // Taishici
        .seat_hp(Seat(4), 1, 4) // over hand limit (2 > 1) so AI spends 2 Jinks via Spear
        .enable_all_general_skills()
        .seat_equip(Seat(4), CardSpec::with_suit(CardKind::Spear, Suit::Spade))
        .seat_hand(
            Seat(4),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            ],
        )
        .start_at(Seat(4), Phase::Play)
        .build();
    let _ = sp.expect_prompt(Seat(4));
    sp.state_mut().players[4].tianyi_state = sgs_core::TianyiState::Won;
    let prompt_sp = sgs_core::current_prompt(sp.state()).unwrap();
    let action_sp = assert_legal_heuristic_action(sp.state(), &prompt_sp, 31);
    match action_sp {
        Action::UseCard {
            targets,
            skill_id: Some(SkillId::Spear),
            ..
        } => {
            assert!(
                targets.contains(&Seat(0)),
                "Spear AI under Tianyi::Won must target out-of-range Lord Seat(0), got {targets:?}"
            );
        }
        other => panic!("expected Spear UseCard targeting Lord Seat(0), got {other:?}"),
    }

    // 2. Daqiao (Loyalist at Seat(1)) under Hand Ban with Diamond Hand card & Lord has Indulgence
    //    MUST pick Guose option 1 (discard Indulgence), NOT option 0 (banned by Hand Ban)!
    let mut gs = ScenarioBuilder::new(7045)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_general(Seat(1), GeneralId(21)) // Jie Daqiao
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .seat_judge(
            Seat(0),
            CardSpec::with_suit(CardKind::Indulgence, Suit::Heart),
            Some(CardKind::Indulgence),
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = gs.expect_prompt(Seat(1));
    gs.state_mut().players[1].hand_cards_banned_until_turn_end = true;
    let prompt_gs = sgs_core::current_prompt(gs.state()).unwrap();
    let d_card = gs.state().zones.hand(Seat(1))[0];
    let action_gs = assert_legal_heuristic_action(gs.state(), &prompt_gs, 32);
    assert_eq!(
        action_gs,
        Action::UseActiveSkill {
            skill_id: SkillId::Guose,
            cards: vec![d_card],
            targets: vec![Seat(0)],
            option: Some(1),
        }
    );
}

#[test]
fn kurou_with_zhaxiang_prefers_preserving_red_slash_and_exposes_alternative_discard() {
    let mut runner = ScenarioBuilder::new(7046)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
        .seat_general(Seat(1), GeneralId(19)) // Rebel Jie Huang Gai (Kurou + Zhaxiang)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 2, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(1));
    let hand = runner.state().zones.hand(Seat(1));
    let red_slash = hand[0];
    let jink = hand[1];
    assert_eq!(sgs_core::card_def(red_slash).kind, CardKind::Slash);
    assert_eq!(sgs_core::card_def(jink).kind, CardKind::Jink);

    let view = sgs_core::project_view(runner.state(), sgs_core::ViewerScope::Seat(Seat(1)));
    let seat = sgs_ai::AiSeat::new(Seat(1), sgs_ai::AiPreset::Standard);
    let cands = seat.top_k_candidates(&view, sgs_ai::SearchBudget::FixedSimulations(64), 46);
    assert!(
        cands.iter().any(|sc| matches!(
            &sc.action,
            Action::UseActiveSkill {
                skill_id: SkillId::Kurou,
                cards,
                ..
            } if cards == &vec![jink]
        )),
        "Kurou root candidates must include discarding Jink to preserve red Slash for Zhaxiang, got: {cands:?}"
    );

    let chosen = assert_legal_heuristic_action(runner.state(), &prompt, 46);
    assert_eq!(
        chosen,
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![jink],
            targets: Vec::new(),
            option: None,
        },
        "Healthy Jie Huang Gai using Kurou must discard Jink rather than throwing away the red Slash buffed by Zhaxiang"
    );
}

#[test]
fn renegade_heuristic_prioritizes_rebels_when_rebels_outnumber_lord_team() {
    // Alive: Lord(0, 3 HP), Loyalist(1, 2 HP), Rebels(2, 3, 4, 5 at 3 HP each), Renegade(7, 4 HP).
    // Dead: Loyalist(6) -> leaves 1 Loyalist vs 4 Rebels; Renegade with Slash & weapon must focus a
    // Rebel rather than slashing the low-HP Loyalist and causing Kingmaking!
    let mut runner = ScenarioBuilder::new(7047)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Loyalist)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), GeneralId(17))
        .seat_general(Seat(1), GeneralId(26)) // Hua Tuo
        .seat_general(Seat(2), GeneralId(10))
        .seat_general(Seat(3), GeneralId(11))
        .seat_general(Seat(4), GeneralId(12))
        .seat_general(Seat(5), GeneralId(18))
        .seat_general(Seat(6), GeneralId(19))
        .seat_general(Seat(7), GeneralId(9))
        .enable_all_general_skills()
        .seat_dead(Seat(6))
        .seat_hp(Seat(0), 3, 5)
        .seat_hp(Seat(1), 2, 3)
        .seat_hp(Seat(2), 3, 4)
        .seat_hp(Seat(3), 3, 4)
        .seat_hp(Seat(4), 3, 4)
        .seat_hp(Seat(5), 3, 4)
        .seat_hp(Seat(7), 4, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(7), CardSpec::kind(CardKind::KylinBow))
        .start_at(Seat(1), Phase::Play)
        .build();

    // Prelude: Loyalist Hua Tuo (Seat 1) heals Lord Seat(0) via Qingnang, exposing Seat(1) as the
    // sole surviving Loyalist -> Seats(2..=5) are deduced as the 4 Rebels!
    let _ = runner.expect_prompt(Seat(1));
    let mut ai = sgs_ai::AiSeat::new(Seat(7), sgs_ai::AiPreset::Standard)
        .with_engine_mode(sgs_ai::AiEngineMode::HeuristicOnly);
    let cost = runner.state().zones.hand(Seat(1))[0];
    runner.act(
        Seat(1),
        Action::UseActiveSkill {
            skill_id: SkillId::Qingnang,
            cards: vec![cost],
            targets: vec![Seat(0)],
            option: None,
        },
    );
    let raw_prelude = runner.take_events();
    for ev in sgs_core::project_events(
        runner.state(),
        sgs_core::ViewerScope::Seat(Seat(7)),
        &raw_prelude,
    ) {
        ai.observe(&ev);
    }
    loop {
        match runner.step() {
            sgs_core::StepOutcome::NeedDecision(p) => {
                let raw = runner.take_events();
                for ev in sgs_core::project_events(
                    runner.state(),
                    sgs_core::ViewerScope::Seat(Seat(7)),
                    &raw,
                ) {
                    ai.observe(&ev);
                }
                if p.seat == Seat(7) && matches!(p.kind, sgs_core::PromptKind::PlayPhase { .. }) {
                    let view = sgs_core::project_view(
                        runner.state(),
                        sgs_core::ViewerScope::Seat(Seat(7)),
                    );
                    let action =
                        ai.decide(&view, None, sgs_ai::SearchBudget::FixedSimulations(64), 47);
                    sgs_core::validate_action(runner.state(), &p, &action)
                        .expect("Renegade action must be legal");
                    match action {
                        Action::UseCard { targets, .. } => {
                            assert!(
                                !targets.contains(&Seat(1)) && !targets.contains(&Seat(0)),
                                "Renegade must attack a Rebel when 4 Rebels dominate 1 Loyalist, not Loyalist Seat(1) or Lord Seat(0); got {targets:?}"
                            );
                        }
                        other => panic!("expected Renegade Slash on a Rebel, got {other:?}"),
                    }
                    break;
                }
                let pass = if matches!(p.kind, sgs_core::PromptKind::PlayPhase { .. }) {
                    Action::EndPlayPhase
                } else {
                    Action::Pass
                };
                runner.act(p.seat, pass);
            }
            sgs_core::StepOutcome::Finished(r) => panic!("unexpected finish: {r:?}"),
        }
    }
}

#[test]
fn renegade_in_3p_endgame_with_healthy_lord_considers_pressuring_lord() {
    let mut runner = ScenarioBuilder::new(7048)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), GeneralId(17))
        .seat_general(Seat(1), GeneralId(11))
        .seat_general(Seat(7), GeneralId(9))
        .enable_all_general_skills()
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 3, 4)
        .seat_hp(Seat(7), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Dismantlement)])
        .start_at(Seat(7), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(7));
    let view = sgs_core::project_view(runner.state(), sgs_core::ViewerScope::Seat(Seat(7)));
    let ai = sgs_ai::AiSeat::new(Seat(7), sgs_ai::AiPreset::Standard);
    let cands = ai.top_k_candidates(&view, sgs_ai::SearchBudget::FixedSimulations(64), 48);
    assert!(
        cands.iter().any(|sc| matches!(
            &sc.action,
            Action::UseCard { targets, .. } if targets.contains(&Seat(0))
        )),
        "In 3p Lord(4HP)+Loyalist+Renegade endgame, Renegade candidates must allow pressuring/stripping healthy Lord, got: {cands:?}"
    );
}

#[test]
fn renegade_attacks_last_loyalist_when_no_rebels_remain_even_when_lord_is_low_hp() {
    // 3p endgame: Lord (1 HP) + last Loyalist (2 HP) + Renegade (3 HP), all 4 Rebels dead.
    // Even though Lord is at 1 HP, zero Rebels remain — the Loyalist MUST be Renegade's primary
    // target, never treated as an ally!
    let mut runner = ScenarioBuilder::new(7049)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), GeneralId(17))
        .seat_general(Seat(1), GeneralId(11))
        .seat_general(Seat(7), GeneralId(9))
        .enable_all_general_skills()
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_hp(Seat(0), 1, 5)
        .seat_hp(Seat(1), 2, 4)
        .seat_hp(Seat(7), 3, 4)
        .seat_equip(Seat(7), CardSpec::kind(CardKind::QinggangSword))
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(7), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(7));
    let action = assert_legal_heuristic_action(runner.state(), &prompt, 49);
    match action {
        Action::UseCard { targets, .. } => {
            assert_eq!(
                targets,
                vec![Seat(1)],
                "With 0 Rebels alive and 1-HP Lord, Renegade must attack the remaining Loyalist Seat(1), got {targets:?}"
            );
        }
        other => panic!(
            "With 0 Rebels alive and 1-HP Lord, Renegade must Slash the last Loyalist Seat(1) rather than passing: got {other:?}"
        ),
    }
}

#[test]
fn root_play_phase_exposes_top_two_targets_for_single_target_tricks_and_slash() {
    // 4-player game: Lord + Loyalist + Rebel + Renegade. Renegade holding Indulgence should
    // expose BOTH the Loyalist and Rebel as Root Top-K candidates so SO-ISMCTS can compare
    // controlling either side rather than being forced onto a single heuristic target.
    let mut runner = ScenarioBuilder::new(7050)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), GeneralId(17))
        .seat_general(Seat(1), GeneralId(11))
        .seat_general(Seat(6), GeneralId(10))
        .seat_general(Seat(7), GeneralId(20))
        .enable_all_general_skills()
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 3, 4)
        .seat_hp(Seat(6), 3, 4)
        .seat_hp(Seat(7), 3, 3)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(6),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Indulgence)])
        .start_at(Seat(7), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(7));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(7)));
    let ai = AiSeat::new(Seat(7), AiPreset::Standard);
    let cands = ai.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 50);
    let targets: Vec<Seat> = cands
        .iter()
        .filter_map(|sc| match &sc.action {
            Action::UseCard { targets, .. } => targets.first().copied(),
            _ => None,
        })
        .collect();
    assert!(
        targets.contains(&Seat(1)) && targets.contains(&Seat(6)),
        "Root Indulgence candidates must expose top-2 hostile targets (both Seat(1) and Seat(6)), got: {targets:?}"
    );
}

#[test]
fn zhiheng_general_plays_ex_nihilo_and_armor_before_zhiheng() {
    // Jie Sun Quan holding ExNihilo + EightDiagram + 4 weak cards should play ExNihilo / Armor
    // before activating Zhiheng rather than discarding/delaying them behind Zhiheng.
    let mut runner = ScenarioBuilder::new(7051)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GeneralId(17)) // jie_sunquan
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::EightDiagram),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Lightning),
                CardSpec::kind(CardKind::Collateral),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let action = assert_legal_heuristic_action(runner.state(), &prompt, 51);
    assert!(
        !matches!(
            action,
            Action::UseActiveSkill {
                skill_id: SkillId::Zhiheng,
                ..
            }
        ),
        "Jie Sun Quan should play ExNihilo/EightDiagram before triggering Zhiheng, got: {action:?}"
    );
}

#[test]
fn yijue_does_not_discard_dismantlement_ahead_of_clearing_lords_indulgence() {
    let mut runner = ScenarioBuilder::new(7052)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(17))
        .seat_general(Seat(1), GeneralId(19))
        .seat_general(Seat(2), GeneralId(9)) // jie_guanyu (Yijue)
        .enable_all_general_skills()
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(2), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(2));
    let action = assert_legal_heuristic_action(runner.state(), &prompt, 52);
    assert!(
        matches!(
            &action,
            Action::UseCard { targets, .. } if targets == &vec![Seat(0)]
        ),
        "Loyalist Jie Guan Yu should use Dismantlement to clear Lord's Indulgence instead of discarding it to Yijue, got: {action:?}"
    );
}

#[test]
fn four_hp_masochism_lord_jinks_instead_of_tanking_down_to_three_hp() {
    // 4-HP Lord Jie Cao Cao (with 1 Jink via Qingguo/Jink) should dodge a Slash instead of
    // tanking down to 3 HP against a full table of Rebels.
    let mut runner = ScenarioBuilder::new(7053)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // jie_caocao (Masochism)
        .seat_general(Seat(1), GeneralId(10))
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(1))[0];
    runner.act(
        Seat(1),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let prompt = runner
        .pass_until(|p| p.seat == Seat(0) && matches!(p.kind, PromptKind::RespondCard { .. }));
    let action = assert_legal_heuristic_action(runner.state(), &prompt, 53);
    assert!(
        matches!(action, Action::SubmitResponse { .. }),
        "4-HP masochism Lord should Jink instead of tanking to 3 HP, got: {action:?}"
    );
}

#[test]
fn loyalist_holds_peach_for_critical_lord_instead_of_healing_self_from_three_to_four() {
    // 3/4 HP Loyalist with a 1-HP Lord should preserve Peach for the critical Lord rather
    // than spending it to heal self from 3 -> 4 HP.
    let mut runner = ScenarioBuilder::new(7054)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(17))
        .seat_general(Seat(1), GeneralId(11))
        .enable_all_general_skills()
        .seat_hp(Seat(0), 1, 5)
        .seat_hp(Seat(1), 3, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(1));
    let action = assert_legal_heuristic_action(runner.state(), &prompt, 54);
    assert_eq!(
        action,
        Action::EndPlayPhase,
        "Healthy 3/4 Loyalist should hold Peach when Lord is at 1 HP, got: {action:?}"
    );
}

#[test]
fn low_hp_renegade_saves_alcohol_for_dying_instead_of_non_lethal_slash() {
    // 2-HP Renegade holding Alcohol + Slash facing a healthy 4-HP enemy should NOT burn
    // their only dying-save Alcohol on a non-lethal burst.
    let mut runner = ScenarioBuilder::new(7055)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_general(Seat(0), GeneralId(17))
        .seat_general(Seat(6), GeneralId(10))
        .seat_general(Seat(7), GeneralId(9))
        .enable_all_general_skills()
        .seat_dead(Seat(1))
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(6), 4, 4)
        .seat_hp(Seat(7), 2, 4)
        .seat_equip(Seat(6), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(
            Seat(7),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(7), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(7));
    let action = assert_legal_heuristic_action(runner.state(), &prompt, 55);
    assert!(
        !matches!(
            &action,
            Action::UseCard { cards, .. } if cards.first().is_some_and(|&c| card_def(c).kind == CardKind::Alcohol)
        ),
        "2-HP Renegade should save Alcohol for dying survival rather than non-lethal burst on 4-HP enemy, got: {action:?}"
    );
}

#[test]
fn lone_rebel_hostility_and_heuristics_prioritize_loyalist_over_cooperative_renegade() {
    use sgs_core::{RecordingSink, SelectTargetsReason, ViewEvent, project_events};

    // 4-Player endgame: Lord(Seat 0, 4 HP, empty hand) + Renegade(Seat 5, 2 HP, 2 cards, armor)
    // + lone Rebel(Seat 6, 3 HP, jie_zhangliao) + Loyalist(Seat 7, 4->3 HP, 2 cards).
    // Dead: Loyalist(Seat 1) and Rebels(Seats 2, 3, 4) — so for Seat 6, every other alive
    // non-Lord seat has `p_reb == 0.0`!
    // Prelude: Renegade Seat(5) Slashes Loyalist Seat(7) (dealing 1 damage, bringing Loyalist
    // from 4 -> 3 HP), visibly opposing LordTeam while LordTeam outnumbers the lone Rebel.
    let runner = ScenarioBuilder::new(7056)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Renegade)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(17)) // jie_sunquan
        .seat_general(Seat(1), GeneralId(9))
        .seat_general(Seat(2), GeneralId(10))
        .seat_general(Seat(3), GeneralId(18))
        .seat_general(Seat(4), GeneralId(19))
        .seat_general(Seat(5), GeneralId(20)) // jie_zhouyu (Renegade)
        .seat_general(Seat(6), GeneralId(3)) // jie_zhangliao (Tuxi, lone Rebel)
        .seat_general(Seat(7), GeneralId(11)) // jie_zhaoyun (Loyalist)
        .enable_all_general_skills()
        .seat_dead(Seat(1))
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(5), 2, 4)
        .seat_hp(Seat(6), 4, 4)
        .seat_hp(Seat(7), 4, 4)
        .seat_equip(Seat(5), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(5), CardSpec::kind(CardKind::QinggangSword))
        .seat_hand(Seat(0), &[])
        .seat_hand(
            Seat(5),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_equip(Seat(7), CardSpec::kind(CardKind::RenwangShield))
        .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Slash)])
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
        .start_at(Seat(5), Phase::Play)
        .build();

    let mut ai =
        AiSeat::new(Seat(6), AiPreset::Standard).with_engine_mode(AiEngineMode::HeuristicOnly);

    // Seed public match facts (generals + dead seat roles) so the 105-dim Bayesian filter
    // knows Seats 1..=4 are dead with their revealed roles.
    let mut state = *runner.state();
    let init_generals = core::array::from_fn(|i| state.players[i].general);
    let init_max_hps = core::array::from_fn(|i| state.players[i].max_hp);
    ai.observe(&ViewEvent::GeneralsRevealed {
        generals: init_generals,
        max_hps: init_max_hps,
    });
    for dead_s in [Seat(1), Seat(2), Seat(3), Seat(4)] {
        ai.observe(&ViewEvent::PlayerDied {
            seat: dead_s,
            role: state.players[dead_s.index()].role,
            killer: None,
        });
    }

    let feed_events = |ai: &mut AiSeat, state: &sgs_core::GameState, sink: &mut RecordingSink| {
        let projected = project_events(state, ViewerScope::Seat(Seat(6)), sink.events());
        *sink = RecordingSink::new();
        for ve in &projected {
            ai.observe(ve);
        }
    };

    let mut sink = RecordingSink::new();
    let _ = step_until_decision(&mut state, &mut sink);
    feed_events(&mut ai, &state, &mut sink);

    // Prelude: Renegade Seat(5) Dismantles Loyalist Seat(7)'s armor and Slashes Seat(7).
    let ren_dismantle = state
        .zones
        .hand(Seat(5))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Dismantlement)
        .expect("Renegade holds Dismantlement");
    apply_action(
        &mut state,
        Action::UseCard {
            cards: vec![ren_dismantle],
            targets: vec![Seat(7)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        &mut sink,
    )
    .expect("Renegade dismantles Loyalist");
    feed_events(&mut ai, &state, &mut sink);
    loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => {
                feed_events(&mut ai, &state, &mut sink);
                if p.seat == Seat(5) && matches!(p.kind, PromptKind::PlayPhase { .. }) {
                    break;
                }
                if matches!(p.kind, PromptKind::ChooseZoneCard { .. }) {
                    apply_action(
                        &mut state,
                        Action::PickZoneCard {
                            pick: ZoneCardPick::Equip {
                                slot: EquipSlot::Armor,
                            },
                        },
                        &mut sink,
                    )
                    .unwrap();
                } else {
                    apply_action(&mut state, Action::Pass, &mut sink).unwrap();
                }
                feed_events(&mut ai, &state, &mut sink);
            }
            StepOutcome::Finished(res) => panic!("unexpected finish: {res:?}"),
        }
    }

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
    feed_events(&mut ai, &state, &mut sink);

    // Advance to Seat(6)'s Tuxi SelectTargets prompt.
    loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => {
                feed_events(&mut ai, &state, &mut sink);
                if matches!(p.kind, PromptKind::PlayPhase { .. }) {
                    apply_action(&mut state, Action::EndPlayPhase, &mut sink)
                        .expect("end intermediate PlayPhase");
                    feed_events(&mut ai, &state, &mut sink);
                } else if p.seat == Seat(6)
                    && let PromptKind::ChooseTriggerSkill { options, .. } = &p.kind
                    && options.iter().any(|o| o.skill_id == SkillId::Tuxi)
                {
                    apply_action(
                        &mut state,
                        Action::TriggerSkill {
                            skill_id: SkillId::Tuxi,
                        },
                        &mut sink,
                    )
                    .expect("Rebel triggers Tuxi");
                    feed_events(&mut ai, &state, &mut sink);
                } else if p.seat == Seat(6)
                    && matches!(
                        p.kind,
                        PromptKind::SelectTargets {
                            reason: SelectTargetsReason::Tuxi,
                            ..
                        }
                    )
                {
                    break;
                } else {
                    apply_action(&mut state, Action::Pass, &mut sink)
                        .expect("pass intermediate prompt");
                    feed_events(&mut ai, &state, &mut sink);
                }
            }
            StepOutcome::Finished(res) => panic!("unexpected finish: {res:?}"),
        }
    }

    // Verify 105-dim Bayesian belief sees p_reb == 0 for both Seat(5) and Seat(7),
    // and clearly distinguishes Seat(7) as Loyalist vs Seat(5) as Renegade.
    let marginals = ai.role_marginals(Role::Rebel);
    assert!(
        marginals[5][2] <= 1e-6 && marginals[7][2] <= 1e-6,
        "No other Rebels live, so p_reb must be 0 for Seat(5) and Seat(7): m5={:?}, m7={:?}",
        marginals[5],
        marginals[7]
    );
    assert!(
        marginals[7][1] > 0.65 && marginals[5][3] > 0.65,
        "After Renegade Slashes Loyalist, belief must identify Seat(7)=Loyalist and Seat(5)=Renegade: m5={:?}, m7={:?}",
        marginals[5],
        marginals[7]
    );

    // 1. Tuxi SelectTargets: Lord(Seat 0) has 0 hand cards, while Loyalist(Seat 7) and
    //    low-HP armored Renegade(Seat 5) both have hand cards. Lone Rebel must steal ONLY
    //    from Loyalist Seat(7) (drawing 1 from deck) rather than also stealing from Renegade!
    let view = project_view(&state, ViewerScope::Seat(Seat(6)));
    let det = SeatDeterminizer::from_state(&state, Seat(6));
    let tuxi_cands = ai.top_k_candidates(
        &view,
        SearchBudget::default_for_preset(AiPreset::Standard),
        7056,
    );
    let tuxi_action = ai.decide(
        &view,
        Some(det),
        SearchBudget::default_for_preset(AiPreset::Standard),
        7056,
    );
    assert_eq!(
        tuxi_action,
        Action::ConfirmTargets {
            targets: vec![Seat(7)],
        },
        "Lone Rebel Tuxi must target only Loyalist Seat(7) and spare cooperative Renegade Seat(5), got: {tuxi_action:?} (m5={:?}, m7={:?}, cands={tuxi_cands:?})",
        marginals[5],
        marginals[7],
    );

    // Execute Tuxi on Seat(7) and advance to Seat(6)'s PlayPhase.
    apply_action(&mut state, tuxi_action, &mut sink).unwrap();
    feed_events(&mut ai, &state, &mut sink);
    loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => {
                feed_events(&mut ai, &state, &mut sink);
                if p.seat == Seat(6) && matches!(p.kind, PromptKind::PlayPhase { .. }) {
                    break;
                }
                if let PromptKind::ChooseZoneCard { hand_slots, .. } = &p.kind {
                    apply_action(
                        &mut state,
                        Action::PickZoneCard {
                            pick: ZoneCardPick::Hand {
                                slot: hand_slots[0],
                            },
                        },
                        &mut sink,
                    )
                    .unwrap();
                } else {
                    apply_action(&mut state, Action::Pass, &mut sink).unwrap();
                }
                feed_events(&mut ai, &state, &mut sink);
            }
            StepOutcome::Finished(res) => panic!("unexpected finish: {res:?}"),
        }
    }

    // 2. PlayPhase Slash: both Loyalist(Seat 7, 3 HP) and Renegade(Seat 5, 2 HP) are at distance 1.
    //    Even though Renegade has lower HP, lone Rebel must Slash Loyalist Seat(7), not Renegade Seat(5)!
    let play_view = project_view(&state, ViewerScope::Seat(Seat(6)));
    let play_det = SeatDeterminizer::from_state(&state, Seat(6));
    let play_action = ai.decide(
        &play_view,
        Some(play_det),
        SearchBudget::default_for_preset(AiPreset::Standard),
        7057,
    );
    match play_action {
        Action::UseCard { targets, .. } => {
            assert_eq!(
                targets,
                vec![Seat(7)],
                "Lone Rebel PlayPhase Slash must target Loyalist Seat(7) over lower-HP cooperative Renegade Seat(5), got: {targets:?}"
            );
        }
        other => panic!("Expected Rebel to Slash Loyalist Seat(7), got: {other:?}"),
    }
}
