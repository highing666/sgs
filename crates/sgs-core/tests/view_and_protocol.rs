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
    let hidden_sp_card = state.zones.draw_pile.as_slice()[0];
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
        assert_eq!(view.draw_pile_count as usize, state.zones.draw_pile.len());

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
    assert_eq!(god.draw_pile.len(), state.zones.draw_pile.len());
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
    assert!(runner.state().zones.processing_zone.is_empty());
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
fn validate_action_enforces_guanxing_permutation_and_distribute_cards_rules() {
    use sgs_core::engine::validate_action;
    use sgs_core::{
        ActionError, CardAssignment, CardView, PendingDecision, PendingDecisionKind, Prompt,
        PromptId,
    };

    let mut state = new_post_draft_match(555);
    state.players[3].alive = false; // Seat(3) dead
    let pid = PromptId(77);
    state.pending = PendingDecision {
        prompt_id: pid,
        seat: Seat(0),
        kind: PendingDecisionKind::PlayPhase,
    };

    let c0 = state.zones.draw_pile.as_slice()[0];
    let c1 = state.zones.draw_pile.as_slice()[1];
    let c2 = state.zones.draw_pile.as_slice()[2];
    let outsider = state.zones.draw_pile.as_slice()[3];

    let gx_prompt = Prompt {
        id: pid,
        seat: Seat(0),
        kind: PromptKind::GuanxingArrange {
            cards: vec![
                CardView::from_card_id(c0),
                CardView::from_card_id(c1),
                CardView::from_card_id(c2),
            ],
        },
    };

    // Valid permutation
    assert!(
        validate_action(
            &state,
            &gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![c2, c0],
                bottom: vec![c1],
            },
        )
        .is_ok()
    );
    // Reject wrong count
    assert!(
        validate_action(
            &state,
            &gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![c0, c1],
                bottom: vec![],
            },
        )
        .is_err()
    );
    // Reject duplicate across top/bottom
    assert_eq!(
        validate_action(
            &state,
            &gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![c0, c1],
                bottom: vec![c0],
            },
        ),
        Err(ActionError::DuplicateCard(c0))
    );
    // Reject card not in Guanxing pool
    assert!(matches!(
        validate_action(
            &state,
            &gx_prompt,
            &Action::SubmitGuanxing {
                top: vec![c0, c1],
                bottom: vec![outsider],
            },
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));

    // DistributeCards with explicit card pool
    let dist_prompt = Prompt {
        id: pid,
        seat: Seat(0),
        kind: PromptKind::DistributeCards {
            cards: vec![CardView::from_card_id(c0), CardView::from_card_id(c1)],
            eligible_targets: vec![Seat(1), Seat(2), Seat(3)],
            max_targets: 1,
            min_assign: 1,
            max_assign: 2,
        },
    };
    // Valid assignment (1 target, 2 cards)
    assert!(
        validate_action(
            &state,
            &dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: c0,
                        target: Seat(1),
                    },
                    CardAssignment {
                        card_id: c1,
                        target: Seat(1),
                    },
                ],
            },
        )
        .is_ok()
    );
    // Reject below min_assign
    assert_eq!(
        validate_action(
            &state,
            &dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![],
            },
        ),
        Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 2,
            actual: 0,
        })
    );
    // Reject duplicate card
    assert_eq!(
        validate_action(
            &state,
            &dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: c0,
                        target: Seat(1),
                    },
                    CardAssignment {
                        card_id: c0,
                        target: Seat(1),
                    },
                ],
            },
        ),
        Err(ActionError::DuplicateCard(c0))
    );
    // Reject card outside pool
    assert!(matches!(
        validate_action(
            &state,
            &dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: outsider,
                    target: Seat(1),
                }],
            },
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));
    // Reject ineligible target
    assert!(matches!(
        validate_action(
            &state,
            &dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: c0,
                    target: Seat(4),
                }],
            },
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    // Reject dead target even if listed
    assert!(matches!(
        validate_action(
            &state,
            &dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: c0,
                    target: Seat(3),
                }],
            },
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    // Reject exceeding max_targets (2 distinct targets when max_targets == 1)
    assert!(matches!(
        validate_action(
            &state,
            &dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: c0,
                        target: Seat(1),
                    },
                    CardAssignment {
                        card_id: c1,
                        target: Seat(2),
                    },
                ],
            },
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));

    // DistributeCards with empty cards pool falls back to actor's Hand(Seat(0))
    let h0 = state.zones.hand(Seat(0))[0];
    let hand_dist_prompt = Prompt {
        id: pid,
        seat: Seat(0),
        kind: PromptKind::DistributeCards {
            cards: vec![],
            eligible_targets: vec![Seat(1)],
            max_targets: 1,
            min_assign: 1,
            max_assign: 2,
        },
    };
    assert!(
        validate_action(
            &state,
            &hand_dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: h0,
                    target: Seat(1),
                }],
            },
        )
        .is_ok()
    );
    assert!(matches!(
        validate_action(
            &state,
            &hand_dist_prompt,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: outsider,
                    target: Seat(1),
                }],
            },
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));
}
