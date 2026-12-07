use sgs_core::engine::{push_judge, push_nullify_window};
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, CardId, CardKind, DamageElement, GameEvent, Phase, PromptKind, Rank, RespondKind, Role,
    Seat, SkillId, Suit, Timing, Zone, legal_actions,
};

fn use_card(card_id: CardId, targets: Vec<Seat>) -> Action {
    Action::UseCard {
        cards: vec![card_id],
        targets,
        as_card: None,
        recast: false,
        skill_id: None,
    }
}

fn respond_card(card_id: CardId) -> Action {
    Action::SubmitResponse {
        cards: vec![card_id],
        as_card: None,
        skill_id: None,
    }
}

/// Pass all prompts belonging to the active Nullify window for `trick_kind` (stopping as soon as
/// another trick's Nullify window, a Dying window, or any non-Nullify prompt appears).
fn pass_nullify_for(runner: &mut sgs_core::ScenarioRunner, trick_kind: CardKind) {
    let _ = runner.pass_until(|p| {
        !matches!(
            &p.kind,
            PromptKind::RespondCard {
                nullify_ctx: Some(ctx),
                ..
            } if ctx.trick_kind == trick_kind
        )
    });
}

#[test]
fn t1_judge_01_nullification_arbitrary_depth_nesting_and_seat_order_restart() {
    // Active turn seat is Seat(3); Seat(4) is dead so Seat Order is 3 -> 5 -> 6 -> 7 -> 0 -> 1 -> 2.
    // Seats hold 4 Nullifications total so we verify depths 0 -> 1 -> 2 -> 3 -> 4 (even = effective)
    // and also a separate 3-layer (odd = nullified) branch.
    let build = || {
        ScenarioBuilder::new(2301)
            .seat_dead(Seat(4))
            .seat_hand(
                Seat(3),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Nullification),
                ],
            )
            .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Nullification)])
            .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Nullification)])
            .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Nullification)])
            .start_at(Seat(3), Phase::Play)
            .build()
    };

    // Branch A: 4-layer nested Nullification (even depth -> original trick stays effective!)
    let mut r4 = build();
    let _ = r4.expect_prompt(Seat(3));
    r4.state_mut().pending = Default::default();

    let slash3 = r4.state().zones.hand(Seat(3))[0];
    let nul3 = r4.state().zones.hand(Seat(3))[1];
    let nul6 = r4.state().zones.hand(Seat(6))[0];
    let nul0 = r4.state().zones.hand(Seat(0))[0];
    let nul2 = r4.state().zones.hand(Seat(2))[0];

    push_nullify_window(
        r4.state_mut(),
        CardKind::ExNihilo,
        Some(Seat(3)),
        Some(Seat(3)),
    );

    // Depth 0: Seat 3 asked first (currently_effective = true)
    let p_d0_s3 = r4.expect_prompt(Seat(3));
    match &p_d0_s3.kind {
        PromptKind::RespondCard {
            respond_kind,
            required_cards,
            allow_pass,
            nullify_ctx: Some(ctx),
            ..
        } => {
            assert_eq!(*respond_kind, RespondKind::Use);
            assert_eq!(required_cards, &[CardKind::Nullification]);
            assert!(*allow_pass);
            assert_eq!(ctx.trick_kind, CardKind::ExNihilo);
            assert_eq!(ctx.target_seat, Some(Seat(3)));
            assert_eq!(ctx.depth, 0);
            assert!(ctx.currently_effective);
        }
        other => panic!("expected RespondCard with nullify_ctx, got {other:?}"),
    }
    // Non-Nullification card (Slash) must be rejected
    assert!(r4.apply(respond_card(slash3)).is_err());
    // Legal actions list Nullification + Pass
    let mut actions = Vec::new();
    legal_actions(r4.state(), &p_d0_s3, &mut actions);
    assert!(actions.contains(&respond_card(nul3)));
    assert!(actions.contains(&Action::Pass));
    assert!(!actions.contains(&respond_card(slash3)));

    // Seat 3 passes -> dead Seat 4 skipped -> Seat 5 passes -> Seat 6 plays Nullification #1
    r4.apply(Action::Pass).unwrap();
    r4.act(Seat(5), Action::Pass);
    r4.act(Seat(6), respond_card(nul6));

    // Depth 1: MUST immediately restart from active_turn_seat Seat(3) with depth=1, currently_effective=false!
    let p_d1_s3 = r4.expect_prompt(Seat(3));
    assert_eq!(r4.state().zones.zone_of(nul6), Zone::ProcessingZone);
    match &p_d1_s3.kind {
        PromptKind::RespondCard {
            nullify_ctx: Some(ctx),
            ..
        } => {
            assert_eq!(ctx.depth, 1);
            assert!(!ctx.currently_effective);
        }
        other => panic!("expected depth 1 RespondCard for Seat 3, got {other:?}"),
    }
    // Seat 3 plays Nullification #2 -> restarts at Seat(3) with depth=2, currently_effective=true!
    r4.apply(respond_card(nul3)).unwrap();
    let p_d2_s3 = r4.expect_prompt(Seat(3));
    match &p_d2_s3.kind {
        PromptKind::RespondCard {
            nullify_ctx: Some(ctx),
            ..
        } => {
            assert_eq!(ctx.depth, 2);
            assert!(ctx.currently_effective);
        }
        other => panic!("expected depth 2 RespondCard for Seat 3, got {other:?}"),
    }
    // Pass 3, 5, 6, 7 -> Seat 0 plays Nullification #3 -> depth=3, currently_effective=false
    r4.apply(Action::Pass).unwrap();
    r4.act(Seat(5), Action::Pass);
    r4.act(Seat(6), Action::Pass);
    r4.act(Seat(7), Action::Pass);
    r4.act(Seat(0), respond_card(nul0));

    // Depth 3: restarts at Seat 3! Pass 3, 5, 6, 7, 0, 1 -> Seat 2 plays Nullification #4 -> depth=4, currently_effective=true
    let p_d3_s3 = r4.expect_prompt(Seat(3));
    assert!(matches!(
        p_d3_s3.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.depth == 3 && !ctx.currently_effective
    ));
    r4.apply(Action::Pass).unwrap();
    r4.act(Seat(5), Action::Pass);
    r4.act(Seat(6), Action::Pass);
    r4.act(Seat(7), Action::Pass);
    r4.act(Seat(0), Action::Pass);
    r4.act(Seat(1), Action::Pass);
    r4.act(Seat(2), respond_card(nul2));

    // Depth 4: restarts at Seat 3 with depth=4, currently_effective=true; all 7 alive seats pass
    let p_d4_s3 = r4.expect_prompt(Seat(3));
    assert!(matches!(
        p_d4_s3.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.depth == 4 && ctx.currently_effective
    ));
    r4.all_pass_current_window();

    // Returns to PlayPhase: depth=4 even -> was_nullified = false; all 4 Nullifications in DiscardPile
    let back = r4.expect_prompt(Seat(3));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    for c in [nul3, nul6, nul0, nul2] {
        assert_eq!(r4.state().zones.zone_of(c), Zone::DiscardPile);
    }
    assert!(r4.state().zones.processing_zone().is_empty());
    assert!(r4.events().iter().any(|e| matches!(
        e,
        GameEvent::NullifyResolved {
            trick_kind: CardKind::ExNihilo,
            target_seat: Some(Seat(3)),
            depth: 4,
            was_nullified: false,
        }
    )));

    // Branch B: 3-layer nested Nullification (odd depth -> was_nullified = true!)
    let mut r3 = build();
    let _ = r3.expect_prompt(Seat(3));
    r3.state_mut().pending = Default::default();
    let nul3_b = r3.state().zones.hand(Seat(3))[1];
    let nul6_b = r3.state().zones.hand(Seat(6))[0];
    let nul0_b = r3.state().zones.hand(Seat(0))[0];

    push_nullify_window(
        r3.state_mut(),
        CardKind::ExNihilo,
        Some(Seat(3)),
        Some(Seat(3)),
    );
    r3.act(Seat(3), respond_card(nul3_b)); // depth 1
    r3.act(Seat(3), Action::Pass);
    r3.act(Seat(5), Action::Pass);
    r3.act(Seat(6), respond_card(nul6_b)); // depth 2
    r3.act(Seat(3), Action::Pass);
    r3.act(Seat(5), Action::Pass);
    r3.act(Seat(6), Action::Pass);
    r3.act(Seat(7), Action::Pass);
    r3.act(Seat(0), respond_card(nul0_b)); // depth 3
    r3.all_pass_current_window();

    let back3 = r3.expect_prompt(Seat(3));
    assert!(matches!(back3.kind, PromptKind::PlayPhase { .. }));
    assert!(r3.events().iter().any(|e| matches!(
        e,
        GameEvent::NullifyResolved {
            trick_kind: CardKind::ExNihilo,
            target_seat: Some(Seat(3)),
            depth: 3,
            was_nullified: true,
        }
    )));
}

#[test]
fn t1_judge_02_nullification_independent_per_target_isolation() {
    // Simulate a multi-target trick (e.g. SavageAssault) issuing independent Nullify windows
    // for Seat(1) and Seat(2): nullifying Seat(1) must NOT nullify Seat(2).
    let mut runner = ScenarioBuilder::new(2302)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();

    let nul1 = runner.state().zones.hand(Seat(1))[0];

    // Target 1: Seat(1) nullifies SavageAssault targeting Seat(1)
    push_nullify_window(
        runner.state_mut(),
        CardKind::SavageAssault,
        Some(Seat(0)),
        Some(Seat(1)),
    );
    runner.act(Seat(0), Action::Pass);
    let p1 = runner.expect_prompt(Seat(1));
    assert!(matches!(
        p1.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::SavageAssault && ctx.target_seat == Some(Seat(1)) && ctx.depth == 0
    ));
    runner.apply(respond_card(nul1)).unwrap();
    runner.all_pass_current_window();
    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::NullifyResolved {
            trick_kind: CardKind::SavageAssault,
            target_seat: Some(Seat(1)),
            depth: 1,
            was_nullified: true,
        }
    )));

    // Target 2: independent Nullify window for Seat(2) starts fresh at depth 0 and resolves effective!
    runner.state_mut().pending = Default::default();
    push_nullify_window(
        runner.state_mut(),
        CardKind::SavageAssault,
        Some(Seat(0)),
        Some(Seat(2)),
    );
    let p2 = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p2.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::SavageAssault && ctx.target_seat == Some(Seat(2)) && ctx.depth == 0 && ctx.currently_effective
    ));
    runner.all_pass_current_window();
    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::NullifyResolved {
            trick_kind: CardKind::SavageAssault,
            target_seat: Some(Seat(2)),
            depth: 0,
            was_nullified: false,
        }
    )));
}

#[test]
fn t1_judge_03_judge_lifecycle_reshuffle_double_empty_and_capture_hook() {
    // Part A: Normal Judge lifecycle -> DrawPile top -> ProcessingZone -> JudgeStarted -> JudgeResolved -> DiscardPile
    let mut runner = ScenarioBuilder::new(2303)
        .draw_pile_top(&[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let pinned_id = runner.state().zones.draw_pile()[0];
    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();

    push_judge(runner.state_mut(), Seat(0));
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::JudgeResolved {
            seat: Seat(0),
            card_id,
            suit: Suit::Spade,
            rank: Rank::SEVEN,
        } if *card_id == pinned_id
    )));
    assert_eq!(runner.state().zones.zone_of(pinned_id), Zone::DiscardPile);
    assert!(runner.state().zones.processing_zone().is_empty());

    let started_pos = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::JudgeStarted {
                    seat: Seat(0),
                    card_id,
                    suit: Suit::Spade,
                    rank: Rank::SEVEN,
                } if *card_id == pinned_id
            )
        })
        .expect("JudgeStarted emitted");
    let resolved_pos = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::JudgeResolved {
                    seat: Seat(0),
                    card_id,
                    suit: Suit::Spade,
                    rank: Rank::SEVEN,
                } if *card_id == pinned_id
            )
        })
        .expect("JudgeResolved emitted");
    assert!(started_pos < resolved_pos);

    // Part B: JudgeResolved capture hook (Tiandu seam) captures judge card to Hand instead of DiscardPile
    let mut r_cap = ScenarioBuilder::new(2304)
        .seat_extra_skill(Seat(0), SkillId::HookOptionalJudgeResolvedCapture)
        .draw_pile_top(&[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::THREE)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let cap_card = r_cap.state().zones.draw_pile()[0];
    let _ = r_cap.expect_prompt(Seat(0));
    r_cap.state_mut().pending = Default::default();

    push_judge(r_cap.state_mut(), Seat(0));
    let cap_prompt = r_cap.expect_prompt(Seat(0));
    assert!(matches!(
        cap_prompt.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::JudgeResolved,
            ..
        }
    ));
    r_cap
        .apply(Action::TriggerSkill {
            skill_id: SkillId::HookOptionalJudgeResolvedCapture,
        })
        .unwrap();
    let _ = r_cap.expect_prompt(Seat(0));
    assert_eq!(r_cap.state().zones.zone_of(cap_card), Zone::Hand(Seat(0)));
    assert!(r_cap.events().iter().any(|e| matches!(
        e,
        GameEvent::JudgeResolved { card_id, .. } if *card_id == cap_card
    )));

    // Part C: Empty DrawPile reshuffles DiscardPile; double-empty safely skips without panic
    let mut r_reshuffle = ScenarioBuilder::new(2305)
        .discard_pile(&[CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank::TWO)])
        .move_draw_pile_tail_to_hand(0, Seat(7))
        .start_at(Seat(0), Phase::Play)
        .build();
    assert!(r_reshuffle.state().zones.draw_pile().is_empty());
    let disc_card = r_reshuffle.state().zones.discard_pile()[0];
    let _ = r_reshuffle.expect_prompt(Seat(0));
    r_reshuffle.state_mut().pending = Default::default();

    push_judge(r_reshuffle.state_mut(), Seat(0));
    let _ = r_reshuffle.expect_prompt(Seat(0));
    assert!(r_reshuffle.events().iter().any(|e| matches!(
        e,
        GameEvent::JudgeResolved { card_id, .. } if *card_id == disc_card
    )));
    assert!(
        r_reshuffle
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DeckReshuffled { card_count: 1 }))
    );

    let mut r_empty = ScenarioBuilder::new(2306)
        .move_draw_pile_tail_to_hand(0, Seat(7))
        .start_at(Seat(0), Phase::Play)
        .build();
    assert!(r_empty.state().zones.draw_pile().is_empty());
    assert!(r_empty.state().zones.discard_pile().is_empty());
    let _ = r_empty.expect_prompt(Seat(0));
    r_empty.state_mut().pending = Default::default();
    r_empty.take_events();

    push_judge(r_empty.state_mut(), Seat(0));
    let _ = r_empty.expect_prompt(Seat(0));
    assert!(
        !r_empty
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::JudgeResolved { .. }))
    );
    assert!(r_empty.events().iter().any(|e| matches!(
        e,
        GameEvent::DrawSkippedEmptyDeck {
            seat: Seat(0),
            requested: 1,
            actual: 0,
        }
    )));
}

#[test]
fn t1_judge_04_retrial_single_pass_seat_order_and_once_per_seat_enforcement() {
    // Active turn seat is Seat(5). Seat(6) has TWO retrial skills (HookOptionalRetrialDiscard &
    // HookOptionalRetrialSwap) and 2 hand cards; Seat(1) has HookOptionalRetrialSwap and 2 hand cards.
    // Order from Seat(5): Seat(6) asked first, Seat(1) asked second.
    // Verify:
    // 1. If Seat(6) triggers retrial then cancels (Pass on SelectCards), retrial allowance is NOT burned.
    // 2. Once Seat(6) actually retrials (Guicai discard-style: old card -> DiscardPile), Seat(6) is NOT
    //    re-prompted for its second retrial skill in the same judge window!
    // 3. Seat(1) then retrials once (Guidao swap-style: obtains Seat(6)'s replacement card to Hand),
    //    and the window terminates WITHOUT looping back to Seat(6)!
    let mut runner = ScenarioBuilder::new(2307)
        .seat_extra_skill(Seat(6), SkillId::HookOptionalRetrialDiscard)
        .seat_extra_skill(Seat(6), SkillId::HookOptionalRetrialSwap)
        .seat_extra_skill(Seat(1), SkillId::HookOptionalRetrialSwap)
        .seat_hand(
            Seat(6),
            &[
                CardSpec::exact(CardKind::Slash, Suit::Club, Rank::FIVE),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank::FOUR),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::SIX),
                CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::EIGHT),
            ],
        )
        .draw_pile_top(&[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)])
        .start_at(Seat(5), Phase::Play)
        .build();

    let orig_judge = runner.state().zones.draw_pile()[0];
    let s6_club5 = runner.state().zones.hand(Seat(6))[0];
    let s1_heart6 = runner.state().zones.hand(Seat(1))[0];

    let _ = runner.expect_prompt(Seat(5));
    runner.state_mut().pending = Default::default();

    push_judge(runner.state_mut(), Seat(5));

    // 1st in Seat Order from Seat(5) with retrial skills: Seat(6)
    let p6_trig = runner.expect_prompt(Seat(6));
    match &p6_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::JudgeRetrial);
            assert_eq!(options.len(), 2);
        }
        other => panic!("expected JudgeRetrial ChooseTriggerSkill for Seat 6, got {other:?}"),
    }

    // Seat(6) picks HookOptionalRetrialSwap, then cancels SelectCards -> NOT burned, re-evaluated for remaining skill!
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::HookOptionalRetrialSwap,
        })
        .unwrap();
    let p6_cancel = runner.expect_prompt(Seat(6));
    assert!(matches!(p6_cancel.kind, PromptKind::SelectCards { .. }));
    runner.apply(Action::Pass).unwrap();

    // Seat(6) still hasn't retried, so remaining HookOptionalRetrialDiscard is still offered!
    let p6_retry = runner.expect_prompt(Seat(6));
    match &p6_retry.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::JudgeRetrial);
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::HookOptionalRetrialDiscard);
        }
        other => panic!("expected remaining retrial skill for Seat 6, got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::HookOptionalRetrialDiscard,
        })
        .unwrap();
    let p6_sel = runner.expect_prompt(Seat(6));
    assert!(matches!(p6_sel.kind, PromptKind::SelectCards { .. }));
    runner
        .apply(Action::ConfirmCards {
            cards: vec![s6_club5],
        })
        .unwrap();

    // Seat(6) retried -> original judge card goes to DiscardPile, s6_club5 enters ProcessingZone,
    // and next prompt MUST go directly to Seat(1) (NOT Seat(6) again!)
    let p1_trig = runner.expect_prompt(Seat(1));
    assert_eq!(runner.state().zones.zone_of(orig_judge), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(s6_club5), Zone::ProcessingZone);
    assert!(matches!(
        p1_trig.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::JudgeRetrial,
            ..
        }
    ));

    // Seat(1) retrials with HookOptionalRetrialSwap -> replaces s6_club5 with s1_heart6 and obtains s6_club5!
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::HookOptionalRetrialSwap,
        })
        .unwrap();
    let p1_sel = runner.expect_prompt(Seat(1));
    assert!(matches!(p1_sel.kind, PromptKind::SelectCards { .. }));
    runner
        .apply(Action::ConfirmCards {
            cards: vec![s1_heart6],
        })
        .unwrap();

    // Window MUST finish without looping back to Seat(6) or Seat(1)!
    let back = runner.expect_prompt(Seat(5));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    // Final judge result is Seat(1)'s Heart 6; s6_club5 was obtained into Seat(1)'s hand; s1_heart6 in DiscardPile!
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::JudgeResolved {
            seat: Seat(5),
            card_id,
            suit: Suit::Heart,
            rank: Rank::SIX,
        } if *card_id == s1_heart6
    )));
    assert_eq!(runner.state().zones.zone_of(s6_club5), Zone::Hand(Seat(1)));
    assert_eq!(runner.state().zones.zone_of(s1_heart6), Zone::DiscardPile);
    assert!(runner.state().zones.processing_zone().is_empty());

    // Exactly 2 JudgeRetried events (Seat 6 then Seat 1), never looping back
    let retrial_events: Vec<Seat> = runner
        .events()
        .iter()
        .filter_map(|e| match e {
            GameEvent::JudgeRetried { retrier, .. } => Some(*retrier),
            _ => None,
        })
        .collect();
    assert_eq!(retrial_events, vec![Seat(6), Seat(1)]);
}

#[test]
fn t1_judge_05_play_phase_delayed_trick_legality_distance_and_duplicate_exclusion() {
    // Seat(0) holds Indulgence x2, SupplyShortage x2, Lightning x2.
    // Seat(2) is distance 2 from Seat(0); Seat(1) is distance 1; Seat(7) has DefensiveHorse (+1) so distance 2!
    let mut runner = ScenarioBuilder::new(2308)
        .seat_equip(Seat(7), CardSpec::kind(CardKind::Jueying))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Indulgence),
                CardSpec::kind(CardKind::Indulgence),
                CardSpec::kind(CardKind::SupplyShortage),
                CardSpec::kind(CardKind::SupplyShortage),
                CardSpec::kind(CardKind::Lightning),
                CardSpec::kind(CardKind::Lightning),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let h0 = runner.state().zones.hand(Seat(0)).to_vec();
    let ind1 = h0[0];
    let ind2 = h0[1];
    let sup1 = h0[2];
    let sup2 = h0[3];
    let lit1 = h0[4];
    let lit2 = h0[5];

    let prompt = runner.expect_prompt(Seat(0));
    let playable = match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => playable_cards,
        other => panic!("expected PlayPhase, got {other:?}"),
    };
    assert_eq!(playable.len(), 6);

    // Indulgence: any other alive seat (e.g. Seat(4) at distance 4), NOT self
    let ind_hint = playable.iter().find(|h| h.card_id == ind1).unwrap();
    assert!(ind_hint.valid_targets.contains(&Seat(4)));
    assert!(!ind_hint.valid_targets.contains(&Seat(0)));
    assert!(runner.apply(use_card(ind1, vec![Seat(0)])).is_err());

    // SupplyShortage: distance <= 1 only -> Seat(1) valid, Seat(2) & Seat(7) (+1 horse) invalid
    let sup_hint = playable.iter().find(|h| h.card_id == sup1).unwrap();
    assert_eq!(sup_hint.valid_targets, vec![Seat(1)]);
    assert!(runner.apply(use_card(sup1, vec![Seat(2)])).is_err());
    assert!(runner.apply(use_card(sup1, vec![Seat(7)])).is_err());
    assert!(runner.apply(use_card(sup1, vec![Seat(0)])).is_err());

    // Lightning: self only (rejects targeting another seat)
    let lit_hint = playable.iter().find(|h| h.card_id == lit1).unwrap();
    assert_eq!(lit_hint.min_targets, 0);
    assert_eq!(lit_hint.max_targets, 0);
    assert!(runner.apply(use_card(lit1, vec![Seat(1)])).is_err());

    // Place Indulgence on Seat(4), SupplyShortage on Seat(1), Lightning on Seat(0)
    runner.apply(use_card(ind1, vec![Seat(4)])).unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(ind1), Zone::JudgeZone(Seat(4)));
    // Duplicate Indulgence on Seat(4) MUST be rejected!
    assert!(runner.apply(use_card(ind2, vec![Seat(4)])).is_err());

    runner.apply(use_card(sup1, vec![Seat(1)])).unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(sup1), Zone::JudgeZone(Seat(1)));
    // Duplicate SupplyShortage on Seat(1) MUST be rejected!
    assert!(runner.apply(use_card(sup2, vec![Seat(1)])).is_err());

    runner.apply(use_card(lit1, vec![])).unwrap();
    let p_after_lit = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(lit1), Zone::JudgeZone(Seat(0)));
    // Duplicate Lightning on Seat(0) MUST be rejected and no longer listed as playable!
    assert!(runner.apply(use_card(lit2, vec![])).is_err());
    match &p_after_lit.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            assert!(!playable_cards.iter().any(|h| h.card_id == lit2));
        }
        _ => unreachable!(),
    }
}

#[test]
fn t1_judge_06_judge_phase_lifo_order_indulgence_and_supply_shortage_effects_and_nullify() {
    // Part A: LIFO order & both hit -> skips BOTH DrawPhase and PlayPhase, jumps straight to Discard/End!
    // Seat(0) JudgeZone (oldest -> newest): Indulgence (placed 1st), SupplyShortage (placed 2nd).
    // LIFO: SupplyShortage judged FIRST (draw_pile[0] = Diamond 2 != Club -> skip Draw),
    //       Indulgence judged SECOND (draw_pile[1] = Club 3 != Heart -> skip Play).
    let mut r_both = ScenarioBuilder::new(2309)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::SupplyShortage), None)
        .draw_pile_top(&[
            CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank::TWO),
            CardSpec::exact(CardKind::Slash, Suit::Club, Rank::THREE),
        ])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let ind_id = r_both.state().zones.judge_zone(Seat(0))[0].card_id;
    let sup_id = r_both.state().zones.judge_zone(Seat(0))[1].card_id;

    // 1st Nullify window MUST be for SupplyShortage (LIFO top!)
    let p_first = r_both.expect_prompt(Seat(0));
    assert!(matches!(
        p_first.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::SupplyShortage && ctx.target_seat == Some(Seat(0))
    ));
    pass_nullify_for(&mut r_both, CardKind::SupplyShortage);

    // 2nd Nullify window MUST be for Indulgence
    let p_second = r_both.expect_prompt(Seat(0));
    assert!(matches!(
        p_second.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::Indulgence && ctx.target_seat == Some(Seat(0))
    ));
    pass_nullify_for(&mut r_both, CardKind::Indulgence);

    // Both hit -> Seat(0) skipped Draw and Play (0 hand cards so no Discard prompt), advances to Seat(1)'s PlayPhase!
    let next_turn_play = r_both.expect_prompt(Seat(1));
    assert!(matches!(next_turn_play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_both.state().zones.hand(Seat(0)).len(), 0); // Skipped Draw!
    assert_eq!(r_both.state().zones.zone_of(sup_id), Zone::DiscardPile);
    assert_eq!(r_both.state().zones.zone_of(ind_id), Zone::DiscardPile);
    assert!(r_both.events().iter().any(|e| matches!(
        e,
        GameEvent::PhaseSkipped {
            seat: Seat(0),
            phase: Phase::Draw
        }
    )));
    assert!(r_both.events().iter().any(|e| matches!(
        e,
        GameEvent::PhaseSkipped {
            seat: Seat(0),
            phase: Phase::Play
        }
    )));

    // Part B: Heart misses Indulgence, Club misses SupplyShortage -> Draw & Play proceed normally!
    let mut r_miss = ScenarioBuilder::new(2310)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::SupplyShortage), None)
        .draw_pile_top(&[
            CardSpec::exact(CardKind::Slash, Suit::Club, Rank::FOUR), // misses SupplyShortage
            CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::FOUR), // misses Indulgence
        ])
        .start_at(Seat(0), Phase::Judge)
        .build();
    pass_nullify_for(&mut r_miss, CardKind::SupplyShortage);
    pass_nullify_for(&mut r_miss, CardKind::Indulgence);
    let play0 = r_miss.expect_prompt(Seat(0));
    assert!(matches!(play0.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_miss.state().zones.hand(Seat(0)).len(), 2); // Drew 2 cards!
    assert!(
        !r_miss
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::PhaseSkipped { .. }))
    );

    // Part C: Indulgence & SupplyShortage nullified -> skip judge completely, cards go straight to DiscardPile!
    let mut r_nul = ScenarioBuilder::new(2311)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::SupplyShortage), None)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Nullification),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .start_at(Seat(0), Phase::Judge)
        .build();
    let nul_a = r_nul.state().zones.hand(Seat(0))[0];
    let nul_b = r_nul.state().zones.hand(Seat(0))[1];
    let ind_n = r_nul.state().zones.judge_zone(Seat(0))[0].card_id;
    let sup_n = r_nul.state().zones.judge_zone(Seat(0))[1].card_id;

    // Nullify SupplyShortage
    r_nul.act(Seat(0), respond_card(nul_a));
    pass_nullify_for(&mut r_nul, CardKind::SupplyShortage);
    // Nullify Indulgence
    r_nul.act(Seat(0), respond_card(nul_b));
    pass_nullify_for(&mut r_nul, CardKind::Indulgence);

    // Neither judged -> no JudgeStarted events, Seat(0) draws 2 and enters PlayPhase!
    let play_n = r_nul.expect_prompt(Seat(0));
    assert!(matches!(play_n.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_nul.state().zones.hand(Seat(0)).len(), 2);
    assert_eq!(r_nul.state().zones.zone_of(sup_n), Zone::DiscardPile);
    assert_eq!(r_nul.state().zones.zone_of(ind_n), Zone::DiscardPile);
    assert!(
        !r_nul
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::JudgeStarted { .. }))
    );
}

#[test]
fn t1_judge_07_lightning_hit_sourceless_thunder_dying_death_no_rebel_reward() {
    // Part A: Rebel Seat(3) (3 HP) has Indulgence + Lightning (LIFO top = Lightning).
    // Judge flips Spade 2 (boundary hit) -> 3 sourceless Thunder damage -> Dying -> all pass -> Death!
    // Verify:
    // - DamageDealt has source: None, amount: 3, element: Thunder
    // - Lightning ends in DiscardPile; Rebel's Indulgence & hand discarded by DeathDiscard
    // - Because source is None, NO seat draws the 3-card Rebel kill reward!
    // - Active turn seat death cleanly ends turn and advances to Seat(4) PlayPhase!
    let mut r_kill = ScenarioBuilder::new(2312)
        .seat_role(Seat(3), Role::Rebel)
        .seat_hp(Seat(3), 3, 3)
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Slash)])
        .seat_judge(Seat(3), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(3), CardSpec::kind(CardKind::Lightning), None)
        .draw_pile_top(&[CardSpec::exact(
            CardKind::EightDiagram,
            Suit::Spade,
            Rank::TWO,
        )])
        .start_at(Seat(3), Phase::Judge)
        .build();
    let ind3 = r_kill.state().zones.judge_zone(Seat(3))[0].card_id;
    let lit3 = r_kill.state().zones.judge_zone(Seat(3))[1].card_id;

    // All pass Nullify window for Lightning
    pass_nullify_for(&mut r_kill, CardKind::Lightning);

    // Seat(3) enters Dying (hp == 0, damage_source == None); all pass Dying rescue
    let dying_p = r_kill.expect_prompt(Seat(3));
    assert!(matches!(
        dying_p.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(ref ctx),
            source_seat: None,
            ..
        } if ctx.dying_seat == Seat(3) && ctx.peaches_needed == 1
    ));
    r_kill.all_pass_current_window();

    // Seat(3) dies -> turn cleanly interrupted -> Seat(4) enters PlayPhase (with 2 drawn cards)
    let p4 = r_kill.expect_prompt(Seat(4));
    assert!(matches!(p4.kind, PromptKind::PlayPhase { .. }));
    assert!(!r_kill.state().players[3].alive);
    assert_eq!(r_kill.state().zones.zone_of(lit3), Zone::DiscardPile);
    assert_eq!(r_kill.state().zones.zone_of(ind3), Zone::DiscardPile);
    assert!(r_kill.state().zones.processing_zone().is_empty());

    // Verify 3 sourceless Thunder damage and PlayerDied { killer: None }
    assert!(r_kill.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: None,
            target: Seat(3),
            amount: 3,
            element: DamageElement::Thunder,
        }
    )));
    assert!(r_kill.events().iter().any(|e| matches!(
        e,
        GameEvent::PlayerDied {
            seat: Seat(3),
            killer: None,
            ..
        }
    )));
    // No other seat received Rebel kill draw reward (only Seat 4 drew 2 for its own DrawPhase)
    for s in 0..8u8 {
        if s != 4 {
            assert_eq!(
                r_kill.state().zones.hand(Seat(s)).len(),
                0,
                "seat {s} should not have drawn Rebel kill reward for sourceless Lightning"
            );
        }
    }

    // Part B: Exact Spade 2..=9 boundary verification — Spade 9 hits, Spade A and Spade 10 miss!
    let mut r_s9 = ScenarioBuilder::new(2313)
        .seat_hp(Seat(0), 4, 4)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Lightning), None)
        .draw_pile_top(&[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::NINE)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    r_s9.all_pass_current_window();
    let _ = r_s9.expect_prompt(Seat(0));
    assert_eq!(r_s9.state().players[0].hp, 1); // 4 - 3 = 1 (Spade 9 hit!)

    for (seed, spec) in [
        (
            2314,
            CardSpec::exact(CardKind::Duel, Suit::Spade, Rank::ACE),
        ),
        (
            2315,
            CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::TEN),
        ),
    ] {
        let mut r_miss = ScenarioBuilder::new(seed)
            .seat_hp(Seat(0), 4, 4)
            .seat_judge(Seat(0), CardSpec::kind(CardKind::Lightning), None)
            .draw_pile_top(&[spec])
            .start_at(Seat(0), Phase::Judge)
            .build();
        let lit_id = r_miss.state().zones.judge_zone(Seat(0))[0].card_id;
        r_miss.all_pass_current_window();
        let _ = r_miss.expect_prompt(Seat(0));
        assert_eq!(r_miss.state().players[0].hp, 4); // Missed!
        assert_eq!(
            r_miss.state().zones.zone_of(lit_id),
            Zone::JudgeZone(Seat(1))
        );
    }
}

#[test]
fn t1_judge_08_lightning_miss_and_nullified_pass_skip_existing_and_self_wrap() {
    // Part A: OL Critical Rule — Lightning NULLIFIED skips judge AND STILL passes to next alive
    // seat without Lightning (skipping dead Seat(1) and Seat(2) which already has Lightning -> Seat(3))!
    let mut r_nul = ScenarioBuilder::new(2316)
        .seat_dead(Seat(1))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Lightning), None)
        .seat_judge(Seat(2), CardSpec::kind(CardKind::Lightning), None)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let lit0 = r_nul.state().zones.judge_zone(Seat(0))[0].card_id;
    let lit2 = r_nul.state().zones.judge_zone(Seat(2))[0].card_id;
    let nul0 = r_nul.state().zones.hand(Seat(0))[0];

    r_nul.act(Seat(0), respond_card(nul0));
    r_nul.all_pass_current_window();

    let p0 = r_nul.expect_prompt(Seat(0));
    assert!(matches!(p0.kind, PromptKind::PlayPhase { .. }));
    assert!(
        !r_nul
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::JudgeStarted { .. }))
    );
    assert_eq!(r_nul.state().zones.zone_of(lit0), Zone::JudgeZone(Seat(3)));
    assert_eq!(r_nul.state().zones.zone_of(lit2), Zone::JudgeZone(Seat(2)));
    assert!(r_nul.state().zones.judge_zone(Seat(0)).is_empty());

    // Part B: Double-nullified Lightning (depth 2 -> effective again!) runs judge and hits!
    let mut r_dbl = ScenarioBuilder::new(2317)
        .seat_hp(Seat(0), 4, 4)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Lightning), None)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Nullification)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .draw_pile_top(&[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let lit_dbl = r_dbl.state().zones.judge_zone(Seat(0))[0].card_id;
    let nul_s0 = r_dbl.state().zones.hand(Seat(0))[0];
    let nul_s1 = r_dbl.state().zones.hand(Seat(1))[0];

    r_dbl.act(Seat(0), respond_card(nul_s0)); // depth 1 (nullified)
    r_dbl.act(Seat(0), Action::Pass);
    r_dbl.act(Seat(1), respond_card(nul_s1)); // depth 2 (effective again!)
    r_dbl.all_pass_current_window();

    let p0_dbl = r_dbl.expect_prompt(Seat(0));
    assert!(matches!(p0_dbl.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_dbl.state().players[0].hp, 1); // 4 - 3 = 1
    assert_eq!(r_dbl.state().zones.zone_of(lit_dbl), Zone::DiscardPile);

    // Part C: Wrap-back edge case — only Seat(0) and Seat(1) alive, BOTH have Lightning.
    // Seat(0)'s Lightning misses -> skips Seat(1) (already has Lightning) -> wraps back to Seat(0)'s
    // JudgeZone and MUST NOT infinite-loop re-judging in the same JudgePhase!
    let mut r_wrap = ScenarioBuilder::new(2318)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Lightning), None)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Lightning), None)
        .draw_pile_top(&[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::THREE)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let lit_w0 = r_wrap.state().zones.judge_zone(Seat(0))[0].card_id;
    let lit_w1 = r_wrap.state().zones.judge_zone(Seat(1))[0].card_id;

    r_wrap.all_pass_current_window();
    // Must exit JudgePhase cleanly into Seat(0)'s PlayPhase without re-judging!
    let p0_wrap = r_wrap.expect_prompt(Seat(0));
    assert!(matches!(p0_wrap.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        r_wrap.state().zones.zone_of(lit_w0),
        Zone::JudgeZone(Seat(0))
    );
    assert_eq!(
        r_wrap.state().zones.zone_of(lit_w1),
        Zone::JudgeZone(Seat(1))
    );
    let judge_count = r_wrap
        .events()
        .iter()
        .filter(|e| matches!(e, GameEvent::JudgeStarted { .. }))
        .count();
    assert_eq!(judge_count, 1);
}

#[test]
fn t1_judge_09_end_to_end_play_phase_placement_and_retrial_flips_delayed_trick_outcome() {
    // Seat(0) plays Indulgence onto Seat(1) during Seat(0)'s PlayPhase, ends PlayPhase.
    // On Seat(1)'s JudgePhase, draw_pile flips Spade 7 (would hit Indulgence),
    // Seat(2) uses HookOptionalRetrialDiscard with Heart 6 -> Indulgence misses -> Seat(1) enters PlayPhase!
    let mut runner = ScenarioBuilder::new(2319)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Indulgence)])
        .seat_extra_skill(Seat(2), SkillId::HookOptionalRetrialDiscard)
        .seat_hand(
            Seat(2),
            &[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::SIX)],
        )
        .draw_pile_top(&[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ind0 = runner.state().zones.hand(Seat(0))[0];
    let heart6 = runner.state().zones.hand(Seat(2))[0];

    // Seat(0) places Indulgence on Seat(1) and ends PlayPhase
    runner.act(Seat(0), use_card(ind0, vec![Seat(1)]));
    runner.act(Seat(0), Action::EndPlayPhase);

    // Seat(1)'s JudgePhase opens Nullify window for Indulgence
    let p_nul = runner.expect_prompt(Seat(1));
    assert!(matches!(
        p_nul.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::Indulgence && ctx.target_seat == Some(Seat(1))
    ));
    pass_nullify_for(&mut runner, CardKind::Indulgence);

    // Judge flips Spade 7 -> Seat(2) retrials with Heart 6!
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::HookOptionalRetrialDiscard,
        },
    );
    runner.act(
        Seat(2),
        Action::ConfirmCards {
            cards: vec![heart6],
        },
    );

    // Retrial saved Seat(1): Indulgence missed -> Seat(1) draws 2 cards and reaches PlayPhase!
    let play1 = runner.expect_prompt(Seat(1));
    assert!(matches!(play1.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 2);
    assert_eq!(runner.state().zones.zone_of(ind0), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(heart6), Zone::DiscardPile);
    assert!(!runner.events().iter().any(|e| matches!(
        e,
        GameEvent::PhaseSkipped {
            seat: Seat(1),
            phase: Phase::Play
        }
    )));
}
