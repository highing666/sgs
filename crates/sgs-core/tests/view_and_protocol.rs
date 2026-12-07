use sgs_core::engine::{apply_action, step_until_decision};
use sgs_core::view::{
    build_blind_hand_slots, project_god_view, project_view, resolve_blind_hand_slot,
    verify_zero_leakage,
};
use sgs_core::{
    Action, CardId, GameState, HiddenHandSlot, MatchConfig, MatchResult, MatchStatus, NoopSink,
    PromptKind, Role, SEAT_COUNT, Seat, SpecialPileKind, StepOutcome, ViewerScope, Zone,
};

fn new_post_draft_match(seed: u64) -> GameState {
    let mut state = GameState::new_match(MatchConfig::standard_eight_player(), seed);
    let mut sink = NoopSink;
    while state.status == MatchStatus::Drafting {
        let prompt = match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => p,
            other => panic!("expected draft prompt, got {other:?}"),
        };
        let general_id = match prompt.kind {
            PromptKind::DraftLord { candidates } | PromptKind::DraftOther { candidates, .. } => {
                candidates[0]
            }
            other => panic!("unexpected prompt during draft: {other:?}"),
        };
        apply_action(&mut state, Action::PickGeneral { general_id }, &mut sink)
            .expect("draft pick");
    }
    state
}

#[test]
fn project_view_enforces_strict_zero_leakage_across_all_8_seats_and_dead_observer() {
    let mut state = new_post_draft_match(99);

    // Put a card into seat 2's hidden SpecialPile (Qianxun)
    let hidden_sp_card = state.zones.draw_pile()[0];
    state.force_place_card_for_setup(
        hidden_sp_card,
        Zone::SpecialPile(Seat(2), SpecialPileKind::Qianxun),
    );

    // Mark seat 3 dead (role revealed upon death)
    state.players[3].alive = false;
    state.players[3].role_revealed = true;

    assert!(verify_zero_leakage(&state).is_ok());

    for s in 0..SEAT_COUNT {
        let viewer = Seat(s);
        let view = project_view(&state, ViewerScope::Seat(viewer));

        // Draw pile count matches, no draw pile array exists on PlayerView
        assert_eq!(view.draw_pile_count as usize, state.zones.draw_pile().len());

        // Check role visibility rules
        for target_idx in 0..usize::from(SEAT_COUNT) {
            let target = Seat(target_idx as u8);
            let sv = &view.seats[target_idx];
            let expected_visible =
                target == Seat::LORD || target == viewer || !state.players[target_idx].alive;
            if expected_visible {
                assert_eq!(sv.role, Some(state.players[target_idx].role));
            } else {
                assert_eq!(
                    sv.role, None,
                    "viewer {viewer:?} leaked hidden role of {target:?}"
                );
            }

            // Hidden special pile must not expose card IDs to other seats
            if target == Seat(2) {
                let qx = sv
                    .special_piles
                    .iter()
                    .find(|p| p.kind == SpecialPileKind::Qianxun)
                    .expect("Qianxun pile present");
                assert_eq!(qx.count, 1);
                if viewer == Seat(2) {
                    assert!(qx.visible_cards.is_some());
                } else {
                    assert!(
                        qx.visible_cards.is_none(),
                        "hidden special pile leaked to {viewer:?}"
                    );
                }
            }
        }

        // Dead viewer before Finished sees empty my_hand and no my_prompt
        if !state.players[viewer.index()].alive {
            assert!(view.my_hand.is_empty());
            assert!(view.my_prompt.is_none());
        } else {
            let hand_ids: Vec<CardId> = view.my_hand.iter().map(|c| c.id).collect();
            assert_eq!(hand_ids, state.zones.hand(viewer));
        }
    }

    // PublicObserver sees no private hand, no prompt, no hidden roles
    let pub_view = project_view(&state, ViewerScope::PublicObserver);
    assert_eq!(pub_view.viewer_seat, None);
    assert_eq!(pub_view.my_role, None);
    assert!(pub_view.my_hand.is_empty());
    assert!(pub_view.my_prompt.is_none());
    assert_eq!(pub_view.seats[0].role, Some(Role::Lord));
    assert_eq!(pub_view.seats[1].role, None);
    assert_eq!(pub_view.seats[3].role, Some(state.players[3].role));

    // When Finished, all roles are revealed and GodView matches state_hash
    state.status = MatchStatus::Finished;
    state.result = Some(MatchResult::LordLoyalistWin);
    let fin_view = project_view(&state, ViewerScope::Seat(Seat(3)));
    for i in 0..usize::from(SEAT_COUNT) {
        assert_eq!(fin_view.seats[i].role, Some(state.players[i].role));
    }

    let god = project_god_view(&state);
    assert_eq!(god.state_hash, state.state_hash());
    assert_eq!(god.draw_pile.len(), state.zones.draw_pile().len());
    for i in 0..usize::from(SEAT_COUNT) {
        assert_eq!(god.seats[i].role, state.players[i].role);
        assert_eq!(
            god.seats[i].hand.len(),
            state.zones.hand(Seat(i as u8)).len()
        );
    }
}

#[test]
fn hidden_hand_slot_blind_pick_is_deterministic_bijection_and_rejects_invalid_slots() {
    let mut state_a = new_post_draft_match(777);
    let mut state_b = state_a;

    let slots_a = build_blind_hand_slots(&mut state_a, Seat(2));
    let slots_b = build_blind_hand_slots(&mut state_b, Seat(2));

    let hand_len = state_a.zones.hand(Seat(2)).len();
    assert_eq!(slots_a.len(), hand_len);
    assert_eq!(slots_a, slots_b);

    let mut resolved_a = Vec::new();
    let mut resolved_b = Vec::new();
    for slot in &slots_a {
        let ca = resolve_blind_hand_slot(&state_a, *slot).expect("valid slot");
        let cb = resolve_blind_hand_slot(&state_b, *slot).expect("valid slot");
        assert_eq!(ca, cb);
        resolved_a.push(ca);
        resolved_b.push(cb);
    }

    // Bijection onto Seat(2)'s actual hand
    let mut expected_hand = state_a.zones.hand(Seat(2)).to_vec();
    expected_hand.sort();
    let mut actual_sorted = resolved_a.clone();
    actual_sorted.sort();
    assert_eq!(actual_sorted, expected_hand);

    // Out-of-range slot fails cleanly
    assert_eq!(
        resolve_blind_hand_slot(&state_a, HiddenHandSlot(hand_len as u8)),
        None
    );
    assert_eq!(resolve_blind_hand_slot(&state_a, HiddenHandSlot(255)), None);
}

#[test]
fn player_view_and_god_view_expose_match_id_and_processing_zone_virtual_as() {
    use sgs_core::{CardKind, Phase, ScenarioBuilder, SkillId, Suit};

    // 1. match_id propagated to both PlayerView and GodView
    let mut runner = ScenarioBuilder::new(424242)
        .match_id(987_654_321)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::Spear.into())
        .seat_hand(
            Seat(0),
            &[
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::Alcohol, Suit::Spade).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let view0 = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let god0 = project_god_view(runner.state());
    assert_eq!(view0.match_id, 987_654_321);
    assert_eq!(god0.match_id, 987_654_321);

    // 2. Spear converts 2 hand cards into virtual Normal Slash in ProcessingZone
    let c0 = runner.state().zones.hand(Seat(0))[0];
    let c1 = runner.state().zones.hand(Seat(0))[1];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![c0, c1],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        },
    );
    let _ = runner.expect_prompt(Seat(1));

    let pv_spear = project_view(runner.state(), ViewerScope::Seat(Seat(1)));
    let gv_spear = project_god_view(runner.state());
    assert_eq!(pv_spear.processing_zone.len(), 2);
    assert_eq!(gv_spear.processing_zone.len(), 2);
    for entry in &pv_spear.processing_zone {
        assert_eq!(entry.virtual_as, Some(CardKind::Slash));
    }
    for entry in &gv_spear.processing_zone {
        assert_eq!(entry.virtual_as, Some(CardKind::Slash));
    }

    // Finish resolution -> ProcessingZone and virtual_as cleared
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.state().zones.processing_zone().is_empty());
    assert_eq!(runner.state().zones.processing_virtual_as(c0), None);
    assert_eq!(runner.state().zones.processing_virtual_as(c1), None);

    // 3. Fan converts physical Normal Slash in ProcessingZone into virtual FireSlash
    let mut fan_runner = ScenarioBuilder::new(424243)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::Fan.into())
        .seat_hand(Seat(0), &[(CardKind::Slash, Suit::Spade).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = fan_runner.state().zones.hand(Seat(0))[0];
    fan_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // At Fan trigger prompt (before conversion): virtual_as is None
    let _ = fan_runner.expect_prompt(Seat(0));
    let pv_before = project_view(fan_runner.state(), ViewerScope::PublicObserver);
    assert_eq!(pv_before.processing_zone.len(), 1);
    assert_eq!(pv_before.processing_zone[0].virtual_as, None);

    // Trigger Fan -> virtual_as becomes Some(CardKind::FireSlash)
    fan_runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Fan,
        })
        .unwrap();
    let _ = fan_runner.expect_prompt(Seat(1));
    let pv_after = project_view(fan_runner.state(), ViewerScope::Seat(Seat(1)));
    let gv_after = project_god_view(fan_runner.state());
    assert_eq!(pv_after.processing_zone.len(), 1);
    assert_eq!(
        pv_after.processing_zone[0].virtual_as,
        Some(CardKind::FireSlash)
    );
    assert_eq!(
        gv_after.processing_zone[0].virtual_as,
        Some(CardKind::FireSlash)
    );

    fan_runner.act(Seat(1), Action::Pass);
    let _ = fan_runner.expect_prompt(Seat(0));
    assert_eq!(fan_runner.state().zones.processing_virtual_as(slash), None);
}

#[test]
fn validate_action_and_legal_actions_enforce_live_decision_truth_on_guanxing_and_yiji() {
    use sgs_core::engine::{legal_actions, validate_action};
    use sgs_core::scenario::{CardSpec, ScenarioBuilder};
    use sgs_core::{
        ActionError, CardAssignment, CardKind, CardView, GeneralId, PendingDecision, Phase, Prompt,
        PromptId, SkillId, Suit,
    };

    const GEN_JIE_GUOJIA: GeneralId = GeneralId(2);
    const GEN_ZHUGELIANG: GeneralId = GeneralId(13);

    // -------------------------------------------------------------------------
    // 1. Real ScenarioBuilder-backed Guanxing (Zhuge Liang) scenario
    // -------------------------------------------------------------------------
    let mut gx_runner = ScenarioBuilder::new(55501)
        .seat_general(Seat(0), GEN_ZHUGELIANG)
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            CardSpec::with_suit(CardKind::Alcohol, Suit::Club),
            CardSpec::with_suit(CardKind::ExNihilo, Suit::Heart),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();

    let _ = gx_runner.expect_prompt(Seat(0));
    gx_runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing,
        },
    );
    let gx_prompt = gx_runner.expect_prompt(Seat(0));
    let gx_cards: Vec<CardId> = match &gx_prompt.kind {
        PromptKind::GuanxingArrange { cards } => cards.iter().map(|c| c.id).collect(),
        other => panic!("expected GuanxingArrange prompt, got {other:?}"),
    };
    assert_eq!(gx_cards.len(), 5);
    let outsider = gx_runner.state().zones.draw_pile()[5];

    // Valid arbitrary permutation
    let valid_gx = Action::SubmitGuanxing {
        top: vec![gx_cards[2], gx_cards[0], gx_cards[4]],
        bottom: vec![gx_cards[1], gx_cards[3]],
    };
    assert!(validate_action(gx_runner.state(), &gx_prompt, &valid_gx).is_ok());

    // Reject wrong count
    assert!(
        validate_action(
            gx_runner.state(),
            &gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![gx_cards[0], gx_cards[1]],
                bottom: vec![],
            },
        )
        .is_err()
    );
    // Reject duplicate across top/bottom
    assert_eq!(
        validate_action(
            gx_runner.state(),
            &gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![gx_cards[0], gx_cards[1], gx_cards[2], gx_cards[3]],
                bottom: vec![gx_cards[0]],
            },
        ),
        Err(ActionError::DuplicateCard(gx_cards[0]))
    );
    // Reject card outside Guanxing pool
    assert!(matches!(
        validate_action(
            gx_runner.state(),
            &gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![gx_cards[0], gx_cards[1], gx_cards[2], gx_cards[3]],
                bottom: vec![outsider],
            },
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));
    // Reject wrong action variant
    assert_eq!(
        validate_action(gx_runner.state(), &gx_prompt, &Action::Pass),
        Err(ActionError::WrongActionForPrompt)
    );

    // Mismatched prompt.id / prompt.seat must be rejected with NoActivePrompt and empty legal_actions
    let mut bad_id_prompt = gx_prompt.clone();
    bad_id_prompt.id = PromptId(gx_prompt.id.0 + 1);
    assert_eq!(
        validate_action(gx_runner.state(), &bad_id_prompt, &valid_gx),
        Err(ActionError::NoActivePrompt)
    );
    let mut legal = vec![Action::Pass];
    legal_actions(gx_runner.state(), &bad_id_prompt, &mut legal);
    assert!(
        legal.is_empty(),
        "mismatched prompt.id must yield empty legal_actions"
    );

    let mut bad_seat_prompt = gx_prompt.clone();
    bad_seat_prompt.seat = Seat(1);
    assert_eq!(
        validate_action(gx_runner.state(), &bad_seat_prompt, &valid_gx),
        Err(ActionError::NoActivePrompt)
    );
    legal = vec![Action::Pass];
    legal_actions(gx_runner.state(), &bad_seat_prompt, &mut legal);
    assert!(
        legal.is_empty(),
        "mismatched prompt.seat must yield empty legal_actions"
    );

    // Apply valid Guanxing through the public engine seam and confirm draw-pile arrangement
    gx_runner.act(Seat(0), valid_gx);
    let dp = gx_runner.state().zones.draw_pile();
    assert_eq!(&dp[..3], &[gx_cards[2], gx_cards[0], gx_cards[4]]);
    assert_eq!(&dp[dp.len() - 2..], &[gx_cards[1], gx_cards[3]]);

    // -------------------------------------------------------------------------
    // 2. Real ScenarioBuilder-backed Yiji (Jie Guo Jia) DistributeCards scenario
    // -------------------------------------------------------------------------
    let mut yiji_runner = ScenarioBuilder::new(55502)
        .seat_general(Seat(1), GEN_JIE_GUOJIA)
        .seat_hp(Seat(1), 3, 3)
        .seat_dead(Seat(3))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Alcohol),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = yiji_runner.state().zones.hand(Seat(0))[0];
    yiji_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    yiji_runner.act(Seat(1), Action::Pass); // Take 1 damage -> Yiji trigger window
    let _ = yiji_runner.expect_prompt(Seat(1));
    yiji_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );

    let yiji_prompt = yiji_runner.expect_prompt(Seat(1));
    assert!(matches!(
        yiji_prompt.kind,
        PromptKind::DistributeCards {
            max_targets: 2,
            min_assign: 0,
            max_assign: 2,
            ..
        }
    ));
    let hand = yiji_runner.state().zones.hand(Seat(1)).to_vec();
    assert_eq!(hand.len(), 3);
    let (h0, h1, h2) = (hand[0], hand[1], hand[2]);
    let foreign_card = yiji_runner.state().zones.draw_pile()[0];

    // Valid: keep all (0 cards)
    assert!(
        validate_action(
            yiji_runner.state(),
            &yiji_prompt,
            &Action::SubmitDistribution {
                assignments: vec![],
            },
        )
        .is_ok()
    );
    // Valid: 2 cards to 1 alive target
    assert!(
        validate_action(
            yiji_runner.state(),
            &yiji_prompt,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: h0,
                        target: Seat(2),
                    },
                    CardAssignment {
                        card_id: h1,
                        target: Seat(2),
                    },
                ],
            },
        )
        .is_ok()
    );
    // Valid: 2 cards split across 2 alive targets
    let split_dist = Action::SubmitDistribution {
        assignments: vec![
            CardAssignment {
                card_id: h0,
                target: Seat(0),
            },
            CardAssignment {
                card_id: h1,
                target: Seat(2),
            },
        ],
    };
    assert!(validate_action(yiji_runner.state(), &yiji_prompt, &split_dist).is_ok());

    // Reject exceeding max_assign (3 > 2)
    assert_eq!(
        validate_action(
            yiji_runner.state(),
            &yiji_prompt,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: h0,
                        target: Seat(0),
                    },
                    CardAssignment {
                        card_id: h1,
                        target: Seat(2),
                    },
                    CardAssignment {
                        card_id: h2,
                        target: Seat(2),
                    },
                ],
            },
        ),
        Err(ActionError::CardCountOutOfRange {
            min: 0,
            max: 2,
            actual: 3,
        })
    );
    // Reject duplicate card
    assert_eq!(
        validate_action(
            yiji_runner.state(),
            &yiji_prompt,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: h0,
                        target: Seat(2),
                    },
                    CardAssignment {
                        card_id: h0,
                        target: Seat(2),
                    },
                ],
            },
        ),
        Err(ActionError::DuplicateCard(h0))
    );
    // Reject card not in Guo Jia's hand
    assert!(matches!(
        validate_action(
            yiji_runner.state(),
            &yiji_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: foreign_card,
                    target: Seat(2),
                }],
            },
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));
    // Reject self as target
    assert!(matches!(
        validate_action(
            yiji_runner.state(),
            &yiji_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: h0,
                    target: Seat(1),
                }],
            },
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    // Reject dead seat as target
    assert!(matches!(
        validate_action(
            yiji_runner.state(),
            &yiji_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: h0,
                    target: Seat(3),
                }],
            },
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));

    // Apply valid distribution and verify cards moved
    yiji_runner.act(Seat(1), split_dist);
    let _ = yiji_runner.expect_prompt(Seat(0));
    assert_eq!(yiji_runner.state().zones.zone_of(h0), Zone::Hand(Seat(0)));
    assert_eq!(yiji_runner.state().zones.zone_of(h1), Zone::Hand(Seat(2)));
    assert_eq!(yiji_runner.state().zones.zone_of(h2), Zone::Hand(Seat(1)));

    // -------------------------------------------------------------------------
    // 3. Anti-spoofing: detached synthetic Prompt & forged PromptKind rejected
    // -------------------------------------------------------------------------
    // 3a. Forged PromptKind with matching prompt.id & seat cannot spoof live PlayPhase decision
    let play_prompt = yiji_runner.expect_prompt(Seat(0));
    assert!(matches!(play_prompt.kind, PromptKind::PlayPhase { .. }));
    let dp0 = yiji_runner.state().zones.draw_pile()[0];
    let forged_gx_prompt = Prompt {
        id: play_prompt.id,
        seat: play_prompt.seat,
        kind: PromptKind::GuanxingArrange {
            cards: vec![CardView::from_card_id(dp0)],
        },
    };
    assert_eq!(
        validate_action(
            yiji_runner.state(),
            &forged_gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![dp0],
                bottom: vec![],
            },
        ),
        Err(ActionError::WrongActionForPrompt),
        "forged PromptKind must NOT bypass live Decision validation"
    );
    assert!(
        validate_action(
            yiji_runner.state(),
            &forged_gx_prompt,
            &Action::EndPlayPhase
        )
        .is_ok(),
        "live PlayPhase action must validate against live GameState Decision regardless of forged PromptKind"
    );
    legal.clear();
    legal_actions(yiji_runner.state(), &forged_gx_prompt, &mut legal);
    assert!(
        legal
            .iter()
            .all(|a| !matches!(a, Action::SubmitGuanxing { .. })),
        "legal_actions must enumerate from live Decision, never a forged PromptKind"
    );

    // 3b. Detached synthetic Prompt on a state with no awaiting continuation frame -> NoActivePrompt
    let mut detached_state = new_post_draft_match(55503);
    let detached_pid = PromptId(77);
    detached_state.pending = PendingDecision {
        active: true,
        prompt_id: detached_pid,
        seat: Seat(0),
    };
    let dc0 = detached_state.zones.draw_pile()[0];
    let detached_prompt = Prompt {
        id: detached_pid,
        seat: Seat(0),
        kind: PromptKind::GuanxingArrange {
            cards: vec![CardView::from_card_id(dc0)],
        },
    };
    assert_eq!(
        validate_action(
            &detached_state,
            &detached_prompt,
            &Action::SubmitGuanxing {
                top: vec![dc0],
                bottom: vec![],
            },
        ),
        Err(ActionError::NoActivePrompt),
        "detached synthetic Prompt without live awaiting frame must be rejected"
    );
    legal = vec![Action::Pass];
    legal_actions(&detached_state, &detached_prompt, &mut legal);
    assert!(
        legal.is_empty(),
        "detached synthetic Prompt must yield empty legal_actions"
    );
}

#[test]
fn malformed_out_of_range_action_inputs_return_err_without_panicking() {
    use sgs_core::{
        ActionError, CARD_COUNT, CardAssignment, CardKind, CardSpec, GeneralId, Phase, Prompt,
        ScenarioBuilder, SkillId, Suit, ZoneCardPick, validate_action,
    };

    let oob_card = CardId(CARD_COUNT as u8 + 40);
    let oob_seat = Seat(SEAT_COUNT + 91);
    let oob_general = GeneralId(255);

    let assert_rejected_no_panic =
        |state: &sgs_core::GameState, prompt: &Prompt, action: Action| {
            assert!(
                validate_action(state, prompt, &action).is_err(),
                "validate_action must reject malformed action {action:?}"
            );
            let mut cloned = *state;
            assert!(
                apply_action(&mut cloned, action.clone(), &mut NoopSink).is_err(),
                "apply_action must reject malformed action {action:?}"
            );
        };

    // 0. DraftLord: out-of-range GeneralId
    let mut draft_state = GameState::new_match(MatchConfig::standard_eight_player(), 55600);
    let draft_prompt = match step_until_decision(&mut draft_state, &mut NoopSink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected DraftLord prompt, got {other:?}"),
    };
    assert_rejected_no_panic(
        &draft_state,
        &draft_prompt,
        Action::PickGeneral {
            general_id: oob_general,
        },
    );

    // 1. PlayPhase: Guan Yu (`Wusheng`) — out-of-range CardId AND out-of-range Seat across UseCard & UseActiveSkill
    let mut wusheng_runner = ScenarioBuilder::new(55601)
        .seat_general(Seat(0), GeneralId(9)) // 界关羽 (Wusheng)
        .seat_general(Seat(1), GeneralId(4)) // 界甄姬 (Qingguo)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Collateral),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let play_prompt = wusheng_runner.expect_prompt(Seat(0));
    assert!(matches!(play_prompt.kind, PromptKind::PlayPhase { .. }));
    let red_jink = wusheng_runner.state().zones.hand(Seat(0))[0];
    let phys_slash = wusheng_runner.state().zones.hand(Seat(0))[1];
    let collateral = wusheng_runner.state().zones.hand(Seat(0))[2];

    for bad_action in [
        // Conversion UseCard with out-of-range CardId
        Action::UseCard {
            cards: vec![oob_card],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Wusheng),
        },
        // Conversion UseCard with out-of-range Seat
        Action::UseCard {
            cards: vec![red_jink],
            targets: vec![oob_seat],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Wusheng),
        },
        // Conversion UseActiveSkill with out-of-range CardId
        Action::UseActiveSkill {
            skill_id: SkillId::Wusheng,
            cards: vec![oob_card],
            targets: vec![Seat(1)],
            option: None,
        },
        // Conversion UseActiveSkill with out-of-range Seat
        Action::UseActiveSkill {
            skill_id: SkillId::Wusheng,
            cards: vec![red_jink],
            targets: vec![oob_seat],
            option: None,
        },
        // Physical UseCard with out-of-range CardId
        Action::UseCard {
            cards: vec![oob_card],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        // Physical UseCard (Explicit target) with out-of-range Seat
        Action::UseCard {
            cards: vec![phys_slash],
            targets: vec![oob_seat],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        // Physical UseCard (CollateralPair) with out-of-range armed/victim Seats
        Action::UseCard {
            cards: vec![collateral],
            targets: vec![oob_seat, Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
        Action::UseCard {
            cards: vec![collateral],
            targets: vec![Seat(1), oob_seat],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    ] {
        assert_rejected_no_panic(wusheng_runner.state(), &play_prompt, bad_action);
    }

    // 2. Non-conversion active skill (Liu Bei `Rende`): out-of-range CardId & out-of-range Seat
    let mut rende_runner = ScenarioBuilder::new(55602)
        .seat_general(Seat(0), GeneralId(8)) // 界刘备 (Rende)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let rende_prompt = rende_runner.expect_prompt(Seat(0));
    let rende_card = rende_runner.state().zones.hand(Seat(0))[0];
    for bad_action in [
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![oob_card],
            targets: vec![Seat(1)],
            option: None,
        },
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![rende_card],
            targets: vec![oob_seat],
            option: None,
        },
    ] {
        assert_rejected_no_panic(rende_runner.state(), &rende_prompt, bad_action);
    }

    // 3. RespondCard (physical & conversion) with out-of-range CardId
    wusheng_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_jink],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Wusheng),
        },
    );
    let resp_prompt = wusheng_runner.expect_prompt(Seat(1));
    assert!(matches!(resp_prompt.kind, PromptKind::RespondCard { .. }));
    for bad_action in [
        Action::SubmitResponse {
            cards: vec![oob_card],
            as_card: Some(CardKind::Jink),
            skill_id: Some(SkillId::Qingguo),
        },
        Action::SubmitResponse {
            cards: vec![oob_card],
            as_card: None,
            skill_id: None,
        },
    ] {
        assert_rejected_no_panic(wusheng_runner.state(), &resp_prompt, bad_action);
    }

    // 4. ChooseZoneCard (Dismantlement): out-of-range HiddenHandSlot & Judge index
    let mut pick_runner = ScenarioBuilder::new(55608)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Dismantlement)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let pick_dism = pick_runner.state().zones.hand(Seat(0))[0];
    pick_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![pick_dism],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let pick_prompt =
        pick_runner.pass_until(|p| matches!(p.kind, PromptKind::ChooseZoneCard { .. }));
    for bad_action in [
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(99),
            },
        },
        Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: 99 },
        },
    ] {
        assert_rejected_no_panic(pick_runner.state(), &pick_prompt, bad_action);
    }

    // 5. SelectCards (Phase::Discard): out-of-range CardId
    let mut discard_runner = ScenarioBuilder::new(55603)
        .seat_hp(Seat(0), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Discard)
        .build();
    let disc_prompt = discard_runner.expect_prompt(Seat(0));
    assert!(matches!(disc_prompt.kind, PromptKind::SelectCards { .. }));
    assert_rejected_no_panic(
        discard_runner.state(),
        &disc_prompt,
        Action::ConfirmCards {
            cards: vec![oob_card],
        },
    );

    // 6. GuanxingArrange & ChooseTriggerSkill: out-of-range CardId & wrong SkillId
    let mut gx_runner = ScenarioBuilder::new(55604)
        .seat_general(Seat(0), GeneralId(13)) // 标诸葛亮 (Guanxing)
        .enable_all_general_skills()
        .start_at(Seat(0), Phase::Prepare)
        .build();
    let trig_prompt = gx_runner.expect_prompt(Seat(0));
    assert!(matches!(
        trig_prompt.kind,
        PromptKind::ChooseTriggerSkill { .. }
    ));
    assert_rejected_no_panic(
        gx_runner.state(),
        &trig_prompt,
        Action::TriggerSkill {
            skill_id: SkillId::Wusheng,
        },
    );
    gx_runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing,
        },
    );
    let gx_prompt = gx_runner.expect_prompt(Seat(0));
    let gx_len = match &gx_prompt.kind {
        PromptKind::GuanxingArrange { cards } => cards.len(),
        other => panic!("expected GuanxingArrange, got {other:?}"),
    };
    assert_rejected_no_panic(
        gx_runner.state(),
        &gx_prompt,
        Action::SubmitGuanxing {
            top: vec![oob_card; gx_len],
            bottom: vec![],
        },
    );

    // 7. DistributeCards (Yiji): out-of-range CardId & out-of-range Seat
    let mut yiji_runner = ScenarioBuilder::new(55605)
        .seat_general(Seat(1), GeneralId(2)) // 界郭嘉 (Yiji)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0_slash = yiji_runner.state().zones.hand(Seat(0))[0];
    yiji_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s0_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    yiji_runner.act(Seat(1), Action::Pass);
    yiji_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );
    let yiji_prompt = yiji_runner.expect_prompt(Seat(1));
    let yiji_card = yiji_runner.state().zones.hand(Seat(1))[0];
    for bad_action in [
        Action::SubmitDistribution {
            assignments: vec![CardAssignment {
                card_id: oob_card,
                target: Seat(0),
            }],
        },
        Action::SubmitDistribution {
            assignments: vec![CardAssignment {
                card_id: yiji_card,
                target: oob_seat,
            }],
        },
    ] {
        assert_rejected_no_panic(yiji_runner.state(), &yiji_prompt, bad_action);
    }

    // 8. SelectTargets (Tuxi) & ChooseOption (Fanjian): out-of-range Seat & option_index
    let mut tuxi_runner = ScenarioBuilder::new(55606)
        .seat_general(Seat(0), GeneralId(3)) // 界张辽 (Tuxi)
        .enable_all_general_skills()
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Draw)
        .build();
    tuxi_runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tuxi,
        },
    );
    let target_prompt = tuxi_runner.expect_prompt(Seat(0));
    assert!(matches!(
        target_prompt.kind,
        PromptKind::SelectTargets { .. }
    ));
    assert_rejected_no_panic(
        tuxi_runner.state(),
        &target_prompt,
        Action::ConfirmTargets {
            targets: vec![oob_seat],
        },
    );

    let mut fanjian_runner = ScenarioBuilder::new(55607)
        .seat_general(Seat(0), GeneralId(20)) // 界周瑜 (Fanjian)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fj_card = fanjian_runner.state().zones.hand(Seat(0))[0];
    fanjian_runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Fanjian,
            cards: vec![fj_card],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    let opt_prompt = fanjian_runner.expect_prompt(Seat(1));
    assert!(matches!(opt_prompt.kind, PromptKind::ChooseOption { .. }));
    assert_eq!(
        validate_action(
            fanjian_runner.state(),
            &opt_prompt,
            &Action::SelectOption { option_index: 99 },
        ),
        Err(ActionError::InvalidOptionIndex(99))
    );
    let mut cloned = *fanjian_runner.state();
    assert_eq!(
        apply_action(
            &mut cloned,
            Action::SelectOption { option_index: 99 },
            &mut NoopSink
        ),
        Err(ActionError::InvalidOptionIndex(99))
    );
}

#[test]
fn draft_other_pool_exposes_disjoint_non_lord_pools_only_during_others_pick() {
    use sgs_core::{GeneralId, draft_other_pool};
    use std::collections::HashSet;

    let mut state = GameState::new_match(MatchConfig::standard_eight_player(), 8801);
    let mut sink = NoopSink;

    // Stage 1 (LordPick): query must return None for all seats (including out-of-range)
    let lord_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected DraftLord prompt, got {other:?}"),
    };
    for s in 0..=SEAT_COUNT {
        assert_eq!(draft_other_pool(&state, Seat(s)), None);
    }

    let lord_general = match lord_prompt.kind {
        PromptKind::DraftLord { candidates } => candidates[0],
        other => panic!("expected DraftLord, got {other:?}"),
    };
    apply_action(
        &mut state,
        Action::PickGeneral {
            general_id: lord_general,
        },
        &mut sink,
    )
    .expect("lord pick succeeds");

    // Stage 2 (OthersPick): Seat(0) and out-of-range return None; Seat(1..=7) return disjoint 3-pools
    assert_eq!(draft_other_pool(&state, Seat::LORD), None);
    assert_eq!(draft_other_pool(&state, Seat(SEAT_COUNT)), None);

    let mut seen: HashSet<GeneralId> = HashSet::new();
    seen.insert(lord_general);
    let mut cached_pools = [[GeneralId(0); 3]; 7];
    for s in 1..SEAT_COUNT {
        let (queried_lord, pool) =
            draft_other_pool(&state, Seat(s)).expect("non-lord pool available during OthersPick");
        assert_eq!(queried_lord, lord_general);
        cached_pools[usize::from(s - 1)] = pool;
        for g in pool {
            assert!(
                seen.insert(g),
                "duplicate or lord general {g:?} in seat {s} pool"
            );
        }
    }

    // Applying picks sequentially in Seat Order matches the queried pools identically
    for s in 1..SEAT_COUNT {
        let prompt = match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => p,
            other => panic!("expected DraftOther prompt for seat {s}, got {other:?}"),
        };
        assert_eq!(prompt.seat, Seat(s));
        match prompt.kind {
            PromptKind::DraftOther {
                candidates,
                lord_general: prompt_lord,
            } => {
                assert_eq!(prompt_lord, lord_general);
                assert_eq!(candidates.as_slice(), &cached_pools[usize::from(s - 1)]);
            }
            other => panic!("expected DraftOther, got {other:?}"),
        }
        let pick = cached_pools[usize::from(s - 1)][1];
        apply_action(
            &mut state,
            Action::PickGeneral { general_id: pick },
            &mut sink,
        )
        .expect("non-lord pick succeeds");
    }

    // Once Playing starts, draft_other_pool returns None for every seat
    assert_eq!(state.status, MatchStatus::Playing);
    for s in 0..SEAT_COUNT {
        assert_eq!(draft_other_pool(&state, Seat(s)), None);
    }
}

#[test]
fn project_event_redacts_hidden_moves_and_preserves_public_and_self_moves() {
    use sgs_core::{
        EquipSlot, GameEvent, MoveReason, ViewEvent, project_event, project_events,
        project_god_event, verify_events_zero_leakage, verify_zero_leakage_with_events,
    };

    let mut state = new_post_draft_match(8802);
    // Seat(4) is dead before Finished -> must NOT see private moves even involving Seat(4)
    state.players[4].alive = false;
    state.players[4].role_revealed = true;

    let c0 = state.zones.hand(Seat(0))[0];
    let c1 = state.zones.hand(Seat(1))[0];
    let c2 = state.zones.hand(Seat(2))[0];

    let events = vec![
        // 1. Draw into Seat(1): only alive Seat(1) sees card_ids
        GameEvent::CardsMoved {
            cards: vec![c1],
            from: Zone::DrawPile,
            to: Zone::Hand(Seat(1)),
            reason: MoveReason::Draw,
        },
        // 2. Hand(Seat(1)) -> Hand(Seat(2)) (Snatch/Tuxi/Rende/Yiji/Dimeng/Haoshi)
        GameEvent::CardsMoved {
            cards: vec![c1, c2],
            from: Zone::Hand(Seat(1)),
            to: Zone::Hand(Seat(2)),
            reason: MoveReason::Obtain,
        },
        // 3. Private SpecialPile (Qianxun) move for Seat(2)
        GameEvent::CardsMoved {
            cards: vec![c2],
            from: Zone::Hand(Seat(2)),
            to: Zone::SpecialPile(Seat(2), SpecialPileKind::Qianxun),
            reason: MoveReason::Rule,
        },
        // 4. DrawPile -> DrawPile (e.g. Guanxing-style deck move): hidden to everyone
        GameEvent::CardsMoved {
            cards: vec![c0],
            from: Zone::DrawPile,
            to: Zone::DrawPile,
            reason: MoveReason::Rule,
        },
        // 5. Public zone move (Hand(Seat(1)) -> DiscardPile): visible to everyone
        GameEvent::CardsMoved {
            cards: vec![c1],
            from: Zone::Hand(Seat(1)),
            to: Zone::DiscardPile,
            reason: MoveReason::Discard,
        },
        // 6. Public equip snatch (EquipmentZone(Seat(1), Weapon) -> Hand(Seat(2))): visible to all
        GameEvent::CardsMoved {
            cards: vec![c1],
            from: Zone::EquipmentZone(Seat(1), EquipSlot::Weapon),
            to: Zone::Hand(Seat(2)),
            reason: MoveReason::Obtain,
        },
        // 7. Hidden CardMoveSkipped (DrawPile -> Hand(Seat(1)))
        GameEvent::CardMoveSkipped {
            card_id: c1,
            expected_from: Zone::DrawPile,
            actual_zone: Zone::Hand(Seat(1)),
            reason: MoveReason::Draw,
        },
        // 8. Dead seat's own private move before Finished must STILL be redacted for dead Seat(4)
        GameEvent::CardsMoved {
            cards: vec![c0],
            from: Zone::Hand(Seat(4)),
            to: Zone::SpecialPile(Seat(4), SpecialPileKind::Qianxun),
            reason: MoveReason::Rule,
        },
    ];

    // Guard audits all 8 seats (including dead Seat(4)) + PublicObserver
    assert!(verify_events_zero_leakage(&state, &events).is_ok());
    assert!(verify_zero_leakage_with_events(&state, &events).is_ok());

    // PublicObserver assertions
    let pub_events = project_events(&state, ViewerScope::PublicObserver, &events);
    assert_eq!(pub_events.len(), events.len());
    assert_eq!(
        pub_events[0],
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::DrawPile,
            to: Zone::Hand(Seat(1)),
            reason: MoveReason::Draw,
        }
    );
    assert_eq!(
        pub_events[1],
        ViewEvent::CardsMoved {
            card_count: 2,
            cards: None,
            from: Zone::Hand(Seat(1)),
            to: Zone::Hand(Seat(2)),
            reason: MoveReason::Obtain,
        }
    );
    assert_eq!(
        pub_events[2],
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::Hand(Seat(2)),
            to: Zone::SpecialPile(Seat(2), SpecialPileKind::Qianxun),
            reason: MoveReason::Rule,
        }
    );
    assert_eq!(
        pub_events[3],
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::DrawPile,
            to: Zone::DrawPile,
            reason: MoveReason::Rule,
        }
    );
    // Public moves keep full CardIds for PublicObserver
    assert_eq!(
        pub_events[4],
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: Some(vec![c1]),
            from: Zone::Hand(Seat(1)),
            to: Zone::DiscardPile,
            reason: MoveReason::Discard,
        }
    );
    assert_eq!(
        pub_events[5],
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: Some(vec![c1]),
            from: Zone::EquipmentZone(Seat(1), EquipSlot::Weapon),
            to: Zone::Hand(Seat(2)),
            reason: MoveReason::Obtain,
        }
    );
    assert_eq!(
        pub_events[6],
        ViewEvent::CardMoveSkipped {
            card_id: None,
            expected_from: Zone::DrawPile,
            actual_zone: Zone::Hand(Seat(1)),
            reason: MoveReason::Draw,
        }
    );

    // Alive Seat(1) sees its own draw, its hand->hand transfer, and its CardMoveSkipped,
    // but NOT Seat(2)'s Qianxun or DrawPile->DrawPile
    let s1_events = project_events(&state, ViewerScope::Seat(Seat(1)), &events);
    assert!(
        matches!(s1_events[0], ViewEvent::CardsMoved { cards: Some(ref v), .. } if v == &vec![c1])
    );
    assert!(
        matches!(s1_events[1], ViewEvent::CardsMoved { cards: Some(ref v), .. } if v == &vec![c1, c2])
    );
    assert!(matches!(
        s1_events[2],
        ViewEvent::CardsMoved {
            cards: None,
            card_count: 1,
            ..
        }
    ));
    assert!(matches!(
        s1_events[3],
        ViewEvent::CardsMoved {
            cards: None,
            card_count: 1,
            ..
        }
    ));
    assert!(
        matches!(s1_events[6], ViewEvent::CardMoveSkipped { card_id: Some(id), .. } if id == c1)
    );

    // Alive Seat(2) sees hand->hand transfer and its own Qianxun, NOT Seat(1)'s draw
    let s2_events = project_events(&state, ViewerScope::Seat(Seat(2)), &events);
    assert!(matches!(
        s2_events[0],
        ViewEvent::CardsMoved {
            cards: None,
            card_count: 1,
            ..
        }
    ));
    assert!(
        matches!(s2_events[1], ViewEvent::CardsMoved { cards: Some(ref v), .. } if v == &vec![c1, c2])
    );
    assert!(
        matches!(s2_events[2], ViewEvent::CardsMoved { cards: Some(ref v), .. } if v == &vec![c2])
    );

    // Alive bystander Seat(3) sees NONE of the hidden moves
    let s3_events = project_events(&state, ViewerScope::Seat(Seat(3)), &events);
    assert!(matches!(
        s3_events[0],
        ViewEvent::CardsMoved { cards: None, .. }
    ));
    assert!(matches!(
        s3_events[1],
        ViewEvent::CardsMoved { cards: None, .. }
    ));
    assert!(matches!(
        s3_events[2],
        ViewEvent::CardsMoved { cards: None, .. }
    ));
    assert!(matches!(
        s3_events[6],
        ViewEvent::CardMoveSkipped { card_id: None, .. }
    ));

    // Dead Seat(4) before Finished sees NONE of the hidden moves (even its own old hand/Qianxun!)
    let s4_events = project_events(&state, ViewerScope::Seat(Seat(4)), &events);
    assert!(matches!(
        s4_events[7],
        ViewEvent::CardsMoved {
            cards: None,
            card_count: 1,
            ..
        }
    ));

    // GodView event projection preserves all CardIds unredacted
    assert_eq!(
        project_god_event(&events[0]),
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: Some(vec![c1]),
            from: Zone::DrawPile,
            to: Zone::Hand(Seat(1)),
            reason: MoveReason::Draw,
        }
    );
    assert_eq!(
        project_event(&state, ViewerScope::Seat(Seat(0)), &events[4]),
        pub_events[4]
    );
}

#[test]
fn real_engine_hidden_card_flows_redact_events_across_skills() {
    use sgs_core::{
        CardAssignment, CardKind, CardSpec, GeneralId, Phase, ScenarioBuilder, SkillId, Suit,
        ViewEvent, ZoneCardPick, project_events, verify_zero_leakage_with_events,
    };

    // 1. Snatch blind hand card: bystander Seat(2) & PublicObserver must NOT see stolen CardId
    let mut snatch = ScenarioBuilder::new(8810)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Snatch)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let snatch_card = snatch.state().zones.hand(Seat(0))[0];
    let victim_card = snatch.state().zones.hand(Seat(1))[0];
    snatch.act(
        Seat(0),
        Action::UseCard {
            cards: vec![snatch_card],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let cz_prompt = snatch.pass_until(|p| matches!(p.kind, PromptKind::ChooseZoneCard { .. }));
    let slot = match cz_prompt.kind {
        PromptKind::ChooseZoneCard { hand_slots, .. } => hand_slots[0],
        other => panic!("expected ChooseZoneCard, got {other:?}"),
    };
    let ev_start = snatch.events().len();
    snatch.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand { slot },
        },
    );
    let _ = snatch.expect_prompt(Seat(0));
    let step_events = &snatch.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(snatch.state(), step_events).is_ok());

    let bystander_ev = project_events(snatch.state(), ViewerScope::Seat(Seat(2)), step_events);
    let moved_by_bystander = bystander_ev
        .iter()
        .find(|e| {
            matches!(
                e,
                ViewEvent::CardsMoved {
                    from: Zone::Hand(Seat(1)),
                    to: Zone::Hand(Seat(0)),
                    ..
                }
            )
        })
        .expect("snatch hand->hand move event emitted");
    assert!(matches!(
        moved_by_bystander,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            ..
        }
    ));
    let actor_ev = project_events(snatch.state(), ViewerScope::Seat(Seat(0)), step_events);
    assert!(actor_ev.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            cards: Some(cs),
            from: Zone::Hand(Seat(1)),
            to: Zone::Hand(Seat(0)),
            ..
        } if cs == &vec![victim_card]
    )));

    // 2. Tuxi (Jie Zhang Liao), Rende (Jie Liu Bei), Yiji (Jie Guo Jia), Dimeng (Lu Su),
    //    Haoshi (Lu Su), Qianxun (Jie Lu Xun), Guanxing (Zhuge Liang)
    // 2a. Tuxi
    let mut tuxi = ScenarioBuilder::new(8811)
        .seat_general(Seat(0), GeneralId(3))
        .enable_all_general_skills()
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Draw)
        .build();
    let ev_start = tuxi.events().len();
    tuxi.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tuxi,
        },
    );
    tuxi.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );
    let p = tuxi.expect_prompt(Seat(0));
    if let PromptKind::ChooseZoneCard { hand_slots, .. } = p.kind {
        tuxi.act(
            Seat(0),
            Action::PickZoneCard {
                pick: ZoneCardPick::Hand {
                    slot: hand_slots[0],
                },
            },
        );
    }
    let _ = tuxi.expect_prompt(Seat(0));
    let tuxi_events = &tuxi.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(tuxi.state(), tuxi_events).is_ok());
    let pub_tuxi = project_events(tuxi.state(), ViewerScope::PublicObserver, tuxi_events);
    assert!(pub_tuxi.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::Hand(Seat(1)),
            to: Zone::Hand(Seat(0)),
            ..
        }
    )));

    // 2b. Rende
    let mut rende = ScenarioBuilder::new(8812)
        .seat_general(Seat(0), GeneralId(8))
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let r_card = rende.state().zones.hand(Seat(0))[0];
    let ev_start = rende.events().len();
    rende.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![r_card],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    let _ = rende.expect_prompt(Seat(0));
    let rende_events = &rende.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(rende.state(), rende_events).is_ok());
    let s3_rende = project_events(rende.state(), ViewerScope::Seat(Seat(3)), rende_events);
    assert!(s3_rende.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::Hand(Seat(0)),
            to: Zone::Hand(Seat(1)),
            ..
        }
    )));

    // 2c. Yiji
    let mut yiji = ScenarioBuilder::new(8813)
        .seat_general(Seat(1), GeneralId(2))
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl = yiji.state().zones.hand(Seat(0))[0];
    yiji.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    yiji.act(Seat(1), Action::Pass);
    let ev_start = yiji.events().len();
    yiji.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );
    let _ = yiji.expect_prompt(Seat(1));
    let y_card = yiji.state().zones.hand(Seat(1))[0];
    yiji.act(
        Seat(1),
        Action::SubmitDistribution {
            assignments: vec![CardAssignment {
                card_id: y_card,
                target: Seat(2),
            }],
        },
    );
    let _ = yiji.expect_prompt(Seat(0));
    let yiji_events = &yiji.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(yiji.state(), yiji_events).is_ok());
    let s3_yiji = project_events(yiji.state(), ViewerScope::Seat(Seat(3)), yiji_events);
    assert!(s3_yiji.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::Hand(Seat(1)),
            to: Zone::Hand(Seat(2)),
            ..
        }
    )));

    // 2d. Dimeng (swap Seat(1) and Seat(2) hands)
    let mut dimeng = ScenarioBuilder::new(8814)
        .seat_general(Seat(0), GeneralId(24))
        .enable_all_general_skills()
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let ev_start = dimeng.events().len();
    dimeng.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Dimeng,
            cards: vec![],
            targets: vec![Seat(1), Seat(2)],
            option: None,
        },
    );
    let _ = dimeng.expect_prompt(Seat(0));
    let dimeng_events = &dimeng.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(dimeng.state(), dimeng_events).is_ok());
    let s0_dimeng = project_events(dimeng.state(), ViewerScope::Seat(Seat(0)), dimeng_events);
    assert!(s0_dimeng.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::Hand(Seat(1)),
            to: Zone::Hand(Seat(2)),
            ..
        }
    )));

    // 2e. Haoshi (Lu Su gives half hand to lowest-hand seat)
    let mut haoshi = ScenarioBuilder::new(8815)
        .seat_general(Seat(0), GeneralId(24))
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(1), &[])
        .start_at(Seat(0), Phase::Draw)
        .build();
    let ev_start = haoshi.events().len();
    haoshi.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Haoshi,
        },
    );
    let hp = haoshi.expect_prompt(Seat(0));
    let (h_cards, h_target) = match hp.kind {
        PromptKind::DistributeCards {
            cards,
            eligible_targets,
            min_assign,
            ..
        } => (
            cards
                .iter()
                .take(usize::from(min_assign))
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            eligible_targets[0],
        ),
        other => panic!("expected Haoshi DistributeCards, got {other:?}"),
    };
    haoshi.act(
        Seat(0),
        Action::SubmitDistribution {
            assignments: h_cards
                .into_iter()
                .map(|card_id| CardAssignment {
                    card_id,
                    target: h_target,
                })
                .collect(),
        },
    );
    let _ = haoshi.expect_prompt(Seat(0));
    let haoshi_events = &haoshi.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(haoshi.state(), haoshi_events).is_ok());
    let pub_haoshi = project_events(haoshi.state(), ViewerScope::PublicObserver, haoshi_events);
    assert!(pub_haoshi.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            cards: None,
            from: Zone::Hand(Seat(0)),
            to: Zone::Hand(t),
            ..
        } if *t == h_target
    )));

    // 2f. Qianxun hidden special pile (Jie Lu Xun puts hand into Qianxun on Snatch)
    let mut qx = ScenarioBuilder::new(8816)
        .seat_general(Seat(1), GeneralId(22))
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Snatch)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sn = qx.state().zones.hand(Seat(0))[0];
    let ev_start = qx.events().len();
    qx.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sn],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = qx.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    qx.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Qianxun,
        },
    );
    let _ = qx.pass_until(|p| p.seat == Seat(0) && matches!(p.kind, PromptKind::PlayPhase { .. }));
    let qx_events = &qx.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(qx.state(), qx_events).is_ok());
    let s0_qx = project_events(qx.state(), ViewerScope::Seat(Seat(0)), qx_events);
    assert!(s0_qx.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::Hand(Seat(1)),
            to: Zone::SpecialPile(Seat(1), SpecialPileKind::Qianxun),
            ..
        }
    )));
    let s1_qx = project_events(qx.state(), ViewerScope::Seat(Seat(1)), qx_events);
    assert!(s1_qx.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: Some(_),
            from: Zone::Hand(Seat(1)),
            to: Zone::SpecialPile(Seat(1), SpecialPileKind::Qianxun),
            ..
        }
    )));
    // Also verify Qianxun return at TurnEnd does not leak CardId to Seat(0)
    let ret_start = qx.events().len();
    qx.act(Seat(0), Action::EndPlayPhase);
    let _ = qx.pass_until(|p| p.seat == Seat(1));
    let ret_events = &qx.events()[ret_start..];
    assert!(verify_zero_leakage_with_events(qx.state(), ret_events).is_ok());
    let s0_ret = project_events(qx.state(), ViewerScope::Seat(Seat(0)), ret_events);
    assert!(s0_ret.iter().any(|e| matches!(
        e,
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: None,
            from: Zone::SpecialPile(Seat(1), SpecialPileKind::Qianxun),
            to: Zone::Hand(Seat(1)),
            ..
        }
    )));

    // 2g. Guanxing (Zhuge Liang) does not leak draw-pile cards to other seats
    let mut gx = ScenarioBuilder::new(8817)
        .seat_general(Seat(0), GeneralId(13))
        .enable_all_general_skills()
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();
    let ev_start = gx.events().len();
    gx.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing,
        },
    );
    let gx_p = gx.expect_prompt(Seat(0));
    let gx_ids: Vec<CardId> = match gx_p.kind {
        PromptKind::GuanxingArrange { cards } => cards.iter().map(|c| c.id).collect(),
        other => panic!("expected GuanxingArrange, got {other:?}"),
    };
    gx.act(
        Seat(0),
        Action::SubmitGuanxing {
            top: gx_ids[..1].to_vec(),
            bottom: gx_ids[1..].to_vec(),
        },
    );
    let _ = gx.expect_prompt(Seat(0));
    let gx_events = &gx.events()[ev_start..];
    assert!(verify_zero_leakage_with_events(gx.state(), gx_events).is_ok());
}

#[test]
fn respond_card_emits_authoritative_hints_reasons_and_honors_hand_ban() {
    use sgs_core::{
        Action, CardId, CardKind, CardSpec, CardView, ChooseOptionReason, EquipSlot,
        EquipZoneCardView, GeneralId, Phase, PromptKind, PromptOption, PromptOptionKey,
        RespondReason, RespondSkillHint, ScenarioBuilder, Seat, SkillId, SkillSource, Suit,
        ViewerScope, ZoneCardPick, project_view, validate_action, verify_zero_leakage,
    };

    // 1. Slash -> Jink window: physical Jink + Longdan (Slash -> Jink) + Qingguo (Black -> Jink)
    let mut slash_run = ScenarioBuilder::new(5901)
        .seat_general(Seat(0), GeneralId(0)) // Jie Caocao
        .seat_general(Seat(1), GeneralId(11)) // Jie Zhaoyun (Longdan)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::FireSlash, Suit::Heart),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash_id = slash_run.state().zones.hand(Seat(0))[0];
    let s1_hand: Vec<CardId> = slash_run.state().zones.hand(Seat(1)).to_vec();
    let jink_id = s1_hand[0];
    let fire_slash_id = s1_hand[1];
    slash_run.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_id],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = slash_run.expect_prompt(Seat(1));
    let view = project_view(slash_run.state(), ViewerScope::Seat(Seat(1)));
    assert!(verify_zero_leakage(slash_run.state()).is_ok());
    let prompt = view.my_prompt.as_ref().expect("Seat(1) RespondCard prompt");
    match &prompt.kind {
        PromptKind::RespondCard {
            reason,
            selectable_cards,
            usable_skills,
            ..
        } => {
            assert_eq!(*reason, RespondReason::Slash);
            assert_eq!(selectable_cards, &vec![jink_id]);
            assert_eq!(
                usable_skills,
                &vec![RespondSkillHint {
                    skill_id: SkillId::Longdan,
                    source: SkillSource::General,
                    equip_slot: None,
                    output_kind: CardKind::Jink,
                    card_count: 1,
                    eligible_cards: vec![fire_slash_id],
                }]
            );
            assert!(
                validate_action(
                    slash_run.state(),
                    prompt,
                    &Action::SubmitResponse {
                        cards: vec![fire_slash_id],
                        as_card: Some(CardKind::Jink),
                        skill_id: Some(SkillId::Longdan),
                    }
                )
                .is_ok()
            );
        }
        other => panic!("expected RespondCard, got {other:?}"),
    }

    // 2. Duel -> Slash window with Spear + Wusheng under normal state and under Hand Ban
    let mut duel_run = ScenarioBuilder::new(5902)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(9)) // Jie Guanyu (Wusheng)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Duel, Suit::Spade)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Spear, Suit::Spade))
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .start_at(Seat(0), Phase::Play)
        .build();
    let duel_id = duel_run.state().zones.hand(Seat(0))[0];
    let s1_slash = duel_run.state().zones.hand(Seat(1))[0];
    let s1_peach = duel_run.state().zones.hand(Seat(1))[1];
    let s1_chitu = duel_run
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");
    duel_run.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel_id],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = duel_run.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    reason: RespondReason::Duel,
                    ..
                }
            )
    });
    let v_normal = project_view(duel_run.state(), ViewerScope::Seat(Seat(1)));
    assert!(!v_normal.seats[1].hand_cards_banned);
    match &v_normal.my_prompt.as_ref().unwrap().kind {
        PromptKind::RespondCard {
            reason,
            selectable_cards,
            usable_skills,
            ..
        } => {
            assert_eq!(*reason, RespondReason::Duel);
            assert_eq!(selectable_cards, &vec![s1_slash]);
            assert!(usable_skills.iter().any(|h| {
                h.skill_id == SkillId::Spear
                    && h.source == SkillSource::Equipment
                    && h.equip_slot == Some(EquipSlot::Weapon)
                    && h.output_kind == CardKind::Slash
                    && h.card_count == 2
                    && h.eligible_cards == vec![s1_slash, s1_peach]
            }));
            assert!(usable_skills.iter().any(|h| {
                h.skill_id == SkillId::Wusheng
                    && h.output_kind == CardKind::Slash
                    && h.card_count == 1
                    && h.eligible_cards == vec![s1_peach, s1_chitu]
            }));
        }
        other => panic!("expected RespondCard Duel, got {other:?}"),
    }

    // Now apply Hand Ban (leaving skills unsealed): Hand cards & Spear must vanish, Red Equip Wusheng stays!
    duel_run.state_mut().players[1].hand_cards_banned_until_turn_end = true;
    let v_banned = project_view(duel_run.state(), ViewerScope::Seat(Seat(1)));
    assert!(v_banned.seats[1].hand_cards_banned);
    assert!(verify_zero_leakage(duel_run.state()).is_ok());
    let banned_prompt = v_banned.my_prompt.as_ref().unwrap();
    match &banned_prompt.kind {
        PromptKind::RespondCard {
            reason,
            selectable_cards,
            usable_skills,
            ..
        } => {
            assert_eq!(*reason, RespondReason::Duel);
            assert!(
                selectable_cards.is_empty(),
                "Hand Ban must exclude physical hand cards"
            );
            assert!(
                !usable_skills.iter().any(|h| h.skill_id == SkillId::Spear),
                "Hand Ban must exclude HandOnly Spear"
            );
            assert_eq!(
                usable_skills,
                &vec![RespondSkillHint {
                    skill_id: SkillId::Wusheng,
                    source: SkillSource::General,
                    equip_slot: None,
                    output_kind: CardKind::Slash,
                    card_count: 1,
                    eligible_cards: vec![s1_chitu],
                }]
            );
            assert!(
                validate_action(
                    duel_run.state(),
                    banned_prompt,
                    &Action::SubmitResponse {
                        cards: vec![s1_slash],
                        as_card: None,
                        skill_id: None,
                    }
                )
                .is_err()
            );
            assert!(
                validate_action(
                    duel_run.state(),
                    banned_prompt,
                    &Action::SubmitResponse {
                        cards: vec![s1_chitu],
                        as_card: Some(CardKind::Slash),
                        skill_id: Some(SkillId::Wusheng),
                    }
                )
                .is_ok()
            );
        }
        other => panic!("expected RespondCard Duel under Hand Ban, got {other:?}"),
    }

    // 3. Hujia reason when Wei ally responds for Lord Cao Cao
    let mut hujia_run = ScenarioBuilder::new(5903)
        .seat_general(Seat(0), GeneralId(0)) // Lord Cao Cao (Hujia)
        .seat_general(Seat(1), GeneralId(1)) // Wei ally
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
    let atk_slash = hujia_run.state().zones.hand(Seat(2))[0];
    hujia_run.act(
        Seat(2),
        Action::UseCard {
            cards: vec![atk_slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    hujia_run.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Hujia,
        },
    );
    let _ = hujia_run.expect_prompt(Seat(1));
    let hujia_view = project_view(hujia_run.state(), ViewerScope::Seat(Seat(1)));
    assert!(verify_zero_leakage(hujia_run.state()).is_ok());
    match &hujia_view.my_prompt.as_ref().unwrap().kind {
        PromptKind::RespondCard { reason, .. } => assert_eq!(*reason, RespondReason::Hujia),
        other => panic!("expected Hujia RespondCard, got {other:?}"),
    }

    // 4. Nullification (Kanpo) & Dying (Jijiu) reasons
    let mut null_run = ScenarioBuilder::new(5904)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(15)) // Wolong Zhuge (Kanpo)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::ExNihilo, Suit::Heart)],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let ex_id = null_run.state().zones.hand(Seat(0))[0];
    let s1_black = null_run.state().zones.hand(Seat(1))[0];
    null_run.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ex_id],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = null_run.pass_until(|p| p.seat == Seat(1));
    let null_view = project_view(null_run.state(), ViewerScope::Seat(Seat(1)));
    match &null_view.my_prompt.as_ref().unwrap().kind {
        PromptKind::RespondCard {
            reason,
            selectable_cards,
            usable_skills,
            ..
        } => {
            assert_eq!(*reason, RespondReason::Nullification);
            assert!(selectable_cards.is_empty());
            assert_eq!(
                usable_skills,
                &vec![RespondSkillHint {
                    skill_id: SkillId::Kanpo,
                    source: SkillSource::General,
                    equip_slot: None,
                    output_kind: CardKind::Nullification,
                    card_count: 1,
                    eligible_cards: vec![s1_black],
                }]
            );
        }
        other => panic!("expected Nullification RespondCard, got {other:?}"),
    }

    // 5. ChooseZoneCard carries EquipZoneCardView { slot, card } & ChooseOption carries PromptOptionKey
    let mut zone_run = ScenarioBuilder::new(5905)
        .seat_general(Seat(0), GeneralId(20)) // Jie Zhouyu (Fanjian)
        .seat_general(Seat(1), GeneralId(0))
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Dismantlement, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
            ],
        )
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::EightDiagram, Suit::Spade),
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let dism_id = zone_run.state().zones.hand(Seat(0))[0];
    let armor_id = zone_run
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();
    zone_run.act(
        Seat(0),
        Action::UseCard {
            cards: vec![dism_id],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = zone_run.pass_until(|p| matches!(p.kind, PromptKind::ChooseZoneCard { .. }));
    let zone_view = project_view(zone_run.state(), ViewerScope::Seat(Seat(0)));
    assert!(verify_zero_leakage(zone_run.state()).is_ok());
    match &zone_view.my_prompt.as_ref().unwrap().kind {
        PromptKind::ChooseZoneCard { equips, .. } => {
            assert_eq!(
                equips,
                &vec![EquipZoneCardView {
                    slot: EquipSlot::Armor,
                    card: CardView::from_card_id(armor_id),
                }]
            );
        }
        other => panic!("expected ChooseZoneCard, got {other:?}"),
    }
    zone_run.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );
    let fanjian_card = zone_run.state().zones.hand(Seat(0))[0];
    zone_run.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Fanjian,
            cards: vec![fanjian_card],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    let _ = zone_run.expect_prompt(Seat(1));
    let opt_view = project_view(zone_run.state(), ViewerScope::Seat(Seat(1)));
    match &opt_view.my_prompt.as_ref().unwrap().kind {
        PromptKind::ChooseOption { reason, options } => {
            assert_eq!(*reason, ChooseOptionReason::FanjianChoice);
            assert_eq!(
                options,
                &vec![
                    PromptOption {
                        index: 0,
                        key: PromptOptionKey::ShowAndDiscardSuit,
                    },
                    PromptOption {
                        index: 1,
                        key: PromptOptionKey::LoseHp,
                    },
                ]
            );
        }
        other => panic!("expected ChooseOption FanjianChoice, got {other:?}"),
    }
}

#[test]
fn seat_public_view_exposes_max_hand_size_and_masks_during_drafting() {
    use sgs_core::{
        Action, GameState, GeneralId, MatchConfig, NoopSink, Phase, PromptKind, ScenarioBuilder,
        Seat, StepOutcome, ViewerScope, apply_action, project_view, step_until_decision,
        verify_zero_leakage,
    };

    // 1. During Drafting (OthersPick), hidden seats must mask max_hand_size to 0.
    let mut draft_state = GameState::new_match(MatchConfig::standard_eight_player(), 5906);
    let mut noop = NoopSink;
    let lord_prompt = match step_until_decision(&mut draft_state, &mut noop) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected DraftLord, got {other:?}"),
    };
    let lord_pick = match lord_prompt.kind {
        PromptKind::DraftLord { candidates } => candidates[0],
        other => panic!("expected DraftLord, got {other:?}"),
    };
    apply_action(
        &mut draft_state,
        Action::PickGeneral {
            general_id: lord_pick,
        },
        &mut noop,
    )
    .unwrap();
    let _ = step_until_decision(&mut draft_state, &mut noop);
    assert!(verify_zero_leakage(&draft_state).is_ok());
    let pub_view = project_view(&draft_state, ViewerScope::PublicObserver);
    assert!(pub_view.seats[0].max_hand_size > 0);
    for (s, sv) in pub_view.seats.iter().enumerate().skip(1) {
        assert_eq!(
            sv.max_hand_size, 0,
            "undrafted seat {s} must mask max_hand_size to 0"
        );
    }

    // 2. Playing phase: Yingzi (max_hp), Xueyi (+2 per other alive Qun), and turn delta.
    let mut play_run = ScenarioBuilder::new(5907)
        .seat_general(Seat(0), GeneralId(29)) // Lord Yuanshao (Xueyi, Qun)
        .seat_general(Seat(1), GeneralId(20)) // Jie Zhouyu (Yingzi, Wu)
        .seat_general(Seat(2), GeneralId(26)) // Huatuo (Qun)
        .seat_general(Seat(3), GeneralId(27)) // Jie Lvbu (Qun)
        .seat_hp(Seat(0), 2, 5)
        .seat_hp(Seat(1), 1, 3)
        .enable_all_general_skills()
        .start_at(Seat(0), Phase::Play)
        .build();
    play_run.state_mut().players[1].hand_limit_turn_delta = 1;
    let view = project_view(play_run.state(), ViewerScope::Seat(Seat(0)));
    // Lord Yuanshao: hp=2 + Xueyi (2 other alive Qun * 2 = 4) => 6
    assert_eq!(view.seats[0].max_hand_size, 6);
    // Jie Zhouyu: Yingzi base = max_hp (3) + turn_delta (1) => 4 (even though hp=1)
    assert_eq!(view.seats[1].max_hand_size, 4);
}

#[test]
fn respond_card_covers_all_reasons_and_remaining_conversions() {
    use sgs_core::{
        Action, CardKind, CardSpec, EquipSlot, GeneralId, Phase, PromptKind, RespondReason,
        RespondSkillHint, ScenarioBuilder, Seat, SkillId, SkillSource, Suit, ViewerScope,
        project_view, validate_action, verify_zero_leakage,
    };

    // 1. SavageAssault + Longdan (Jink -> Slash)
    let mut sa = ScenarioBuilder::new(5911)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(11)) // Jie Zhaoyun (Longdan)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::SavageAssault, Suit::Spade)],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sa_card = sa.state().zones.hand(Seat(0))[0];
    let s1_jink = sa.state().zones.hand(Seat(1))[0];
    sa.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sa_card],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = sa.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    reason: RespondReason::SavageAssault,
                    ..
                }
            )
    });
    let v_sa = project_view(sa.state(), ViewerScope::Seat(Seat(1)));
    assert!(verify_zero_leakage(sa.state()).is_ok());
    let p_sa = v_sa.my_prompt.as_ref().unwrap();
    match &p_sa.kind {
        PromptKind::RespondCard {
            reason,
            selectable_cards,
            usable_skills,
            ..
        } => {
            assert_eq!(*reason, RespondReason::SavageAssault);
            assert!(selectable_cards.is_empty());
            assert_eq!(
                usable_skills,
                &vec![RespondSkillHint {
                    skill_id: SkillId::Longdan,
                    source: SkillSource::General,
                    equip_slot: None,
                    output_kind: CardKind::Slash,
                    card_count: 1,
                    eligible_cards: vec![s1_jink],
                }]
            );
            assert!(
                validate_action(
                    sa.state(),
                    p_sa,
                    &Action::SubmitResponse {
                        cards: vec![s1_jink],
                        as_card: Some(CardKind::Slash),
                        skill_id: Some(SkillId::Longdan),
                    }
                )
                .is_ok()
            );
        }
        other => panic!("expected SavageAssault RespondCard, got {other:?}"),
    }

    // 2. ArcheryAttack + Qingguo (Black Hand -> Jink)
    let mut aa = ScenarioBuilder::new(5912)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(4)) // Jie Zhenji (Qingguo)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::ArcheryAttack, Suit::Heart)],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let aa_card = aa.state().zones.hand(Seat(0))[0];
    let s1_black = aa.state().zones.hand(Seat(1))[0];
    aa.act(
        Seat(0),
        Action::UseCard {
            cards: vec![aa_card],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = aa.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    reason: RespondReason::ArcheryAttack,
                    ..
                }
            )
    });
    let v_aa = project_view(aa.state(), ViewerScope::Seat(Seat(1)));
    let p_aa = v_aa.my_prompt.as_ref().unwrap();
    match &p_aa.kind {
        PromptKind::RespondCard {
            reason,
            usable_skills,
            ..
        } => {
            assert_eq!(*reason, RespondReason::ArcheryAttack);
            assert_eq!(
                usable_skills,
                &vec![RespondSkillHint {
                    skill_id: SkillId::Qingguo,
                    source: SkillSource::General,
                    equip_slot: None,
                    output_kind: CardKind::Jink,
                    card_count: 1,
                    eligible_cards: vec![s1_black],
                }]
            );
        }
        other => panic!("expected ArcheryAttack RespondCard, got {other:?}"),
    }

    // 3. Collateral -> RespondReason::Collateral
    let mut col = ScenarioBuilder::new(5913)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(18))
        .seat_general(Seat(2), GeneralId(19))
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Collateral, Suit::Club)],
        )
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::QinggangSword, Suit::Spade),
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let col_card = col.state().zones.hand(Seat(0))[0];
    col.act(
        Seat(0),
        Action::UseCard {
            cards: vec![col_card],
            targets: vec![Seat(1), Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = col.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    reason: RespondReason::Collateral,
                    ..
                }
            )
    });
    let v_col = project_view(col.state(), ViewerScope::Seat(Seat(1)));
    assert!(matches!(
        v_col.my_prompt.as_ref().unwrap().kind,
        PromptKind::RespondCard {
            reason: RespondReason::Collateral,
            ..
        }
    ));

    // 4. Blade -> RespondReason::Blade
    let mut blade = ScenarioBuilder::new(5914)
        .seat_general(Seat(0), GeneralId(18))
        .seat_general(Seat(1), GeneralId(19))
        .enable_all_general_skills()
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Blade, Suit::Spade))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0_slash1 = blade.state().zones.hand(Seat(0))[0];
    let s0_slash2 = blade.state().zones.hand(Seat(0))[1];
    let s1_jink2 = blade.state().zones.hand(Seat(1))[0];
    blade.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s0_slash1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    blade.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![s1_jink2],
            as_card: None,
            skill_id: None,
        },
    );
    blade.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Blade,
        },
    );
    let _ = blade.expect_prompt(Seat(0));
    let v_blade = project_view(blade.state(), ViewerScope::Seat(Seat(0)));
    match &v_blade.my_prompt.as_ref().unwrap().kind {
        PromptKind::RespondCard {
            reason,
            selectable_cards,
            ..
        } => {
            assert_eq!(*reason, RespondReason::Blade);
            assert_eq!(selectable_cards, &vec![s0_slash2]);
        }
        other => panic!("expected Blade RespondCard, got {other:?}"),
    }

    // 5. Luanwu -> RespondReason::Luanwu
    let mut lw = ScenarioBuilder::new(5915)
        .seat_general(Seat(0), GeneralId(31)) // Jia Xu (Luanwu)
        .seat_general(Seat(1), GeneralId(18))
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    lw.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Luanwu,
            cards: vec![],
            targets: vec![],
            option: None,
        },
    );
    lw.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(0)],
        },
    );
    let _ = lw.expect_prompt(Seat(1));
    let v_lw = project_view(lw.state(), ViewerScope::Seat(Seat(1)));
    assert!(matches!(
        v_lw.my_prompt.as_ref().unwrap().kind,
        PromptKind::RespondCard {
            reason: RespondReason::Luanwu,
            ..
        }
    ));

    // 6. Dying + Jijiu (Red Equip -> Peach outside own turn)
    let mut dying = ScenarioBuilder::new(5916)
        .seat_general(Seat(0), GeneralId(18))
        .seat_general(Seat(1), GeneralId(26)) // Huatuo (Jijiu)
        .seat_hp(Seat(1), 1, 3)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .start_at(Seat(0), Phase::Play)
        .build();
    let d_slash = dying.state().zones.hand(Seat(0))[0];
    let h_chitu = dying
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .unwrap();
    dying.act(
        Seat(0),
        Action::UseCard {
            cards: vec![d_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = dying.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    reason: RespondReason::Dying,
                    ..
                }
            )
    });
    let v_dying = project_view(dying.state(), ViewerScope::Seat(Seat(1)));
    let p_dying = v_dying.my_prompt.as_ref().unwrap();
    match &p_dying.kind {
        PromptKind::RespondCard {
            reason,
            usable_skills,
            ..
        } => {
            assert_eq!(*reason, RespondReason::Dying);
            assert_eq!(
                usable_skills,
                &vec![RespondSkillHint {
                    skill_id: SkillId::Jijiu,
                    source: SkillSource::General,
                    equip_slot: None,
                    output_kind: CardKind::Peach,
                    card_count: 1,
                    eligible_cards: vec![h_chitu],
                }]
            );
            assert!(
                validate_action(
                    dying.state(),
                    p_dying,
                    &Action::SubmitResponse {
                        cards: vec![h_chitu],
                        as_card: Some(CardKind::Peach),
                        skill_id: Some(SkillId::Jijiu),
                    }
                )
                .is_ok()
            );
        }
        other => panic!("expected Dying RespondCard, got {other:?}"),
    }

    // 7. Jijiang -> RespondReason::Jijiang
    let mut jj = ScenarioBuilder::new(5917)
        .seat_general(Seat(0), GeneralId(8)) // Lord Liu Bei (Jijiang)
        .seat_general(Seat(1), GeneralId(9)) // Shu ally
        .seat_general(Seat(2), GeneralId(18))
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    jj.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Jijiang,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    let _ = jj.expect_prompt(Seat(1));
    let v_jj = project_view(jj.state(), ViewerScope::Seat(Seat(1)));
    assert!(matches!(
        v_jj.my_prompt.as_ref().unwrap().kind,
        PromptKind::RespondCard {
            reason: RespondReason::Jijiang,
            ..
        }
    ));
}

#[test]
fn play_phase_usable_skill_hints_encode_authoritative_dynamic_constraints_and_immunities() {
    use sgs_core::{
        Action, CardId, CardKind, CardSpec, CardTargetCapOverride, EquipSlot, GeneralId, Phase,
        PromptKind, RangeBypassRule, ScenarioBuilder, Seat, SkillCardCountRule, SkillId,
        SkillOptionHint, SkillSource, SkillWireKind, Suit, TianyiState, UsableSkillHint,
        ViewerScope, project_view, validate_action, verify_zero_leakage,
    };

    fn find_skill(prompt: &sgs_core::Prompt, sid: SkillId) -> &UsableSkillHint {
        match &prompt.kind {
            PromptKind::PlayPhase { usable_skills, .. } => usable_skills
                .iter()
                .find(|h| h.skill_id == sid)
                .unwrap_or_else(|| panic!("expected {sid:?} in usable_skills: {usable_skills:?}")),
            other => panic!("expected PlayPhase, got {other:?}"),
        }
    }

    // 1. Wusheng: Diamond vs Heart range_bypass (AnyCardDiamond), Kongcheng immunity,
    //    Halberd + sole Hand card vs Red Equip card_target_cap_override, and Hand Ban.
    let mut ws = ScenarioBuilder::new(6201)
        .seat_general(Seat(0), GeneralId(9)) // Jie Guanyu (Wusheng)
        .seat_general(Seat(1), GeneralId(13)) // Zhuge Liang (Kongcheng)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::Halberd, Suit::Diamond),
        )
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_hand(Seat(1), &[]) // Kongcheng active -> immune to Slash!
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = ws.expect_prompt(Seat(0));
    // equipping DefensiveHorse (+1) on Seat(4) + removing Chitu? Let's test two subcases:
    // Subcase 1a: Halberd + sole Hand card (Diamond Jink) + Red Equip (Chitu Heart + Halberd Diamond)
    //             -> Seat(1) excluded by Kongcheng; selecting sole Hand card gets max_targets = 3,
    //                selecting Equip card gets max_targets = 1!
    let ws_hand0 = ws.state().zones.hand(Seat(0))[0];
    let ws_chitu = ws
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .unwrap();
    let ws_halberd = ws.state().zones.equip(Seat(0), EquipSlot::Weapon).unwrap();
    let view = project_view(ws.state(), ViewerScope::Seat(Seat(0)));
    assert!(verify_zero_leakage(ws.state()).is_ok());
    let prompt = view.my_prompt.as_ref().unwrap();
    let hint = find_skill(prompt, SkillId::Wusheng);
    assert_eq!(hint.wire_kind, SkillWireKind::UseCard);
    assert_eq!(hint.output_kind, Some(CardKind::Slash));
    assert_eq!(hint.min_cards, 1);
    assert_eq!(hint.max_cards, 1);
    assert_eq!(hint.card_count_rule, SkillCardCountRule::Fixed);
    assert_eq!(hint.eligible_cards, vec![ws_hand0, ws_halberd, ws_chitu]);
    assert!(
        !hint.valid_targets.contains(&Seat(1)),
        "Kongcheng Zhuge Liang must be excluded from Wusheng targets"
    );
    assert_eq!(hint.min_targets, 1);
    assert_eq!(hint.max_targets, 1);
    assert_eq!(
        hint.card_target_cap_override,
        Some(CardTargetCapOverride {
            card_id: ws_hand0,
            max_targets: 3,
        })
    );
    // Validate 3 targets with sole hand card succeeds, 2 targets with Chitu fails!
    assert!(
        validate_action(
            ws.state(),
            prompt,
            &Action::UseCard {
                cards: vec![ws_hand0],
                targets: vec![Seat(2), Seat(3), Seat(4)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Wusheng),
            }
        )
        .is_ok()
    );
    assert!(
        validate_action(
            ws.state(),
            prompt,
            &Action::UseCard {
                cards: vec![ws_chitu],
                targets: vec![Seat(2), Seat(3)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Wusheng),
            }
        )
        .is_err()
    );

    // Subcase 1b: Hand Ban on Wusheng -> hand card excluded, Red Equip cards preserved, no Halberd override.
    ws.state_mut().players[0].hand_cards_banned_until_turn_end = true;
    let view_hb = project_view(ws.state(), ViewerScope::Seat(Seat(0)));
    assert!(verify_zero_leakage(ws.state()).is_ok());
    let prompt_hb = view_hb.my_prompt.as_ref().unwrap();
    let hint_hb = find_skill(prompt_hb, SkillId::Wusheng);
    assert_eq!(hint_hb.eligible_cards, vec![ws_halberd, ws_chitu]);
    assert_eq!(hint_hb.card_target_cap_override, None);
    assert_eq!(hint_hb.max_targets, 1);

    // Subcase 1c: Unarmed Wusheng with Heart + Diamond cards -> AnyCardDiamond unlocks out-of-range seats.
    let mut ws_range = ScenarioBuilder::new(6202)
        .seat_general(Seat(0), GeneralId(9)) // Jie Guanyu (Wusheng)
        .seat_general(Seat(1), GeneralId(13)) // Zhuge Liang (Kongcheng)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Peach, Suit::Diamond),
            ],
        )
        .seat_hand(Seat(1), &[]) // Kongcheng
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = ws_range.expect_prompt(Seat(0));
    let v_wsr = project_view(ws_range.state(), ViewerScope::Seat(Seat(0)));
    let p_wsr = v_wsr.my_prompt.as_ref().unwrap();
    let h_wsr = find_skill(p_wsr, SkillId::Wusheng);
    assert_eq!(h_wsr.range_bypass, RangeBypassRule::AnyCardDiamond);
    assert_eq!(h_wsr.valid_targets, vec![Seat(7)]); // Seat(1) is Kongcheng, only Seat(7) in unarmed range 1
    assert!(h_wsr.range_bypass_targets.contains(&Seat(4)));
    assert!(!h_wsr.range_bypass_targets.contains(&Seat(1)));
    let diamond_card = ws_range.state().zones.hand(Seat(0))[1];
    assert!(
        validate_action(
            ws_range.state(),
            p_wsr,
            &Action::UseCard {
                cards: vec![diamond_card],
                targets: vec![Seat(4)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Wusheng),
            }
        )
        .is_ok()
    );

    // 2. Spear under Tianyi (NOT won vs Won) and Zhaxiang (bonus == 0 vs bonus > 0)
    let mut sp_ty = ScenarioBuilder::new(6203)
        .seat_general(Seat(0), GeneralId(25)) // Taishici (Tianyi)
        .enable_all_general_skills()
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Spear, Suit::Spade))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Alcohol, Suit::Spade),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = sp_ty.expect_prompt(Seat(0));
    // Tianyi NOT won -> range_bypass MUST be Never and max_targets == 1!
    let v_sp0 = project_view(sp_ty.state(), ViewerScope::Seat(Seat(0)));
    let h_sp0 = find_skill(v_sp0.my_prompt.as_ref().unwrap(), SkillId::Spear);
    assert_eq!(h_sp0.source, SkillSource::Equipment);
    assert_eq!(h_sp0.equip_slot, Some(EquipSlot::Weapon));
    assert_eq!(h_sp0.range_bypass, RangeBypassRule::Never);
    assert!(h_sp0.range_bypass_targets.is_empty());
    assert_eq!(h_sp0.max_targets, 1);
    assert!(!h_sp0.valid_targets.contains(&Seat(4))); // Spear range is 3, dist(0,4)=4

    // Tianyi Won -> range_bypass == Always, Seat(4) in range_bypass_targets, max_targets == 2!
    sp_ty.state_mut().players[0].tianyi_state = TianyiState::Won;
    let v_sp1 = project_view(sp_ty.state(), ViewerScope::Seat(Seat(0)));
    let p_sp1 = v_sp1.my_prompt.as_ref().unwrap();
    let h_sp1 = find_skill(p_sp1, SkillId::Spear);
    assert_eq!(h_sp1.range_bypass, RangeBypassRule::Always);
    assert_eq!(h_sp1.range_bypass_targets, vec![Seat(4)]);
    assert_eq!(h_sp1.max_targets, 2);
    let sp_cards = sp_ty.state().zones.hand(Seat(0)).to_vec();
    assert!(
        validate_action(
            sp_ty.state(),
            p_sp1,
            &Action::UseCard {
                cards: sp_cards,
                targets: vec![Seat(1), Seat(4)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Spear),
            }
        )
        .is_ok()
    );

    // Zhaxiang without bonus vs with bonus on Spear (2 Red + 1 Black)
    let mut sp_zx = ScenarioBuilder::new(6204)
        .seat_general(Seat(0), GeneralId(19)) // Jie Huanggai (Zhaxiang)
        .enable_all_general_skills()
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Spear, Suit::Spade))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Peach, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = sp_zx.expect_prompt(Seat(0));
    let v_zx0 = project_view(sp_zx.state(), ViewerScope::Seat(Seat(0)));
    let h_zx0 = find_skill(v_zx0.my_prompt.as_ref().unwrap(), SkillId::Spear);
    assert_eq!(h_zx0.range_bypass, RangeBypassRule::Never);
    assert!(h_zx0.range_bypass_targets.is_empty());

    sp_zx.state_mut().players[0].zhaxiang_slash_bonus = 1;
    let v_zx1 = project_view(sp_zx.state(), ViewerScope::Seat(Seat(0)));
    let h_zx1 = find_skill(v_zx1.my_prompt.as_ref().unwrap(), SkillId::Spear);
    assert_eq!(h_zx1.range_bypass, RangeBypassRule::AllCardsRed);
    assert_eq!(h_zx1.range_bypass_targets, vec![Seat(4)]);

    // 3. Qixi (Black Hand + Black Equip, Weimu + Qicai immunities, Hand Ban preserves Black Equip)
    let mut qx = ScenarioBuilder::new(6205)
        .seat_general(Seat(0), GeneralId(18)) // Jie Ganning (Qixi)
        .seat_general(Seat(1), GeneralId(31)) // Jia Xu (Weimu)
        .seat_general(Seat(2), GeneralId(14)) // Jie Huang Yueying (Qicai)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Spear, Suit::Spade))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(2), &[])
        .seat_equip(
            Seat(2),
            CardSpec::with_suit(CardKind::EightDiagram, Suit::Spade),
        ) // Qicai protects Armor!
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = qx.expect_prompt(Seat(0));
    let qx_hand = qx.state().zones.hand(Seat(0))[0];
    let qx_spear = qx.state().zones.equip(Seat(0), EquipSlot::Weapon).unwrap();
    let v_qx = project_view(qx.state(), ViewerScope::Seat(Seat(0)));
    let h_qx = find_skill(v_qx.my_prompt.as_ref().unwrap(), SkillId::Qixi);
    assert_eq!(h_qx.eligible_cards, vec![qx_hand, qx_spear]);
    assert!(!h_qx.valid_targets.contains(&Seat(1)), "Weimu blocks Qixi");
    assert!(
        !h_qx.valid_targets.contains(&Seat(2)),
        "Qicai protects armor-only Huang Yueying from Qixi"
    );
    assert!(h_qx.valid_targets.contains(&Seat(3)));

    qx.state_mut().players[0].hand_cards_banned_until_turn_end = true;
    let v_qx_hb = project_view(qx.state(), ViewerScope::Seat(Seat(0)));
    let h_qx_hb = find_skill(v_qx_hb.my_prompt.as_ref().unwrap(), SkillId::Qixi);
    assert_eq!(h_qx_hb.eligible_cards, vec![qx_spear]);

    // 4. Lianhuan: can_recast = true, Weimu Jia Xu excluded from valid_targets
    let mut lh = ScenarioBuilder::new(6206)
        .seat_general(Seat(0), GeneralId(16)) // Pang Tong (Lianhuan)
        .seat_general(Seat(1), GeneralId(31)) // Jia Xu (Weimu)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lh.expect_prompt(Seat(0));
    let v_lh = project_view(lh.state(), ViewerScope::Seat(Seat(0)));
    let h_lh = find_skill(v_lh.my_prompt.as_ref().unwrap(), SkillId::Lianhuan);
    assert!(h_lh.can_recast);
    assert_eq!(h_lh.output_kind, Some(CardKind::IronChain));
    assert!(
        !h_lh.valid_targets.contains(&Seat(1)),
        "Weimu blocks Black Lianhuan"
    );
    assert_eq!(h_lh.min_targets, 1);
    assert_eq!(h_lh.max_targets, 2);

    // 5. Luanji: same_suit = true, singleton suit excluded, and Weimu-only table excludes Black pairs
    let mut lj = ScenarioBuilder::new(6207)
        .seat_general(Seat(0), GeneralId(29)) // Yuan Shao (Luanji)
        .seat_general(Seat(1), GeneralId(31)) // Jia Xu (Weimu) - ONLY other alive seat!
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Alcohol, Suit::Spade),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond), // singleton!
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lj.expect_prompt(Seat(0));
    let lj_hand: Vec<CardId> = lj.state().zones.hand(Seat(0)).to_vec();
    let v_lj = project_view(lj.state(), ViewerScope::Seat(Seat(0)));
    let p_lj = v_lj.my_prompt.as_ref().unwrap();
    let h_lj = find_skill(p_lj, SkillId::Luanji);
    assert!(h_lj.same_suit);
    assert_eq!(h_lj.min_cards, 2);
    assert_eq!(h_lj.max_cards, 2);
    // Only the 2 Heart cards are eligible: Spade pair is blocked by Weimu (only Jia Xu alive), Diamond is singleton!
    assert_eq!(h_lj.eligible_cards, vec![lj_hand[2], lj_hand[3]]);
    assert!(
        validate_action(
            lj.state(),
            p_lj,
            &Action::UseCard {
                cards: vec![lj_hand[2], lj_hand[3]],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            }
        )
        .is_ok()
    );

    // 6. Guose: per-mode options (option 0 vs option 1) & Hand Ban disables mode 0 for Hand-only Diamond
    let mut gs = ScenarioBuilder::new(6208)
        .seat_general(Seat(0), GeneralId(21)) // Jie Daqiao (Guose)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .seat_judge(
            Seat(1),
            CardSpec::with_suit(CardKind::Indulgence, Suit::Heart),
            Some(CardKind::Indulgence),
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = gs.expect_prompt(Seat(0));
    let gs_d = gs.state().zones.hand(Seat(0))[0];
    let v_gs = project_view(gs.state(), ViewerScope::Seat(Seat(0)));
    let h_gs = find_skill(v_gs.my_prompt.as_ref().unwrap(), SkillId::Guose);
    assert_eq!(h_gs.wire_kind, SkillWireKind::UseActiveSkill);
    assert_eq!(h_gs.options.len(), 2);
    assert_eq!(h_gs.options[0].option, 0);
    assert_eq!(h_gs.options[0].eligible_cards, vec![gs_d]);
    assert!(!h_gs.options[0].valid_targets.contains(&Seat(0)));
    assert!(!h_gs.options[0].valid_targets.contains(&Seat(1))); // already has Indulgence
    assert!(h_gs.options[0].valid_targets.contains(&Seat(2)));
    assert_eq!(
        h_gs.options[1],
        SkillOptionHint {
            option: 1,
            eligible_cards: vec![gs_d],
            valid_targets: vec![Seat(1)],
        }
    );

    // Under Hand Ban with only a Diamond Hand card -> mode 0 gone, ONLY mode 1 offered!
    gs.state_mut().players[0].hand_cards_banned_until_turn_end = true;
    let v_gs_hb = project_view(gs.state(), ViewerScope::Seat(Seat(0)));
    let p_gs_hb = v_gs_hb.my_prompt.as_ref().unwrap();
    let h_gs_hb = find_skill(p_gs_hb, SkillId::Guose);
    assert_eq!(
        h_gs_hb.options,
        vec![SkillOptionHint {
            option: 1,
            eligible_cards: vec![gs_d],
            valid_targets: vec![Seat(1)],
        }]
    );
    assert!(
        validate_action(
            gs.state(),
            p_gs_hb,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![gs_d],
                targets: vec![Seat(1)],
                option: Some(1),
            }
        )
        .is_ok()
    );

    // 7. Lijian: ordered_targets = true, asymmetric slot 1 (excludes Kongcheng) vs slot 2 (includes Kongcheng)!
    let mut ljn = ScenarioBuilder::new(6209)
        .seat_general(Seat(0), GeneralId(28)) // Jie Diaochan (Lijian)
        .seat_general(Seat(1), GeneralId(13)) // Zhuge Liang (Male, Kongcheng!)
        .seat_general(Seat(2), GeneralId(8)) // Liu Bei (Male)
        .seat_general(Seat(3), GeneralId(21)) // Jie Daqiao (Female -> excluded from both!)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[]) // Kongcheng active
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = ljn.expect_prompt(Seat(0));
    let ljn_card = ljn.state().zones.hand(Seat(0))[0];
    let v_ljn = project_view(ljn.state(), ViewerScope::Seat(Seat(0)));
    let p_ljn = v_ljn.my_prompt.as_ref().unwrap();
    let h_ljn = find_skill(p_ljn, SkillId::Lijian);
    assert!(h_ljn.ordered_targets);
    assert_eq!(h_ljn.min_targets, 2);
    assert_eq!(h_ljn.max_targets, 2);
    assert_eq!(h_ljn.valid_targets, vec![Seat(2)]); // ONLY Liu Bei can be t1 (defender)
    assert_eq!(h_ljn.secondary_valid_targets, vec![Seat(1)]); // ONLY Kongcheng Zhuge Liang can be t2 (duel user) when t1=Seat(2)!
    assert!(
        validate_action(
            ljn.state(),
            p_ljn,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![ljn_card],
                targets: vec![Seat(2), Seat(1)],
                option: None,
            }
        )
        .is_ok()
    );
    assert!(
        validate_action(
            ljn.state(),
            p_ljn,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![ljn_card],
                targets: vec![Seat(1), Seat(2)],
                option: None,
            }
        )
        .is_err()
    );

    // 8. Dimeng: TargetHandDiff, Hand+Equip cards, unreachable seat excluded from valid_targets
    let mut dm = ScenarioBuilder::new(6210)
        .seat_general(Seat(0), GeneralId(24)) // Lu Su (Dimeng)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)]) // budget = 1
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)]) // 1 card
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        ) // 2 cards (diff with s1 = 1 <= 1)
        .seat_hand(
            Seat(3),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        ) // 5 cards -> diff with s1=4, diff with s2=3 -> both > budget(1), so Seat(3) cannot be targeted!
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = dm.expect_prompt(Seat(0));
    let v_dm = project_view(dm.state(), ViewerScope::Seat(Seat(0)));
    assert!(verify_zero_leakage(dm.state()).is_ok());
    let p_dm = v_dm.my_prompt.as_ref().unwrap();
    let h_dm = find_skill(p_dm, SkillId::Dimeng);
    assert_eq!(h_dm.card_count_rule, SkillCardCountRule::TargetHandDiff);
    assert_eq!(h_dm.min_targets, 2);
    assert_eq!(h_dm.max_targets, 2);
    assert_eq!(h_dm.valid_targets, vec![Seat(1), Seat(2)]);
    assert!(!h_dm.valid_targets.contains(&Seat(3)));
}

#[test]
fn play_phase_usable_skill_hints_cover_all_remaining_active_and_conversion_skills() {
    use sgs_core::{
        Action, CardKind, CardSpec, GeneralId, Phase, PromptKind, RangeBypassRule, ScenarioBuilder,
        Seat, SkillId, SkillWireKind, Suit, TianyiState, UsableSkillHint, ViewerScope,
        project_view, validate_action, verify_zero_leakage,
    };

    fn assert_hint_action_valid(
        state: &sgs_core::GameState,
        seat: Seat,
        skill_id: SkillId,
        check: impl FnOnce(&UsableSkillHint) -> Action,
    ) {
        assert!(verify_zero_leakage(state).is_ok());
        let view = project_view(state, ViewerScope::Seat(seat));
        let prompt = view.my_prompt.as_ref().expect("expected PlayPhase prompt");
        let hint = match &prompt.kind {
            PromptKind::PlayPhase { usable_skills, .. } => usable_skills
                .iter()
                .find(|h| h.skill_id == skill_id)
                .unwrap_or_else(|| panic!("expected {skill_id:?} in {usable_skills:?}")),
            other => panic!("expected PlayPhase, got {other:?}"),
        };
        let action = check(hint);
        validate_action(state, prompt, &action).unwrap_or_else(|e| {
            panic!("hint-permitted action {action:?} for {skill_id:?} failed validation: {e:?}")
        });
    }

    // Longdan + Halberd (sole hand card Jink -> max_targets = 3)
    let mut ld = ScenarioBuilder::new(6220)
        .seat_general(Seat(0), GeneralId(11)) // Jie Zhaoyun
        .seat_general(Seat(1), GeneralId(13)) // Zhuge Liang (Kongcheng)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::Halberd, Suit::Diamond),
        )
        .seat_hand(Seat(1), &[])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = ld.expect_prompt(Seat(0));
    assert_hint_action_valid(ld.state(), Seat(0), SkillId::Longdan, |h| {
        assert_eq!(h.wire_kind, SkillWireKind::UseCard);
        assert_eq!(h.output_kind, Some(CardKind::Slash));
        assert_eq!(h.max_targets, 3);
        assert!(!h.valid_targets.contains(&Seat(1)));
        Action::UseCard {
            cards: vec![h.eligible_cards[0]],
            targets: h.valid_targets[..3].to_vec(),
            as_card: h.output_kind,
            recast: false,
            skill_id: Some(h.skill_id),
        }
    });

    // Huoji
    let mut hj = ScenarioBuilder::new(6221)
        .seat_general(Seat(0), GeneralId(15)) // Wolong Zhuge (Huoji)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = hj.expect_prompt(Seat(0));
    assert_hint_action_valid(hj.state(), Seat(0), SkillId::Huoji, |h| {
        assert_eq!(h.wire_kind, SkillWireKind::UseCard);
        assert_eq!(h.output_kind, Some(CardKind::FireAttack));
        assert!(h.valid_targets.contains(&Seat(1)));
        Action::UseCard {
            cards: vec![h.eligible_cards[0]],
            targets: vec![Seat(1)],
            as_card: h.output_kind,
            recast: false,
            skill_id: Some(h.skill_id),
        }
    });

    // Jijiang + Tianyi::Won + Kongcheng + Rende
    let mut lb = ScenarioBuilder::new(6222)
        .seat_general(Seat(0), GeneralId(8)) // Lord Liu Bei (Rende, Jijiang)
        .seat_general(Seat(1), GeneralId(13)) // Shu Zhuge Liang (Kongcheng)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(1), &[])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lb.expect_prompt(Seat(0));
    lb.state_mut().players[0].tianyi_state = TianyiState::Won;
    assert_hint_action_valid(lb.state(), Seat(0), SkillId::Jijiang, |h| {
        assert_eq!(h.wire_kind, SkillWireKind::UseActiveSkill);
        assert_eq!(h.range_bypass, RangeBypassRule::Always);
        assert!(!h.valid_targets.contains(&Seat(1)));
        assert!(!h.range_bypass_targets.contains(&Seat(1)));
        assert!(h.range_bypass_targets.contains(&Seat(4)));
        assert_eq!(h.max_targets, 2);
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![],
            targets: vec![h.valid_targets[0], Seat(4)],
            option: None,
        }
    });
    assert_hint_action_valid(lb.state(), Seat(0), SkillId::Rende, |h| {
        assert_eq!(h.min_cards, 1);
        assert_eq!(h.max_cards, 1);
        assert_eq!(h.min_targets, 1);
        assert_eq!(h.max_targets, 1);
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![h.eligible_cards[0]],
            targets: vec![h.valid_targets[0]],
            option: None,
        }
    });

    // Quhu (Xun Yu)
    let mut qh = ScenarioBuilder::new(6223)
        .seat_general(Seat(0), GeneralId(5)) // Xun Yu
        .enable_all_general_skills()
        .seat_hp(Seat(0), 2, 3)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = qh.expect_prompt(Seat(0));
    assert_hint_action_valid(qh.state(), Seat(0), SkillId::Quhu, |h| {
        assert_eq!(h.max_cards, 0);
        assert!(h.valid_targets.contains(&Seat(1)));
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        }
    });

    // Yijue, Zhiheng, Kurou, Fanjian, Jieyin, Tianyi, Qingnang, Huangtian, Luanwu
    let mut yj = ScenarioBuilder::new(6224)
        .seat_general(Seat(0), GeneralId(9)) // Jie Guanyu (Yijue)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = yj.expect_prompt(Seat(0));
    assert_hint_action_valid(yj.state(), Seat(0), SkillId::Yijue, |h| {
        assert_eq!(h.min_cards, 1);
        assert_eq!(h.max_cards, 1);
        assert!(h.valid_targets.contains(&Seat(1)));
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![h.eligible_cards[0]],
            targets: vec![Seat(1)],
            option: None,
        }
    });

    let mut zh = ScenarioBuilder::new(6225)
        .seat_general(Seat(0), GeneralId(17)) // Jie Sun Quan (Zhiheng)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Spear, Suit::Spade))
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = zh.expect_prompt(Seat(0));
    assert_hint_action_valid(zh.state(), Seat(0), SkillId::Zhiheng, |h| {
        assert_eq!(h.eligible_cards.len(), 2);
        assert_eq!(h.min_cards, 1);
        assert_eq!(h.max_cards, 2);
        assert_eq!(h.max_targets, 0);
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: h.eligible_cards.clone(),
            targets: vec![],
            option: None,
        }
    });

    let mut kr = ScenarioBuilder::new(6226)
        .seat_general(Seat(0), GeneralId(19)) // Jie Huanggai (Kurou)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = kr.expect_prompt(Seat(0));
    assert_hint_action_valid(kr.state(), Seat(0), SkillId::Kurou, |h| {
        assert_eq!(h.min_cards, 1);
        assert_eq!(h.max_cards, 1);
        assert_eq!(h.max_targets, 0);
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![h.eligible_cards[0]],
            targets: vec![],
            option: None,
        }
    });

    let mut fj = ScenarioBuilder::new(6227)
        .seat_general(Seat(0), GeneralId(20)) // Jie Zhouyu (Fanjian)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = fj.expect_prompt(Seat(0));
    assert_hint_action_valid(fj.state(), Seat(0), SkillId::Fanjian, |h| {
        assert_eq!(h.min_cards, 1);
        assert_eq!(h.max_cards, 1);
        assert!(!h.valid_targets.contains(&Seat(0)));
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![h.eligible_cards[0]],
            targets: vec![h.valid_targets[0]],
            option: None,
        }
    });

    let mut jy = ScenarioBuilder::new(6228)
        .seat_general(Seat(0), GeneralId(23)) // Sun Shangxiang (Jieyin)
        .seat_general(Seat(1), GeneralId(8)) // Liu Bei (Male)
        .seat_general(Seat(2), GeneralId(21)) // Daqiao (Female)
        .enable_all_general_skills()
        .seat_hp(Seat(1), 2, 4)
        .seat_hp(Seat(2), 2, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = jy.expect_prompt(Seat(0));
    assert_hint_action_valid(jy.state(), Seat(0), SkillId::Jieyin, |h| {
        assert_eq!(h.min_cards, 2);
        assert_eq!(h.max_cards, 2);
        assert!(h.valid_targets.contains(&Seat(1)));
        assert!(!h.valid_targets.contains(&Seat(2)));
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: h.eligible_cards[..2].to_vec(),
            targets: vec![Seat(1)],
            option: None,
        }
    });

    let mut ty = ScenarioBuilder::new(6229)
        .seat_general(Seat(0), GeneralId(25)) // Taishici (Tianyi)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = ty.expect_prompt(Seat(0));
    assert_hint_action_valid(ty.state(), Seat(0), SkillId::Tianyi, |h| {
        assert_eq!(h.max_cards, 0);
        assert!(h.valid_targets.contains(&Seat(1)));
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        }
    });

    let mut qn = ScenarioBuilder::new(6230)
        .seat_general(Seat(0), GeneralId(26)) // Hua Tuo (Qingnang)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 2, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = qn.expect_prompt(Seat(0));
    assert_hint_action_valid(qn.state(), Seat(0), SkillId::Qingnang, |h| {
        assert!(h.valid_targets.contains(&Seat(0)));
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![h.eligible_cards[0]],
            targets: vec![Seat(0)],
            option: None,
        }
    });

    let mut ht = ScenarioBuilder::new(6231)
        .seat_general(Seat(0), GeneralId(30)) // Lord Zhang Jiao (Huangtian)
        .seat_general(Seat(1), GeneralId(26)) // Qun Hua Tuo
        .enable_all_general_skills()
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = ht.expect_prompt(Seat(1));
    assert_hint_action_valid(ht.state(), Seat(1), SkillId::Huangtian, |h| {
        assert_eq!(h.valid_targets, vec![Seat(0)]);
        assert_eq!(h.min_targets, 0);
        assert_eq!(h.max_targets, 1);
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![h.eligible_cards[0]],
            targets: vec![Seat(0)],
            option: None,
        }
    });

    let mut lw = ScenarioBuilder::new(6232)
        .seat_general(Seat(0), GeneralId(31)) // Jia Xu (Luanwu)
        .enable_all_general_skills()
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lw.expect_prompt(Seat(0));
    assert_hint_action_valid(lw.state(), Seat(0), SkillId::Luanwu, |h| {
        assert_eq!(h.max_cards, 0);
        assert_eq!(h.max_targets, 0);
        Action::UseActiveSkill {
            skill_id: h.skill_id,
            cards: vec![],
            targets: vec![],
            option: None,
        }
    });
}

#[test]
fn generals_revealed_emitted_once_after_draft_before_initial_hand_deal_with_zero_leakage() {
    use sgs_core::{
        GameEvent, LeakError, MoveReason, RecordingSink, ViewEvent, project_events,
        verify_zero_leakage_with_events,
    };

    let mut state = GameState::new_match(MatchConfig::standard_eight_player(), 68_001);
    let mut sink = RecordingSink::new();

    // Premature GeneralsRevealed while Drafting must be rejected by zero-leakage audit.
    let premature = GameEvent::GeneralsRevealed {
        generals: [sgs_core::GeneralId(0); 8],
        max_hps: [4; 8],
    };
    assert!(matches!(
        verify_zero_leakage_with_events(&state, &[premature]),
        Err(LeakError::HiddenGeneralLeaked { .. })
    ));

    while state.status == MatchStatus::Drafting {
        let prompt = match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => p,
            other => panic!("expected draft prompt, got {other:?}"),
        };
        let general_id = match prompt.kind {
            PromptKind::DraftLord { candidates } | PromptKind::DraftOther { candidates, .. } => {
                candidates[0]
            }
            other => panic!("unexpected prompt during draft: {other:?}"),
        };
        apply_action(&mut state, Action::PickGeneral { general_id }, &mut sink)
            .expect("draft pick");
    }

    let events = sink.events();
    let revealed_indices: Vec<usize> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| matches!(e, GameEvent::GeneralsRevealed { .. }).then_some(i))
        .collect();
    assert_eq!(
        revealed_indices.len(),
        1,
        "GeneralsRevealed must be emitted exactly once after draft"
    );
    let revealed_idx = revealed_indices[0];

    let first_deal_idx = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::CardsMoved {
                    from: Zone::DrawPile,
                    to: Zone::Hand(_),
                    reason: MoveReason::Draw,
                    ..
                }
            )
        })
        .expect("initial hand deal CardsMoved");
    assert!(
        revealed_idx < first_deal_idx,
        "GeneralsRevealed (idx={revealed_idx}) must precede initial hand deal (idx={first_deal_idx})"
    );

    let expected_generals: [sgs_core::GeneralId; 8] =
        core::array::from_fn(|i| state.players[i].general);
    let expected_max_hps: [i8; 8] = core::array::from_fn(|i| state.players[i].max_hp);
    assert_eq!(
        events[revealed_idx],
        GameEvent::GeneralsRevealed {
            generals: expected_generals,
            max_hps: expected_max_hps,
        }
    );

    assert!(verify_zero_leakage_with_events(&state, events).is_ok());

    for scope in (0..SEAT_COUNT)
        .map(|s| ViewerScope::Seat(Seat(s)))
        .chain(core::iter::once(ViewerScope::PublicObserver))
    {
        let projected = project_events(&state, scope, events);
        assert_eq!(
            projected[revealed_idx],
            ViewEvent::GeneralsRevealed {
                generals: expected_generals,
                max_hps: expected_max_hps,
            }
        );
    }
}

#[test]
fn player_died_carries_revealed_role_and_passes_zero_leakage_audit() {
    use sgs_core::{
        CardKind, CardSpec, GameEvent, LeakError, Phase, ScenarioBuilder, ViewEvent,
        project_events, verify_zero_leakage_with_events,
    };

    let mut runner = ScenarioBuilder::new(68_002)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    // Synthetic PlayerDied for an alive hidden-role seat must be rejected by zero-leakage audit.
    let premature_death = GameEvent::PlayerDied {
        seat: Seat(1),
        killer: Some(Seat(0)),
        role: Role::Rebel,
    };
    assert!(matches!(
        verify_zero_leakage_with_events(runner.state(), &[premature_death]),
        Err(LeakError::HiddenRoleLeaked {
            target: Seat(1),
            ..
        })
    ));

    let slash = runner.state().zones.hand(Seat(0))[0];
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
    // Pass Jink + all Dying Peach prompts until Seat(1) dies and control returns to Seat(0).
    let _ =
        runner.pass_until(|p| p.seat == Seat(0) && matches!(p.kind, PromptKind::PlayPhase { .. }));

    assert!(!runner.state().players[1].alive);
    assert!(runner.state().players[1].role_revealed);
    assert!(
        runner.events().iter().any(|e| matches!(
            e,
            GameEvent::PlayerDied {
                seat: Seat(1),
                killer: Some(Seat(0)),
                role: Role::Rebel,
            }
        )),
        "expected PlayerDied carrying revealed Role::Rebel, got {:?}",
        runner.events()
    );
    assert!(verify_zero_leakage_with_events(runner.state(), runner.events()).is_ok());

    for scope in (0..SEAT_COUNT)
        .map(|s| ViewerScope::Seat(Seat(s)))
        .chain(core::iter::once(ViewerScope::PublicObserver))
    {
        let projected = project_events(runner.state(), scope, runner.events());
        assert!(projected.iter().any(|e| matches!(
            e,
            ViewEvent::PlayerDied {
                seat: Seat(1),
                killer: Some(Seat(0)),
                role: Role::Rebel,
            }
        )));
    }
}

#[test]
fn response_passed_emitted_on_respond_card_and_lord_skill_windows_with_zero_leakage() {
    use sgs_core::{
        CardKind, CardSpec, GameEvent, GeneralId, Phase, RespondReason, ScenarioBuilder, SkillId,
        Suit, ViewEvent, project_events, verify_zero_leakage_with_events,
    };

    // 1. Slash Jink pass + Dying Peach pass
    let mut combat = ScenarioBuilder::new(68_003)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = combat.state().zones.hand(Seat(0))[0];
    combat.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ =
        combat.pass_until(|p| p.seat == Seat(0) && matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert!(combat.events().contains(&GameEvent::ResponsePassed {
        seat: Seat(1),
        reason: RespondReason::Slash,
        target_seat: Some(Seat(1)),
        trick_kind: None,
    }));
    assert!(combat.events().contains(&GameEvent::ResponsePassed {
        seat: Seat(0),
        reason: RespondReason::Dying,
        target_seat: Some(Seat(1)),
        trick_kind: None,
    }));
    assert!(verify_zero_leakage_with_events(combat.state(), combat.events()).is_ok());

    // 2. Nullification pass on ExNihilo carries trick_kind = Some(CardKind::ExNihilo)
    let mut nullify = ScenarioBuilder::new(68_004)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let ex = nullify.state().zones.hand(Seat(0))[0];
    nullify.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ex],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ =
        nullify.pass_until(|p| p.seat == Seat(0) && matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert!(nullify.events().contains(&GameEvent::ResponsePassed {
        seat: Seat(1),
        reason: RespondReason::Nullification,
        target_seat: Some(Seat(0)),
        trick_kind: Some(CardKind::ExNihilo),
    }));
    assert!(verify_zero_leakage_with_events(nullify.state(), nullify.events()).is_ok());

    // 3. Lord Skill `Hujia` Wei ally pass
    let mut hujia = ScenarioBuilder::new(68_005)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GeneralId(0)) // 界曹操 (Hujia)
        .seat_general(Seat(1), GeneralId(2)) // 界郭嘉 (Wei)
        .enable_all_general_skills()
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(2), CardSpec::kind(CardKind::Blade))
        .start_at(Seat(2), Phase::Play)
        .build();
    let slash2 = hujia.state().zones.hand(Seat(2))[0];
    hujia.act(
        Seat(2),
        Action::UseCard {
            cards: vec![slash2],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Lord Cao Cao triggers Hujia -> Wei Seat(1) passes Hujia prompt
    let lord_trigger = hujia.expect_prompt(Seat(0));
    assert!(matches!(
        lord_trigger.kind,
        PromptKind::ChooseTriggerSkill { .. }
    ));
    hujia.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Hujia,
        },
    );
    let ally_prompt = hujia.expect_prompt(Seat(1));
    assert!(matches!(
        ally_prompt.kind,
        PromptKind::RespondCard {
            reason: RespondReason::Hujia,
            ..
        }
    ));
    hujia.act(Seat(1), Action::Pass);
    assert!(hujia.events().contains(&GameEvent::ResponsePassed {
        seat: Seat(1),
        reason: RespondReason::Hujia,
        target_seat: Some(Seat(0)),
        trick_kind: None,
    }));
    assert!(verify_zero_leakage_with_events(hujia.state(), hujia.events()).is_ok());

    // 4. Lord Skill `Songwei` Wei ally pass on black judge resolved
    let mut songwei = ScenarioBuilder::new(68_006)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GeneralId(6)) // 曹丕 (Songwei)
        .seat_general(Seat(1), GeneralId(1)) // 界司马懿 (Wei)
        .enable_all_general_skills()
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(1), Phase::Judge)
        .build();
    let _ = songwei.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                &p.kind,
                PromptKind::ChooseTriggerSkill { options, .. }
                    if options.iter().any(|o| o.skill_id == SkillId::Songwei)
            )
    });
    songwei.apply(Action::Pass).expect("pass Songwei");
    assert!(songwei.events().contains(&GameEvent::ResponsePassed {
        seat: Seat(1),
        reason: RespondReason::Songwei,
        target_seat: Some(Seat(0)),
        trick_kind: None,
    }));
    assert!(verify_zero_leakage_with_events(songwei.state(), songwei.events()).is_ok());
    let projected = project_events(
        songwei.state(),
        ViewerScope::PublicObserver,
        songwei.events(),
    );
    assert!(projected.contains(&ViewEvent::ResponsePassed {
        seat: Seat(1),
        reason: RespondReason::Songwei,
        target_seat: Some(Seat(0)),
        trick_kind: None,
    }));
}
