use sgs_core::engine::{ChooseZoneRequest, interrupt_to_boundary, push_choose_zone_card};
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::state::{CleanupBarrierFrame, Frame, StackEntry};
use sgs_core::{
    Action, CardKind, GameEvent, MatchResult, MoveReason, Phase, PromptKind, Role, SEAT_COUNT,
    Seat, SkillId, SpecialPileKind, StepOutcome, Suit, Timing, ViewerScope, Zone, ZoneCardPick,
    project_view,
};

#[test]
fn t3_01_before_cards_move_interception_skips_relocated_card_without_duplication() {
    let mut runner = ScenarioBuilder::new(3001)
        .seat_extra_skill(Seat(1), SkillId::HookInterceptBeforeMove)
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
        ])
        .start_at(Seat(0), Phase::Draw)
        .build();

    let top0 = runner.state().zones.draw_pile.as_slice()[0];
    let top1 = runner.state().zones.draw_pile.as_slice()[1];

    // Step through Draw into PlayPhase
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));

    // Positive assertions: card 0 intercepted to Seat 1, card 1 drawn to Seat 0, CardMoveSkipped emitted
    assert_eq!(runner.state().zones.zone_of(top0), Zone::Hand(Seat(1)));
    assert_eq!(runner.state().zones.zone_of(top1), Zone::Hand(Seat(0)));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardMoveSkipped {
            card_id,
            expected_from: Zone::DrawPile,
            actual_zone: Zone::Hand(Seat(1)),
            ..
        } if *card_id == top0
    )));
    // Negative assertion: intercepted card is NOT in Seat 0's hand
    assert!(!runner.state().zones.hand(Seat(0)).contains(&top0));
    runner.assert_invariants();
}

#[test]
fn t3_02_draw_pile_deterministic_reshuffle_and_double_empty_safe_skip() {
    // Part A: deterministic reshuffle when draw pile runs out mid-draw
    let build_reshuffle = || {
        ScenarioBuilder::new(3002)
            .discard_pile(&[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ])
            .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
            .move_draw_pile_tail_to_hand(1, Seat(7))
            .start_at(Seat(0), Phase::Draw)
            .build()
    };

    let mut r1 = build_reshuffle();
    let mut r2 = build_reshuffle();
    let pinned_slash = r1.state().zones.draw_pile.as_slice()[0];

    let p1 = r1.expect_prompt(Seat(0));
    let p2 = r2.expect_prompt(Seat(0));
    assert_eq!(p1, p2);
    assert_eq!(r1.state().state_hash(), r2.state().state_hash());
    assert!(r1.state().zones.hand(Seat(0)).contains(&pinned_slash));
    assert_eq!(r1.state().zones.hand(Seat(0)).len(), 2);
    assert_eq!(r1.state().zones.discard_pile.len(), 0);
    assert!(
        r1.events()
            .iter()
            .any(|e| matches!(e, GameEvent::DeckReshuffled { card_count: 3 }))
    );
    // Negative: no empty-deck skip event when reshuffle satisfied the draw
    assert!(
        !r1.events()
            .iter()
            .any(|e| matches!(e, GameEvent::DrawSkippedEmptyDeck { .. }))
    );

    // Part B: both draw pile and discard pile empty -> safe degradation without panic
    let mut empty_runner = ScenarioBuilder::new(3003)
        .move_draw_pile_tail_to_hand(0, Seat(7))
        .start_at(Seat(0), Phase::Draw)
        .build();
    assert_eq!(empty_runner.state().zones.draw_pile.len(), 0);
    assert_eq!(empty_runner.state().zones.discard_pile.len(), 0);

    let p = empty_runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(empty_runner.state().zones.hand(Seat(0)).len(), 0);
    assert!(empty_runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DrawSkippedEmptyDeck {
            seat: Seat(0),
            requested: 2,
            actual: 0
        }
    )));
    // Negative: no reshuffle event when discard pile was also empty
    assert!(
        !empty_runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DeckReshuffled { .. }))
    );
    empty_runner.assert_invariants();
}

#[test]
fn t3_03_turned_over_seat_skips_turn_and_flips_face_up_preserving_hand() {
    let mut runner = ScenarioBuilder::new(3004)
        .seat_turned_over(Seat(0))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Peach)])
        .start_turn_at(Seat(0))
        .build();

    let prompt = runner.expect_prompt(Seat(1));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner.state().players[0].turned_over);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 1);
    assert!(
        runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::TurnSkippedByTurnedOver { seat: Seat(0) }))
    );
    // Negative: Seat 0 never entered any Phase
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::PhaseStarted { seat: Seat(0), .. }))
    );
    runner.assert_invariants();
}

#[test]
fn t3_04_safety_valve_terminates_match_as_draw_by_turn_limit_at_200() {
    let mut runner = ScenarioBuilder::new(3005)
        .turn_count(198)
        .start_turn_at(Seat(0))
        .build();

    // Turn 199 (Seat 0)
    runner.act(Seat(0), Action::EndPlayPhase);
    // Turn 200 (Seat 1)
    runner.act(Seat(1), Action::EndPlayPhase);
    // Turn 201 Start hits turn_count >= 200 safety valve
    let outcome = runner.step();
    assert_eq!(outcome, StepOutcome::Finished(MatchResult::DrawByTurnLimit));
    assert_eq!(runner.state().turn_count, 200);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::MatchFinished {
            result: MatchResult::DrawByTurnLimit
        }
    )));
    // Negative: Seat 2 never started turn 201
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::TurnStarted { seat: Seat(2), .. }))
    );
    runner.assert_invariants();
}

#[test]
fn t3_05_player_view_zero_leakage_across_8_seats_dead_observer_and_hidden_special_pile() {
    let runner = ScenarioBuilder::new(3006)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Renegade)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .seat_special_pile(
            Seat(2),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Peach)],
        )
        .seat_dead(Seat(3))
        .start_at(Seat(0), Phase::Play)
        .build();

    runner.assert_invariants();

    // Seat 0 (Lord) cannot see Seat 1's hand ID, Seat 1's Role, Seat 2's Qianxun cards, or draw pile IDs
    let v0 = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    assert_eq!(v0.seats[1].hand_count, 1);
    assert_eq!(v0.seats[1].role, None);
    assert_eq!(v0.seats[3].role, Some(Role::Renegade));
    let qx = v0.seats[2]
        .special_piles
        .iter()
        .find(|p| p.kind == SpecialPileKind::Qianxun)
        .unwrap();
    assert_eq!(qx.count, 1);
    assert_eq!(qx.visible_cards, None);

    // Dead Seat 3 before Finished sees no hand, no prompt, and no alive non-Lord hidden roles
    let v3 = project_view(runner.state(), ViewerScope::Seat(Seat(3)));
    assert!(v3.my_hand.is_empty());
    assert!(v3.my_prompt.is_none());
    for s in [Seat(1), Seat(2), Seat(4), Seat(5), Seat(6), Seat(7)] {
        assert_eq!(v3.seats[s.index()].role, None);
    }
    assert_eq!(v3.seats[0].role, Some(Role::Lord));

    // Confirm no other seat's hand CardId appears in any viewer's my_hand
    for s in 0..SEAT_COUNT {
        let view = project_view(runner.state(), ViewerScope::Seat(Seat(s)));
        for cv in &view.my_hand {
            assert_eq!(runner.state().zones.zone_of(cv.id), Zone::Hand(Seat(s)));
        }
    }
}

#[test]
fn t3_06_hidden_hand_slot_blind_pick_resolves_deterministically_without_leaking_card_id() {
    let build_pick = || {
        let mut runner = ScenarioBuilder::new(3007)
            .seat_hand(
                Seat(2),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Jink),
                    CardSpec::kind(CardKind::Peach),
                ],
            )
            .seat_equip(Seat(2), CardSpec::kind(CardKind::EightDiagram))
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = runner.expect_prompt(Seat(0));
        runner.state_mut().pending = Default::default();
        push_choose_zone_card(
            runner.state_mut(),
            ChooseZoneRequest {
                allow_hand: true,
                allow_equip: true,
                allow_judge: true,
                ..ChooseZoneRequest::new(Seat(0), Seat(2), Zone::Hand(Seat(0)), MoveReason::Obtain)
            },
        );
        runner
    };

    let mut r1 = build_pick();
    let mut r2 = build_pick();

    let p1 = r1.expect_prompt(Seat(0));
    let p2 = r2.expect_prompt(Seat(0));
    assert_eq!(p1, p2);

    let first_slot = match &p1.kind {
        PromptKind::ChooseZoneCard {
            target,
            hand_slots,
            equips,
            ..
        } => {
            assert_eq!(*target, Seat(2));
            assert_eq!(hand_slots.len(), 3);
            assert_eq!(equips.len(), 1);
            hand_slots[0]
        }
        other => panic!("expected ChooseZoneCard, got {other:?}"),
    };

    // Apply the same opaque HiddenHandSlot to both runners -> deterministic identical real card moved
    r1.apply(Action::PickZoneCard {
        pick: ZoneCardPick::Hand { slot: first_slot },
    })
    .unwrap();
    r2.apply(Action::PickZoneCard {
        pick: ZoneCardPick::Hand { slot: first_slot },
    })
    .unwrap();

    let _ = r1.expect_prompt(Seat(0));
    let _ = r2.expect_prompt(Seat(0));
    assert_eq!(r1.state().state_hash(), r2.state().state_hash());
    assert_eq!(r1.state().zones.hand(Seat(0)).len(), 1);
    assert_eq!(r1.state().zones.hand(Seat(2)).len(), 2);
}

#[test]
fn t3_07_state_hash_is_cross_run_identical_and_sensitive_to_state_and_rng_cursor() {
    let mut r1 = ScenarioBuilder::new(3008)
        .seat_hp(Seat(0), 2, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut r2 = ScenarioBuilder::new(3008)
        .seat_hp(Seat(0), 2, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let h_initial = r1.state().state_hash();
    assert_eq!(h_initial, r2.state().state_hash());

    r1.act(Seat(0), Action::EndPlayPhase);
    r2.act(Seat(0), Action::EndPlayPhase);
    let p1 = r1.expect_prompt(Seat(0));
    let p2 = r2.expect_prompt(Seat(0));
    assert_eq!(p1, p2);
    let discard_card = match p1.kind {
        PromptKind::SelectCards {
            selectable_cards, ..
        } => selectable_cards[0],
        other => panic!("expected Discard SelectCards, got {other:?}"),
    };
    r1.apply(Action::ConfirmCards {
        cards: vec![discard_card],
    })
    .unwrap();
    r2.apply(Action::ConfirmCards {
        cards: vec![discard_card],
    })
    .unwrap();
    let _ = r1.expect_prompt(Seat(1));
    let _ = r2.expect_prompt(Seat(1));

    assert_eq!(r1.state().state_hash(), r2.state().state_hash());
    assert_ne!(r1.state().state_hash(), h_initial);

    // Copy snapshot + advance RNG cursor -> hash must diverge
    let mut forked = *r1.state();
    let _ = forked.rng.next_u32();
    assert_ne!(forked.state_hash(), r1.state().state_hash());
}

#[test]
fn t3_08_trigger_window_bucket_order_and_lifo_cleanup_interruption() {
    let mut runner = ScenarioBuilder::new(3009)
        .seat_extra_skill(Seat(0), SkillId::HookLockedGeneralPrepare)
        .seat_extra_skill(Seat(0), SkillId::HookOptionalRulePrepare)
        .seat_extra_skill(Seat(2), SkillId::HookOptionalEquipPrepare)
        .seat_extra_skill(Seat(4), SkillId::HookOptionalGeneralPrepare)
        .start_at(Seat(0), Phase::Prepare)
        .build();

    // General bucket runs first: Seat 0 locked auto-runs, then Seat 4 optional General prompts before Seat 2 Equip!
    let p_gen = runner.expect_prompt(Seat(4));
    assert!(matches!(
        p_gen.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::PhasePrepareStart,
            ..
        }
    ));
    runner.pass_until(|p| matches!(p.kind, PromptKind::PlayPhase { .. }));

    // Now push ProcessingZone card + Qianxun card + nested barriers and trigger LIFO cascade cleanup
    let proc_card = runner.state().zones.draw_pile.as_slice()[0];
    let qx_card = runner.state().zones.draw_pile.as_slice()[1];
    runner
        .state_mut()
        .force_place_card_for_setup(proc_card, Zone::ProcessingZone);
    runner.state_mut().force_place_card_for_setup(
        qx_card,
        Zone::SpecialPile(Seat(5), SpecialPileKind::Qianxun),
    );
    runner
        .state_mut()
        .stack
        .push(StackEntry::boundary(Frame::CleanupBarrier(
            CleanupBarrierFrame {
                label_id: 10,
                flush_processing: false,
                return_qianxun_seat: Some(Seat(5)),
            },
        )));
    runner
        .state_mut()
        .stack
        .push(StackEntry::new(Frame::CleanupBarrier(
            CleanupBarrierFrame {
                label_id: 20,
                flush_processing: true,
                return_qianxun_seat: None,
            },
        )));
    interrupt_to_boundary(runner.state_mut());
    let _ = runner.expect_prompt(Seat(0));

    assert_eq!(runner.state().zones.zone_of(proc_card), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(qx_card), Zone::Hand(Seat(5)));
    let cleanup_labels: Vec<&str> = runner
        .events()
        .iter()
        .filter_map(|e| match e {
            GameEvent::CascadeCleanupExecuted { frame_label } => Some(frame_label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(cleanup_labels, vec!["barrier_20", "barrier_10"]);
    runner.assert_invariants();
}
