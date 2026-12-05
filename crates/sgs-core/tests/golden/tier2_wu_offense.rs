//! Tier 2 Golden Scenarios for M2-5 Wu offense 5 generals
//! (界孙权: 制衡/救援, 界甘宁: 奇袭/奋威, 界黄盖: 苦肉/诈降, 界周瑜: 英姿/反间, 界大乔: 国色/流离).

use sgs_core::engine::legal_actions;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardId, CardKind, ChooseOptionReason, EquipSlot, GameEvent, GameState,
    GeneralId, HiddenHandSlot, Phase, PromptKind, Role, Seat, SelectCardsReason,
    SelectTargetsReason, SkillId, Suit, Timing, Zone, ZoneCardPick, card_def, validate_action,
};

const GEN_JIE_CAOCAO: GeneralId = GeneralId(0);
const GEN_JIE_LIUBEI: GeneralId = GeneralId(8);
const GEN_ZHUGELIANG: GeneralId = GeneralId(13);
const GEN_JIE_SUNQUAN: GeneralId = GeneralId(17);
const GEN_JIE_GANNING: GeneralId = GeneralId(18);
const GEN_JIE_HUANGGAI: GeneralId = GeneralId(19);
const GEN_JIE_ZHOUYU: GeneralId = GeneralId(20);
const GEN_JIE_DAQIAO: GeneralId = GeneralId(21);

fn find_hand_card(state: &GameState, seat: Seat, kind: CardKind) -> CardId {
    state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == kind)
        .unwrap_or_else(|| panic!("expected {kind:?} in {seat:?}'s hand"))
}

// =============================================================================
// 1. 界孙权 (Zhiheng / Jiuyuan)
// =============================================================================

#[test]
fn t2_wu_01_jie_sunquan_zhiheng_full_hand_bonus_empty_hand_equip_and_combinatorial_validate() {
    // Sub-case A: Discard ALL hand cards (2 hand cards, >= 1 initial hand) -> draw 2 + 1 = 3 cards,
    // and once-per-PlayPhase quota rejects a second Zhiheng.
    let mut runner = ScenarioBuilder::new(25001)
        .seat_general(Seat(0), GEN_JIE_SUNQUAN)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Alcohol),
            CardSpec::kind(CardKind::ExNihilo),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let h0 = runner.state().zones.hand(Seat(0))[0];
    let h1 = runner.state().zones.hand(Seat(0))[1];
    let equip_horse = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("horse equipped");

    let p = runner.expect_prompt(Seat(0));
    match &p.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Zhiheng),
                "Zhiheng must be listed in PlayPhase usable_skills"
            );
        }
        other => panic!("expected PlayPhase prompt, got {other:?}"),
    }

    // Reject empty card list & non-owned card
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Zhiheng,
                cards: vec![],
                targets: vec![],
                option: None,
            }
        )
        .is_err()
    );

    // Discard both hand cards (keep horse) -> full hand discarded => draws 2 + 1 = 3
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Zhiheng,
            cards: vec![h0, h1],
            targets: vec![],
            option: None,
        },
    );

    let p_after = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 3);
    assert_eq!(
        runner.state().zones.zone_of(equip_horse),
        Zone::EquipmentZone(Seat(0), EquipSlot::OffensiveHorse)
    );
    assert_eq!(runner.state().zones.zone_of(h0), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(h1), Zone::DiscardPile);

    // Second Zhiheng in the same PlayPhase MUST be rejected
    let new_h0 = runner.state().zones.hand(Seat(0))[0];
    assert!(matches!(
        validate_action(
            runner.state(),
            &p_after,
            &Action::UseActiveSkill {
                skill_id: SkillId::Zhiheng,
                cards: vec![new_h0],
                targets: vec![],
                option: None,
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Zhiheng))
    ));

    // Sub-case B: Empty hand (0 hand cards) + discard 1 Equipment card -> draws ONLY 1 (NO +1 bonus!).
    let mut runner_empty = ScenarioBuilder::new(25002)
        .seat_general(Seat(0), GEN_JIE_SUNQUAN)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let weapon = runner_empty
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .expect("weapon equipped");
    assert_eq!(runner_empty.state().zones.hand(Seat(0)).len(), 0);

    runner_empty.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Zhiheng,
            cards: vec![weapon],
            targets: vec![],
            option: None,
        },
    );
    let _ = runner_empty.expect_prompt(Seat(0));
    assert_eq!(
        runner_empty.state().zones.hand(Seat(0)).len(),
        1,
        "empty hand + discarding equip must NOT grant the +1 extra draw"
    );
    assert_eq!(
        runner_empty.state().zones.zone_of(weapon),
        Zone::DiscardPile
    );

    // Sub-case C: Combinatorial window — 5 hand cards + 1 equip:
    // - `legal_actions` emits a bounded deterministic representative set (<= 16 Zhiheng actions)
    //   including the full-hand discard subset;
    // - `validate_action` & `apply_action` accept an arbitrary non-enumerated 3-card subset [c1, c3, eq].
    let mut runner_combo = ScenarioBuilder::new(25003)
        .seat_general(Seat(0), GEN_JIE_SUNQUAN)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .start_at(Seat(0), Phase::Play)
        .build();

    let hand = runner_combo.state().zones.hand(Seat(0)).to_vec();
    let armor = runner_combo
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .expect("armor equipped");
    let p_combo = runner_combo.expect_prompt(Seat(0));

    let mut actions = Vec::new();
    legal_actions(runner_combo.state(), &p_combo, &mut actions);
    let zhiheng_actions: Vec<&Action> = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseActiveSkill {
                    skill_id: SkillId::Zhiheng,
                    ..
                }
            )
        })
        .collect();
    assert!(!zhiheng_actions.is_empty());
    assert!(
        zhiheng_actions.len() <= 16,
        "Zhiheng legal_actions must be bounded <= 16, got {}",
        zhiheng_actions.len()
    );
    for a in &zhiheng_actions {
        assert!(
            validate_action(runner_combo.state(), &p_combo, a).is_ok(),
            "every enumerated Zhiheng action must validate: {a:?}"
        );
    }

    // Submit arbitrary subset [hand[1], hand[3], armor] (partial hand -> draws exactly 3)
    let arbitrary = Action::UseActiveSkill {
        skill_id: SkillId::Zhiheng,
        cards: vec![hand[1], hand[3], armor],
        targets: vec![],
        option: None,
    };
    assert!(validate_action(runner_combo.state(), &p_combo, &arbitrary).is_ok());
    runner_combo.act(Seat(0), arbitrary);
    let _ = runner_combo.expect_prompt(Seat(0));
    // Started with 5 hand cards, discarded 2 hand + 1 equip (3 total, partial hand) -> 5 - 2 + 3 = 6
    assert_eq!(runner_combo.state().zones.hand(Seat(0)).len(), 6);
    assert_eq!(runner_combo.state().zones.zone_of(armor), Zone::DiscardPile);
}

#[test]
fn t2_wu_02_jie_sunquan_jiuyuan_wu_dying_peach_heals_two_and_negatives() {
    // Sub-case A: Lord Jie Sunquan (Seat 0) at 1 HP takes 2 Damage (drunk Slash -> hp = -1).
    // Wu ally (Seat 1, Jie Ganning) uses 1 Peach -> Jiuyuan (+1) heals 2 HP (-1 -> +1), rescuing with 1 Peach!
    // Also verify Locked Skill works even while Sunquan has skills_sealed_until_turn_end!
    let mut runner = ScenarioBuilder::new(25004)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_SUNQUAN)
        .seat_hp(Seat(0), 1, 5)
        .seat_skills_sealed(Seat(0))
        .seat_general(Seat(1), GEN_JIE_GANNING) // Wu ally
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_general(Seat(7), GEN_JIE_LIUBEI) // Shu attacker at distance 1
        .seat_drunk(Seat(7))
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(7), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(7), CardKind::Slash);
    let wu_peach = find_hand_card(runner.state(), Seat(1), CardKind::Peach);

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
    runner.act(Seat(0), Action::Pass); // Pass Jink -> 2 Damage -> hp = -1 -> Dying
    runner.act(Seat(7), Action::Pass); // Seat(7) passes Dying
    runner.act(Seat(0), Action::Pass); // Seat(0) passes Dying
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![wu_peach],
            as_card: None,
            skill_id: None,
        },
    );

    let back = runner.expect_prompt(Seat(7));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert!(runner.state().players[0].alive);
    assert_eq!(
        runner.state().players[0].hp,
        1,
        "Wu ally Peach on dying Lord Jie Sunquan at -1 HP must heal 2 HP to 1 HP"
    );

    // Sub-case B: Clamped at max_hp (hp=0, max_hp=1 -> Wu ally Peach heals 1, not 2).
    let mut runner_cap = ScenarioBuilder::new(25005)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_SUNQUAN)
        .seat_hp(Seat(0), 1, 1)
        .seat_general(Seat(1), GEN_JIE_GANNING) // Wu ally
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(7), Phase::Play)
        .build();

    let sl_cap = find_hand_card(runner_cap.state(), Seat(7), CardKind::Slash);
    let p_cap = find_hand_card(runner_cap.state(), Seat(1), CardKind::Peach);
    runner_cap.act(
        Seat(7),
        Action::UseCard {
            cards: vec![sl_cap],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_cap.act(Seat(0), Action::Pass);
    runner_cap.act(Seat(7), Action::Pass);
    runner_cap.act(Seat(0), Action::Pass);
    runner_cap.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![p_cap],
            as_card: None,
            skill_id: None,
        },
    );
    let _ = runner_cap.expect_prompt(Seat(7));
    assert_eq!(runner_cap.state().players[0].hp, 1);

    // Sub-case C: Negatives — (1) Non-Wu ally Peach heals only 1; (2) Self Peach heals only 1;
    // (3) Non-Lord Jie Sunquan receiving Wu ally Peach heals only 1.
    let mut runner_neg = ScenarioBuilder::new(25006)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_SUNQUAN)
        .seat_hp(Seat(0), 1, 5)
        .seat_general(Seat(1), GEN_JIE_CAOCAO) // Wei ally (NOT Wu!)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Peach)]) // self Peach
        .seat_drunk(Seat(7))
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(7), Phase::Play)
        .build();

    let sl_neg = find_hand_card(runner_neg.state(), Seat(7), CardKind::Slash);
    let self_peach = find_hand_card(runner_neg.state(), Seat(0), CardKind::Peach);
    let wei_peach = find_hand_card(runner_neg.state(), Seat(1), CardKind::Peach);
    runner_neg.act(
        Seat(7),
        Action::UseCard {
            cards: vec![sl_neg],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_neg.act(Seat(0), Action::Pass); // hp = -1
    runner_neg.act(Seat(7), Action::Pass);
    // Self Peach only heals 1 (-1 -> 0, STILL dying!)
    runner_neg.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![self_peach],
            as_card: None,
            skill_id: None,
        },
    );
    let _ = runner_neg.expect_prompt(Seat(0));
    assert_eq!(runner_neg.state().players[0].hp, 0);
    runner_neg.act(Seat(0), Action::Pass); // out of Peaches -> asks Seat(1)
    // Wei ally Peach only heals 1 (0 -> 1, NOT 2!)
    runner_neg.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![wei_peach],
            as_card: None,
            skill_id: None,
        },
    );
    let _ = runner_neg.expect_prompt(Seat(7));
    assert_eq!(runner_neg.state().players[0].hp, 1);

    // Non-Lord Jie Sunquan (Seat 1, Rebel) at 0 HP receiving Wu ally Peach heals only 1 (not 2)
    let mut runner_non_lord = ScenarioBuilder::new(25007)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_JIE_SUNQUAN)
        .seat_hp(Seat(1), 1, 4)
        .seat_general(Seat(2), GEN_JIE_GANNING) // Wu ally
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_nl = find_hand_card(runner_non_lord.state(), Seat(0), CardKind::Slash);
    let wu_p_nl = find_hand_card(runner_non_lord.state(), Seat(2), CardKind::Peach);
    runner_non_lord.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_nl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_non_lord.act(Seat(1), Action::Pass);
    runner_non_lord.act(Seat(0), Action::Pass);
    runner_non_lord.act(Seat(1), Action::Pass);
    runner_non_lord.act(
        Seat(2),
        Action::SubmitResponse {
            cards: vec![wu_p_nl],
            as_card: None,
            skill_id: None,
        },
    );
    let _ = runner_non_lord.expect_prompt(Seat(0));
    assert_eq!(
        runner_non_lord.state().players[1].hp,
        1,
        "Non-Lord Jie Sunquan must NOT benefit from Lord Skill Jiuyuan"
    );
}

// =============================================================================
// 2. 界甘宁 (Qixi / Fenwei)
// =============================================================================

#[test]
fn t2_wu_03_jie_ganning_qixi_black_hand_and_equip_dismantlement_and_negatives() {
    // Sub-case A: Black hand card & black EquipmentZone card converted via Qixi as Dismantlement.
    let mut runner = ScenarioBuilder::new(25101)
        .seat_general(Seat(0), GEN_JIE_GANNING)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
            ],
        )
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::RenwangShield, Suit::Club),
        )
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_equip(Seat(2), CardSpec::kind(CardKind::EightDiagram))
        .start_at(Seat(0), Phase::Play)
        .build();

    let black_hand = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Spade)
        .expect("spade slash");
    let red_hand = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Heart)
        .expect("heart slash");
    let black_equip = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .expect("club renwang");
    let red_equip = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("heart chitu");
    let target2_armor = runner
        .state()
        .zones
        .equip(Seat(2), EquipSlot::Armor)
        .expect("seat 2 armor");

    let p = runner.expect_prompt(Seat(0));
    match &p.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Qixi),
                "Qixi must appear in PlayPhase usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Negative: Red hand card & Red equip card rejected
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![red_hand],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Dismantlement),
                recast: false,
                skill_id: Some(SkillId::Qixi),
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![red_equip],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Dismantlement),
                recast: false,
                skill_id: Some(SkillId::Qixi),
            }
        )
        .is_err()
    );
    // Negative: Target with 0 area cards rejected
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![black_hand],
                targets: vec![Seat(3)],
                as_card: Some(CardKind::Dismantlement),
                recast: false,
                skill_id: Some(SkillId::Qixi),
            }
        )
        .is_err()
    );

    // Verify enumerated Qixi legal actions all validate
    let mut actions = Vec::new();
    legal_actions(runner.state(), &p, &mut actions);
    let qixi_actions: Vec<&Action> = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseCard {
                    skill_id: Some(SkillId::Qixi),
                    ..
                }
            )
        })
        .collect();
    assert!(!qixi_actions.is_empty());
    for a in &qixi_actions {
        assert!(validate_action(runner.state(), &p, a).is_ok());
    }

    // 1. Use black hand card as Dismantlement targeting Seat(1)
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![black_hand],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Dismantlement),
            recast: false,
            skill_id: Some(SkillId::Qixi),
        },
    );
    runner.all_pass_current_window(); // Nullify
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 0);
    assert_eq!(runner.state().zones.zone_of(black_hand), Zone::DiscardPile);

    // 2. Use black EquipmentZone card (RenwangShield) as Dismantlement targeting Seat(2)
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![black_equip],
            targets: vec![Seat(2)],
            as_card: Some(CardKind::Dismantlement),
            recast: false,
            skill_id: Some(SkillId::Qixi),
        },
    );
    runner.all_pass_current_window(); // Nullify
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(black_equip), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.zone_of(target2_armor),
        Zone::DiscardPile
    );
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(0), EquipSlot::Armor)
            .is_none()
    );

    // Sub-case B: Sealed Ganning cannot use Qixi
    let mut runner_sealed = ScenarioBuilder::new(25102)
        .seat_general(Seat(0), GEN_JIE_GANNING)
        .seat_skills_sealed(Seat(0))
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let bh = runner_sealed.state().zones.hand(Seat(0))[0];
    let ps = runner_sealed.expect_prompt(Seat(0));
    assert!(matches!(
        validate_action(
            runner_sealed.state(),
            &ps,
            &Action::UseCard {
                cards: vec![bh],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Dismantlement),
                recast: false,
                skill_id: Some(SkillId::Qixi),
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Qixi))
    ));
}

#[test]
fn t2_wu_04_jie_ganning_fenwei_amazing_grace_cancel_collateral_negative_and_limited() {
    // Sub-case A: AmazingGrace with 4 alive targets (Seats 0..=3); Ganning (Seat 1, hp=3) triggers
    // Fenwei at TargetSpecified BEFORE AmazingGrace reveals cards, canceling Seat(2) & Seat(3):
    // -> ONLY 2 cards revealed from DrawPile (NOT 4!), Seat(2) & Seat(3) skip TargetConfirmed & Nullify!
    let mut runner = ScenarioBuilder::new(25103)
        .seat_general(Seat(1), GEN_JIE_GANNING)
        .seat_hp(Seat(1), 3, 4)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::AmazingGrace)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ag = find_hand_card(runner.state(), Seat(0), CardKind::AmazingGrace);
    let draw_before = runner.state().zones.draw_pile().len();
    let top0 = runner.state().zones.draw_pile()[0];
    let top1 = runner.state().zones.draw_pile()[1];
    let top2 = runner.state().zones.draw_pile()[2];

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ag],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    // Fenwei trigger prompt at Timing::TargetSpecified BEFORE AmazingGrace reveals!
    let p_trig = runner.expect_prompt(Seat(1));
    assert_eq!(
        runner.state().zones.draw_pile().len(),
        draw_before,
        "AmazingGrace must NOT have revealed cards before Fenwei at TargetSpecified"
    );
    match &p_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::TargetSpecified);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Fenwei));
        }
        other => panic!("expected Fenwei ChooseTriggerSkill, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fenwei,
        },
    );

    let p_sel = runner.expect_prompt(Seat(1));
    match &p_sel.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            allow_pass,
            eligible_targets,
            reason,
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 3); // Ganning hp = 3
            assert!(!*allow_pass);
            assert_eq!(*reason, SelectTargetsReason::CancelTarget);
            assert_eq!(
                eligible_targets.as_slice(),
                &[Seat(0), Seat(1), Seat(2), Seat(3)]
            );
        }
        other => panic!("expected SelectTargets(CancelTarget), got {other:?}"),
    }
    // Reject > hp (4 targets > hp=3) and empty targets and Pass
    assert!(
        validate_action(
            runner.state(),
            &p_sel,
            &Action::ConfirmTargets {
                targets: vec![Seat(0), Seat(1), Seat(2), Seat(3)],
            }
        )
        .is_err()
    );
    assert!(validate_action(runner.state(), &p_sel, &Action::Pass).is_err());

    // Cancel Seat(2) & Seat(3)
    runner.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2), Seat(3)],
        },
    );

    // Only Seat(0) and Seat(1) remain -> ONLY 2 cards (top0, top1) revealed!
    runner.all_pass_current_window(); // Nullify for Seat(0)
    let p_ag0 = runner.expect_prompt(Seat(0));
    match &p_ag0.kind {
        PromptKind::SelectCards {
            selectable_cards, ..
        } => {
            assert_eq!(
                selectable_cards.len(),
                2,
                "AmazingGrace must reveal ONLY 2 cards after Fenwei canceled 2 of 4 targets"
            );
            assert!(selectable_cards.contains(&top0));
            assert!(selectable_cards.contains(&top1));
            assert!(!selectable_cards.contains(&top2));
        }
        other => panic!("expected AmazingGrace SelectCards, got {other:?}"),
    }
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![top0] });
    runner.all_pass_current_window(); // Nullify for Seat(1)
    runner.act(Seat(1), Action::ConfirmCards { cards: vec![top1] });

    // Directly back to Seat(0) PlayPhase — Seat(2) & Seat(3) skipped Nullify & pick!
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.hand(Seat(2)).len(), 0);
    assert_eq!(runner.state().zones.hand(Seat(3)).len(), 0);
    assert_eq!(
        runner.state().zones.draw_pile().len(),
        draw_before - 2,
        "only 2 cards should have been drawn from DrawPile"
    );

    // Sub-case B: Combinatorial validate_action (arbitrary 3-target subset of 7-target SavageAssault)
    // + Limited Skill prevents triggering Fenwei on a second SavageAssault in the same match.
    let mut runner_sa = ScenarioBuilder::new(25104)
        .seat_general(Seat(1), GEN_JIE_GANNING)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::SavageAssault),
                CardSpec::kind(CardKind::SavageAssault),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let sa1 = runner_sa.state().zones.hand(Seat(0))[0];
    let sa2 = runner_sa.state().zones.hand(Seat(0))[1];

    runner_sa.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sa1],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_sa.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fenwei,
        },
    );
    let p_fenwei = runner_sa.expect_prompt(Seat(1));
    let mut legal = Vec::new();
    legal_actions(runner_sa.state(), &p_fenwei, &mut legal);
    assert!(!legal.is_empty() && legal.len() <= 32);
    for a in &legal {
        assert!(validate_action(runner_sa.state(), &p_fenwei, a).is_ok());
    }
    // Arbitrary 3-target subset not enumerated in bounded legal_actions
    let arbitrary_cancel = Action::ConfirmTargets {
        targets: vec![Seat(2), Seat(4), Seat(6)],
    };
    assert!(validate_action(runner_sa.state(), &p_fenwei, &arbitrary_cancel).is_ok());
    runner_sa.act(Seat(1), arbitrary_cancel);

    // Pass all Nullify & Slash RespondCard prompts for the remaining 4 targets (1, 3, 5, 7)
    runner_sa.all_pass_current_window();
    let _ = runner_sa.expect_prompt(Seat(0));
    // Canceled seats (2, 4, 6) took 0 damage; uncanceled seats (1, 3, 5, 7) took 1 damage
    assert_eq!(
        runner_sa.state().players[2].hp,
        runner_sa.state().players[2].max_hp
    );
    assert_eq!(
        runner_sa.state().players[4].hp,
        runner_sa.state().players[4].max_hp
    );
    assert_eq!(
        runner_sa.state().players[6].hp,
        runner_sa.state().players[6].max_hp
    );
    assert_eq!(runner_sa.state().players[1].hp, 3);
    assert_eq!(
        runner_sa.state().players[3].hp,
        runner_sa.state().players[3].max_hp - 1
    );

    // Second SavageAssault MUST NOT offer Limited Skill Fenwei again (goes straight to Nullify!)
    runner_sa.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sa2],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_sa2 = runner_sa.expect_prompt(Seat(0));
    assert!(
        matches!(p_sa2.kind, PromptKind::RespondCard { .. }),
        "Limited Skill Fenwei must NOT trigger a second time in the same match, got {:?}",
        p_sa2.kind
    );

    // Sub-case C: Negative — Collateral (single primary target + secondary slash target) &
    // 1-target IronChain must NOT trigger Fenwei; 2-target IronChain DOES trigger Fenwei!
    let mut runner_neg = ScenarioBuilder::new(25105)
        .seat_general(Seat(1), GEN_JIE_GANNING)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(2), CardSpec::kind(CardKind::Spear))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Collateral),
                CardSpec::kind(CardKind::IronChain),
                CardSpec::kind(CardKind::IronChain),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let collateral = find_hand_card(runner_neg.state(), Seat(0), CardKind::Collateral);
    let ic1 = runner_neg
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::IronChain)
        .expect("ic1");
    let ic2 = runner_neg
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .rev()
        .find(|&c| card_def(c).kind == CardKind::IronChain)
        .expect("ic2");

    // 1. Collateral -> goes straight to Nullify (NO Fenwei!)
    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![collateral],
            targets: vec![Seat(2), Seat(3)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_col = runner_neg.expect_prompt(Seat(0));
    assert!(
        matches!(p_col.kind, PromptKind::RespondCard { .. }),
        "Collateral must NOT trigger Fenwei, got {:?}",
        p_col.kind
    );
    runner_neg.all_pass_current_window(); // Passes Nullify + Seat(2) Slash -> hands over Spear

    // 2. 1-target IronChain -> goes straight to Nullify (NO Fenwei!)
    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ic1],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_ic1 = runner_neg.expect_prompt(Seat(0));
    assert!(
        matches!(p_ic1.kind, PromptKind::RespondCard { .. }),
        "1-target IronChain must NOT trigger Fenwei, got {:?}",
        p_ic1.kind
    );
    runner_neg.all_pass_current_window(); // Nullify -> chains Seat(2)

    // 3. 2-target IronChain -> DOES trigger Fenwei; canceling both targets finishes cleanly!
    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ic2],
            targets: vec![Seat(3), Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_neg.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fenwei,
        },
    );
    runner_neg.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(3), Seat(4)],
        },
    );
    let back_ic = runner_neg.expect_prompt(Seat(0));
    assert!(matches!(back_ic.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner_neg.state().players[3].chained);
    assert!(!runner_neg.state().players[4].chained);
}

// =============================================================================
// 3. 界黄盖 (Kurou / Zhaxiang)
// =============================================================================

#[test]
fn t2_wu_05_jie_huanggai_kurou_dying_rescue_before_zhaxiang_and_equip_discard() {
    // Sub-case A: Huanggai at 1 HP uses Kurou discarding 1 hand card -> LoseHp(1) enters Dying FIRST
    // (must NOT draw 3 before rescue!), rescues himself with Peach -> THEN Locked Skill Zhaxiang
    // triggers and draws 3 cards! Second Kurou in same PlayPhase is rejected.
    let mut runner = ScenarioBuilder::new(25201)
        .seat_general(Seat(0), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(0), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let jink = find_hand_card(runner.state(), Seat(0), CardKind::Jink);
    let peach = find_hand_card(runner.state(), Seat(0), CardKind::Peach);

    let p0 = runner.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Kurou),
                "Kurou must appear in PlayPhase usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![jink],
            targets: vec![],
            option: None,
        },
    );

    // Must enter Dying BEFORE Zhaxiang draws 3! Hand still has ONLY Peach (len == 1)!
    let p_dying = runner.expect_prompt(Seat(0));
    assert!(
        matches!(
            p_dying.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(_),
                ..
            }
        ),
        "Kurou at 1 HP must enter Dying before Zhaxiang, got {:?}",
        p_dying.kind
    );
    assert_eq!(
        runner.state().zones.hand(Seat(0)).len(),
        1,
        "Zhaxiang must NOT draw before Dying rescue completes"
    );
    assert_eq!(runner.state().players[0].hp, 0);

    // Rescue self with Peach -> alive at 1 HP -> Zhaxiang auto-triggers and draws 3!
    runner.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![peach],
            as_card: None,
            skill_id: None,
        },
    );

    let p_after = runner.expect_prompt(Seat(0));
    assert!(matches!(p_after.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[0].hp, 1);
    assert_eq!(
        runner.state().zones.hand(Seat(0)).len(),
        3,
        "Zhaxiang must draw 3 cards after surviving Dying from Kurou"
    );

    // Second Kurou in same PlayPhase MUST be rejected
    let c0 = runner.state().zones.hand(Seat(0))[0];
    assert!(matches!(
        validate_action(
            runner.state(),
            &p_after,
            &Action::UseActiveSkill {
                skill_id: SkillId::Kurou,
                cards: vec![c0],
                targets: vec![],
                option: None,
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Kurou))
    ));

    // Sub-case B: Huanggai (Rebel) at 1 HP uses Kurou and nobody rescues -> dies WITHOUT drawing 3.
    let mut runner_die = ScenarioBuilder::new(25202)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let j_die = find_hand_card(runner_die.state(), Seat(1), CardKind::Jink);
    let draw_before_die = runner_die.state().zones.draw_pile().len();
    runner_die.act(
        Seat(1),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![j_die],
            targets: vec![],
            option: None,
        },
    );
    runner_die.all_pass_current_window(); // Nobody rescues -> Seat(1) dies
    let p_next = runner_die.expect_prompt(Seat(2));
    assert!(matches!(p_next.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner_die.state().players[1].alive);
    // Seat(2) drew 2 in their own Draw phase, Huanggai drew 0!
    assert_eq!(
        runner_die.state().zones.draw_pile().len(),
        draw_before_die - 2
    );

    // Sub-case C: Kurou discarding SilverLion from EquipmentZone heals 1 HP BEFORE LoseHp(1)
    // (stays alive at 1 HP without entering Dying, then Zhaxiang draws 3!).
    let mut runner_equip = ScenarioBuilder::new(25203)
        .seat_general(Seat(0), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(0), 1, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::SilverLion))
        .start_at(Seat(0), Phase::Play)
        .build();
    let lion = runner_equip
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .expect("silver lion");
    runner_equip.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![lion],
            targets: vec![],
            option: None,
        },
    );
    // Directly back to PlayPhase (never entered Dying!) with 1 HP and 3 drawn cards!
    let p_eq_after = runner_equip.expect_prompt(Seat(0));
    assert!(matches!(p_eq_after.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_equip.state().players[0].hp, 1);
    assert_eq!(runner_equip.state().zones.hand(Seat(0)).len(), 3);
    assert_eq!(runner_equip.state().zones.zone_of(lion), Zone::DiscardPile);
}

#[test]
fn t2_wu_06_jie_huanggai_zhaxiang_red_slash_undodgeable_distance_quota_and_black_negative() {
    // Sub-case A: PlayPhase Kurou + Zhaxiang grants:
    // 1. +1 Slash quota (2 Slashes in same PlayPhase, 3rd rejected);
    // 2. Red Slash ignores distance (hits Seat(3) at distance 3 with no weapon)
    //    AND cannot be responded to by Jink, EightDiagram, OR Hujia!
    // 3. Black Slash STILL respects distance AND CAN be dodged by EightDiagram / Jink!
    let mut runner = ScenarioBuilder::new(25204)
        .seat_role(Seat(0), Role::Loyalist)
        .seat_general(Seat(0), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(0), 4, 4)
        .seat_equip(Seat(3), CardSpec::kind(CardKind::EightDiagram)) // distance 3 from Seat(0)
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Jink)])
        .seat_role(Seat(4), Role::Lord)
        .seat_general(Seat(4), GEN_JIE_CAOCAO) // Lord with Hujia + EightDiagram + Jink at distance 4
        .seat_equip(Seat(4), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Jink)])
        .seat_general(Seat(5), GEN_JIE_CAOCAO) // Wei ally for Hujia
        .seat_hand(Seat(5), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol), // Kurou discard cost
                CardSpec::with_suit(CardKind::Slash, Suit::Heart), // Red Slash #1
                CardSpec::with_suit(CardKind::FireSlash, Suit::Diamond), // Red Slash #2
                CardSpec::with_suit(CardKind::Slash, Suit::Spade), // Black Slash (for negative checks)
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let cost = find_hand_card(runner.state(), Seat(0), CardKind::Alcohol);
    let red_slash_1 = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Slash && card_def(c).suit == Suit::Heart)
        .expect("heart slash");
    let red_slash_2 = find_hand_card(runner.state(), Seat(0), CardKind::FireSlash);
    let black_slash = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Slash && card_def(c).suit == Suit::Spade)
        .expect("spade slash");

    // Trigger Kurou -> LoseHp(1) -> Zhaxiang draws 3 + grants +1 Slash quota & red Slash buffs!
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![cost],
            targets: vec![],
            option: None,
        },
    );
    let p_post = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 3);

    // Negative: Black Slash CANNOT ignore distance to Seat(3) (distance 3, attack_range 1)
    assert!(
        validate_action(
            runner.state(),
            &p_post,
            &Action::UseCard {
                cards: vec![black_slash],
                targets: vec![Seat(3)],
                as_card: None,
                recast: false,
                skill_id: None,
            }
        )
        .is_err()
    );

    // 1st Slash: Red Slash targeting Seat(3) at distance 3 -> skips EightDiagram AND Jink, hits directly!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_slash_1],
            targets: vec![Seat(3)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_after_1 = runner.expect_prompt(Seat(0));
    assert!(
        matches!(p_after_1.kind, PromptKind::PlayPhase { .. }),
        "Zhaxiang Red Slash must skip EightDiagram & Jink and return directly to PlayPhase"
    );
    assert_eq!(
        runner.state().players[3].hp,
        runner.state().players[3].max_hp - 1
    );
    assert_eq!(runner.state().zones.hand(Seat(3)).len(), 1); // Jink untouched

    // 2nd Slash (uses +1 quota!): Red FireSlash targeting Lord Jie Caocao (Seat 4, distance 4)
    // -> skips Hujia, EightDiagram, AND Jink, hits directly (then Caocao may pass Jianxiong)!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_slash_2],
            targets: vec![Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Caocao gets Damaged trigger (Jianxiong), NEVER got Hujia/EightDiagram/RespondCard(Jink)!
    let p_jx = runner.expect_prompt(Seat(4));
    assert!(
        matches!(
            p_jx.kind,
            PromptKind::ChooseTriggerSkill {
                timing: Timing::Damaged,
                ..
            }
        ),
        "Zhaxiang Red Slash must skip Hujia/EightDiagram/Jink straight to Damage, got {:?}",
        p_jx.kind
    );
    runner.act(Seat(4), Action::Pass); // Pass Jianxiong

    // 3rd Slash MUST be rejected (quota 1 + 1 = 2 exhausted!)
    let p_after_2 = runner.expect_prompt(Seat(0));
    assert!(
        validate_action(
            runner.state(),
            &p_after_2,
            &Action::UseCard {
                cards: vec![black_slash],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            }
        )
        .is_err()
    );

    // Sub-case B: Black Slash after Zhaxiang IS still dodgeable by Jink/EightDiagram!
    let mut runner_blk = ScenarioBuilder::new(25205)
        .seat_general(Seat(0), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(0), 4, 4)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let c_blk = find_hand_card(runner_blk.state(), Seat(0), CardKind::Alcohol);
    let s_blk = find_hand_card(runner_blk.state(), Seat(0), CardKind::Slash);
    runner_blk.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![c_blk],
            targets: vec![],
            option: None,
        },
    );
    runner_blk.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s_blk],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Seat(1) MUST still get EightDiagram trigger on Black Slash!
    let p_ed = runner_blk.expect_prompt(Seat(1));
    assert!(matches!(p_ed.kind, PromptKind::ChooseTriggerSkill { .. }));
}

#[test]
fn t2_wu_06b_jie_huanggai_zhaxiang_spear_red_slash_hints_and_legal_actions() {
    // Jie Huanggai (Seat 0) equips Spear (range 3) and activates Kurou -> Zhaxiang.
    // All seats 1,2,3,5,6,7 are Kongcheng (empty hand, immune to Slash); only Seat(4) at distance 4
    // is targetable — OUT of Spear's range 3 for Black/Colorless Slash, IN range ONLY for Red Slash!
    let mut b = ScenarioBuilder::new(25299)
        .seat_general(Seat(0), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(4), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Alcohol, Suit::Spade),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            ],
        )
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Jink)])
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Dismantlement, Suit::Spade),
            CardSpec::with_suit(CardKind::Alcohol, Suit::Club),
            CardSpec::with_suit(CardKind::Nullification, Suit::Spade),
        ]);
    for s in [1u8, 2, 3, 5, 6, 7] {
        b = b.seat_general(Seat(s), GEN_ZHUGELIANG);
    }
    let mut runner = b.start_at(Seat(0), Phase::Play).build();

    let kurou_cost = find_hand_card(runner.state(), Seat(0), CardKind::Alcohol);
    let red1 = runner.state().zones.hand(Seat(0))[1];
    let red2 = runner.state().zones.hand(Seat(0))[2];

    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![kurou_cost],
            targets: vec![],
            option: None,
        },
    );

    let p_play = runner.expect_prompt(Seat(0));
    match &p_play.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|u| u.skill_id == SkillId::Spear),
                "PlayPhase usable_skills must include Spear when 2 Red hand cards can form a Zhaxiang no-distance Red Slash, got {usable_skills:?}"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    let mut actions = Vec::new();
    legal_actions(runner.state(), &p_play, &mut actions);
    let red_spear_action = actions.iter().find(|a| {
        matches!(
            a,
            Action::UseCard {
                cards,
                targets,
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Spear),
            } if targets == &[Seat(4)]
                && cards.len() == 2
                && cards.contains(&red1)
                && cards.contains(&red2)
        )
    });
    assert!(
        red_spear_action.is_some(),
        "legal_actions must include Red Spear Slash targeting out-of-range Seat(4), got Spear actions: {:?}",
        actions
            .iter()
            .filter(|a| matches!(
                a,
                Action::UseCard {
                    skill_id: Some(SkillId::Spear),
                    ..
                }
            ))
            .collect::<Vec<_>>()
    );
    let chosen = red_spear_action.unwrap().clone();
    assert!(validate_action(runner.state(), &p_play, &chosen).is_ok());

    // Applying the Red Spear Slash hits Seat(4) directly (undodgeable via Zhaxiang despite Seat(4) holding Jink!)
    runner.act(Seat(0), chosen);
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[4].hp,
        3,
        "Zhaxiang Red Spear Slash must ignore distance and be undodgeable"
    );
}

// =============================================================================
// 4. 界周瑜 (Yingzi / Fanjian)
// =============================================================================

#[test]
fn t2_wu_07_jie_zhouyu_yingzi_draw_plus_one_and_max_hp_hand_limit() {
    // Sub-case A & B: Jie Zhouyu at 1 HP (max_hp = 3), even while skill-sealed (Locked Skill),
    // draws 2 + 1 = 3 cards in Phase::Draw and keeps all 3 cards at Phase::Discard (hand limit = max_hp = 3).
    let mut runner = ScenarioBuilder::new(25301)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_JIE_ZHOUYU)
        .seat_hp(Seat(1), 1, 3)
        .seat_skills_sealed(Seat(1))
        .start_at(Seat(1), Phase::Draw)
        .build();

    let p_play = runner.expect_prompt(Seat(1));
    assert!(matches!(p_play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.hand(Seat(1)).len(),
        3,
        "Locked Skill Yingzi must draw 2 + 1 = 3 cards even while skill-sealed"
    );
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat,
            skill_id: SkillId::Yingzi,
            timing: Timing::PhaseDrawCount,
        } if *seat == Seat(1)
    )));

    // End PlayPhase with 3 hand cards at 1 HP (max_hp = 3) -> 0 discards required!
    runner.act(Seat(1), Action::EndPlayPhase);
    let p_next = runner.expect_prompt(Seat(2));
    assert!(matches!(p_next.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.hand(Seat(1)).len(),
        3,
        "Yingzi hand limit must equal max_hp (3), keeping all 3 cards at 1 HP"
    );

    // Sub-case C: At 1 HP (max_hp = 3) with 5 hand cards -> Discard phase requires 5 - 3 = 2 discards (not 4!).
    let mut runner_disc = ScenarioBuilder::new(25302)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_JIE_ZHOUYU)
        .seat_hp(Seat(1), 1, 3)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();

    runner_disc.act(Seat(1), Action::EndPlayPhase);
    let p_disc = runner_disc.expect_prompt(Seat(1));
    match &p_disc.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            ..
        } => {
            assert_eq!(*min_count, 2, "must discard 5 - max_hp(3) = 2 cards");
            assert_eq!(*max_count, 2);
        }
        other => panic!("expected Discard SelectCards prompt, got {other:?}"),
    }
}

#[test]
fn t2_wu_08_jie_zhouyu_fanjian_show_all_discard_hand_and_equip_keep_judge_and_lose_hp() {
    // Sub-case A: Zhouyu uses Fanjian giving a Heart hand card to Seat(1), who holds:
    // - 1 Heart hand card, 1 Spade hand card
    // - 1 Heart equip (Chitu), 1 Club equip (RenwangShield)
    // - 1 Heart Indulgence in JudgeZone
    // Seat(1) picks Option 0 (show all hand & discard all same-suit Hand + Equip cards):
    // -> Emits CardShown for all 3 of Seat(1)'s hand cards
    // -> Discards BOTH Heart hand cards + Heart Chitu
    // -> Preserves Spade hand card, Club RenwangShield, AND Heart JudgeZone card!
    let mut runner = ScenarioBuilder::new(25303)
        .seat_general(Seat(0), GEN_JIE_ZHOUYU)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::RenwangShield, Suit::Club),
        )
        .seat_judge(
            Seat(1),
            CardSpec::with_suit(CardKind::Indulgence, Suit::Heart),
            Some(CardKind::Indulgence),
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let given_heart = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Heart)
        .expect("heart card in Zhouyu hand");
    let zhouyu_weapon = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .expect("zhouyu weapon");
    let t1_heart_hand = runner
        .state()
        .zones
        .hand(Seat(1))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Heart)
        .expect("heart card in target hand");
    let t1_spade_hand = runner
        .state()
        .zones
        .hand(Seat(1))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Spade)
        .expect("spade card in target hand");
    let t1_heart_horse = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("heart chitu");
    let t1_club_armor = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .expect("club renwang");
    let t1_heart_judge = runner.state().zones.judge_zone(Seat(1))[0].card_id;

    let p0 = runner.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Fanjian),
                "Fanjian must appear in PlayPhase usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Negatives: EquipmentZone card & targeting self must be rejected
    assert!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Fanjian,
                cards: vec![zhouyu_weapon],
                targets: vec![Seat(1)],
                option: None,
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Fanjian,
                cards: vec![given_heart],
                targets: vec![Seat(0)],
                option: None,
            }
        )
        .is_err()
    );

    runner.take_events();
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Fanjian,
            cards: vec![given_heart],
            targets: vec![Seat(1)],
            option: None,
        },
    );

    let p_opt = runner.expect_prompt(Seat(1));
    match &p_opt.kind {
        PromptKind::ChooseOption { reason, options } => {
            assert_eq!(*reason, ChooseOptionReason::FanjianChoice);
            assert_eq!(options.len(), 2);
        }
        other => panic!("expected ChooseOption(FanjianChoice), got {other:?}"),
    }
    // Invalid option index rejected
    assert!(
        validate_action(
            runner.state(),
            &p_opt,
            &Action::SelectOption { option_index: 2 }
        )
        .is_err()
    );

    // Target chooses Option 0: show all hand cards & discard all Heart cards in Hand + Equip
    runner.act(Seat(1), Action::SelectOption { option_index: 0 });
    let p_back = runner.expect_prompt(Seat(0));
    assert!(matches!(p_back.kind, PromptKind::PlayPhase { .. }));

    // Verify CardShown events emitted for Zhouyu's shown card AND all 3 of Seat(1)'s hand cards!
    let shown_by_t1: Vec<CardId> = runner
        .events()
        .iter()
        .filter_map(|e| match e {
            GameEvent::CardShown { seat, card_id, .. } if *seat == Seat(1) => Some(*card_id),
            _ => None,
        })
        .collect();
    assert_eq!(shown_by_t1.len(), 3);
    assert!(shown_by_t1.contains(&given_heart));
    assert!(shown_by_t1.contains(&t1_heart_hand));
    assert!(shown_by_t1.contains(&t1_spade_hand));

    // Verify zones after batch discard
    assert_eq!(runner.state().zones.zone_of(given_heart), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.zone_of(t1_heart_hand),
        Zone::DiscardPile
    );
    assert_eq!(
        runner.state().zones.zone_of(t1_heart_horse),
        Zone::DiscardPile
    );
    assert_eq!(
        runner.state().zones.zone_of(t1_spade_hand),
        Zone::Hand(Seat(1))
    );
    assert_eq!(
        runner.state().zones.zone_of(t1_club_armor),
        Zone::EquipmentZone(Seat(1), EquipSlot::Armor)
    );
    assert_eq!(
        runner.state().zones.zone_of(t1_heart_judge),
        Zone::JudgeZone(Seat(1)),
        "Fanjian must NEVER discard JudgeZone cards"
    );

    // Once-per-PlayPhase quota rejects a second Fanjian
    let rem_hand = runner.state().zones.hand(Seat(0))[0];
    assert!(matches!(
        validate_action(
            runner.state(),
            &p_back,
            &Action::UseActiveSkill {
                skill_id: SkillId::Fanjian,
                cards: vec![rem_hand],
                targets: vec![Seat(1)],
                option: None,
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Fanjian))
    ));

    // Sub-case B: Target is skill-sealed Jie Huanggai, picks Option 1 (LoseHp 1):
    // -> Keeps received card, loses 1 HP, triggers out-of-turn Locked Zhaxiang drawing 3 cards
    //    WITHOUT granting Play-phase Slash bonus!
    let mut runner_hp = ScenarioBuilder::new(25304)
        .seat_general(Seat(0), GEN_JIE_ZHOUYU)
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Heart)],
        )
        .seat_general(Seat(1), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(1), 4, 4)
        .seat_skills_sealed(Seat(1))
        .start_at(Seat(0), Phase::Play)
        .build();

    let given2 = runner_hp.state().zones.hand(Seat(0))[0];
    runner_hp.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Fanjian,
            cards: vec![given2],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_hp.act(Seat(1), Action::SelectOption { option_index: 1 });
    let back_hp = runner_hp.expect_prompt(Seat(0));
    assert!(matches!(back_hp.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_hp.state().players[1].hp, 3);
    assert_eq!(runner_hp.state().zones.zone_of(given2), Zone::Hand(Seat(1)));
    assert_eq!(
        runner_hp.state().zones.hand(Seat(1)).len(),
        4,
        "Huanggai keeps received card (1) + out-of-turn Locked Zhaxiang draws 3 = 4 hand cards"
    );
    assert_eq!(
        runner_hp.state().players[1].zhaxiang_slash_bonus,
        0,
        "out-of-turn Zhaxiang must NOT grant Play-phase Slash bonus"
    );
}

// =============================================================================
// 5. 界大乔 (Guose / Liuli)
// =============================================================================

#[test]
fn t2_wu_09_jie_daqiao_guose_both_modes_shared_quota_self_discard_unnullifiable_and_equip() {
    // Sub-case A: Mode 0 — Diamond EquipmentZone card used as virtual Indulgence onto Seat(1)
    // + draws 1 card; shared once-per-PlayPhase quota blocks Mode 1 in the same PlayPhase.
    let mut runner_m0 = ScenarioBuilder::new(25401)
        .seat_general(Seat(0), GEN_JIE_DAQIAO)
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Axe, Suit::Diamond))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
            ],
        )
        .seat_judge(Seat(2), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(3), CardSpec::kind(CardKind::SupplyShortage), None)
        .start_at(Seat(0), Phase::Play)
        .build();

    let diamond_axe = runner_m0
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .expect("diamond axe");
    let diamond_hand = runner_m0
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Diamond)
        .expect("diamond hand card");
    let heart_hand = runner_m0
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Heart)
        .expect("heart hand card");

    let p0 = runner_m0.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Guose),
                "Guose must appear in PlayPhase usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Negatives:
    // 1. Non-Diamond card rejected in both Mode 0 and Mode 1
    assert!(
        validate_action(
            runner_m0.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![heart_hand],
                targets: vec![Seat(1)],
                option: Some(0),
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner_m0.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![heart_hand],
                targets: vec![Seat(2)],
                option: Some(1),
            }
        )
        .is_err()
    );
    // 2. Mode 0 rejects self & target who already has Indulgence
    assert!(
        validate_action(
            runner_m0.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![diamond_axe],
                targets: vec![Seat(0)],
                option: Some(0),
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner_m0.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![diamond_axe],
                targets: vec![Seat(2)],
                option: Some(0),
            }
        )
        .is_err()
    );
    // 3. Mode 1 rejects target who has ONLY SupplyShortage (no Indulgence)
    assert!(
        validate_action(
            runner_m0.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![diamond_axe],
                targets: vec![Seat(3)],
                option: Some(1),
            }
        )
        .is_err()
    );
    // 4. Invalid option index rejected
    assert!(
        validate_action(
            runner_m0.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![diamond_axe],
                targets: vec![Seat(1)],
                option: Some(2),
            }
        )
        .is_err()
    );

    // Enumerated Guose legal actions all validate
    let mut actions = Vec::new();
    legal_actions(runner_m0.state(), &p0, &mut actions);
    let guose_actions: Vec<&Action> = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseActiveSkill {
                    skill_id: SkillId::Guose,
                    ..
                }
            )
        })
        .collect();
    assert!(!guose_actions.is_empty());
    for a in &guose_actions {
        assert!(validate_action(runner_m0.state(), &p0, a).is_ok());
    }

    // Execute Mode 0 using equipped Diamond Axe -> placed in Seat(1) JudgeZone as Indulgence + draw 1!
    runner_m0.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Guose,
            cards: vec![diamond_axe],
            targets: vec![Seat(1)],
            option: Some(0),
        },
    );
    let p_after_m0 = runner_m0.expect_prompt(Seat(0));
    assert_eq!(
        runner_m0.state().zones.zone_of(diamond_axe),
        Zone::JudgeZone(Seat(1))
    );
    assert_eq!(
        runner_m0.state().zones.judge_zone(Seat(1))[0].virtual_as,
        CardKind::Indulgence
    );
    assert!(
        runner_m0
            .state()
            .zones
            .equip(Seat(0), EquipSlot::Weapon)
            .is_none()
    );
    // Started with 2 hand cards + drew 1 = 3 hand cards
    assert_eq!(runner_m0.state().zones.hand(Seat(0)).len(), 3);

    // Shared quota: Mode 1 MUST now be rejected in the same PlayPhase!
    assert!(matches!(
        validate_action(
            runner_m0.state(),
            &p_after_m0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![diamond_hand],
                targets: vec![Seat(2)],
                option: Some(1),
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Guose))
    ));

    // Sub-case B: Mode 1 — Discard Diamond card to discard Indulgence from Daqiao's OWN JudgeZone
    // (cannot be Nullified even when opponent holds Nullification!) + draw 1 card; shared quota blocks Mode 0.
    let mut runner_m1 = ScenarioBuilder::new(25402)
        .seat_general(Seat(0), GEN_JIE_DAQIAO)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let own_indulg = runner_m1.state().zones.judge_zone(Seat(0))[0].card_id;
    let d1 = runner_m1.state().zones.hand(Seat(0))[0];
    let d2 = runner_m1.state().zones.hand(Seat(0))[1];

    runner_m1.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Guose,
            cards: vec![d1],
            targets: vec![Seat(0)], // Self JudgeZone!
            option: Some(1),
        },
    );

    // Must return DIRECTLY to Seat(0) PlayPhase — NO Nullify window opened for Seat(1)!
    let p_after_m1 = runner_m1.expect_prompt(Seat(0));
    assert!(
        matches!(p_after_m1.kind, PromptKind::PlayPhase { .. }),
        "Guose Mode 1 must NOT open Nullify window, got {:?}",
        p_after_m1.kind
    );
    assert_eq!(runner_m1.state().zones.zone_of(d1), Zone::DiscardPile);
    assert_eq!(
        runner_m1.state().zones.zone_of(own_indulg),
        Zone::DiscardPile
    );
    assert!(runner_m1.state().zones.judge_zone(Seat(0)).is_empty());
    // Started with 2 hand cards, discarded 1, drew 1 = 2 hand cards
    assert_eq!(runner_m1.state().zones.hand(Seat(0)).len(), 2);

    // Shared quota blocks Mode 0 in same PlayPhase
    assert!(matches!(
        validate_action(
            runner_m1.state(),
            &p_after_m1,
            &Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![d2],
                targets: vec![Seat(1)],
                option: Some(0),
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Guose))
    ));
}

#[test]
fn t2_wu_10_jie_daqiao_liuli_discard_weapon_transfer_armor_kongcheng_and_user_block() {
    // Sub-case A: Daqiao (Seat 1) has 0 hand cards + equips range-3 Axe.
    // Seat(0) Slashes Daqiao with Black Slash.
    // Seat(2) is empty-hand Zhugeliang (Kongcheng, distance 1).
    // Seat(3) is distance 2 (within Axe range 3, OUT of range 1 without Axe!) wearing RenwangShield.
    // Seat(5) is distance 4 (OUT of Axe range 3).
    // -> Liuli picks target FIRST (excluding Seat 0 user, Seat 1 self, Seat 2 Kongcheng, Seat 5 out-of-range),
    //    picks Seat(3), THEN discards Axe -> Slash STILL transfers to Seat(3) and Seat(3)'s RenwangShield blocks it!
    let mut runner = ScenarioBuilder::new(25403)
        .seat_general(Seat(1), GEN_JIE_DAQIAO)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Axe)) // range 3, 0 hand cards
        .seat_general(Seat(2), GEN_ZHUGELIANG) // empty hand => Kongcheng!
        .seat_equip(Seat(3), CardSpec::kind(CardKind::RenwangShield)) // distance 2 from Daqiao
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let black_slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let daqiao_axe = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Weapon)
        .expect("daqiao axe");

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

    // 1. TriggerWindow(TargetConfirmed) asks Daqiao for Liuli
    let p_trig = runner.expect_prompt(Seat(1));
    match &p_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::TargetConfirmed);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Liuli));
        }
        other => panic!("expected Liuli ChooseTriggerSkill, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Liuli,
        },
    );

    // 2. Stage 0: SelectTargets(TransferTarget) — target FIRST while Axe is still equipped!
    let p_target = runner.expect_prompt(Seat(1));
    match &p_target.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert_eq!(*reason, SelectTargetsReason::TransferTarget);
            assert!(eligible_targets.contains(&Seat(3)));
            assert!(
                !eligible_targets.contains(&Seat(0)),
                "Liuli must exclude original Slash user"
            );
            assert!(
                !eligible_targets.contains(&Seat(1)),
                "Liuli must exclude self"
            );
            assert!(
                !eligible_targets.contains(&Seat(2)),
                "Liuli must exclude empty-hand Kongcheng Zhugeliang"
            );
            assert!(
                !eligible_targets.contains(&Seat(5)),
                "Liuli must exclude seats outside current attack range"
            );
        }
        other => panic!("expected SelectTargets(TransferTarget), got {other:?}"),
    }
    // Reject original Slash user and empty-hand Kongcheng Zhugeliang
    assert!(
        validate_action(
            runner.state(),
            &p_target,
            &Action::ConfirmTargets {
                targets: vec![Seat(0)],
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &p_target,
            &Action::ConfirmTargets {
                targets: vec![Seat(2)],
            }
        )
        .is_err()
    );

    // Select Seat(3) (at distance 2)
    runner.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(3)],
        },
    );

    // 3. Stage 1: SelectCards(LiuliDiscard) — discard Axe!
    let p_disc = runner.expect_prompt(Seat(1));
    match &p_disc.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert_eq!(*reason, SelectCardsReason::LiuliDiscard);
            assert_eq!(selectable_cards.as_slice(), &[daqiao_axe]);
        }
        other => panic!("expected SelectCards(LiuliDiscard), got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![daqiao_axe],
        },
    );

    // Slash transferred to Seat(3) -> Seat(3)'s RenwangShield blocks Black Slash!
    // Returns directly to Seat(0) PlayPhase!
    let p_back = runner.expect_prompt(Seat(0));
    assert!(matches!(p_back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(daqiao_axe), Zone::DiscardPile);
    assert_eq!(
        runner.state().players[1].hp,
        runner.state().players[1].max_hp
    );
    assert_eq!(
        runner.state().players[3].hp,
        runner.state().players[3].max_hp
    );
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat,
            skill_id: SkillId::RenwangShield,
            ..
        } if *seat == Seat(3)
    )));

    // Sub-case B: Transfer preserves QinggangSword ignore_armor & Drunk +1 AND does NOT re-trigger
    // attacker's TargetSpecified (DoubleSwords)!
    let mut runner_ds = ScenarioBuilder::new(25404)
        .seat_gender(Seat(0), sgs_core::Gender::Male)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::DoubleSwords))
        .seat_general(Seat(1), GEN_JIE_DAQIAO) // Female
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_gender(Seat(2), sgs_core::Gender::Female) // Female new target
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_ds = find_hand_card(runner_ds.state(), Seat(0), CardKind::Slash);
    let dq_card = runner_ds.state().zones.hand(Seat(1))[0];
    runner_ds.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_ds],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // DoubleSwords triggers ONCE for Daqiao at TargetSpecified
    runner_ds.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::DoubleSwords,
        },
    );
    runner_ds.act(Seat(1), Action::SelectOption { option_index: 1 }); // Attacker draws 1
    // Daqiao triggers Liuli -> transfers to Female Seat(2)
    runner_ds.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Liuli,
        },
    );
    runner_ds.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    runner_ds.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![dq_card],
        },
    );
    // DoubleSwords MUST NOT re-trigger! Goes straight to Seat(2) RespondCard(Jink)!
    let p_s2 = runner_ds.expect_prompt(Seat(2));
    assert!(
        matches!(p_s2.kind, PromptKind::RespondCard { .. }),
        "Liuli transfer must NOT re-trigger attacker's TargetSpecified (DoubleSwords), got {:?}",
        p_s2.kind
    );

    // QinggangSword ignore_armor + Drunk +1 preserved across Liuli transfer!
    let mut runner_qg = ScenarioBuilder::new(25405)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::QinggangSword))
        .seat_drunk(Seat(0))
        .seat_general(Seat(1), GEN_JIE_DAQIAO)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_equip(Seat(2), CardSpec::kind(CardKind::RenwangShield))
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_qg = find_hand_card(runner_qg.state(), Seat(0), CardKind::Slash);
    let dq_qg = runner_qg.state().zones.hand(Seat(1))[0];
    runner_qg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_qg],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_qg.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Liuli,
        },
    );
    runner_qg.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    runner_qg.act(Seat(1), Action::ConfirmCards { cards: vec![dq_qg] });
    // QinggangSword ignore_armor preserved -> Seat(2)'s RenwangShield bypassed -> asks Jink -> passes -> takes 2 Damage (Drunk preserved)!
    runner_qg.act(Seat(2), Action::Pass);
    let _ = runner_qg.expect_prompt(Seat(0));
    assert_eq!(
        runner_qg.state().players[2].hp,
        runner_qg.state().players[2].max_hp - 2,
        "QinggangSword ignore_armor & Drunk +1 must be preserved across Liuli transfer"
    );

    // Sub-case C: Negative — When the only neighbors in Daqiao's attack range (1) are
    // Seat(0) (original Slash user) and Seat(2) (empty-hand Kongcheng Zhugeliang), Liuli does NOT trigger!
    let mut runner_none = ScenarioBuilder::new(25406)
        .seat_general(Seat(1), GEN_JIE_DAQIAO) // no weapon -> range 1 (only Seat 0 and Seat 2)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_general(Seat(2), GEN_ZHUGELIANG) // empty hand => Kongcheng!
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_none = find_hand_card(runner_none.state(), Seat(0), CardKind::Slash);
    runner_none.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_none],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_none = runner_none.expect_prompt(Seat(1));
    assert!(
        matches!(p_none.kind, PromptKind::RespondCard { .. }),
        "Liuli must NOT trigger when only seats in attack range are original user & empty-hand Kongcheng, got {:?}",
        p_none.kind
    );
}
