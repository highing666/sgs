use sgs_ai::{AiPreset, choose_action, choose_draft_general};
use sgs_core::{
    Action, CardKind, CardSpec, EquipSlot, GeneralId, MatchConfig, MatchStatus, NoopSink, Phase,
    PromptKind, Role, ScenarioBuilder, Seat, SkillId, StepOutcome, Suit, ViewerScope, ZoneCardPick,
    apply_action, card_def, project_view, step_until_decision, validate_action,
};

fn assert_legal_heuristic_action(
    state: &sgs_core::GameState,
    prompt: &sgs_core::Prompt,
    seed: u64,
) -> Action {
    let view = project_view(state, ViewerScope::Seat(prompt.seat));
    let action = choose_action(&view, AiPreset::Standard, seed);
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
    let pick1 = choose_draft_general(Role::Lord, &lord_candidates, None, AiPreset::Standard, 42);
    let pick2 = choose_draft_general(Role::Lord, &lord_candidates, None, AiPreset::Standard, 42);
    assert_eq!(pick1, pick2);
    assert_eq!(pick1, GeneralId(17));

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
        let act = choose_action(&view, preset, 99);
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
