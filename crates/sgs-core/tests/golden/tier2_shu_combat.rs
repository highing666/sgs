//! Tier 2 Golden Scenarios for M2-3 Shu combat 5 generals
//! (界刘备: 仁德/激将, 界关羽: 武圣/义绝, 界张飞: 咆哮, 界赵云: 龙胆/涯角, 界马超: 马术/铁骑).

use sgs_core::engine::legal_actions;
use sgs_core::queries::distance;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardId, CardKind, ChooseOptionReason, EquipSlot, GameState, GeneralId,
    Phase, PromptKind, Role, Seat, SelectCardsReason, SelectTargetsReason, SkillId, Suit, Timing,
    Zone, card_def, validate_action,
};

const GEN_JIE_CAOCAO: GeneralId = GeneralId(0);
const GEN_JIE_GUOJIA: GeneralId = GeneralId(2);
const GEN_JIE_LIUBEI: GeneralId = GeneralId(8);
const GEN_JIE_GUANYU: GeneralId = GeneralId(9);
const GEN_JIE_ZHANGFEI: GeneralId = GeneralId(10);
const GEN_JIE_ZHAOYUN: GeneralId = GeneralId(11);
const GEN_JIE_MACHAO: GeneralId = GeneralId(12);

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
fn t2_shu_01_jie_zhangfei_paoxiao_unlimited_slash_and_dodge_stacking_bonus() {
    // Jie Zhangfei (Seat 0) has 4 Slashes in Hand, NO ZhugeCrossbow, AND is even under Skill Seal
    // (Paoxiao is a Locked Skill so Skill Seal must NOT disable it!).
    // Target Seat 1 has 2 Jinks and 4 HP:
    // - Slash 1 dodged -> pending bonus = +1
    // - Slash 2 dodged -> pending bonus = +2
    // - Slash 3 hits -> deals 1 + 2 = 3 Damage (HP 4 -> 1) and resets pending bonus to 0!
    // - Slash 4 hits -> deals 1 Damage (HP 1 -> 0 -> Dying)!
    let mut runner = ScenarioBuilder::new(23001)
        .seat_general(Seat(0), GEN_JIE_ZHANGFEI)
        .seat_skills_sealed(Seat(0))
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let s1 = runner.state().zones.hand(Seat(0))[0];
    let s2 = runner.state().zones.hand(Seat(0))[1];
    let s3 = runner.state().zones.hand(Seat(0))[2];
    let s4 = runner.state().zones.hand(Seat(0))[3];
    let j1 = runner.state().zones.hand(Seat(1))[0];
    let j2 = runner.state().zones.hand(Seat(1))[1];

    // Slash 1 -> dodged by j1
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
    assert_eq!(runner.state().players[1].hp, 4);

    // Slash 2 -> allowed by unlimited Locked Paoxiao -> dodged by j2 (bonus stacks to +2!)
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s2],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![j2],
            as_card: None,
            skill_id: None,
        },
    );
    assert_eq!(runner.state().players[1].hp, 4);

    // Slash 3 -> hits for 1 + 2 = 3 Damage (HP 4 -> 1) and consumes pending bonus
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s3],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let back_after_3 = runner.expect_prompt(Seat(0));
    assert!(matches!(back_after_3.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        1,
        "2 dodged Slashes must accumulate +2 Damage on next hitting Slash (1 + 2 = 3)"
    );

    // Slash 4 -> bonus was cleared on Slash 3, so hits for normal 1 Damage (HP 1 -> 0 -> Dying)
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s4],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let dying_prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(
        dying_prompt.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    assert_eq!(
        runner.state().players[1].hp,
        0,
        "4th Slash must deal normal 1 Damage (not 3) after bonus was consumed"
    );
}

#[test]
fn t2_shu_02_jie_zhangfei_paoxiao_bonus_clears_across_turn_end() {
    // Jie Zhangfei (Seat 0) has a Slash dodged on Turn 1, ends PlayPhase, and on his next Turn
    // uses a Slash that hits Seat 1 -> must deal ONLY 1 Damage (no cross-turn bonus leakage!).
    let mut runner = ScenarioBuilder::new(23002)
        .seat_general(Seat(0), GEN_JIE_ZHANGFEI)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .start_at(Seat(0), Phase::Play)
        .build();

    let s1 = runner.state().zones.hand(Seat(0))[0];
    let s2 = runner.state().zones.hand(Seat(0))[1];
    let j1 = find_hand_card(runner.state(), Seat(1), CardKind::Jink);

    // Turn 1: Slash 1 dodged -> pending bonus = +1, then end turn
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
    runner.act(Seat(0), Action::EndPlayPhase);

    // Seat(1)'s turn: end PlayPhase (and discard if needed)
    runner.act(Seat(1), Action::EndPlayPhase);

    // Back to Seat(0)'s Turn 2 PlayPhase: use s2 -> hits Seat(1) for ONLY 1 Damage!
    let p_t2 = runner.expect_prompt(Seat(0));
    assert!(matches!(p_t2.kind, PromptKind::PlayPhase { .. }));
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s2],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        3,
        "Paoxiao pending bonus must reset at TurnEnd and never leak to next turn"
    );
}

#[test]
fn t2_shu_02b_jie_zhangfei_paoxiao_blade_followup_and_icesword_prevent() {
    // Sub-case A: Blade follow-up Slash after Jink MUST receive the +1 Paoxiao pending bonus!
    {
        let mut runner = ScenarioBuilder::new(23091)
            .seat_general(Seat(0), GEN_JIE_ZHANGFEI)
            .seat_hp(Seat(1), 4, 4)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::Blade))
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
            .start_at(Seat(0), Phase::Play)
            .build();

        let s1 = runner.state().zones.hand(Seat(0))[0];
        let s2 = runner.state().zones.hand(Seat(0))[1];
        let j1 = find_hand_card(runner.state(), Seat(1), CardKind::Jink);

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
        // Target Jinks Slash 1
        runner.act(
            Seat(1),
            Action::SubmitResponse {
                cards: vec![j1],
                as_card: None,
                skill_id: None,
            },
        );
        // Trigger Blade follow-up Slash with s2
        let p_blade = runner.expect_prompt(Seat(0));
        assert!(matches!(
            p_blade.kind,
            PromptKind::ChooseTriggerSkill { ref options, .. }
            if options.iter().any(|o| o.skill_id == SkillId::Blade)
        ));
        runner.act(
            Seat(0),
            Action::TriggerSkill {
                skill_id: SkillId::Blade,
            },
        );
        runner.act(
            Seat(0),
            Action::SubmitResponse {
                cards: vec![s2],
                as_card: None,
                skill_id: None,
            },
        );
        // Target has no Jink -> Pass -> Blade follow-up hits for 1 + 1 = 2 Damage!
        runner.act(Seat(1), Action::Pass);
        let back = runner.expect_prompt(Seat(0));
        assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
        assert_eq!(
            runner.state().players[1].hp,
            2,
            "Blade follow-up Slash after dodged Slash must deal 1 + 1 (Paoxiao) = 2 Damage"
        );
        assert_eq!(
            runner.state().players[0].paoxiao_pending_bonus,
            0,
            "Paoxiao pending bonus must be 0 after Blade follow-up consumes it (no double-credit)"
        );
    }

    // Sub-case B: IceSword damage prevention MUST preserve paoxiao_pending_bonus for the next hitting Slash!
    {
        let mut runner = ScenarioBuilder::new(23092)
            .seat_general(Seat(0), GEN_JIE_ZHANGFEI)
            .seat_hp(Seat(1), 4, 4)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::IceSword))
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(1),
                &[
                    CardSpec::kind(CardKind::Jink),
                    CardSpec::kind(CardKind::Peach),
                    CardSpec::kind(CardKind::Peach),
                    CardSpec::kind(CardKind::Peach),
                ],
            )
            .start_at(Seat(0), Phase::Play)
            .build();

        let s1 = runner.state().zones.hand(Seat(0))[0];
        let s2 = runner.state().zones.hand(Seat(0))[1];
        let s3 = runner.state().zones.hand(Seat(0))[2];
        let j1 = find_hand_card(runner.state(), Seat(1), CardKind::Jink);

        // Slash 1 -> dodged -> paoxiao_pending_bonus = 1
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

        // Slash 2 -> hits -> IceSword prevents damage and discards 2 cards from Seat(1)
        runner.act(
            Seat(0),
            Action::UseCard {
                cards: vec![s2],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
        runner.act(Seat(1), Action::Pass);
        let p_ice = runner.expect_prompt(Seat(0));
        assert!(matches!(
            p_ice.kind,
            PromptKind::ChooseTriggerSkill { ref options, .. }
            if options.iter().any(|o| o.skill_id == SkillId::IceSword)
        ));
        runner.act(
            Seat(0),
            Action::TriggerSkill {
                skill_id: SkillId::IceSword,
            },
        );
        // Discard 2 cards from Seat(1)'s hand via IceSword
        for _ in 0..2 {
            let p_pick = runner.expect_prompt(Seat(0));
            let PromptKind::ChooseZoneCard { hand_slots, .. } = p_pick.kind else {
                panic!("expected IceSword ChooseZoneCard, got {:?}", p_pick.kind);
            };
            runner.act(
                Seat(0),
                Action::PickZoneCard {
                    pick: sgs_core::ZoneCardPick::Hand {
                        slot: hand_slots[0],
                    },
                },
            );
        }
        let back_mid = runner.expect_prompt(Seat(0));
        assert!(matches!(back_mid.kind, PromptKind::PlayPhase { .. }));
        assert_eq!(runner.state().players[1].hp, 4, "IceSword prevented damage");
        assert_eq!(
            runner.state().players[0].paoxiao_pending_bonus,
            1,
            "IceSword prevention must NOT consume Paoxiao pending bonus"
        );

        // Slash 3 -> hits -> decline IceSword -> deals 1 + 1 = 2 Damage!
        runner.act(
            Seat(0),
            Action::UseCard {
                cards: vec![s3],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
        runner.act(Seat(1), Action::Pass);
        // Decline IceSword (Seat 1 still has 1 Peach in hand)
        let p_ice2 = runner.expect_prompt(Seat(0));
        assert!(matches!(
            p_ice2.kind,
            PromptKind::ChooseTriggerSkill { ref options, .. }
            if options.iter().any(|o| o.skill_id == SkillId::IceSword)
        ));
        runner.act(Seat(0), Action::Pass);

        let back_end = runner.expect_prompt(Seat(0));
        assert!(matches!(back_end.kind, PromptKind::PlayPhase { .. }));
        assert_eq!(
            runner.state().players[1].hp,
            2,
            "Next hitting Slash after IceSword prevention must still get +1 Paoxiao bonus (2 Damage)"
        );
        assert_eq!(runner.state().players[0].paoxiao_pending_bonus, 0);
    }
}

#[test]
fn t2_shu_03_jie_machao_mashu_distance_and_locked_under_seal() {
    // Jie Machao (Seat 0) with NO weapon/horse:
    // - distance(0 -> 1) == 1 (clamped min 1)
    // - distance(0 -> 2) == 1 (base 2 - 1 = 1 -> can Slash Seat 2 with no weapon!)
    // - distance(0 -> 3) == 2 (base 3 - 1 = 2)
    // - Remains active even under Skill Seal (Locked Skill)!
    let mut runner = ScenarioBuilder::new(23003)
        .seat_general(Seat(0), GEN_JIE_MACHAO)
        .seat_skills_sealed(Seat(0))
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    assert_eq!(distance(runner.state(), Seat(0), Seat(1)), Some(1));
    assert_eq!(distance(runner.state(), Seat(0), Seat(2)), Some(1));
    assert_eq!(distance(runner.state(), Seat(0), Seat(3)), Some(2));

    // Sealed Jie Machao can STILL Slash Seat(2) at base distance 2 via Locked Mashu!
    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(2), Action::Pass); // Pass Jink -> 1 Damage
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[2].hp, 3);

    // Stacks with OffensiveHorse (-1 + -1 = -2 -> base 3 becomes 1!)
    let runner_horse = ScenarioBuilder::new(23004)
        .seat_general(Seat(0), GEN_JIE_MACHAO)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .start_at(Seat(0), Phase::Play)
        .build();
    assert_eq!(distance(runner_horse.state(), Seat(0), Seat(3)), Some(1));
}

#[test]
fn t2_shu_04_jie_machao_tieqi_seal_non_locked_judge_discard_and_undodgeable() {
    // Sub-case A: Tieqi seals non-locked skills BEFORE Judge; when target has NO matching-suit card,
    // Slash is undodgeable (blocks Jink, EightDiagram, AND Hujia!) AND sealed target cannot trigger Jianxiong!
    let mut runner_hit = ScenarioBuilder::new(23005)
        .seat_role(Seat(1), Role::Lord)
        .seat_role(Seat(0), Role::Rebel)
        .seat_general(Seat(0), GEN_JIE_MACHAO)
        .seat_general(Seat(1), GEN_JIE_CAOCAO) // Lord with Hujia + Jianxiong + EightDiagram + Diamond Jink
        .seat_hp(Seat(1), 4, 4)
        .seat_general(Seat(2), GEN_JIE_GUOJIA) // Wei ally for Hujia
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::EightDiagram, Suit::Club),
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)]) // Judge = Heart!
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner_hit.state(), Seat(0), CardKind::Slash);
    runner_hit.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    let p_tieqi = runner_hit.expect_prompt(Seat(0));
    match &p_tieqi.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::TargetSpecified);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Tieqi));
        }
        other => panic!("expected Tieqi ChooseTriggerSkill, got {other:?}"),
    }
    runner_hit.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tieqi,
        },
    );

    // Judge flips Heart; Seat(1) has only Club EightDiagram and Diamond Jink -> NO matching card!
    // Slash immediately hits (NO Hujia, NO EightDiagram, NO Jink, NO Jianxiong!) and returns to PlayPhase!
    let back = runner_hit.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert!(runner_hit.state().players[1].skills_sealed_until_turn_end);
    assert_eq!(runner_hit.state().players[1].hp, 3);
    assert_eq!(runner_hit.state().zones.hand(Seat(1)).len(), 1); // Jink untouched

    // Sub-case B: Target has a matching-suit Equipment card (Club EightDiagram) when Judge = Club.
    // Target gets SelectCards(TieqiDiscard), rejects non-Club card, discards Club EightDiagram -> CAN Jink!
    let mut runner_discard = ScenarioBuilder::new(23006)
        .seat_general(Seat(0), GEN_JIE_MACHAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::EightDiagram, Suit::Club),
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Club)]) // Judge = Club!
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_b = find_hand_card(runner_discard.state(), Seat(0), CardKind::Slash);
    let equip_club = runner_discard
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .expect("Club EightDiagram");
    let jink_b = find_hand_card(runner_discard.state(), Seat(1), CardKind::Jink);

    runner_discard.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_b],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_discard.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tieqi,
        },
    );

    let p_disc = runner_discard.expect_prompt(Seat(1));
    match &p_disc.kind {
        PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            selectable_cards,
            reason: SelectCardsReason::TieqiDiscard,
            ..
        } => {
            assert_eq!(selectable_cards, &vec![equip_club]);
        }
        other => panic!("expected TieqiDiscard prompt, got {other:?}"),
    }
    // Reject non-Club Jink
    assert!(matches!(
        validate_action(
            runner_discard.state(),
            &p_disc,
            &Action::ConfirmCards {
                cards: vec![jink_b],
            }
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));
    // Discard Club EightDiagram -> Slash IS dodgeable!
    runner_discard.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![equip_club],
        },
    );
    let p_jink = runner_discard.expect_prompt(Seat(1));
    assert_eq!(
        runner_discard.state().zones.zone_of(equip_club),
        Zone::DiscardPile
    );
    assert!(matches!(p_jink.kind, PromptKind::RespondCard { .. }));
    runner_discard.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink_b],
            as_card: None,
            skill_id: None,
        },
    );
    let back_b = runner_discard.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_discard.state().players[1].hp, 4);

    // Sub-case C: Target chooses Pass on TieqiDiscard -> Slash becomes undodgeable;
    // AND Tieqi on Locked-skill general (Jie Machao Seat 1) does NOT seal Locked Mashu!
    let mut runner_pass = ScenarioBuilder::new(23007)
        .seat_general(Seat(0), GEN_JIE_MACHAO)
        .seat_general(Seat(1), GEN_JIE_MACHAO) // Locked Mashu!
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)]) // Judge = Heart!
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_c = find_hand_card(runner_pass.state(), Seat(0), CardKind::Slash);
    runner_pass.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_c],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_pass.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tieqi,
        },
    );
    runner_pass.act(Seat(1), Action::Pass); // Decline to discard Heart Jink -> undodgeable!
    let back_c = runner_pass.expect_prompt(Seat(0));
    assert!(matches!(back_c.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_pass.state().players[1].hp, 3);
    assert!(runner_pass.state().players[1].skills_sealed_until_turn_end);
    // Locked Mashu on Seat(1) is STILL active despite Skill Seal!
    assert_eq!(
        distance(runner_pass.state(), Seat(1), Seat(3)),
        Some(1),
        "Tieqi Skill Seal must NOT seal Locked Skill Mashu"
    );
}

#[test]
fn t2_shu_05_jie_guanyu_wusheng_red_hand_equip_and_diamond_no_distance() {
    // Sub-case A: Jie Guanyu (Seat 0) with ZhugeCrossbow (range 1) tests all Diamond Slashes at distance 4 (Seat 4):
    // 1. Physical Diamond normal Slash -> hits Seat(4) (ignores distance!)
    // 2. Physical Diamond FireSlash -> hits Seat(4) (ignores distance!)
    // 3. Diamond Hand card (Diamond Jink) converted via Wusheng -> hits Seat(4) (ignores distance!)
    // 4. Heart Hand card (Heart Peach) converted via Wusheng -> REJECTED at distance 4, allowed at distance 1!
    // 5. Black Hand card (Spade Jink) -> REJECTED for Wusheng!
    // 6. Diamond EquipmentZone card (Diamond ZhugeCrossbow itself!) converted via Wusheng -> hits Seat(4)!
    let mut runner = ScenarioBuilder::new(23008)
        .seat_general(Seat(0), GEN_JIE_GUANYU)
        .seat_hp(Seat(4), 4, 4)
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::ZhugeCrossbow, Suit::Diamond),
        )
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
                CardSpec::with_suit(CardKind::FireSlash, Suit::Diamond),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let d_slash = runner.state().zones.hand(Seat(0))[0];
    let d_fire = runner.state().zones.hand(Seat(0))[1];
    let d_jink = runner.state().zones.hand(Seat(0))[2];
    let h_peach = runner.state().zones.hand(Seat(0))[3];
    let s_slash = runner.state().zones.hand(Seat(0))[4];
    let d_xbow = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .expect("Diamond ZhugeCrossbow");

    let play_prompt = runner.expect_prompt(Seat(0));
    // Negative 1: Heart Wusheng cannot hit distance-4 Seat(4)
    assert!(matches!(
        validate_action(
            runner.state(),
            &play_prompt,
            &Action::UseCard {
                cards: vec![h_peach],
                targets: vec![Seat(4)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Wusheng),
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    // Negative 2: Black card cannot be converted via Wusheng
    assert!(matches!(
        validate_action(
            runner.state(),
            &play_prompt,
            &Action::UseCard {
                cards: vec![s_slash],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Wusheng),
            }
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));

    // 1. Physical Diamond Slash -> hits Seat(4) at distance 4
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![d_slash],
            targets: vec![Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(4), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[4].hp, 3);

    // 2. Physical Diamond FireSlash -> hits Seat(4) at distance 4
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![d_fire],
            targets: vec![Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(4), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[4].hp, 2);

    // 3. Diamond Hand card converted via Wusheng -> hits Seat(4) at distance 4
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![d_jink],
            targets: vec![Seat(4)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Wusheng),
        },
    );
    runner.act(Seat(4), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[4].hp, 1);

    // 4. Diamond EquipmentZone card converted via Wusheng -> hits Seat(4) at distance 4!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![d_xbow],
            targets: vec![Seat(4)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Wusheng),
        },
    );
    runner.act(Seat(4), Action::Pass);
    let dying_p = runner.expect_prompt(Seat(0));
    assert!(matches!(
        dying_p.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    assert_eq!(runner.state().players[4].hp, 0);

    // Sub-case B: RespondCard with Red EquipmentZone card via Wusheng against Duel (even with 0 Hand cards!)
    let mut runner_duel = ScenarioBuilder::new(23009)
        .seat_general(Seat(1), GEN_JIE_GUANYU)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Duel)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu)) // Heart OffensiveHorse
        .start_at(Seat(0), Phase::Play)
        .build();

    let duel = find_hand_card(runner_duel.state(), Seat(0), CardKind::Duel);
    let chitu = runner_duel
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");

    runner_duel.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_duel.pass_until(|p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                nullify_ctx: None,
                ..
            }
        )
    });
    runner_duel.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![chitu],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Wusheng),
        },
    );
    runner_duel.act(Seat(0), Action::Pass); // Seat(0) has no Slash -> takes 1 Damage
    let back_d = runner_duel.expect_prompt(Seat(0));
    assert!(matches!(back_d.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_duel.state().players[0].hp, 3);
    assert_eq!(runner_duel.state().zones.zone_of(chitu), Zone::DiscardPile);
}

#[test]
fn t2_shu_06_jie_guanyu_yijue_black_seal_hand_ban_allows_equip_and_heart_slash_bonus() {
    // Jie Guanyu (Seat 0) uses Yijue on Jie Caocao (Seat 1, equipped with EightDiagram + holding Spade Jink):
    // - Caocao shows Black Spade Jink -> Skill Seal + hand_cards_banned_until_turn_end + Heart Slash +1 mark!
    // - Once-per-phase: second Yijue rejected!
    // - Guanyu uses single-card Heart Wusheng Slash:
    //   * Caocao CAN STILL trigger Equipment skill EightDiagram (judges Black -> fails)!
    //   * Caocao CANNOT use Hand Spade Jink (`validate_action` rejects it!) -> must Pass!
    //   * Takes 1 + 1 = 2 Damage (Heart Wusheng bonus!) AND NO Jianxiong prompt (Skill Seal)!
    // - Guanyu (with ZhugeCrossbow) then uses Diamond Slash -> deals ONLY 1 Damage (non-Heart)!
    // - After TurnEnd -> Seat(1)'s Skill Seal, hand ban, and Heart Slash mark are ALL cleared!
    let mut runner = ScenarioBuilder::new(23010)
        .seat_general(Seat(0), GEN_JIE_GUANYU)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::ZhugeCrossbow, Suit::Club),
        )
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade), // Yijue discard cost
                CardSpec::with_suit(CardKind::Peach, Suit::Heart), // Heart single-card Wusheng!
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond), // Non-Heart Slash
                CardSpec::with_suit(CardKind::Peach, Suit::Heart), // Extra card for 2nd Yijue negative test
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade), // Black card to show
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond), // Hand Jink banned by Yijue!
            ],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)]) // Black judge for EightDiagram!
        .start_at(Seat(0), Phase::Play)
        .build();

    let cost_card = runner.state().zones.hand(Seat(0))[0];
    let heart_peach = runner.state().zones.hand(Seat(0))[1];
    let diamond_slash = runner.state().zones.hand(Seat(0))[2];
    let extra_card = runner.state().zones.hand(Seat(0))[3];
    let black_show = runner.state().zones.hand(Seat(1))[0];
    let banned_jink = runner.state().zones.hand(Seat(1))[1];

    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Yijue,
            cards: vec![cost_card],
            targets: vec![Seat(1)],
            option: None,
        },
    );

    let p_show = runner.expect_prompt(Seat(1));
    match &p_show.kind {
        PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            reason: SelectCardsReason::YijueShow,
            ..
        } => {}
        other => panic!("expected YijueShow SelectCards prompt, got {other:?}"),
    }
    assert!(matches!(
        validate_action(runner.state(), &p_show, &Action::Pass),
        Err(ActionError::PassNotAllowed)
    ));
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![black_show],
        },
    );

    let p_play_after = runner.expect_prompt(Seat(0));
    assert!(matches!(p_play_after.kind, PromptKind::PlayPhase { .. }));
    assert!(runner.state().players[1].skills_sealed_until_turn_end);
    assert!(runner.state().players[1].hand_cards_banned_until_turn_end);

    // Negative: once per PlayPhase -> 2nd Yijue rejected!
    assert!(matches!(
        validate_action(
            runner.state(),
            &p_play_after,
            &Action::UseActiveSkill {
                skill_id: SkillId::Yijue,
                cards: vec![extra_card],
                targets: vec![Seat(1)],
                option: None,
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Yijue))
    ));

    // Heart single-card Wusheng Slash -> EightDiagram STILL allowed, Hand Jink BANNED, +1 Damage (total 2), NO Jianxiong!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![heart_peach],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Wusheng),
        },
    );
    let p_ed = runner.expect_prompt(Seat(1));
    match &p_ed.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(
                options[0].skill_id,
                SkillId::EightDiagram,
                "Yijue black must NOT disable Equipment skills like EightDiagram"
            );
        }
        other => panic!("expected EightDiagram trigger prompt, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    // EightDiagram judged Spade (failed) -> falls through to RespondCard(Jink), where Hand Jink is BANNED!
    let p_jink = runner.expect_prompt(Seat(1));
    assert!(matches!(p_jink.kind, PromptKind::RespondCard { .. }));
    assert!(
        matches!(
            validate_action(
                runner.state(),
                &p_jink,
                &Action::SubmitResponse {
                    cards: vec![banned_jink],
                    as_card: None,
                    skill_id: None,
                }
            ),
            Err(ActionError::InvalidCardSelection(_))
        ),
        "Yijue black must forbid using Hand Jink"
    );
    runner.act(Seat(1), Action::Pass);

    // Takes 2 Damage (4 -> 2), NO Jianxiong prompt (Skill Seal!), returns straight to Seat(0) PlayPhase!
    let p_play_2 = runner.expect_prompt(Seat(0));
    assert!(matches!(p_play_2.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        2,
        "Heart single-card Wusheng Slash must deal 1 + 1 = 2 Damage under Yijue black"
    );

    // Diamond Slash does NOT get Heart +1 bonus -> deals only 1 Damage (2 -> 1)!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![diamond_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass); // Pass EightDiagram
    runner.act(Seat(1), Action::Pass); // Pass Jink
    let p_play_3 = runner.expect_prompt(Seat(0));
    assert!(matches!(p_play_3.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        1,
        "Diamond Slash must NOT receive Yijue Heart Slash +1 bonus"
    );

    // End Seat(0) turn -> verify all Yijue debuffs clear on Seat(1)!
    runner.act(Seat(0), Action::EndPlayPhase);
    let p_s1 = runner.expect_prompt(Seat(1));
    assert!(matches!(p_s1.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner.state().players[1].skills_sealed_until_turn_end);
    assert!(!runner.state().players[1].hand_cards_banned_until_turn_end);
    assert_eq!(runner.state().players[1].yijue_heart_slash_from_mask, 0);
}

#[test]
fn t2_shu_07_jie_guanyu_yijue_red_obtain_and_optional_heal() {
    // Sub-case A: Injured target shows Red card -> Guanyu obtains it and chooses to heal target +1 HP.
    let mut runner_heal = ScenarioBuilder::new(23011)
        .seat_general(Seat(0), GEN_JIE_GUANYU)
        .seat_hp(Seat(1), 2, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let cost = find_hand_card(runner_heal.state(), Seat(0), CardKind::Slash);
    let red_card = find_hand_card(runner_heal.state(), Seat(1), CardKind::Peach);

    runner_heal.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Yijue,
            cards: vec![cost],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_heal.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![red_card],
        },
    );

    let p_heal = runner_heal.expect_prompt(Seat(0));
    match &p_heal.kind {
        PromptKind::ChooseOption {
            reason: ChooseOptionReason::YijueHeal,
            options,
        } => {
            assert_eq!(options.len(), 2);
        }
        other => panic!("expected YijueHeal ChooseOption prompt, got {other:?}"),
    }
    assert_eq!(
        runner_heal.state().zones.zone_of(red_card),
        Zone::Hand(Seat(0)),
        "Guanyu must obtain the shown Red card before optional heal"
    );
    runner_heal.act(Seat(0), Action::SelectOption { option_index: 0 });
    let back_a = runner_heal.expect_prompt(Seat(0));
    assert!(matches!(back_a.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_heal.state().players[1].hp, 3);

    // Sub-case B: Full-HP target shows Red card -> Guanyu obtains it, NO heal prompt!
    let mut runner_full = ScenarioBuilder::new(23012)
        .seat_general(Seat(0), GEN_JIE_GUANYU)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu)) // Discard Equip as Yijue cost!
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let equip_cost = runner_full
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("Chitu");
    let red_jink = find_hand_card(runner_full.state(), Seat(1), CardKind::Jink);

    runner_full.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Yijue,
            cards: vec![equip_cost],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_full.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![red_jink],
        },
    );
    let back_b = runner_full.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_full.state().zones.zone_of(equip_cost),
        Zone::DiscardPile
    );
    assert_eq!(
        runner_full.state().zones.zone_of(red_jink),
        Zone::Hand(Seat(0))
    );
    assert_eq!(runner_full.state().players[1].hp, 4);
}

#[test]
fn t2_shu_08_jie_zhaoyun_longdan_slash_jink_bidirectional_and_negative() {
    // Sub-case A: PlayPhase Jink -> normal Slash; Peach rejected; respects Slash quota; in-turn does NOT trigger Yajiao.
    let mut runner = ScenarioBuilder::new(23013)
        .seat_general(Seat(0), GEN_JIE_ZHAOYUN)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let j1 = runner.state().zones.hand(Seat(0))[0];
    let j2 = runner.state().zones.hand(Seat(0))[1];
    let peach = runner.state().zones.hand(Seat(0))[2];

    let p = runner.expect_prompt(Seat(0));
    // Negative: Peach cannot be converted via Longdan
    assert!(matches!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![peach],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Longdan),
            }
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));
    // Negative: Longdan converts Jink to normal Slash only (not FireSlash)
    assert!(matches!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![j1],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::FireSlash),
                recast: false,
                skill_id: Some(SkillId::Longdan),
            }
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));

    // Positive: Jink converted to normal Slash via Longdan -> hits Seat(1), NO Yajiao (in-turn!)
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![j1],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Longdan),
        },
    );
    runner.act(Seat(1), Action::Pass);
    let p_after = runner.expect_prompt(Seat(0));
    assert!(matches!(p_after.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);

    // Negative: Slash quota already used -> 2nd Longdan Slash rejected!
    assert!(matches!(
        validate_action(
            runner.state(),
            &p_after,
            &Action::UseCard {
                cards: vec![j2],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Slash),
                recast: false,
                skill_id: Some(SkillId::Longdan),
            }
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));

    // Sub-case B: RespondCard bidirectional (FireSlash -> Jink on Slash; Jink -> Slash on Duel)
    let mut runner_resp = ScenarioBuilder::new(23014)
        .seat_general(Seat(1), GEN_JIE_ZHAOYUN)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Duel),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let sl = find_hand_card(runner_resp.state(), Seat(0), CardKind::Slash);
    let duel = find_hand_card(runner_resp.state(), Seat(0), CardKind::Duel);
    let fire_sl = find_hand_card(runner_resp.state(), Seat(1), CardKind::FireSlash);
    let jink = find_hand_card(runner_resp.state(), Seat(1), CardKind::Jink);

    // Slash -> Seat(1) converts FireSlash to Jink via Longdan!
    runner_resp.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_resp.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![fire_sl],
            as_card: Some(CardKind::Jink),
            skill_id: Some(SkillId::Longdan),
        },
    );
    // Decline Yajiao trigger
    runner_resp.act(Seat(1), Action::Pass);
    let _ = runner_resp.expect_prompt(Seat(0));
    assert_eq!(runner_resp.state().players[1].hp, 4);

    // Duel -> Seat(1) converts Jink to Slash via Longdan!
    runner_resp.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_resp.pass_until(|p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                nullify_ctx: None,
                ..
            }
        )
    });
    runner_resp.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Longdan),
        },
    );
    runner_resp.act(Seat(1), Action::Pass); // Decline Yajiao
    runner_resp.act(Seat(0), Action::Pass); // Seat(0) has no Slash -> takes 1 Damage
    let back = runner_resp.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_resp.state().players[0].hp, 3);
}

#[test]
fn t2_shu_09_jie_zhaoyun_yajiao_same_category_trick_delayed_and_diff_keep_on_top() {
    // Sub-case A: Off-turn Longdan (Slash -> Jink, Basic) reveals Basic Peach ->
    // SelectTargets(YajiaoGive) allows ONLY seats in attack range (Seat 0 & Seat 2, NEVER self Seat 1!)
    let mut runner_basic = ScenarioBuilder::new(23015)
        .seat_general(Seat(1), GEN_JIE_ZHAOYUN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)]) // Basic == Basic!
        .start_at(Seat(0), Phase::Play)
        .build();

    let s0_slash = find_hand_card(runner_basic.state(), Seat(0), CardKind::Slash);
    let zhaoyun_slash = find_hand_card(runner_basic.state(), Seat(1), CardKind::Slash);
    let top_peach = runner_basic.state().zones.draw_pile()[0];

    runner_basic.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s0_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_basic.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![zhaoyun_slash],
            as_card: Some(CardKind::Jink),
            skill_id: Some(SkillId::Longdan),
        },
    );
    runner_basic.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yajiao,
        },
    );

    let p_give = runner_basic.expect_prompt(Seat(1));
    match &p_give.kind {
        PromptKind::SelectTargets {
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            eligible_targets,
            reason: SelectTargetsReason::YajiaoGive,
        } => {
            assert!(eligible_targets.contains(&Seat(0)));
            assert!(eligible_targets.contains(&Seat(2)));
            assert!(
                !eligible_targets.contains(&Seat(1)),
                "Yajiao must NEVER allow giving the card to Zhao Yun himself"
            );
            assert!(
                !eligible_targets.contains(&Seat(3)),
                "Seat(3) is outside Zhao Yun's attack range (distance 2 > 1)"
            );
        }
        other => panic!("expected YajiaoGive SelectTargets prompt, got {other:?}"),
    }
    assert!(matches!(
        validate_action(
            runner_basic.state(),
            &p_give,
            &Action::ConfirmTargets {
                targets: vec![Seat(1)],
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    runner_basic.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    let back_a = runner_basic.expect_prompt(Seat(0));
    assert!(matches!(back_a.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_basic.state().zones.zone_of(top_peach),
        Zone::Hand(Seat(2))
    );

    // Sub-case B: Trick (Nullification) + DelayedTrick (Indulgence) MUST count as SAME category!
    let mut runner_trick = ScenarioBuilder::new(23016)
        .seat_general(Seat(1), GEN_JIE_ZHAOYUN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Indulgence)]) // DelayedTrick == Trick!
        .start_at(Seat(0), Phase::Play)
        .build();

    let ex = find_hand_card(runner_trick.state(), Seat(0), CardKind::ExNihilo);
    let nullif = find_hand_card(runner_trick.state(), Seat(1), CardKind::Nullification);
    let top_indulg = runner_trick.state().zones.draw_pile()[0];

    runner_trick.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ex],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_trick.act(Seat(0), Action::Pass); // Seat(0) passes Nullify
    runner_trick.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![nullif],
            as_card: None,
            skill_id: None,
        },
    );
    runner_trick.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yajiao,
        },
    );
    let p_give_trick = runner_trick.expect_prompt(Seat(1));
    assert!(
        matches!(
            p_give_trick.kind,
            PromptKind::SelectTargets {
                reason: SelectTargetsReason::YajiaoGive,
                ..
            }
        ),
        "Normal Trick (Nullification) and DelayedTrick (Indulgence) must share the Trick category for Yajiao"
    );
    runner_trick.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    runner_trick.all_pass_current_window(); // Remaining Nullify passes
    let back_b = runner_trick.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_trick.state().zones.zone_of(top_indulg),
        Zone::Hand(Seat(2))
    );

    // Sub-case C: Different category (Respond Slash on SavageAssault vs top Equipment Spear) ->
    // ChooseOption(YajiaoDiscard): Option 1 puts Spear BACK ON TOP of DrawPile (draw_pile()[0] == spear)!
    let mut runner_diff = ScenarioBuilder::new(23017)
        .seat_general(Seat(1), GEN_JIE_ZHAOYUN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::SavageAssault)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Spear)]) // Equipment != Basic!
        .start_at(Seat(0), Phase::Play)
        .build();

    let sa = find_hand_card(runner_diff.state(), Seat(0), CardKind::SavageAssault);
    let zy_sl = find_hand_card(runner_diff.state(), Seat(1), CardKind::Slash);
    let top_spear = runner_diff.state().zones.draw_pile()[0];

    runner_diff.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sa],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_diff.pass_until(|p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                nullify_ctx: None,
                ..
            }
        )
    });
    runner_diff.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![zy_sl],
            as_card: None,
            skill_id: None,
        },
    );
    runner_diff.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yajiao,
        },
    );
    let p_opt = runner_diff.expect_prompt(Seat(1));
    match &p_opt.kind {
        PromptKind::ChooseOption {
            reason: ChooseOptionReason::YajiaoDiscard,
            options,
        } => {
            assert_eq!(options.len(), 2);
        }
        other => panic!("expected YajiaoDiscard ChooseOption prompt, got {other:?}"),
    }
    // Choose Option 1: keep on top of DrawPile!
    runner_diff.act(Seat(1), Action::SelectOption { option_index: 1 });
    let _ = runner_diff.step();
    assert_eq!(
        runner_diff.state().zones.draw_pile()[0],
        top_spear,
        "Declining Yajiao discard must put the revealed card BACK ON TOP of DrawPile (index 0)"
    );

    // Sub-case D: Off-turn EightDiagram red judge (`from_hand == false`) must NOT trigger Yajiao!
    let mut runner_ed = ScenarioBuilder::new(23018)
        .seat_general(Seat(1), GEN_JIE_ZHAOYUN)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let sl_ed = find_hand_card(runner_ed.state(), Seat(0), CardKind::Slash);
    runner_ed.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_ed],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_ed.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    // Red Peach judged -> Slash dodged, NO Yajiao prompt, straight back to Seat(0) PlayPhase!
    let back_ed = runner_ed.expect_prompt(Seat(0));
    assert!(matches!(back_ed.kind, PromptKind::PlayPhase { .. }));
}

#[test]
fn t2_shu_09b_jie_zhaoyun_yajiao_return_to_draw_top_uses_unified_move_cards() {
    // Returning a Yajiao-revealed card to DrawPile top MUST go through the unified MoveCards
    // pipeline so BeforeCardsMove hooks and per-card zone re-validation are NEVER bypassed!
    let mut runner = ScenarioBuilder::new(23098)
        .seat_general(Seat(1), GEN_JIE_ZHAOYUN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Spear)]) // Equip != Basic -> YajiaoDiscard choice
        .start_at(Seat(0), Phase::Play)
        .build();

    let sl = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let jink = find_hand_card(runner.state(), Seat(1), CardKind::Jink);
    let top_spear = runner.state().zones.draw_pile()[0];

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl],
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
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yajiao,
        },
    );
    let p_opt = runner.expect_prompt(Seat(1));
    assert!(matches!(
        p_opt.kind,
        PromptKind::ChooseOption {
            reason: ChooseOptionReason::YajiaoDiscard,
            ..
        }
    ));
    // Attach BeforeCardsMove intercept hook on Seat(4) right before Yajiao returns top_spear to DrawPile top.
    runner.state_mut().players[4]
        .extra_skills
        .push(SkillId::HookInterceptBeforeMove);
    let _ = runner.take_events();

    // Option 1: keep on top of DrawPile -> must route through MoveCards (BeforeCardsMove + re-validation)!
    runner.act(Seat(1), Action::SelectOption { option_index: 1 });
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.zone_of(top_spear),
        Zone::Hand(Seat(4)),
        "BeforeCardsMove hook must intercept Yajiao ProcessingZone -> DrawPile top move"
    );
    assert!(
        runner.events().iter().any(|e| matches!(
            e,
            sgs_core::GameEvent::CardMoveSkipped {
                card_id,
                expected_from: Zone::ProcessingZone,
                actual_zone: Zone::Hand(Seat(4)),
                ..
            } if *card_id == top_spear
        )),
        "Unified MoveCards must re-validate zone and emit CardMoveSkipped after BeforeCardsMove intercept"
    );
}

#[test]
fn t2_shu_10_jie_liubei_rende_combinatorial_validation_target_dedup_and_retrigger() {
    // Sub-case A: Combinatorial validation + bounded legal_actions + target dedup +
    // re-trigger after Pass + pure virtual Colorless Slash (penetrates RenwangShield & Jianxiong recovers 0 cards!).
    let mut runner = ScenarioBuilder::new(23019)
        .seat_role(Seat(0), Role::Rebel)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_hp(Seat(0), 4, 4) // Full HP -> virtual Peach must NOT be offered!
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::RenwangShield))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu)) // Equip card must be rejected by Rende!
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .draw_pile_top(&[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let hand: Vec<CardId> = runner.state().zones.hand(Seat(0)).to_vec();
    let equip_chitu = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("Chitu");
    let expected_jx_draw = runner.state().zones.draw_pile()[0];

    let p0 = runner.expect_prompt(Seat(0));
    // 1. legal_actions emits a deterministic bounded representative set for Rende (<= 32)
    let mut actions = Vec::new();
    legal_actions(runner.state(), &p0, &mut actions);
    let rende_actions: Vec<&Action> = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseActiveSkill {
                    skill_id: SkillId::Rende,
                    ..
                }
            )
        })
        .collect();
    assert!(
        !rende_actions.is_empty() && rende_actions.len() <= 32,
        "Rende legal_actions must be non-empty and bounded (<= 32), got {}",
        rende_actions.len()
    );
    for act in &rende_actions {
        assert!(
            validate_action(runner.state(), &p0, act).is_ok(),
            "every enumerated Rende action must validate cleanly: {act:?}"
        );
    }

    // 2. validate_action accepts arbitrary non-enumerated subset [hand[1], hand[3], hand[4]]!
    let custom_subset = Action::UseActiveSkill {
        skill_id: SkillId::Rende,
        cards: vec![hand[1], hand[3], hand[4]],
        targets: vec![Seat(2)],
        option: None,
    };
    assert!(
        validate_action(runner.state(), &p0, &custom_subset).is_ok(),
        "validate_action must accept 100% of arbitrary legal Rende hand subsets"
    );
    // Negative validations: empty cards, duplicate cards, EquipmentZone card, self target
    assert!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Rende,
                cards: vec![],
                targets: vec![Seat(2)],
                option: None,
            }
        )
        .is_err()
    );
    assert!(matches!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Rende,
                cards: vec![hand[0], hand[0]],
                targets: vec![Seat(2)],
                option: None,
            }
        ),
        Err(ActionError::DuplicateCard(_))
    ));
    assert!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Rende,
                cards: vec![equip_chitu],
                targets: vec![Seat(2)],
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
                skill_id: SkillId::Rende,
                cards: vec![hand[0]],
                targets: vec![Seat(0)],
                option: None,
            }
        )
        .is_err()
    );

    // Step 1: Give 1 card to Seat(2) (total = 1 < 2 -> NO virtual basic prompt!)
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![hand[0]],
            targets: vec![Seat(2)],
            option: None,
        },
    );
    let p1 = runner.expect_prompt(Seat(0));
    assert!(matches!(p1.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(hand[0]), Zone::Hand(Seat(2)));

    // Same target Seat(2) CANNOT be given cards twice in the same PlayPhase!
    assert!(
        matches!(
            validate_action(
                runner.state(),
                &p1,
                &Action::UseActiveSkill {
                    skill_id: SkillId::Rende,
                    cards: vec![hand[1]],
                    targets: vec![Seat(2)],
                    option: None,
                }
            ),
            Err(ActionError::InvalidTargetSelection(_))
        ),
        "Rende must reject giving cards to the same target twice in the same PlayPhase"
    );

    // Step 2: Give 1 card to Seat(3) (total = 2 >= 2 -> RendeVirtualBasic offered!)
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![hand[1]],
            targets: vec![Seat(3)],
            option: None,
        },
    );
    let p_virt1 = runner.expect_prompt(Seat(0));
    match &p_virt1.kind {
        PromptKind::ChooseOption {
            reason: ChooseOptionReason::RendeVirtualBasic,
            options,
        } => {
            assert!(
                !options.iter().any(|o| o.index == 3),
                "Full-HP Liubei must NOT be offered virtual Peach (index 3)"
            );
            assert!(options.iter().any(|o| o.index == 0)); // Slash
            assert!(options.iter().any(|o| o.index == 1)); // FireSlash
            assert!(options.iter().any(|o| o.index == 2)); // ThunderSlash
            assert!(options.iter().any(|o| o.index == 4)); // Alcohol
            assert!(options.iter().any(|o| o.index == 5)); // Pass
        }
        other => panic!("expected RendeVirtualBasic ChooseOption prompt, got {other:?}"),
    }
    // Decline on 1st trigger (option 5 = pass)!
    runner.act(Seat(0), Action::SelectOption { option_index: 5 });

    // Step 3: Give 1 card to Seat(4) (total = 3 >= 2, declined previously -> offered AGAIN!)
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![hand[2]],
            targets: vec![Seat(4)],
            option: None,
        },
    );
    let p_virt2 = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_virt2.kind,
        PromptKind::ChooseOption {
            reason: ChooseOptionReason::RendeVirtualBasic,
            ..
        }
    ));
    // Choose virtual normal Slash (option 0) targeting Jie Caocao Seat(1) (who has RenwangShield!)
    runner.act(Seat(0), Action::SelectOption { option_index: 0 });
    let p_target = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_target.kind,
        PromptKind::SelectTargets {
            reason: SelectTargetsReason::SkillTarget,
            ..
        }
    ));
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );
    // Pure virtual Colorless Slash penetrates RenwangShield! Seat(1) passes Jink -> 1 Damage -> Jianxiong!
    runner.act(Seat(1), Action::Pass);
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );
    let p_after_slash = runner.expect_prompt(Seat(0));
    assert!(matches!(p_after_slash.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(
        runner.state().zones.zone_of(expected_jx_draw),
        Zone::Hand(Seat(1))
    );
    assert_eq!(
        runner.state().zones.hand(Seat(1)).len(),
        1,
        "Jianxiong on pure virtual Rende Slash must recover 0 physical cards and draw 1"
    );
    assert_eq!(runner.state().players[0].slash_used_in_play, 1);

    // Step 4: Give 1 card to Seat(5) -> virtual basic ALREADY used -> NO RendeVirtualBasic prompt!
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![hand[3]],
            targets: vec![Seat(5)],
            option: None,
        },
    );
    let p_no_more = runner.expect_prompt(Seat(0));
    assert!(matches!(p_no_more.kind, PromptKind::PlayPhase { .. }));

    // Sub-case B: No legal basic card at first (full HP, Slash & Alcohol already used) ->
    // later equips ZhugeCrossbow and Rendes a new target -> STILL triggers RendeVirtualBasic!
    let mut runner_retrig = ScenarioBuilder::new(23020)
        .seat_role(Seat(0), Role::Rebel)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::ZhugeCrossbow),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc = runner_retrig.state().zones.hand(Seat(0))[0];
    let sl = runner_retrig.state().zones.hand(Seat(0))[1];
    let r1 = runner_retrig.state().zones.hand(Seat(0))[2];
    let r2 = runner_retrig.state().zones.hand(Seat(0))[3];
    let xbow = runner_retrig.state().zones.hand(Seat(0))[4];
    let r3 = runner_retrig.state().zones.hand(Seat(0))[5];

    // Exhaust Alcohol and Slash quotas (and full HP -> 0 legal basic cards!)
    runner_retrig.act(
        Seat(0),
        Action::UseCard {
            cards: vec![alc],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_retrig.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_retrig.act(Seat(1), Action::Pass); // 2 Damage (drunk)

    // Give 2 cards to Seat(2): 0 legal basic cards -> NO prompt, rende_virtual_used stays false!
    runner_retrig.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![r1, r2],
            targets: vec![Seat(2)],
            option: None,
        },
    );
    let p_none = runner_retrig.expect_prompt(Seat(0));
    assert!(matches!(p_none.kind, PromptKind::PlayPhase { .. }));

    // Equip ZhugeCrossbow -> now Slash IS legal -> Rende 1 card to Seat(3) triggers virtual FireSlash!
    runner_retrig.act(
        Seat(0),
        Action::UseCard {
            cards: vec![xbow],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_retrig.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![r3],
            targets: vec![Seat(3)],
            option: None,
        },
    );
    runner_retrig.act(Seat(0), Action::SelectOption { option_index: 1 }); // FireSlash!
    runner_retrig.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );
    runner_retrig.act(Seat(1), Action::Pass);
    let back_b = runner_retrig.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_retrig.state().players[1].hp, 1);

    // Sub-case C: Injured Liubei uses Rende virtual Peach -> heals +1 HP!
    let mut runner_peach = ScenarioBuilder::new(23021)
        .seat_role(Seat(0), Role::Rebel)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_hp(Seat(0), 2, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let h0 = runner_peach.state().zones.hand(Seat(0))[0];
    let h1 = runner_peach.state().zones.hand(Seat(0))[1];
    runner_peach.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![h0, h1],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_peach.act(Seat(0), Action::SelectOption { option_index: 3 }); // Virtual Peach!
    let back_c = runner_peach.expect_prompt(Seat(0));
    assert!(matches!(back_c.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_peach.state().players[0].hp, 3);
}

#[test]
fn t2_shu_11_jie_liubei_jijiang_play_reactive_wusheng_longdan_and_anti_loop_lock() {
    // Sub-case A: PlayPhase active Jijiang asks alive Shu allies in Seat Order (skipping Wei & dead Shu);
    // Guanyu passes, Zhaoyun responds via Longdan (Jink -> Slash) -> triggers Zhaoyun's Yajiao AND
    // resolves Liubei's Slash consuming Liubei's Slash quota!
    let mut runner = ScenarioBuilder::new(23022)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_general(Seat(1), GEN_JIE_GUOJIA) // Wei -> skipped!
        .seat_general(Seat(2), GEN_JIE_GUANYU) // Shu -> asked first, passes
        .seat_general(Seat(3), GEN_JIE_ZHANGFEI) // Dead Shu -> skipped!
        .seat_dead(Seat(3))
        .seat_general(Seat(4), GEN_JIE_ZHAOYUN) // Shu -> responds via Longdan!
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Jink)])
        .seat_general(Seat(5), GEN_JIE_GUOJIA)
        .seat_general(Seat(6), GEN_JIE_GUOJIA)
        .seat_general(Seat(7), GEN_JIE_GUOJIA)
        .seat_hp(Seat(7), 3, 3)
        .start_at(Seat(0), Phase::Play)
        .build();

    let zy_jink = find_hand_card(runner.state(), Seat(4), CardKind::Jink);
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Jijiang,
            cards: vec![],
            targets: vec![Seat(7)],
            option: None,
        },
    );
    // Seat(1) (Wei) skipped -> Seat(2) (Guanyu) asked -> passes
    runner.act(Seat(2), Action::Pass);
    // Seat(3) (dead Shu) skipped -> Seat(4) (Zhaoyun) asked -> responds via Longdan!
    runner.act(
        Seat(4),
        Action::SubmitResponse {
            cards: vec![zy_jink],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Longdan),
        },
    );
    // Zhaoyun responded a Hand card off-turn -> Yajiao triggers! (Decline Yajiao)
    let p_yajiao = runner.expect_prompt(Seat(4));
    match &p_yajiao.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert!(options.iter().any(|o| o.skill_id == SkillId::Yajiao));
        }
        other => {
            panic!("expected Zhaoyun Yajiao prompt on PlayPhase Jijiang response, got {other:?}")
        }
    }
    runner.act(Seat(4), Action::Pass);
    // Seat(7) passes Jink -> takes 1 Damage -> decline Jie Guojia's Yiji; Liubei's Slash quota consumed!
    runner.act(Seat(7), Action::Pass);
    runner.act(Seat(7), Action::Pass); // Decline Yiji
    let back_a = runner.expect_prompt(Seat(0));
    assert!(matches!(back_a.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[7].hp, 2);
    assert_eq!(runner.state().players[0].slash_used_in_play, 1);

    // Sub-case B: Reactive Jijiang on SavageAssault -> Guanyu responds via Wusheng with Red Equip card!
    let mut runner_sa = ScenarioBuilder::new(23023)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_general(Seat(1), GEN_JIE_GUANYU) // Shu with Red Chitu equipped, 0 hand!
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_general(Seat(2), GEN_JIE_GUOJIA)
        .seat_general(Seat(3), GEN_JIE_GUOJIA)
        .seat_general(Seat(4), GEN_JIE_GUOJIA)
        .seat_general(Seat(5), GEN_JIE_GUOJIA)
        .seat_general(Seat(6), GEN_JIE_GUOJIA)
        .seat_general(Seat(7), GEN_JIE_GUOJIA)
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::SavageAssault)])
        .start_at(Seat(7), Phase::Play)
        .build();

    let sa = find_hand_card(runner_sa.state(), Seat(7), CardKind::SavageAssault);
    let chitu = runner_sa
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu");
    runner_sa.act(
        Seat(7),
        Action::UseCard {
            cards: vec![sa],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_sa.all_pass_current_window(); // Nullify for Seat(0)
    let p_jj = runner_sa.expect_prompt(Seat(0));
    match &p_jj.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options[0].skill_id, SkillId::Jijiang);
        }
        other => panic!("expected Jijiang trigger prompt on SavageAssault, got {other:?}"),
    }
    runner_sa.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Jijiang,
        },
    );
    runner_sa.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![chitu],
            as_card: Some(CardKind::Slash),
            skill_id: Some(SkillId::Wusheng),
        },
    );
    assert_eq!(
        runner_sa.state().players[0].hp,
        runner_sa.state().players[0].max_hp
    );

    // Sub-case C: PlayPhase active Jijiang all-pass -> does NOT consume Slash quota,
    // LOCKS Jijiang for remainder of PlayPhase (anti-loop!), and Liubei can still use his own physical Slash!
    let mut runner_lock = ScenarioBuilder::new(23024)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_general(Seat(1), GEN_JIE_GUANYU) // sole Shu ally
        .seat_general(Seat(2), GEN_JIE_GUOJIA)
        .seat_general(Seat(3), GEN_JIE_GUOJIA)
        .seat_general(Seat(4), GEN_JIE_GUOJIA)
        .seat_general(Seat(5), GEN_JIE_GUOJIA)
        .seat_general(Seat(6), GEN_JIE_GUOJIA)
        .seat_general(Seat(7), GEN_JIE_GUOJIA)
        .seat_hp(Seat(7), 3, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let own_slash = find_hand_card(runner_lock.state(), Seat(0), CardKind::Slash);
    runner_lock.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Jijiang,
            cards: vec![],
            targets: vec![Seat(7)],
            option: None,
        },
    );
    runner_lock.act(Seat(1), Action::Pass); // All Shu allies passed!

    let p_locked = runner_lock.expect_prompt(Seat(0));
    assert!(matches!(p_locked.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_lock.state().players[0].slash_used_in_play,
        0,
        "PlayPhase Jijiang all-pass must NOT consume Slash quota"
    );
    assert!(
        runner_lock.state().players[0].jijiang_locked_in_play,
        "PlayPhase Jijiang all-pass must lock Jijiang for the rest of PlayPhase"
    );
    // Negative: 2nd PlayPhase Jijiang REJECTED (prevents infinite self-play loop!)
    assert!(matches!(
        validate_action(
            runner_lock.state(),
            &p_locked,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jijiang,
                cards: vec![],
                targets: vec![Seat(7)],
                option: None,
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Jijiang))
    ));
    // Positive: Liubei can STILL use his own physical Slash!
    runner_lock.act(
        Seat(0),
        Action::UseCard {
            cards: vec![own_slash],
            targets: vec![Seat(7)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_lock.act(Seat(7), Action::Pass);
    runner_lock.act(Seat(7), Action::Pass); // Decline Jie Guojia Yiji
    let _ = runner_lock.expect_prompt(Seat(0));
    assert_eq!(runner_lock.state().players[7].hp, 2);

    // Sub-case D: Reactive Jijiang all-pass falls back to Lord's own Hand (single-window cap),
    // AND non-Lord Jie Liubei CANNOT activate Jijiang!
    let mut runner_fb = ScenarioBuilder::new(23025)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_general(Seat(1), GEN_JIE_GUANYU) // sole Shu ally
        .seat_general(Seat(2), GEN_JIE_GUOJIA)
        .seat_general(Seat(3), GEN_JIE_GUOJIA)
        .seat_general(Seat(4), GEN_JIE_GUOJIA)
        .seat_general(Seat(5), GEN_JIE_GUOJIA)
        .seat_general(Seat(6), GEN_JIE_GUOJIA)
        .seat_general(Seat(7), GEN_JIE_GUOJIA)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Duel)])
        .start_at(Seat(7), Phase::Play)
        .build();

    let duel_d = find_hand_card(runner_fb.state(), Seat(7), CardKind::Duel);
    let lord_sl = find_hand_card(runner_fb.state(), Seat(0), CardKind::Slash);
    runner_fb.act(
        Seat(7),
        Action::UseCard {
            cards: vec![duel_d],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_fb.all_pass_current_window(); // Nullify
    runner_fb.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Jijiang,
        },
    );
    runner_fb.act(Seat(1), Action::Pass); // Shu ally passes
    // Falls back directly to Lord's own RespondCard(Slash) — NOT a second Jijiang prompt!
    let p_fb = runner_fb.expect_prompt(Seat(0));
    assert!(matches!(p_fb.kind, PromptKind::RespondCard { .. }));
    runner_fb.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![lord_sl],
            as_card: None,
            skill_id: None,
        },
    );
    runner_fb.act(Seat(7), Action::Pass);
    runner_fb.act(Seat(7), Action::Pass); // Decline Jie Guojia Yiji
    let _ = runner_fb.expect_prompt(Seat(7));
    assert_eq!(runner_fb.state().players[7].hp, 2);

    // Non-Lord Rebel Jie Liubei CANNOT use Jijiang in PlayPhase
    let mut runner_rebel = ScenarioBuilder::new(23026)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GEN_JIE_LIUBEI)
        .seat_general(Seat(2), GEN_JIE_GUANYU)
        .start_at(Seat(1), Phase::Play)
        .build();
    let p_reb = runner_rebel.expect_prompt(Seat(1));
    assert!(matches!(
        validate_action(
            runner_rebel.state(),
            &p_reb,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jijiang,
                cards: vec![],
                targets: vec![Seat(2)],
                option: None,
            }
        ),
        Err(ActionError::InvalidSkillChoice(SkillId::Jijiang))
    ));
}

#[test]
fn t2_shu_12_jie_liubei_jijiang_collateral_preserves_weapon_and_processing_card() {
    // Seat(7) uses Collateral on Lord Jie Liubei (Seat(0), equipped with Spear) to Slash Seat(2) (Jie Caocao).
    // Lord triggers Jijiang -> Shu ally Seat(1) provides a physical Slash ->
    // Liubei keeps Spear, Slash hits Seat(2) (Jie Caocao), AND the Slash card is STILL in ProcessingZone
    // when Jie Caocao triggers Jianxiong (so Jianxiong recovers the Slash card + draws 1, with zero CardMoveSkipped!).
    let mut runner = ScenarioBuilder::new(23027)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear)) // range 3 -> Seat(2) is in attack range!
        .seat_general(Seat(1), GEN_JIE_GUANYU) // Shu ally with Slash
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_general(Seat(2), GEN_JIE_CAOCAO)
        .seat_hp(Seat(2), 4, 4)
        .seat_general(Seat(3), GEN_JIE_GUOJIA)
        .seat_general(Seat(4), GEN_JIE_GUOJIA)
        .seat_general(Seat(5), GEN_JIE_GUOJIA)
        .seat_general(Seat(6), GEN_JIE_GUOJIA)
        .seat_general(Seat(7), GEN_JIE_GUOJIA)
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Collateral)])
        .start_at(Seat(7), Phase::Play)
        .build();

    let col = find_hand_card(runner.state(), Seat(7), CardKind::Collateral);
    let ally_slash = find_hand_card(runner.state(), Seat(1), CardKind::Slash);
    let spear = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .expect("Spear");

    runner.act(
        Seat(7),
        Action::UseCard {
            cards: vec![col],
            targets: vec![Seat(0), Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.all_pass_current_window(); // Nullify
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Jijiang,
        },
    );
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![ally_slash],
            as_card: None,
            skill_id: None,
        },
    );
    runner.act(Seat(2), Action::Pass); // Pass Jink -> 1 Damage
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );
    let back = runner.expect_prompt(Seat(7));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.zone_of(spear),
        Zone::EquipmentZone(Seat(0), EquipSlot::Weapon),
        "Liubei must keep his weapon after Jijiang satisfies Collateral"
    );
    assert_eq!(runner.state().players[2].hp, 3);
    assert_eq!(
        runner.state().zones.zone_of(ally_slash),
        Zone::Hand(Seat(2)),
        "Slash card from Collateral+Jijiang must remain in ProcessingZone for Jianxiong recovery"
    );
}
