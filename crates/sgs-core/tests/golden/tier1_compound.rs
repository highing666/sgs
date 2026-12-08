use sgs_core::{
    Action, CardId, CardKind, CardSpec, DamageElement, EquipSlot, GameEvent, HiddenHandSlot, Phase,
    PromptKind, Rank, Role, ScenarioBuilder, ScenarioRunner, Seat, SkillId, StepOutcome, Suit,
    Timing, Zone, ZoneCardPick, card_def,
};

fn find_hand_card(runner: &ScenarioRunner, seat: Seat, kind: CardKind) -> CardId {
    runner
        .state()
        .zones
        .hand(seat)
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == kind)
        .unwrap_or_else(|| panic!("expected {kind:?} in {seat:?}'s hand"))
}

fn use_card(card_id: CardId, targets: Vec<Seat>) -> Action {
    Action::UseCard {
        cards: vec![card_id],
        targets,
        as_card: None,
        recast: false,
        skill_id: None,
    }
}

fn pass_nullify_window(runner: &mut ScenarioRunner) {
    loop {
        let is_nullify = matches!(
            runner.step(),
            StepOutcome::NeedDecision(p)
                if matches!(
                    p.kind,
                    PromptKind::RespondCard {
                        nullify_ctx: Some(_),
                        ..
                    }
                )
        );
        if !is_nullify {
            break;
        }
        runner.apply(Action::Pass).expect("pass nullify");
    }
}

#[test]
fn t1_compound_01_silver_lion_clamps_fire_conducts_through_chain_to_vine_armor_and_qinggang_isolation()
 {
    // Part A: Iconic OL compound — SilverLion clamps 2 Fire damage (Alcohol + FireSlash) down to 1,
    // then IronChain conducts 1 Fire to VineArmor bearer (independently +1 -> 2),
    // 1 Fire to unarmored seat (1), and 1 Fire to another SilverLion bearer (1, no spurious clamp).
    let mut runner = ScenarioBuilder::new(2801)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_hp(Seat(4), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_chained(Seat(4))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc = find_hand_card(&runner, Seat(0), CardKind::Alcohol);
    let fslash = find_hand_card(&runner, Seat(0), CardKind::FireSlash);

    runner.act(Seat(0), use_card(alc, vec![]));
    runner.take_events();
    runner.act(Seat(0), use_card(fslash, vec![Seat(1)]));
    runner.act(Seat(1), Action::Pass); // no Jink

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    // Final HP & unchained assertions
    assert_eq!(runner.state().players[1].hp, 3); // 2 clamped -> 1
    assert_eq!(runner.state().players[2].hp, 2); // 1 conducted + 1 VineArmor -> 2
    assert_eq!(runner.state().players[3].hp, 3); // 1 conducted -> 1
    assert_eq!(runner.state().players[4].hp, 3); // 1 conducted -> 1
    for s in 1..=4 {
        assert!(!runner.state().players[s].chained);
    }

    // Event subsequence ordering: SilverLion(1) < DamageDealt(1,1) < VineArmor(2) < DamageDealt(2,2) < DamageDealt(3,1)
    let events = runner.take_events();
    let idx_lion = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    seat: Seat(1),
                    skill_id: SkillId::SilverLion,
                    timing: Timing::DamageTaken,
                }
            )
        })
        .expect("SilverLion clamp on Seat 1");
    let idx_dmg1 = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    source: Some(Seat(0)),
                    target: Seat(1),
                    amount: 1,
                    element: DamageElement::Fire,
                }
            )
        })
        .expect("Seat 1 takes 1 Fire damage");
    let idx_vine = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    seat: Seat(2),
                    skill_id: SkillId::VineArmor,
                    timing: Timing::DamageModify,
                }
            )
        })
        .expect("VineArmor +1 on Seat 2");
    let idx_dmg2 = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    source: Some(Seat(0)),
                    target: Seat(2),
                    amount: 2,
                    element: DamageElement::Fire,
                }
            )
        })
        .expect("Seat 2 takes 2 Fire damage");
    let idx_dmg3 = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    source: Some(Seat(0)),
                    target: Seat(3),
                    amount: 1,
                    element: DamageElement::Fire,
                }
            )
        })
        .expect("Seat 3 takes 1 Fire damage");
    assert!(idx_lion < idx_dmg1);
    assert!(idx_dmg1 < idx_vine);
    assert!(idx_vine < idx_dmg2);
    assert!(idx_dmg2 < idx_dmg3);

    // Part B: QinggangSword + Alcohol + FireSlash ignores origin's SilverLion (deals 2 Fire),
    // conducts 2 Fire WITHOUT leaking ignore_armor -> chained VineArmor takes 3 Fire,
    // chained unarmored seat takes 2 Fire!
    let mut r_qg = ScenarioBuilder::new(2802)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 5, 5)
        .seat_hp(Seat(2), 5, 5)
        .seat_hp(Seat(3), 5, 5)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::QinggangSword))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc_b = find_hand_card(&r_qg, Seat(0), CardKind::Alcohol);
    let fslash_b = find_hand_card(&r_qg, Seat(0), CardKind::FireSlash);

    r_qg.act(Seat(0), use_card(alc_b, vec![]));
    r_qg.take_events();
    r_qg.act(Seat(0), use_card(fslash_b, vec![Seat(1)]));
    r_qg.act(Seat(1), Action::Pass);

    let _ = r_qg.expect_prompt(Seat(0));
    assert_eq!(r_qg.state().players[1].hp, 3); // QinggangSword bypassed SilverLion -> 2 Fire
    assert_eq!(r_qg.state().players[2].hp, 2); // Conducted 2 + VineArmor +1 -> 3 Fire
    assert_eq!(r_qg.state().players[3].hp, 3); // Conducted 2 -> 2 Fire
    assert!(!r_qg.take_events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(1),
            skill_id: SkillId::SilverLion,
            ..
        }
    )));
}

#[test]
fn t1_compound_02_ice_sword_prevents_fire_and_thunder_slash_zero_chain_conduction() {
    // Sub-case A: Alcohol + FireSlash + IceSword vs chained wounded SilverLion bearer & chained VineArmor bearer.
    // Preventing damage discards 1 blind hand card + SilverLion (heals target 3 -> 4),
    // emits ZERO DamageDealt and ZERO PlayerChainedChanged, and leaves ALL seats chained!
    let mut r_fire = ScenarioBuilder::new(2803)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 3, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::IceSword))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc = find_hand_card(&r_fire, Seat(0), CardKind::Alcohol);
    let fslash = find_hand_card(&r_fire, Seat(0), CardKind::FireSlash);
    let lion = r_fire
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();

    r_fire.act(Seat(0), use_card(alc, vec![]));
    r_fire.take_events();
    r_fire.act(Seat(0), use_card(fslash, vec![Seat(1)]));
    r_fire.act(Seat(1), Action::Pass);
    r_fire.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::IceSword,
        },
    );
    r_fire.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    r_fire.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );

    let _ = r_fire.expect_prompt(Seat(0));
    assert_eq!(r_fire.state().players[1].hp, 4); // healed by SilverLion discard, 0 damage!
    assert_eq!(r_fire.state().players[2].hp, 4); // VineArmor bearer untouched!
    assert!(r_fire.state().players[1].chained);
    assert!(r_fire.state().players[2].chained);
    assert_eq!(r_fire.state().zones.zone_of(lion), Zone::DiscardPile);
    let fire_events = r_fire.take_events();
    assert!(
        !fire_events
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );
    assert!(
        !fire_events
            .iter()
            .any(|e| matches!(e, GameEvent::PlayerChainedChanged { .. }))
    );

    // Sub-case B: ThunderSlash + IceSword vs chained seats -> also ZERO unchain & ZERO conduction!
    let mut r_thunder = ScenarioBuilder::new(2804)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::IceSword))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ThunderSlash)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let tslash = find_hand_card(&r_thunder, Seat(0), CardKind::ThunderSlash);
    r_thunder.take_events();
    r_thunder.act(Seat(0), use_card(tslash, vec![Seat(1)]));
    r_thunder.act(Seat(1), Action::Pass);
    r_thunder.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::IceSword,
        },
    );
    r_thunder.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    r_thunder.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );

    let _ = r_thunder.expect_prompt(Seat(0));
    assert_eq!(r_thunder.state().players[1].hp, 4);
    assert_eq!(r_thunder.state().players[2].hp, 4);
    assert!(r_thunder.state().zones.hand(Seat(1)).is_empty());
    assert!(r_thunder.state().players[1].chained);
    assert!(r_thunder.state().players[2].chained);
    let thunder_events = r_thunder.take_events();
    assert!(
        !thunder_events
            .iter()
            .any(|e| matches!(e, GameEvent::DamageDealt { .. }))
    );
    assert!(
        !thunder_events
            .iter()
            .any(|e| matches!(e, GameEvent::PlayerChainedChanged { .. }))
    );
}

#[test]
fn t1_compound_03_vine_armor_immune_savage_archery_vulnerable_fire_attack_fan_and_qinggang_bypass()
{
    // End-to-end real card interactions with VineArmor:
    // 1. SavageAssault -> VineArmor auto-blocks Seat(1); Seat(2) & Seat(3) take 1 Normal damage.
    // 2. ArcheryAttack -> VineArmor auto-blocks Seat(1); Seat(2) triggers EightDiagram (Red -> virtual Jink); Seat(3) takes 1.
    // 3. FireAttack -> Seat(1) shows Heart, Seat(0) discards Heart -> VineArmor +1 -> 2 Fire damage!
    // 4. Fan converts Normal Slash -> FireSlash -> bypasses VineArmor immunity AND takes +1 -> 2 Fire damage!
    let mut runner = ScenarioBuilder::new(2805)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 8, 8)
        .seat_hp(Seat(2), 5, 5)
        .seat_hp(Seat(3), 5, 5)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Fan))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::VineArmor))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::SavageAssault),
                CardSpec::kind(CardKind::ArcheryAttack),
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)]) // EightDiagram Red judge!
        .start_at(Seat(0), Phase::Play)
        .build();

    let sa = find_hand_card(&runner, Seat(0), CardKind::SavageAssault);
    let aa = find_hand_card(&runner, Seat(0), CardKind::ArcheryAttack);
    let fa = find_hand_card(&runner, Seat(0), CardKind::FireAttack);
    let heart_card = find_hand_card(&runner, Seat(0), CardKind::Peach);
    let normal_slash = find_hand_card(&runner, Seat(0), CardKind::Slash);
    let s1_heart = find_hand_card(&runner, Seat(1), CardKind::Jink);

    // 1. SavageAssault: Seat(1) auto-blocked by VineArmor (NO Respond prompt for Seat 1!)
    runner.take_events();
    runner.act(Seat(0), use_card(sa, vec![]));
    pass_nullify_window(&mut runner); // Seat 1 nullify -> VineArmor auto-blocks!
    pass_nullify_window(&mut runner); // Seat 2 nullify
    runner.act(Seat(2), Action::Pass); // Seat 2 fails Slash -> 1 dmg
    pass_nullify_window(&mut runner); // Seat 3 nullify
    runner.act(Seat(3), Action::Pass); // Seat 3 fails Slash -> 1 dmg
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 8);
    assert_eq!(runner.state().players[2].hp, 4);
    assert_eq!(runner.state().players[3].hp, 4);
    assert!(runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(1),
            skill_id: SkillId::VineArmor,
            ..
        }
    )));

    // 2. ArcheryAttack: Seat(1) auto-blocked by VineArmor; Seat(2) dodges via EightDiagram (Red -> virtual Jink); Seat(3) hit!
    runner.take_events();
    runner.act(Seat(0), use_card(aa, vec![]));
    pass_nullify_window(&mut runner); // Seat 1 nullify -> VineArmor auto-blocks!
    pass_nullify_window(&mut runner); // Seat 2 nullify -> EightDiagram trigger!
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    pass_nullify_window(&mut runner); // Seat 3 nullify
    runner.act(Seat(3), Action::Pass); // Seat 3 fails Jink -> 1 dmg
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 8);
    assert_eq!(runner.state().players[2].hp, 4);
    assert_eq!(runner.state().players[3].hp, 3);
    let aa_events = runner.take_events();
    assert!(aa_events.iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(1),
            skill_id: SkillId::VineArmor,
            ..
        }
    )));
    assert!(aa_events.iter().any(|e| matches!(
        e,
        GameEvent::CardResponded {
            seat: Seat(2),
            kind: CardKind::Jink,
            cards,
        } if cards.is_empty()
    )));

    // 3. FireAttack on Seat(1): Heart shown + Heart discarded -> 1 + 1 (VineArmor) = 2 Fire damage!
    runner.take_events();
    runner.act(Seat(0), use_card(fa, vec![Seat(1)]));
    pass_nullify_window(&mut runner);
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![s1_heart],
        },
    );
    runner.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![heart_card],
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 6); // 8 - 2 = 6
    assert!(runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(1),
            amount: 2,
            element: DamageElement::Fire,
        }
    )));

    // 4. Fan converts Normal Slash -> FireSlash against VineArmor: NOT blocked AND deals 1 + 1 = 2 Fire!
    runner.take_events();
    runner.act(Seat(0), use_card(normal_slash, vec![Seat(1)]));
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Fan,
        },
    );
    runner.act(Seat(1), Action::Pass); // Pass Jink -> takes 2 Fire damage!
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 4); // 6 - 2 = 4
    assert!(runner.take_events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(1),
            amount: 2,
            element: DamageElement::Fire,
        }
    )));

    // 5. QinggangSword vs VineArmor: bypasses Normal Slash immunity (deals 1 Normal) AND bypasses Fire +1 (deals 1 Fire)!
    let mut r_qg_normal = ScenarioBuilder::new(2806)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::QinggangSword))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s_norm = find_hand_card(&r_qg_normal, Seat(0), CardKind::Slash);
    r_qg_normal.act(Seat(0), use_card(s_norm, vec![Seat(1)]));
    r_qg_normal.act(Seat(1), Action::Pass);
    let _ = r_qg_normal.expect_prompt(Seat(0));
    assert_eq!(r_qg_normal.state().players[1].hp, 4);

    let mut r_qg_fire = ScenarioBuilder::new(2807)
        .seat_hp(Seat(1), 5, 5)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::QinggangSword))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s_fire = find_hand_card(&r_qg_fire, Seat(0), CardKind::FireSlash);
    r_qg_fire.act(Seat(0), use_card(s_fire, vec![Seat(1)]));
    r_qg_fire.act(Seat(1), Action::Pass);
    let _ = r_qg_fire.expect_prompt(Seat(0));
    assert_eq!(r_qg_fire.state().players[1].hp, 4); // 1 Fire only, NO VineArmor +1!
}

#[test]
fn t1_compound_04_lightning_chained_conduction_silver_lion_clamp_and_sourceless_rebel_death() {
    // Part A: Lightning (3 sourceless Thunder) hits chained Seat(1) wearing SilverLion:
    // - Clamped to 1 Thunder on Seat(1)
    // - Conducts 1 sourceless Thunder to chained Rebel Seat(2) (1 HP) -> dies with killer=None (NO draw-3!)
    // - Conducts 1 sourceless Thunder to chained Seat(3) (4 HP -> 3 HP)
    let mut runner = ScenarioBuilder::new(2808)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 1, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::SilverLion))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Lightning), None)
        .draw_pile_top(&[CardSpec::exact(
            CardKind::ThunderSlash,
            Suit::Spade,
            Rank::FIVE,
        )])
        .start_at(Seat(1), Phase::Judge)
        .build();

    pass_nullify_window(&mut runner);
    // Seat(2) enters Dying -> all pass -> dies sourceless
    runner.all_pass_current_window();

    let play1 = runner.expect_prompt(Seat(1));
    assert!(matches!(play1.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3); // 3 clamped -> 1
    assert!(!runner.state().players[2].alive);
    assert_eq!(runner.state().players[3].hp, 3); // 1 conducted
    assert!(!runner.state().players[1].chained);
    assert!(!runner.state().players[3].chained);
    // Seat(1) drew ONLY 2 for DrawPhase (NOT +3 Rebel kill reward); Seat(0) and Seat(3) drew 0!
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 2);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 0);
    assert_eq!(runner.state().zones.hand(Seat(3)).len(), 0);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::PlayerDied {
            seat: Seat(2),
            killer: None,
            role: Role::Rebel,
        }
    )));

    // Part B: Unarmored Seat(1) takes full 3 Thunder from Lightning -> chained Seat(2) wearing SilverLion clamps 3 -> 1!
    let mut r_b = ScenarioBuilder::new(2809)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::SilverLion))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Lightning), None)
        .draw_pile_top(&[CardSpec::exact(
            CardKind::ThunderSlash,
            Suit::Spade,
            Rank::SIX,
        )])
        .start_at(Seat(1), Phase::Judge)
        .build();

    pass_nullify_window(&mut r_b);
    let _ = r_b.expect_prompt(Seat(1));
    assert_eq!(r_b.state().players[1].hp, 1); // 4 - 3 = 1
    assert_eq!(r_b.state().players[2].hp, 3); // conducted 3 clamped -> 1!
}

#[test]
fn t1_compound_05_guding_blade_and_kylin_bow_do_not_trigger_on_chain_propagated_damage() {
    // Part A: GudingBlade adds +1 on origin Seat(1) (0 hand -> 2 Fire), conducts 2 Fire to chained Seat(2)
    // who ALSO has 0 hand -> GudingBlade must NOT fire a second time on propagated damage!
    let mut r_gd = ScenarioBuilder::new(2810)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 5, 5)
        .seat_hp(Seat(2), 5, 5)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::GudingBlade))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let fslash = find_hand_card(&r_gd, Seat(0), CardKind::FireSlash);
    r_gd.take_events();
    r_gd.act(Seat(0), use_card(fslash, vec![Seat(1)]));
    r_gd.act(Seat(1), Action::Pass);
    let _ = r_gd.expect_prompt(Seat(0));

    assert_eq!(r_gd.state().players[1].hp, 3); // 1 + 1 GudingBlade = 2
    assert_eq!(r_gd.state().players[2].hp, 3); // 2 conducted only (NOT 3!)
    let gd_triggers = r_gd
        .take_events()
        .iter()
        .filter(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    skill_id: SkillId::GudingBlade,
                    ..
                }
            )
        })
        .count();
    assert_eq!(gd_triggers, 1);

    // Part B: KylinBow hits chained Seat(1) (no horse), conducts to chained Seat(2) (wearing Chitu)
    // -> KylinBow must NOT prompt to discard Seat(2)'s horse on propagated damage!
    let mut r_kb = ScenarioBuilder::new(2811)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::KylinBow))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::Chitu))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ThunderSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let tslash = find_hand_card(&r_kb, Seat(0), CardKind::ThunderSlash);
    r_kb.act(Seat(0), use_card(tslash, vec![Seat(1)]));
    r_kb.act(Seat(1), Action::Pass);
    // Returns directly to PlayPhase with NO KylinBow prompt for Seat(2)'s Chitu!
    let back = r_kb.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_kb.state().players[1].hp, 3);
    assert_eq!(r_kb.state().players[2].hp, 3);
    assert!(
        r_kb.state()
            .zones
            .equip(Seat(2), EquipSlot::OffensiveHorse)
            .is_some()
    );
}

#[test]
fn t1_compound_06_axe_discards_own_silver_lion_after_eight_diagram_dodge_and_conducts_fire_chain() {
    // Wounded Seat(0) (2/4) has Axe + SilverLion, drinks Alcohol, FireSlashes chained Seat(1) (EightDiagram).
    // Seat(1) dodges via EightDiagram Red judge -> Seat(0) triggers Axe discarding 1 hand + own SilverLion:
    // - Seat(0) heals 2 -> 3 from SilverLion equip-zone loss
    // - Forced FireSlash deals 2 Fire to Seat(1)
    // - IronChain conducts 2 Fire to chained Seat(2) wearing VineArmor -> 2 + 1 = 3 Fire!
    let mut runner = ScenarioBuilder::new(2812)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 2, 4)
        .seat_hp(Seat(1), 5, 5)
        .seat_hp(Seat(2), 5, 5)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Axe))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc = find_hand_card(&runner, Seat(0), CardKind::Alcohol);
    let fslash = find_hand_card(&runner, Seat(0), CardKind::FireSlash);
    let spare_jink = find_hand_card(&runner, Seat(0), CardKind::Jink);
    let lion = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .unwrap();

    runner.act(Seat(0), use_card(alc, vec![]));
    runner.act(Seat(0), use_card(fslash, vec![Seat(1)]));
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
            cards: vec![spare_jink, lion],
        },
    );

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[0].hp, 3); // healed 2 -> 3 by losing SilverLion
    assert_eq!(runner.state().players[1].hp, 3); // 5 - 2 Fire
    assert_eq!(runner.state().players[2].hp, 2); // 5 - (2 conducted + 1 VineArmor) = 2
    assert!(!runner.state().players[1].chained);
    assert!(!runner.state().players[2].chained);
}

#[test]
fn t1_compound_07_collateral_triggers_wielder_fan_against_vine_armor_and_conducts_chain() {
    // Seat(0) uses Collateral(Seat(1), Seat(2)):
    // - Seat(1) equips Fan (range 4) and holds a Normal Slash; Seat(2) is chained & wears VineArmor; Seat(3) is chained.
    // - Seat(1) responds to Collateral with Normal Slash -> triggers Fan -> FireSlash!
    // - VineArmor adds +1 -> Seat(2) takes 2 Fire damage from source=Seat(1)!
    // - IronChain conducts 2 Fire damage to Seat(3) attributed to source=Seat(1)!
    let mut runner = ScenarioBuilder::new(2813)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(2), 5, 5)
        .seat_hp(Seat(3), 5, 5)
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Fan))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Collateral)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let collateral = find_hand_card(&runner, Seat(0), CardKind::Collateral);
    let slash1 = find_hand_card(&runner, Seat(1), CardKind::Slash);

    runner.act(Seat(0), use_card(collateral, vec![Seat(1), Seat(2)]));
    pass_nullify_window(&mut runner);
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![slash1],
            as_card: None,
            skill_id: None,
        },
    );
    // Fan triggers on Collateral-initiated Normal Slash!
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fan,
        },
    );
    runner.act(Seat(2), Action::Pass); // Pass Jink -> 2 Fire + conducts 2 Fire to Seat(3)!

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[2].hp, 3);
    assert_eq!(runner.state().players[3].hp, 3);
    assert_eq!(runner.state().players[1].slash_used_in_play, 0);
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(1), EquipSlot::Weapon)
            .is_some()
    );
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(1)),
            target: Seat(3),
            amount: 2,
            element: DamageElement::Fire,
        }
    )));
}

#[test]
fn t1_compound_08_skills_sealed_boundary_seals_optional_general_preserves_locked_and_equipment() {
    // M1 Tier 1 "封非锁定技边界" compound test:
    // Seat(0) has skills_sealed_until_turn_end = true with:
    // - HookLockedGeneralPrepare (General, Locked -> MUST STILL auto-fire, draws 1)
    // - HookOptionalGeneralPrepare (General, Optional -> MUST BE SEALED, no prompt!)
    // - HookOptionalEquipPrepare (Equipment, Optional -> MUST NOT BE SEALED, prompts and draws 1!)
    // - At Turn End, seal clears automatically so on Seat(0)'s next turn HookOptionalGeneralPrepare prompts again!
    let mut runner = ScenarioBuilder::new(2814)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_skills_sealed(Seat(0))
        .seat_extra_skill(Seat(0), SkillId::HookLockedGeneralPrepare)
        .seat_extra_skill(Seat(0), SkillId::HookOptionalGeneralPrepare)
        .seat_extra_skill(Seat(0), SkillId::HookOptionalEquipPrepare)
        .start_at(Seat(0), Phase::Prepare)
        .build();

    // Turn 1 Prepare: HookLockedGeneralPrepare auto-ran (hand 0 -> 1); HookOptionalGeneralPrepare was SEALED;
    // first prompt MUST be HookOptionalEquipPrepare!
    let p_equip = runner.expect_prompt(Seat(0));
    match &p_equip.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhasePrepareStart);
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::HookOptionalEquipPrepare);
        }
        other => panic!("expected ChooseTriggerSkill(HookOptionalEquipPrepare), got {other:?}"),
    }
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 1);
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::HookOptionalEquipPrepare,
        })
        .unwrap();

    // Seat(0) enters PlayPhase (drew 1 locked + 1 equip + 2 DrawPhase = 4 cards) and ends PlayPhase.
    let p_play0 = runner.expect_prompt(Seat(0));
    assert!(matches!(p_play0.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 4);
    runner.apply(Action::EndPlayPhase).unwrap();

    // Seat(0) Turn End clears `skills_sealed_until_turn_end`, so during Seat(1)'s Prepare
    // Seat(0) is unsealed and immediately prompted for `HookOptionalGeneralPrepare`!
    let p_unsealed = runner.expect_prompt(Seat(0));
    assert!(!runner.state().players[0].skills_sealed_until_turn_end);
    match &p_unsealed.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhasePrepareStart);
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::HookOptionalGeneralPrepare);
        }
        other => {
            panic!("expected unsealed HookOptionalGeneralPrepare after turn end, got {other:?}")
        }
    }
}

#[test]
fn t1_compound_09_active_turn_seat_dies_chained_as_origin_and_mid_chain_still_conducts() {
    // Part A: Chained active turn seat Seat(1) killed as origin by Lightning (3 Thunder) in JudgePhase.
    // Even though Seat(1) dies as active_turn_seat, chain conduction MUST still deal 3 Thunder to
    // chained Seat(2) and Seat(3), then unwind Seat(1)'s turn cleanly into Seat(2)'s turn.
    let mut r_origin = ScenarioBuilder::new(2815)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 2, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Lightning), None)
        .draw_pile_top(&[CardSpec::exact(
            CardKind::ThunderSlash,
            Suit::Spade,
            Rank::SEVEN,
        )])
        .start_at(Seat(1), Phase::Judge)
        .build();

    let lightning_id = r_origin.state().zones.judge_zone(Seat(1))[0].card_id;
    pass_nullify_window(&mut r_origin);
    // Seat(1) enters Dying from 3 Thunder -> all pass -> Seat(1) dies!
    r_origin.all_pass_current_window();

    // After chain conduction finishes and Seat(1)'s turn unwinds, Seat(2) enters PlayPhase!
    let next_prompt = r_origin.expect_prompt(Seat(2));
    assert!(matches!(next_prompt.kind, PromptKind::PlayPhase { .. }));
    assert!(!r_origin.state().players[1].alive);
    assert_eq!(r_origin.state().players[2].hp, 1); // 4 - 3 conducted Thunder!
    assert_eq!(r_origin.state().players[3].hp, 1); // 4 - 3 conducted Thunder!
    assert!(!r_origin.state().players[2].chained);
    assert!(!r_origin.state().players[3].chained);
    assert_eq!(
        r_origin.state().zones.zone_of(lightning_id),
        Zone::DiscardPile
    );
    assert!(r_origin.state().zones.processing_zone().is_empty());
    assert!(r_origin.state().verify_invariants().is_ok());

    // Part B: Active turn seat Seat(1) (1 HP, chained) uses FireSlash on chained Seat(2) (4 HP),
    // while Seat(3) (4 HP) is also chained.
    // Conduction starts from active_turn_seat Seat(1) -> Seat(1) takes 1 Fire and DIES mid-chain!
    // Remaining chained Seat(3) MUST STILL receive 1 Fire conduction, then Seat(1)'s turn unwinds cleanly!
    let mut r_mid = ScenarioBuilder::new(2816)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(1), Phase::Play)
        .build();

    let fslash = find_hand_card(&r_mid, Seat(1), CardKind::FireSlash);
    r_mid.act(Seat(1), use_card(fslash, vec![Seat(2)]));
    r_mid.act(Seat(2), Action::Pass); // Seat(2) takes 1 Fire -> conducts to Seat(1) first!
    // Seat(1) enters Dying from conducted 1 Fire -> all pass -> Seat(1) dies mid-chain!
    r_mid.all_pass_current_window();

    // Seat(3) MUST still have received 1 conducted Fire, then Seat(1)'s turn ends -> Seat(2) PlayPhase!
    let next_prompt_b = r_mid.expect_prompt(Seat(2));
    assert!(matches!(next_prompt_b.kind, PromptKind::PlayPhase { .. }));
    assert!(!r_mid.state().players[1].alive);
    assert_eq!(r_mid.state().players[2].hp, 3); // 4 - 1 origin Fire
    assert_eq!(r_mid.state().players[3].hp, 3); // 4 - 1 conducted Fire after Seat(1) died mid-chain!
    assert!(!r_mid.state().players[2].chained);
    assert!(!r_mid.state().players[3].chained);
    assert_eq!(r_mid.state().zones.zone_of(fslash), Zone::DiscardPile);
    assert!(r_mid.state().zones.processing_zone().is_empty());
    assert!(r_mid.state().verify_invariants().is_ok());
}
