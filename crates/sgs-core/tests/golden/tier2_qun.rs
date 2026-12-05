//! Tier 2 Golden Scenarios for M2-7 Qun 6 generals
//! (标华佗, 界吕布, 界貂蝉, 袁绍, 张角, 贾诩).

use sgs_core::engine::legal_actions;
use sgs_core::queries::max_hand_size;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardId, CardKind, ChooseZoneReason, EquipSlot, GameEvent, GameState,
    Gender, GeneralId, HiddenHandSlot, Phase, PromptKind, RespondKind, Role, Seat,
    SelectCardsReason, SelectTargetsReason, SkillId, Suit, Timing, Zone, ZoneCardPick, card_def,
    validate_action,
};

const GEN_JIE_CAOCAO: GeneralId = GeneralId(0);
const GEN_JIE_SIMAYI: GeneralId = GeneralId(1);
const GEN_HUATUO: GeneralId = GeneralId(26);
const GEN_JIE_LVBU: GeneralId = GeneralId(27);
const GEN_JIE_DIAOCHAN: GeneralId = GeneralId(28);
const GEN_YUANSHAO: GeneralId = GeneralId(29);
const GEN_ZHANGJIAO: GeneralId = GeneralId(30);
const GEN_JIAXU: GeneralId = GeneralId(31);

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
fn t2_qun_01_huatuo_jijiu_out_of_turn_red_equip_and_in_turn_forbidden() {
    // Sub-case A: Out-of-turn Huatuo (Seat 1) rescues dying Seat(2) using a RED EquipmentZone card
    // (Chitu, Heart) converted to Peach via Jijiu, and rejects black cards.
    let mut runner = ScenarioBuilder::new(27001)
        .seat_general(Seat(1), GEN_HUATUO)
        .seat_hp(Seat(1), 3, 3)
        .seat_hp(Seat(2), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Duel)])
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let duel = find_hand_card(runner.state(), Seat(0), CardKind::Duel);
    let red_horse = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");
    let black_slash = find_hand_card(runner.state(), Seat(1), CardKind::Slash);

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.pass_until(|p| {
        p.seat == Seat(2)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    runner.act(Seat(2), Action::Pass); // Pass Slash -> 1 Damage -> Dying!
    runner.act(Seat(0), Action::Pass); // Seat(0) passes Dying rescue

    let p_huatuo = runner.expect_prompt(Seat(1));
    assert!(matches!(
        p_huatuo.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            dying_ctx: Some(_),
            ..
        }
    ));

    // Legal actions must include Jijiu using the red EquipmentZone horse, and NOT the black Slash.
    let mut actions = Vec::new();
    legal_actions(runner.state(), &p_huatuo, &mut actions);
    let jijiu_horse = Action::SubmitResponse {
        cards: vec![red_horse],
        as_card: Some(CardKind::Peach),
        skill_id: Some(SkillId::Jijiu),
    };
    assert!(
        actions.contains(&jijiu_horse),
        "Jijiu with red EquipmentZone card must be enumerated in legal_actions: {actions:?}"
    );
    assert!(
        validate_action(
            runner.state(),
            &p_huatuo,
            &Action::SubmitResponse {
                cards: vec![black_slash],
                as_card: Some(CardKind::Peach),
                skill_id: Some(SkillId::Jijiu),
            },
        )
        .is_err(),
        "Jijiu must reject black cards"
    );

    runner.apply(jijiu_horse).expect("Jijiu red equip rescue");
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[2].hp, 1);
    assert_eq!(
        runner.state().zones.zone_of(red_horse),
        Zone::DiscardPile,
        "converted red equip card must be consumed to DiscardPile"
    );
    assert!(
        runner
            .state()
            .zones
            .equip(Seat(1), EquipSlot::OffensiveHorse)
            .is_none()
    );

    // Sub-case B: In-turn Huatuo (Seat 0) dying from self-FireAttack CANNOT use Jijiu!
    let mut runner_in_turn = ScenarioBuilder::new(27002)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_HUATUO)
        .seat_hp(Seat(0), 1, 4)
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let fa = find_hand_card(runner_in_turn.state(), Seat(0), CardKind::FireAttack);
    let h_slash = find_hand_card(runner_in_turn.state(), Seat(0), CardKind::Slash);
    let h_jink = find_hand_card(runner_in_turn.state(), Seat(0), CardKind::Jink);
    let horse_b = runner_in_turn
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");

    runner_in_turn.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fa],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_in_turn.all_pass_current_window(); // Nullify
    runner_in_turn.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![h_slash],
        },
    );
    runner_in_turn.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![h_jink],
        },
    );

    let p_dying_self = runner_in_turn.expect_prompt(Seat(0));
    let mut self_actions = Vec::new();
    legal_actions(runner_in_turn.state(), &p_dying_self, &mut self_actions);
    assert!(
        !self_actions.iter().any(|a| matches!(
            a,
            Action::SubmitResponse {
                skill_id: Some(SkillId::Jijiu),
                ..
            }
        )),
        "Jijiu must NEVER be offered during Huatuo's own turn"
    );
    assert!(matches!(
        validate_action(
            runner_in_turn.state(),
            &p_dying_self,
            &Action::SubmitResponse {
                cards: vec![horse_b],
                as_card: Some(CardKind::Peach),
                skill_id: Some(SkillId::Jijiu),
            },
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Jijiu))
    ));
}

#[test]
fn t2_qun_02_huatuo_qingnang_heal_self_or_ally_and_negative_bounds() {
    // Sub-case A: Qingnang discards 1 Hand card to heal a wounded ally (or self), once per PlayPhase.
    let mut runner = ScenarioBuilder::new(27003)
        .seat_general(Seat(0), GEN_HUATUO)
        .seat_hp(Seat(0), 2, 4)
        .seat_hp(Seat(1), 2, 4)
        .seat_hp(Seat(2), 4, 4) // full HP
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let jink = find_hand_card(runner.state(), Seat(0), CardKind::Jink);
    let equip_horse = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");

    let p = runner.expect_prompt(Seat(0));
    match &p.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills
                    .iter()
                    .any(|s| s.skill_id == SkillId::Qingnang),
                "Qingnang should be listed in usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Negative: cannot discard EquipmentZone card for Qingnang (Hand-only!)
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Qingnang,
                cards: vec![equip_horse],
                targets: vec![Seat(1)],
                option: None,
            },
        )
        .is_err(),
        "Qingnang must reject EquipmentZone cards"
    );

    // Negative: cannot target a full-HP seat
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Qingnang,
                cards: vec![slash],
                targets: vec![Seat(2)],
                option: None,
            },
        )
        .is_err(),
        "Qingnang must reject full-HP targets"
    );

    // Positive: heal wounded ally Seat(1) by discarding Hand card `slash`
    runner
        .apply(Action::UseActiveSkill {
            skill_id: SkillId::Qingnang,
            cards: vec![slash],
            targets: vec![Seat(1)],
            option: None,
        })
        .expect("Qingnang heal ally");

    let p2 = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().zones.zone_of(slash), Zone::DiscardPile);

    // Negative: once-per-phase lock forbids 2nd Qingnang (even on wounded self!)
    assert!(
        validate_action(
            runner.state(),
            &p2,
            &Action::UseActiveSkill {
                skill_id: SkillId::Qingnang,
                cards: vec![jink],
                targets: vec![Seat(0)],
                option: None,
            },
        )
        .is_err(),
        "Qingnang must be limited to once per PlayPhase"
    );

    // Sub-case B: Huatuo can also Qingnang himself when wounded.
    let mut runner_self = ScenarioBuilder::new(27004)
        .seat_general(Seat(0), GEN_HUATUO)
        .seat_hp(Seat(0), 2, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let jink_self = find_hand_card(runner_self.state(), Seat(0), CardKind::Jink);
    runner_self.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Qingnang,
            cards: vec![jink_self],
            targets: vec![Seat(0)],
            option: None,
        },
    );
    let _ = runner_self.expect_prompt(Seat(0));
    assert_eq!(runner_self.state().players[0].hp, 3);
}

#[test]
fn t2_qun_03_jie_lvbu_wushuang_double_jink_no_refund_eight_diagram_and_double_slash_duel() {
    // Sub-case A: Lvbu Slashes Seat(1) wearing EightDiagram + holding 1 Jink.
    // 1st Jink: EightDiagram judges Red (succeeds);
    // 2nd Jink: EightDiagram triggers independently again, judges Black (fails) -> Seat(1) plays hand Jink -> dodged!
    let mut runner = ScenarioBuilder::new(27005)
        .seat_general(Seat(0), GEN_JIE_LVBU)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Peach, Suit::Heart), // 1st EightDiagram: Red -> success
            CardSpec::with_suit(CardKind::Slash, Suit::Spade), // 2nd EightDiagram: Black -> fail
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let jink = find_hand_card(runner.state(), Seat(1), CardKind::Jink);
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

    // 1st EightDiagram trigger (Red -> 1st Jink satisfied)
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    // 2nd EightDiagram trigger independently (Black -> fails, falls back to hand Jink)
    let p_ed2 = runner.expect_prompt(Seat(1));
    assert!(matches!(p_ed2.kind, PromptKind::ChooseTriggerSkill { .. }));
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        })
        .expect("2nd EightDiagram");
    // Now Seat(1) uses hand Jink for 2nd Jink -> Slash completely dodged!
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 4);

    // Sub-case B: Sealed Lvbu (Wushuang is Locked!) Slashes Seat(1) with 1 Jink:
    // Seat(1) plays 1 Jink then Passes 2nd Jink -> 1st Jink is NOT refunded (DiscardPile) and Seat(1) takes 1 Damage!
    let mut runner_norefund = ScenarioBuilder::new(27006)
        .seat_general(Seat(0), GEN_JIE_LVBU)
        .seat_skills_sealed(Seat(0)) // Locked Skill Wushuang still active!
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let sl_b = find_hand_card(runner_norefund.state(), Seat(0), CardKind::Slash);
    let jk_b = find_hand_card(runner_norefund.state(), Seat(1), CardKind::Jink);
    runner_norefund.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_b],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_norefund.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jk_b],
            as_card: None,
            skill_id: None,
        },
    );
    // Asked for 2nd Jink -> Pass
    runner_norefund.act(Seat(1), Action::Pass);
    let back_b = runner_norefund.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_norefund.state().players[1].hp, 3);
    assert_eq!(
        runner_norefund.state().zones.zone_of(jk_b),
        Zone::DiscardPile,
        "1st Jink must NOT be refunded when giving up on 2nd Jink"
    );

    // Sub-case C: Duel with Lvbu (Seat(0) Duels Lvbu at Seat(1)) -> Lvbu plays 1 Slash,
    // then Seat(0) must play 2 Slashes; playing 1 Slash then Passing does NOT refund and deals 1 Damage!
    let mut runner_duel = ScenarioBuilder::new(27007)
        .seat_general(Seat(1), GEN_JIE_LVBU)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let duel_c = find_hand_card(runner_duel.state(), Seat(0), CardKind::Duel);
    let s0_slash = find_hand_card(runner_duel.state(), Seat(0), CardKind::Slash);
    let lvbu_slash = find_hand_card(runner_duel.state(), Seat(1), CardKind::Slash);
    runner_duel.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel_c],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner_duel.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    // Lvbu responds with 1 Slash (only needs 1!)
    runner_duel.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![lvbu_slash],
            as_card: None,
            skill_id: None,
        },
    );
    // Seat(0) must play 2 Slashes: plays 1st Slash, then Passes 2nd Slash!
    runner_duel.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![s0_slash],
            as_card: None,
            skill_id: None,
        },
    );
    runner_duel.act(Seat(0), Action::Pass);
    let back_c = runner_duel.expect_prompt(Seat(0));
    assert!(matches!(back_c.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_duel.state().players[0].hp, 3);
    assert_eq!(
        runner_duel.state().zones.zone_of(s0_slash),
        Zone::DiscardPile,
        "1st Duel Slash must NOT be refunded when giving up on 2nd Slash"
    );
}

#[test]
fn t2_qun_04_jie_lvbu_liyu_judge_card_hand_equip_third_party_duel_and_bounds() {
    // Sub-case A: Lvbu deals Slash damage to Seat(1), triggers Liyu, takes JudgeZone Indulgence
    // (non-equipment) -> Seat(1) draws 1 card!
    let mut runner_judge = ScenarioBuilder::new(27008)
        .seat_general(Seat(0), GEN_JIE_LVBU)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_a = find_hand_card(runner_judge.state(), Seat(0), CardKind::Slash);
    let judge_card = runner_judge.state().zones.judge_zone(Seat(1))[0].card_id;
    let expected_draw = runner_judge.state().zones.draw_pile()[0];

    runner_judge.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_a],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_judge.act(Seat(1), Action::Pass); // Pass Jink -> 1 Damage

    let p_liyu = runner_judge.expect_prompt(Seat(0));
    match &p_liyu.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::DamageDealt);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Liyu));
        }
        other => panic!("expected Liyu trigger prompt, got {other:?}"),
    }
    runner_judge
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Liyu,
        })
        .expect("trigger Liyu");

    let p_cz = runner_judge.expect_prompt(Seat(0));
    match &p_cz.kind {
        PromptKind::ChooseZoneCard {
            target,
            allow_judge,
            reason,
            ..
        } => {
            assert_eq!(*target, Seat(1));
            assert!(*allow_judge);
            assert_eq!(*reason, ChooseZoneReason::Liyu);
        }
        other => panic!("expected ChooseZoneCard(Liyu), got {other:?}"),
    }
    runner_judge
        .apply(Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: 0 },
        })
        .expect("pick judge card");

    let back_a = runner_judge.expect_prompt(Seat(0));
    assert!(matches!(back_a.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_judge.state().zones.zone_of(judge_card),
        Zone::Hand(Seat(0))
    );
    assert_eq!(
        runner_judge.state().zones.zone_of(expected_draw),
        Zone::Hand(Seat(1)),
        "non-equipment Liyu pick must make injured target draw 1 card"
    );

    // Sub-case B: Blind-picking an Equipment card from Hand triggers third-party virtual Duel
    // chosen by injured Seat(1), which CAN be Nullified and triggers Wushuang (2 Slashes)!
    let mut runner_eq = ScenarioBuilder::new(27009)
        .seat_general(Seat(0), GEN_JIE_LVBU)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Chitu)]) // Equipment card in Hand!
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)]) // Only 1 Slash -> loses Wushuang Duel!
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_b = find_hand_card(runner_eq.state(), Seat(0), CardKind::Slash);
    let hand_horse = find_hand_card(runner_eq.state(), Seat(1), CardKind::Chitu);
    let s2_slash = find_hand_card(runner_eq.state(), Seat(2), CardKind::Slash);

    runner_eq.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_b],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_eq.act(Seat(1), Action::Pass); // 1 Damage
    runner_eq.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Liyu,
        },
    );
    runner_eq.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );

    // Injured Seat(1) must choose a legal 3rd party (neither Lvbu Seat(0) nor self Seat(1))!
    let p_target = runner_eq.expect_prompt(Seat(1));
    match &p_target.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            allow_pass,
            eligible_targets,
            reason,
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert!(!*allow_pass);
            assert_eq!(*reason, SelectTargetsReason::LiyuDuel);
            assert!(!eligible_targets.contains(&Seat(0)));
            assert!(!eligible_targets.contains(&Seat(1)));
            assert!(eligible_targets.contains(&Seat(2)));
        }
        other => panic!("expected SelectTargets(LiyuDuel) for Seat(1), got {other:?}"),
    }
    runner_eq
        .apply(Action::ConfirmTargets {
            targets: vec![Seat(2)],
        })
        .expect("choose 3rd party Seat(2)");

    // Must open Nullify window first!
    let p_nullify = runner_eq.expect_prompt(Seat(0));
    assert!(matches!(
        p_nullify.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(_),
            ..
        }
    ));
    let _ = runner_eq.pass_until(|p| {
        p.seat == Seat(2)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    // Seat(2) plays 1st Slash, then Passes 2nd Slash (Wushuang!) -> takes 1 Damage!
    runner_eq.act(
        Seat(2),
        Action::SubmitResponse {
            cards: vec![s2_slash],
            as_card: None,
            skill_id: None,
        },
    );
    runner_eq.act(Seat(2), Action::Pass);

    let back_b = runner_eq.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_eq.state().zones.zone_of(hand_horse),
        Zone::Hand(Seat(0))
    );
    assert_eq!(runner_eq.state().players[2].hp, 3);
    assert_eq!(runner_eq.state().zones.zone_of(s2_slash), Zone::DiscardPile);

    // Sub-case C: No legal 3rd party (only Lvbu and Seat(1) alive) -> skips Duel cleanly!
    let mut runner_no3 = ScenarioBuilder::new(27010)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GEN_JIE_LVBU)
        .seat_hp(Seat(1), 4, 4)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_c = find_hand_card(runner_no3.state(), Seat(0), CardKind::Slash);
    let horse_c = runner_no3
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");
    runner_no3.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_c],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_no3.act(Seat(1), Action::Pass);
    runner_no3.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Liyu,
        },
    );
    runner_no3.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::OffensiveHorse,
            },
        },
    );
    // Returns directly to Lvbu's PlayPhase with no Duel prompt!
    let back_c = runner_no3.expect_prompt(Seat(0));
    assert!(matches!(back_c.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_no3.state().zones.zone_of(horse_c),
        Zone::Hand(Seat(0))
    );

    // Sub-case D: Propagated FireSlash chain damage does NOT trigger Liyu on secondary chained target!
    let mut runner_chain = ScenarioBuilder::new(27011)
        .seat_general(Seat(0), GEN_JIE_LVBU)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let fslash = find_hand_card(runner_chain.state(), Seat(0), CardKind::FireSlash);
    runner_chain.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fslash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_chain.act(Seat(1), Action::Pass); // 1 Fire damage to Seat(1) (0 cards -> no Liyu), then conducts to Seat(2) -> NO Liyu!
    let back_d = runner_chain.expect_prompt(Seat(0));
    assert!(matches!(back_d.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_chain.state().players[1].hp, 3);
    assert_eq!(runner_chain.state().players[2].hp, 3);
    assert_eq!(runner_chain.state().zones.hand(Seat(2)).len(), 1);
}

#[test]
fn t2_qun_05_jie_diaochan_lijian_skip_nullify_target_order_and_negative_bounds() {
    // Sub-case A: Diaochan (Seat 0) discards an EquipmentZone card for Lijian(t1=Seat(1), t2=Seat(2)=Lvbu)
    // while Seat(3) holds Nullification -> Nullify window is COMPLETELY SKIPPED!
    // t1 (Seat 1) responds with Slash FIRST (and needs 2 Slashes due to t2=Lvbu's Wushuang!).
    let mut runner = ScenarioBuilder::new(27012)
        .seat_general(Seat(0), GEN_JIE_DIAOCHAN)
        .seat_gender(Seat(1), Gender::Male)
        .seat_hp(Seat(1), 4, 4)
        .seat_general(Seat(2), GEN_JIE_LVBU) // Male!
        .seat_hp(Seat(2), 4, 4)
        .seat_gender(Seat(3), Gender::Female)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let equip_horse = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");
    let hand_jink = find_hand_card(runner.state(), Seat(0), CardKind::Jink);
    let s1_slash = find_hand_card(runner.state(), Seat(1), CardKind::Slash);

    let p = runner.expect_prompt(Seat(0));
    match &p.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Lijian),
                "Lijian should be listed in usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Negative validations: female target, self target, duplicate target
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![equip_horse],
                targets: vec![Seat(3), Seat(2)], // Seat(3) is Female
                option: None,
            },
        )
        .is_err(),
        "Lijian must reject female t1"
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![equip_horse],
                targets: vec![Seat(1), Seat(3)], // Seat(3) is Female
                option: None,
            },
        )
        .is_err(),
        "Lijian must reject female t2"
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![equip_horse],
                targets: vec![Seat(1), Seat(1)], // duplicate
                option: None,
            },
        )
        .is_err(),
        "Lijian must reject duplicate targets"
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![equip_horse],
                targets: vec![Seat(0), Seat(1)], // self
                option: None,
            },
        )
        .is_err(),
        "Lijian must reject self"
    );

    // Positive: Lijian with EquipmentZone discard -> skips Nullify -> goes straight to Seat(1) Duel Slash!
    runner
        .apply(Action::UseActiveSkill {
            skill_id: SkillId::Lijian,
            cards: vec![equip_horse],
            targets: vec![Seat(1), Seat(2)],
            option: None,
        })
        .expect("Lijian valid");

    let p_duel = runner.expect_prompt(Seat(1));
    assert!(
        matches!(
            p_duel.kind,
            PromptKind::RespondCard {
                respond_kind: RespondKind::Respond,
                nullify_ctx: None,
                source_seat: Some(Seat(2)),
                target_seat: Some(Seat(1)),
                ..
            }
        ),
        "Jie Lijian must skip Nullify and ask t1 (Seat 1) to Respond Slash first, got {p_duel:?}"
    );
    // Seat(1) plays 1 Slash, then Passes 2nd Slash (t2=Lvbu Wushuang!) -> takes 1 Damage from Seat(2)!
    runner
        .apply(Action::SubmitResponse {
            cards: vec![s1_slash],
            as_card: None,
            skill_id: None,
        })
        .expect("1st Slash");
    runner.act(Seat(1), Action::Pass); // 2nd Slash pass -> 1 Damage

    let p_back = runner.expect_prompt(Seat(0));
    assert!(matches!(p_back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().zones.zone_of(equip_horse), Zone::DiscardPile);

    // Negative: once-per-phase lock forbids 2nd Lijian
    assert!(
        validate_action(
            runner.state(),
            &p_back,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![hand_jink],
                targets: vec![Seat(1), Seat(2)],
                option: None,
            },
        )
        .is_err(),
        "Lijian must be limited to once per PlayPhase"
    );
}

#[test]
fn t2_qun_06_jie_diaochan_biyue_one_card_vs_empty_hand_two_cards() {
    // Sub-case A: Non-empty hand (1 card) at Phase::End -> Biyue draws 1 card (total 2).
    let mut runner_nonempty = ScenarioBuilder::new(27013)
        .seat_general(Seat(0), GEN_JIE_DIAOCHAN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
        ])
        .start_at(Seat(0), Phase::End)
        .build();

    let p_a = runner_nonempty.expect_prompt(Seat(0));
    match &p_a.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhaseEndStart);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Biyue));
        }
        other => panic!("expected Biyue trigger prompt, got {other:?}"),
    }
    runner_nonempty
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Biyue,
        })
        .expect("trigger Biyue");

    let next_a = runner_nonempty.expect_prompt(Seat(1));
    assert!(matches!(next_a.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_nonempty.state().zones.hand(Seat(0)).len(),
        2,
        "Biyue with non-empty hand must draw 1 card"
    );

    // Sub-case B: Empty hand (0 cards) at Phase::End -> Biyue draws 2 cards!
    let mut runner_empty = ScenarioBuilder::new(27014)
        .seat_general(Seat(0), GEN_JIE_DIAOCHAN)
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
        ])
        .start_at(Seat(0), Phase::End)
        .build();

    runner_empty.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Biyue,
        },
    );
    let next_b = runner_empty.expect_prompt(Seat(1));
    assert!(matches!(next_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_empty.state().zones.hand(Seat(0)).len(),
        2,
        "Jie Biyue with empty hand must draw 2 cards"
    );

    // Sub-case C: Passing Biyue draws 0; sealed Diaochan gets NO Biyue prompt.
    let mut runner_pass = ScenarioBuilder::new(27015)
        .seat_general(Seat(0), GEN_JIE_DIAOCHAN)
        .start_at(Seat(0), Phase::End)
        .build();
    runner_pass.act(Seat(0), Action::Pass);
    let next_c = runner_pass.expect_prompt(Seat(1));
    assert!(matches!(next_c.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_pass.state().zones.hand(Seat(0)).len(), 0);

    let mut runner_sealed = ScenarioBuilder::new(27016)
        .seat_general(Seat(0), GEN_JIE_DIAOCHAN)
        .seat_skills_sealed(Seat(0))
        .start_at(Seat(0), Phase::End)
        .build();
    let next_d = runner_sealed.expect_prompt(Seat(1));
    assert!(matches!(next_d.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_sealed.state().zones.hand(Seat(0)).len(), 0);
}

#[test]
fn t2_qun_07_yuanshao_luanji_combinatorial_validation_and_bounded_legal_actions() {
    // Yuanshao holds 7 Spades + 2 Hearts = C(7,2) + C(2,2) = 22 legal Luanji pairs, plus 1 Club equip.
    // Verify:
    // 1. `legal_actions` emits a bounded deterministic representative set (<= 16 Luanji actions)
    //    covering BOTH Spade and Heart suits.
    // 2. `validate_action` accepts 100% of legal pairs (including pairs beyond the 16 cap, in any order!).
    // 3. `validate_action` rejects mismatched suits (Spade + Heart), duplicate card, and EquipmentZone card.
    // 4. Applying Luanji resolves ArcheryAttack dealing 1 damage to all other alive seats who pass Jink.
    let mut runner = ScenarioBuilder::new(27017)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_YUANSHAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::RenwangShield, Suit::Club),
        )
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let spades: Vec<CardId> = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .filter(|&c| card_def(c).suit == Suit::Spade)
        .collect();
    let hearts: Vec<CardId> = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .filter(|&c| card_def(c).suit == Suit::Heart)
        .collect();
    let club_hand = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Club)
        .expect("club in hand");
    let club_equip = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .expect("club equip");
    assert_eq!(spades.len(), 7);
    assert_eq!(hearts.len(), 2);

    let p = runner.expect_prompt(Seat(0));
    match &p.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Luanji),
                "Luanji must appear in usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    let mut actions = Vec::new();
    legal_actions(runner.state(), &p, &mut actions);
    let luanji_actions: Vec<&Action> = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseCard {
                    skill_id: Some(SkillId::Luanji),
                    ..
                }
            )
        })
        .collect();
    assert!(
        !luanji_actions.is_empty() && luanji_actions.len() <= 16,
        "Luanji legal_actions must be bounded in 1..=16, got {}",
        luanji_actions.len()
    );
    assert!(
        luanji_actions.iter().any(|a| matches!(
            a,
            Action::UseCard { cards, .. } if cards.len() == 2 && card_def(cards[0]).suit == Suit::Heart
        )),
        "bounded Luanji set should include Heart pair representative alongside Spades"
    );

    // 100% validation check across ALL 21 Spade pairs (even reversed) + Heart pair!
    for i in 0..spades.len() {
        for j in (i + 1)..spades.len() {
            let act_fwd = Action::UseCard {
                cards: vec![spades[i], spades[j]],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            };
            assert!(
                validate_action(runner.state(), &p, &act_fwd).is_ok(),
                "validate_action must accept arbitrary Spade pair ({i}, {j})"
            );
        }
    }
    let rev_last_pair = Action::UseCard {
        cards: vec![spades[6], spades[5]],
        targets: vec![],
        as_card: Some(CardKind::ArcheryAttack),
        recast: false,
        skill_id: Some(SkillId::Luanji),
    };
    assert!(validate_action(runner.state(), &p, &rev_last_pair).is_ok());

    // Negative validations
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![spades[0], hearts[0]],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            },
        )
        .is_err(),
        "Luanji must reject different suits"
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![spades[0], spades[0]],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            },
        )
        .is_err(),
        "Luanji must reject duplicate card"
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![club_hand, club_equip],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            },
        )
        .is_err(),
        "Luanji must reject EquipmentZone cards (Hand-only)"
    );

    // Apply the last reversed Spade pair -> hits Seat(1) and Seat(2)!
    runner.apply(rev_last_pair).expect("apply Luanji");
    let _ = runner
        .pass_until(|pr| pr.seat == Seat(0) && matches!(pr.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().players[2].hp, 3);
    assert_eq!(runner.state().zones.zone_of(spades[5]), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(spades[6]), Zone::DiscardPile);
}

#[test]
fn t2_qun_08_yuanshao_xueyi_dynamic_hand_limit_lord_and_death_drop() {
    // Sub-case A: Lord Yuanshao (Seat 0, hp=4) with 2 other alive Qun seats (Seat 1 Huatuo, Seat 2 Lvbu)
    // has max_hand_size = 4 + 2*2 = 8. After Seat 1 dies, max_hand_size dynamically drops to 4 + 2*1 = 6,
    // forcing a 2-card discard in Phase::Discard!
    let mut runner = ScenarioBuilder::new(27018)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(0), GEN_YUANSHAO)
        .seat_general(Seat(1), GEN_HUATUO) // Qun
        .seat_general(Seat(2), GEN_JIE_LVBU) // Qun
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 1, 3)
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    assert_eq!(
        max_hand_size(runner.state(), Seat(0)),
        8,
        "Lord Yuanshao (hp=4) with 2 other alive Qun seats must have hand limit 8"
    );

    // Yuanshao kills Rebel Qun Seat(1) -> draws 3 cards (5 remaining + 3 = 8 hand cards),
    // while Xueyi hand limit dynamically drops from 8 to 6 (only 1 other alive Qun seat left)!
    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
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
    let _ = runner
        .pass_until(|pr| pr.seat == Seat(0) && matches!(pr.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner.state().players[1].alive);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 8);
    assert_eq!(
        max_hand_size(runner.state(), Seat(0)),
        6,
        "after 1 Qun seat dies, Xueyi hand limit must dynamically drop to 6"
    );

    runner.act(Seat(0), Action::EndPlayPhase);
    let p_discard = runner.expect_prompt(Seat(0));
    match &p_discard.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            reason,
            ..
        } => {
            assert_eq!(*reason, SelectCardsReason::DiscardPhase);
            assert_eq!(*min_count, 2, "must discard 8 - 6 = 2 cards");
            assert_eq!(*max_count, 2);
        }
        other => panic!("expected DiscardPhase SelectCards(2), got {other:?}"),
    }

    // Sub-case B: Non-Lord Yuanshao gets +0 bonus; Sealed Lord Yuanshao STILL gets Xueyi (Locked Skill!).
    let runner_rebel = ScenarioBuilder::new(27019)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_YUANSHAO)
        .seat_general(Seat(2), GEN_HUATUO)
        .seat_hp(Seat(1), 4, 4)
        .start_at(Seat(1), Phase::Play)
        .build();
    assert_eq!(
        max_hand_size(runner_rebel.state(), Seat(1)),
        4,
        "non-Lord Yuanshao must NOT gain Xueyi hand limit bonus"
    );

    let runner_sealed = ScenarioBuilder::new(27020)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_YUANSHAO)
        .seat_general(Seat(1), GEN_HUATUO)
        .seat_skills_sealed(Seat(0))
        .seat_hp(Seat(0), 4, 5)
        .start_at(Seat(0), Phase::Play)
        .build();
    assert_eq!(
        max_hand_size(runner_sealed.state(), Seat(0)),
        6,
        "Xueyi is a Locked Skill and must remain active even while sealed"
    );
}

#[test]
fn t2_qun_09_zhangjiao_leiji_eight_diagram_kills_attacker_lifo_interrupt_and_hand_jink() {
    // Sub-case A: Rebel Seat(1) (2 HP) Slashes Lord Zhangjiao (Seat 0, wearing EightDiagram).
    // EightDiagram judges Red Heart -> virtual Jink triggers Leiji -> targets Seat(1) ->
    // Judge flips Spade -> 2 Thunder Damage kills Seat(1) -> LIFO unwind interrupts Seat(1)'s
    // Slash & PlayPhase, advancing cleanly to Seat(2)'s turn, while Zhangjiao draws 3 (kill Rebel)!
    let mut runner = ScenarioBuilder::new(27021)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(0), GEN_ZHANGJIAO)
        .seat_hp(Seat(1), 2, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Peach, Suit::Heart), // EightDiagram judge: Red!
            CardSpec::with_suit(CardKind::Slash, Suit::Spade), // Leiji judge: Spade!
        ])
        .start_at(Seat(1), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(1), CardKind::Slash);
    runner.act(
        Seat(1),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Zhangjiao triggers EightDiagram -> passes optional Guidao (EightDiagram itself is Black!) -> Red Heart succeeds!
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    let p_leiji = runner.pass_until(|pr| {
        pr.seat == Seat(0)
            && matches!(
                pr.kind,
                PromptKind::ChooseTriggerSkill {
                    timing: Timing::CardUsing,
                    ..
                }
            )
    });
    match &p_leiji.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::CardUsing);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Leiji));
        }
        other => panic!("expected Leiji trigger prompt, got {other:?}"),
    }
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Leiji,
        })
        .expect("trigger Leiji");

    let p_target = runner.expect_prompt(Seat(0));
    match &p_target.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            reason,
            eligible_targets,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert_eq!(*reason, SelectTargetsReason::Leiji);
            assert!(eligible_targets.contains(&Seat(1)));
        }
        other => panic!("expected SelectTargets(Leiji), got {other:?}"),
    }
    runner
        .apply(Action::ConfirmTargets {
            targets: vec![Seat(1)],
        })
        .expect("Leiji target Seat(1)");

    // Spade judged -> 2 Thunder Damage kills Seat(1) -> Dying passes -> LIFO unwind advances to Seat(2) PlayPhase!
    let _ = runner
        .pass_until(|pr| pr.seat == Seat(2) && matches!(pr.kind, PromptKind::PlayPhase { .. }));
    assert!(
        !runner.state().players[1].alive,
        "Leiji Spade must kill 2-HP attacker Seat(1)"
    );
    assert_eq!(
        runner.state().zones.zone_of(slash),
        Zone::DiscardPile,
        "LIFO unwind must flush interrupted Slash from ProcessingZone to DiscardPile"
    );
    assert_eq!(
        runner.state().zones.hand(Seat(0)).len(),
        3,
        "Zhangjiao must draw 3 cards for killing Rebel Seat(1) via Leiji"
    );

    // Sub-case B: Responding physical Jink to ArcheryAttack (`Timing::CardResponded`) triggers Leiji;
    // Club (non-Spade) judge deals 0 damage!
    let mut runner_arch = ScenarioBuilder::new(27022)
        .seat_general(Seat(1), GEN_ZHANGJIAO)
        .seat_hp(Seat(0), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ArcheryAttack)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Club)]) // non-Spade!
        .start_at(Seat(0), Phase::Play)
        .build();

    let archery = find_hand_card(runner_arch.state(), Seat(0), CardKind::ArcheryAttack);
    let jink = find_hand_card(runner_arch.state(), Seat(1), CardKind::Jink);
    runner_arch.act(
        Seat(0),
        Action::UseCard {
            cards: vec![archery],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner_arch.pass_until(|pr| {
        pr.seat == Seat(1)
            && matches!(
                pr.kind,
                PromptKind::RespondCard {
                    respond_kind: RespondKind::Respond,
                    nullify_ctx: None,
                    ..
                }
            )
    });
    runner_arch.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );

    let p_leiji_b = runner_arch.expect_prompt(Seat(1));
    match &p_leiji_b.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::CardResponded);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Leiji));
        }
        other => panic!("expected Leiji(CardResponded), got {other:?}"),
    }
    runner_arch
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Leiji,
        })
        .expect("trigger Leiji on Respond");
    runner_arch.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(0)],
        },
    );
    let _ = runner_arch
        .pass_until(|pr| pr.seat == Seat(0) && matches!(pr.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_arch.state().players[0].hp,
        4,
        "non-Spade Leiji judge must deal 0 damage"
    );
}

#[test]
fn t2_qun_10_zhangjiao_guidao_black_hand_or_equip_swap_and_once_per_window() {
    // Sub-case A: Seat(0) judges Indulgence (initial card: Red Heart Peach).
    // Wounded Zhangjiao (Seat 1, 2/3 HP) wears Black SilverLion (Club) + holds Red Jink in Hand.
    // Guidao accepts ONLY Black SilverLion (rejects Red Jink), swaps judge card to Club (Indulgence hits!),
    // obtains original Red Heart judge card into Zhangjiao's Hand, AND losing SilverLion heals Zhangjiao +1 HP!
    let mut runner = ScenarioBuilder::new(27023)
        .seat_general(Seat(1), GEN_ZHANGJIAO)
        .seat_hp(Seat(1), 2, 3)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::SilverLion, Suit::Club),
        )
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)]) // initial judge card
        .start_at(Seat(0), Phase::Judge)
        .build();

    let silver_lion = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .expect("SilverLion equipped");
    let red_jink = find_hand_card(runner.state(), Seat(1), CardKind::Jink);
    let orig_judge_card = runner.state().zones.draw_pile()[0];

    let _ = runner.pass_until(|pr| {
        pr.seat == Seat(1)
            && matches!(
                pr.kind,
                PromptKind::ChooseTriggerSkill {
                    timing: Timing::JudgeRetrial,
                    ..
                }
            )
    });
    runner
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Guidao,
        })
        .expect("trigger Guidao");

    let p_retrial = runner.expect_prompt(Seat(1));
    match &p_retrial.kind {
        PromptKind::SelectCards {
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!(*reason, SelectCardsReason::Retrial);
            assert_eq!(selectable_cards, &vec![silver_lion]);
        }
        other => panic!("expected Retrial SelectCards, got {other:?}"),
    }
    assert!(
        validate_action(
            runner.state(),
            &p_retrial,
            &Action::ConfirmCards {
                cards: vec![red_jink],
            },
        )
        .is_err(),
        "Guidao must reject red cards"
    );

    runner
        .apply(Action::ConfirmCards {
            cards: vec![silver_lion],
        })
        .expect("Guidao with Black SilverLion");

    // Indulgence resolved as Club -> Seat(0) skips PlayPhase -> advances to Seat(1) PlayPhase!
    let next = runner.expect_prompt(Seat(1));
    assert!(
        matches!(next.kind, PromptKind::PlayPhase { .. }),
        "Indulgence retried to Club must skip Seat(0)'s PlayPhase"
    );
    assert_eq!(
        runner.state().zones.zone_of(orig_judge_card),
        Zone::Hand(Seat(1)),
        "Guidao must return original judge card to Zhangjiao's Hand"
    );
    assert_eq!(
        runner.state().zones.zone_of(silver_lion),
        Zone::DiscardPile,
        "replacement card must move to DiscardPile after Judge completes"
    );
    assert_eq!(
        runner.state().players[1].hp,
        3,
        "losing SilverLion via Guidao must trigger SilverLion +1 HP recovery"
    );

    // Sub-case B: Once-per-window guard with Zhangjiao (Seat 1) + Jie Simayi (Seat 2) on same Judge:
    // Zhangjiao retrials once -> Jie Simayi retrials once -> Zhangjiao is NOT asked a second time!
    let mut runner_once = ScenarioBuilder::new(27024)
        .seat_general(Seat(1), GEN_ZHANGJIAO)
        .seat_general(Seat(2), GEN_JIE_SIMAYI)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
            ],
        )
        .seat_hand(
            Seat(2),
            &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)])
        .start_at(Seat(0), Phase::Judge)
        .build();

    let zj_spade = runner_once
        .state()
        .zones
        .hand(Seat(1))
        .iter()
        .copied()
        .find(|&c| card_def(c).suit == Suit::Spade)
        .expect("Spade");
    let smy_heart = find_hand_card(runner_once.state(), Seat(2), CardKind::Peach);

    let _ = runner_once.pass_until(|pr| {
        pr.seat == Seat(1)
            && matches!(
                pr.kind,
                PromptKind::ChooseTriggerSkill {
                    timing: Timing::JudgeRetrial,
                    ..
                }
            )
    });
    runner_once
        .apply(Action::TriggerSkill {
            skill_id: SkillId::Guidao,
        })
        .unwrap();
    runner_once.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![zj_spade],
        },
    );
    // Now Jie Simayi retrials to Heart
    runner_once.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    runner_once.act(
        Seat(2),
        Action::ConfirmCards {
            cards: vec![smy_heart],
        },
    );
    // Judge immediately resolves as Heart -> Seat(0) reaches PlayPhase (Zhangjiao NOT asked twice!)
    let p0 = runner_once.expect_prompt(Seat(0));
    assert!(matches!(p0.kind, PromptKind::PlayPhase { .. }));
}

#[test]
fn t2_qun_11_zhangjiao_huangtian_cross_seat_qun_active_skill_and_bounds() {
    // Sub-case A: Lord Zhangjiao (Seat 0) is alive -> Qun ally Huatuo (Seat 1) uses Huangtian
    // to show & give 1 Hand Jink to Seat(0), once per PlayPhase; rejects Slash;
    // then Qun ally Lvbu (Seat 2) gives 1 Hand Lightning to Seat(0).
    let mut runner = ScenarioBuilder::new(27025)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_ZHANGJIAO)
        .seat_general(Seat(1), GEN_HUATUO) // Qun
        .seat_general(Seat(2), GEN_JIE_LVBU) // Qun
        .seat_general(Seat(3), GEN_JIE_CAOCAO) // Wei (non-Qun!)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Lightning),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Lightning)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(1), Phase::Play)
        .build();

    let s1_jink = find_hand_card(runner.state(), Seat(1), CardKind::Jink);
    let s1_slash = find_hand_card(runner.state(), Seat(1), CardKind::Slash);
    let s1_lightning = find_hand_card(runner.state(), Seat(1), CardKind::Lightning);
    let s2_lightning = find_hand_card(runner.state(), Seat(2), CardKind::Lightning);
    let s3_jink = find_hand_card(runner.state(), Seat(3), CardKind::Jink);

    let p1 = runner.expect_prompt(Seat(1));
    match &p1.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills
                    .iter()
                    .any(|s| s.skill_id == SkillId::Huangtian),
                "other Qun seat must see Lord Zhangjiao's Huangtian in usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Negative: cannot give Slash via Huangtian
    assert!(
        validate_action(
            runner.state(),
            &p1,
            &Action::UseActiveSkill {
                skill_id: SkillId::Huangtian,
                cards: vec![s1_slash],
                targets: vec![Seat(0)],
                option: None,
            },
        )
        .is_err(),
        "Huangtian must reject non-Jink/non-Lightning cards"
    );

    // Positive: give Jink to Lord Zhangjiao -> CardShown emitted & moved to Seat(0)'s Hand
    let _ = runner.take_events();
    runner
        .apply(Action::UseActiveSkill {
            skill_id: SkillId::Huangtian,
            cards: vec![s1_jink],
            targets: vec![Seat(0)],
            option: None,
        })
        .expect("Huangtian give Jink");

    let p1_after = runner.expect_prompt(Seat(1));
    assert_eq!(runner.state().zones.zone_of(s1_jink), Zone::Hand(Seat(0)));
    assert!(
        runner.events().iter().any(|e| matches!(
            e,
            GameEvent::CardShown {
                seat: Seat(1),
                card_id,
                ..
            } if *card_id == s1_jink
        )),
        "Huangtian must emit CardShown for the handed-over card"
    );

    // Once-per-phase lock forbids giving Lightning in the same PlayPhase
    assert!(
        validate_action(
            runner.state(),
            &p1_after,
            &Action::UseActiveSkill {
                skill_id: SkillId::Huangtian,
                cards: vec![s1_lightning],
                targets: vec![Seat(0)],
                option: None,
            },
        )
        .is_err(),
        "Huangtian must be limited to once per PlayPhase per Qun seat"
    );

    // Advance to Seat(2) (Lvbu, Qun) -> gives Lightning to Lord Zhangjiao!
    runner.act(Seat(1), Action::EndPlayPhase);
    let p2 = runner.expect_prompt(Seat(2));
    assert!(matches!(p2.kind, PromptKind::PlayPhase { .. }));
    runner
        .apply(Action::UseActiveSkill {
            skill_id: SkillId::Huangtian,
            cards: vec![s2_lightning],
            targets: vec![Seat(0)],
            option: None,
        })
        .expect("Huangtian give Lightning");
    let _ = runner.expect_prompt(Seat(2));
    assert_eq!(
        runner.state().zones.zone_of(s2_lightning),
        Zone::Hand(Seat(0))
    );

    // Advance to Seat(3) (Jie Caocao, Wei) -> non-Qun CANNOT use Huangtian!
    runner.act(Seat(2), Action::EndPlayPhase);
    let p3 = runner.expect_prompt(Seat(3));
    assert!(
        validate_action(
            runner.state(),
            &p3,
            &Action::UseActiveSkill {
                skill_id: SkillId::Huangtian,
                cards: vec![s3_jink],
                targets: vec![Seat(0)],
                option: None,
            },
        )
        .is_err(),
        "non-Qun seat must NOT be able to use Huangtian"
    );

    // Sub-case B: Lord Zhangjiao himself CANNOT use Huangtian; Rebel Zhangjiao does NOT grant Huangtian!
    let mut runner_self = ScenarioBuilder::new(27026)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_ZHANGJIAO)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let zj_jink = find_hand_card(runner_self.state(), Seat(0), CardKind::Jink);
    let pz = runner_self.expect_prompt(Seat(0));
    assert!(
        validate_action(
            runner_self.state(),
            &pz,
            &Action::UseActiveSkill {
                skill_id: SkillId::Huangtian,
                cards: vec![zj_jink],
                targets: vec![Seat(0)],
                option: None,
            },
        )
        .is_err(),
        "Lord Zhangjiao cannot use Huangtian himself"
    );

    let mut runner_nonlord = ScenarioBuilder::new(27027)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_ZHANGJIAO) // Rebel Zhangjiao -> NOT Lord!
        .seat_general(Seat(2), GEN_HUATUO) // Qun
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(2), Phase::Play)
        .build();
    let ht_jink = find_hand_card(runner_nonlord.state(), Seat(2), CardKind::Jink);
    let p_nl = runner_nonlord.expect_prompt(Seat(2));
    assert!(
        validate_action(
            runner_nonlord.state(),
            &p_nl,
            &Action::UseActiveSkill {
                skill_id: SkillId::Huangtian,
                cards: vec![ht_jink],
                targets: vec![Seat(1)],
                option: None,
            },
        )
        .is_err(),
        "non-Lord Zhangjiao must NOT activate Lord Skill Huangtian"
    );
}

#[test]
fn t2_qun_12_jiaxu_wansha_allows_self_and_dying_blocks_third_party_peach_and_jijiu() {
    // Sub-case A: During Jiaxu's turn (even sealed -> Locked Skill Wansha!), Seat(2) drops to 0 HP.
    // Third-party Huatuo (Seat 1) holds Peach + Red card, Seat(3) holds Peach -> BOTH are skipped!
    // Only Jiaxu (Seat 0) and dying Seat(2) are asked.
    let mut runner = ScenarioBuilder::new(27028)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_skills_sealed(Seat(0)) // Wansha is Locked!
        .seat_general(Seat(1), GEN_HUATUO)
        .seat_hp(Seat(0), 2, 3)
        .seat_hp(Seat(2), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Alcohol)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let duel = find_hand_card(runner.state(), Seat(0), CardKind::Duel);
    let jiaxu_peach = find_hand_card(runner.state(), Seat(0), CardKind::Peach);
    let s2_alcohol = find_hand_card(runner.state(), Seat(2), CardKind::Alcohol);

    // Jiaxu can self-use Peach in his own PlayPhase!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![jiaxu_peach],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 3);

    // Jiaxu Duels Seat(2) -> Seat(2) drops to 0 HP!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner.pass_until(|pr| {
        pr.seat == Seat(2)
            && matches!(
                pr.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    runner.act(Seat(2), Action::Pass); // 1 Damage -> Dying!

    // 1. Jiaxu (Seat 0) IS asked Dying rescue -> passes
    let p_jx = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_jx.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    runner.apply(Action::Pass).expect("Jiaxu passes rescue");

    // 2. Seat(1) (Huatuo with Peach & Jijiu!) is COMPLETELY SKIPPED -> prompt goes directly to dying Seat(2)!
    let p_dying = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_dying.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    runner
        .apply(Action::SubmitResponse {
            cards: vec![s2_alcohol],
            as_card: None,
            skill_id: None,
        })
        .expect("dying seat self-rescues with Alcohol");
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[2].hp, 1);

    // Sub-case B: Jiaxu CAN rescue dying Seat(2) with Peach during Jiaxu's turn.
    let mut runner_save = ScenarioBuilder::new(27029)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_hp(Seat(2), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let duel_b = find_hand_card(runner_save.state(), Seat(0), CardKind::Duel);
    let peach_b = find_hand_card(runner_save.state(), Seat(0), CardKind::Peach);
    runner_save.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel_b],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner_save.pass_until(|pr| {
        pr.seat == Seat(2)
            && matches!(
                pr.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    runner_save.act(Seat(2), Action::Pass); // Dying
    runner_save.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![peach_b],
            as_card: None,
            skill_id: None,
        },
    );
    let _ = runner_save.expect_prompt(Seat(0));
    assert_eq!(runner_save.state().players[2].hp, 1);

    // Sub-case C: Outside Jiaxu's turn (Seat 3's turn), third-party Huatuo (Seat 1) CAN rescue Seat(2)!
    let mut runner_other_turn = ScenarioBuilder::new(27030)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_general(Seat(1), GEN_HUATUO)
        .seat_hp(Seat(2), 1, 4)
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Duel)])
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Heart)],
        )
        .start_at(Seat(3), Phase::Play)
        .build();
    let duel_c = find_hand_card(runner_other_turn.state(), Seat(3), CardKind::Duel);
    let red_c = find_hand_card(runner_other_turn.state(), Seat(1), CardKind::Slash);
    runner_other_turn.act(
        Seat(3),
        Action::UseCard {
            cards: vec![duel_c],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = runner_other_turn.pass_until(|pr| {
        pr.seat == Seat(2)
            && matches!(
                pr.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    runner_other_turn.act(Seat(2), Action::Pass); // Dying!
    let p_ht = runner_other_turn.pass_until(|pr| {
        pr.seat == Seat(1)
            && matches!(
                pr.kind,
                PromptKind::RespondCard {
                    dying_ctx: Some(_),
                    ..
                }
            )
    });
    assert_eq!(p_ht.seat, Seat(1));
    runner_other_turn
        .apply(Action::SubmitResponse {
            cards: vec![red_c],
            as_card: Some(CardKind::Peach),
            skill_id: Some(SkillId::Jijiu),
        })
        .expect("out of Jiaxu's turn, Huatuo rescues dying Seat(2)");
    let _ = runner_other_turn.expect_prompt(Seat(3));
    assert_eq!(runner_other_turn.state().players[2].hp, 1);
}

#[test]
fn t2_qun_13_jiaxu_luanwu_ignores_attack_range_tied_nearest_and_limited_once() {
    // 4 alive seats: Seat(0)=Jiaxu (+1 horse), Seat(1) (no weapon -> attack range 1!),
    // Seat(2) (+1 horse), Seat(3).
    // From Seat(1): dist to Seat(0)=2, dist to Seat(2)=2, dist to Seat(3)=2 -> ALL THREE tied nearest at dist 2!
    // Luanwu ignores weapon attack range (1), lets Seat(1) choose any tied nearest target & Slash them,
    // lets Seat(2) Pass -> LoseHp 1, lets Seat(3) choose target then Pass Slash -> LoseHp 1.
    // Limited Skill: cannot be used a second time!
    let mut runner = ScenarioBuilder::new(27031)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Renegade)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Jueying)) // +1 DefensiveHorse
        .seat_equip(Seat(2), CardSpec::kind(CardKind::Dilu)) // +1 DefensiveHorse
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let s1_slash = find_hand_card(runner.state(), Seat(1), CardKind::Slash);

    let p0 = runner.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Luanwu),
                "Luanwu must appear in usable_skills"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    runner
        .apply(Action::UseActiveSkill {
            skill_id: SkillId::Luanwu,
            cards: vec![],
            targets: vec![],
            option: None,
        })
        .expect("activate Luanwu");

    // 1. Seat(1) (attack range 1, nearest dist = 2!) gets SelectTargets with all 3 tied-nearest seats!
    let p_s1 = runner.expect_prompt(Seat(1));
    match &p_s1.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            allow_pass,
            eligible_targets,
            reason,
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert!(*allow_pass);
            assert_eq!(*reason, SelectTargetsReason::LuanwuSlash);
            assert_eq!(
                eligible_targets.len(),
                3,
                "all 3 seats at tied min distance 2 must be eligible regardless of attack range 1"
            );
            assert!(eligible_targets.contains(&Seat(0)));
            assert!(eligible_targets.contains(&Seat(2)));
            assert!(eligible_targets.contains(&Seat(3)));
        }
        other => panic!("expected SelectTargets(LuanwuSlash) for Seat(1), got {other:?}"),
    }
    runner
        .apply(Action::ConfirmTargets {
            targets: vec![Seat(2)],
        })
        .expect("Seat(1) picks Seat(2)");
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![s1_slash],
            as_card: None,
            skill_id: None,
        },
    );
    runner.act(Seat(2), Action::Pass); // Pass Jink -> Seat(2) takes 1 Damage (hp 4 -> 3)

    // 2. Seat(2) gets SelectTargets(LuanwuSlash) -> Passes -> LoseHp 1 (hp 3 -> 2)!
    let p_s2 = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_s2.kind,
        PromptKind::SelectTargets {
            reason: SelectTargetsReason::LuanwuSlash,
            allow_pass: true,
            ..
        }
    ));
    runner
        .apply(Action::Pass)
        .expect("Seat(2) passes -> LoseHp 1");

    // 3. Seat(3) picks Seat(0) then Passes Slash -> LoseHp 1 (hp 4 -> 3)!
    let p_s3 = runner.expect_prompt(Seat(3));
    assert!(matches!(
        p_s3.kind,
        PromptKind::SelectTargets {
            reason: SelectTargetsReason::LuanwuSlash,
            ..
        }
    ));
    runner
        .apply(Action::ConfirmTargets {
            targets: vec![Seat(0)],
        })
        .expect("Seat(3) picks Seat(0)");
    runner.act(Seat(3), Action::Pass); // No Slash -> LoseHp 1

    // Back to Jiaxu's PlayPhase: verify HP changes and Limited Skill cannot be used again!
    let p0_after = runner.expect_prompt(Seat(0));
    assert!(matches!(p0_after.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 4);
    assert_eq!(runner.state().players[2].hp, 2);
    assert_eq!(runner.state().players[3].hp, 3);
    assert!(
        validate_action(
            runner.state(),
            &p0_after,
            &Action::UseActiveSkill {
                skill_id: SkillId::Luanwu,
                cards: vec![],
                targets: vec![],
                option: None,
            },
        )
        .is_err(),
        "Luanwu is a Limited Skill and cannot be used twice"
    );
}

#[test]
fn t2_qun_14_jiaxu_weimu_blocks_black_tricks_luanji_color_and_spade_lightning_pass_on() {
    // Sub-case A: Black Dismantlement, Black Duel, Black Indulgence cannot target Jiaxu;
    // Red Duel, Red Indulgence, Black Slash CAN target Jiaxu!
    let mut runner = ScenarioBuilder::new(27032)
        .seat_general(Seat(0), GEN_YUANSHAO)
        .seat_general(Seat(1), GEN_JIAXU)
        .seat_skills_sealed(Seat(1)) // Weimu is Locked!
        .seat_hp(Seat(1), 3, 3)
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)]) // gives Dismantlement a card if not immune
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Dismantlement, Suit::Spade),
                CardSpec::with_suit(CardKind::Duel, Suit::Spade),
                CardSpec::with_suit(CardKind::Duel, Suit::Diamond),
                CardSpec::with_suit(CardKind::Indulgence, Suit::Club),
                CardSpec::with_suit(CardKind::Indulgence, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let black_dismantle = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Dismantlement)
        .unwrap();
    let black_duel = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Duel && card_def(c).suit == Suit::Spade)
        .unwrap();
    let red_duel = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Duel && card_def(c).suit == Suit::Diamond)
        .unwrap();
    let black_indulg = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Indulgence && card_def(c).suit == Suit::Club)
        .unwrap();
    let red_indulg = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == CardKind::Indulgence && card_def(c).suit == Suit::Heart)
        .unwrap();
    let spades: Vec<CardId> = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .filter(|&c| card_def(c).kind == CardKind::Slash && card_def(c).suit == Suit::Spade)
        .collect();
    let hearts: Vec<CardId> = runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .filter(|&c| card_def(c).kind == CardKind::Peach && card_def(c).suit == Suit::Heart)
        .collect();

    let p = runner.expect_prompt(Seat(0));
    for black_trick in [black_dismantle, black_duel, black_indulg] {
        assert!(
            validate_action(
                runner.state(),
                &p,
                &Action::UseCard {
                    cards: vec![black_trick],
                    targets: vec![Seat(1)],
                    as_card: None,
                    recast: false,
                    skill_id: None,
                },
            )
            .is_err(),
            "Weimu must block black trick {:?} targeting Jiaxu",
            card_def(black_trick).kind
        );
    }
    for allowed in [red_duel, red_indulg, spades[0]] {
        assert!(
            validate_action(
                runner.state(),
                &p,
                &Action::UseCard {
                    cards: vec![allowed],
                    targets: vec![Seat(1)],
                    as_card: None,
                    recast: false,
                    skill_id: None,
                },
            )
            .is_ok(),
            "Weimu must allow red tricks & black Slash ({:?}) targeting Jiaxu",
            card_def(allowed).kind
        );
    }

    // Sub-case B: Luanji 2 Black cards skips Jiaxu (Weimu) while hitting Seat(2);
    // Luanji 2 Red cards HITS Jiaxu!
    runner
        .apply(Action::UseCard {
            cards: vec![spades[0], spades[1]],
            targets: vec![],
            as_card: Some(CardKind::ArcheryAttack),
            recast: false,
            skill_id: Some(SkillId::Luanji),
        })
        .expect("Black Luanji valid (other targets exist)");
    // Pass everything until back to Seat(0) PlayPhase (Jiaxu is skipped, Seat(2) takes 1 damage!)
    let _ = runner
        .pass_until(|pr| pr.seat == Seat(0) && matches!(pr.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        3,
        "Black Luanji must be blocked by Jiaxu's Weimu (0 damage)"
    );
    assert_eq!(
        runner.state().players[2].hp,
        3,
        "Black Luanji must still hit non-Weimu Seat(2)"
    );

    // Now play Red Luanji (2 Hearts) -> Jiaxu IS targeted and takes 1 damage when passing Jink!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![hearts[0], hearts[1]],
            targets: vec![],
            as_card: Some(CardKind::ArcheryAttack),
            recast: false,
            skill_id: Some(SkillId::Luanji),
        },
    );
    let _ = runner
        .pass_until(|pr| pr.seat == Seat(0) && matches!(pr.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        2,
        "Red Luanji must hit Jiaxu (not blocked by Weimu)"
    );

    // Sub-case C: When ONLY Yuanshao and Jiaxu are alive, Black Luanji is rejected (0 valid targets),
    // while Red Luanji is accepted!
    let mut runner_1v1 = ScenarioBuilder::new(27033)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GEN_YUANSHAO)
        .seat_general(Seat(1), GEN_JIAXU)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let s1v1: Vec<CardId> = runner_1v1
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .filter(|&c| card_def(c).suit == Suit::Spade)
        .collect();
    let h1v1: Vec<CardId> = runner_1v1
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .filter(|&c| card_def(c).suit == Suit::Heart)
        .collect();
    let p_1v1 = runner_1v1.expect_prompt(Seat(0));
    assert!(
        validate_action(
            runner_1v1.state(),
            &p_1v1,
            &Action::UseCard {
                cards: vec![s1v1[0], s1v1[1]],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            },
        )
        .is_err(),
        "Black Luanji must be rejected when sole other alive seat is Weimu Jiaxu"
    );
    assert!(
        validate_action(
            runner_1v1.state(),
            &p_1v1,
            &Action::UseCard {
                cards: vec![h1v1[0], h1v1[1]],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            },
        )
        .is_ok(),
        "Red Luanji must be allowed against Weimu Jiaxu"
    );

    // Sub-case D: Spade Lightning naturally passes onward into Jiaxu's JudgeZone (Weimu does NOT intercept)!
    let mut runner_lightning = ScenarioBuilder::new(27034)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_judge(
            Seat(7),
            CardSpec::with_suit(CardKind::Lightning, Suit::Spade),
            None,
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)]) // Misses Seat(7) -> passes to Seat(0) Jiaxu!
        .start_at(Seat(7), Phase::Judge)
        .build();
    let lightning_id = runner_lightning.state().zones.judge_zone(Seat(7))[0].card_id;
    let _ = runner_lightning
        .pass_until(|pr| pr.seat == Seat(7) && matches!(pr.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_lightning.state().zones.zone_of(lightning_id),
        Zone::JudgeZone(Seat(0)),
        "Weimu must NOT intercept natural pass-on of Spade Lightning into Jiaxu's JudgeZone"
    );
}
