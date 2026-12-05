use sgs_core::queries::{
    attack_range, distance, in_attack_range, is_valid_card_target, slash_limit,
};
use sgs_core::{
    Action, ActionError, CardKind, CardPlay, ChooseZoneRequest, DamageElement, EquipSlot,
    GameEvent, MoveReason, NoopSink, Phase, PromptKind, RespondKind, Role, ScenarioBuilder, Seat,
    SkillId, SkillSource, Suit, Timing, ViewerScope, Zone, ZoneCardPick, armor_blocks_trick,
    project_view, push_choose_zone_card, push_damage, push_eight_diagram, push_lose_hp, push_slash,
};

#[test]
fn t1_equip_01_play_phase_equip_all_four_slots_and_atomic_slot_replacement() {
    let mut runner = ScenarioBuilder::new(2601)
        .seat_hand(
            Seat(0),
            &[
                CardKind::KylinBow.into(),
                CardKind::RenwangShield.into(),
                CardKind::Chitu.into(),
                CardKind::Jueying.into(),
                CardKind::ZhugeCrossbow.into(),
                CardKind::VineArmor.into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let kylin = runner.state().zones.hand(Seat(0))[0];
    let renwang = runner.state().zones.hand(Seat(0))[1];
    let chitu = runner.state().zones.hand(Seat(0))[2];
    let jueying = runner.state().zones.hand(Seat(0))[3];
    let crossbow = runner.state().zones.hand(Seat(0))[4];
    let vine = runner.state().zones.hand(Seat(0))[5];

    // 1. All 6 equipment cards must appear as 0-target playable cards in PlayPhase.
    let prompt = runner.expect_prompt(Seat(0));
    match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            for card in [kylin, renwang, chitu, jueying, crossbow, vine] {
                let hint = playable_cards
                    .iter()
                    .find(|h| h.card_id == card)
                    .unwrap_or_else(|| panic!("equip card {card:?} missing from playable_cards"));
                assert_eq!(hint.min_targets, 0);
                assert_eq!(hint.max_targets, 0);
            }
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // 2. Equipping onto another seat must be rejected.
    let err = runner
        .apply(Action::UseCard {
            cards: vec![kylin],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .unwrap_err();
    assert!(matches!(err, ActionError::InvalidTargetSelection(_)));

    // 3. Equip all four slots sequentially.
    for card in [kylin, renwang, chitu, jueying] {
        runner.act(
            Seat(0),
            Action::UseCard {
                cards: vec![card],
                targets: vec![],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
    }
    let _ = runner.expect_prompt(Seat(0));

    assert_eq!(
        runner.state().zones.equip(Seat(0), EquipSlot::Weapon),
        Some(kylin)
    );
    assert_eq!(
        runner.state().zones.equip(Seat(0), EquipSlot::Armor),
        Some(renwang)
    );
    assert_eq!(
        runner
            .state()
            .zones
            .equip(Seat(0), EquipSlot::OffensiveHorse),
        Some(chitu)
    );
    assert_eq!(
        runner
            .state()
            .zones
            .equip(Seat(0), EquipSlot::DefensiveHorse),
        Some(jueying)
    );
    assert_eq!(attack_range(runner.state(), Seat(0)), 5);
    assert_eq!(slash_limit(runner.state(), Seat(0)), Some(1));

    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    assert_eq!(view.seats[0].equips.weapon.map(|c| c.id), Some(kylin));
    assert_eq!(view.seats[0].equips.armor.map(|c| c.id), Some(renwang));
    assert_eq!(
        view.seats[0].equips.offensive_horse.map(|c| c.id),
        Some(chitu)
    );
    assert_eq!(
        view.seats[0].equips.defensive_horse.map(|c| c.id),
        Some(jueying)
    );

    // 4. Replace Weapon (KylinBow -> ZhugeCrossbow): old weapon moves to DiscardPile,
    // attack range drops 5 -> 1 and slash_limit becomes unlimited immediately.
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![crossbow],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.expect_prompt(Seat(0));

    assert_eq!(
        runner.state().zones.equip(Seat(0), EquipSlot::Weapon),
        Some(crossbow)
    );
    assert_eq!(runner.state().zones.zone_of(kylin), Zone::DiscardPile);
    assert_eq!(attack_range(runner.state(), Seat(0)), 1);
    assert_eq!(slash_limit(runner.state(), Seat(0)), None);

    let events = runner.take_events();
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::CardsMoved {
            cards,
            from: Zone::EquipmentZone(Seat(0), EquipSlot::Weapon),
            to: Zone::DiscardPile,
            reason: MoveReason::Equip,
        } if cards == &vec![kylin]
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::CardsMoved {
            cards,
            from: Zone::Hand(Seat(0)),
            to: Zone::EquipmentZone(Seat(0), EquipSlot::Weapon),
            reason: MoveReason::Equip,
        } if cards == &vec![crossbow]
    )));

    // 5. Replace Armor (RenwangShield -> VineArmor).
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![vine],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(
        runner.state().zones.equip(Seat(0), EquipSlot::Armor),
        Some(vine)
    );
    assert_eq!(runner.state().zones.zone_of(renwang), Zone::DiscardPile);
}

#[test]
fn t1_equip_02_horses_distance_attack_range_target_legality_and_player_view_sync() {
    let mut runner = ScenarioBuilder::new(2602)
        .seat_hand(
            Seat(0),
            &[
                CardKind::Slash.into(),
                CardKind::SupplyShortage.into(),
                CardKind::Snatch.into(),
                CardKind::Chitu.into(),
                CardKind::Dayuan.into(),
            ],
        )
        .seat_hand(Seat(1), &[CardKind::Peach.into()])
        .seat_hand(Seat(2), &[CardKind::Peach.into()])
        .seat_equip(Seat(1), CardKind::Dilu.into())
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = runner.state().zones.hand(Seat(0))[0];
    let supply = runner.state().zones.hand(Seat(0))[1];
    let snatch = runner.state().zones.hand(Seat(0))[2];
    let chitu = runner.state().zones.hand(Seat(0))[3];
    let dayuan = runner.state().zones.hand(Seat(0))[4];
    let snatch_play = CardPlay::from_physical(snatch);

    // Seat 1 has +1 DefensiveHorse (Dilu): distance 0 -> 1 becomes 2, so Seat 1 is out of range
    // for Slash (unarmed range 1), SupplyShortage (distance 1), and Snatch (distance 1).
    // Meanwhile Seat 7 (adjacent on the other side, no +1 horse) is still distance 1!
    // And Seat 1's own view to Seat 0 is unaffected (+1 only affects incoming distance).
    let view0 = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    assert_eq!(view0.seats[1].distance_from_me, Some(2));
    assert!(!view0.seats[1].in_my_attack_range);
    assert_eq!(view0.seats[2].distance_from_me, Some(2));
    assert!(!view0.seats[2].in_my_attack_range);
    assert_eq!(view0.seats[7].distance_from_me, Some(1));
    assert!(view0.seats[7].in_my_attack_range);

    let view1 = project_view(runner.state(), ViewerScope::Seat(Seat(1)));
    assert_eq!(view1.seats[0].distance_from_me, Some(1));
    assert!(view1.seats[0].in_my_attack_range);

    assert!(!is_valid_card_target(
        runner.state(),
        Seat(0),
        &snatch_play,
        Seat(1)
    ));
    assert!(!is_valid_card_target(
        runner.state(),
        Seat(0),
        &snatch_play,
        Seat(2)
    ));

    let prompt = runner.expect_prompt(Seat(0));
    match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            let slash_hint = playable_cards.iter().find(|h| h.card_id == slash).unwrap();
            assert!(!slash_hint.valid_targets.contains(&Seat(1)));
            assert!(!slash_hint.valid_targets.contains(&Seat(2)));
            assert!(slash_hint.valid_targets.contains(&Seat(7)));

            let supply_hint = playable_cards.iter().find(|h| h.card_id == supply).unwrap();
            assert!(!supply_hint.valid_targets.contains(&Seat(1)));
            assert!(!supply_hint.valid_targets.contains(&Seat(2)));
            assert!(supply_hint.valid_targets.contains(&Seat(7)));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Equip -1 OffensiveHorse (Chitu) on Seat 0:
    // - Seat 1 (+1 and -1 cancel -> 1)
    // - Seat 2 (2 - 1 -> 1)
    // - Seat 7 (1 - 1 -> floored at 1!)
    // - Incoming distance Seat 1 -> Seat 0 remains 1.
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![chitu],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let prompt = runner.expect_prompt(Seat(0));

    let view0 = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    assert_eq!(view0.seats[1].distance_from_me, Some(1));
    assert!(view0.seats[1].in_my_attack_range);
    assert_eq!(view0.seats[2].distance_from_me, Some(1));
    assert!(view0.seats[2].in_my_attack_range);
    assert_eq!(view0.seats[7].distance_from_me, Some(1));
    assert!(view0.seats[7].in_my_attack_range);
    assert_eq!(distance(runner.state(), Seat(0), Seat(3)), Some(2));
    assert_eq!(distance(runner.state(), Seat(1), Seat(0)), Some(1));

    assert!(is_valid_card_target(
        runner.state(),
        Seat(0),
        &snatch_play,
        Seat(1)
    ));
    assert!(is_valid_card_target(
        runner.state(),
        Seat(0),
        &snatch_play,
        Seat(2)
    ));

    match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            let slash_hint = playable_cards.iter().find(|h| h.card_id == slash).unwrap();
            assert!(slash_hint.valid_targets.contains(&Seat(1)));
            assert!(slash_hint.valid_targets.contains(&Seat(2)));
            assert!(slash_hint.valid_targets.contains(&Seat(7)));

            let supply_hint = playable_cards.iter().find(|h| h.card_id == supply).unwrap();
            assert!(supply_hint.valid_targets.contains(&Seat(1)));
            assert!(supply_hint.valid_targets.contains(&Seat(2)));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Replace Chitu with Dayuan (-1): distance stays 1, Chitu discarded.
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![dayuan],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(chitu), Zone::DiscardPile);
    assert_eq!(
        runner
            .state()
            .zones
            .equip(Seat(0), EquipSlot::OffensiveHorse),
        Some(dayuan)
    );
    assert!(in_attack_range(runner.state(), Seat(0), Seat(2)));

    // Dismantle Seat 0's -1 horse via ChooseZoneCard: distance & PlayerView revert immediately.
    runner.state_mut().pending = Default::default();
    push_choose_zone_card(
        runner.state_mut(),
        ChooseZoneRequest {
            allow_equip: true,
            ..ChooseZoneRequest::new(Seat(1), Seat(0), Zone::DiscardPile, MoveReason::Discard)
        },
    );
    runner.act(
        Seat(1),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::OffensiveHorse,
            },
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(dayuan), Zone::DiscardPile);
    let view0 = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    assert_eq!(view0.seats[1].distance_from_me, Some(2));
    assert!(!view0.seats[1].in_my_attack_range);
    assert_eq!(view0.seats[2].distance_from_me, Some(2));
    assert!(!view0.seats[2].in_my_attack_range);
}

#[test]
fn t1_equip_03_renwang_shield_blocks_black_slash_allows_red_colorless_and_ignore_armor() {
    let mut runner = ScenarioBuilder::new(2603)
        .seat_hp(Seat(1), 6, 6)
        .seat_equip(Seat(0), CardKind::ZhugeCrossbow.into())
        .seat_equip(Seat(1), CardKind::RenwangShield.into())
        .seat_hand(
            Seat(0),
            &[
                (CardKind::Slash, Suit::Spade).into(),
                (CardKind::ThunderSlash, Suit::Club).into(),
                (CardKind::Slash, Suit::Heart).into(),
                (CardKind::FireSlash, Suit::Diamond).into(),
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::Slash, Suit::Spade).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let black_slash = runner.state().zones.hand(Seat(0))[0];
    let black_thunder = runner.state().zones.hand(Seat(0))[1];
    let red_slash = runner.state().zones.hand(Seat(0))[2];
    let red_fire = runner.state().zones.hand(Seat(0))[3];
    let red_card = runner.state().zones.hand(Seat(0))[4];
    let black_card = runner.state().zones.hand(Seat(0))[5];

    // 1. Black Normal Slash -> nullified by RenwangShield (no Jink prompt, no damage).
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![black_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 6);
    assert_eq!(runner.state().zones.zone_of(black_slash), Zone::DiscardPile);
    let events = runner.take_events();
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(1),
            skill_id: SkillId::RenwangShield,
            ..
        }
    )));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );

    // 2. Black Thunder Slash -> also nullified by RenwangShield.
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![black_thunder],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 6);
    assert_eq!(
        runner.state().zones.zone_of(black_thunder),
        Zone::DiscardPile
    );

    // 3. Red Normal Slash -> passes through RenwangShield (prompts Jink -> Pass -> 1 damage).
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);

    // 4. Red Fire Slash -> passes through RenwangShield (prompts Jink -> Pass -> 1 damage).
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_fire],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // 5. Colorless Virtual Slash (e.g. Spear red + black) -> passes through RenwangShield!
    runner.state_mut().pending = Default::default();
    let colorless_play = CardPlay::from_virtual(
        CardKind::Slash,
        &[red_card, black_card],
        Some(SkillId::Spear),
    );
    push_slash(
        runner.state_mut(),
        Seat(0),
        colorless_play,
        &[Seat(1)],
        false,
        false,
        1,
        &mut NoopSink,
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);

    // 6. 0-card Virtual Colorless Slash -> passes through RenwangShield!
    runner.state_mut().pending = Default::default();
    let zero_card_play = CardPlay::from_virtual(CardKind::Slash, &[], None);
    push_slash(
        runner.state_mut(),
        Seat(0),
        zero_card_play,
        &[Seat(1)],
        false,
        false,
        1,
        &mut NoopSink,
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 2);

    // 7. Black Slash with `ignore_armor = true` -> bypasses RenwangShield!
    let extra_black = ScenarioBuilder::new(2603)
        .seat_hand(Seat(0), &[(CardKind::Slash, Suit::Club).into()])
        .build()
        .state()
        .zones
        .hand(Seat(0))[0];
    runner
        .state_mut()
        .force_place_card_for_setup(extra_black, Zone::Hand(Seat(0)));
    runner.state_mut().pending = Default::default();
    let black_play = CardPlay::from_physical(extra_black);
    push_slash(
        runner.state_mut(),
        Seat(0),
        black_play,
        &[Seat(1)],
        false,
        true,
        1,
        &mut NoopSink,
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 1);
}

#[test]
fn t1_equip_04_vine_armor_immune_normal_slash_and_tricks_fire_plus_one_and_ignore_armor() {
    let mut runner = ScenarioBuilder::new(2604)
        .seat_hp(Seat(1), 10, 10)
        .seat_equip(Seat(0), CardKind::ZhugeCrossbow.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_hand(
            Seat(0),
            &[
                (CardKind::Slash, Suit::Heart).into(),
                (CardKind::Slash, Suit::Spade).into(),
                (CardKind::ThunderSlash, Suit::Spade).into(),
                (CardKind::FireSlash, Suit::Heart).into(),
                (CardKind::FireSlash, Suit::Diamond).into(),
                (CardKind::Slash, Suit::Diamond).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let red_normal = runner.state().zones.hand(Seat(0))[0];
    let black_normal = runner.state().zones.hand(Seat(0))[1];
    let thunder = runner.state().zones.hand(Seat(0))[2];
    let fire_a = runner.state().zones.hand(Seat(0))[3];
    let fire_b = runner.state().zones.hand(Seat(0))[4];
    let normal_ignore = runner.state().zones.hand(Seat(0))[5];

    // 1. armor_blocks_trick helper reports SavageAssault & ArcheryAttack blocked unless ignore_armor.
    assert_eq!(
        armor_blocks_trick(runner.state(), Seat(1), CardKind::SavageAssault, false),
        Some(SkillId::VineArmor)
    );
    assert_eq!(
        armor_blocks_trick(runner.state(), Seat(1), CardKind::ArcheryAttack, false),
        Some(SkillId::VineArmor)
    );
    assert_eq!(
        armor_blocks_trick(runner.state(), Seat(1), CardKind::Duel, false),
        None
    );
    assert_eq!(
        armor_blocks_trick(runner.state(), Seat(1), CardKind::SavageAssault, true),
        None
    );
    assert_eq!(
        armor_blocks_trick(runner.state(), Seat(1), CardKind::ArcheryAttack, true),
        None
    );

    // 2. Red & Black Normal Slashes -> nullified by VineArmor (no Jink prompt, no damage).
    for card in [red_normal, black_normal] {
        runner.take_events();
        runner.act(
            Seat(0),
            Action::UseCard {
                cards: vec![card],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
        let prompt = runner.expect_prompt(Seat(0));
        assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
        assert_eq!(runner.state().players[1].hp, 10);
        let events = runner.take_events();
        assert!(events.iter().any(|e| matches!(
            e,
            GameEvent::SkillTriggered {
                seat: Seat(1),
                skill_id: SkillId::VineArmor,
                ..
            }
        )));
    }

    // 3. Thunder Slash -> NOT blocked, deals 1 Thunder damage (no +1).
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![thunder],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 9);

    // 4. Fire Slash -> NOT blocked, deals 1 + 1 = 2 Fire damage!
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fire_a],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 7);
    let events = runner.take_events();
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(1),
            amount: 2,
            element: DamageElement::Fire,
            ..
        }
    )));

    // 5. Non-Slash Fire Damage (e.g. FireAttack) -> also gets +1 from VineArmor!
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Fire,
        false,
        None,
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);

    // 6. LoseHp completely ignores VineArmor (loses exactly 1 HP).
    runner.state_mut().pending = Default::default();
    push_lose_hp(runner.state_mut(), Seat(1), 1);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // 7. Normal Slash with `ignore_armor = true` -> NOT blocked, deals 1 Normal damage.
    runner.state_mut().pending = Default::default();
    push_slash(
        runner.state_mut(),
        Seat(0),
        CardPlay::from_physical(normal_ignore),
        &[Seat(1)],
        false,
        true,
        1,
        &mut NoopSink,
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);

    // 8. Fire Slash with `ignore_armor = true` -> NOT blocked AND does NOT get +1 (deals 1 Fire).
    runner.state_mut().pending = Default::default();
    push_slash(
        runner.state_mut(),
        Seat(0),
        CardPlay::from_physical(fire_b),
        &[Seat(1)],
        false,
        true,
        1,
        &mut NoopSink,
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 2);
}

#[test]
fn t1_equip_05_eight_diagram_judge_red_black_decline_retrial_ignore_armor_and_respond_seam() {
    // Sub-case A/B/C/E: Red -> virtual Jink; Black -> fallback physical Jink; Decline -> no judge; ignore_armor -> skipped.
    let mut runner = ScenarioBuilder::new(2605)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::ZhugeCrossbow.into())
        .seat_equip(Seat(1), CardKind::EightDiagram.into())
        .seat_hand(
            Seat(0),
            &[
                CardKind::Slash.into(),
                CardKind::Slash.into(),
                CardKind::Slash.into(),
                CardKind::Slash.into(),
                CardKind::Slash.into(),
            ],
        )
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .draw_pile_top(&[
            (CardKind::Peach, Suit::Heart).into(), // Judge 1: Red -> virtual Jink!
            (CardKind::Slash, Suit::Spade).into(), // Judge 2: Black -> fallback to hand Jink
            (CardKind::Slash, Suit::Club).into(),  // Judge 3: Black -> pass -> take damage
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash1 = runner.state().zones.hand(Seat(0))[0];
    let slash2 = runner.state().zones.hand(Seat(0))[1];
    let slash3 = runner.state().zones.hand(Seat(0))[2];
    let slash4 = runner.state().zones.hand(Seat(0))[3];
    let slash5 = runner.state().zones.hand(Seat(0))[4];
    let hand_jink = runner.state().zones.hand(Seat(1))[0];
    let judge1_card = runner.state().zones.draw_pile.as_slice()[0];
    let judge2_card = runner.state().zones.draw_pile.as_slice()[1];

    // A. Slash 1: trigger EightDiagram -> flips Heart -> virtual Jink (0 physical cards)!
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let trig = runner.expect_prompt(Seat(1));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::EightDiagram);
            assert_eq!(options[0].source, SkillSource::Equipment);
            assert_eq!(options[0].equip_slot, Some(EquipSlot::Armor));
        }
        other => panic!("expected ChooseTriggerSkill(EightDiagram), got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        })
        .unwrap();
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 5);
    assert_eq!(runner.state().zones.zone_of(hand_jink), Zone::Hand(Seat(1)));
    assert_eq!(runner.state().zones.zone_of(judge1_card), Zone::DiscardPile);
    let events = runner.take_events();
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::CardUsed {
            seat: Seat(1),
            kind: CardKind::Jink,
            cards,
            ..
        } if cards.is_empty()
    )));

    // B. Slash 2: trigger EightDiagram -> flips Spade (Black) -> prompts RespondCard(Jink) -> play physical Jink!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash2],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    let resp = runner.expect_prompt(Seat(1));
    assert!(matches!(
        resp.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            ..
        }
    ));
    runner
        .apply(Action::SubmitResponse {
            cards: vec![hand_jink],
            as_card: None,
            skill_id: None,
        })
        .unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);
    assert_eq!(runner.state().zones.zone_of(hand_jink), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(judge2_card), Zone::DiscardPile);

    // B2. Slash 3: trigger EightDiagram -> flips Club (Black) -> Pass -> takes 1 damage.
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash3],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // C. Slash 4: decline EightDiagram -> no judge card flipped, goes straight to RespondCard(Jink).
    let draw_before = runner.state().zones.draw_pile.len();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash4],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass); // decline EightDiagram
    let resp = runner.expect_prompt(Seat(1));
    assert!(matches!(resp.kind, PromptKind::RespondCard { .. }));
    assert_eq!(runner.state().zones.draw_pile.len(), draw_before);
    runner.apply(Action::Pass).unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);

    // E. Slash 5 with `ignore_armor = true`: EightDiagram is NOT offered at all!
    runner.state_mut().pending = Default::default();
    push_slash(
        runner.state_mut(),
        Seat(0),
        CardPlay::from_physical(slash5),
        &[Seat(1)],
        false,
        true,
        1,
        &mut NoopSink,
    );
    let resp = runner.expect_prompt(Seat(1));
    assert!(
        matches!(resp.kind, PromptKind::RespondCard { .. }),
        "ignore_armor must bypass EightDiagram completely, got {:?}",
        resp.kind
    );
    runner.apply(Action::Pass).unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 2);

    // Sub-case D: Retrial flips Black -> Red (succeeds) and Red -> Black (fails).
    let mut retrial_runner = ScenarioBuilder::new(2606)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::ZhugeCrossbow.into())
        .seat_equip(Seat(1), CardKind::EightDiagram.into())
        .seat_extra_skill(Seat(2), SkillId::HookOptionalRetrialDiscard)
        .seat_hand(Seat(0), &[CardKind::Slash.into(), CardKind::Slash.into()])
        .seat_hand(
            Seat(2),
            &[
                (CardKind::Jink, Suit::Diamond).into(),
                (CardKind::Slash, Suit::Club).into(),
            ],
        )
        .draw_pile_top(&[
            (CardKind::Slash, Suit::Spade).into(), // Initially Black -> retried to Diamond (Red)!
            (CardKind::Peach, Suit::Heart).into(), // Initially Red -> retried to Club (Black)!
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let rs1 = retrial_runner.state().zones.hand(Seat(0))[0];
    let rs2 = retrial_runner.state().zones.hand(Seat(0))[1];
    let red_retrial = retrial_runner.state().zones.hand(Seat(2))[0];
    let black_retrial = retrial_runner.state().zones.hand(Seat(2))[1];

    retrial_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![rs1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    retrial_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    retrial_runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::HookOptionalRetrialDiscard,
        },
    );
    retrial_runner.act(
        Seat(2),
        Action::ConfirmCards {
            cards: vec![red_retrial],
        },
    );
    let prompt = retrial_runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(retrial_runner.state().players[1].hp, 4);

    // Reverse retrial: Heart -> Club -> EightDiagram fails -> Seat 1 prompted for physical Jink!
    retrial_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![rs2],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    retrial_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    retrial_runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::HookOptionalRetrialDiscard,
        },
    );
    retrial_runner.act(
        Seat(2),
        Action::ConfirmCards {
            cards: vec![black_retrial],
        },
    );
    let resp = retrial_runner.expect_prompt(Seat(1));
    assert!(matches!(resp.kind, PromptKind::RespondCard { .. }));
    retrial_runner.apply(Action::Pass).unwrap();
    let _ = retrial_runner.expect_prompt(Seat(0));
    assert_eq!(retrial_runner.state().players[1].hp, 3);

    // Sub-case F & G: RespondKind::Respond seam (ArcheryAttack) + 2-Jink Slash (Wushuang).
    let mut multi_runner = ScenarioBuilder::new(2607)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(1), CardKind::EightDiagram.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .draw_pile_top(&[
            (CardKind::Peach, Suit::Heart).into(), // Respond seam: Red -> CardResponded
            (CardKind::Jink, Suit::Diamond).into(), // 2-Jink Slash #1: Red
            (CardKind::Peach, Suit::Heart).into(), // 2-Jink Slash #2: Red
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let _ = multi_runner.expect_prompt(Seat(0));
    multi_runner.state_mut().pending = Default::default();
    multi_runner.take_events();
    push_eight_diagram(multi_runner.state_mut(), Seat(1), RespondKind::Respond);
    multi_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    let _ = multi_runner.expect_prompt(Seat(0));
    assert_eq!(
        multi_runner.state().last_eight_diagram_succeeded,
        Some(true)
    );
    assert!(multi_runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::CardResponded {
            seat: Seat(1),
            kind: CardKind::Jink,
            cards,
        } if cards.is_empty()
    )));

    // 2-Jink Slash: EightDiagram triggers twice and dodges both!
    let wushuang_slash = multi_runner.state().zones.hand(Seat(0))[0];
    multi_runner.state_mut().pending = Default::default();
    push_slash(
        multi_runner.state_mut(),
        Seat(0),
        CardPlay::from_physical(wushuang_slash),
        &[Seat(1)],
        false,
        false,
        2,
        &mut NoopSink,
    );
    multi_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    multi_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    let prompt = multi_runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(multi_runner.state().players[1].hp, 4);
}

#[test]
fn t1_equip_06_silver_lion_clamps_damage_and_heals_on_any_equip_loss_except_full_hand_or_dead() {
    // Part A: Clamp >1 -> 1, ignore_armor bypass, LoseHp bypass, and replacement heal.
    let mut runner = ScenarioBuilder::new(2608)
        .seat_hp(Seat(0), 6, 6)
        .seat_equip(Seat(0), CardKind::SilverLion.into())
        .seat_hand(Seat(0), &[CardKind::VineArmor.into()])
        .start_at(Seat(0), Phase::Play)
        .build();

    let vine = runner.state().zones.hand(Seat(0))[0];
    let _ = runner.expect_prompt(Seat(0));

    // 1. Damage(3) -> clamped to 1 by SilverLion!
    runner.state_mut().pending = Default::default();
    runner.take_events();
    push_damage(
        runner.state_mut(),
        Some(Seat(1)),
        Seat(0),
        3,
        DamageElement::Thunder,
        false,
        None,
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 5);
    let events = runner.take_events();
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(0),
            skill_id: SkillId::SilverLion,
            timing: Timing::DamageTaken,
        }
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(0),
            amount: 1,
            ..
        }
    )));

    // 2. Damage(1) -> stays 1, SilverLion does not spuriously trigger.
    runner.state_mut().pending = Default::default();
    runner.take_events();
    push_damage(
        runner.state_mut(),
        Some(Seat(1)),
        Seat(0),
        1,
        DamageElement::Normal,
        false,
        None,
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 4);
    assert!(!runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            skill_id: SkillId::SilverLion,
            ..
        }
    )));

    // 3. Damage(2) with ignore_armor = true -> takes full 2 damage!
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(1)),
        Seat(0),
        2,
        DamageElement::Normal,
        true,
        None,
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 2);

    // 4. LoseHp(1) and LoseHp(2) ignore SilverLion completely.
    runner.state_mut().players[0].hp = 4;
    runner.state_mut().pending = Default::default();
    push_lose_hp(runner.state_mut(), Seat(0), 2);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 2);

    // 5a. Replacing SilverLion with VineArmor while injured (2/6) -> recovers 1 HP (3/6)!
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![vine],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 3);
    assert!(runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::HpRecovered {
            seat: Seat(0),
            amount: 1,
        }
    )));

    // Part B: Dismantlement & Snatch removal heal; full HP does NOT overheal.
    let mut remove_runner = ScenarioBuilder::new(2609)
        .seat_hp(Seat(1), 2, 4)
        .seat_equip(Seat(1), CardKind::SilverLion.into())
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = remove_runner.expect_prompt(Seat(0));
    let lion_id = remove_runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();

    // 5b. Snatch (EquipmentZone -> Hand(Seat 0)) heals Seat 1 from 2 -> 3.
    remove_runner.state_mut().pending = Default::default();
    push_choose_zone_card(
        remove_runner.state_mut(),
        ChooseZoneRequest {
            allow_equip: true,
            ..ChooseZoneRequest::new(Seat(0), Seat(1), Zone::Hand(Seat(0)), MoveReason::Obtain)
        },
    );
    remove_runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );
    let _ = remove_runner.expect_prompt(Seat(0));
    assert_eq!(remove_runner.state().players[1].hp, 3);
    assert_eq!(
        remove_runner.state().zones.zone_of(lion_id),
        Zone::Hand(Seat(0))
    );

    // 5c. Re-equip on Seat 1 and Dismantle (EquipmentZone -> DiscardPile): heals 3 -> 4 (full).
    remove_runner
        .state_mut()
        .force_place_card_for_setup(lion_id, Zone::EquipmentZone(Seat(1), EquipSlot::Armor));
    remove_runner.state_mut().pending = Default::default();
    push_choose_zone_card(
        remove_runner.state_mut(),
        ChooseZoneRequest {
            allow_equip: true,
            ..ChooseZoneRequest::new(Seat(0), Seat(1), Zone::DiscardPile, MoveReason::Discard)
        },
    );
    remove_runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );
    let _ = remove_runner.expect_prompt(Seat(0));
    assert_eq!(remove_runner.state().players[1].hp, 4);

    // 6. Losing SilverLion at full HP (4/4): stays 4/4, emits no HpRecovered.
    remove_runner
        .state_mut()
        .force_place_card_for_setup(lion_id, Zone::EquipmentZone(Seat(1), EquipSlot::Armor));
    remove_runner.state_mut().pending = Default::default();
    remove_runner.take_events();
    push_choose_zone_card(
        remove_runner.state_mut(),
        ChooseZoneRequest {
            allow_equip: true,
            ..ChooseZoneRequest::new(Seat(0), Seat(1), Zone::DiscardPile, MoveReason::Discard)
        },
    );
    remove_runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );
    let _ = remove_runner.expect_prompt(Seat(0));
    assert_eq!(remove_runner.state().players[1].hp, 4);
    assert!(
        !remove_runner
            .take_events()
            .iter()
            .any(|e| matches!(e, GameEvent::HpRecovered { .. }))
    );

    // Part C: Discarding SilverLion from Hand does NOT heal.
    let mut hand_discard = ScenarioBuilder::new(2610)
        .seat_hp(Seat(0), 1, 4)
        .seat_hand(
            Seat(0),
            &[CardKind::SilverLion.into(), CardKind::Slash.into()],
        )
        .start_at(Seat(0), Phase::Discard)
        .build();
    let hand_lion = hand_discard.state().zones.hand(Seat(0))[0];
    hand_discard.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![hand_lion],
        },
    );
    let _ = hand_discard.step();
    assert_eq!(hand_discard.state().players[0].hp, 1);

    // Part D: Dead seat losing SilverLion during DeathDiscard does NOT heal/revive;
    // AND wounded Lord killing Loyalist loses SilverLion during penalty discard and DOES heal +1!
    let mut death_runner = ScenarioBuilder::new(2611)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_hp(Seat(0), 2, 5)
        .seat_hp(Seat(1), 1, 4)
        .seat_equip(Seat(0), CardKind::SilverLion.into())
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = death_runner.expect_prompt(Seat(0));
    death_runner.state_mut().pending = Default::default();
    push_damage(
        death_runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Normal,
        false,
        None,
    );
    death_runner.all_pass_current_window(); // All seats pass Dying rescue -> Seat 1 dies
    let _ = death_runner.expect_prompt(Seat(0));
    assert!(!death_runner.state().players[1].alive);
    assert_eq!(
        death_runner.state().zones.equip(Seat(0), EquipSlot::Armor),
        None
    );
    // Wounded Lord lost SilverLion in penalty discard -> recovered 1 HP (2 -> 3)!
    assert_eq!(death_runner.state().players[0].hp, 3);

    // Dead seat wearing SilverLion dies -> DeathDiscard removes it, seat stays dead with hp == 0.
    let mut dead_lion = ScenarioBuilder::new(2612)
        .seat_role(Seat(1), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .seat_equip(Seat(1), CardKind::SilverLion.into())
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = dead_lion.expect_prompt(Seat(0));
    dead_lion.state_mut().pending = Default::default();
    push_damage(
        dead_lion.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Normal,
        false,
        None,
    );
    dead_lion.all_pass_current_window();
    let _ = dead_lion.expect_prompt(Seat(0));
    assert!(!dead_lion.state().players[1].alive);
    assert_eq!(dead_lion.state().players[1].hp, 0);
    assert_eq!(
        dead_lion.state().zones.equip(Seat(1), EquipSlot::Armor),
        None
    );
}

#[test]
fn t1_equip_07_damage_modification_priority_pipeline_prevention_linear_clamp_and_ignore_armor() {
    // 1. Alcohol (+1) + FireSlash (1) + VineArmor (+1) = 3 Fire damage!
    // And with HookDamageModifyPlusOne (+1) = 4 Fire damage!
    let mut vine_runner = ScenarioBuilder::new(2613)
        .seat_hp(Seat(1), 10, 10)
        .seat_equip(Seat(0), CardKind::ZhugeCrossbow.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_hand(
            Seat(0),
            &[
                CardKind::Alcohol.into(),
                CardKind::FireSlash.into(),
                CardKind::FireSlash.into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alcohol = vine_runner.state().zones.hand(Seat(0))[0];
    let fire1 = vine_runner.state().zones.hand(Seat(0))[1];
    let fire2 = vine_runner.state().zones.hand(Seat(0))[2];

    vine_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![alcohol],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    vine_runner.take_events();
    vine_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fire1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    vine_runner.act(Seat(1), Action::Pass);
    let _ = vine_runner.expect_prompt(Seat(0));
    assert_eq!(vine_runner.state().players[1].hp, 7); // 10 - 3 = 7
    assert!(vine_runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(1),
            amount: 3,
            element: DamageElement::Fire,
            ..
        }
    )));

    // Now test Alcohol + FireSlash with `ignore_armor = true` vs VineArmor -> 2 (no +1 from VineArmor).
    vine_runner.state_mut().players[0].drunk = true;
    vine_runner.state_mut().pending = Default::default();
    push_slash(
        vine_runner.state_mut(),
        Seat(0),
        CardPlay::from_physical(fire2),
        &[Seat(1)],
        false,
        true,
        1,
        &mut NoopSink,
    );
    vine_runner.act(Seat(1), Action::Pass);
    let _ = vine_runner.expect_prompt(Seat(0));
    assert_eq!(vine_runner.state().players[1].hp, 5); // 7 - 2 = 5

    // 2. Strict priority ordering:
    // Alcohol (+1) + FireSlash (1) + HookDamageModifyPlusOne (+1) + VineArmor (+1) = 4 in DamageModify,
    // THEN SilverLion clamps >1 -> 1 in DamageTaken strictly AFTER all linear additions!
    let mut clamp_runner = ScenarioBuilder::new(2614)
        .seat_hp(Seat(1), 10, 10)
        .seat_equip(Seat(0), CardKind::ZhugeCrossbow.into())
        .seat_equip(Seat(1), CardKind::SilverLion.into())
        .seat_extra_skill(Seat(1), SkillId::HookDamageModifyPlusOne)
        .seat_extra_skill(Seat(1), SkillId::VineArmor)
        .seat_hand(
            Seat(0),
            &[
                CardKind::Alcohol.into(),
                CardKind::FireSlash.into(),
                CardKind::FireSlash.into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc2 = clamp_runner.state().zones.hand(Seat(0))[0];
    let f1 = clamp_runner.state().zones.hand(Seat(0))[1];
    let f2 = clamp_runner.state().zones.hand(Seat(0))[2];

    clamp_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![alc2],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    clamp_runner.take_events();
    clamp_runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![f1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    clamp_runner.act(Seat(1), Action::Pass);
    let _ = clamp_runner.expect_prompt(Seat(0));
    assert_eq!(clamp_runner.state().players[1].hp, 9); // Clamped to 1!

    // Verify exact pipeline event ordering: General(+1) -> Equipment VineArmor(+1) -> SilverLion(clamp) -> DamageDealt(1)
    let events = clamp_runner.take_events();
    let idx_gen_plus = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    skill_id: SkillId::HookDamageModifyPlusOne,
                    timing: Timing::DamageModify,
                    ..
                }
            )
        })
        .expect("HookDamageModifyPlusOne should trigger");
    let idx_vine = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    skill_id: SkillId::VineArmor,
                    timing: Timing::DamageModify,
                    ..
                }
            )
        })
        .expect("VineArmor should trigger in DamageModify");
    let idx_lion = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    skill_id: SkillId::SilverLion,
                    timing: Timing::DamageTaken,
                    ..
                }
            )
        })
        .expect("SilverLion should trigger in DamageTaken");
    let idx_dealt = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    target: Seat(1),
                    amount: 1,
                    element: DamageElement::Fire,
                    ..
                }
            )
        })
        .expect("final DamageDealt should be 1");
    assert!(idx_gen_plus < idx_vine);
    assert!(idx_vine < idx_lion);
    assert!(idx_lion < idx_dealt);

    // 3. Same setup with `ignore_armor = true`:
    // VineArmor (+1) suppressed AND SilverLion clamp suppressed, while Alcohol (+1) + General (+1) still apply -> 3 Fire damage!
    clamp_runner.state_mut().players[0].drunk = true;
    clamp_runner.state_mut().pending = Default::default();
    push_slash(
        clamp_runner.state_mut(),
        Seat(0),
        CardPlay::from_physical(f2),
        &[Seat(1)],
        false,
        true,
        1,
        &mut NoopSink,
    );
    clamp_runner.act(Seat(1), Action::Pass);
    let _ = clamp_runner.expect_prompt(Seat(0));
    assert_eq!(clamp_runner.state().players[1].hp, 6); // 9 - 3 = 6!

    // 4. LoseHp(3) bypasses both VineArmor and SilverLion completely!
    clamp_runner.state_mut().pending = Default::default();
    push_lose_hp(clamp_runner.state_mut(), Seat(1), 3);
    let _ = clamp_runner.expect_prompt(Seat(0));
    assert_eq!(clamp_runner.state().players[1].hp, 3); // 6 - 3 = 3!

    // 5. BeforeDamage prevention stops BEFORE DamageModify and DamageTaken:
    // 0 damage, neither VineArmor nor SilverLion triggers!
    let mut prevent_runner = ScenarioBuilder::new(2615)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(1), CardKind::SilverLion.into())
        .seat_extra_skill(Seat(1), SkillId::HookBeforeDamagePrevent)
        .seat_extra_skill(Seat(1), SkillId::VineArmor)
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = prevent_runner.expect_prompt(Seat(0));
    prevent_runner.state_mut().pending = Default::default();
    prevent_runner.take_events();
    push_damage(
        prevent_runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        3,
        DamageElement::Fire,
        false,
        None,
    );
    let _ = prevent_runner.expect_prompt(Seat(0));
    assert_eq!(prevent_runner.state().players[1].hp, 5);
    let events = prevent_runner.take_events();
    assert!(!events.iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            skill_id: SkillId::VineArmor | SkillId::SilverLion,
            ..
        }
    )));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );
}

#[test]
fn t1_equip_08_skills_sealed_preserves_equipment_armors_and_state_hash_tracks_eight_diagram() {
    // Sealed non-locked General skills MUST NOT disable Equipment skills (including non-locked EightDiagram).
    let mut runner = ScenarioBuilder::new(2616)
        .seat_hp(Seat(1), 5, 5)
        .seat_skills_sealed(Seat(1))
        .seat_equip(Seat(1), CardKind::EightDiagram.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .draw_pile_top(&[(CardKind::Peach, Suit::Heart).into()])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = runner.state().zones.hand(Seat(0))[0];
    let hash_before = runner.state().state_hash();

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
    let trig = runner.expect_prompt(Seat(1));
    assert!(matches!(trig.kind, PromptKind::ChooseTriggerSkill { .. }));
    let hash_during_eight_diagram = runner.state().state_hash();
    assert_ne!(hash_before, hash_during_eight_diagram);

    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        })
        .unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);
    assert_eq!(runner.state().last_eight_diagram_succeeded, Some(true));

    // Mutating last_eight_diagram_succeeded changes state_hash() deterministically.
    let mut mutated = *runner.state();
    mutated.last_eight_diagram_succeeded = Some(false);
    assert_ne!(runner.state().state_hash(), mutated.state_hash());
}
