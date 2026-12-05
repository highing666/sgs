use sgs_core::engine::{push_damage, push_lose_hp, push_slash};
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::state::{CleanupBarrierFrame, Frame, StackEntry};
use sgs_core::{
    Action, CardKind, CardPlay, DamageElement, EquipSlot, GameEvent, MatchResult, MoveReason,
    NoopSink, Phase, PromptKind, RespondKind, Role, Seat, SkillId, SpecialPileKind, StepOutcome,
    Suit, Zone, legal_actions,
};

fn use_card(card_id: sgs_core::CardId, targets: Vec<Seat>) -> Action {
    Action::UseCard {
        cards: vec![card_id],
        targets,
        as_card: None,
        recast: false,
        skill_id: None,
    }
}

fn respond_card(card_id: sgs_core::CardId) -> Action {
    Action::SubmitResponse {
        cards: vec![card_id],
        as_card: None,
        skill_id: None,
    }
}

#[test]
fn t1_combat_01_normal_fire_thunder_slash_jink_range_and_limit() {
    // Seat 0 (Lord) has Normal Slash, Fire Slash, Thunder Slash, and ZhugeCrossbow is NOT equipped
    // Seat 1 (distance 1) has 1 Jink; Seat 2 (distance 2) is out of range 1.
    let mut runner = ScenarioBuilder::new(1001)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::ThunderSlash),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let hand0 = runner.state().zones.hand(Seat(0)).to_vec();
    let slash_id = hand0[0];
    let fire_slash_id = hand0[1];
    let jink_id = runner.state().zones.hand(Seat(1))[0];

    let prompt = runner.expect_prompt(Seat(0));
    let playable = match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => playable_cards,
        other => panic!("expected PlayPhase, got {other:?}"),
    };
    assert_eq!(playable.len(), 3);
    // Range 1 from Seat 0 hits Seat 1 and Seat 7 only (Seat 2 is distance 2)
    let slash_hint = playable.iter().find(|h| h.card_id == slash_id).unwrap();
    assert!(slash_hint.valid_targets.contains(&Seat(1)));
    assert!(slash_hint.valid_targets.contains(&Seat(7)));
    assert!(!slash_hint.valid_targets.contains(&Seat(2)));

    // Out-of-range target Seat 2 is rejected
    assert!(runner.apply(use_card(slash_id, vec![Seat(2)])).is_err());

    // Self-target is rejected
    assert!(runner.apply(use_card(slash_id, vec![Seat(0)])).is_err());

    // Use Normal Slash on Seat 1 -> Seat 1 prompted for Jink (RespondKind::Use)
    runner.apply(use_card(slash_id, vec![Seat(1)])).unwrap();
    let jink_prompt = runner.expect_prompt(Seat(1));
    match &jink_prompt.kind {
        PromptKind::RespondCard {
            respond_kind,
            required_cards,
            allow_pass,
            source_seat,
            target_seat,
            ..
        } => {
            assert_eq!(*respond_kind, RespondKind::Use);
            assert_eq!(required_cards, &[CardKind::Jink]);
            assert!(*allow_pass);
            assert_eq!(*source_seat, Some(Seat(0)));
            assert_eq!(*target_seat, Some(Seat(1)));
        }
        other => panic!("expected RespondCard for Jink, got {other:?}"),
    }

    // While Seat 1 decides, Slash is in ProcessingZone
    assert_eq!(runner.state().zones.zone_of(slash_id), Zone::ProcessingZone);

    // Seat 1 dodges with Jink -> no damage dealt, both Slash and Jink end up in DiscardPile
    let mut actions = Vec::new();
    legal_actions(runner.state(), &jink_prompt, &mut actions);
    assert!(actions.contains(&respond_card(jink_id)));
    assert!(actions.contains(&Action::Pass));

    runner.apply(respond_card(jink_id)).unwrap();
    let back_to_play = runner.expect_prompt(Seat(0));
    assert!(matches!(back_to_play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        runner.state().players[1].max_hp
    );
    assert_eq!(runner.state().zones.zone_of(slash_id), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(jink_id), Zone::DiscardPile);
    assert!(runner.state().zones.processing_zone.is_empty());
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );

    // Once-per-turn Slash limit reached: FireSlash is now rejected in PlayPhase
    assert!(
        runner
            .apply(use_card(fire_slash_id, vec![Seat(1)]))
            .is_err()
    );
    match &back_to_play.kind {
        PromptKind::PlayPhase { playable_cards, .. } => assert!(playable_cards.is_empty()),
        _ => unreachable!(),
    }

    // Verify FireSlash & ThunderSlash carry Fire & Thunder elements when hitting
    let mut elem_runner = ScenarioBuilder::new(1002)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::ThunderSlash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let f_id = elem_runner.state().zones.hand(Seat(0))[0];
    let t_id = elem_runner.state().zones.hand(Seat(0))[1];
    let hp_before = elem_runner.state().players[1].hp;

    elem_runner.act(Seat(0), use_card(f_id, vec![Seat(1)]));
    elem_runner.act(Seat(1), Action::Pass);
    elem_runner.act(Seat(0), use_card(t_id, vec![Seat(1)]));
    elem_runner.act(Seat(1), Action::Pass);
    let _ = elem_runner.expect_prompt(Seat(0));

    assert_eq!(elem_runner.state().players[1].hp, hp_before - 2);
    assert!(elem_runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(1),
            amount: 1,
            element: DamageElement::Fire
        }
    )));
    assert!(elem_runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(1),
            amount: 1,
            element: DamageElement::Thunder
        }
    )));
}

#[test]
fn t1_combat_02_peach_in_play_phase_heals_wounded_and_rejects_full_hp() {
    let mut runner = ScenarioBuilder::new(1003)
        .seat_hp(Seat(0), 3, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let p1 = runner.state().zones.hand(Seat(0))[0];
    let p2 = runner.state().zones.hand(Seat(0))[1];

    // Cannot target another seat with PlayPhase Peach
    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.apply(use_card(p1, vec![Seat(1)])).is_err());

    // Self-heal from 3 -> 4
    runner.apply(use_card(p1, vec![])).unwrap();
    let prompt = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 4);
    assert_eq!(runner.state().zones.zone_of(p1), Zone::DiscardPile);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::HpRecovered {
            seat: Seat(0),
            amount: 1
        }
    )));

    // At full HP (4/4), second Peach is not playable and rejected
    match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => assert!(playable_cards.is_empty()),
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    assert!(runner.apply(use_card(p2, vec![])).is_err());
}

#[test]
fn t1_combat_03_alcohol_buffs_next_slash_consumed_on_jink_and_resets_at_turn_end() {
    // Part A: Alcohol + Slash hits for 2 damage, second Alcohol in same PlayPhase rejected
    let mut runner = ScenarioBuilder::new(1004)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc1 = runner.state().zones.hand(Seat(0))[0];
    let alc2 = runner.state().zones.hand(Seat(0))[1];
    let slash = runner.state().zones.hand(Seat(0))[2];

    runner.act(Seat(0), use_card(alc1, vec![]));
    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.state().players[0].drunk);
    assert_eq!(runner.state().players[0].alcohol_used_in_play, 1);
    assert_eq!(runner.state().zones.zone_of(alc1), Zone::DiscardPile);

    // Second Alcohol in same PlayPhase rejected
    assert!(runner.apply(use_card(alc2, vec![])).is_err());

    // Slash deals 2 damage and clears drunk
    runner.apply(use_card(slash, vec![Seat(1)])).unwrap();
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 2);
    assert!(!runner.state().players[0].drunk);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(1),
            amount: 2,
            element: DamageElement::Normal
        }
    )));

    // Still cannot use second Alcohol after drunk cleared (PlayPhase quota already used!)
    assert!(runner.apply(use_card(alc2, vec![])).is_err());

    // Part B: Alcohol is consumed when Slash is Jinked -> subsequent ZhugeCrossbow Slash deals 1
    let mut jink_runner = ScenarioBuilder::new(1005)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let a_id = jink_runner.state().zones.hand(Seat(0))[0];
    let s1 = jink_runner.state().zones.hand(Seat(0))[1];
    let s2 = jink_runner.state().zones.hand(Seat(0))[2];
    let j_id = jink_runner.state().zones.hand(Seat(1))[0];

    jink_runner.act(Seat(0), use_card(a_id, vec![]));
    jink_runner.act(Seat(0), use_card(s1, vec![Seat(1)]));
    jink_runner.act(Seat(1), respond_card(j_id));
    // Now drunk must already be cleared!
    let _ = jink_runner.expect_prompt(Seat(0));
    assert!(!jink_runner.state().players[0].drunk);

    // Second Slash hits for 1 damage, NOT 2
    jink_runner.apply(use_card(s2, vec![Seat(1)])).unwrap();
    jink_runner.act(Seat(1), Action::Pass);
    let _ = jink_runner.expect_prompt(Seat(0));
    assert_eq!(jink_runner.state().players[1].hp, 3);

    // Part C: Unused Alcohol drunk state clears at turn end
    let mut end_runner = ScenarioBuilder::new(1006)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Alcohol)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let a3 = end_runner.state().zones.hand(Seat(0))[0];
    end_runner.act(Seat(0), use_card(a3, vec![]));
    let _ = end_runner.expect_prompt(Seat(0));
    assert!(end_runner.state().players[0].drunk);
    end_runner.apply(Action::EndPlayPhase).unwrap();
    let _ = end_runner.expect_prompt(Seat(1));
    assert!(!end_runner.state().players[0].drunk);
    assert_eq!(end_runner.state().players[0].alcohol_used_in_play, 0);
}

#[test]
fn t1_combat_04_damage_vs_lose_hp_strict_separation_and_hooks() {
    // Part A: Damage triggers DamageModify (+1) and Damaged (draw 1)
    let mut dmg_runner = ScenarioBuilder::new(1007)
        .seat_hp(Seat(1), 4, 4)
        .seat_extra_skill(Seat(1), SkillId::HookDamageModifyPlusOne)
        .seat_extra_skill(Seat(1), SkillId::HookDamagedDrawOne)
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = dmg_runner.expect_prompt(Seat(0));
    dmg_runner.state_mut().pending = Default::default();
    push_damage(
        dmg_runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Fire,
        false,
        None,
    );
    let _ = dmg_runner.expect_prompt(Seat(0));
    assert_eq!(dmg_runner.state().players[1].hp, 2); // 1 base + 1 DamageModify = 2
    assert_eq!(dmg_runner.state().zones.hand(Seat(1)).len(), 1); // Damaged hook drew 1
    assert!(dmg_runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(1),
            amount: 2,
            element: DamageElement::Fire
        }
    )));
    assert!(
        !dmg_runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::HpLost { .. }))
    );

    // Part B: BeforeDamage prevention cancels Damage completely (0 HP lost, no DamageDealt, no Damaged)
    let mut prev_runner = ScenarioBuilder::new(1008)
        .seat_hp(Seat(1), 4, 4)
        .seat_extra_skill(Seat(1), SkillId::HookBeforeDamagePrevent)
        .seat_extra_skill(Seat(1), SkillId::HookDamagedDrawOne)
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = prev_runner.expect_prompt(Seat(0));
    prev_runner.state_mut().pending = Default::default();
    push_damage(
        prev_runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        2,
        DamageElement::Thunder,
        false,
        None,
    );
    let _ = prev_runner.expect_prompt(Seat(0));
    assert_eq!(prev_runner.state().players[1].hp, 4);
    assert_eq!(prev_runner.state().zones.hand(Seat(1)).len(), 0);
    assert!(
        !prev_runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );

    // Part C: LoseHp bypasses BeforeDamage prevention, DamageModify (+1), AND Damaged draw hooks!
    let mut lose_runner = ScenarioBuilder::new(1009)
        .seat_hp(Seat(1), 4, 4)
        .seat_extra_skill(Seat(1), SkillId::HookBeforeDamagePrevent)
        .seat_extra_skill(Seat(1), SkillId::HookDamageModifyPlusOne)
        .seat_extra_skill(Seat(1), SkillId::HookDamagedDrawOne)
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lose_runner.expect_prompt(Seat(0));
    lose_runner.state_mut().pending = Default::default();
    push_lose_hp(lose_runner.state_mut(), Seat(1), 1);
    let _ = lose_runner.expect_prompt(Seat(0));
    assert_eq!(lose_runner.state().players[1].hp, 3); // strictly 1 lost, not prevented, not +1
    assert_eq!(lose_runner.state().zones.hand(Seat(1)).len(), 0); // Damaged hook NOT triggered
    assert!(lose_runner.events().iter().any(|e| matches!(
        e,
        GameEvent::HpLost {
            seat: Seat(1),
            amount: 1
        }
    )));
    assert!(
        !lose_runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );
    assert!(
        !lose_runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::SkillTriggered { .. }))
    );
}

#[test]
fn t1_combat_05_dying_sequential_seat_order_and_single_seat_consecutive_rescue() {
    // Active turn is Seat 3. Seat 4 is dead (skipped, distance 3 -> 5 is 1!).
    // Seat 3 drinks Alcohol + Slashes Seat 5 (1 HP) -> Seat 5 drops to -1 HP (needs 2 peaches).
    // Seat 6 holds 2 Peaches; Seat 7 holds 1 Peach.
    let build_scenario = || {
        ScenarioBuilder::new(1010)
            .seat_dead(Seat(4))
            .seat_hp(Seat(5), 1, 4)
            .seat_hand(
                Seat(3),
                &[
                    CardSpec::kind(CardKind::Alcohol),
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Alcohol),
                ],
            )
            .seat_hand(
                Seat(6),
                &[
                    CardSpec::kind(CardKind::Peach),
                    CardSpec::kind(CardKind::Peach),
                ],
            )
            .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Peach)])
            .seat_extra_skill(Seat(5), SkillId::HookDamagedDrawOne)
            .start_at(Seat(3), Phase::Play)
            .build()
    };

    // Branch A: Seat 6 rescues consecutively with Peach #1 then Peach #2 without advancing
    let mut r_consec = build_scenario();
    let h3 = r_consec.state().zones.hand(Seat(3)).to_vec();
    let h6 = r_consec.state().zones.hand(Seat(6)).to_vec();
    r_consec.act(Seat(3), use_card(h3[0], vec![])); // Alcohol
    r_consec.act(Seat(3), use_card(h3[1], vec![Seat(5)])); // Slash Seat 5
    r_consec.act(Seat(5), Action::Pass); // No Jink -> takes 2 dmg -> hp = -1 -> Dying

    // 1st asked: active turn seat = Seat(3) (allow_alcohol = false)
    let p3 = r_consec.expect_prompt(Seat(3));
    match &p3.kind {
        PromptKind::RespondCard {
            respond_kind,
            dying_ctx: Some(ctx),
            ..
        } => {
            assert_eq!(*respond_kind, RespondKind::Use);
            assert_eq!(ctx.dying_seat, Seat(5));
            assert_eq!(ctx.peaches_needed, 2);
            assert!(!ctx.allow_alcohol);
        }
        other => panic!("expected Dying RespondCard for Seat 3, got {other:?}"),
    }
    // Non-dying Seat 3 cannot use Alcohol to save Seat 5
    assert!(r_consec.apply(respond_card(h3[2])).is_err());
    r_consec.apply(Action::Pass).unwrap();

    // Dead Seat 4 is skipped -> 2nd asked is Seat 5 (allow_alcohol = true)
    let p5 = r_consec.expect_prompt(Seat(5));
    match &p5.kind {
        PromptKind::RespondCard {
            dying_ctx: Some(ctx),
            ..
        } => {
            assert_eq!(ctx.dying_seat, Seat(5));
            assert_eq!(ctx.peaches_needed, 2);
            assert!(ctx.allow_alcohol);
        }
        other => panic!("expected Dying RespondCard for Seat 5, got {other:?}"),
    }
    r_consec.apply(Action::Pass).unwrap();

    // 3rd asked: Seat 6 uses Peach #1 -> Seat 5 hp becomes 0 -> MUST re-ask Seat 6!
    let p6_first = r_consec.expect_prompt(Seat(6));
    assert!(matches!(
        p6_first.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(ref ctx),
            ..
        } if ctx.peaches_needed == 2 && !ctx.allow_alcohol
    ));
    r_consec.apply(respond_card(h6[0])).unwrap();

    let p6_second = r_consec.expect_prompt(Seat(6));
    assert_eq!(r_consec.state().players[5].hp, 0);
    assert!(matches!(
        p6_second.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(ref ctx),
            ..
        } if ctx.peaches_needed == 1 && !ctx.allow_alcohol
    ));

    // Seat 6 uses Peach #2 -> Seat 5 hp becomes 1 -> exits Dying, Damaged hook runs, returns to Seat 3 PlayPhase
    r_consec.apply(respond_card(h6[1])).unwrap();
    let back = r_consec.expect_prompt(Seat(3));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_consec.state().players[5].hp, 1);
    assert!(r_consec.state().players[5].alive);
    // Survived Dying -> Damaged hook triggered after rescue
    assert_eq!(r_consec.state().zones.hand(Seat(5)).len(), 1);
    assert!(r_consec.state().zones.processing_zone.is_empty());

    // Branch B: Seat 6 saves once then Passes -> advances to Seat 7 who finishes the save
    let mut r_handoff = build_scenario();
    let h3b = r_handoff.state().zones.hand(Seat(3)).to_vec();
    let h6b = r_handoff.state().zones.hand(Seat(6)).to_vec();
    let h7b = r_handoff.state().zones.hand(Seat(7)).to_vec();
    r_handoff.act(Seat(3), use_card(h3b[0], vec![]));
    r_handoff.act(Seat(3), use_card(h3b[1], vec![Seat(5)]));
    r_handoff.act(Seat(5), Action::Pass);
    r_handoff.act(Seat(3), Action::Pass);
    r_handoff.act(Seat(5), Action::Pass);
    r_handoff.act(Seat(6), respond_card(h6b[0])); // Seat 5 hp -> 0
    r_handoff.act(Seat(6), Action::Pass); // Seat 6 gives up -> advances to Seat 7
    let p7 = r_handoff.expect_prompt(Seat(7));
    assert!(matches!(
        p7.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(ref ctx),
            ..
        } if ctx.peaches_needed == 1 && !ctx.allow_alcohol
    ));
    r_handoff.apply(respond_card(h7b[0])).unwrap();
    let back_b = r_handoff.expect_prompt(Seat(3));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_handoff.state().players[5].hp, 1);
}

#[test]
fn t1_combat_06_dying_self_alcohol_does_not_consume_play_phase_quota_and_lose_hp_triggers_dying() {
    // Part A: LoseHp drops Seat 0 to 0 HP -> Dying self-Alcohol saves without consuming PlayPhase Alcohol quota
    let mut runner = ScenarioBuilder::new(1011)
        .seat_hp(Seat(0), 1, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_extra_skill(Seat(0), SkillId::HookDamagedDrawOne)
        .start_at(Seat(0), Phase::Play)
        .build();
    let h0 = runner.state().zones.hand(Seat(0)).to_vec();
    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();

    push_lose_hp(runner.state_mut(), Seat(0), 1);

    // Seat 0 asked first for Dying (allow_alcohol = true)
    let p0 = runner.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::RespondCard {
            dying_ctx: Some(ctx),
            required_cards,
            ..
        } => {
            assert_eq!(ctx.dying_seat, Seat(0));
            assert_eq!(ctx.peaches_needed, 1);
            assert!(ctx.allow_alcohol);
            assert!(required_cards.contains(&CardKind::Peach));
            assert!(required_cards.contains(&CardKind::Alcohol));
        }
        other => panic!("expected Dying RespondCard for Seat 0, got {other:?}"),
    }
    runner.apply(respond_card(h0[0])).unwrap();

    // Back in PlayPhase: hp=1, NOT drunk, alcohol_used_in_play==0, Damaged hook did NOT trigger!
    let play = runner.expect_prompt(Seat(0));
    assert!(matches!(play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[0].hp, 1);
    assert!(!runner.state().players[0].drunk);
    assert_eq!(runner.state().players[0].alcohol_used_in_play, 0);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 2); // No Damaged draw!

    // Seat 0 can STILL use Alcohol #2 in PlayPhase for +1 Slash damage!
    runner.apply(use_card(h0[1], vec![])).unwrap();
    runner.act(Seat(0), use_card(h0[2], vec![Seat(1)]));
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 2);

    // Part B: Reverse direction — PlayPhase Alcohol already used -> Dying self-Alcohol STILL allowed!
    let mut rev = ScenarioBuilder::new(1012)
        .seat_hp(Seat(0), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let rh0 = rev.state().zones.hand(Seat(0)).to_vec();
    rev.act(Seat(0), use_card(rh0[0], vec![]));
    let _ = rev.expect_prompt(Seat(0));
    assert_eq!(rev.state().players[0].alcohol_used_in_play, 1);
    rev.state_mut().pending = Default::default();
    push_lose_hp(rev.state_mut(), Seat(0), 1);

    let p_dying = rev.expect_prompt(Seat(0));
    assert!(matches!(
        p_dying.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(ref ctx),
            ..
        } if ctx.allow_alcohol
    ));
    rev.apply(respond_card(rh0[1])).unwrap();
    let _ = rev.expect_prompt(Seat(0));
    assert_eq!(rev.state().players[0].hp, 1);
    assert_eq!(rev.state().players[0].alcohol_used_in_play, 1);
}

#[test]
fn t1_combat_07_death_win_priority_before_hooks_discards_and_rewards() {
    // Subcase A: Lord dies & sole surviving Renegade -> RenegadeWin (no discards/hooks/rewards)
    let mut r_renegade = ScenarioBuilder::new(1020)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(7), Role::Renegade)
        .seat_hp(Seat(0), 1, 5)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .seat_dead(Seat(1))
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_extra_skill(Seat(7), SkillId::HookBeforeDeathCaptureAll)
        .start_at(Seat(7), Phase::Play)
        .build();
    let s7 = r_renegade.state().zones.hand(Seat(7))[0];
    let lord_card = r_renegade.state().zones.hand(Seat(0))[0];
    r_renegade.act(Seat(7), use_card(s7, vec![Seat(0)]));
    r_renegade.act(Seat(0), Action::Pass); // Skip Jink -> 0 HP -> Dying
    r_renegade.all_pass_current_window();
    let out = r_renegade.step();
    assert_eq!(out, StepOutcome::Finished(MatchResult::RenegadeWin));
    assert!(!r_renegade.state().players[0].alive);
    assert!(r_renegade.state().players[0].role_revealed);
    // Win check ran BEFORE death hook & death discard: Lord's card was NOT captured or death-discarded
    assert_eq!(
        r_renegade.state().zones.zone_of(lord_card),
        Zone::Hand(Seat(0))
    );
    assert!(
        !r_renegade
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::SkillTriggered { .. }))
    );

    // Subcase B: Lord dies with 1 Renegade + 1 Loyalist alive (0 Rebels) -> RebelWin!
    let mut r_rebel_over_renegade = ScenarioBuilder::new(1021)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(7), Role::Renegade)
        .seat_hp(Seat(0), 1, 5)
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .start_at(Seat(7), Phase::Play)
        .build();
    let s7b = r_rebel_over_renegade.state().zones.hand(Seat(7))[0];
    r_rebel_over_renegade.act(Seat(7), use_card(s7b, vec![Seat(0)]));
    r_rebel_over_renegade.act(Seat(0), Action::Pass);
    r_rebel_over_renegade.all_pass_current_window();
    assert_eq!(
        r_rebel_over_renegade.step(),
        StepOutcome::Finished(MatchResult::RebelWin)
    );

    // Subcase C: Lord kills the LAST Rebel (Renegade already dead) -> LordLoyalistWin BEFORE draw-3!
    let mut r_lord = ScenarioBuilder::new(1022)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_extra_skill(Seat(2), SkillId::HookBeforeDeathCaptureAll)
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0 = r_lord.state().zones.hand(Seat(0))[0];
    r_lord.act(Seat(0), use_card(s0, vec![Seat(1)]));
    r_lord.act(Seat(1), Action::Pass);
    r_lord.all_pass_current_window();
    assert_eq!(
        r_lord.step(),
        StepOutcome::Finished(MatchResult::LordLoyalistWin)
    );
    // Lord must NOT have drawn 3 cards (win priority precedes rewards!)
    assert_eq!(r_lord.state().zones.hand(Seat(0)).len(), 0);
    assert!(
        !r_lord
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::SkillTriggered { .. }))
    );
}

#[test]
fn t1_combat_08_death_discards_all_zones_before_rewards_and_lord_penalty_keeps_judge() {
    // Subcase A: Lord kills Rebel (another Rebel at Seat 4 alive) -> all 4 dead zones discarded BEFORE Lord draws 3
    let mut r_rebel_kill = ScenarioBuilder::new(1023)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_special_pile(
            Seat(1),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Peach)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0 = r_rebel_kill.state().zones.hand(Seat(0))[0];
    let dead_hand = r_rebel_kill.state().zones.hand(Seat(1))[0];
    let dead_equip = r_rebel_kill
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();
    let dead_judge = r_rebel_kill.state().zones.judge_zone(Seat(1))[0].card_id;
    let dead_special = r_rebel_kill
        .state()
        .zones
        .special_pile_iter(Seat(1), SpecialPileKind::Qianxun)
        .next()
        .unwrap();

    r_rebel_kill.act(Seat(0), use_card(s0, vec![Seat(1)]));
    r_rebel_kill.act(Seat(1), Action::Pass);
    r_rebel_kill.all_pass_current_window();
    let back = r_rebel_kill.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    assert!(!r_rebel_kill.state().players[1].alive);
    assert!(r_rebel_kill.state().players[1].role_revealed);
    // All 4 zones of dead Rebel discarded to DiscardPile
    for c in [dead_hand, dead_equip, dead_judge, dead_special] {
        assert_eq!(r_rebel_kill.state().zones.zone_of(c), Zone::DiscardPile);
    }
    assert!(r_rebel_kill.state().zones.hand(Seat(1)).is_empty());
    assert!(r_rebel_kill.state().zones.judge_zone(Seat(1)).is_empty());
    assert_eq!(
        r_rebel_kill
            .state()
            .zones
            .special_pile_count(Seat(1), SpecialPileKind::Qianxun),
        0
    );
    // Lord drew 3 cards reward AFTER death discard
    assert_eq!(r_rebel_kill.state().zones.hand(Seat(0)).len(), 3);
    let last_death_discard_idx = r_rebel_kill
        .events()
        .iter()
        .rposition(|e| {
            matches!(
                e,
                GameEvent::CardsMoved {
                    reason: MoveReason::DeathDiscard,
                    ..
                }
            )
        })
        .expect("DeathDiscard event emitted");
    let draw_reward_idx = r_rebel_kill
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::CardsMoved {
                    to: Zone::Hand(Seat(0)),
                    reason: MoveReason::Draw,
                    ..
                }
            )
        })
        .expect("Lord draw-3 reward event emitted");
    assert!(last_death_discard_idx < draw_reward_idx);

    // Subcase A2: BeforeDeath hook (Cao Pi Xingshang seam) intercepts dead seat's cards BEFORE DeathDiscard
    let mut r_hook = ScenarioBuilder::new(1024)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_extra_skill(Seat(2), SkillId::HookBeforeDeathCaptureAll)
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0h = r_hook.state().zones.hand(Seat(0))[0];
    let cap_h = r_hook.state().zones.hand(Seat(1))[0];
    let cap_e = r_hook
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .unwrap();
    r_hook.act(Seat(0), use_card(s0h, vec![Seat(1)]));
    r_hook.act(Seat(1), Action::Pass);
    r_hook.all_pass_current_window();
    let _ = r_hook.expect_prompt(Seat(0));
    assert_eq!(r_hook.state().zones.zone_of(cap_h), Zone::Hand(Seat(2)));
    assert_eq!(r_hook.state().zones.zone_of(cap_e), Zone::Hand(Seat(2)));

    // Subcase B: Rebel friendly-fire kills another Rebel -> Rebel killer STILL draws 3!
    let mut r_ff = ScenarioBuilder::new(1025)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_hp(Seat(4), 1, 4)
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(3), Phase::Play)
        .build();
    let s3 = r_ff.state().zones.hand(Seat(3))[0];
    r_ff.act(Seat(3), use_card(s3, vec![Seat(4)]));
    r_ff.act(Seat(4), Action::Pass);
    r_ff.all_pass_current_window();
    let _ = r_ff.expect_prompt(Seat(3));
    assert_eq!(r_ff.state().zones.hand(Seat(3)).len(), 3);

    // Subcase C: Sourceless Damage (source: None) killing a Rebel -> nobody draws 3
    let mut r_nosrc = ScenarioBuilder::new(1026)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = r_nosrc.expect_prompt(Seat(0));
    r_nosrc.state_mut().pending = Default::default();
    push_damage(
        r_nosrc.state_mut(),
        None,
        Seat(1),
        1,
        DamageElement::Thunder,
        false,
        None,
    );
    r_nosrc.all_pass_current_window();
    let _ = r_nosrc.expect_prompt(Seat(0));
    assert!(!r_nosrc.state().players[1].alive);
    assert_eq!(r_nosrc.state().zones.hand(Seat(0)).len(), 0);

    // Subcase D: Lord kills Loyalist -> Lord discards ALL Hand + EquipmentZone, KEEPS JudgeZone!
    let mut r_penalty = ScenarioBuilder::new(1027)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(4), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::KylinBow))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0p = r_penalty.state().zones.hand(Seat(0))[0];
    let lord_peach = r_penalty.state().zones.hand(Seat(0))[1];
    let lord_jink = r_penalty.state().zones.hand(Seat(0))[2];
    let lord_weapon = r_penalty
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .unwrap();
    let lord_armor = r_penalty
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .unwrap();
    let lord_judge = r_penalty.state().zones.judge_zone(Seat(0))[0].card_id;

    r_penalty.act(Seat(0), use_card(s0p, vec![Seat(1)]));
    r_penalty.act(Seat(1), Action::Pass);
    r_penalty.all_pass_current_window();
    let _ = r_penalty.expect_prompt(Seat(0));

    assert!(!r_penalty.state().players[1].alive);
    assert!(r_penalty.state().zones.hand(Seat(0)).is_empty());
    assert_eq!(
        r_penalty.state().zones.equip(Seat(0), EquipSlot::Weapon),
        None
    );
    assert_eq!(
        r_penalty.state().zones.equip(Seat(0), EquipSlot::Armor),
        None
    );
    for c in [lord_peach, lord_jink, lord_weapon, lord_armor] {
        assert_eq!(r_penalty.state().zones.zone_of(c), Zone::DiscardPile);
    }
    // JudgeZone MUST remain untouched!
    assert_eq!(r_penalty.state().zones.judge_zone(Seat(0)).len(), 1);
    assert_eq!(
        r_penalty.state().zones.zone_of(lord_judge),
        Zone::JudgeZone(Seat(0))
    );
}

#[test]
fn t1_combat_09_active_turn_seat_death_cascade_lifo_cleanup_ends_turn_cleanly() {
    // Active turn seat (Seat 1, Rebel) dies mid-PlayPhase while ProcessingZone holds a card
    // and Seat 5 has a Qianxun CleanupBarrier on the continuation stack.
    let mut runner = ScenarioBuilder::new(1028)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_special_pile(
            Seat(5),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Peach)],
        )
        .start_at(Seat(1), Phase::Play)
        .build();

    let _ = runner.expect_prompt(Seat(1));
    let proc_card = runner.state().zones.draw_pile.as_slice()[0];
    let qx_card = runner
        .state()
        .zones
        .special_pile_iter(Seat(5), SpecialPileKind::Qianxun)
        .next()
        .unwrap();
    let dead_hand_card = runner.state().zones.hand(Seat(1))[0];

    runner.state_mut().pending = Default::default();
    runner
        .state_mut()
        .force_place_card_for_setup(proc_card, Zone::ProcessingZone);
    // Push two cleanup barriers to confirm strict LIFO unwind on active-turn seat death
    runner
        .state_mut()
        .stack
        .push(StackEntry::new(Frame::CleanupBarrier(
            CleanupBarrierFrame {
                label_id: 1,
                flush_processing: false,
                return_qianxun_seat: Some(Seat(5)),
            },
        )));
    runner
        .state_mut()
        .stack
        .push(StackEntry::new(Frame::CleanupBarrier(
            CleanupBarrierFrame {
                label_id: 2,
                flush_processing: true,
                return_qianxun_seat: None,
            },
        )));

    // Seat 1 loses 1 HP -> Dying -> all pass -> Seat 1 dies during Seat 1's own turn!
    push_lose_hp(runner.state_mut(), Seat(1), 1);
    runner.all_pass_current_window();

    // Turn must cleanly unwind LIFO and advance directly to Seat 2's PlayPhase without panic!
    let next_prompt = runner.expect_prompt(Seat(2));
    assert!(matches!(next_prompt.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner.state().players[1].alive);
    assert!(runner.state().zones.processing_zone.is_empty());
    assert_eq!(runner.state().zones.zone_of(proc_card), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.zone_of(dead_hand_card),
        Zone::DiscardPile
    );
    assert_eq!(runner.state().zones.zone_of(qx_card), Zone::Hand(Seat(5)));
    assert!(
        runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::TurnEnded { seat: Seat(1) }))
    );
    let cleanup_labels: Vec<&str> = runner
        .events()
        .iter()
        .filter_map(|e| match e {
            GameEvent::CascadeCleanupExecuted { frame_label } => Some(frame_label.as_str()),
            _ => None,
        })
        .collect();
    // Strict LIFO order: barrier_2 before barrier_1 before phase
    let pos_b2 = cleanup_labels
        .iter()
        .position(|&l| l == "barrier_2")
        .expect("barrier_2 cleaned");
    let pos_b1 = cleanup_labels
        .iter()
        .position(|&l| l == "barrier_1")
        .expect("barrier_1 cleaned");
    let pos_phase = cleanup_labels
        .iter()
        .position(|&l| l == "phase")
        .expect("phase cleaned");
    assert!(pos_b2 < pos_b1 && pos_b1 < pos_phase);
    runner.assert_invariants();
}

#[test]
fn t1_combat_10_multi_target_drunk_slash_applies_bonus_per_hit_and_lose_hp_rebel_death_draws_zero()
{
    // Part A: Multi-target drunk Slash (Halberd seam): Alcohol +1 applies to every hit target
    // even if an earlier target Jinks; targets resolve in Seat Order.
    let mut runner = ScenarioBuilder::new(1029)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_drunk(Seat(0))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    let slash_id = runner.state().zones.hand(Seat(0))[0];
    let jink_id = runner.state().zones.hand(Seat(1))[0];
    runner.state_mut().pending = Default::default();
    let mut noop = NoopSink;
    // Pass targets in reverse order [Seat(2), Seat(1)] to prove Seat Order sorting [Seat(1), Seat(2)]
    push_slash(
        runner.state_mut(),
        Seat(0),
        CardPlay::from_physical(slash_id),
        &[Seat(2), Seat(1)],
        false,
        false,
        1,
        &mut noop,
    );

    // Seat 1 asked first -> dodges with Jink
    runner.act(Seat(1), respond_card(jink_id));
    // Seat 2 asked second -> passes -> takes 2 Fire damage (1 base + 1 drunk)!
    runner.act(Seat(2), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);
    assert_eq!(runner.state().players[2].hp, 2);
    assert!(!runner.state().players[0].drunk);
    assert!(runner.state().zones.processing_zone.is_empty());

    // Part B: LoseHp killing a Rebel has no damage source -> 0 cards drawn
    let mut r_lose = ScenarioBuilder::new(1030)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = r_lose.expect_prompt(Seat(0));
    r_lose.state_mut().pending = Default::default();
    push_lose_hp(r_lose.state_mut(), Seat(1), 1);
    r_lose.all_pass_current_window();
    let _ = r_lose.expect_prompt(Seat(0));
    assert!(!r_lose.state().players[1].alive);
    assert_eq!(r_lose.state().zones.hand(Seat(0)).len(), 0);
}
