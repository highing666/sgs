//! Tier 2 Golden Scenarios for M2-4 Shu strategy 4 generals:
//! 标诸葛亮 (观星/空城), 界黄月英 (集智/奇才), 卧龙诸葛亮 (八阵/火计/看破), 庞统 (连环/涅槃).

use sgs_core::engine::legal_actions;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardId, CardKind, ChooseZoneReason, EquipSlot, GameEvent, GameState,
    GeneralId, Phase, PromptKind, RespondKind, Role, Seat, SelectCardsReason, SkillId, Suit,
    Timing, Zone, ZoneCardPick, card_def, validate_action,
};

const GEN_JIE_SIMAYI: GeneralId = GeneralId(1);
const GEN_ZHUGELIANG: GeneralId = GeneralId(13);
const GEN_JIE_HUANGYUEYING: GeneralId = GeneralId(14);
const GEN_WOLONG_ZHUGE: GeneralId = GeneralId(15);
const GEN_PANGTONG: GeneralId = GeneralId(16);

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
fn t2_shu_01_zhugeliang_guanxing_arrange_validation_and_degradation() {
    // Sub-case A: 8 alive seats -> Prepare phase Guanxing views min(8, 5) = 5 top cards.
    // Arrange a custom permutation NOT in `legal_actions`:
    //   top = [c_heart (for Indulgence pass!), c_peach, c_jink], bottom = [c_spade, c_club]
    // Verify:
    //   1. `legal_actions` produces a bounded deterministic set (<= 16) all valid under `validate_action`.
    //   2. Custom arbitrary permutation passes `validate_action` & invalid submissions fail.
    //   3. Indulgence judges `c_heart` (Heart -> Play phase NOT skipped!), Draw draws `[c_peach, c_jink]`,
    //      and `[c_spade, c_club]` land at the very bottom of DrawPile in order!
    let mut runner = ScenarioBuilder::new(24001)
        .seat_general(Seat(0), GEN_ZHUGELIANG)
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Slash, Suit::Club),
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            CardSpec::with_suit(CardKind::ExNihilo, Suit::Heart),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();

    let expected_pool: Vec<CardId> = runner.state().zones.draw_pile()[..5].to_vec();
    let c_spade = expected_pool[0];
    let c_club = expected_pool[1];
    let c_peach = expected_pool[2];
    let c_jink = expected_pool[3];
    let c_heart = expected_pool[4];

    let p_trig = runner.expect_prompt(Seat(0));
    match &p_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhasePrepareStart);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Guanxing));
        }
        other => panic!("expected Guanxing trigger prompt, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing,
        },
    );

    let p_gx = runner.expect_prompt(Seat(0));
    match &p_gx.kind {
        PromptKind::GuanxingArrange { cards } => {
            let ids: Vec<CardId> = cards.iter().map(|c| c.id).collect();
            assert_eq!(ids, expected_pool);
        }
        other => panic!("expected GuanxingArrange prompt, got {other:?}"),
    }

    // Bounded deterministic representative set in `legal_actions`
    let mut legal = Vec::new();
    legal_actions(runner.state(), &p_gx, &mut legal);
    assert!(!legal.is_empty() && legal.len() <= 16);
    for act in &legal {
        validate_action(runner.state(), &p_gx, act)
            .unwrap_or_else(|e| panic!("legal_actions Guanxing entry invalid: {act:?} -> {e:?}"));
    }

    // Reject malformed Guanxing submissions (missing card, duplicate card, foreign card)
    assert!(
        validate_action(
            runner.state(),
            &p_gx,
            &Action::SubmitGuanxing {
                top: vec![c_heart, c_peach],
                bottom: vec![c_spade, c_club],
            },
        )
        .is_err()
    );
    assert!(matches!(
        validate_action(
            runner.state(),
            &p_gx,
            &Action::SubmitGuanxing {
                top: vec![c_heart, c_heart, c_peach],
                bottom: vec![c_spade, c_club],
            },
        ),
        Err(ActionError::DuplicateCard(_))
    ));
    let foreign = runner.state().zones.draw_pile()[5];
    assert!(
        validate_action(
            runner.state(),
            &p_gx,
            &Action::SubmitGuanxing {
                top: vec![c_heart, c_peach, c_jink],
                bottom: vec![c_spade, foreign],
            },
        )
        .is_err()
    );

    // Custom permutation NOT in `legal_actions`: top = [c_heart, c_peach, c_jink], bottom = [c_spade, c_club]
    let custom = Action::SubmitGuanxing {
        top: vec![c_heart, c_peach, c_jink],
        bottom: vec![c_spade, c_club],
    };
    assert!(
        !legal.contains(&custom),
        "test intends to exercise an arbitrary permutation outside legal_actions"
    );
    validate_action(runner.state(), &p_gx, &custom)
        .expect("validate_action must accept 100% of legal Guanxing permutations");
    runner.apply(custom).expect("apply custom Guanxing");

    // Verify draw pile ordering immediately: top 3 are [c_heart, c_peach, c_jink], bottom 2 are [c_spade, c_club]
    let dp = runner.state().zones.draw_pile();
    assert_eq!(&dp[..3], &[c_heart, c_peach, c_jink]);
    assert_eq!(&dp[dp.len() - 2..], &[c_spade, c_club]);

    // Indulgence resolves in Judge phase -> pass Nullify -> judges c_heart (Heart) -> NOT skipped!
    runner.all_pass_current_window();
    // Draw phase draws c_peach and c_jink -> enters PlayPhase!
    let p_play = runner.expect_prompt(Seat(0));
    assert!(matches!(p_play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(c_heart), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(c_peach), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(c_jink), Zone::Hand(Seat(0)));

    // Sub-case B: 3 alive seats, DrawPile has 1 card, DiscardPile has 2 cards ->
    // reshuffles DiscardPile into DrawPile before viewing all 3 cards!
    let mut runner_reshuffle = ScenarioBuilder::new(24002)
        .seat_general(Seat(0), GEN_ZHUGELIANG)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .discard_pile(&[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
        ])
        .move_draw_pile_tail_to_hand(1, Seat(1))
        .start_at(Seat(0), Phase::Prepare)
        .build();

    assert_eq!(runner_reshuffle.state().zones.draw_pile().len(), 1);
    assert_eq!(runner_reshuffle.state().zones.discard_pile().len(), 2);

    runner_reshuffle.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing,
        },
    );
    let p_gx_b = runner_reshuffle.expect_prompt(Seat(0));
    match &p_gx_b.kind {
        PromptKind::GuanxingArrange { cards } => {
            assert_eq!(cards.len(), 3, "min(3 alive, 5) = 3 after reshuffle");
        }
        other => panic!("expected GuanxingArrange with 3 cards, got {other:?}"),
    }
    assert!(
        runner_reshuffle
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DeckReshuffled { card_count: 2 }))
    );

    // Sub-case C: Both DrawPile and DiscardPile empty -> skips Guanxing safely without panic!
    let mut runner_empty = ScenarioBuilder::new(24003)
        .seat_general(Seat(0), GEN_ZHUGELIANG)
        .move_draw_pile_tail_to_hand(0, Seat(1))
        .start_at(Seat(0), Phase::Prepare)
        .build();
    assert_eq!(runner_empty.state().zones.draw_pile().len(), 0);
    assert_eq!(runner_empty.state().zones.discard_pile().len(), 0);
    // Skips Guanxing, safely degrades Draw phase, reaches PlayPhase!
    let p_empty = runner_empty.expect_prompt(Seat(0));
    assert!(matches!(p_empty.kind, PromptKind::PlayPhase { .. }));
}

#[test]
fn t2_shu_02_zhugeliang_kongcheng_blocks_slash_duel_and_collateral_secondary() {
    // Sub-case A: Empty-handed Zhugeliang (Seat 1, with skills sealed to prove Locked Skill)
    // is immune to Slash, FireSlash, Duel, and Collateral secondary target (Seat 2 armed with range 2).
    // Still targetable by Dismantlement (has Armor) and SavageAssault!
    let mut runner = ScenarioBuilder::new(24010)
        .seat_general(Seat(1), GEN_ZHUGELIANG)
        .seat_skills_sealed(Seat(1))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::DoubleSwords)) // weapon range 2 -> covers Seat(1) & Seat(3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::Collateral),
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::SavageAssault),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let fire_slash = find_hand_card(runner.state(), Seat(0), CardKind::FireSlash);
    let duel = find_hand_card(runner.state(), Seat(0), CardKind::Duel);
    let collateral = find_hand_card(runner.state(), Seat(0), CardKind::Collateral);
    let dismantlement = find_hand_card(runner.state(), Seat(0), CardKind::Dismantlement);
    let savage = find_hand_card(runner.state(), Seat(0), CardKind::SavageAssault);

    let p = runner.expect_prompt(Seat(0));

    // Slash, FireSlash, Duel targeting empty-handed Zhugeliang MUST be rejected!
    for card in [slash, fire_slash, duel] {
        assert!(
            validate_action(
                runner.state(),
                &p,
                &Action::UseCard {
                    cards: vec![card],
                    targets: vec![Seat(1)],
                    as_card: None,
                    recast: false,
                    skill_id: None,
                },
            )
            .is_err(),
            "Kongcheng must block {:?} against empty-handed Zhugeliang",
            card_def(card).kind
        );
    }

    // Collateral with Seat(2) armed and empty-handed Zhugeliang Seat(1) as secondary target MUST be rejected!
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseCard {
                cards: vec![collateral],
                targets: vec![Seat(2), Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        )
        .is_err(),
        "Kongcheng must block Collateral secondary target"
    );
    // Collateral hints MUST NOT include Seat(1) as valid_slash_target!
    if let PromptKind::PlayPhase { playable_cards, .. } = &p.kind {
        let col_hint = playable_cards
            .iter()
            .find(|h| h.card_id == collateral)
            .expect("Collateral playable against Seat(2) -> Seat(3)");
        let s2_hint = col_hint
            .secondary_targets
            .iter()
            .find(|c| c.weapon_holder == Seat(2))
            .expect("Seat(2) is armed");
        assert!(!s2_hint.valid_slash_targets.contains(&Seat(1)));
        assert!(s2_hint.valid_slash_targets.contains(&Seat(3)));
    }

    // Dismantlement & SavageAssault ARE still legal against empty-handed Zhugeliang!
    validate_action(
        runner.state(),
        &p,
        &Action::UseCard {
            cards: vec![dismantlement],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    )
    .expect("Kongcheng does not block Dismantlement");
    validate_action(
        runner.state(),
        &p,
        &Action::UseCard {
            cards: vec![savage],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    )
    .expect("Kongcheng does not block SavageAssault");

    // Sub-case B: Zhugeliang WITH 1 hand card IS a valid target for Slash, Duel, and Collateral secondary!
    let mut runner_with_hand = ScenarioBuilder::new(24011)
        .seat_general(Seat(1), GEN_ZHUGELIANG)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_equip(Seat(2), CardSpec::kind(CardKind::DoubleSwords))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::Collateral),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let p_b = runner_with_hand.expect_prompt(Seat(0));
    let sl_b = find_hand_card(runner_with_hand.state(), Seat(0), CardKind::Slash);
    let du_b = find_hand_card(runner_with_hand.state(), Seat(0), CardKind::Duel);
    let co_b = find_hand_card(runner_with_hand.state(), Seat(0), CardKind::Collateral);
    for (card, targets) in [
        (sl_b, vec![Seat(1)]),
        (du_b, vec![Seat(1)]),
        (co_b, vec![Seat(2), Seat(1)]),
    ] {
        validate_action(
            runner_with_hand.state(),
            &p_b,
            &Action::UseCard {
                cards: vec![card],
                targets,
                as_card: None,
                recast: false,
                skill_id: None,
            },
        )
        .expect("Zhugeliang with hand cards must be targetable");
    }
}

#[test]
fn t2_shu_03_jie_huangyueying_jizhi_normal_trick_nullify_basic_discard_and_negatives() {
    // Sub-case A: Jie Huangyueying (HP=3) uses ExNihilo -> Jizhi draws Basic (Slash) ->
    // shows & discards Slash -> hand limit +1 (3 -> 4), so ending PlayPhase with 4 cards skips Discard!
    let mut runner = ScenarioBuilder::new(24020)
        .seat_general(Seat(0), GEN_JIE_HUANGYUEYING)
        .seat_hp(Seat(0), 3, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Slash),   // Jizhi draw (Basic)
            CardSpec::kind(CardKind::Peach),   // ExNihilo draw 1
            CardSpec::kind(CardKind::Alcohol), // ExNihilo draw 2
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ex = find_hand_card(runner.state(), Seat(0), CardKind::ExNihilo);
    let jizhi_slash = runner.state().zones.draw_pile()[0];

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ex],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    // 1. Trigger Jizhi on Timing::CardUsing
    let p_trig = runner.expect_prompt(Seat(0));
    match &p_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::CardUsing);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Jizhi));
        }
        other => panic!("expected Jizhi trigger prompt, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Jizhi,
        },
    );

    // 2. Drawn card is Basic (Slash) -> SelectCards(JizhiDiscard) with allow_pass = true
    let p_disc = runner.expect_prompt(Seat(0));
    match &p_disc.kind {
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
            assert_eq!(selectable_cards.as_slice(), &[jizhi_slash]);
            assert_eq!(*reason, SelectCardsReason::JizhiDiscard);
        }
        other => panic!("expected SelectCards(JizhiDiscard), got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![jizhi_slash],
        },
    );

    // 3. Pass Nullify -> Jizhi discard has executed and ExNihilo draws 2 -> Seat(0) now has 4 cards with HP=3, hand limit=4
    runner.all_pass_current_window();
    let p_play = runner.expect_prompt(Seat(0));
    assert!(matches!(p_play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(jizhi_slash), Zone::DiscardPile);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardShown { seat, card_id, .. } if *seat == Seat(0) && *card_id == jizhi_slash
    )));
    assert_eq!(runner.state().players[0].hand_limit_turn_delta, 1);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 4);

    // EndPlayPhase -> NO Discard prompt because hand limit is 3 + 1 = 4! Advances straight to Seat(1) PlayPhase!
    runner.act(Seat(0), Action::EndPlayPhase);
    let p_s1 = runner.expect_prompt(Seat(1));
    assert!(matches!(p_s1.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 4);
    assert_eq!(
        runner.state().players[0].hand_limit_turn_delta,
        0,
        "hand_limit_turn_delta must reset at TurnEnd"
    );

    // Sub-case B: Nullification triggers Jizhi; drawing non-Basic (Snatch) offers NO JizhiDiscard prompt!
    let mut runner_null = ScenarioBuilder::new(24021)
        .seat_general(Seat(1), GEN_JIE_HUANGYUEYING)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Snatch)]) // non-Basic
        .start_at(Seat(0), Phase::Play)
        .build();

    let ex_b = find_hand_card(runner_null.state(), Seat(0), CardKind::ExNihilo);
    let null_b = find_hand_card(runner_null.state(), Seat(1), CardKind::Nullification);
    let expected_snatch = runner_null.state().zones.draw_pile()[0];

    runner_null.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ex_b],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_null.act(Seat(0), Action::Pass); // Seat(0) passes Nullify
    runner_null.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![null_b],
            as_card: None,
            skill_id: None,
        },
    );

    // Seat(1) gets Jizhi trigger from Nullification!
    runner_null.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jizhi,
        },
    );
    // Drawn card is Snatch (Trick, NOT Basic) -> goes straight to next Nullify round (Seat 0)!
    let p_next_null = runner_null.expect_prompt(Seat(0));
    assert!(matches!(p_next_null.kind, PromptKind::RespondCard { .. }));
    assert_eq!(
        runner_null.state().zones.zone_of(expected_snatch),
        Zone::Hand(Seat(1))
    );

    // Sub-case C: Delayed trick (Indulgence) & IronChain Recast do NOT trigger Jizhi!
    let mut runner_neg = ScenarioBuilder::new(24022)
        .seat_general(Seat(0), GEN_JIE_HUANGYUEYING)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Indulgence),
                CardSpec::kind(CardKind::IronChain),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let ind = find_hand_card(runner_neg.state(), Seat(0), CardKind::Indulgence);
    let ic = find_hand_card(runner_neg.state(), Seat(0), CardKind::IronChain);

    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ind],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Straight back to PlayPhase without any Jizhi prompt!
    let p_after_ind = runner_neg.expect_prompt(Seat(0));
    assert!(matches!(p_after_ind.kind, PromptKind::PlayPhase { .. }));

    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ic],
            targets: vec![],
            as_card: None,
            recast: true,
            skill_id: None,
        },
    );
    // IronChain Recast draws 1 and returns straight to PlayPhase without Jizhi!
    let p_after_recast = runner_neg.expect_prompt(Seat(0));
    assert!(matches!(p_after_recast.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_neg.state().zones.hand(Seat(0)).len(), 1);
}

#[test]
fn t2_shu_04_jie_huangyueying_qicai_no_distance_and_equip_discard_protection() {
    // Sub-case A: Locked Qicai allows Snatch & SupplyShortage at distance 4 (even while skills sealed).
    let mut runner_dist = ScenarioBuilder::new(24030)
        .seat_general(Seat(0), GEN_JIE_HUANGYUEYING)
        .seat_skills_sealed(Seat(0))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Snatch),
                CardSpec::kind(CardKind::SupplyShortage),
            ],
        )
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let sn = find_hand_card(runner_dist.state(), Seat(0), CardKind::Snatch);
    let ss = find_hand_card(runner_dist.state(), Seat(0), CardKind::SupplyShortage);
    let p_dist = runner_dist.expect_prompt(Seat(0));
    validate_action(
        runner_dist.state(),
        &p_dist,
        &Action::UseCard {
            cards: vec![sn],
            targets: vec![Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    )
    .expect("Qicai must allow Snatch at distance 4");
    validate_action(
        runner_dist.state(),
        &p_dist,
        &Action::UseCard {
            cards: vec![ss],
            targets: vec![Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    )
    .expect("Qicai must allow SupplyShortage at distance 4");

    // Sub-case B: Dismantlement can discard Weapon but NOT Armor/Horses; once only Armor/Horses remain,
    // Dismantlement cannot target her, while Snatch (Obtain) CAN steal Armor/Horse!
    let mut runner_prot = ScenarioBuilder::new(24031)
        .seat_general(Seat(1), GEN_JIE_HUANGYUEYING)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Dayuan)) // offsets Seat(1)'s Jueying (+1) so Snatch reaches distance 1
        .seat_equip(Seat(1), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Jueying))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Snatch),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let dis1 = runner_prot.state().zones.hand(Seat(0))[0];
    let dis2 = runner_prot.state().zones.hand(Seat(0))[1];
    let sn_b = runner_prot.state().zones.hand(Seat(0))[2];
    let armor_id = runner_prot
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();

    runner_prot.act(
        Seat(0),
        Action::UseCard {
            cards: vec![dis1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_prot.all_pass_current_window(); // Nullify

    let cz = runner_prot.expect_prompt(Seat(0));
    match &cz.kind {
        PromptKind::ChooseZoneCard { equips, reason, .. } => {
            assert_eq!(*reason, ChooseZoneReason::Dismantlement);
            assert_eq!(equips.len(), 1, "only Weapon is discardable by others");
            assert_eq!(equips[0].card.kind, CardKind::ZhugeCrossbow);
        }
        other => panic!("expected ChooseZoneCard(Dismantlement), got {other:?}"),
    }
    // Reject Armor & Horse picks for Dismantlement
    for slot in [
        EquipSlot::Armor,
        EquipSlot::OffensiveHorse,
        EquipSlot::DefensiveHorse,
    ] {
        assert!(matches!(
            validate_action(
                runner_prot.state(),
                &cz,
                &Action::PickZoneCard {
                    pick: ZoneCardPick::Equip { slot },
                },
            ),
            Err(ActionError::InvalidZonePick(_))
        ));
    }
    // Pick Weapon -> succeeds!
    runner_prot.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Weapon,
            },
        },
    );

    // Now Seat(1) has ONLY Armor + Horses -> 2nd Dismantlement CANNOT target Seat(1),
    // but Snatch (Obtain) CAN target Seat(1) and steal Armor!
    let p_after = runner_prot.expect_prompt(Seat(0));
    assert!(
        validate_action(
            runner_prot.state(),
            &p_after,
            &Action::UseCard {
                cards: vec![dis2],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        )
        .is_err(),
        "Dismantlement must not target Jie Huangyueying when only Armor/Horses remain"
    );

    runner_prot.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sn_b],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_prot.all_pass_current_window(); // Nullify
    runner_prot.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Armor,
            },
        },
    );
    let _ = runner_prot.expect_prompt(Seat(0));
    assert_eq!(
        runner_prot.state().zones.zone_of(armor_id),
        Zone::Hand(Seat(0))
    );

    // Sub-case C: KylinBow & IceSword do NOT trigger against Jie Huangyueying's protected Armor/Horses!
    let mut runner_weapons = ScenarioBuilder::new(24032)
        .seat_general(Seat(1), GEN_JIE_HUANGYUEYING)
        .seat_hp(Seat(1), 3, 3)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Jueying))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::KylinBow))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_kb = find_hand_card(runner_weapons.state(), Seat(0), CardKind::Slash);
    runner_weapons.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_kb],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_weapons.act(Seat(1), Action::Pass); // Pass Jink -> takes 1 Damage, NO KylinBow prompt!
    let p_kb = runner_weapons.expect_prompt(Seat(0));
    assert!(matches!(p_kb.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_weapons.state().players[1].hp, 2);
    assert!(
        runner_weapons
            .state()
            .zones
            .equip(Seat(1), EquipSlot::OffensiveHorse)
            .is_some()
    );

    let mut runner_ice = ScenarioBuilder::new(24033)
        .seat_general(Seat(1), GEN_JIE_HUANGYUEYING)
        .seat_hp(Seat(1), 3, 3)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::VineArmor))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::IceSword))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fsl_ice = find_hand_card(runner_ice.state(), Seat(0), CardKind::FireSlash);
    runner_ice.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fsl_ice],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_ice.act(Seat(1), Action::Pass); // Pass Jink -> IceSword MUST NOT trigger -> 2 Fire damage (VineArmor +1)!
    let p_ice = runner_ice.expect_prompt(Seat(0));
    assert!(matches!(p_ice.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_ice.state().players[1].hp, 1);

    // Sub-case D: Self-discard (Axe discarding own Armor & Horse) IS allowed, and Fankui (Obtain) IS allowed!
    let mut runner_self = ScenarioBuilder::new(24034)
        .seat_general(Seat(0), GEN_JIE_HUANGYUEYING)
        .seat_general(Seat(1), GEN_JIE_SIMAYI)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Axe))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Jueying))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_self = find_hand_card(runner_self.state(), Seat(0), CardKind::Slash);
    let jk_self = find_hand_card(runner_self.state(), Seat(1), CardKind::Jink);
    let slion = runner_self
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .unwrap();
    let chitu = runner_self
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .unwrap();
    let jueying = runner_self
        .state()
        .zones
        .equip(Seat(0), EquipSlot::DefensiveHorse)
        .unwrap();

    runner_self.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_self],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_self.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jk_self],
            as_card: None,
            skill_id: None,
        },
    );
    // Jie Huangyueying triggers Axe and discards her own SilverLion + Chitu!
    runner_self.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Axe,
        },
    );
    runner_self.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![slion, chitu],
        },
    );
    // Slash hits Jie Simayi -> Simayi triggers Fankui (Obtain) and steals Jie Huangyueying's Jueying!
    runner_self.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Fankui,
        },
    );
    runner_self.act(
        Seat(1),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::DefensiveHorse,
            },
        },
    );
    let _ = runner_self.expect_prompt(Seat(0));
    assert_eq!(runner_self.state().zones.zone_of(slion), Zone::DiscardPile);
    assert_eq!(runner_self.state().zones.zone_of(chitu), Zone::DiscardPile);
    assert_eq!(
        runner_self.state().zones.zone_of(jueying),
        Zone::Hand(Seat(1))
    );
}

#[test]
fn t2_shu_04b_dismantlement_vs_qicai_target_loses_last_non_protected_card_before_resolution() {
    // Regression test: Seat(0) targets Jie Huangyueying (Qicai) with Dismantlement while she has
    // protected Armor + Horse plus a single Hand card (Nullification). She spends that Nullification
    // (passing optional Jizhi), and Seat(0) counters with Nullification so Dismantlement resolves
    // when only Qicai-protected Armor + Horse remain. Resolution must NOT emit an empty
    // ChooseZoneCard prompt and must leave her Armor + Horse intact.
    let mut runner = ScenarioBuilder::new(24035)
        .seat_general(Seat(1), GEN_JIE_HUANGYUEYING)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let dis = find_hand_card(runner.state(), Seat(0), CardKind::Dismantlement);
    let null_0 = find_hand_card(runner.state(), Seat(0), CardKind::Nullification);
    let null_1 = find_hand_card(runner.state(), Seat(1), CardKind::Nullification);
    let armor_id = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();
    let horse_id = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .unwrap();

    // Seat(0) uses Dismantlement on Seat(1) (legal because Seat(1) has 1 Hand card).
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![dis],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    // Nullify window for Dismantlement: Seat(0) passes, Seat(1) uses her last Hand card (Nullification).
    runner.act(Seat(0), Action::Pass);
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![null_1],
            as_card: None,
            skill_id: None,
        },
    );
    // Decline optional Jizhi so Seat(1)'s Hand remains empty.
    runner.act(Seat(1), Action::Pass);

    // Counter-nullify window: Seat(0) counters Seat(1)'s Nullification so Dismantlement still resolves.
    runner.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![null_0],
            as_card: None,
            skill_id: None,
        },
    );
    runner.all_pass_current_window();

    // Dismantlement resolves cleanly with zero pickable cards -> straight back to PlayPhase!
    let next = runner.expect_prompt(Seat(0));
    assert!(
        matches!(next.kind, PromptKind::PlayPhase { .. }),
        "expected PlayPhase with no empty ChooseZoneCard prompt, got {:?}",
        next.kind
    );
    assert!(runner.state().zones.hand(Seat(1)).is_empty());
    assert_eq!(
        runner.state().zones.zone_of(armor_id),
        Zone::EquipmentZone(Seat(1), EquipSlot::Armor)
    );
    assert_eq!(
        runner.state().zones.zone_of(horse_id),
        Zone::EquipmentZone(Seat(1), EquipSlot::OffensiveHorse)
    );
    runner
        .state()
        .verify_invariants()
        .expect("invariants must hold after skipped Dismantlement");
}

#[test]
fn t2_shu_05_wolong_zhuge_bazhen_virtual_eight_diagram_and_qinggang_bypass() {
    // Sub-case A: No Armor equipped (+ skills sealed to prove Locked Skill) ->
    // Slash offers EightDiagram trigger; red judge dodges without spending a hand Jink!
    let mut runner = ScenarioBuilder::new(24040)
        .seat_general(Seat(1), GEN_WOLONG_ZHUGE)
        .seat_skills_sealed(Seat(1))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)]) // Red judge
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

    let p_bz = runner.expect_prompt(Seat(1));
    match &p_bz.kind {
        PromptKind::ChooseTriggerSkill { options, .. } => {
            assert_eq!(options.len(), 1);
            assert_eq!(options[0].skill_id, SkillId::EightDiagram);
        }
        other => panic!("expected Bazhen -> EightDiagram trigger prompt, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[1].hp,
        runner.state().players[1].max_hp
    );

    // Sub-case B: QinggangSword ignores Bazhen -> goes straight to RespondCard(Jink) without EightDiagram!
    let mut runner_qg = ScenarioBuilder::new(24041)
        .seat_general(Seat(1), GEN_WOLONG_ZHUGE)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::QinggangSword))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_qg = find_hand_card(runner_qg.state(), Seat(0), CardKind::Slash);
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
    let p_qg = runner_qg.expect_prompt(Seat(1));
    assert!(
        matches!(
            p_qg.kind,
            PromptKind::RespondCard {
                respond_kind: RespondKind::Use,
                ..
            }
        ),
        "QinggangSword must bypass Bazhen virtual EightDiagram, got {:?}",
        p_qg.kind
    );

    // Sub-case C: Real Armor equipped (RenwangShield) supersedes Bazhen -> red Slash gets NO EightDiagram!
    let mut runner_armor = ScenarioBuilder::new(24042)
        .seat_general(Seat(1), GEN_WOLONG_ZHUGE)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::RenwangShield))
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Heart)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_red = find_hand_card(runner_armor.state(), Seat(0), CardKind::Slash);
    runner_armor.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sl_red],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_arm = runner_armor.expect_prompt(Seat(1));
    assert!(matches!(p_arm.kind, PromptKind::RespondCard { .. }));
}

#[test]
fn t2_shu_06_wolong_zhuge_huoji_and_kanpo_hand_only_conversions() {
    // Sub-case A: Huoji converts ONLY Red Hand cards into FireAttack (rejects Black hand & Red equip).
    let mut runner_hj = ScenarioBuilder::new(24050)
        .seat_general(Seat(0), GEN_WOLONG_ZHUGE)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Chitu, Suit::Heart)) // Red equip (must NOT be usable!)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Heart)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let red_peach = find_hand_card(runner_hj.state(), Seat(0), CardKind::Peach);
    let red_jink = find_hand_card(runner_hj.state(), Seat(0), CardKind::Jink);
    let black_slash = find_hand_card(runner_hj.state(), Seat(0), CardKind::Slash);
    let red_equip = runner_hj
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .unwrap();
    let target_heart = runner_hj.state().zones.hand(Seat(1))[0];

    let p_play = runner_hj.expect_prompt(Seat(0));
    if let PromptKind::PlayPhase { usable_skills, .. } = &p_play.kind {
        assert!(usable_skills.iter().any(|h| h.skill_id == SkillId::Huoji));
    }
    let mut legal = Vec::new();
    legal_actions(runner_hj.state(), &p_play, &mut legal);
    assert!(legal.iter().any(|a| matches!(
        a,
        Action::UseCard {
            skill_id: Some(SkillId::Huoji),
            as_card: Some(CardKind::FireAttack),
            ..
        }
    )));

    // Reject Black Hand card & Red EquipmentZone card for Huoji!
    for bad_card in [black_slash, red_equip] {
        assert!(
            validate_action(
                runner_hj.state(),
                &p_play,
                &Action::UseCard {
                    cards: vec![bad_card],
                    targets: vec![Seat(1)],
                    as_card: Some(CardKind::FireAttack),
                    recast: false,
                    skill_id: Some(SkillId::Huoji),
                },
            )
            .is_err(),
            "Huoji must reject non-red or non-hand card {bad_card:?}"
        );
    }

    // Use Red Hand Peach as FireAttack via Huoji -> deals 1 Fire Damage!
    runner_hj.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_peach],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::FireAttack),
            recast: false,
            skill_id: Some(SkillId::Huoji),
        },
    );
    runner_hj.all_pass_current_window(); // Nullify
    runner_hj.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![target_heart],
        },
    );
    runner_hj.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![red_jink],
        },
    );
    let _ = runner_hj.expect_prompt(Seat(0));
    assert_eq!(runner_hj.state().players[1].hp, 3);
    assert_eq!(
        runner_hj.state().zones.zone_of(red_peach),
        Zone::DiscardPile
    );
    assert!(runner_hj.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(0),
            skill_id: SkillId::Huoji,
            ..
        }
    )));

    // Sub-case B: Kanpo converts ONLY Black Hand cards into Nullification (NEVER Black EquipmentZone or Red Hand!).
    let mut runner_kp = ScenarioBuilder::new(24051)
        .seat_general(Seat(1), GEN_WOLONG_ZHUGE)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::EightDiagram, Suit::Spade),
        ) // Black equip -> MUST NOT be usable for Kanpo!
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let ex = find_hand_card(runner_kp.state(), Seat(0), CardKind::ExNihilo);
    let black_hand = find_hand_card(runner_kp.state(), Seat(1), CardKind::Slash);
    let red_hand = find_hand_card(runner_kp.state(), Seat(1), CardKind::Peach);
    let black_equip = runner_kp
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();

    runner_kp.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ex],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_kp.act(Seat(0), Action::Pass); // Seat(0) passes Nullify

    let p_null = runner_kp.expect_prompt(Seat(1));
    let mut kp_legal = Vec::new();
    legal_actions(runner_kp.state(), &p_null, &mut kp_legal);
    assert!(kp_legal.contains(&Action::SubmitResponse {
        cards: vec![black_hand],
        as_card: Some(CardKind::Nullification),
        skill_id: Some(SkillId::Kanpo),
    }));

    // Reject Black EquipmentZone card and Red Hand card for Kanpo!
    for bad_card in [black_equip, red_hand] {
        assert!(
            validate_action(
                runner_kp.state(),
                &p_null,
                &Action::SubmitResponse {
                    cards: vec![bad_card],
                    as_card: Some(CardKind::Nullification),
                    skill_id: Some(SkillId::Kanpo),
                },
            )
            .is_err(),
            "Kanpo must reject non-hand or non-black card {bad_card:?}"
        );
    }

    // Submit Black Hand card via Kanpo -> nullifies Seat(0)'s ExNihilo!
    runner_kp.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![black_hand],
            as_card: Some(CardKind::Nullification),
            skill_id: Some(SkillId::Kanpo),
        },
    );
    runner_kp.all_pass_current_window(); // Counter-nullify round passes
    let back_kp = runner_kp.expect_prompt(Seat(0));
    assert!(matches!(back_kp.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_kp.state().zones.hand(Seat(0)).len(),
        0,
        "ExNihilo nullified by Kanpo must draw 0 cards"
    );
    assert_eq!(
        runner_kp.state().zones.zone_of(black_hand),
        Zone::DiscardPile
    );
}

#[test]
fn t2_shu_07_pangtong_lianhuan_club_hand_use_and_recast_no_nullify() {
    // Sub-case A: Club hand card Recast via Lianhuan (un-nullifiable!), rejects Spade hand & Club equip.
    let mut runner = ScenarioBuilder::new(24060)
        .seat_general(Seat(0), GEN_PANGTONG)
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::RenwangShield, Suit::Club),
        ) // Club equip -> MUST NOT be usable!
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let club1 = runner.state().zones.hand(Seat(0))[0];
    let club2 = runner.state().zones.hand(Seat(0))[1];
    let spade_hand = runner.state().zones.hand(Seat(0))[2];
    let club_equip = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .unwrap();
    let expected_draw = runner.state().zones.draw_pile()[0];

    let p = runner.expect_prompt(Seat(0));
    if let PromptKind::PlayPhase { usable_skills, .. } = &p.kind {
        assert!(
            usable_skills
                .iter()
                .any(|h| h.skill_id == SkillId::Lianhuan)
        );
    }
    let mut legal = Vec::new();
    legal_actions(runner.state(), &p, &mut legal);
    assert!(legal.contains(&Action::UseCard {
        cards: vec![club1],
        targets: vec![],
        as_card: Some(CardKind::IronChain),
        recast: true,
        skill_id: Some(SkillId::Lianhuan),
    }));
    for act in &legal {
        validate_action(runner.state(), &p, act)
            .unwrap_or_else(|e| panic!("legal_actions Lianhuan entry invalid: {act:?} -> {e:?}"));
    }

    // Reject Spade hand card, Club equip card, Recast with targets, and 3 targets!
    for bad in [
        Action::UseCard {
            cards: vec![spade_hand],
            targets: vec![],
            as_card: Some(CardKind::IronChain),
            recast: true,
            skill_id: Some(SkillId::Lianhuan),
        },
        Action::UseCard {
            cards: vec![club_equip],
            targets: vec![],
            as_card: Some(CardKind::IronChain),
            recast: true,
            skill_id: Some(SkillId::Lianhuan),
        },
        Action::UseCard {
            cards: vec![club1],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::IronChain),
            recast: true,
            skill_id: Some(SkillId::Lianhuan),
        },
        Action::UseCard {
            cards: vec![club1],
            targets: vec![Seat(1), Seat(2), Seat(3)],
            as_card: Some(CardKind::IronChain),
            recast: false,
            skill_id: Some(SkillId::Lianhuan),
        },
        Action::UseCard {
            cards: vec![club1],
            targets: vec![Seat(1), Seat(1)],
            as_card: Some(CardKind::IronChain),
            recast: false,
            skill_id: Some(SkillId::Lianhuan),
        },
    ] {
        assert!(
            validate_action(runner.state(), &p, &bad).is_err(),
            "Lianhuan must reject {bad:?}"
        );
    }

    // 1. Recast club1 via Lianhuan -> NO Nullify prompt (returns directly to Seat 0 PlayPhase)!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![club1],
            targets: vec![],
            as_card: Some(CardKind::IronChain),
            recast: true,
            skill_id: Some(SkillId::Lianhuan),
        },
    );
    let p_after_recast = runner.expect_prompt(Seat(0));
    assert!(matches!(p_after_recast.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(club1), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.zone_of(expected_draw),
        Zone::Hand(Seat(0))
    );
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardRecast { seat: Seat(0), card_id } if *card_id == club1
    )));

    // 2. Use club2 via Lianhuan targeting [Seat(1), Seat(2)] -> chains both seats!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![club2],
            targets: vec![Seat(1), Seat(2)],
            as_card: Some(CardKind::IronChain),
            recast: false,
            skill_id: Some(SkillId::Lianhuan),
        },
    );
    runner.all_pass_current_window(); // Nullify for Seat(1) & Seat(2)
    let p_after_use = runner.expect_prompt(Seat(0));
    assert!(matches!(p_after_use.kind, PromptKind::PlayPhase { .. }));
    assert!(runner.state().players[1].chained);
    assert!(runner.state().players[2].chained);
    assert_eq!(runner.state().zones.zone_of(club2), Zone::DiscardPile);
}

#[test]
fn t2_shu_08_pangtong_niepan_full_zone_discard_reset_heal_and_limited_once() {
    // Sub-case A: Pangtong at 1 HP with Hand + Equip + Judge + Chained + Turned Over takes 2 Damage (hp=-1) ->
    // triggers Niepan BEFORE Peach rescue: discards all 3 zones, clears Chained & Turned Over,
    // draws 3, recovers to 3 HP. Entering Dying a 2nd time does NOT offer Niepan again!
    let mut runner = ScenarioBuilder::new(24070)
        .seat_general(Seat(1), GEN_PANGTONG)
        .seat_hp(Seat(1), 1, 3)
        .seat_chained(Seat(1))
        .seat_turned_over(Seat(1))
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_equip(Seat(1), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::RenwangShield))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_drunk(Seat(0))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
            ],
        )
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Alcohol),
            CardSpec::kind(CardKind::ExNihilo),
            CardSpec::kind(CardKind::Snatch),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let s0_slashes: Vec<CardId> = runner.state().zones.hand(Seat(0)).to_vec();
    let old_hand: Vec<CardId> = runner.state().zones.hand(Seat(1)).to_vec();
    let old_weapon = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Weapon)
        .unwrap();
    let old_armor = runner
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Armor)
        .unwrap();
    let old_judge = runner.state().zones.judge_zone(Seat(1))[0].card_id;
    let expected_draws: Vec<CardId> = runner.state().zones.draw_pile()[..3].to_vec();

    // 1st Drunk Red Slash -> 2 Damage -> Pangtong hp = -1 -> Dying -> Niepan BEFORE Peach!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![s0_slashes[0]],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass); // Pass Jink -> 2 Damage

    let p_np = runner.expect_prompt(Seat(1));
    match &p_np.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::Dying);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Niepan));
        }
        other => panic!("expected Niepan trigger prompt in Timing::Dying, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Niepan,
        },
    );

    // Exits Dying directly back to Seat(0) PlayPhase without any Peach prompt!
    let p_back = runner.expect_prompt(Seat(0));
    assert!(matches!(p_back.kind, PromptKind::PlayPhase { .. }));

    // Verify ALL old area cards (Hand + Equip + Judge) were discarded!
    for c in old_hand {
        assert_eq!(runner.state().zones.zone_of(c), Zone::DiscardPile);
    }
    assert_eq!(runner.state().zones.zone_of(old_weapon), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(old_armor), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(old_judge), Zone::DiscardPile);
    assert!(runner.state().zones.judge_zone(Seat(1)).is_empty());

    // Verify reset Chained & Turned Over, drew 3 cards, recovered to 3 HP!
    assert!(!runner.state().players[1].chained);
    assert!(!runner.state().players[1].turned_over);
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 3);
    for c in expected_draws {
        assert_eq!(runner.state().zones.zone_of(c), Zone::Hand(Seat(1)));
    }
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::PlayerChainedChanged {
            seat: Seat(1),
            chained: false
        }
    )));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::PlayerTurnedOverChanged {
            seat: Seat(1),
            turned_over: false
        }
    )));

    // Deal 3 more Slashes to knock Pangtong back to 0 HP -> Limited Skill Niepan MUST NOT offer a 2nd time!
    for &sl in &s0_slashes[1..4] {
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
        runner.act(Seat(1), Action::Pass); // Pass Jink
    }
    // Straight to Dying Peach RespondCard for Seat(0) (NO Niepan trigger prompt!)
    let p_dying2 = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_dying2.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));

    // Sub-case B: Lord Pangtong (max_hp=4) with 0 area cards still triggers Niepan, draws 3, recovers to 3 (not 4)!
    let mut runner_lord = ScenarioBuilder::new(24071)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_PANGTONG)
        .seat_hp(Seat(0), 1, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let sl_l = find_hand_card(runner_lord.state(), Seat(1), CardKind::Slash);
    runner_lord.act(
        Seat(1),
        Action::UseCard {
            cards: vec![sl_l],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_lord.act(Seat(0), Action::Pass);
    runner_lord.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Niepan,
        },
    );
    let _ = runner_lord.expect_prompt(Seat(1));
    assert_eq!(runner_lord.state().players[0].hp, 3);
    assert_eq!(runner_lord.state().zones.hand(Seat(0)).len(), 3);

    // Sub-case C: Sealed Pangtong CANNOT trigger Niepan (non-locked Limited Skill)!
    let mut runner_sealed = ScenarioBuilder::new(24072)
        .seat_general(Seat(1), GEN_PANGTONG)
        .seat_hp(Seat(1), 1, 3)
        .seat_skills_sealed(Seat(1))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sl_s = find_hand_card(runner_sealed.state(), Seat(0), CardKind::Slash);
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
    runner_sealed.act(Seat(1), Action::Pass);
    let p_sealed = runner_sealed.expect_prompt(Seat(0));
    assert!(matches!(
        p_sealed.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
}
