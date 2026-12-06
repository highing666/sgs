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
