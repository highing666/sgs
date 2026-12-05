use sgs_core::engine::{
    ChooseZoneRequest, apply_action, interrupt_to_boundary, legal_actions, push_choose_zone_card,
    push_move_cards, step_until_decision, validate_action,
};
use sgs_core::state::{CleanupBarrierFrame, Frame, StackEntry};
use sgs_core::{
    Action, ActionError, CardId, GameEvent, GameState, HiddenHandSlot, MatchConfig, MatchResult,
    MatchStatus, MoveReason, NoopSink, Phase, PromptKind, RecordingSink, Seat, SkillId,
    SpecialPileKind, StepOutcome, Timing, Zone, ZoneCardPick, verify_zero_leakage,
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
    state.general_skills_enabled_mask = 0;
    state
}

#[test]
fn six_phase_turn_loop_draws_two_and_enforces_atomic_discard_validation() {
    let mut state = new_post_draft_match(101);
    // Give seat 0 hp = 3 so after starting with 4 cards + drawing 2 = 6 cards, must discard 3.
    state.players[0].hp = 3;
    state.players[0].max_hp = 3;

    let mut sink = RecordingSink::new();
    let outcome = step_until_decision(&mut state, &mut sink);
    let prompt = match outcome {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected PlayPhase prompt, got {other:?}"),
    };
    assert_eq!(prompt.seat, Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(state.zones.hand(Seat(0)).len(), 6);
    assert!(state.verify_invariants().is_ok());

    // Verify PhaseStarted sequence Prepare -> Judge -> Draw -> Play
    let started_phases: Vec<Phase> = sink
        .events()
        .iter()
        .filter_map(|e| match e {
            GameEvent::PhaseStarted { seat, phase } if *seat == Seat(0) => Some(*phase),
            _ => None,
        })
        .collect();
    assert_eq!(
        started_phases,
        vec![Phase::Prepare, Phase::Judge, Phase::Draw, Phase::Play]
    );

    // End PlayPhase -> should prompt DiscardPhase SelectCards (need 3 cards)
    apply_action(&mut state, Action::EndPlayPhase, &mut sink).expect("end play phase");
    let discard_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected Discard prompt, got {other:?}"),
    };
    assert_eq!(discard_prompt.seat, Seat(0));
    match &discard_prompt.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            ..
        } => {
            assert_eq!(*min_count, 3);
            assert_eq!(*max_count, 3);
            assert!(!allow_pass);
            assert_eq!(selectable_cards.len(), 6);
        }
        other => panic!("expected SelectCards, got {other:?}"),
    }

    // Reject Pass, wrong count, duplicate card, and foreign card
    assert_eq!(
        validate_action(&state, &discard_prompt, &Action::Pass),
        Err(ActionError::PassNotAllowed)
    );
    let h0 = state.zones.hand(Seat(0)).to_vec();
    assert!(matches!(
        validate_action(
            &state,
            &discard_prompt,
            &Action::ConfirmCards {
                cards: vec![h0[0], h0[1]]
            }
        ),
        Err(ActionError::CardCountOutOfRange {
            min: 3,
            max: 3,
            actual: 2
        })
    ));
    assert!(matches!(
        validate_action(
            &state,
            &discard_prompt,
            &Action::ConfirmCards {
                cards: vec![h0[0], h0[0], h0[1]]
            }
        ),
        Err(ActionError::DuplicateCard(_))
    ));
    let foreign_card = state.zones.hand(Seat(1))[0];
    assert!(matches!(
        validate_action(
            &state,
            &discard_prompt,
            &Action::ConfirmCards {
                cards: vec![h0[0], h0[1], foreign_card]
            }
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));

    // Submit valid atomic 3-card discard -> advances through End phase to Seat 1's PlayPhase
    let to_discard = vec![h0[0], h0[1], h0[2]];
    apply_action(
        &mut state,
        Action::ConfirmCards {
            cards: to_discard.clone(),
        },
        &mut sink,
    )
    .expect("valid discard");

    let next_prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected Seat 1 PlayPhase, got {other:?}"),
    };
    assert_eq!(next_prompt.seat, Seat(1));
    assert_eq!(state.zones.hand(Seat(0)).len(), 3);
    for c in to_discard {
        assert_eq!(state.zones.zone_of(c), Zone::DiscardPile);
    }
    assert!(state.verify_invariants().is_ok());
    assert!(verify_zero_leakage(&state).is_ok());
}

#[test]
fn turned_over_seat_skips_entire_turn_and_flips_face_up() {
    let mut state = new_post_draft_match(202);
    state.players[0].turned_over = true;
    let initial_hand_0 = state.zones.hand(Seat(0)).len();

    let mut sink = RecordingSink::new();
    let prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected Seat 1 PlayPhase, got {other:?}"),
    };
    assert_eq!(prompt.seat, Seat(1));
    assert!(!state.players[0].turned_over);
    assert_eq!(state.zones.hand(Seat(0)).len(), initial_hand_0);
    assert!(sink.events().iter().any(|e| matches!(
        e,
        GameEvent::TurnSkippedByTurnedOver { seat } if *seat == Seat(0)
    )));
    assert!(!sink.events().iter().any(|e| matches!(
        e,
        GameEvent::PhaseStarted { seat, .. } if *seat == Seat(0)
    )));
}

#[test]
fn safety_valve_ends_match_as_draw_by_turn_limit_at_200_turns() {
    let mut state = GameState::new_match(MatchConfig::standard_eight_player(), 303);
    let mut noop = NoopSink;

    loop {
        match step_until_decision(&mut state, &mut noop) {
            StepOutcome::Finished(result) => {
                assert_eq!(result, MatchResult::DrawByTurnLimit);
                assert_eq!(state.turn_count, 200);
                assert!(state.verify_invariants().is_ok());
                break;
            }
            StepOutcome::NeedDecision(prompt) => match prompt.kind {
                PromptKind::DraftLord { candidates }
                | PromptKind::DraftOther { candidates, .. } => {
                    apply_action(
                        &mut state,
                        Action::PickGeneral {
                            general_id: candidates[0],
                        },
                        &mut noop,
                    )
                    .unwrap();
                }
                PromptKind::PlayPhase { .. } => {
                    apply_action(&mut state, Action::EndPlayPhase, &mut noop).unwrap();
                }
                PromptKind::ChooseTriggerSkill { .. } => {
                    apply_action(&mut state, Action::Pass, &mut noop).unwrap();
                }
                PromptKind::SelectCards {
                    min_count,
                    selectable_cards,
                    ..
                } => {
                    let cards = selectable_cards
                        .into_iter()
                        .take(usize::from(min_count))
                        .collect();
                    apply_action(&mut state, Action::ConfirmCards { cards }, &mut noop).unwrap();
                }
                PromptKind::ChooseTriggerSkill { .. } => {
                    apply_action(&mut state, Action::Pass, &mut noop).unwrap();
                }
                other => panic!("unexpected prompt in safety valve loop: {other:?}"),
            },
        }
    }
}

#[test]
fn before_cards_move_interception_revalidates_each_card_without_duplication() {
    let mut state = new_post_draft_match(404);
    // Attach locked BeforeCardsMove interceptor on Seat 1
    state.players[1]
        .extra_skills
        .push(SkillId::HookInterceptBeforeMove);

    let top0 = state.zones.draw_pile()[0];
    let top1 = state.zones.draw_pile()[1];

    let mut sink = RecordingSink::new();
    // Run Seat 0's Draw phase (moves [top0, top1] from DrawPile -> Hand(Seat(0)))
    let outcome = step_until_decision(&mut state, &mut sink);
    assert!(matches!(outcome, StepOutcome::NeedDecision(_)));

    // Card 0 was intercepted to Seat 1's hand during BeforeCardsMove, so MoveCards skipped it;
    // Card 1 moved normally to Seat 0's hand.
    assert_eq!(state.zones.zone_of(top0), Zone::Hand(Seat(1)));
    assert_eq!(state.zones.zone_of(top1), Zone::Hand(Seat(0)));
    assert!(sink.events().iter().any(|e| matches!(
        e,
        GameEvent::CardMoveSkipped {
            card_id,
            expected_from: Zone::DrawPile,
            actual_zone: Zone::Hand(Seat(1)),
            ..
        } if *card_id == top0
    )));
    assert!(state.verify_invariants().is_ok());
}

#[test]
fn draw_reshuffles_discard_pile_deterministically_and_skips_when_both_empty() {
    let mut state_a = new_post_draft_match(505);
    // Move all but 1 card from draw pile: 4 to discard pile, rest to Seat 7 hand
    let all_draw: Vec<CardId> = state_a.zones.draw_pile().to_vec();
    let keep_top = all_draw[0];
    for &c in &all_draw[1..5] {
        state_a.force_place_card_for_setup(c, Zone::DiscardPile);
    }
    for &c in &all_draw[5..] {
        state_a.force_place_card_for_setup(c, Zone::Hand(Seat(7)));
    }
    assert_eq!(state_a.zones.draw_pile().len(), 1);
    assert_eq!(state_a.zones.discard_pile().len(), 4);

    let mut state_b = state_a;
    let mut sink_a = RecordingSink::new();
    let mut sink_b = RecordingSink::new();

    step_until_decision(&mut state_a, &mut sink_a);
    step_until_decision(&mut state_b, &mut sink_b);

    assert_eq!(state_a.state_hash(), state_b.state_hash());
    assert!(state_a.zones.hand(Seat(0)).contains(&keep_top));
    assert_eq!(state_a.zones.hand(Seat(0)).len(), 6);
    assert_eq!(state_a.zones.draw_pile().len(), 3);
    assert_eq!(state_a.zones.discard_pile().len(), 0);
    assert!(
        sink_a
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DeckReshuffled { card_count: 4 }))
    );
    assert!(state_a.verify_invariants().is_ok());

    // Now test both draw_pile and discard_pile empty: safe skip without panic
    let mut empty_state = new_post_draft_match(506);
    let draw_cards: Vec<CardId> = empty_state.zones.draw_pile().to_vec();
    for c in draw_cards {
        empty_state.force_place_card_for_setup(c, Zone::Hand(Seat(7)));
    }
    assert_eq!(empty_state.zones.draw_pile().len(), 0);
    assert_eq!(empty_state.zones.discard_pile().len(), 0);

    let mut sink_empty = RecordingSink::new();
    let hand_before = empty_state.zones.hand(Seat(0)).len();
    let outcome = step_until_decision(&mut empty_state, &mut sink_empty);
    assert!(matches!(outcome, StepOutcome::NeedDecision(_)));
    assert_eq!(empty_state.zones.hand(Seat(0)).len(), hand_before);
    assert!(sink_empty.events().iter().any(|e| matches!(
        e,
        GameEvent::DrawSkippedEmptyDeck {
            seat: Seat(0),
            requested: 2,
            actual: 0
        }
    )));
    assert!(empty_state.verify_invariants().is_ok());
}

#[test]
fn three_stage_trigger_window_orders_buckets_and_seat_order_and_reevaluates_optional_skills() {
    let mut state = new_post_draft_match(606);
    // Seat 0: Locked General + 2 Optional General + Optional Rule
    state.players[0]
        .extra_skills
        .push(SkillId::HookLockedGeneralPrepare);
    state.players[0]
        .extra_skills
        .push(SkillId::HookOptionalGeneralPrepare);
    state.players[0]
        .extra_skills
        .push(SkillId::HookOptionalGeneralPrepareAlt);
    state.players[0]
        .extra_skills
        .push(SkillId::HookOptionalRulePrepare);
    // Seat 1: Optional Equip
    state.players[1]
        .extra_skills
        .push(SkillId::HookOptionalEquipPrepare);

    let mut sink = RecordingSink::new();

    // 1. Locked General skill on Seat 0 auto-runs without prompt;
    //    then Seat 0 is prompted for the two optional General skills.
    let p1 = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected ChooseTriggerSkill, got {other:?}"),
    };
    assert_eq!(p1.seat, Seat(0));
    match &p1.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhasePrepareStart);
            assert_eq!(options.len(), 2);
        }
        other => panic!("expected ChooseTriggerSkill, got {other:?}"),
    }
    assert!(sink.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(0),
            skill_id: SkillId::HookLockedGeneralPrepare,
            ..
        }
    )));

    // Trigger first optional General skill -> window re-evaluates remaining optional General skill!
    apply_action(
        &mut state,
        Action::TriggerSkill {
            skill_id: SkillId::HookOptionalGeneralPrepare,
        },
        &mut sink,
    )
    .unwrap();
    let p2 = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected second ChooseTriggerSkill, got {other:?}"),
    };
    assert_eq!(p2.seat, Seat(0));
    match &p2.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::HookOptionalGeneralPrepareAlt);
        }
        other => panic!("expected ChooseTriggerSkill, got {other:?}"),
    }

    // Pass remaining General skill -> bucket moves to Equipment -> Seat 1 prompted!
    apply_action(&mut state, Action::Pass, &mut sink).unwrap();
    let p3 = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected Equipment bucket ChooseTriggerSkill, got {other:?}"),
    };
    assert_eq!(p3.seat, Seat(1));
    match &p3.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::HookOptionalEquipPrepare);
        }
        other => panic!("expected ChooseTriggerSkill, got {other:?}"),
    }

    // Pass Equipment skill -> bucket moves to Rule -> Seat 0 prompted!
    apply_action(&mut state, Action::Pass, &mut sink).unwrap();
    let p4 = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected Rule bucket ChooseTriggerSkill, got {other:?}"),
    };
    assert_eq!(p4.seat, Seat(0));
    match &p4.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::HookOptionalRulePrepare);
        }
        other => panic!("expected ChooseTriggerSkill, got {other:?}"),
    }

    // Pass Rule skill -> proceeds to PlayPhase!
    apply_action(&mut state, Action::Pass, &mut sink).unwrap();
    let p5 = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected PlayPhase, got {other:?}"),
    };
    assert!(matches!(p5.kind, PromptKind::PlayPhase { .. }));
    assert!(state.verify_invariants().is_ok());
}

#[test]
fn choose_zone_card_blind_pick_resolves_hidden_slot_and_moves_card() {
    let mut state = new_post_draft_match(707);
    let mut sink = RecordingSink::new();
    // Advance to Seat 0 PlayPhase
    let _ = step_until_decision(&mut state, &mut sink);
    state.pending = Default::default();

    push_choose_zone_card(
        &mut state,
        ChooseZoneRequest {
            allow_hand: true,
            allow_equip: true,
            allow_judge: true,
            ..ChooseZoneRequest::new(Seat(0), Seat(2), Zone::Hand(Seat(0)), MoveReason::Obtain)
        },
    );

    let prompt = match step_until_decision(&mut state, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected ChooseZoneCard, got {other:?}"),
    };
    assert_eq!(prompt.seat, Seat(0));
    assert!(verify_zero_leakage(&state).is_ok());

    let mut actions = Vec::new();
    legal_actions(&state, &prompt, &mut actions);
    assert_eq!(actions.len(), 4);

    // Reject out-of-range HiddenHandSlot
    assert!(
        validate_action(
            &state,
            &prompt,
            &Action::PickZoneCard {
                pick: ZoneCardPick::Hand {
                    slot: HiddenHandSlot(99)
                }
            }
        )
        .is_err()
    );

    let seat2_before = state.zones.hand(Seat(2)).len();
    let seat0_before = state.zones.hand(Seat(0)).len();
    apply_action(&mut state, actions[0].clone(), &mut sink).expect("valid blind pick");
    let _ = step_until_decision(&mut state, &mut sink);

    assert_eq!(state.zones.hand(Seat(2)).len(), seat2_before - 1);
    assert_eq!(state.zones.hand(Seat(0)).len(), seat0_before + 1);
    assert!(state.verify_invariants().is_ok());
    assert!(verify_zero_leakage(&state).is_ok());
}

#[test]
fn lifo_cleanup_cascade_interruption_flushes_processing_and_special_pile_without_panic() {
    let mut state = new_post_draft_match(808);
    let proc_card = state.zones.draw_pile()[0];
    let qx_card = state.zones.draw_pile()[1];
    state.force_place_card_for_setup(proc_card, Zone::ProcessingZone);
    state.force_place_card_for_setup(
        qx_card,
        Zone::SpecialPile(Seat(3), SpecialPileKind::Qianxun),
    );

    // Push nested barriers + an active MoveCards batch to verify LIFO cleanup order & zero leaks
    state.stack.push(StackEntry::boundary(Frame::CleanupBarrier(
        CleanupBarrierFrame {
            label_id: 1,
            flush_processing: false,
            return_qianxun_seat: Some(Seat(3)),
        },
    )));
    state.stack.push(StackEntry::new(Frame::CleanupBarrier(
        CleanupBarrierFrame {
            label_id: 2,
            flush_processing: true,
            return_qianxun_seat: None,
        },
    )));
    let move_card = state.zones.draw_pile()[0];
    push_move_cards(
        &mut state,
        &[(move_card, Zone::DiscardPile, None)],
        MoveReason::Rule,
        Some(Seat(0)),
    );

    interrupt_to_boundary(&mut state);

    let mut sink = RecordingSink::new();
    let _ = step_until_decision(&mut state, &mut sink);

    // LIFO cleanup labels: MoveCards freed first, then barrier_2 (flushed ProcessingZone),
    // then barrier_1 (returned Qianxun SpecialPile to Seat 3's hand).
    let labels: Vec<&str> = sink
        .events()
        .iter()
        .filter_map(|e| match e {
            GameEvent::CascadeCleanupExecuted { frame_label } => Some(frame_label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec!["move_cards", "barrier_2", "barrier_1"]);
    assert_eq!(state.zones.zone_of(proc_card), Zone::DiscardPile);
    assert_eq!(state.zones.zone_of(qx_card), Zone::Hand(Seat(3)));
    assert!(state.verify_invariants().is_ok());
}
