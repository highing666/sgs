//! Tier 2 Golden Scenarios for M2-2 Wei remaining 6 generals:
//! - 界郭嘉 (Tiandu, Yiji)
//! - 界张辽 (Tuxi)
//! - 界甄姬 (Qingguo, Luoshen)
//! - 荀彧 (Quhu, Jieming)
//! - 曹丕 (Xingshang, Fangzhu, Songwei)
//! - 张郃 (Qiaobian)

use sgs_core::engine::legal_actions;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardAssignment, CardId, CardKind, ChooseZoneReason, EquipSlot, GameEvent,
    GameState, GeneralId, HiddenHandSlot, Phase, PromptKind, Rank, RespondKind, Role, Seat,
    SelectCardsReason, SelectTargetsReason, SkillId, SpecialPileKind, Suit, Timing, Zone,
    ZoneCardPick, card_def, validate_action,
};

const GEN_JIE_SIMAYI: GeneralId = GeneralId(1);
const GEN_JIE_GUOJIA: GeneralId = GeneralId(2);
#[allow(dead_code)]
const GEN_JIE_ZHANGLIAO: GeneralId = GeneralId(3);
#[allow(dead_code)]
const GEN_JIE_ZHENJI: GeneralId = GeneralId(4);
#[allow(dead_code)]
const GEN_XUNYU: GeneralId = GeneralId(5);
#[allow(dead_code)]
const GEN_CAOPI: GeneralId = GeneralId(6);
#[allow(dead_code)]
const GEN_ZHANGHE: GeneralId = GeneralId(7);
#[allow(dead_code)]
const GEN_JIE_LIUBEI: GeneralId = GeneralId(8);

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
// Slice 1: 界郭嘉 (Tiandu, Yiji)
// =============================================================================

#[test]
fn t2_07_jie_guojia_tiandu_captures_resolved_judge_and_respects_retrial() {
    // Sub-case A: Jie Guojia's own Indulgence Judge resolves -> Tiandu obtains the judge card
    // from ProcessingZone directly into Guojia's Hand (instead of DiscardPile).
    let mut runner = ScenarioBuilder::new(21001)
        .seat_general(Seat(0), GEN_JIE_GUOJIA)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::FOUR)])
        .start_at(Seat(0), Phase::Judge)
        .build();

    let judge_card = runner.state().zones.draw_pile()[0];
    runner.all_pass_current_window(); // Nullify on Indulgence

    let p = runner.expect_prompt(Seat(0));
    match &p.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::JudgeResolved);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Tiandu));
        }
        other => panic!("expected Tiandu ChooseTriggerSkill, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tiandu,
        },
    );

    // Heart Indulgence failed -> enters Draw then Play; judge_card is in Guojia's Hand!
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.zone_of(judge_card),
        Zone::Hand(Seat(0)),
        "Tiandu must capture the resolved judge card into Guojia's Hand"
    );

    // Sub-case B: Jie Simayi retrial (Guicai) replaces Guojia's judge card -> Tiandu captures
    // the FINAL resolved retrial card, NOT the discarded original judge card!
    let mut runner_retrial = ScenarioBuilder::new(21002)
        .seat_general(Seat(0), GEN_JIE_GUOJIA)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)],
        )
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::FOUR)])
        .start_at(Seat(0), Phase::Judge)
        .build();

    let orig_judge = runner_retrial.state().zones.draw_pile()[0];
    let retrial_card = find_hand_card(runner_retrial.state(), Seat(1), CardKind::Slash);

    runner_retrial.all_pass_current_window(); // Nullify
    runner_retrial.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    runner_retrial.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![retrial_card],
        },
    );
    // Now Tiandu triggers for Guojia on the retried Spade Slash
    runner_retrial.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tiandu,
        },
    );
    // Indulgence succeeded (Spade) -> skips PlayPhase -> advances to Seat(1) PlayPhase
    let p_s1 = runner_retrial.expect_prompt(Seat(1));
    assert!(matches!(p_s1.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_retrial.state().zones.zone_of(retrial_card),
        Zone::Hand(Seat(0)),
        "Tiandu must capture the final retried judge card"
    );
    assert_eq!(
        runner_retrial.state().zones.zone_of(orig_judge),
        Zone::DiscardPile,
        "original replaced judge card must stay in DiscardPile"
    );

    // Sub-case C (Negative): Other seat's Judge does NOT trigger Guojia's Tiandu; sealed Guojia cannot Tiandu.
    let mut runner_neg = ScenarioBuilder::new(21003)
        .seat_general(Seat(0), GEN_JIE_GUOJIA)
        .seat_skills_sealed(Seat(0))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::FOUR)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let sealed_judge = runner_neg.state().zones.draw_pile()[0];
    runner_neg.all_pass_current_window();
    // Goes straight to PlayPhase without Tiandu prompt
    let p_neg = runner_neg.expect_prompt(Seat(0));
    assert!(matches!(p_neg.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_neg.state().zones.zone_of(sealed_judge),
        Zone::DiscardPile
    );
}

#[test]
fn t2_08_jie_guojia_yiji_per_point_distribute_original_hand_keep_all_and_combinatorial_validation()
{
    // Jie Guojia (Seat 1) holds 2 ORIGINAL hand cards [orig_a, orig_b], takes 2 Damage (drunk Slash).
    // 1st Yiji: draws 2 cards [d1, d2], distributes ORIGINAL hand cards `orig_a -> Seat(2)` and
    //   `orig_b -> Seat(3)` (proving Yiji is NOT limited to newly drawn cards and validates arbitrary
    //   legal combinations even outside legal_actions!).
    // 2nd Yiji: draws 2 more cards [d3, d4], submits EMPTY distribution `assignments: vec![]` (keep all!).
    let mut runner = ScenarioBuilder::new(21004)
        .seat_general(Seat(1), GEN_JIE_GUOJIA)
        .seat_hp(Seat(1), 3, 3)
        .seat_drunk(Seat(0))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::ExNihilo),
            CardSpec::kind(CardKind::Snatch),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let orig_a = find_hand_card(runner.state(), Seat(1), CardKind::Peach);
    let orig_b = find_hand_card(runner.state(), Seat(1), CardKind::Alcohol);
    let d1 = runner.state().zones.draw_pile()[0];
    let d2 = runner.state().zones.draw_pile()[1];
    let d3 = runner.state().zones.draw_pile()[2];
    let d4 = runner.state().zones.draw_pile()[3];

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

    // 1st Yiji trigger
    let t1 = runner.expect_prompt(Seat(1));
    match &t1.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::Damaged);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Yiji));
        }
        other => panic!("expected 1st Yiji trigger, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );

    // Draws d1, d2, then prompts DistributeCards
    let dist1 = runner.expect_prompt(Seat(1));
    match &dist1.kind {
        PromptKind::DistributeCards {
            eligible_targets,
            max_targets,
            min_assign,
            max_assign,
            ..
        } => {
            assert_eq!(*min_assign, 0);
            assert_eq!(*max_assign, 2);
            assert_eq!(*max_targets, 2);
            assert!(!eligible_targets.contains(&Seat(1)));
            assert!(eligible_targets.contains(&Seat(2)));
            assert!(eligible_targets.contains(&Seat(3)));
        }
        other => panic!("expected DistributeCards for 1st Yiji, got {other:?}"),
    }

    // Verify bounded legal_actions (<= 16) and validate_action exactness on arbitrary combinations & negatives!
    let mut actions = Vec::new();
    legal_actions(runner.state(), &dist1, &mut actions);
    assert!(!actions.is_empty() && actions.len() <= 16);
    for a in &actions {
        assert!(
            validate_action(runner.state(), &dist1, a).is_ok(),
            "every legal_actions entry must pass validate_action: {a:?}"
        );
    }

    // Negative validations: >2 cards rejected, self-target rejected, duplicate card rejected, Pass rejected
    assert!(matches!(
        validate_action(
            runner.state(),
            &dist1,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: orig_a,
                        target: Seat(2)
                    },
                    CardAssignment {
                        card_id: orig_b,
                        target: Seat(2)
                    },
                    CardAssignment {
                        card_id: d1,
                        target: Seat(2)
                    },
                ],
            }
        ),
        Err(ActionError::CardCountOutOfRange { .. })
    ));
    assert!(matches!(
        validate_action(
            runner.state(),
            &dist1,
            &Action::SubmitDistribution {
                assignments: vec![CardAssignment {
                    card_id: orig_a,
                    target: Seat(1)
                }],
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        validate_action(
            runner.state(),
            &dist1,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: orig_a,
                        target: Seat(2)
                    },
                    CardAssignment {
                        card_id: orig_a,
                        target: Seat(3)
                    },
                ],
            }
        ),
        Err(ActionError::DuplicateCard(_))
    ));
    assert!(matches!(
        validate_action(runner.state(), &dist1, &Action::Pass),
        Err(ActionError::WrongActionForPrompt)
    ));

    // Arbitrary legal combination NOT required to be in legal_actions:
    // distribute ORIGINAL hand cards (orig_a -> Seat(5), orig_b -> Seat(6))
    let custom_dist = Action::SubmitDistribution {
        assignments: vec![
            CardAssignment {
                card_id: orig_a,
                target: Seat(5),
            },
            CardAssignment {
                card_id: orig_b,
                target: Seat(6),
            },
        ],
    };
    assert!(validate_action(runner.state(), &dist1, &custom_dist).is_ok());
    runner.act(Seat(1), custom_dist);

    // 2nd Yiji trigger (for 2nd point of Damage!) — stepping executes the 1st distribution move.
    let t2 = runner.expect_prompt(Seat(1));
    assert_eq!(runner.state().zones.zone_of(orig_a), Zone::Hand(Seat(5)));
    assert_eq!(runner.state().zones.zone_of(orig_b), Zone::Hand(Seat(6)));
    assert_eq!(runner.state().zones.zone_of(d1), Zone::Hand(Seat(1)));
    assert_eq!(runner.state().zones.zone_of(d2), Zone::Hand(Seat(1)));
    match &t2.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::Damaged);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Yiji));
        }
        other => panic!("expected 2nd Yiji trigger, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );
    // Keep ALL cards (0-card distribution)
    runner.act(
        Seat(1),
        Action::SubmitDistribution {
            assignments: Vec::new(),
        },
    );

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 1);
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 4);
    for &c in &[d1, d2, d3, d4] {
        assert_eq!(runner.state().zones.zone_of(c), Zone::Hand(Seat(1)));
    }
}

// =============================================================================
// Slice 2: 界张辽 (Tuxi)
// =============================================================================

#[test]
fn t2_09_jie_zhangliao_tuxi_partial_full_blind_steal_combinatorial_and_empty_hand_negative() {
    // Sub-case A: Partial Tuxi (steal 1 from Seat(2), draw remaining 1 from DrawPile).
    let mut runner = ScenarioBuilder::new(21101)
        .seat_general(Seat(0), GEN_JIE_ZHANGLIAO)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Jink)])
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Alcohol),
            CardSpec::kind(CardKind::ExNihilo),
        ])
        .start_at(Seat(0), Phase::Draw)
        .build();

    let c2 = find_hand_card(runner.state(), Seat(2), CardKind::Peach);
    let deck_top = runner.state().zones.draw_pile()[0];
    let deck_second = runner.state().zones.draw_pile()[1];

    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhaseDrawCount);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Tuxi));
        }
        other => panic!("expected Tuxi trigger prompt, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tuxi,
        },
    );

    let sel = runner.expect_prompt(Seat(0));
    match &sel.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 2);
            assert_eq!(*reason, SelectTargetsReason::Tuxi);
            assert_eq!(eligible_targets, &vec![Seat(1), Seat(2), Seat(3)]);
        }
        other => panic!("expected Tuxi SelectTargets, got {other:?}"),
    }

    // Verify bounded legal_actions and 100% validate_action exactness on arbitrary subsets & negatives
    let mut actions = Vec::new();
    legal_actions(runner.state(), &sel, &mut actions);
    assert!(!actions.is_empty() && actions.len() <= 24);
    for a in &actions {
        assert!(validate_action(runner.state(), &sel, a).is_ok());
    }
    // Arbitrary reversed pair is valid
    assert!(
        validate_action(
            runner.state(),
            &sel,
            &Action::ConfirmTargets {
                targets: vec![Seat(3), Seat(1)],
            }
        )
        .is_ok()
    );
    // Negative validations: >2 targets, 0 targets, empty-hand Seat(4), self Seat(0), duplicate target
    assert!(
        validate_action(
            runner.state(),
            &sel,
            &Action::ConfirmTargets {
                targets: vec![Seat(1), Seat(2), Seat(3)],
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &sel,
            &Action::ConfirmTargets { targets: vec![] }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &sel,
            &Action::ConfirmTargets {
                targets: vec![Seat(4)],
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &sel,
            &Action::ConfirmTargets {
                targets: vec![Seat(1), Seat(1)],
            }
        )
        .is_err()
    );

    // Partial Tuxi: choose 1 target (Seat(2)) -> blind pick 1, then draw remaining 1 from DrawPile
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    let cz = runner.expect_prompt(Seat(0));
    match &cz.kind {
        PromptKind::ChooseZoneCard {
            target,
            allow_hand,
            allow_equip,
            allow_judge,
            reason,
            ..
        } => {
            assert_eq!(*target, Seat(2));
            assert!(*allow_hand);
            assert!(!*allow_equip);
            assert!(!*allow_judge);
            assert_eq!(*reason, ChooseZoneReason::Tuxi);
        }
        other => panic!("expected ChooseZoneCard(Tuxi), got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );

    let play = runner.expect_prompt(Seat(0));
    assert!(matches!(play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(c2), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(deck_top), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(deck_second), Zone::DrawPile);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 2);

    // Sub-case B: Full Tuxi (draw 2 fewer -> steal 1 each from Seat(3) & Seat(1), draw 0 from deck!)
    let mut runner_full = ScenarioBuilder::new(21102)
        .seat_general(Seat(0), GEN_JIE_ZHANGLIAO)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Jink)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Draw)
        .build();

    let f_c1 = find_hand_card(runner_full.state(), Seat(1), CardKind::Slash);
    let f_c3 = find_hand_card(runner_full.state(), Seat(3), CardKind::Jink);
    let f_deck_top = runner_full.state().zones.draw_pile()[0];

    runner_full.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tuxi,
        },
    );
    runner_full.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(3), Seat(1)],
        },
    );
    runner_full.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    runner_full.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );
    let play_f = runner_full.expect_prompt(Seat(0));
    assert!(matches!(play_f.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_full.state().zones.zone_of(f_c1), Zone::Hand(Seat(0)));
    assert_eq!(runner_full.state().zones.zone_of(f_c3), Zone::Hand(Seat(0)));
    assert_eq!(
        runner_full.state().zones.zone_of(f_deck_top),
        Zone::DrawPile
    );
    assert_eq!(runner_full.state().zones.hand(Seat(0)).len(), 2);

    // Sub-case C (Negative): No other seat has hand cards -> Tuxi does NOT trigger; draws 2 normally.
    let mut runner_empty = ScenarioBuilder::new(21103)
        .seat_general(Seat(0), GEN_JIE_ZHANGLIAO)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::KylinBow)) // equip only, 0 hand!
        .start_at(Seat(0), Phase::Draw)
        .build();
    let play_e = runner_empty.expect_prompt(Seat(0));
    assert!(matches!(play_e.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_empty.state().zones.hand(Seat(0)).len(), 2);
}

// =============================================================================
// Slice 3: 界甄姬 (Qingguo, Luoshen)
// =============================================================================

#[test]
fn t2_10_jie_zhenji_qingguo_black_hand_use_respond_and_red_equip_banned_negative() {
    // Sub-case A (RespondKind::Use on Slash): Black Hand card converts to Jink;
    // Red Hand card and Black Equipment card are REJECTED!
    let mut runner = ScenarioBuilder::new(21201)
        .seat_general(Seat(1), GEN_JIE_ZHENJI)
        .seat_hp(Seat(1), 3, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Blade, Suit::Spade))
        .start_at(Seat(0), Phase::Play)
        .build();

    let atk_slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let black_hand = find_hand_card(runner.state(), Seat(1), CardKind::Slash);
    let red_hand = find_hand_card(runner.state(), Seat(1), CardKind::Peach);
    let black_equip = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Weapon)
        .expect("Spade Blade equipped");

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![atk_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    let p = runner.expect_prompt(Seat(1));
    assert!(matches!(
        p.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            ..
        }
    ));
    let mut actions = Vec::new();
    legal_actions(runner.state(), &p, &mut actions);
    let qingguo_action = Action::SubmitResponse {
        cards: vec![black_hand],
        as_card: Some(CardKind::Jink),
        skill_id: Some(SkillId::Qingguo),
    };
    assert!(actions.contains(&qingguo_action));
    assert!(validate_action(runner.state(), &p, &qingguo_action).is_ok());

    // Negative: Red hand card rejected
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::SubmitResponse {
                cards: vec![red_hand],
                as_card: Some(CardKind::Jink),
                skill_id: Some(SkillId::Qingguo),
            }
        )
        .is_err()
    );
    // Negative: Black Equipment card rejected (Qingguo is Hand-only!)
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::SubmitResponse {
                cards: vec![black_equip],
                as_card: Some(CardKind::Jink),
                skill_id: Some(SkillId::Qingguo),
            }
        )
        .is_err()
    );

    runner.act(Seat(1), qingguo_action);
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().zones.zone_of(black_hand), Zone::DiscardPile);

    // Sub-case B (RespondKind::Respond on ArcheryAttack): Club Hand card responds as Jink!
    let mut runner_arch = ScenarioBuilder::new(21202)
        .seat_general(Seat(1), GEN_JIE_ZHENJI)
        .seat_hp(Seat(1), 3, 3)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ArcheryAttack)])
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let archery = find_hand_card(runner_arch.state(), Seat(0), CardKind::ArcheryAttack);
    let club_hand = find_hand_card(runner_arch.state(), Seat(1), CardKind::Slash);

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
    let p_resp = runner_arch.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    respond_kind: RespondKind::Respond,
                    ..
                }
            )
    });
    assert!(matches!(
        p_resp.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Respond,
            ..
        }
    ));
    runner_arch.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![club_hand],
            as_card: Some(CardKind::Jink),
            skill_id: Some(SkillId::Qingguo),
        },
    );
    assert_eq!(runner_arch.state().players[1].hp, 3);

    // Sub-case C (Negative): Sealed Zhenji cannot use Qingguo.
    let mut runner_sealed = ScenarioBuilder::new(21203)
        .seat_general(Seat(1), GEN_JIE_ZHENJI)
        .seat_skills_sealed(Seat(1))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_s = find_hand_card(runner_sealed.state(), Seat(0), CardKind::Slash);
    let blk_s = find_hand_card(runner_sealed.state(), Seat(1), CardKind::Slash);
    runner_sealed.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_s],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_sealed = runner_sealed.expect_prompt(Seat(1));
    assert!(
        validate_action(
            runner_sealed.state(),
            &p_sealed,
            &Action::SubmitResponse {
                cards: vec![blk_s],
                as_card: Some(CardKind::Jink),
                skill_id: Some(SkillId::Qingguo),
            }
        )
        .is_err()
    );
}

#[test]
fn t2_11_jie_zhenji_luoshen_chain_hand_limit_exempt_and_guicai_retrial_interception() {
    // Sub-case A: Continuous Black Luoshen chain -> Black cards obtained into Hand and EXEMPT from
    // hand limit in DiscardPhase -> Red judge card stops the chain and goes to DiscardPile.
    let mut runner = ScenarioBuilder::new(21204)
        .seat_general(Seat(0), GEN_JIE_ZHENJI)
        .seat_hp(Seat(0), 3, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Slash, Suit::Club),
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
            CardSpec::with_suit(CardKind::Slash, Suit::Heart),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();

    let blk1 = runner.state().zones.draw_pile()[0];
    let blk2 = runner.state().zones.draw_pile()[1];
    let red_stop = runner.state().zones.draw_pile()[2];
    let draw1 = runner.state().zones.draw_pile()[3];
    let draw2 = runner.state().zones.draw_pile()[4];

    // 1st Luoshen (from PhasePrepareStart TriggerWindow)
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Luoshen,
        },
    );
    // blk1 is Black -> obtained & prompted to continue Luoshen
    let cont1 = runner.expect_prompt(Seat(0));
    match &cont1.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::Luoshen);
        }
        other => panic!("expected 1st Luoshen continue prompt, got {other:?}"),
    }
    assert_eq!(runner.state().zones.zone_of(blk1), Zone::Hand(Seat(0)));
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Luoshen,
        },
    );

    // blk2 is Black -> obtained & prompted to continue Luoshen
    let cont2 = runner.expect_prompt(Seat(0));
    assert!(matches!(cont2.kind, PromptKind::ChooseTriggerSkill { .. }));
    assert_eq!(runner.state().zones.zone_of(blk2), Zone::Hand(Seat(0)));
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Luoshen,
        },
    );

    // red_stop is Red -> goes to DiscardPile & Luoshen stops -> draws draw1, draw2 -> enters PlayPhase!
    let play = runner.expect_prompt(Seat(0));
    assert!(matches!(play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(red_stop), Zone::DiscardPile);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 7);

    // End PlayPhase -> DiscardPhase: 7 total cards, 2 exempt (blk1, blk2) => 5 countable vs limit 3
    // => MUST discard ONLY 2 non-exempt cards (and blk1/blk2 MUST NOT be selectable!).
    runner.act(Seat(0), Action::EndPlayPhase);
    let disc = runner.expect_prompt(Seat(0));
    match &disc.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!(*reason, SelectCardsReason::DiscardPhase);
            assert_eq!(*min_count, 2);
            assert_eq!(*max_count, 2);
            assert!(
                !selectable_cards.contains(&blk1) && !selectable_cards.contains(&blk2),
                "Luoshen-obtained cards must be exempt from hand limit & not selectable in DiscardPhase"
            );
        }
        other => panic!("expected DiscardPhase SelectCards, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![draw1, draw2],
        },
    );

    // Next seat's PlayPhase -> Zhenji ended turn keeping 5 cards (3 normal + 2 Luoshen exempt)!
    let next_p = runner.expect_prompt(Seat(1));
    assert!(matches!(next_p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 5);
    assert_eq!(runner.state().zones.zone_of(blk1), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(blk2), Zone::Hand(Seat(0)));
    assert!(
        !runner.state().players[0]
            .exempt_from_hand_limit
            .contains(blk1)
            && !runner.state().players[0]
                .exempt_from_hand_limit
                .contains(blk2),
        "TurnEnd must clear Luoshen exempt_from_hand_limit mask"
    );

    // Sub-case B: Guicai retrial flips Luoshen Black -> Red, intercepting and stopping the chain!
    let mut runner_retrial = ScenarioBuilder::new(21205)
        .seat_general(Seat(0), GEN_JIE_ZHENJI)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
        )
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            CardSpec::with_suit(CardKind::Jink, Suit::Heart),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();

    let orig_black = runner_retrial.state().zones.draw_pile()[0];
    let retrial_red = find_hand_card(runner_retrial.state(), Seat(1), CardKind::Peach);

    runner_retrial.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Luoshen,
        },
    );
    runner_retrial.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    runner_retrial.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![retrial_red],
        },
    );

    // Retried to Red -> Luoshen immediately stops, neither orig_black nor retrial_red enters Zhenji's hand!
    let play_r = runner_retrial.expect_prompt(Seat(0));
    assert!(matches!(play_r.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_retrial.state().zones.zone_of(orig_black),
        Zone::DiscardPile
    );
    assert_eq!(
        runner_retrial.state().zones.zone_of(retrial_red),
        Zone::DiscardPile
    );
    assert_eq!(runner_retrial.state().zones.hand(Seat(0)).len(), 2);
}

// =============================================================================
// Slice 4: 荀彧 (Quhu, Jieming)
// =============================================================================

#[test]
fn t2_12_xunyu_quhu_win_damage_no_victim_noop_lose_tie_self_damage_and_once_per_phase() {
    // Sub-case A: Win Quhu Pindian -> Seat(1) deals 1 normal Damage to Seat(2) in Seat(1)'s attack range;
    // hp <= Xunyu & empty-hand targets rejected; once-per-phase enforced.
    let mut runner = ScenarioBuilder::new(21301)
        .seat_general(Seat(0), GEN_XUNYU)
        .seat_hp(Seat(0), 2, 3)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hp(Seat(2), 2, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::TEN),
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank::TWO),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Slash, Suit::Club, Rank::FIVE)],
        )
        .seat_hand(
            Seat(2),
            &[CardSpec::exact(CardKind::Slash, Suit::Club, Rank::TWO)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let king = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let five = find_hand_card(runner.state(), Seat(1), CardKind::Slash);

    let play = runner.expect_prompt(Seat(0));
    match &play.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(usable_skills.iter().any(|h| h.skill_id == SkillId::Quhu));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    // Negative: Seat(2) has hp == Xunyu (not >), Seat(3) has 0 hand cards -> both rejected!
    assert!(
        validate_action(
            runner.state(),
            &play,
            &Action::UseActiveSkill {
                skill_id: SkillId::Quhu,
                cards: vec![],
                targets: vec![Seat(2)],
                option: None,
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &play,
            &Action::UseActiveSkill {
                skill_id: SkillId::Quhu,
                cards: vec![],
                targets: vec![Seat(3)],
                option: None,
            }
        )
        .is_err()
    );

    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Quhu,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    // Pindian: Seat(0) picks King, Seat(1) picks Five -> Seat(0) wins!
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![king] });
    runner.act(Seat(1), Action::ConfirmCards { cards: vec![five] });

    let pick_victim = runner.expect_prompt(Seat(0));
    match &pick_victim.kind {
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
            assert_eq!(*reason, SelectTargetsReason::QuhuDamage);
            assert!(eligible_targets.contains(&Seat(2)));
            assert!(eligible_targets.contains(&Seat(0)));
            assert!(!eligible_targets.contains(&Seat(1)));
        }
        other => panic!("expected QuhuDamage SelectTargets, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );

    // Back in PlayPhase: Seat(2) took 1 damage from Seat(1), and Quhu is used up for this PlayPhase!
    let play2 = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[2].hp, 1);
    assert_eq!(runner.state().players[0].hp, 2);
    match &play2.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(!usable_skills.iter().any(|h| h.skill_id == SkillId::Quhu));
        }
        other => panic!("expected PlayPhase after Quhu, got {other:?}"),
    }
    assert!(
        validate_action(
            runner.state(),
            &play2,
            &Action::UseActiveSkill {
                skill_id: SkillId::Quhu,
                cards: vec![],
                targets: vec![Seat(1)],
                option: None,
            }
        )
        .is_err()
    );

    // Sub-case B: Win Quhu Pindian, but target has NO other alive seat in its attack range -> no-op!
    let mut runner_noop = ScenarioBuilder::new(21302)
        .seat_general(Seat(0), GEN_XUNYU)
        .seat_hp(Seat(0), 2, 3)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Dilu)) // +1 DefensiveHorse
        .seat_equip(Seat(2), CardSpec::kind(CardKind::Jueying)) // +1 DefensiveHorse
        .seat_hand(
            Seat(0),
            &[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::TEN)],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Slash, Suit::Club, Rank::TWO)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let k_b = find_hand_card(runner_noop.state(), Seat(0), CardKind::Slash);
    let t_b = find_hand_card(runner_noop.state(), Seat(1), CardKind::Slash);
    runner_noop.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Quhu,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_noop.act(Seat(0), Action::ConfirmCards { cards: vec![k_b] });
    runner_noop.act(Seat(1), Action::ConfirmCards { cards: vec![t_b] });
    // Target Seat(1) has attack range 1, distance to both neighbors is 2 -> NO prompt, NO damage!
    let back_noop = runner_noop.expect_prompt(Seat(0));
    assert!(matches!(back_noop.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_noop.state().players[0].hp, 2);
    assert_eq!(runner_noop.state().players[2].hp, 4);

    // Sub-case C: Tie Pindian (Rank::SEVEN == Rank::SEVEN) -> counts as LOSS -> Seat(1) deals 1 Damage to Xunyu!
    let mut runner_tie = ScenarioBuilder::new(21303)
        .seat_general(Seat(0), GEN_XUNYU)
        .seat_hp(Seat(0), 2, 3)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(
            Seat(0),
            &[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Slash, Suit::Club, Rank::SEVEN)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0_7 = find_hand_card(runner_tie.state(), Seat(0), CardKind::Slash);
    let s1_7 = find_hand_card(runner_tie.state(), Seat(1), CardKind::Slash);
    runner_tie.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Quhu,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_tie.act(Seat(0), Action::ConfirmCards { cards: vec![s0_7] });
    runner_tie.act(Seat(1), Action::ConfirmCards { cards: vec![s1_7] });
    // Seat(1) deals 1 normal Damage to Xunyu -> Jieming triggers!
    let jm_trig = runner_tie.expect_prompt(Seat(0));
    match &jm_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::Damaged);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Jieming));
        }
        other => panic!("expected Jieming trigger after Quhu loss damage, got {other:?}"),
    }
    assert_eq!(runner_tie.state().players[0].hp, 1);
}

#[test]
fn t2_13_xunyu_jieming_per_point_fill_cap_5_and_full_hand_negative() {
    // Sub-case A: Xunyu (Seat 1) takes 2 Damage (drunk Slash) -> Jieming triggers TWICE:
    // - Seat(2) has max_hp=6, hand=1 -> cap is min(6, 5) = 5 -> draws 4 to reach 5!
    // - Seat(3) has max_hp=3, hand=3 -> NOT eligible!
    // - 2nd Jieming: Xunyu targets self (max_hp=3, hand=0) -> draws 3 to reach 3!
    let mut runner = ScenarioBuilder::new(21304)
        .seat_general(Seat(1), GEN_XUNYU)
        .seat_hp(Seat(1), 3, 3)
        .seat_hp(Seat(2), 4, 6)
        .seat_hp(Seat(3), 3, 3)
        .seat_drunk(Seat(0))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(
            Seat(3),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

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
    runner.act(Seat(1), Action::Pass); // 2 Damage

    // 1st Jieming -> target Seat(2) (max_hp=6 -> capped at 5!)
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jieming,
        },
    );
    let sel1 = runner.expect_prompt(Seat(1));
    match &sel1.kind {
        PromptKind::SelectTargets {
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*reason, SelectTargetsReason::Jieming);
            assert!(eligible_targets.contains(&Seat(2)));
            assert!(eligible_targets.contains(&Seat(1)));
            assert!(
                !eligible_targets.contains(&Seat(3)),
                "Seat(3) already at min(max_hp, 5) must NOT be eligible for Jieming"
            );
        }
        other => panic!("expected Jieming SelectTargets, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );

    // 2nd Jieming -> target self Seat(1) (max_hp=3, hand=0 -> draws 3!)
    let t2 = runner.expect_prompt(Seat(1));
    assert_eq!(
        runner.state().zones.hand(Seat(2)).len(),
        5,
        "Jieming must cap draw at min(max_hp=6, 5) = 5"
    );
    assert!(matches!(t2.kind, PromptKind::ChooseTriggerSkill { .. }));
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jieming,
        },
    );
    runner.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 3);

    // Sub-case B (Negative): ALL alive seats already have hand >= min(max_hp, 5) -> Jieming does NOT trigger!
    let mut b = ScenarioBuilder::new(21305)
        .seat_general(Seat(1), GEN_XUNYU)
        .seat_hp(Seat(0), 1, 1)
        .seat_hp(Seat(1), 2, 2)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        );
    for s in 2..8 {
        b = b.seat_dead(Seat(s));
    }
    let mut runner_full = b.start_at(Seat(0), Phase::Play).build();
    let sl_f = find_hand_card(runner_full.state(), Seat(0), CardKind::Slash);
    runner_full.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_f],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_full.act(Seat(1), Action::Pass); // 1 Damage; both Seat(0) and Seat(1) have hand=1 == max_hp=1 -> NO Jieming!
    let back_f = runner_full.expect_prompt(Seat(0));
    assert!(matches!(back_f.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_full.state().zones.hand(Seat(1)).len(), 2);
}

// =============================================================================
// Slice 5: 曹丕 (Xingshang, Fangzhu, Songwei)
// =============================================================================

#[test]
fn t2_14_caopi_xingshang_obtains_hand_and_equip_only_excluding_judge_and_special_pile() {
    // Sub-case A: Dying Rebel Seat(1) holds Hand, Equip, JudgeZone, and SpecialPile(Qianxun).
    // Caopi (Seat 3) triggers Xingshang -> obtains ONLY Hand + Equip; Judge & SpecialPile go to DiscardPile!
    let mut runner = ScenarioBuilder::new(21401)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(3), GEN_CAOPI)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::KylinBow))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_special_pile(
            Seat(1),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Alcohol)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let dead_hand = find_hand_card(runner.state(), Seat(1), CardKind::Jink);
    let dead_equip = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Weapon)
        .expect("weapon equipped");
    let dead_judge = runner.state().zones.judge_zone(Seat(1))[0].card_id;
    let dead_special = runner
        .state()
        .zones
        .special_pile_iter(Seat(1), SpecialPileKind::Qianxun)
        .next()
        .expect("special pile card");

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
    runner.act(Seat(1), Action::Pass); // Don't dodge -> Dying
    runner.all_pass_current_window(); // Nobody rescues -> Seat(1) dies

    let p_xs = runner.expect_prompt(Seat(3));
    match &p_xs.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::BeforeDeath);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Xingshang));
        }
        other => panic!("expected Xingshang BeforeDeath prompt, got {other:?}"),
    }
    runner.act(
        Seat(3),
        Action::TriggerSkill {
            skill_id: SkillId::Xingshang,
        },
    );

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(dead_hand), Zone::Hand(Seat(3)));
    assert_eq!(
        runner.state().zones.zone_of(dead_equip),
        Zone::Hand(Seat(3))
    );
    assert_eq!(
        runner.state().zones.zone_of(dead_judge),
        Zone::DiscardPile,
        "Xingshang must NOT obtain JudgeZone cards"
    );
    assert_eq!(
        runner.state().zones.zone_of(dead_special),
        Zone::DiscardPile,
        "Xingshang must NOT obtain SpecialPile cards"
    );

    // Sub-case B (Negative): Dead seat has ONLY JudgeZone & SpecialPile (0 Hand, 0 Equip) -> NO Xingshang!
    let mut runner_neg = ScenarioBuilder::new(21402)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(3), GEN_CAOPI)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_special_pile(
            Seat(1),
            SpecialPileKind::Qianxun,
            &[CardSpec::kind(CardKind::Alcohol)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_n = find_hand_card(runner_neg.state(), Seat(0), CardKind::Slash);
    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_n],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_neg.act(Seat(1), Action::Pass); // Dying
    runner_neg.all_pass_current_window(); // Dies -> straight back to Seat(0) PlayPhase, NO Xingshang!
    let back_n = runner_neg.expect_prompt(Seat(0));
    assert!(matches!(back_n.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_neg.state().zones.hand(Seat(3)).len(), 0);
}

#[test]
fn t2_15_caopi_fangzhu_once_per_event_toggle_turned_over_and_zero_lost_hp() {
    // Sub-case A: Caopi (Seat 1, hp=3, max_hp=3) takes 2 Damage (drunk Slash) -> hp=1 (lost_hp=2).
    // Fangzhu triggers STRICTLY ONCE (per event, not per point!), flips Seat(2) Turned Over, draws 2.
    let mut runner = ScenarioBuilder::new(21403)
        .seat_general(Seat(1), GEN_CAOPI)
        .seat_hp(Seat(1), 3, 3)
        .seat_drunk(Seat(0))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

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
    runner.act(Seat(1), Action::Pass); // 2 Damage

    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fangzhu,
        },
    );
    let sel = runner.expect_prompt(Seat(1));
    match &sel.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert_eq!(*reason, SelectTargetsReason::Fangzhu);
            assert!(!eligible_targets.contains(&Seat(1)));
            assert!(eligible_targets.contains(&Seat(2)));
        }
        other => panic!("expected Fangzhu SelectTargets, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );

    // Must return straight to Seat(0) PlayPhase (ONLY 1 Fangzhu for 2-point damage!)
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert!(runner.state().players[2].turned_over);
    assert_eq!(runner.state().zones.hand(Seat(2)).len(), 2);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::PlayerTurnedOverChanged {
            seat: Seat(2),
            turned_over: true
        }
    )));

    // Sub-case B: Toggle already-Turned Over Seat(2) back to face-up AND draw lost_hp cards.
    let mut runner_flip = ScenarioBuilder::new(21404)
        .seat_general(Seat(1), GEN_CAOPI)
        .seat_hp(Seat(1), 2, 3)
        .seat_turned_over(Seat(2))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_f = find_hand_card(runner_flip.state(), Seat(0), CardKind::Slash);
    runner_flip.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_f],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_flip.act(Seat(1), Action::Pass); // hp 2 -> 1 (lost_hp = 2)
    runner_flip.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fangzhu,
        },
    );
    runner_flip.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    let back_f = runner_flip.expect_prompt(Seat(0));
    assert!(matches!(back_f.kind, PromptKind::PlayPhase { .. }));
    assert!(
        !runner_flip.state().players[2].turned_over,
        "Fangzhu must toggle an already Turned Over seat back to face-up"
    );
    assert_eq!(runner_flip.state().zones.hand(Seat(2)).len(), 2);

    // Sub-case C: 0 lost HP at Damaged (Caopi hp=1/1, takes 1 damage -> Dying -> Peach -> hp=1/1 -> lost_hp=0)
    // Fangzhu STILL triggers, flips Seat(2) Turned Over, and draws 0 cards!
    let mut runner_zero = ScenarioBuilder::new(21405)
        .seat_general(Seat(1), GEN_CAOPI)
        .seat_hp(Seat(1), 1, 1)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_z = find_hand_card(runner_zero.state(), Seat(0), CardKind::Slash);
    let peach_z = find_hand_card(runner_zero.state(), Seat(1), CardKind::Peach);
    runner_zero.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_z],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_zero.act(Seat(1), Action::Pass); // Takes 1 damage -> hp=0 -> Dying
    runner_zero.act(Seat(0), Action::Pass); // Seat(0) passes Dying rescue
    runner_zero.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![peach_z],
            as_card: None,
            skill_id: None,
        },
    ); // Rescued back to 1/1 -> lost_hp == 0!
    runner_zero.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fangzhu,
        },
    );
    runner_zero.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    let back_z = runner_zero.expect_prompt(Seat(0));
    assert!(matches!(back_z.kind, PromptKind::PlayPhase { .. }));
    assert!(
        runner_zero.state().players[2].turned_over,
        "Fangzhu with 0 lost HP must still flip target Turned Over"
    );
    assert_eq!(
        runner_zero.state().zones.hand(Seat(2)).len(),
        0,
        "Fangzhu with 0 lost HP must draw 0 cards"
    );
}

#[test]
fn t2_16_caopi_songwei_wei_ally_autonomous_trigger_red_retrial_and_non_lord_negative() {
    // Sub-case A: Wei ally Jie Guojia (Seat 1) resolves a Black Judge -> Seat(1) autonomously chooses
    // BOTH Tiandu (take card) and Songwei (Lord Caopi Seat(0) draws 1)!
    let mut runner = ScenarioBuilder::new(21406)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_CAOPI)
        .seat_general(Seat(1), GEN_JIE_GUOJIA)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::kind(CardKind::Peach),
        ])
        .start_at(Seat(1), Phase::Judge)
        .build();

    let black_judge = runner.state().zones.draw_pile()[0];
    let lord_draw = runner.state().zones.draw_pile()[1];
    runner.all_pass_current_window(); // Nullify

    // Seat(1) (the Wei ally, NOT Lord Caopi!) gets ChooseTriggerSkill containing BOTH Tiandu & Songwei
    let p_trig = runner.expect_prompt(Seat(1));
    match &p_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::JudgeResolved);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Tiandu));
            assert!(options.iter().any(|o| o.skill_id == SkillId::Songwei));
        }
        other => panic!("expected Wei ally Tiandu+Songwei prompt, got {other:?}"),
    }
    // Trigger Tiandu first (takes judge card out of ProcessingZone), then Songwei STILL works!
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Tiandu,
        },
    );
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Songwei,
        },
    );

    let p2 = runner.expect_prompt(Seat(2));
    assert!(matches!(p2.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.zone_of(black_judge),
        Zone::Hand(Seat(1))
    );
    assert_eq!(runner.state().zones.zone_of(lord_draw), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 1);

    // Sub-case B (Negatives):
    // 1. Lord Caopi's OWN Black judge does NOT trigger Songwei.
    let mut runner_self = ScenarioBuilder::new(21407)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_CAOPI)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    runner_self.all_pass_current_window(); // Nullify -> straight past Judge & Draw -> Seat(1) PlayPhase
    let p_s1 = runner_self.expect_prompt(Seat(1));
    assert!(matches!(p_s1.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_self.state().zones.hand(Seat(0)).len(), 2); // only Draw phase's 2 cards, no Songwei!

    // 2. Non-Lord Caopi (Role::Rebel) cannot grant Songwei to Wei ally.
    let mut runner_rebel = ScenarioBuilder::new(21408)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(2), GEN_CAOPI)
        .seat_general(Seat(1), GEN_JIE_ZHANGLIAO)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(1), Phase::Judge)
        .build();
    runner_rebel.all_pass_current_window(); // Nullify -> NO Songwei prompt!
    let p_r2 = runner_rebel.expect_prompt(Seat(2));
    assert!(matches!(p_r2.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_rebel.state().zones.hand(Seat(2)).len(), 2); // only Seat(2)'s own Draw phase, 0 from Songwei!

    // 3. Shu ally's Black judge does NOT trigger Lord Caopi's Songwei.
    let mut runner_shu = ScenarioBuilder::new(21409)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_CAOPI)
        .seat_general(Seat(1), GEN_JIE_LIUBEI)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(1), Phase::Judge)
        .build();
    runner_shu.all_pass_current_window(); // Nullify -> NO Songwei!
    let p_shu2 = runner_shu.expect_prompt(Seat(2));
    assert!(matches!(p_shu2.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_shu.state().zones.hand(Seat(0)).len(), 0);
}

// =============================================================================
// Slice 6: 张郃 (Qiaobian)
// =============================================================================

#[test]
fn t2_17_zhanghe_qiaobian_skip_judge_draw_discard_and_already_skipped_negative() {
    // Sub-case A: Skip Judge (bypass Indulgence), skip Draw (blind steal from 2 seats),
    // pass Play, skip Discard (keep 3 cards at hp=2!).
    let mut runner = ScenarioBuilder::new(21501)
        .seat_general(Seat(0), GEN_ZHANGHE)
        .seat_hp(Seat(0), 2, 4)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Snatch)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Duel)])
        .start_at(Seat(0), Phase::Judge)
        .build();

    let h1 = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let h2 = find_hand_card(runner.state(), Seat(0), CardKind::Jink);
    let h3 = find_hand_card(runner.state(), Seat(0), CardKind::Peach);
    let s1_card = find_hand_card(runner.state(), Seat(1), CardKind::ExNihilo);
    let s2_card = find_hand_card(runner.state(), Seat(2), CardKind::Snatch);
    let deck_top = runner.state().zones.draw_pile()[0];

    // 1. PhaseJudgeStart -> trigger Qiaobian -> discard h1 -> Indulgence NOT judged!
    let p_j = runner.expect_prompt(Seat(0));
    match &p_j.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhaseJudgeStart);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Qiaobian));
        }
        other => panic!("expected PhaseJudgeStart Qiaobian, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    let disc_j = runner.expect_prompt(Seat(0));
    assert!(matches!(
        disc_j.kind,
        PromptKind::SelectCards {
            reason: SelectCardsReason::QiaobianSkip,
            ..
        }
    ));
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![h1] });

    // 2. PhaseDrawStart -> trigger Qiaobian -> discard h2 -> pick [Seat(1), Seat(2)] -> blind steal 2!
    let p_d = runner.expect_prompt(Seat(0));
    assert_eq!(
        runner.state().zones.judge_zone(Seat(0)).len(),
        1,
        "skipped Judge phase must leave Indulgence untouched in JudgeZone"
    );
    match &p_d.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhaseDrawStart);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Qiaobian));
        }
        other => panic!("expected PhaseDrawStart Qiaobian, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![h2] });
    let sel_draw = runner.expect_prompt(Seat(0));
    match &sel_draw.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 2);
            assert_eq!(*reason, SelectTargetsReason::QiaobianDraw);
            assert_eq!(eligible_targets, &vec![Seat(1), Seat(2)]);
        }
        other => panic!("expected QiaobianDraw SelectTargets, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1), Seat(2)],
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
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
    );

    // 3. PhasePlayStart -> pass Qiaobian -> EndPlayPhase
    let p_pl = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_pl.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::PhasePlayStart,
            ..
        }
    ));
    assert_eq!(runner.state().zones.zone_of(s1_card), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(s2_card), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(deck_top), Zone::DrawPile);
    runner.act(Seat(0), Action::Pass);
    runner.act(Seat(0), Action::EndPlayPhase);

    // 4. PhaseDiscardStart -> trigger Qiaobian -> discard 1 card (h3) -> keep 3 cards at hp=2!
    let p_di = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_di.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::PhaseDiscardStart,
            ..
        }
    ));
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![h3] });

    let next_turn = runner.expect_prompt(Seat(1));
    assert!(matches!(next_turn.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.hand(Seat(0)).len(),
        3,
        "skipping Discard phase via Qiaobian lets Zhanghe keep 3 cards at 2 HP"
    );

    // Sub-case B (Negative): Play phase already skipped by Indulgence MUST NOT trigger PhasePlayStart Qiaobian!
    let mut runner_ind = ScenarioBuilder::new(21502)
        .seat_general(Seat(0), GEN_ZHANGHE)
        .seat_hp(Seat(0), 2, 4)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    runner_ind.act(Seat(0), Action::Pass); // Pass PhaseJudgeStart Qiaobian
    runner_ind.all_pass_current_window(); // Pass Nullify on Indulgence -> Spade hits -> Play skipped!
    // No other seat has hand cards -> PhaseDrawStart Qiaobian ALSO does NOT trigger (Sub-case C)!
    // Play is skipped by Indulgence -> goes directly to PhaseDiscardStart Qiaobian!
    let p_after_ind = runner_ind.expect_prompt(Seat(0));
    match &p_after_ind.kind {
        PromptKind::ChooseTriggerSkill { timing, .. } => {
            assert_eq!(
                *timing,
                Timing::PhaseDiscardStart,
                "PhaseDrawStart (no other hands) & PhasePlayStart (skipped by Indulgence) must NOT offer Qiaobian"
            );
        }
        other => panic!("expected PhaseDiscardStart Qiaobian, got {other:?}"),
    }
}

#[test]
fn t2_18_zhanghe_qiaobian_skip_play_move_equip_silver_lion_heal_and_slot_duplicate_trick_guards() {
    // Sub-case A: Move SilverLion from injured Seat(1) to empty-Armor Seat(2):
    // - Seat(3) (Armor slot occupied by RenwangShield) is REJECTED as destination!
    // - After move, AfterCardsMove triggers SilverLion healing Seat(1) from 2 -> 3 HP!
    let mut runner = ScenarioBuilder::new(21503)
        .seat_general(Seat(0), GEN_ZHANGHE)
        .seat_hp(Seat(1), 2, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(3), CardSpec::kind(CardKind::RenwangShield))
        .start_at(Seat(0), Phase::Play)
        .build();

    let h1 = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let lion = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .expect("SilverLion equipped");

    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![h1] });

    // Choose source Seat(1)
    let p_src = runner.expect_prompt(Seat(0));
    match &p_src.kind {
        PromptKind::SelectTargets {
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*reason, SelectTargetsReason::QiaobianMoveSource);
            assert!(eligible_targets.contains(&Seat(1)));
            assert!(eligible_targets.contains(&Seat(3)));
            assert!(!eligible_targets.contains(&Seat(2)));
        }
        other => panic!("expected QiaobianMoveSource, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );

    // Choose SilverLion in Seat(1)'s EquipmentZone
    let p_card = runner.expect_prompt(Seat(0));
    match &p_card.kind {
        PromptKind::ChooseZoneCard {
            target,
            allow_hand,
            allow_equip,
            reason,
            ..
        } => {
            assert_eq!(*target, Seat(1));
            assert!(!*allow_hand);
            assert!(*allow_equip);
            assert_eq!(*reason, ChooseZoneReason::QiaobianMove);
        }
        other => panic!("expected ChooseZoneCard(QiaobianMove), got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );

    // Choose destination Seat(2); verify Seat(3) (occupied Armor slot!) & Seat(1) (self) are REJECTED!
    let p_dst = runner.expect_prompt(Seat(0));
    match &p_dst.kind {
        PromptKind::SelectTargets {
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*reason, SelectTargetsReason::QiaobianMoveDest);
            assert!(eligible_targets.contains(&Seat(2)));
            assert!(!eligible_targets.contains(&Seat(1)));
            assert!(
                !eligible_targets.contains(&Seat(3)),
                "Seat(3) already wears Armor -> must NOT be eligible QiaobianMoveDest"
            );
        }
        other => panic!("expected QiaobianMoveDest, got {other:?}"),
    }
    assert!(
        validate_action(
            runner.state(),
            &p_dst,
            &Action::ConfirmTargets {
                targets: vec![Seat(3)],
            }
        )
        .is_err()
    );
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );

    // Next seat starts PlayPhase -> SilverLion is on Seat(2) AND Seat(1) healed 2 -> 3 HP!
    let p_next = runner.expect_prompt(Seat(1));
    assert!(matches!(p_next.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().zones.zone_of(lion),
        Zone::EquipmentZone(Seat(2), EquipSlot::Armor)
    );
    assert_eq!(
        runner.state().players[1].hp,
        3,
        "moving SilverLion off injured Seat(1) must trigger AfterCardsMove and heal 1 HP"
    );

    // Sub-case B: Move Indulgence Judge card -> destination Seat(2) ALREADY holding Indulgence is REJECTED!
    let mut runner_j = ScenarioBuilder::new(21504)
        .seat_general(Seat(0), GEN_ZHANGHE)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(2), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();
    let hj = find_hand_card(runner_j.state(), Seat(0), CardKind::Slash);
    let ind_id = runner_j.state().zones.judge_zone(Seat(1))[0].card_id;

    runner_j.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    runner_j.act(Seat(0), Action::ConfirmCards { cards: vec![hj] });
    runner_j.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );
    runner_j.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: 0 },
        },
    );

    let p_jdst = runner_j.expect_prompt(Seat(0));
    match &p_jdst.kind {
        PromptKind::SelectTargets {
            eligible_targets,
            reason,
            ..
        } => {
            assert_eq!(*reason, SelectTargetsReason::QiaobianMoveDest);
            assert!(
                !eligible_targets.contains(&Seat(2)),
                "Seat(2) already has Indulgence -> duplicate delayed trick must be blocked"
            );
            assert!(eligible_targets.contains(&Seat(3)));
        }
        other => panic!("expected QiaobianMoveDest for judge move, got {other:?}"),
    }
    assert!(
        validate_action(
            runner_j.state(),
            &p_jdst,
            &Action::ConfirmTargets {
                targets: vec![Seat(2)],
            }
        )
        .is_err()
    );
    runner_j.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(3)],
        },
    );

    let p_jnext = runner_j.expect_prompt(Seat(1));
    assert!(matches!(p_jnext.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_j.state().zones.zone_of(ind_id),
        Zone::JudgeZone(Seat(3))
    );
    assert_eq!(
        runner_j.state().zones.judge_zone(Seat(3))[0].virtual_as,
        CardKind::Indulgence
    );

    // Sub-case C (Negative): Only 2 seats alive and BOTH have Weapon + Indulgence -> NO movable card exists!
    let mut b = ScenarioBuilder::new(21505)
        .seat_general(Seat(0), GEN_ZHANGHE)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Blade))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Spear))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None);
    for s in 2..8 {
        b = b.seat_dead(Seat(s));
    }
    let mut runner_none = b.start_at(Seat(0), Phase::Play).build();
    let h_none = find_hand_card(runner_none.state(), Seat(0), CardKind::Slash);
    runner_none.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    runner_none.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![h_none],
        },
    );
    // No movable field card exists -> skips Play and cleanly advances to Seat(1)'s turn (no dead-end prompt!)
    let p_none = runner_none.expect_prompt(Seat(1));
    assert!(
        matches!(p_none.kind, PromptKind::RespondCard { .. }),
        "expected Seat(1)'s Judge phase Nullify after clean Qiaobian exit, got {:?}",
        p_none.kind
    );
}

#[test]
fn t2_18b_zhanghe_qiaobian_filtered_judge_zone_index_contract() {
    // Only Seat(0) (Zhanghe) and Seat(1) are alive.
    // Seat(0) already has Indulgence in its JudgeZone.
    // Seat(1)'s JudgeZone has [0: Indulgence (unmovable!), 1: SupplyShortage (movable to Seat(0)!)].
    // prompt.judge_zone MUST expose ONLY [SupplyShortage] at prompt index 0, and
    // legal_actions, validate_action, and apply_action MUST all agree on prompt index 0!
    let mut b = ScenarioBuilder::new(21506)
        .seat_general(Seat(0), GEN_ZHANGHE)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::SupplyShortage), None);
    for s in 2..8 {
        b = b.seat_dead(Seat(s));
    }
    let mut runner = b.start_at(Seat(0), Phase::Play).build();

    let ind_on_1 = runner.state().zones.judge_zone(Seat(1))[0].card_id;
    let ss_on_1 = runner.state().zones.judge_zone(Seat(1))[1].card_id;
    assert_eq!(
        runner.state().zones.judge_zone(Seat(1))[0].virtual_as,
        CardKind::Indulgence
    );
    assert_eq!(
        runner.state().zones.judge_zone(Seat(1))[1].virtual_as,
        CardKind::SupplyShortage
    );

    let h = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![h] });
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );

    let p_pick = runner.expect_prompt(Seat(0));
    match &p_pick.kind {
        PromptKind::ChooseZoneCard {
            target,
            allow_judge,
            judge_zone,
            reason,
            ..
        } => {
            assert_eq!(*target, Seat(1));
            assert!(*allow_judge);
            assert_eq!(*reason, ChooseZoneReason::QiaobianMove);
            assert_eq!(
                judge_zone.len(),
                1,
                "unmovable Indulgence must be filtered from prompt.judge_zone"
            );
            assert_eq!(judge_zone[0].card.id, ss_on_1);
            assert_eq!(judge_zone[0].virtual_as, CardKind::SupplyShortage);
        }
        other => panic!("expected QiaobianMove ChooseZoneCard, got {other:?}"),
    }

    let pick_0 = Action::PickZoneCard {
        pick: ZoneCardPick::Judge { index: 0 },
    };
    let pick_1 = Action::PickZoneCard {
        pick: ZoneCardPick::Judge { index: 1 },
    };

    let mut legals = Vec::new();
    legal_actions(runner.state(), &p_pick, &mut legals);
    assert!(
        legals.contains(&pick_0),
        "legal_actions must include prompt index 0, got {legals:?}"
    );
    assert!(
        !legals.contains(&pick_1),
        "legal_actions must NOT include out-of-prompt index 1, got {legals:?}"
    );
    assert!(
        validate_action(runner.state(), &p_pick, &pick_0).is_ok(),
        "validate_action must accept prompt index 0"
    );
    assert!(
        validate_action(runner.state(), &p_pick, &pick_1).is_err(),
        "validate_action must reject out-of-prompt index 1"
    );

    runner.act(Seat(0), pick_0);
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(0)],
        },
    );
    // Seat(0) still has 1 hand card so Phase::Discard triggers Qiaobian prompt before Seat(1)'s turn starts.
    let p_discard = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_discard.kind,
        PromptKind::ChooseTriggerSkill { .. }
    ));

    assert_eq!(
        runner.state().zones.zone_of(ss_on_1),
        Zone::JudgeZone(Seat(0)),
        "SupplyShortage must have moved to Seat(0)'s JudgeZone"
    );
    assert_eq!(
        runner.state().zones.zone_of(ind_on_1),
        Zone::JudgeZone(Seat(1)),
        "Unmovable Indulgence must remain in Seat(1)'s JudgeZone"
    );
}
