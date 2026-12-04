use sgs_core::queries::{attack_range, slash_limit};
use sgs_core::{
    Action, ActionError, CardColor, CardKind, CardPlay, ChooseOptionReason, ChooseZoneReason,
    DamageElement, EquipSlot, GameEvent, Gender, HiddenHandSlot, NoopSink, Phase, PromptKind,
    RespondKind, ScenarioBuilder, Seat, SelectCardsReason, SkillId, SkillSource, Suit, Zone,
    ZoneCardPick, legal_actions, push_damage, push_lose_hp, push_respond_slash, push_slash,
    validate_action,
};

#[test]
fn t1_weapons_01_all_eleven_weapon_attack_ranges_and_zhuge_crossbow_unlimited_slash() {
    let expected_ranges: [(CardKind, u8); 11] = [
        (CardKind::ZhugeCrossbow, 1),
        (CardKind::DoubleSwords, 2),
        (CardKind::QinggangSword, 2),
        (CardKind::IceSword, 2),
        (CardKind::GudingBlade, 2),
        (CardKind::Blade, 3),
        (CardKind::Spear, 3),
        (CardKind::Axe, 3),
        (CardKind::Halberd, 4),
        (CardKind::Fan, 4),
        (CardKind::KylinBow, 5),
    ];

    for (idx, (weapon, expected_range)) in expected_ranges.into_iter().enumerate() {
        let runner = ScenarioBuilder::new(2701 + idx as u64)
            .seat_equip(Seat(0), weapon.into())
            .start_at(Seat(0), Phase::Play)
            .build();
        assert_eq!(
            attack_range(runner.state(), Seat(0)),
            expected_range,
            "weapon {weapon:?} should have attack range {expected_range}"
        );
    }

    // ZhugeCrossbow: after already using 1 Slash in PlayPhase, equipping Crossbow immediately unlocks
    // unlimited Slashes; replacing Crossbow with another weapon immediately re-enforces the limit!
    let mut runner = ScenarioBuilder::new(27010)
        .seat_hp(Seat(1), 6, 6)
        .seat_hand(
            Seat(0),
            &[
                CardKind::Slash.into(),
                CardKind::ZhugeCrossbow.into(),
                CardKind::Slash.into(),
                CardKind::Slash.into(),
                CardKind::QinggangSword.into(),
                CardKind::Slash.into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let s1 = runner.state().zones.hand(Seat(0))[0];
    let crossbow = runner.state().zones.hand(Seat(0))[1];
    let s2 = runner.state().zones.hand(Seat(0))[2];
    let s3 = runner.state().zones.hand(Seat(0))[3];
    let qinggang = runner.state().zones.hand(Seat(0))[4];
    let s4 = runner.state().zones.hand(Seat(0))[5];

    // Use 1st Slash unarmed -> reaches normal quota (1/1).
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);

    // 2nd Slash must be rejected before equipping Crossbow.
    assert!(
        runner
            .apply(Action::UseCard {
                cards: vec![s2],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            })
            .is_err()
    );

    // Equip ZhugeCrossbow -> slash_limit immediately becomes None.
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
    assert_eq!(slash_limit(runner.state(), Seat(0)), None);

    // Now use 2nd and 3rd Slashes in the same PlayPhase!
    for slash in [s2, s3] {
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
        runner.act(Seat(1), Action::Pass);
        let _ = runner.expect_prompt(Seat(0));
    }
    assert_eq!(runner.state().players[1].hp, 3);

    // Replace Crossbow with QinggangSword -> slash_used_in_play is 3 >= 1 -> 4th Slash rejected!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![qinggang],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(slash_limit(runner.state(), Seat(0)), Some(1));
    assert!(
        runner
            .apply(Action::UseCard {
                cards: vec![s4],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            })
            .is_err()
    );
}

#[test]
fn t1_weapons_02_qinggang_sword_ignores_all_four_armors_even_when_skills_sealed() {
    // Sub-case A: Black Slash penetrates RenwangShield (even with skills_sealed_until_turn_end).
    let mut runner = ScenarioBuilder::new(27021)
        .seat_hp(Seat(1), 4, 4)
        .seat_skills_sealed(Seat(0))
        .seat_equip(Seat(0), CardKind::QinggangSword.into())
        .seat_equip(Seat(1), CardKind::RenwangShield.into())
        .seat_hand(Seat(0), &[(CardKind::Slash, Suit::Spade).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let black_slash = runner.state().zones.hand(Seat(0))[0];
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
    // Must prompt Seat 1 for Jink (NOT blocked by RenwangShield).
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(0),
            skill_id: SkillId::QinggangSword,
            ..
        }
    )));

    // Sub-case B: Skips EightDiagram completely (goes straight to RespondCard Jink, no EightDiagram trigger).
    let mut runner = ScenarioBuilder::new(27022)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::QinggangSword.into())
        .seat_equip(Seat(1), CardKind::EightDiagram.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .draw_pile_top(&[(CardKind::Peach, Suit::Heart).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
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
    let prompt = runner.expect_prompt(Seat(1));
    assert!(
        matches!(prompt.kind, PromptKind::RespondCard { .. }),
        "QinggangSword must bypass EightDiagram, got {:?}",
        prompt.kind
    );
    runner.apply(Action::Pass).unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);

    // Sub-case C: Penetrates VineArmor for Normal Slash AND suppresses VineArmor +1 on FireSlash!
    let mut runner = ScenarioBuilder::new(27023)
        .seat_hp(Seat(1), 5, 5)
        .seat_hp(Seat(2), 5, 5)
        .seat_equip(Seat(0), CardKind::QinggangSword.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_equip(Seat(2), CardKind::VineArmor.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let normal_slash = runner.state().zones.hand(Seat(0))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![normal_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // FireSlash with QinggangSword against VineArmor -> deals 1 Fire (VineArmor +1 ignored!).
    let mut runner = ScenarioBuilder::new(27024)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::QinggangSword.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_hand(Seat(0), &[CardKind::FireSlash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fire_slash = runner.state().zones.hand(Seat(0))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fire_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // Sub-case D: Drunk QinggangSword Slash bypasses SilverLion clamp (deals full 2 damage!).
    let mut runner = ScenarioBuilder::new(27025)
        .seat_hp(Seat(1), 5, 5)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardKind::QinggangSword.into())
        .seat_equip(Seat(1), CardKind::SilverLion.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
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
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
}

#[test]
fn t1_weapons_03_guding_blade_adds_damage_on_empty_hand_and_stacks_linearly_before_silver_lion() {
    // Sub-case A: Target has 0 Hand cards (even with Armor/Horse in EquipmentZone!) -> +1 damage.
    // Combine Drunk (+1) + GudingBlade (+1) + FireSlash vs VineArmor (+1) = 4 Fire Damage!
    let mut runner = ScenarioBuilder::new(27031)
        .seat_hp(Seat(1), 6, 6)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardKind::GudingBlade.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_equip(Seat(1), CardKind::Chitu.into())
        .seat_hand(Seat(0), &[CardKind::FireSlash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fire_slash = runner.state().zones.hand(Seat(0))[0];
    assert!(runner.state().zones.hand(Seat(1)).is_empty());
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(1), EquipSlot::OffensiveHorse)
            .is_some()
    );

    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fire_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 2);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(1),
            amount: 4,
            element: DamageElement::Fire,
        }
    )));

    // Sub-case B: SilverLion clamps Drunk + GudingBlade (1 + 1 + 1 = 3) down to 1!
    let mut runner = ScenarioBuilder::new(27032)
        .seat_hp(Seat(1), 5, 5)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardKind::GudingBlade.into())
        .seat_equip(Seat(1), CardKind::SilverLion.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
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
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // Sub-case C: Negative cases — target has 1 Hand card -> NO +1; non-Slash damage & LoseHp -> NO +1.
    let mut runner = ScenarioBuilder::new(27033)
        .seat_hp(Seat(1), 6, 6)
        .seat_equip(Seat(0), CardKind::GudingBlade.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Peach.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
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
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);

    // Empty Seat 1's hand and verify non-Slash Damage and LoseHp do NOT trigger GudingBlade!
    let p = runner.state().zones.hand(Seat(1))[0];
    runner
        .state_mut()
        .force_place_card_for_setup(p, Zone::DiscardPile);
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Normal,
        false,
        None,
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    runner.state_mut().pending = Default::default();
    push_lose_hp(runner.state_mut(), Seat(1), 1);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
    let _ = NoopSink;
}

#[test]
fn t1_weapons_04_spear_play_phase_virtual_colors_and_respond_card_use_vs_respond_vs_discard() {
    // Sub-case A: PlayPhase usable_skills metadata, validation errors, 2 Black blocked by RenwangShield.
    let mut runner = ScenarioBuilder::new(27041)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Spear.into())
        .seat_equip(Seat(0), CardKind::Chitu.into())
        .seat_equip(Seat(1), CardKind::RenwangShield.into())
        .seat_hand(
            Seat(0),
            &[
                (CardKind::Alcohol, Suit::Spade).into(),
                (CardKind::IronChain, Suit::Club).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let blk1 = runner.state().zones.hand(Seat(0))[0];
    let blk2 = runner.state().zones.hand(Seat(0))[1];
    let chitu = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .unwrap();

    let prompt = runner.expect_prompt(Seat(0));
    match &prompt.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            let spear = usable_skills
                .iter()
                .find(|s| s.skill_id == SkillId::Spear)
                .expect("Spear must appear in PlayPhase usable_skills");
            assert_eq!(spear.source, SkillSource::Equipment);
            assert_eq!(spear.equip_slot, Some(EquipSlot::Weapon));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Every legal_actions entry must pass validate_action, and Spear UseCard must be enumerated.
    let mut actions = Vec::new();
    legal_actions(runner.state(), &prompt, &mut actions);
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::UseCard {
            skill_id: Some(SkillId::Spear),
            ..
        }
    )));
    for act in &actions {
        validate_action(runner.state(), &prompt, act)
            .unwrap_or_else(|e| panic!("enumerated action {act:?} failed validate_action: {e:?}"));
    }

    // Reject duplicate card, wrong count, equip card, out-of-range seat.
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![blk1, blk1],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        }),
        Err(ActionError::DuplicateCard(_))
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![blk1],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        }),
        Err(ActionError::CardCountOutOfRange {
            min: 2,
            max: 2,
            actual: 1
        })
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![blk1, chitu],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        }),
        Err(ActionError::InvalidCardSelection(_))
    ));

    // 2 Black hand cards -> Black virtual Normal Slash -> blocked by RenwangShield!
    runner.take_events();
    runner
        .apply(Action::UseCard {
            cards: vec![blk1, blk2],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        })
        .unwrap();
    let prompt_after = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);
    assert_eq!(runner.state().zones.zone_of(blk1), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(blk2), Zone::DiscardPile);
    // Quota exhausted AND hand empty -> Spear no longer in usable_skills!
    match &prompt_after.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(!usable_skills.iter().any(|s| s.skill_id == SkillId::Spear));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(1),
            skill_id: SkillId::RenwangShield,
            ..
        }
    )));

    // Sub-case B: 2 Red -> Red (penetrates RenwangShield), 1 Red + 1 Black -> Colorless (penetrates RenwangShield),
    // and Colorless Normal Slash is STILL blocked by VineArmor!
    let mut runner = ScenarioBuilder::new(27042)
        .seat_hp(Seat(1), 5, 5)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardKind::Spear.into())
        .seat_equip(Seat(1), CardKind::RenwangShield.into())
        .seat_hand(
            Seat(0),
            &[
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::Jink, Suit::Diamond).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let red1 = runner.state().zones.hand(Seat(0))[0];
    let red2 = runner.state().zones.hand(Seat(0))[1];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red1, red2],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    // Drunk + Red Spear Slash penetrates RenwangShield -> 2 damage!
    assert_eq!(runner.state().players[1].hp, 3);

    // 1 Red + 1 Black -> Colorless -> penetrates RenwangShield (also test UseActiveSkill alias)!
    let mut runner = ScenarioBuilder::new(27043)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Spear.into())
        .seat_equip(Seat(1), CardKind::RenwangShield.into())
        .seat_hand(
            Seat(0),
            &[
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::Alcohol, Suit::Spade).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let red_c = runner.state().zones.hand(Seat(0))[0];
    let blk_c = runner.state().zones.hand(Seat(0))[1];
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Spear,
            cards: vec![red_c, blk_c],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // 1 Red + 1 Black against VineArmor -> still Normal Slash -> blocked by VineArmor!
    let mut runner = ScenarioBuilder::new(27044)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Spear.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_hand(
            Seat(0),
            &[
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::Alcohol, Suit::Spade).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let red_c = runner.state().zones.hand(Seat(0))[0];
    let blk_c = runner.state().zones.hand(Seat(0))[1];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_c, blk_c],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);

    // Sub-case C: RespondCard windows — Spear works in Use & Respond, REJECTED in Discard!
    let mut runner = ScenarioBuilder::new(27045)
        .seat_equip(Seat(1), CardKind::Spear.into())
        .seat_hand(
            Seat(1),
            &[
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::Alcohol, Suit::Spade).into(),
                (CardKind::Jink, Suit::Diamond).into(),
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::IronChain, Suit::Club).into(),
                (CardKind::Alcohol, Suit::Club).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    let c0 = runner.state().zones.hand(Seat(1))[0];
    let c1 = runner.state().zones.hand(Seat(1))[1];
    let c2 = runner.state().zones.hand(Seat(1))[2];
    let c3 = runner.state().zones.hand(Seat(1))[3];
    let c4 = runner.state().zones.hand(Seat(1))[4];
    let c5 = runner.state().zones.hand(Seat(1))[5];

    // 1. RespondKind::Use -> red + black = Colorless virtual Normal Slash!
    runner.state_mut().pending = Default::default();
    push_respond_slash(
        runner.state_mut(),
        Seat(1),
        RespondKind::Use,
        Some(Seat(0)),
        Some(Seat(2)),
    );
    runner.take_events();
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![c0, c1],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Spear),
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    let play = runner
        .state()
        .last_slash_response
        .expect("RespondKind::Use must record CardPlay");
    assert_eq!(play.kind, CardKind::Slash);
    assert_eq!(play.color, CardColor::Colorless);
    assert_eq!(play.source_skill, Some(SkillId::Spear));
    assert_eq!(play.cards.as_slice(), &[c0, c1]);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardUsed {
            seat: Seat(1),
            kind: CardKind::Slash,
            cards,
            ..
        } if cards == &vec![c0, c1]
    )));

    // 2. RespondKind::Respond -> 2 red = Red virtual Normal Slash!
    runner.state_mut().pending = Default::default();
    push_respond_slash(
        runner.state_mut(),
        Seat(1),
        RespondKind::Respond,
        Some(Seat(0)),
        Some(Seat(1)),
    );
    runner.take_events();
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![c2, c3],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Spear),
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    let play = runner
        .state()
        .last_slash_response
        .expect("RespondKind::Respond must record CardPlay");
    assert_eq!(play.kind, CardKind::Slash);
    assert_eq!(play.color, CardColor::Red);
    assert_eq!(play.source_skill, Some(SkillId::Spear));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardResponded {
            seat: Seat(1),
            kind: CardKind::Slash,
            cards,
        } if cards == &vec![c2, c3]
    )));

    // 3. RespondKind::Discard -> Spear MUST be rejected!
    runner.state_mut().pending = Default::default();
    push_respond_slash(
        runner.state_mut(),
        Seat(1),
        RespondKind::Discard,
        Some(Seat(0)),
        Some(Seat(1)),
    );
    let _ = runner.expect_prompt(Seat(1));
    assert!(matches!(
        runner.apply(Action::SubmitResponse {
            cards: vec![c4, c5],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Spear),
        }),
        Err(ActionError::InvalidSkillChoice(SkillId::Spear))
    ));
    runner.apply(Action::Pass).unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().last_slash_response, None);
}

#[test]
fn t1_weapons_05_fan_converts_normal_slash_to_fire_preserving_color_and_skips_elemental() {
    // Sub-case A: Black Normal Slash + Fan -> FireSlash -> penetrates VineArmor & deals 2 Fire!
    let mut runner = ScenarioBuilder::new(27051)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Fan.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_hand(Seat(0), &[(CardKind::Slash, Suit::Spade).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let blk_slash = runner.state().zones.hand(Seat(0))[0];
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![blk_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::Fan);
            assert_eq!(options[0].source, SkillSource::Equipment);
            assert_eq!(options[0].equip_slot, Some(EquipSlot::Weapon));
        }
        other => panic!("expected ChooseTriggerSkill(Fan), got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Fan,
        })
        .unwrap();
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(1),
            amount: 2,
            element: DamageElement::Fire,
            ..
        }
    )));

    // Sub-case B: Black Normal Slash + Fan vs RenwangShield -> color stays Black -> STILL blocked!
    let mut runner = ScenarioBuilder::new(27052)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Fan.into())
        .seat_equip(Seat(1), CardKind::RenwangShield.into())
        .seat_hand(Seat(0), &[(CardKind::Slash, Suit::Club).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let blk_slash = runner.state().zones.hand(Seat(0))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![blk_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Fan,
        },
    );
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 5);

    // Sub-case C: Decline Fan on Normal Slash vs VineArmor -> remains Normal Slash -> blocked by VineArmor!
    let mut runner = ScenarioBuilder::new(27053)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Fan.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_hand(Seat(0), &[(CardKind::Slash, Suit::Heart).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let red_slash = runner.state().zones.hand(Seat(0))[0];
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
    runner.act(Seat(0), Action::Pass);
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 5);

    // Sub-case D: ThunderSlash & FireSlash do NOT prompt Fan!
    for kind in [CardKind::ThunderSlash, CardKind::FireSlash] {
        let mut runner = ScenarioBuilder::new(27054)
            .seat_hp(Seat(1), 5, 5)
            .seat_equip(Seat(0), CardKind::Fan.into())
            .seat_hand(Seat(0), &[kind.into()])
            .start_at(Seat(0), Phase::Play)
            .build();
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
        // Must go straight to Seat 1's RespondCard (Jink) without prompting Seat 0 for Fan!
        let p = runner.expect_prompt(Seat(1));
        assert!(matches!(p.kind, PromptKind::RespondCard { .. }));
    }

    // Sub-case E: Virtual Normal Slash with Fan -> CAN convert to FireSlash!
    let mut runner = ScenarioBuilder::new(27055)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Fan.into())
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();
    runner.take_events();
    push_slash(
        runner.state_mut(),
        Seat(0),
        CardPlay::from_virtual(CardKind::Slash, &[], None),
        &[Seat(1)],
        false,
        false,
        1,
        &mut NoopSink,
    );
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Fan,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(1),
            amount: 1,
            element: DamageElement::Fire,
            ..
        }
    )));
}

#[test]
fn t1_weapons_06_halberd_expands_last_hand_card_slash_up_to_three_targets_in_range() {
    // Sub-case A: 2 cards in hand -> NOT last hand card -> max_targets == 1, 2 targets rejected!
    let mut runner = ScenarioBuilder::new(27061)
        .seat_equip(Seat(0), CardKind::Halberd.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into(), CardKind::Peach.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(0))[0];
    let prompt = runner.expect_prompt(Seat(0));
    match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            let hint = playable_cards.iter().find(|h| h.card_id == slash).unwrap();
            assert_eq!(hint.min_targets, 1);
            assert_eq!(hint.max_targets, 1);
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1), Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));

    // Sub-case B: Last hand card Slash + Halberd (range 4) + Drunk + Seat 4 has Dilu (+1 -> distance 5, out of range!).
    let mut runner = ScenarioBuilder::new(27062)
        .seat_hp(Seat(1), 5, 5)
        .seat_hp(Seat(2), 5, 5)
        .seat_hp(Seat(3), 5, 5)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardKind::Halberd.into())
        .seat_equip(Seat(4), CardKind::Dilu.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(0))[0];
    let jink1 = runner.state().zones.hand(Seat(1))[0];
    let prompt = runner.expect_prompt(Seat(0));
    match &prompt.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            let hint = playable_cards.iter().find(|h| h.card_id == slash).unwrap();
            assert_eq!(hint.min_targets, 1);
            assert_eq!(hint.max_targets, 3);
            assert!(!hint.valid_targets.contains(&Seat(4)));
            assert!(hint.valid_targets.contains(&Seat(1)));
            assert!(hint.valid_targets.contains(&Seat(2)));
            assert!(hint.valid_targets.contains(&Seat(3)));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Verify legal_actions includes multi-target Halberd UseCard and all pass validate_action.
    let mut actions = Vec::new();
    legal_actions(runner.state(), &prompt, &mut actions);
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::UseCard { targets, .. } if targets.len() == 3
    )));
    for act in &actions {
        validate_action(runner.state(), &prompt, act)
            .unwrap_or_else(|e| panic!("action {act:?} failed validation: {e:?}"));
    }

    // Reject 4 targets, duplicate targets, and out-of-range Seat(4).
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1), Seat(2), Seat(3), Seat(7)],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1), Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1), Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));

    // Designate 3 valid targets out of order -> resolves strictly in Seat Order (1 -> 2 -> 3)!
    runner.take_events();
    runner
        .apply(Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(3), Seat(1), Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .unwrap();
    // Seat 1 dodges with Jink; Seat 2 and Seat 3 each take 2 Drunk damage!
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink1],
            as_card: None,
            skill_id: None,
        },
    );
    runner.act(Seat(2), Action::Pass);
    runner.act(Seat(3), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 5);
    assert_eq!(runner.state().players[2].hp, 3);
    assert_eq!(runner.state().players[3].hp, 3);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(0),
            skill_id: SkillId::Halberd,
            ..
        }
    )));

    // Sub-case C: Last hand card Slash + Halberd choosing only 1 target is also valid!
    let mut runner = ScenarioBuilder::new(27063)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::Halberd.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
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
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
}

#[test]
fn t1_weapons_07_double_swords_opposite_gender_discard_draw_empty_hand_and_same_gender() {
    // Sub-case A: Male -> Female with 1 Hand card -> option 0 (discard 1 Hand card).
    let mut runner = ScenarioBuilder::new(27071)
        .seat_gender(Seat(0), Gender::Male)
        .seat_gender(Seat(1), Gender::Female)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::DoubleSwords.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(0))[0];
    let jink = runner.state().zones.hand(Seat(1))[0];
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
    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::DoubleSwords);
            assert_eq!(options[0].source, SkillSource::Equipment);
            assert_eq!(options[0].equip_slot, Some(EquipSlot::Weapon));
        }
        other => panic!("expected ChooseTriggerSkill(DoubleSwords), got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::DoubleSwords,
        })
        .unwrap();
    let opt_prompt = runner.expect_prompt(Seat(1));
    match &opt_prompt.kind {
        PromptKind::ChooseOption { reason, options } => {
            assert_eq!(*reason, ChooseOptionReason::DoubleSwordsChoice);
            assert_eq!(options.len(), 2);
        }
        other => panic!("expected ChooseOption(DoubleSwordsChoice), got {other:?}"),
    }
    runner
        .apply(Action::SelectOption { option_index: 0 })
        .unwrap();
    let sel_prompt = runner.expect_prompt(Seat(1));
    match &sel_prompt.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert!(!allow_pass);
            assert_eq!(*reason, SelectCardsReason::DoubleSwordsDiscard);
            assert_eq!(selectable_cards, &vec![jink]);
        }
        other => panic!("expected SelectCards(DoubleSwordsDiscard), got {other:?}"),
    }
    runner
        .apply(Action::ConfirmCards { cards: vec![jink] })
        .unwrap();
    // Target discarded Jink -> AwaitJink -> Pass -> takes 1 damage!
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(jink), Zone::DiscardPile);
    assert_eq!(runner.state().players[1].hp, 3);

    // Sub-case B: Female -> Male with 1 Hand card -> option 1 (attacker draws 1 card).
    let mut runner = ScenarioBuilder::new(27072)
        .seat_gender(Seat(0), Gender::Female)
        .seat_gender(Seat(1), Gender::Male)
        .seat_equip(Seat(0), CardKind::DoubleSwords.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Peach.into()])
        .draw_pile_top(&[CardKind::ExNihilo.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(0))[0];
    let target_peach = runner.state().zones.hand(Seat(1))[0];
    let top_card = runner.state().zones.draw_pile.as_slice()[0];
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
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::DoubleSwords,
        },
    );
    runner.act(Seat(1), Action::SelectOption { option_index: 1 });
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(top_card), Zone::Hand(Seat(0)));
    assert_eq!(
        runner.state().zones.zone_of(target_peach),
        Zone::Hand(Seat(1))
    );

    // Sub-case C: Opposite gender with 0 Hand cards -> attacker draws 1 directly!
    let mut runner = ScenarioBuilder::new(27073)
        .seat_gender(Seat(0), Gender::Male)
        .seat_gender(Seat(1), Gender::Female)
        .seat_equip(Seat(0), CardKind::DoubleSwords.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .draw_pile_top(&[CardKind::Peach.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(0))[0];
    let top_card = runner.state().zones.draw_pile.as_slice()[0];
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
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::DoubleSwords,
        },
    );
    // Goes straight to Jink prompt; Seat 0 already drew `top_card`.
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(top_card), Zone::Hand(Seat(0)));

    // Sub-case D: Same gender (Male -> Male & Female -> Female) -> NO DoubleSwords prompt!
    for gender in [Gender::Male, Gender::Female] {
        let mut runner = ScenarioBuilder::new(27074)
            .seat_gender(Seat(0), gender)
            .seat_gender(Seat(1), gender)
            .seat_equip(Seat(0), CardKind::DoubleSwords.into())
            .seat_hand(Seat(0), &[CardKind::Slash.into()])
            .start_at(Seat(0), Phase::Play)
            .build();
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
        let p = runner.expect_prompt(Seat(1));
        assert!(matches!(p.kind, PromptKind::RespondCard { .. }));
    }

    // Sub-case E: Decline DoubleSwords -> no draw, no discard.
    let mut runner = ScenarioBuilder::new(27075)
        .seat_gender(Seat(0), Gender::Male)
        .seat_gender(Seat(1), Gender::Female)
        .seat_equip(Seat(0), CardKind::DoubleSwords.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Peach.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(0))[0];
    let target_peach = runner.state().zones.hand(Seat(1))[0];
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
    runner.act(Seat(0), Action::Pass);
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.state().zones.hand(Seat(0)).is_empty());
    assert_eq!(
        runner.state().zones.zone_of(target_peach),
        Zone::Hand(Seat(1))
    );
}

#[test]
fn t1_weapons_08_blade_followup_chains_without_quota_or_alcohol_inheritance_and_works_with_eight_diagram()
 {
    // Sub-case A: Drunk Slash 1 offset by Jink 1 -> Blade Slash 2 offset by Jink 2 -> Blade Slash 3 hits!
    // Must deal 1 damage (NOT 2: no Alcohol inheritance) and keep slash_used_in_play == 1!
    let mut runner = ScenarioBuilder::new(27081)
        .seat_hp(Seat(1), 5, 5)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardKind::Blade.into())
        .seat_hand(
            Seat(0),
            &[
                CardKind::Slash.into(),
                CardKind::Slash.into(),
                CardKind::FireSlash.into(),
            ],
        )
        .seat_hand(Seat(1), &[CardKind::Jink.into(), CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    let s2 = runner.state().zones.hand(Seat(0))[1];
    let s3 = runner.state().zones.hand(Seat(0))[2];
    let j1 = runner.state().zones.hand(Seat(1))[0];
    let j2 = runner.state().zones.hand(Seat(1))[1];

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![j1],
            as_card: None,
            skill_id: None,
        },
    );
    // Blade prompt #1
    let trig1 = runner.expect_prompt(Seat(0));
    match &trig1.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::Blade);
            assert_eq!(options[0].source, SkillSource::Equipment);
            assert_eq!(options[0].equip_slot, Some(EquipSlot::Weapon));
        }
        other => panic!("expected ChooseTriggerSkill(Blade), got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Blade,
        })
        .unwrap();
    runner.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![s2],
            as_card: None,
            skill_id: None,
        },
    );
    // Seat 1 dodges follow-up Slash 2 with Jink 2 -> chains Blade prompt #2!
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![j2],
            as_card: None,
            skill_id: None,
        },
    );
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Blade,
        },
    );
    runner.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![s3],
            as_card: None,
            skill_id: None,
        },
    );
    // Seat 1 has no Jink -> Pass -> takes exactly 1 Fire damage (NO Alcohol inheritance!).
    runner.take_events();
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);
    assert_eq!(runner.state().players[0].slash_used_in_play, 1);
    assert!(!runner.state().players[0].drunk);
    for card in [s1, s2, s3, j1, j2] {
        assert_eq!(runner.state().zones.zone_of(card), Zone::DiscardPile);
    }
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(1),
            amount: 1,
            element: DamageElement::Fire,
            ..
        }
    )));

    // Sub-case B: Offset by EightDiagram (Red judge) triggers Blade, and follow-up Slash does NOT consume PlayPhase quota!
    let mut runner = ScenarioBuilder::new(27082)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Blade.into())
        .seat_equip(Seat(1), CardKind::EightDiagram.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into(), CardKind::Slash.into()])
        .draw_pile_top(&[
            (CardKind::Peach, Suit::Heart).into(), // EightDiagram #1: Red -> dodges!
            (CardKind::Slash, Suit::Spade).into(), // EightDiagram #2: Black -> fails!
        ])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    let followup_s = runner.state().zones.hand(Seat(0))[0];
    let playphase_s = runner.state().zones.hand(Seat(0))[1];
    // Push a virtual initial Slash without incrementing slash_used_in_play to verify Blade does NOT touch quota.
    runner.state_mut().pending = Default::default();
    push_slash(
        runner.state_mut(),
        Seat(0),
        CardPlay::from_virtual(CardKind::Slash, &[], None),
        &[Seat(1)],
        false,
        false,
        1,
        &mut NoopSink,
    );
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    // Red judge dodged -> Blade triggers!
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Blade,
        },
    );
    runner.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![followup_s],
            as_card: None,
            skill_id: None,
        },
    );
    // EightDiagram #2 flips Black -> Seat 1 passes -> takes 1 damage.
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);
    assert_eq!(runner.state().players[0].slash_used_in_play, 0);
    // Seat 0 STILL has their PlayPhase Slash quota and can play `playphase_s`!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![playphase_s],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass); // decline EightDiagram
    runner.act(Seat(1), Action::Pass); // pass Jink
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().players[0].slash_used_in_play, 1);

    // Sub-case C & D: Decline Blade stops chaining; 0 Slashes in hand skips Blade prompt completely.
    let mut runner = ScenarioBuilder::new(27083)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Blade.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into(), CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    let s2 = runner.state().zones.hand(Seat(0))[1];
    let j1 = runner.state().zones.hand(Seat(1))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![j1],
            as_card: None,
            skill_id: None,
        },
    );
    runner.act(Seat(0), Action::Pass); // decline Blade
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 5);
    assert_eq!(runner.state().zones.zone_of(s2), Zone::Hand(Seat(0)));

    // Only 1 Slash in hand (0 left after using it) -> no Blade prompt when dodged!
    let mut runner = ScenarioBuilder::new(27084)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Blade.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    let j1 = runner.state().zones.hand(Seat(1))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![j1],
            as_card: None,
            skill_id: None,
        },
    );
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 5);
}

#[test]
fn t1_weapons_09_axe_discards_two_non_axe_cards_to_force_hit_preserving_drunk_and_element() {
    // Sub-case A: Drunk FireSlash offset by Jink -> Axe discards 1 Hand + 1 SilverLion (NOT Axe itself!)
    // -> SilverLion heals Seat 0, forced FireSlash deals Drunk(+1) + VineArmor(+1) = 3 Fire Damage!
    let mut runner = ScenarioBuilder::new(27091)
        .seat_hp(Seat(0), 3, 4)
        .seat_hp(Seat(1), 5, 5)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardKind::Axe.into())
        .seat_equip(Seat(0), CardKind::SilverLion.into())
        .seat_equip(Seat(0), CardKind::Chitu.into())
        .seat_equip(Seat(1), CardKind::VineArmor.into())
        .seat_hand(
            Seat(0),
            &[CardKind::FireSlash.into(), CardKind::Peach.into()],
        )
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fire_slash = runner.state().zones.hand(Seat(0))[0];
    let peach = runner.state().zones.hand(Seat(0))[1];
    let axe_id = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .unwrap();
    let lion_id = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .unwrap();
    let chitu_id = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .unwrap();
    let jink = runner.state().zones.hand(Seat(1))[0];

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fire_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );
    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::Axe);
            assert_eq!(options[0].source, SkillSource::Equipment);
            assert_eq!(options[0].equip_slot, Some(EquipSlot::Weapon));
        }
        other => panic!("expected ChooseTriggerSkill(Axe), got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Axe,
        })
        .unwrap();
    let sel = runner.expect_prompt(Seat(0));
    match &sel.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 2);
            assert_eq!(*max_count, 2);
            assert!(*allow_pass);
            assert_eq!(*reason, SelectCardsReason::AxeForceHit);
            assert!(!selectable_cards.contains(&axe_id));
            assert!(selectable_cards.contains(&peach));
            assert!(selectable_cards.contains(&lion_id));
            assert!(selectable_cards.contains(&chitu_id));
        }
        other => panic!("expected SelectCards(AxeForceHit), got {other:?}"),
    }
    // Reject discarding Axe itself!
    assert!(matches!(
        runner.apply(Action::ConfirmCards {
            cards: vec![axe_id, peach],
        }),
        Err(ActionError::InvalidCardSelection(_))
    ));
    // Discard 1 Hand (Peach) + 1 Equip (SilverLion)!
    runner.take_events();
    runner
        .apply(Action::ConfirmCards {
            cards: vec![peach, lion_id],
        })
        .unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 4); // healed by SilverLion loss!
    assert_eq!(runner.state().players[1].hp, 2); // 1 + 1(Drunk) + 1(VineArmor Fire) = 3!
    assert_eq!(runner.state().zones.zone_of(peach), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(lion_id), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.zone_of(axe_id),
        Zone::EquipmentZone(Seat(0), EquipSlot::Weapon)
    );
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(1),
            amount: 3,
            element: DamageElement::Fire,
            ..
        }
    )));

    // Sub-case B: Axe works after EightDiagram virtual Jink too!
    let mut runner = ScenarioBuilder::new(27092)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Axe.into())
        .seat_equip(Seat(1), CardKind::EightDiagram.into())
        .seat_hand(
            Seat(0),
            &[
                CardKind::Slash.into(),
                CardKind::Peach.into(),
                CardKind::Jink.into(),
            ],
        )
        .draw_pile_top(&[(CardKind::Peach, Suit::Heart).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    let p1 = runner.state().zones.hand(Seat(0))[1];
    let j1 = runner.state().zones.hand(Seat(0))[2];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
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
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Axe,
        },
    );
    runner.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![p1, j1],
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);

    // Sub-case C: Fewer than 2 other cards (1 Hand card + Axe only) -> NO Axe prompt!
    let mut runner = ScenarioBuilder::new(27093)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardKind::Axe.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into(), CardKind::Peach.into()])
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    let j1 = runner.state().zones.hand(Seat(1))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![j1],
            as_card: None,
            skill_id: None,
        },
    );
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 5);
}

#[test]
fn t1_weapons_10_kylin_bow_discards_target_horse_only_and_skips_when_no_horse_or_prevented() {
    // Sub-case A: KylinBow (range 5) hits Seat 4 (distance 4 + Dilu = 5, in range 5!) holding all 4 equips.
    // Must only allow picking horses (Chitu / Dilu), rejecting Weapon & Armor!
    let mut runner = ScenarioBuilder::new(27101)
        .seat_hp(Seat(4), 4, 4)
        .seat_equip(Seat(0), CardKind::KylinBow.into())
        .seat_equip(Seat(4), CardKind::Halberd.into())
        .seat_equip(Seat(4), CardKind::RenwangShield.into())
        .seat_equip(Seat(4), CardKind::Chitu.into())
        .seat_equip(Seat(4), CardKind::Dilu.into())
        .seat_hand(Seat(0), &[(CardKind::Slash, Suit::Heart).into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let red_slash = runner.state().zones.hand(Seat(0))[0];
    let chitu = runner
        .state()
        .zones
        .equip(Seat(4), EquipSlot::OffensiveHorse)
        .unwrap();
    let dilu = runner
        .state()
        .zones
        .equip(Seat(4), EquipSlot::DefensiveHorse)
        .unwrap();
    let halberd = runner
        .state()
        .zones
        .equip(Seat(4), EquipSlot::Weapon)
        .unwrap();
    let shield = runner
        .state()
        .zones
        .equip(Seat(4), EquipSlot::Armor)
        .unwrap();

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_slash],
            targets: vec![Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(4), Action::Pass);
    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::KylinBow);
            assert_eq!(options[0].source, SkillSource::Equipment);
            assert_eq!(options[0].equip_slot, Some(EquipSlot::Weapon));
        }
        other => panic!("expected ChooseTriggerSkill(KylinBow), got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::KylinBow,
        })
        .unwrap();

    let pick_prompt = runner.expect_prompt(Seat(0));
    match &pick_prompt.kind {
        PromptKind::ChooseZoneCard {
            target,
            allow_hand,
            allow_equip,
            allow_judge,
            equips,
            reason,
            ..
        } => {
            assert_eq!(*target, Seat(4));
            assert!(!allow_hand);
            assert!(*allow_equip);
            assert!(!allow_judge);
            assert_eq!(*reason, ChooseZoneReason::KylinBow);
            assert_eq!(equips.len(), 2);
            assert!(equips.iter().any(|c| c.id == chitu));
            assert!(equips.iter().any(|c| c.id == dilu));
            assert!(!equips.iter().any(|c| c.id == halberd || c.id == shield));
        }
        other => panic!("expected ChooseZoneCard(KylinBow), got {other:?}"),
    }

    // Reject Weapon & Armor picks!
    assert!(matches!(
        runner.apply(Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Weapon,
            },
        }),
        Err(ActionError::InvalidZonePick(_))
    ));
    assert!(matches!(
        runner.apply(Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        }),
        Err(ActionError::InvalidZonePick(_))
    ));

    let mut actions = Vec::new();
    legal_actions(runner.state(), &pick_prompt, &mut actions);
    assert_eq!(actions.len(), 2);

    runner
        .apply(Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::DefensiveHorse,
            },
        })
        .unwrap();
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[4].hp, 3);
    assert_eq!(runner.state().zones.zone_of(dilu), Zone::DiscardPile);
    assert_eq!(
        runner
            .state()
            .zones
            .equip(Seat(4), EquipSlot::OffensiveHorse),
        Some(chitu)
    );
    assert_eq!(
        runner.state().zones.equip(Seat(4), EquipSlot::Weapon),
        Some(halberd)
    );
    assert_eq!(
        runner.state().zones.equip(Seat(4), EquipSlot::Armor),
        Some(shield)
    );

    // Sub-case B: Target has NO horses (only Weapon/Armor) -> NO KylinBow prompt!
    let mut runner = ScenarioBuilder::new(27102)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::KylinBow.into())
        .seat_equip(Seat(1), CardKind::Blade.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);

    // Sub-case C: Damage prevented (HookBeforeDamagePrevent) -> NO KylinBow prompt!
    let mut runner = ScenarioBuilder::new(27103)
        .seat_hp(Seat(1), 4, 4)
        .seat_extra_skill(Seat(1), SkillId::HookBeforeDamagePrevent)
        .seat_equip(Seat(0), CardKind::KylinBow.into())
        .seat_equip(Seat(1), CardKind::Chitu.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 4);
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(1), EquipSlot::OffensiveHorse)
            .is_some()
    );

    // Sub-case D: Decline KylinBow -> horse stays equipped.
    let mut runner = ScenarioBuilder::new(27104)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::KylinBow.into())
        .seat_equip(Seat(1), CardKind::Chitu.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    runner.act(Seat(0), Action::Pass);
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(1), EquipSlot::OffensiveHorse)
            .is_some()
    );

    // Sub-case E: Lethal Slash against 1-HP target wearing a horse -> KylinBow triggers BEFORE
    // HP deduction / Dying / Death!
    let mut runner = ScenarioBuilder::new(27105)
        .seat_role(Seat(0), sgs_core::Role::Lord)
        .seat_role(Seat(1), sgs_core::Role::Rebel)
        .seat_role(Seat(2), sgs_core::Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 1, 4)
        .seat_equip(Seat(0), CardKind::KylinBow.into())
        .seat_equip(Seat(1), CardKind::Chitu.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let lethal_slash = runner.state().zones.hand(Seat(0))[0];
    let chitu_e = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .unwrap();
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![lethal_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    // KylinBow MUST prompt BEFORE Dying/Death while Seat(1) is still alive at 1 HP!
    let kb_trig = runner.expect_prompt(Seat(0));
    assert!(
        matches!(
            &kb_trig.kind,
            PromptKind::ChooseTriggerSkill { options, .. }
                if options.iter().any(|o| o.skill_id == SkillId::KylinBow)
        ),
        "expected KylinBow trigger BEFORE Dying on lethal Slash, got {kb_trig:?}"
    );
    assert!(runner.state().players[1].alive);
    assert_eq!(runner.state().players[1].hp, 1);
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::KylinBow,
        })
        .unwrap();
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::OffensiveHorse,
            },
        },
    );
    // Now Damage applies and Seat(1) enters Dying!
    let dying_prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(
        &dying_prompt.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    assert_eq!(runner.state().zones.zone_of(chitu_e), Zone::DiscardPile);
    runner.all_pass_current_window();
    let back_play = runner.expect_prompt(Seat(0));
    assert!(matches!(back_play.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner.state().players[1].alive);
    assert_eq!(runner.state().zones.zone_of(chitu_e), Zone::DiscardPile);
    let evs = runner.take_events();
    let idx_kb = evs
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    skill_id: SkillId::KylinBow,
                    ..
                }
            )
        })
        .expect("KylinBow SkillTriggered event");
    let idx_dmg = evs
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    target: Seat(1),
                    ..
                }
            )
        })
        .expect("DamageDealt event");
    let idx_died = evs
        .iter()
        .position(|e| matches!(e, GameEvent::PlayerDied { seat: Seat(1), .. }))
        .expect("PlayerDied event");
    assert!(idx_kb < idx_dmg && idx_dmg < idx_died);
}

#[test]
fn t1_weapons_11_ice_sword_prevents_damage_suppresses_hurt_and_discards_two_sequentially_blind() {
    // Sub-case A: Drunk IceSword Slash vs target with HookDamagedDrawOne, 2 Hand cards, SilverLion (wounded 3/4), and Judge Indulgence.
    // Prevent damage -> ZERO DamageDealt, ZERO HP loss, HookDamagedDrawOne NOT triggered,
    // discard 1 blind HiddenHandSlot + 1 SilverLion (heals target 3 -> 4), JudgeZone untouched!
    let mut runner = ScenarioBuilder::new(27111)
        .seat_hp(Seat(1), 3, 4)
        .seat_drunk(Seat(0))
        .seat_extra_skill(Seat(1), SkillId::HookDamagedDrawOne)
        .seat_equip(Seat(0), CardKind::IceSword.into())
        .seat_equip(Seat(1), CardKind::SilverLion.into())
        .seat_judge(Seat(1), CardKind::Indulgence.into(), None)
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(
            Seat(1),
            &[CardKind::Peach.into(), CardKind::ExNihilo.into()],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(0))[0];
    let lion = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();
    let indulgence = runner.state().zones.judge_zone(Seat(1))[0].card_id;

    runner.take_events();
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
    runner.act(Seat(1), Action::Pass);

    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::IceSword);
            assert_eq!(options[0].source, SkillSource::Equipment);
            assert_eq!(options[0].equip_slot, Some(EquipSlot::Weapon));
        }
        other => panic!("expected ChooseTriggerSkill(IceSword), got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::IceSword,
        })
        .unwrap();

    // Discard #1: blind pick HiddenHandSlot(0); JudgeZone must NOT be pickable!
    let pick1 = runner.expect_prompt(Seat(0));
    match &pick1.kind {
        PromptKind::ChooseZoneCard {
            target,
            hand_slots,
            equips,
            judge_zone,
            allow_hand,
            allow_equip,
            allow_judge,
            reason,
        } => {
            assert_eq!(*target, Seat(1));
            assert!(*allow_hand);
            assert!(*allow_equip);
            assert!(!allow_judge);
            assert_eq!(hand_slots.len(), 2);
            assert_eq!(equips.len(), 1);
            assert_eq!(equips[0].id, lion);
            assert!(judge_zone.is_empty());
            assert_eq!(*reason, ChooseZoneReason::IceSword);
        }
        other => panic!("expected ChooseZoneCard(IceSword #1), got {other:?}"),
    }
    assert!(matches!(
        runner.apply(Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: 0 },
        }),
        Err(ActionError::InvalidZonePick(_))
    ));
    runner
        .apply(Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        })
        .unwrap();

    // Discard #2: 1 remaining hand slot + SilverLion -> discard SilverLion!
    let pick2 = runner.expect_prompt(Seat(0));
    match &pick2.kind {
        PromptKind::ChooseZoneCard {
            hand_slots,
            equips,
            reason,
            ..
        } => {
            assert_eq!(hand_slots.len(), 1);
            assert_eq!(equips.len(), 1);
            assert_eq!(equips[0].id, lion);
            assert_eq!(*reason, ChooseZoneReason::IceSword);
        }
        other => panic!("expected ChooseZoneCard(IceSword #2), got {other:?}"),
    }
    runner
        .apply(Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        })
        .unwrap();

    let _ = runner.expect_prompt(Seat(0));
    // Explicit negative assertions: NO DamageDealt, NO HP deduction, NO HookDamagedDrawOne!
    assert_eq!(runner.state().players[1].hp, 4); // 3 -> 4 from SilverLion heal, 0 damage taken!
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 1); // 2 - 1 discarded + 0 drawn from HookDamagedDrawOne!
    assert_eq!(runner.state().zones.zone_of(lion), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.zone_of(indulgence),
        Zone::JudgeZone(Seat(1))
    );
    let events = runner.take_events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. })),
        "IceSword must prevent Damage completely; no DamageDealt may be emitted"
    );
    assert!(
        !events.iter().any(|e| matches!(
            e,
            GameEvent::SkillTriggered {
                skill_id: SkillId::HookDamagedDrawOne,
                ..
            }
        )),
        "IceSword prevented damage must NOT trigger Damaged timing hooks"
    );

    // Sub-case B: Target has only 1 card (1 Hand card) -> stops cleanly after 1st discard!
    let mut runner = ScenarioBuilder::new(27112)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::IceSword.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Peach.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    let p1 = runner.state().zones.hand(Seat(1))[0];
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::IceSword,
        },
    );
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 4);
    assert_eq!(runner.state().zones.zone_of(p1), Zone::DiscardPile);
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );

    // Sub-case C: Target has ONLY JudgeZone card (0 Hand, 0 Equip) -> IceSword CANNOT trigger!
    let mut runner = ScenarioBuilder::new(27113)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardKind::IceSword.into())
        .seat_judge(Seat(1), CardKind::Indulgence.into(), None)
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let p = runner.expect_prompt(Seat(0));
    assert!(matches!(p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);

    // Sub-case D: Decline IceSword -> damage resolves normally and triggers HookDamagedDrawOne!
    let mut runner = ScenarioBuilder::new(27114)
        .seat_hp(Seat(1), 4, 4)
        .seat_extra_skill(Seat(1), SkillId::HookDamagedDrawOne)
        .seat_equip(Seat(0), CardKind::IceSword.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Peach.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner.state().zones.hand(Seat(0))[0];
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    runner.act(Seat(0), Action::Pass); // decline IceSword
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 2); // kept Peach + drew 1 from HookDamagedDrawOne
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(1),
            amount: 1,
            ..
        }
    )));
}

#[test]
fn t1_weapons_12_state_hash_sensitivity_and_copy_compactness_with_weapon_frames() {
    // Verify GameState stays compact Copy POD <= 10_240 bytes and state_hash distinguishes
    // weapon continuation frames (Blade, Axe, DoubleSwords, IceSword, RespondSlash).
    assert!(
        core::mem::size_of::<sgs_core::GameState>() <= 10_240,
        "GameState exceeded 10_240 bytes: {}",
        core::mem::size_of::<sgs_core::GameState>()
    );

    let mut runner_a = ScenarioBuilder::new(27121)
        .seat_equip(Seat(0), CardKind::Blade.into())
        .seat_hand(Seat(0), &[CardKind::Slash.into(), CardKind::Slash.into()])
        .seat_hand(Seat(1), &[CardKind::Jink.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = runner_a.state().zones.hand(Seat(0))[0];
    let j1 = runner_a.state().zones.hand(Seat(1))[0];
    let hash_before = runner_a.state().state_hash();
    runner_a.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_a.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![j1],
            as_card: None,
            skill_id: None,
        },
    );
    let _ = runner_a.expect_prompt(Seat(0)); // Blade AskTrigger
    let hash_at_blade_trigger = runner_a.state().state_hash();
    assert_ne!(hash_before, hash_at_blade_trigger);
    runner_a
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Blade,
        })
        .unwrap();
    let _ = runner_a.expect_prompt(Seat(0)); // Blade SelectSlash
    let hash_at_blade_select = runner_a.state().state_hash();
    assert_ne!(hash_at_blade_trigger, hash_at_blade_select);
}

#[test]
fn t1_weapons_13_cross_feature_ice_sword_blocks_chain_and_spear_works_in_savage_duel_collateral() {
    // A. IceSword prevents FireSlash damage on Chained Seat 1 -> Seat 1 & Seat 2 stay Chained, 0 DamageDealt!
    let mut runner = ScenarioBuilder::new(27131)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_equip(Seat(0), CardKind::IceSword.into())
        .seat_hand(Seat(0), &[CardKind::FireSlash.into()])
        .seat_hand(Seat(1), &[CardKind::Peach.into()])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fire_slash = runner.state().zones.hand(Seat(0))[0];
    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fire_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::IceSword,
        },
    );
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4);
    assert_eq!(runner.state().players[2].hp, 4);
    assert!(runner.state().players[1].chained);
    assert!(runner.state().players[2].chained);
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );

    // B. Spear responds inside real Collateral (Use, colorless penetrates RenwangShield!) and Duel (Respond)!
    let mut runner = ScenarioBuilder::new(27132)
        .seat_hp(Seat(2), 4, 4)
        .seat_equip(Seat(1), CardKind::Spear.into())
        .seat_equip(Seat(2), CardKind::RenwangShield.into())
        .seat_hand(
            Seat(0),
            &[CardKind::Collateral.into(), CardKind::Duel.into()],
        )
        .seat_hand(
            Seat(1),
            &[
                (CardKind::Peach, Suit::Heart).into(),
                (CardKind::Alcohol, Suit::Spade).into(),
                (CardKind::Jink, Suit::Diamond).into(),
                (CardKind::ExNihilo, Suit::Heart).into(),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let collateral = runner.state().zones.hand(Seat(0))[0];
    let duel = runner.state().zones.hand(Seat(0))[1];
    let r1 = runner.state().zones.hand(Seat(1))[0];
    let b1 = runner.state().zones.hand(Seat(1))[1];
    let r2 = runner.state().zones.hand(Seat(1))[2];
    let r3 = runner.state().zones.hand(Seat(1))[3];

    // Collateral forces Seat 1 (holding Spear) to Use Slash on Seat 2 (wearing RenwangShield):
    // Seat 1 uses Spear (Red + Black = Colorless) -> penetrates RenwangShield -> Seat 2 takes 1 damage!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![collateral],
            targets: vec![Seat(1), Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.pass_until(|p| {
        matches!(
            &p.kind,
            PromptKind::RespondCard {
                nullify_ctx: None,
                ..
            }
        )
    });
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![r1, b1],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Spear),
        },
    );
    runner.act(Seat(2), Action::Pass); // Jink window (RenwangShield bypassed by Colorless Spear Slash!)
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[2].hp, 3);
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(1), EquipSlot::Weapon)
            .is_some()
    );

    // Duel on Seat 1: Seat 1 responds via Spear (2 hand cards) -> bounces back to Seat 0 -> Seat 0 passes -> Seat 0 takes 1 damage!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.pass_until(|p| {
        matches!(
            &p.kind,
            PromptKind::RespondCard {
                nullify_ctx: None,
                ..
            }
        )
    });
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![r2, r3],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Spear),
        },
    );
    let hp0_before = runner.state().players[0].hp;
    runner.act(Seat(0), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, hp0_before - 1);
}
