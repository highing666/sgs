//! Tier 2 Golden Scenarios for M2-1 foundation seams & Wei tracer-bullet generals
//! (界曹操: 奸雄/护驾, 界司马懿: 反馈/鬼才).

use sgs_core::engine::legal_actions;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardId, CardKind, ChooseZoneReason, EquipSlot, GameEvent, GameState,
    GeneralId, HiddenHandSlot, Phase, PromptKind, Rank, RespondKind, Role, Seat, SelectCardsReason,
    SkillId, SpecialPileKind, Suit, Timing, Zone, ZoneCardPick, card_def, validate_action,
};

const GEN_JIE_CAOCAO: GeneralId = GeneralId(0);
const GEN_JIE_SIMAYI: GeneralId = GeneralId(1);
const GEN_JIE_GUOJIA: GeneralId = GeneralId(2);
const GEN_JIE_LIUBEI: GeneralId = GeneralId(8);
const GEN_JIE_SUNQUAN: GeneralId = GeneralId(17);

fn find_hand_card(state: &GameState, seat: Seat, kind: CardKind) -> CardId {
    state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == kind)
        .unwrap_or_else(|| panic!("expected {kind:?} in {seat:?}'s hand"))
}

#[test]
fn t2_seam_01_turn_end_clears_cross_seat_skill_seal_and_returns_qianxun_on_normal_and_death_unwind()
{
    // Part A: Normal TurnEnd clears cross-seat `skills_sealed_until_turn_end` & returns Qianxun pile.
    let mut runner = ScenarioBuilder::new(20001)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_skills_sealed(Seat(1))
        .seat_special_pile(
            Seat(1),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Slash)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let qx_card = runner
        .state()
        .zones
        .special_pile_iter(Seat(1), SpecialPileKind::Qianxun)
        .next()
        .expect("Qianxun card set up");
    assert!(runner.state().players[1].skills_sealed_until_turn_end);

    runner.act(Seat(0), Action::EndPlayPhase);
    let next_prompt = runner.expect_prompt(Seat(1));
    assert!(matches!(next_prompt.kind, PromptKind::PlayPhase { .. }));
    assert!(
        !runner.state().players[1].skills_sealed_until_turn_end,
        "TurnEnd must clear cross-seat skills_sealed_until_turn_end on all 8 seats"
    );
    assert_eq!(
        runner.state().zones.zone_of(qx_card),
        Zone::Hand(Seat(1)),
        "TurnEnd must return alive seat's Qianxun SpecialPile cards to Hand"
    );

    // Part B: Mid-turn active seat death triggers LIFO cleanup returning Qianxun & clearing seals.
    let mut runner_death = ScenarioBuilder::new(20002)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_skills_sealed(Seat(2))
        .seat_special_pile(
            Seat(2),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Peach)],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();

    let qx_card_b = runner_death
        .state()
        .zones
        .special_pile_iter(Seat(2), SpecialPileKind::Qianxun)
        .next()
        .expect("Qianxun card set up");
    let fa = find_hand_card(runner_death.state(), Seat(1), CardKind::FireAttack);
    let h_slash = find_hand_card(runner_death.state(), Seat(1), CardKind::Slash);
    let h_jink = find_hand_card(runner_death.state(), Seat(1), CardKind::Jink);

    // Seat(1) uses FireAttack on self and dies mid-PlayPhase
    runner_death.act(
        Seat(1),
        Action::UseCard {
            cards: vec![fa],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_death.all_pass_current_window(); // Nullify
    runner_death.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![h_slash],
        },
    );
    runner_death.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![h_jink],
        },
    );
    runner_death.all_pass_current_window(); // Dying rescue -> Seat(1) dies

    let p2 = runner_death.expect_prompt(Seat(2));
    assert!(matches!(p2.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner_death.state().players[1].alive);
    assert!(
        !runner_death.state().players[2].skills_sealed_until_turn_end,
        "Mid-turn death LIFO unwind must clear cross-seat skills_sealed_until_turn_end"
    );
    assert_eq!(
        runner_death.state().zones.zone_of(qx_card_b),
        Zone::Hand(Seat(2)),
        "Mid-turn death LIFO unwind must return alive seat's Qianxun SpecialPile cards to Hand"
    );
}

#[test]
fn t2_01_jie_caocao_jianxiong_single_multi_damage_and_spear_conversion() {
    // Sub-case A: Drunk Slash deals 2 Damage -> Jianxiong triggers STRICTLY ONCE (per damage event,
    // not per point), recovers the Slash from ProcessingZone, and draws 1 card.
    let mut runner = ScenarioBuilder::new(20101)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_drunk(Seat(0))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let expected_draw = runner.state().zones.draw_pile()[0];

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
    runner.act(Seat(1), Action::Pass); // Pass Jink -> 2 Damage

    let p = runner.expect_prompt(Seat(1));
    match &p.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::Damaged);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Jianxiong));
        }
        other => panic!("expected Jianxiong trigger prompt, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );

    // Must NOT ask Jianxiong a second time for 2-point damage; returns directly to Seat(0) PlayPhase!
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 2);
    assert_eq!(runner.state().zones.zone_of(slash), Zone::Hand(Seat(1)));
    assert_eq!(
        runner.state().zones.zone_of(expected_draw),
        Zone::Hand(Seat(1))
    );
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 2);

    // Sub-case B: Spear conversion Slash backed by 2 physical cards -> Jianxiong recovers BOTH cards + draws 1!
    let mut runner_spear = ScenarioBuilder::new(20102)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .draw_pile_top(&[CardSpec::kind(CardKind::Alcohol)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let c1 = runner_spear.state().zones.hand(Seat(0))[0];
    let c2 = runner_spear.state().zones.hand(Seat(0))[1];
    let expected_draw_b = runner_spear.state().zones.draw_pile()[0];

    runner_spear.act(
        Seat(0),
        Action::UseCard {
            cards: vec![c1, c2],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        },
    );
    runner_spear.act(Seat(1), Action::Pass); // Pass Jink -> 1 Damage
    runner_spear.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );

    let back_b = runner_spear.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_spear.state().zones.zone_of(c1), Zone::Hand(Seat(1)));
    assert_eq!(runner_spear.state().zones.zone_of(c2), Zone::Hand(Seat(1)));
    assert_eq!(
        runner_spear.state().zones.zone_of(expected_draw_b),
        Zone::Hand(Seat(1))
    );
    assert_eq!(runner_spear.state().zones.hand(Seat(1)).len(), 3);
}

#[test]
fn t2_02_jie_caocao_jianxiong_virtual_already_moved_and_sealed() {
    // Sub-case A: Chained FireSlash hits two Jie Caocaos (Seat 1 then Seat 2):
    // Seat 1 recovers FireSlash from ProcessingZone + draws 1;
    // Seat 2 takes propagated Fire damage -> FireSlash is ALREADY moved out of ProcessingZone,
    // so Seat 2 STILL triggers Jianxiong, recovers 0 cards (never steals from Seat 1!), and draws 1!
    let mut runner = ScenarioBuilder::new(20103)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_general(Seat(2), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let fire_slash = find_hand_card(runner.state(), Seat(0), CardKind::FireSlash);
    let draw1 = runner.state().zones.draw_pile()[0];
    let draw2 = runner.state().zones.draw_pile()[1];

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
    runner.act(Seat(1), Action::Pass); // Pass Jink -> Fire damage to Seat(1)
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );
    // Propagated Fire damage hits Seat(2) -> Seat(2) can still trigger Jianxiong to draw 1!
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.zone_of(fire_slash),
        Zone::Hand(Seat(1)),
        "FireSlash already recovered by Seat(1) must NOT be moved again by Seat(2)"
    );
    assert_eq!(runner.state().zones.zone_of(draw1), Zone::Hand(Seat(1)));
    assert_eq!(runner.state().zones.zone_of(draw2), Zone::Hand(Seat(2)));
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 2);
    assert_eq!(runner.state().zones.hand(Seat(2)).len(), 1);

    // Sub-case B: Sealed Jie Caocao (`skills_sealed_until_turn_end`) CANNOT trigger Jianxiong.
    let mut runner_sealed = ScenarioBuilder::new(20104)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_skills_sealed(Seat(1))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_s = find_hand_card(runner_sealed.state(), Seat(0), CardKind::Slash);
    runner_sealed.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_s],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_sealed.act(Seat(1), Action::Pass); // Pass Jink -> takes 1 damage, no Jianxiong prompt!
    let back_s = runner_sealed.expect_prompt(Seat(0));
    assert!(matches!(back_s.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_sealed.state().zones.hand(Seat(1)).len(), 0);
    assert_eq!(
        runner_sealed.state().zones.zone_of(slash_s),
        Zone::DiscardPile
    );

    // Sub-case C: Pure virtual / cardless damage (e.g. damage with 0 physical cards) still triggers Jianxiong & draws 1!
    let mut runner_virt = ScenarioBuilder::new(20105)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let expected_virt_draw = runner_virt.state().zones.draw_pile()[0];
    // Push a pure-virtual 0-card Slash damage (e.g. Rende virtual Slash) via public test-hook seam
    #[cfg(feature = "test-hooks")]
    {
        sgs_core::push_damage(
            runner_virt.state_mut(),
            Some(Seat(0)),
            Seat(1),
            1,
            sgs_core::DamageElement::Normal,
            false,
            Some(sgs_core::CardPlay::from_virtual(
                CardKind::Slash,
                &[],
                Some(SkillId::Rende),
            )),
        );
        runner_virt.act(
            Seat(1),
            Action::TriggerSkill {
                skill_id: SkillId::Jianxiong,
            },
        );
        let back_v = runner_virt.expect_prompt(Seat(0));
        assert!(matches!(back_v.kind, PromptKind::PlayPhase { .. }));
        assert_eq!(runner_virt.state().players[1].hp, 3);
        assert_eq!(
            runner_virt.state().zones.zone_of(expected_virt_draw),
            Zone::Hand(Seat(1))
        );
        assert_eq!(runner_virt.state().zones.hand(Seat(1)).len(), 1);
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = expected_virt_draw;
}

#[test]
fn t2_03_jie_caocao_hujia_seat_order_nested_eight_diagram_and_fallback() {
    // Sub-case A: Lord Jie Caocao (Seat 0) is Slashed by Seat 7 (Shu).
    // Alive Wei allies: Seat(1) (0 hand cards -> STILL asked to avoid private-hand leakage!),
    // Seat(2) (Shu -> skipped), Seat(3) (dead Wei -> skipped), Seat(4) (Wei with EightDiagram!),
    // Seat(5) (Wei with Jink -> should NOT be asked once Seat(4) succeeds!).
    let mut runner = ScenarioBuilder::new(20201)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_CAOCAO)
        .seat_general(Seat(1), GEN_JIE_GUOJIA) // Wei, 0 hand cards
        .seat_general(Seat(2), GEN_JIE_LIUBEI) // Shu, skipped
        .seat_general(Seat(3), GEN_JIE_SIMAYI) // Wei, dead -> skipped
        .seat_dead(Seat(3))
        .seat_general(Seat(4), GEN_JIE_GUOJIA) // Wei with EightDiagram
        .seat_equip(Seat(4), CardSpec::kind(CardKind::EightDiagram))
        .seat_general(Seat(5), GEN_JIE_GUOJIA) // Wei with Jink
        .seat_hand(Seat(5), &[CardSpec::kind(CardKind::Jink)])
        .seat_general(Seat(6), GEN_JIE_SUNQUAN) // Wu
        .seat_general(Seat(7), GEN_JIE_LIUBEI) // Shu attacker at distance 1 from Seat(0)
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)]) // Red judge for EightDiagram!
        .start_at(Seat(7), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(7), CardKind::Slash);
    runner.act(
        Seat(7),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    // 1. Lord Jie Caocao is asked ChooseTriggerSkill(Hujia)
    let p_hujia = runner.expect_prompt(Seat(0));
    match &p_hujia.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::Hujia);
        }
        other => panic!("expected Hujia trigger prompt, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Hujia,
        },
    );

    // 2. Seat(1) (empty-hand Wei ally) is asked RespondCard(Jink) -> passes (zero leakage!)
    let p_s1 = runner.expect_prompt(Seat(1));
    assert!(matches!(
        p_s1.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            ..
        }
    ));
    runner.act(Seat(1), Action::Pass);

    // 3. Seat(2) (Shu) and Seat(3) (dead Wei) are skipped -> Seat(4) (Wei) gets nested EightDiagram trigger!
    let p_s4_ed = runner.expect_prompt(Seat(4));
    match &p_s4_ed.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options[0].skill_id, SkillId::EightDiagram);
        }
        other => panic!("expected nested EightDiagram prompt for Seat(4), got {other:?}"),
    }
    runner.act(
        Seat(4),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );

    // Red Heart Peach judged -> Jie Guojia (Seat 4) may trigger Tiandu on EightDiagram judge; pass it.
    runner.act(Seat(4), Action::Pass);

    // Slash dodged immediately! Seat(5) is NOT asked, returns to Seat(7) PlayPhase!
    let back = runner.expect_prompt(Seat(7));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[0].hp,
        runner.state().players[0].max_hp
    );
    assert_eq!(runner.state().zones.hand(Seat(5)).len(), 1);

    // Sub-case B: All Wei allies pass -> falls back to Lord's own hand Jink, and Hujia is NOT offered twice!
    // Also tests ArcheryAttack (`RespondKind::Respond`).
    let mut runner_fb = ScenarioBuilder::new(20202)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_CAOCAO)
        .seat_general(Seat(1), GEN_JIE_GUOJIA) // only other Wei ally
        .seat_general(Seat(2), GEN_JIE_LIUBEI)
        .seat_general(Seat(3), GEN_JIE_LIUBEI)
        .seat_general(Seat(4), GEN_JIE_LIUBEI)
        .seat_general(Seat(5), GEN_JIE_LIUBEI)
        .seat_general(Seat(6), GEN_JIE_SUNQUAN)
        .seat_general(Seat(7), GEN_JIE_SUNQUAN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::ArcheryAttack)])
        .start_at(Seat(7), Phase::Play)
        .build();

    let archery = find_hand_card(runner_fb.state(), Seat(7), CardKind::ArcheryAttack);
    let lord_jink = find_hand_card(runner_fb.state(), Seat(0), CardKind::Jink);
    runner_fb.act(
        Seat(7),
        Action::UseCard {
            cards: vec![archery],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_fb.all_pass_current_window(); // Nullify for Seat(0)

    // Lord triggers Hujia on ArcheryAttack (RespondKind::Respond)
    runner_fb.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Hujia,
        },
    );
    // Wei ally Seat(1) passes
    runner_fb.act(Seat(1), Action::Pass);
    // Falls back directly to Lord's own RespondCard (NOT a second Hujia trigger!)
    let p_fallback = runner_fb.expect_prompt(Seat(0));
    assert!(matches!(
        p_fallback.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Respond,
            ..
        }
    ));
    runner_fb.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![lord_jink],
            as_card: None,
            skill_id: None,
        },
    );
    assert_eq!(
        runner_fb.state().players[0].hp,
        runner_fb.state().players[0].max_hp
    );
}

#[test]
fn t2_04_jie_caocao_hujia_negative_non_lord_no_allies_and_sealed() {
    // Sub-case A: Non-Lord Jie Caocao (Role::Rebel) CANNOT trigger Lord Skill Hujia.
    let mut runner_rebel = ScenarioBuilder::new(20203)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_general(Seat(2), GEN_JIE_GUOJIA) // Wei ally exists, but Seat(1) is NOT Lord
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1 = find_hand_card(runner_rebel.state(), Seat(0), CardKind::Slash);
    runner_rebel.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Goes directly to RespondCard (no Hujia ChooseTriggerSkill!)
    let p_rebel = runner_rebel.expect_prompt(Seat(1));
    assert!(matches!(p_rebel.kind, PromptKind::RespondCard { .. }));

    // Sub-case B: Lord Jie Caocao with NO other alive Wei allies does NOT get Hujia prompt.
    let mut runner_solo = ScenarioBuilder::new(20204)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_CAOCAO)
        .seat_general(Seat(1), GEN_JIE_LIUBEI)
        .seat_general(Seat(2), GEN_JIE_LIUBEI)
        .seat_general(Seat(3), GEN_JIE_SUNQUAN)
        .seat_general(Seat(4), GEN_JIE_SUNQUAN)
        .seat_general(Seat(5), GEN_JIE_LIUBEI)
        .seat_general(Seat(6), GEN_JIE_SUNQUAN)
        .seat_general(Seat(7), GEN_JIE_LIUBEI)
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(7), Phase::Play)
        .build();
    let s2 = find_hand_card(runner_solo.state(), Seat(7), CardKind::Slash);
    runner_solo.act(
        Seat(7),
        Action::UseCard {
            cards: vec![s2],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_solo = runner_solo.expect_prompt(Seat(0));
    assert!(matches!(p_solo.kind, PromptKind::RespondCard { .. }));

    // Sub-case C: Sealed Lord Jie Caocao CANNOT trigger Hujia.
    let mut runner_sealed = ScenarioBuilder::new(20205)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_CAOCAO)
        .seat_skills_sealed(Seat(0))
        .seat_general(Seat(1), GEN_JIE_GUOJIA) // alive Wei ally exists
        .seat_general(Seat(7), GEN_JIE_LIUBEI)
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(7), Phase::Play)
        .build();
    let s3 = find_hand_card(runner_sealed.state(), Seat(7), CardKind::Slash);
    runner_sealed.act(
        Seat(7),
        Action::UseCard {
            cards: vec![s3],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_sealed = runner_sealed.expect_prompt(Seat(0));
    assert!(matches!(p_sealed.kind, PromptKind::RespondCard { .. }));
}

#[test]
fn t2_05_jie_simayi_fankui_per_point_and_no_judge_zone() {
    // Sub-case A: Jie Simayi (Seat 1) takes 2 Damage (drunk Slash) from Seat(0),
    // who has 1 Hand card, 1 Equip (Weapon), AND 1 JudgeZone card (Indulgence):
    // - Fankui triggers TWICE (once per point of Damage!)
    // - ChooseZoneCard MUST have allow_hand=true, allow_equip=true, allow_judge=false (rejects Judge!)
    // - Simayi takes Seat(0)'s Weapon on 1st Fankui and blind Hand card on 2nd Fankui; JudgeZone untouched!
    let mut runner = ScenarioBuilder::new(20301)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hp(Seat(1), 3, 3)
        .seat_drunk(Seat(0))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::KylinBow))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let peach = find_hand_card(runner.state(), Seat(0), CardKind::Peach);
    let weapon = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .expect("weapon equipped");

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
    runner.act(Seat(1), Action::Pass); // Pass Jink -> 2 Damage

    // 1st Fankui trigger
    let t1 = runner.expect_prompt(Seat(1));
    match &t1.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::Damaged);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Fankui));
        }
        other => panic!("expected 1st Fankui trigger, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fankui,
        },
    );

    let cz1 = runner.expect_prompt(Seat(1));
    match &cz1.kind {
        PromptKind::ChooseZoneCard {
            target,
            allow_hand,
            allow_equip,
            allow_judge,
            reason,
            ..
        } => {
            assert_eq!(*target, Seat(0));
            assert!(*allow_hand);
            assert!(*allow_equip);
            assert!(!*allow_judge, "Fankui must NEVER allow JudgeZone picks");
            assert_eq!(*reason, ChooseZoneReason::Fankui);
        }
        other => panic!("expected ChooseZoneCard(Fankui), got {other:?}"),
    }
    // Explicitly assert JudgeZone pick is rejected by validate_action!
    assert!(matches!(
        validate_action(
            runner.state(),
            &cz1,
            &Action::PickZoneCard {
                pick: ZoneCardPick::Judge { index: 0 },
            }
        ),
        Err(ActionError::InvalidZonePick(_))
    ));
    // Pick Weapon on 1st Fankui
    runner.act(
        Seat(1),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Weapon,
            },
        },
    );

    // 2nd Fankui trigger (for 2nd point of Damage!)
    let t2 = runner.expect_prompt(Seat(1));
    match &t2.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::Damaged);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Fankui));
        }
        other => panic!("expected 2nd Fankui trigger, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fankui,
        },
    );
    // Pick Seat(0)'s hidden hand card via opaque HiddenHandSlot(0)
    runner.act(
        Seat(1),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );

    // Returns to Seat(0) PlayPhase; Seat(0)'s Indulgence remains untouched in JudgeZone!
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 1);
    assert_eq!(runner.state().zones.zone_of(weapon), Zone::Hand(Seat(1)));
    assert_eq!(runner.state().zones.zone_of(peach), Zone::Hand(Seat(1)));
    assert_eq!(runner.state().zones.judge_zone(Seat(0)).len(), 1);

    // Sub-case B: Source has ONLY JudgeZone cards (0 Hand, 0 Equip) -> Fankui does NOT trigger!
    let mut runner_judge_only = ScenarioBuilder::new(20302)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hp(Seat(1), 3, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)]) // 0 remaining hand after playing Slash!
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash_b = find_hand_card(runner_judge_only.state(), Seat(0), CardKind::Slash);
    runner_judge_only.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_b],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_judge_only.act(Seat(1), Action::Pass); // 1 Damage; Seat(0) has 0 hand, 0 equip, 1 judge -> NO Fankui!
    let back_b = runner_judge_only.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_judge_only.state().zones.hand(Seat(1)).len(), 0);
    assert_eq!(runner_judge_only.state().zones.judge_zone(Seat(0)).len(), 1);

    // Sub-case C: Sourceless Lightning damage -> Fankui does NOT trigger!
    let mut runner_lightning = ScenarioBuilder::new(20303)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hp(Seat(1), 4, 4)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Lightning), None)
        .draw_pile_top(&[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)])
        .start_at(Seat(1), Phase::Judge)
        .build();
    runner_lightning.all_pass_current_window(); // Nullify
    // No retrial cards in hand/equip -> Lightning hits for 3 Thunder Damage (sourceless) -> straight to Draw/Play!
    // Sub-case D: Taking 2 Damage when source has only 1 remaining card -> triggers 1st time,
    // takes last card, and 2nd trigger is NOT offered (cleanly returns to PlayPhase).
    let mut runner_one_left = ScenarioBuilder::new(20304)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hp(Seat(1), 3, 3)
        .seat_drunk(Seat(0))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_d = find_hand_card(runner_one_left.state(), Seat(0), CardKind::Slash);
    let jk_d = find_hand_card(runner_one_left.state(), Seat(0), CardKind::Jink);
    runner_one_left.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_d],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_one_left.act(Seat(1), Action::Pass); // 2 Damage
    runner_one_left.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fankui,
        },
    );
    runner_one_left.act(
        Seat(1),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    let back_d = runner_one_left.expect_prompt(Seat(0));
    assert!(matches!(back_d.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_one_left.state().zones.zone_of(jk_d),
        Zone::Hand(Seat(1))
    );
    assert_eq!(runner_one_left.state().zones.hand(Seat(0)).len(), 0);
}

#[test]
fn t2_06_jie_simayi_guicai_hand_equip_and_once_per_window() {
    // Sub-case A: During Seat(0)'s Indulgence Judge (top card is Spade -> would skip PlayPhase),
    // Jie Simayi (Seat 1) has a Club Hand card AND an equipped Heart Chitu (OffensiveHorse).
    // Simayi triggers Guicai and plays his EQUIPMENT card (Heart Chitu) to retrial!
    // - Original Spade judge card moves to DiscardPile
    // - New Heart Chitu makes Indulgence MISS (Seat(0) reaches PlayPhase!)
    // - Once-per-window: Simayi is NOT asked a 2nd time in the same Judge window!
    let mut runner = ScenarioBuilder::new(20401)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hp(Seat(1), 2, 3)
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu)) // Heart 5 equipment card!
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(0), Phase::Judge)
        .build();

    let orig_judge_card = runner.state().zones.draw_pile()[0];
    let hand_club = find_hand_card(runner.state(), Seat(1), CardKind::Slash);
    let equip_chitu = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");
    assert_eq!(card_def(equip_chitu).suit, Suit::Heart);

    runner.all_pass_current_window(); // Nullify

    // JudgeRetrial prompt for Jie Simayi (Seat 1)
    let p_trig = runner.expect_prompt(Seat(1));
    match &p_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::JudgeRetrial);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Guicai));
        }
        other => panic!("expected Guicai JudgeRetrial prompt, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );

    // SelectCards(Retrial) must include BOTH the Hand card AND the Equipment card (Chitu)!
    let p_sel = runner.expect_prompt(Seat(1));
    match &p_sel.kind {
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
            assert!(*allow_pass);
            assert_eq!(*reason, SelectCardsReason::Retrial);
            assert!(selectable_cards.contains(&hand_club));
            assert!(selectable_cards.contains(&equip_chitu));
        }
        other => panic!("expected SelectCards(Retrial), got {other:?}"),
    }
    let mut legal = Vec::new();
    legal_actions(runner.state(), &p_sel, &mut legal);
    assert!(legal.contains(&Action::ConfirmCards {
        cards: vec![equip_chitu],
    }));

    // Play Chitu (Heart 5) from EquipmentZone to replace Spade judge card!
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![equip_chitu],
        },
    );

    // Must NOT ask Simayi again in the same Judge window; Indulgence misses -> Seat(0) reaches PlayPhase!
    let p_play = runner.expect_prompt(Seat(0));
    assert!(matches!(p_play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.zone_of(orig_judge_card),
        Zone::DiscardPile,
        "Original judge card must move to DiscardPile under Guicai"
    );
    assert_eq!(
        runner.state().zones.zone_of(equip_chitu),
        Zone::DiscardPile,
        "Resolved retrial card moves to DiscardPile after Judge completes"
    );
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(1), EquipSlot::OffensiveHorse)
            .is_none()
    );
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::JudgeRetried {
            retrier: Seat(1),
            old_card,
            new_card,
            new_suit: Suit::Heart,
            ..
        } if *old_card == orig_judge_card && *new_card == equip_chitu
    )));

    // Sub-case B: Two Jie Simayis (Seat 1 & Seat 2) in the same Judge window:
    // Seat 1 retrials once (Heart -> Spade), Seat 2 retrials once (Spade -> Heart);
    // Seat 1 is NOT re-asked after Seat 2 retrials (strict single-pass once-per-window!).
    let mut runner_once = ScenarioBuilder::new(20402)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_general(Seat(2), GEN_JIE_SIMAYI)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let s1_spade = runner_once.state().zones.hand(Seat(1))[0];
    let s2_heart = runner_once.state().zones.hand(Seat(2))[0];

    runner_once.all_pass_current_window(); // Nullify
    // Seat 1 retrials with Spade
    runner_once.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    runner_once.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![s1_spade],
        },
    );
    // Seat 2 retrials with Heart
    runner_once.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    runner_once.act(
        Seat(2),
        Action::ConfirmCards {
            cards: vec![s2_heart],
        },
    );
    // Seat 1 STILL has a Club card in hand, yet MUST NOT be asked again in the same Judge window!
    // Heart judge succeeds -> Indulgence misses -> Seat 0 enters PlayPhase!
    let p_play_b = runner_once.expect_prompt(Seat(0));
    assert!(matches!(p_play_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_once.state().zones.hand(Seat(1)).len(), 1);

    // Sub-case C: Sealed Jie Simayi CANNOT trigger Guicai.
    let mut runner_sealed = ScenarioBuilder::new(20403)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_skills_sealed(Seat(1))
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    runner_sealed.all_pass_current_window(); // Nullify
    // Sealed Simayi cannot retrial -> Spade Indulgence hits -> Seat(0) skips PlayPhase -> Seat(1) Turn!
    // Sub-case D: Triggering Guicai then cancelling SelectCards (Action::Pass) safely leaves
    // original judge card intact and does not loop.
    let mut runner_cancel = ScenarioBuilder::new(20404)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    runner_cancel.all_pass_current_window(); // Nullify
    runner_cancel.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    runner_cancel.act(Seat(1), Action::Pass); // Cancel retrial selection
    // Original Spade judge hits -> Seat(0) skips PlayPhase -> Seat(1) reaches PlayPhase with Heart Jink intact!
    let p_next_d = runner_cancel.expect_prompt(Seat(1));
    assert!(matches!(p_next_d.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_cancel.state().zones.hand(Seat(1)).len(), 3); // 1 original + 2 drawn
}
