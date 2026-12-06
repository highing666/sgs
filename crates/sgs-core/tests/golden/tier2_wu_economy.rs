//! Tier 2 Golden Scenarios for M2-6 Wu economy 4 generals:
//! 界陆逊 (谦逊/连营), 标孙尚香 (结姻/枭姬), 鲁肃 (好施/缔盟), 太史慈 (天义).

use sgs_core::engine::legal_actions;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardAssignment, CardId, CardKind, EquipSlot, GameState, Gender, GeneralId,
    Phase, PromptKind, Rank, Role, Seat, SelectTargetsReason, SkillId, SpecialPileKind, Suit,
    Timing, ViewerScope, Zone, card_def, project_view, validate_action,
};

const GEN_JIE_LUXUN: GeneralId = GeneralId(22);
#[allow(dead_code)]
const GEN_SUNSHANGXIANG: GeneralId = GeneralId(23);
#[allow(dead_code)]
const GEN_LUSU: GeneralId = GeneralId(24);
#[allow(dead_code)]
const GEN_TAISHICI: GeneralId = GeneralId(25);

#[allow(dead_code)]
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
fn t2_24_jie_luxun_lianying_batch_loss_multi_target_and_partial_loss_negative() {
    // Sub-case A: Discard phase batch-losing k = 3 last hand cards triggers Lianying with
    // max_count = 3 (including self), combinatorial validate_action accepts arbitrary subsets,
    // legal_actions is deterministic and bounded, and chosen targets each draw 1 card in Seat Order.
    let mut runner = ScenarioBuilder::new(26001)
        .seat_general(Seat(0), GEN_JIE_LUXUN)
        .seat_hp(Seat(0), 3, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .draw_pile_top(&[
            CardSpec::exact(CardKind::Alcohol, Suit::Spade, Rank::THREE),
            CardSpec::exact(CardKind::ExNihilo, Suit::Heart, Rank::SEVEN),
            CardSpec::exact(CardKind::Duel, Suit::Club, Rank::ACE),
        ])
        .start_at(Seat(0), Phase::Discard)
        .build();
    // Reduce hand limit to 0 so DiscardPhase forces discarding all 3 hand cards in one batch.
    runner.state_mut().players[0].hand_limit_turn_delta = -3;

    let hand_cards = runner.state().zones.hand(Seat(0)).to_vec();
    let d0 = runner.state().zones.draw_pile()[0];
    let d1 = runner.state().zones.draw_pile()[1];
    let d2 = runner.state().zones.draw_pile()[2];

    runner.act(Seat(0), Action::ConfirmCards { cards: hand_cards });

    // 1. TriggerWindow(AfterCardsMove) offers Lianying
    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::AfterCardsMove);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Lianying));
        }
        other => panic!("expected ChooseTriggerSkill(Lianying), got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Lianying,
        },
    );

    // 2. SelectTargets allows 1..=3 alive seats (including Seat(0) himself!)
    let sel = runner.expect_prompt(Seat(0));
    match &sel.kind {
        PromptKind::SelectTargets {
            min_count,
            max_count,
            allow_pass,
            eligible_targets,
            reason,
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 3);
            assert!(*allow_pass);
            assert_eq!(*reason, SelectTargetsReason::Lianying);
            assert!(eligible_targets.contains(&Seat(0)));
            assert_eq!(eligible_targets.len(), 8);
        }
        other => panic!("expected SelectTargets(Lianying), got {other:?}"),
    }

    // Bounded legal_actions check + arbitrary subset validate_action check
    let mut actions = Vec::new();
    legal_actions(runner.state(), &sel, &mut actions);
    assert!(
        actions.len() <= 32,
        "Lianying SelectTargets legal_actions must be bounded, got {}",
        actions.len()
    );
    // Arbitrary 3-target combination not necessarily in legal_actions representative set
    let custom_pick = Action::ConfirmTargets {
        targets: vec![Seat(5), Seat(0), Seat(2)],
    };
    assert!(validate_action(runner.state(), &sel, &custom_pick).is_ok());
    // Reject 4 targets (> lost_count = 3) and duplicate targets
    assert!(matches!(
        validate_action(
            runner.state(),
            &sel,
            &Action::ConfirmTargets {
                targets: vec![Seat(0), Seat(1), Seat(2), Seat(3)],
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        validate_action(
            runner.state(),
            &sel,
            &Action::ConfirmTargets {
                targets: vec![Seat(0), Seat(0)],
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));

    // Apply custom pick [Seat(5), Seat(0), Seat(2)] -> draws resolve in Seat Order (0 -> 2 -> 5)!
    runner.apply(custom_pick).expect("valid 3-target Lianying");
    let next = runner.expect_prompt(Seat(1));
    assert!(matches!(next.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(d0), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(d1), Zone::Hand(Seat(2)));
    assert_eq!(runner.state().zones.zone_of(d2), Zone::Hand(Seat(5)));

    // Sub-case B (Negative): Losing 1 card while 1 hand card still remains must NOT trigger Lianying.
    let mut runner_neg = ScenarioBuilder::new(26002)
        .seat_general(Seat(0), GEN_JIE_LUXUN)
        .seat_hp(Seat(0), 1, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Discard)
        .build();
    let slash = find_hand_card(runner_neg.state(), Seat(0), CardKind::Slash);
    runner_neg.act(Seat(0), Action::ConfirmCards { cards: vec![slash] });
    // Hand still has Jink -> no Lianying prompt, advances directly to Seat(1) PlayPhase!
    let next_neg = runner_neg.expect_prompt(Seat(1));
    assert!(matches!(next_neg.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_neg.state().zones.hand(Seat(0)).len(), 1);
}

#[test]
fn t2_25_jie_luxun_qianxun_judge_phase_lianying_privacy_dodge_discard_and_return() {
    let mut runner = ScenarioBuilder::new(26003)
        .seat_general(Seat(0), GEN_JIE_LUXUN)
        .seat_hp(Seat(0), 2, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade), // Lianying ally 1
            CardSpec::with_suit(CardKind::Slash, Suit::Club),  // Lianying ally 2
            CardSpec::with_suit(CardKind::Slash, Suit::Spade), // Non-Heart Indulgence judge -> skips Play!
            CardSpec::kind(CardKind::Peach),                   // DrawPhase 1
            CardSpec::kind(CardKind::Peach),                   // DrawPhase 2
        ])
        .start_at(Seat(0), Phase::Judge)
        .build();

    let orig_hand = runner.state().zones.hand(Seat(0)).to_vec();
    assert_eq!(orig_hand.len(), 4);

    // Indulgence Nullify window -> all pass
    runner.all_pass_current_window();

    // BeforeTrickEffect offers Qianxun
    let qx_prompt = runner.expect_prompt(Seat(0));
    match &qx_prompt.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::BeforeTrickEffect);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Qianxun));
        }
        other => panic!("expected ChooseTriggerSkill(Qianxun), got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qianxun,
        },
    );

    // Immediately triggers Lianying while all 4 cards reside in SpecialPile(Qianxun)!
    let ly_prompt = runner.expect_prompt(Seat(0));
    match &ly_prompt.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::AfterCardsMove);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Lianying));
        }
        other => panic!("expected immediate Lianying prompt after Qianxun, got {other:?}"),
    }

    // Verify SpecialPile(Qianxun) visibility: hidden from other seats & PublicObserver, visible to owner!
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 0);
    assert_eq!(
        runner
            .state()
            .zones
            .special_pile_count(Seat(0), SpecialPileKind::Qianxun),
        4
    );
    let view_other = project_view(runner.state(), ViewerScope::Seat(Seat(1)));
    let pile_other = view_other.seats[0]
        .special_piles
        .iter()
        .find(|p| p.kind == SpecialPileKind::Qianxun)
        .expect("other seat sees Qianxun pile count");
    assert_eq!(pile_other.count, 4);
    assert!(
        pile_other.visible_cards.is_none(),
        "Qianxun pile cards MUST be hidden from other seats"
    );

    let view_pub = project_view(runner.state(), ViewerScope::PublicObserver);
    let pile_pub = view_pub.seats[0]
        .special_piles
        .iter()
        .find(|p| p.kind == SpecialPileKind::Qianxun)
        .expect("PublicObserver sees Qianxun pile count");
    assert_eq!(pile_pub.count, 4);
    assert!(
        pile_pub.visible_cards.is_none(),
        "Qianxun pile cards MUST be hidden from PublicObserver"
    );

    let view_owner = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let pile_owner = view_owner.seats[0]
        .special_piles
        .iter()
        .find(|p| p.kind == SpecialPileKind::Qianxun)
        .expect("owner sees Qianxun pile");
    assert_eq!(pile_owner.count, 4);
    assert_eq!(
        pile_owner
            .visible_cards
            .as_ref()
            .expect("owner sees own Qianxun cards")
            .len(),
        4
    );

    // Trigger Lianying and give 1 draw each to Seat(1) and Seat(2) (NOT self)
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Lianying,
        },
    );
    runner.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1), Seat(2)],
        },
    );

    // Indulgence judges Spade -> PlayPhase skipped; DrawPhase draws 2 cards (<= hp 2 -> dodges DiscardPhase!).
    // TurnEnd returns all 4 Qianxun cards to Seat(0)'s Hand -> Seat(0) ends with 6 hand cards!
    let next = runner.expect_prompt(Seat(1));
    assert!(matches!(next.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner
            .state()
            .zones
            .special_pile_count(Seat(0), SpecialPileKind::Qianxun),
        0
    );
    for &c in &orig_hand {
        assert_eq!(
            runner.state().zones.zone_of(c),
            Zone::Hand(Seat(0)),
            "Qianxun card must return to Lu Xun's Hand at TurnEnd"
        );
    }
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 6);
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 3); // 1 Lianying + 2 Seat(1) DrawPhase
    assert_eq!(runner.state().zones.hand(Seat(2)).len(), 1);
}

#[test]
fn t2_26_jie_luxun_qianxun_normal_trick_whiff_nullified_negative_and_mid_turn_death_lifo() {
    // Sub-case A: Other seat uses FireAttack & Snatch on Lu Xun -> Qianxun hides hand ->
    // passing Lianying causes FireAttack / Snatch to whiff cleanly!
    let mut runner = ScenarioBuilder::new(26004)
        .seat_general(Seat(1), GEN_JIE_LUXUN)
        .seat_hp(Seat(1), 3, 3)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::kind(CardKind::Snatch),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let fa = find_hand_card(runner.state(), Seat(0), CardKind::FireAttack);
    let luxun_orig = runner.state().zones.hand(Seat(1)).to_vec();

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fa],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.all_pass_current_window(); // Nullify passes
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Qianxun,
        },
    );
    runner.act(Seat(1), Action::Pass); // Pass Lianying -> 0 hand cards -> FireAttack whiffs!

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(
        runner
            .state()
            .zones
            .special_pile_count(Seat(1), SpecialPileKind::Qianxun),
        2
    );
    // End Seat(0)'s turn -> Qianxun cards return to Seat(1)
    runner.act(Seat(0), Action::EndPlayPhase);
    let p1 = runner.expect_prompt(Seat(1));
    assert!(matches!(p1.kind, PromptKind::PlayPhase { .. }));
    for &c in &luxun_orig {
        assert_eq!(runner.state().zones.zone_of(c), Zone::Hand(Seat(1)));
    }

    // Sub-case B: Snatch on Lu Xun with only hand cards -> Qianxun + Pass Lianying -> Snatch whiffs!
    let mut runner_snatch = ScenarioBuilder::new(26005)
        .seat_general(Seat(1), GEN_JIE_LUXUN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Snatch)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let snatch = find_hand_card(runner_snatch.state(), Seat(0), CardKind::Snatch);
    runner_snatch.act(
        Seat(0),
        Action::UseCard {
            cards: vec![snatch],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_snatch.all_pass_current_window();
    runner_snatch.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Qianxun,
        },
    );
    runner_snatch.act(Seat(1), Action::Pass); // Pass Lianying -> Snatch whiffs (no ChooseZoneCard!)
    let back_sn = runner_snatch.expect_prompt(Seat(0));
    assert!(matches!(back_sn.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_snatch.state().zones.hand(Seat(0)).len(), 0);

    // Sub-case C: Nullified trick MUST NOT offer Qianxun (no wasted hiding of hand cards)!
    let mut runner_null = ScenarioBuilder::new(26006)
        .seat_general(Seat(1), GEN_JIE_LUXUN)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireAttack)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Nullification),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let fa_n = find_hand_card(runner_null.state(), Seat(0), CardKind::FireAttack);
    let null_card = find_hand_card(runner_null.state(), Seat(1), CardKind::Nullification);
    runner_null.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fa_n],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_null.act(Seat(0), Action::Pass);
    runner_null.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![null_card],
            as_card: None,
            skill_id: None,
        },
    );
    runner_null.all_pass_current_window(); // Counter-nullify round all pass -> FireAttack nullified!
    // Must return straight to Seat(0) PlayPhase without prompting Qianxun!
    let back_n = runner_null.expect_prompt(Seat(0));
    assert!(matches!(back_n.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_null.state().zones.hand(Seat(1)).len(), 1);
    assert_eq!(
        runner_null
            .state()
            .zones
            .special_pile_count(Seat(1), SpecialPileKind::Qianxun),
        0
    );

    // Sub-case D: Self-used trick (ExNihilo) & multi-target SavageAssault (>=2 targets) do NOT offer Qianxun,
    // while sole-target IronChain from another seat DOES offer Qianxun!
    let mut runner_neg = ScenarioBuilder::new(26007)
        .seat_general(Seat(0), GEN_JIE_LUXUN)
        .seat_general(Seat(1), GEN_JIE_LUXUN)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::SavageAssault),
                CardSpec::kind(CardKind::IronChain),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let ex = find_hand_card(runner_neg.state(), Seat(0), CardKind::ExNihilo);
    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ex],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_neg.all_pass_current_window();
    // Self ExNihilo must NOT prompt Qianxun!
    let back_ex = runner_neg.expect_prompt(Seat(0));
    assert!(matches!(back_ex.kind, PromptKind::PlayPhase { .. }));

    // SavageAssault with 7 targets must NOT prompt Qianxun for Seat(1)!
    let sa = find_hand_card(runner_neg.state(), Seat(0), CardKind::SavageAssault);
    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sa],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Pass only the Nullify round for Seat(1) (note RespondCard shares label across Nullify & Slash)
    let sa_p1 = runner_neg.pass_until(|p| {
        !matches!(
            p.kind,
            PromptKind::RespondCard {
                nullify_ctx: Some(_),
                ..
            }
        )
    });
    // Goes straight to RespondCard(Slash) for Seat(1), NOT Qianxun!
    assert_eq!(sa_p1.seat, Seat(1));
    assert!(matches!(
        sa_p1.kind,
        PromptKind::RespondCard {
            nullify_ctx: None,
            ..
        }
    ));
    // Pass remaining SavageAssault prompts until Seat(0)'s PlayPhase resumes
    let _ = runner_neg.pass_until(|p| matches!(p.kind, PromptKind::PlayPhase { .. }));

    // Sole-target IronChain from Seat(0) targeting ONLY Seat(1) DOES offer Qianxun!
    let ic = find_hand_card(runner_neg.state(), Seat(0), CardKind::IronChain);
    runner_neg.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ic],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_neg.all_pass_current_window();
    let ic_qx = runner_neg.expect_prompt(Seat(1));
    assert!(matches!(
        ic_qx.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::BeforeTrickEffect,
            ..
        }
    ));
    runner_neg.act(Seat(1), Action::Pass);

    // Sub-case E: Mid-turn active seat death LIFO cleanup reliably returns Lu Xun's Qianxun cards!
    let mut runner_death = ScenarioBuilder::new(26008)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_hp(Seat(1), 1, 4)
        .seat_general(Seat(2), GEN_JIE_LUXUN)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Snatch),
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let sn_d = find_hand_card(runner_death.state(), Seat(1), CardKind::Snatch);
    let fa_d = find_hand_card(runner_death.state(), Seat(1), CardKind::FireAttack);
    let h_slash = find_hand_card(runner_death.state(), Seat(1), CardKind::Slash);
    let h_jink = find_hand_card(runner_death.state(), Seat(1), CardKind::Jink);
    let luxun_peach = find_hand_card(runner_death.state(), Seat(2), CardKind::Peach);

    // Seat(1) Snatches Lu Xun (Seat 2) -> Lu Xun triggers Qianxun (hides Peach), passes Lianying
    runner_death.act(
        Seat(1),
        Action::UseCard {
            cards: vec![sn_d],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_death.all_pass_current_window();
    runner_death.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Qianxun,
        },
    );
    runner_death.act(Seat(2), Action::Pass); // Pass Lianying
    assert_eq!(
        runner_death.state().zones.zone_of(luxun_peach),
        Zone::SpecialPile(Seat(2), SpecialPileKind::Qianxun)
    );

    // Seat(1) now kills self mid-turn via FireAttack -> LIFO unwind returns Lu Xun's Peach!
    runner_death.act(
        Seat(1),
        Action::UseCard {
            cards: vec![fa_d],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_death.all_pass_current_window();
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
    runner_death.all_pass_current_window(); // Dying rescue -> Seat(1) dies!

    let p2 = runner_death.expect_prompt(Seat(2));
    assert!(matches!(p2.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner_death.state().players[1].alive);
    assert_eq!(
        runner_death.state().zones.zone_of(luxun_peach),
        Zone::Hand(Seat(2)),
        "Mid-turn death LIFO cleanup must return Lu Xun's Qianxun card to Hand"
    );
}

#[test]
fn t2_27_sunshangxiang_jieyin_full_hp_wounded_once_per_phase_and_negatives() {
    // Sub-case A: Full-HP Sun Shangxiang (3/3) CAN activate Jieyin!
    // Also checks negative validations (full-HP male, wounded female, self, equip card, wrong count)
    // and combinatorial validate_action vs bounded legal_actions.
    let mut runner = ScenarioBuilder::new(26009)
        .seat_general(Seat(0), GEN_SUNSHANGXIANG)
        .seat_hp(Seat(0), 3, 3) // Full HP!
        .seat_gender(Seat(1), Gender::Male)
        .seat_hp(Seat(1), 2, 4) // Wounded male (valid)
        .seat_gender(Seat(2), Gender::Male)
        .seat_hp(Seat(2), 4, 4) // Full-HP male (invalid)
        .seat_gender(Seat(3), Gender::Female)
        .seat_hp(Seat(3), 1, 3) // Wounded female (invalid)
        .seat_gender(Seat(4), Gender::Male)
        .seat_hp(Seat(4), 1, 4) // Second wounded male (valid)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Duel),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let p = runner.expect_prompt(Seat(0));
    match &p.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(
                usable_skills.iter().any(|s| s.skill_id == SkillId::Jieyin),
                "Full-HP Sun Shangxiang must see Jieyin as usable"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    let hand = runner.state().zones.hand(Seat(0)).to_vec();
    let armor = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .expect("armor equipped");

    // Bounded legal_actions for Jieyin
    let mut actions = Vec::new();
    legal_actions(runner.state(), &p, &mut actions);
    let jieyin_actions = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseActiveSkill {
                    skill_id: SkillId::Jieyin,
                    ..
                }
            )
        })
        .count();
    assert!(jieyin_actions > 0 && jieyin_actions <= 16);

    // Negative validations
    // 1. Full-HP male rejected
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jieyin,
                cards: vec![hand[0], hand[1]],
                targets: vec![Seat(2)],
                option: None,
            }
        )
        .is_err()
    );
    // 2. Wounded female rejected
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jieyin,
                cards: vec![hand[0], hand[1]],
                targets: vec![Seat(3)],
                option: None,
            }
        )
        .is_err()
    );
    // 3. Self rejected
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jieyin,
                cards: vec![hand[0], hand[1]],
                targets: vec![Seat(0)],
                option: None,
            }
        )
        .is_err()
    );
    // 4. Equipment card rejected (Jieyin requires 2 Hand cards!)
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jieyin,
                cards: vec![hand[0], armor],
                targets: vec![Seat(1)],
                option: None,
            }
        )
        .is_err()
    );
    // 5. Wrong card count / duplicate rejected
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jieyin,
                cards: vec![hand[0]],
                targets: vec![Seat(1)],
                option: None,
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jieyin,
                cards: vec![hand[0], hand[0]],
                targets: vec![Seat(1)],
                option: None,
            }
        )
        .is_err()
    );

    // Arbitrary hand-card pair (hand[4], hand[5]) accepted by validate_action and applied!
    runner
        .apply(Action::UseActiveSkill {
            skill_id: SkillId::Jieyin,
            cards: vec![hand[4], hand[5]],
            targets: vec![Seat(1)],
            option: None,
        })
        .expect("full-HP Jieyin must succeed");

    let p_after = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[0].hp, 3);
    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().zones.zone_of(hand[4]), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(hand[5]), Zone::DiscardPile);
    // Once-per-phase: second Jieyin in same PlayPhase MUST be rejected & absent from usable_skills!
    match &p_after.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(!usable_skills.iter().any(|s| s.skill_id == SkillId::Jieyin));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    assert!(
        validate_action(
            runner.state(),
            &p_after,
            &Action::UseActiveSkill {
                skill_id: SkillId::Jieyin,
                cards: vec![hand[0], hand[1]],
                targets: vec![Seat(4)],
                option: None,
            }
        )
        .is_err()
    );

    // Sub-case B: Wounded Sun Shangxiang (2/3) heals BOTH self (3/3) and wounded male ally (1/4 -> 2/4).
    let mut runner_wounded = ScenarioBuilder::new(26010)
        .seat_general(Seat(0), GEN_SUNSHANGXIANG)
        .seat_hp(Seat(0), 2, 3)
        .seat_gender(Seat(1), Gender::Male)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let w_hand = runner_wounded.state().zones.hand(Seat(0)).to_vec();
    runner_wounded.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Jieyin,
            cards: w_hand,
            targets: vec![Seat(1)],
            option: None,
        },
    );
    let _ = runner_wounded.expect_prompt(Seat(0));
    assert_eq!(runner_wounded.state().players[0].hp, 3);
    assert_eq!(runner_wounded.state().players[1].hp, 2);
}

#[test]
fn t2_28_sunshangxiang_xiaoji_equip_replace_batch_loss_and_negatives() {
    // Sub-case A: Replacing an equipped weapon with a new weapon triggers Xiaoji -> draws 2 cards.
    let mut runner = ScenarioBuilder::new(26011)
        .seat_general(Seat(0), GEN_SUNSHANGXIANG)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Blade)])
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Alcohol),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();
    let old_weapon = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Weapon)
        .expect("old weapon");
    let new_weapon = find_hand_card(runner.state(), Seat(0), CardKind::Blade);
    let d0 = runner.state().zones.draw_pile()[0];
    let d1 = runner.state().zones.draw_pile()[1];

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![new_weapon],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_xj = runner.expect_prompt(Seat(0));
    match &p_xj.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::AfterCardsMove);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Xiaoji));
        }
        other => panic!("expected Xiaoji trigger on equip replace, got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Xiaoji,
        },
    );

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(old_weapon), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.equip(Seat(0), EquipSlot::Weapon),
        Some(new_weapon)
    );
    assert_eq!(runner.state().zones.zone_of(d0), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.zone_of(d1), Zone::Hand(Seat(0)));
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 2);

    // Sub-case B: Batch-discarding 2 equips at once (Axe force-hit discards Armor + OffensiveHorse)
    // triggers Xiaoji TWICE -> draws 2 + 2 = 4 cards!
    let mut runner_batch = ScenarioBuilder::new(26012)
        .seat_general(Seat(0), GEN_SUNSHANGXIANG)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Axe))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash = find_hand_card(runner_batch.state(), Seat(0), CardKind::Slash);
    let jink = find_hand_card(runner_batch.state(), Seat(1), CardKind::Jink);
    let armor = runner_batch
        .state()
        .zones
        .equip(Seat(0), EquipSlot::Armor)
        .expect("armor");
    let horse = runner_batch
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("horse");

    runner_batch.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_batch.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );
    // Axe asks to trigger -> discard BOTH Armor and OffensiveHorse in a single MoveCards batch!
    runner_batch.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Axe,
        },
    );
    runner_batch.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![armor, horse],
        },
    );
    // 1st Xiaoji trigger -> steps to 2nd Xiaoji trigger with +2 cards already drawn!
    runner_batch.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Xiaoji,
        },
    );
    let p_xj2 = runner_batch.expect_prompt(Seat(0));
    assert!(matches!(
        p_xj2.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::AfterCardsMove,
            ..
        }
    ));
    assert_eq!(runner_batch.state().zones.hand(Seat(0)).len(), 2);
    // 2nd Xiaoji trigger -> +2 more cards (total 4!)
    runner_batch.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Xiaoji,
        },
    );
    let back_b = runner_batch.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_batch.state().zones.hand(Seat(0)).len(), 4);
    assert_eq!(runner_batch.state().players[1].hp, 3); // Axe forced-hit dealt 1 damage!

    // Sub-case C (Negative): Sealed Sun Shangxiang losing an equip CANNOT trigger Xiaoji.
    let mut runner_sealed = ScenarioBuilder::new(26013)
        .seat_general(Seat(1), GEN_SUNSHANGXIANG)
        .seat_skills_sealed(Seat(1))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Dismantlement)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let dis = find_hand_card(runner_sealed.state(), Seat(0), CardKind::Dismantlement);
    runner_sealed.act(
        Seat(0),
        Action::UseCard {
            cards: vec![dis],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_sealed.all_pass_current_window();
    runner_sealed.act(
        Seat(0),
        Action::PickZoneCard {
            pick: sgs_core::ZoneCardPick::Equip {
                slot: EquipSlot::OffensiveHorse,
            },
        },
    );
    let back_s = runner_sealed.expect_prompt(Seat(0));
    assert!(matches!(back_s.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_sealed.state().zones.hand(Seat(1)).len(), 0);
}

#[test]
fn t2_29_lusu_haoshi_draw_four_tied_min_hand_distribute_and_threshold_boundary() {
    // Sub-case A: Lu Su starts DrawPhase with 3 cards, triggers Haoshi -> draws 4 -> 7 cards (> 5).
    // Tied minimum hand count among other ALIVE seats is 1: Seat(2), Seat(4), Seat(6) (Seat(7) is dead!).
    let mut runner = ScenarioBuilder::new(26014)
        .seat_general(Seat(0), GEN_LUSU)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)]) // tied min (1)
        .seat_hand(
            Seat(3),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Jink)]) // tied min (1)
        .seat_hand(
            Seat(5),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Peach)]) // tied min (1)
        .seat_dead(Seat(7)) // dead -> MUST be excluded!
        .start_at(Seat(0), Phase::Draw)
        .build();

    let trig = runner.expect_prompt(Seat(0));
    match &trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::PhaseDrawCount);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Haoshi));
        }
        other => panic!("expected ChooseTriggerSkill(Haoshi), got {other:?}"),
    }
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Haoshi,
        },
    );

    let dist = runner.expect_prompt(Seat(0));
    let hand_now = runner.state().zones.hand(Seat(0)).to_vec();
    assert_eq!(hand_now.len(), 7);
    match &dist.kind {
        PromptKind::DistributeCards {
            cards,
            eligible_targets,
            max_targets,
            min_assign,
            max_assign,
        } => {
            assert_eq!(cards.len(), 7);
            assert_eq!(*eligible_targets, vec![Seat(2), Seat(4), Seat(6)]);
            assert_eq!(*max_targets, 1);
            assert_eq!(*min_assign, 3); // floor(7 / 2)
            assert_eq!(*max_assign, 3);
        }
        other => panic!("expected DistributeCards(Haoshi), got {other:?}"),
    }

    // Bounded legal_actions
    let mut actions = Vec::new();
    legal_actions(runner.state(), &dist, &mut actions);
    assert!(!actions.is_empty() && actions.len() <= 16);

    // Negative validate_action checks:
    // 1. Splitting across 2 tied targets rejected (max_targets == 1)
    assert!(
        validate_action(
            runner.state(),
            &dist,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: hand_now[0],
                        target: Seat(2),
                    },
                    CardAssignment {
                        card_id: hand_now[1],
                        target: Seat(4),
                    },
                    CardAssignment {
                        card_id: hand_now[2],
                        target: Seat(2),
                    },
                ],
            }
        )
        .is_err()
    );
    // 2. Assigning to non-minimum seat Seat(1) rejected
    assert!(
        validate_action(
            runner.state(),
            &dist,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: hand_now[0],
                        target: Seat(1),
                    },
                    CardAssignment {
                        card_id: hand_now[1],
                        target: Seat(1),
                    },
                    CardAssignment {
                        card_id: hand_now[2],
                        target: Seat(1),
                    },
                ],
            }
        )
        .is_err()
    );
    // 3. Wrong count (2 instead of 3) rejected
    assert!(
        validate_action(
            runner.state(),
            &dist,
            &Action::SubmitDistribution {
                assignments: vec![
                    CardAssignment {
                        card_id: hand_now[0],
                        target: Seat(6),
                    },
                    CardAssignment {
                        card_id: hand_now[1],
                        target: Seat(6),
                    },
                ],
            }
        )
        .is_err()
    );

    // Custom non-prefix combination [hand_now[1], hand_now[4], hand_now[6]] -> Seat(6) (3rd tied seat!)
    let custom_dist = Action::SubmitDistribution {
        assignments: vec![
            CardAssignment {
                card_id: hand_now[1],
                target: Seat(6),
            },
            CardAssignment {
                card_id: hand_now[4],
                target: Seat(6),
            },
            CardAssignment {
                card_id: hand_now[6],
                target: Seat(6),
            },
        ],
    };
    assert!(validate_action(runner.state(), &dist, &custom_dist).is_ok());
    runner
        .apply(custom_dist)
        .expect("custom Haoshi distribution must succeed");

    let play = runner.expect_prompt(Seat(0));
    assert!(matches!(play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 4);
    assert_eq!(runner.state().zones.hand(Seat(6)).len(), 4);
    assert_eq!(
        runner.state().zones.zone_of(hand_now[1]),
        Zone::Hand(Seat(6))
    );
    assert_eq!(
        runner.state().zones.zone_of(hand_now[4]),
        Zone::Hand(Seat(6))
    );
    assert_eq!(
        runner.state().zones.zone_of(hand_now[6]),
        Zone::Hand(Seat(6))
    );

    // Sub-case B (Boundary): 1 hand card + Haoshi (+4) = 5 hand cards (NOT > 5) -> NO DistributeCards!
    let mut runner_5 = ScenarioBuilder::new(26015)
        .seat_general(Seat(0), GEN_LUSU)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Draw)
        .build();
    runner_5.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Haoshi,
        },
    );
    let play_5 = runner_5.expect_prompt(Seat(0));
    assert!(matches!(play_5.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_5.state().zones.hand(Seat(0)).len(), 5);

    // Sub-case C (Pass): Passing Haoshi draws normal 2 cards.
    let mut runner_pass = ScenarioBuilder::new(26016)
        .seat_general(Seat(0), GEN_LUSU)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Draw)
        .build();
    runner_pass.act(Seat(0), Action::Pass);
    let play_p = runner_pass.expect_prompt(Seat(0));
    assert!(matches!(play_p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_pass.state().zones.hand(Seat(0)).len(), 3);
}

#[test]
fn t2_30_lusu_dimeng_diff_equip_discard_zero_diff_lianying_and_negatives() {
    // Sub-case A: Hand diff == 0 with 0 discards (Lu Su has 0 cards!) swaps Lu Xun (2 cards) and
    // Seat(2) (2 cards) in a single bidirectional atomic move AND triggers Lu Xun's Lianying (max 2)!
    let mut runner_zero = ScenarioBuilder::new(26017)
        .seat_general(Seat(0), GEN_LUSU)
        .seat_general(Seat(1), GEN_JIE_LUXUN)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let s1_orig = runner_zero.state().zones.hand(Seat(1)).to_vec();
    let s2_orig = runner_zero.state().zones.hand(Seat(2)).to_vec();

    let p0 = runner_zero.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(usable_skills.iter().any(|s| s.skill_id == SkillId::Dimeng));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    runner_zero.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Dimeng,
            cards: vec![],
            targets: vec![Seat(1), Seat(2)],
            option: None,
        },
    );

    // Lu Xun immediately gets ChooseTriggerSkill(Lianying) despite receiving Seat(2)'s 2 cards!
    let ly_trig = runner_zero.expect_prompt(Seat(1));
    match &ly_trig.kind {
        PromptKind::ChooseTriggerSkill { timing, options } => {
            assert_eq!(*timing, Timing::AfterCardsMove);
            assert!(options.iter().any(|o| o.skill_id == SkillId::Lianying));
        }
        other => panic!("expected Lianying trigger on diff=0 Dimeng swap, got {other:?}"),
    }
    runner_zero.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Lianying,
        },
    );
    let ly_sel = runner_zero.expect_prompt(Seat(1));
    match &ly_sel.kind {
        PromptKind::SelectTargets { max_count, .. } => {
            assert_eq!(*max_count, 2);
        }
        other => panic!("expected SelectTargets(Lianying), got {other:?}"),
    }
    runner_zero.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(1), Seat(0)],
        },
    );

    let p0_after = runner_zero.expect_prompt(Seat(0));
    assert!(matches!(p0_after.kind, PromptKind::PlayPhase { .. }));
    // Exact cards swapped + Lianying draws
    for &c in &s1_orig {
        assert_eq!(runner_zero.state().zones.zone_of(c), Zone::Hand(Seat(2)));
    }
    for &c in &s2_orig {
        assert_eq!(runner_zero.state().zones.zone_of(c), Zone::Hand(Seat(1)));
    }
    assert_eq!(runner_zero.state().zones.hand(Seat(1)).len(), 3); // 2 swapped + 1 Lianying
    assert_eq!(runner_zero.state().zones.hand(Seat(2)).len(), 2);
    assert_eq!(runner_zero.state().zones.hand(Seat(0)).len(), 1); // 1 Lianying
    // Once per phase: Dimeng no longer usable
    match &p0_after.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(!usable_skills.iter().any(|s| s.skill_id == SkillId::Dimeng));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    // Sub-case B: diff > 0 with mixed Hand + EquipmentZone discards, combinatorial validate_action,
    // bounded legal_actions, and negative validations (two 0-hand seats, self, dead, wrong count).
    let mut runner = ScenarioBuilder::new(26018)
        .seat_general(Seat(0), GEN_LUSU)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Blade))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Alcohol)])
        .seat_dead(Seat(7))
        .start_at(Seat(0), Phase::Play)
        .build();

    let p = runner.expect_prompt(Seat(0));
    let hand0 = runner.state().zones.hand(Seat(0)).to_vec();
    let horse0 = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("horse equipped");
    let s1_cards = runner.state().zones.hand(Seat(1)).to_vec();
    let s2_cards = runner.state().zones.hand(Seat(2)).to_vec();

    // Bounded legal_actions for Dimeng
    let mut actions = Vec::new();
    legal_actions(runner.state(), &p, &mut actions);
    let dimeng_count = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseActiveSkill {
                    skill_id: SkillId::Dimeng,
                    ..
                }
            )
        })
        .count();
    assert!(dimeng_count > 0 && dimeng_count <= 16);

    // Negative validations:
    // 1. Two 0-hand seats (Seat(3) & Seat(4)) rejected!
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards: vec![],
                targets: vec![Seat(3), Seat(4)],
                option: None,
            }
        )
        .is_err()
    );
    // 2. Wrong discard count (1 instead of diff=2) rejected!
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards: vec![hand0[0]],
                targets: vec![Seat(1), Seat(2)],
                option: None,
            }
        )
        .is_err()
    );
    // 3. Targeting self or dead seat rejected!
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards: vec![],
                targets: vec![Seat(0), Seat(1)],
                option: None,
            }
        )
        .is_err()
    );
    assert!(
        validate_action(
            runner.state(),
            &p,
            &Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards: vec![hand0[0]],
                targets: vec![Seat(2), Seat(7)],
                option: None,
            }
        )
        .is_err()
    );

    // Combinatorial custom submission: reversed target order [Seat(2), Seat(1)] + mixed Hand & Equip discard!
    let custom_dimeng = Action::UseActiveSkill {
        skill_id: SkillId::Dimeng,
        cards: vec![hand0[2], horse0],
        targets: vec![Seat(2), Seat(1)],
        option: None,
    };
    assert!(validate_action(runner.state(), &p, &custom_dimeng).is_ok());
    runner
        .apply(custom_dimeng)
        .expect("mixed Hand+Equip Dimeng must succeed");

    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().zones.zone_of(hand0[2]), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(horse0), Zone::DiscardPile);
    for &c in &s1_cards {
        assert_eq!(runner.state().zones.zone_of(c), Zone::Hand(Seat(2)));
    }
    for &c in &s2_cards {
        assert_eq!(runner.state().zones.zone_of(c), Zone::Hand(Seat(1)));
    }
    assert_eq!(runner.state().zones.hand(Seat(1)).len(), 1);
    assert_eq!(runner.state().zones.hand(Seat(2)).len(), 3);
}

#[test]
fn t2_30b_lusu_dimeng_over_32_cards_atomic_swap_preserves_lianying() {
    // Sub-case A: 34 vs 34 swap (68 combined cards, diff = 0, Seat(1) = Jie Luxun).
    // Swap MUST execute in ONE atomic MoveBatch so:
    // 1. Before AfterCardsMove (Lianying prompt), ALL 68 cards have already swapped;
    // 2. Lianying observes all 34 lost cards (max_count == 8 alive seats, NOT chunk-tail 2!).
    {
        let s1_specs: Vec<CardSpec> = sgs_core::DECK_CARDS[0..34]
            .iter()
            .map(|c| CardSpec::exact(c.kind, c.suit, c.rank))
            .collect();
        let s2_specs: Vec<CardSpec> = sgs_core::DECK_CARDS[34..68]
            .iter()
            .map(|c| CardSpec::exact(c.kind, c.suit, c.rank))
            .collect();
        let mut runner = ScenarioBuilder::new(26031)
            .seat_general(Seat(0), GEN_LUSU)
            .seat_general(Seat(1), GEN_JIE_LUXUN)
            .seat_hand(Seat(1), &s1_specs)
            .seat_hand(Seat(2), &s2_specs)
            .start_at(Seat(0), Phase::Play)
            .build();

        let s1_before: Vec<CardId> = runner.state().zones.hand(Seat(1)).to_vec();
        let s2_before: Vec<CardId> = runner.state().zones.hand(Seat(2)).to_vec();
        assert_eq!(s1_before.len(), 34);
        assert_eq!(s2_before.len(), 34);

        runner.act(
            Seat(0),
            Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards: vec![],
                targets: vec![Seat(1), Seat(2)],
                option: None,
            },
        );
        // Lianying triggers on Seat(1) AFTER the entire 68-card swap completes atomically!
        let p_ly_trig = runner.expect_prompt(Seat(1));
        assert!(matches!(
            p_ly_trig.kind,
            PromptKind::ChooseTriggerSkill { ref options, .. }
            if options.iter().any(|o| o.skill_id == SkillId::Lianying)
        ));
        assert_eq!(
            runner.state().zones.hand(Seat(1)).len(),
            34,
            "All 34 of Seat(2)'s cards must already be in Seat(1)'s hand before AfterCardsMove fires"
        );
        assert_eq!(
            runner.state().zones.hand(Seat(2)).len(),
            34,
            "All 34 of Seat(1)'s cards must already be in Seat(2)'s hand before AfterCardsMove fires"
        );
        for &c in &s1_before {
            assert_eq!(runner.state().zones.zone_of(c), Zone::Hand(Seat(2)));
        }
        for &c in &s2_before {
            assert_eq!(runner.state().zones.zone_of(c), Zone::Hand(Seat(1)));
        }
        runner.act(
            Seat(1),
            Action::TriggerSkill {
                skill_id: SkillId::Lianying,
            },
        );
        let p_ly_targets = runner.expect_prompt(Seat(1));
        match &p_ly_targets.kind {
            PromptKind::SelectTargets {
                max_count, reason, ..
            } => {
                assert_eq!(*reason, SelectTargetsReason::Lianying);
                assert_eq!(
                    *max_count, 8,
                    "Atomic 68-card Dimeng swap must preserve full lianying_lost_hand_count (34 -> capped at 8), not chunk tail 2"
                );
            }
            other => panic!("expected Lianying SelectTargets, got {other:?}"),
        }
        runner.act(Seat(1), Action::Pass);
        let back = runner.expect_prompt(Seat(0));
        assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    }

    // Sub-case B: 34 vs 0 swap (Seat(1) = Jie Luxun loses all 34 cards to Seat(2) in one atomic batch).
    // Lianying MUST observe all 34 lost cards (max_count == 8 alive seats, NOT chunk-tail 2!).
    {
        let s0_specs: Vec<CardSpec> = sgs_core::DECK_CARDS[0..34]
            .iter()
            .map(|c| CardSpec::exact(c.kind, c.suit, c.rank))
            .collect();
        let s1_specs: Vec<CardSpec> = sgs_core::DECK_CARDS[34..68]
            .iter()
            .map(|c| CardSpec::exact(c.kind, c.suit, c.rank))
            .collect();
        let mut runner = ScenarioBuilder::new(26032)
            .seat_general(Seat(0), GEN_LUSU)
            .seat_general(Seat(1), GEN_JIE_LUXUN)
            .seat_hand(Seat(0), &s0_specs)
            .seat_hand(Seat(1), &s1_specs)
            .start_at(Seat(0), Phase::Play)
            .build();

        let discard_cards: Vec<CardId> = runner.state().zones.hand(Seat(0)).to_vec();
        let s1_before: Vec<CardId> = runner.state().zones.hand(Seat(1)).to_vec();
        assert_eq!(discard_cards.len(), 34);
        assert_eq!(s1_before.len(), 34);

        runner.act(
            Seat(0),
            Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards: discard_cards,
                targets: vec![Seat(1), Seat(2)],
                option: None,
            },
        );
        let p_ly_trig = runner.expect_prompt(Seat(1));
        assert!(matches!(
            p_ly_trig.kind,
            PromptKind::ChooseTriggerSkill { ref options, .. }
            if options.iter().any(|o| o.skill_id == SkillId::Lianying)
        ));
        runner.act(
            Seat(1),
            Action::TriggerSkill {
                skill_id: SkillId::Lianying,
            },
        );
        let p_ly_targets = runner.expect_prompt(Seat(1));
        match &p_ly_targets.kind {
            PromptKind::SelectTargets {
                max_count, reason, ..
            } => {
                assert_eq!(*reason, SelectTargetsReason::Lianying);
                assert_eq!(
                    *max_count, 8,
                    "Atomic 34-card loss must preserve full lianying_lost_hand_count (capped at 8 alive seats), not chunk tail 2"
                );
            }
            other => panic!("expected Lianying SelectTargets, got {other:?}"),
        }
        runner.act(Seat(1), Action::Pass);
        let back = runner.expect_prompt(Seat(0));
        assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
        assert_eq!(runner.state().zones.hand(Seat(1)).len(), 0);
        assert_eq!(runner.state().zones.hand(Seat(2)).len(), 34);
    }
}

#[test]
fn t2_31_taishici_tianyi_win_unlimited_distance_extra_slash_double_target_and_halberd_stack() {
    // Sub-case A: Unarmed Taishi Ci wins Tianyi Pindian (KING > FIVE) ->
    // +1 Slash quota (2 total), unlimited distance (hits Seat(4) with DefensiveHorse at dist 5!),
    // and +1 extra target per Slash (2 targets each!).
    let mut runner = ScenarioBuilder::new(26019)
        .seat_general(Seat(0), GEN_TAISHICI)
        .seat_hp(Seat(3), 4, 4)
        .seat_hp(Seat(4), 4, 4)
        .seat_hp(Seat(5), 4, 4)
        .seat_hp(Seat(6), 4, 4)
        .seat_equip(Seat(4), CardSpec::kind(CardKind::Jueying)) // +1 DefensiveHorse -> dist 5!
        .seat_hand(
            Seat(0),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank::KING),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::THREE)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let p0 = runner.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(usable_skills.iter().any(|s| s.skill_id == SkillId::Tianyi));
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    let pindian_king = find_hand_card(runner.state(), Seat(0), CardKind::Jink);
    let pindian_five = find_hand_card(runner.state(), Seat(1), CardKind::Peach);

    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Tianyi,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    // Pindian: Taishi Ci picks KING, Seat(1) picks FIVE -> Taishi Ci wins!
    runner.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![pindian_king],
        },
    );
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![pindian_five],
        },
    );

    let p_won = runner.expect_prompt(Seat(0));
    // Tianyi is once-per-phase, no longer usable
    match &p_won.kind {
        PromptKind::PlayPhase { usable_skills, .. } => {
            assert!(!usable_skills.iter().any(|s| s.skill_id == SkillId::Tianyi));
        }
        other => panic!("expected PlayPhase after Tianyi, got {other:?}"),
    }

    // 1st Slash: 2 targets at distance 5 (Seat 4 with Jueying) & distance 3 (Seat 5)!
    let slash1 = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    runner
        .apply(Action::UseCard {
            cards: vec![slash1],
            targets: vec![Seat(4), Seat(5)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("1st Tianyi-boosted double-target unlimited-distance Slash must succeed");
    runner.act(Seat(4), Action::Pass); // 1 damage
    runner.act(Seat(5), Action::Pass); // 1 damage
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[4].hp, 3);
    assert_eq!(runner.state().players[5].hp, 3);

    // 2nd Slash (+1 quota!): 2 targets (Seat 3 & Seat 6)!
    let slash2 = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    runner
        .apply(Action::UseCard {
            cards: vec![slash2],
            targets: vec![Seat(3), Seat(6)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("2nd Tianyi-boosted Slash must succeed");
    runner.act(Seat(3), Action::Pass);
    runner.act(Seat(6), Action::Pass);

    // 3rd Slash MUST be rejected (quota 2 exhausted)!
    let p_exhaust = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[3].hp, 3);
    assert_eq!(runner.state().players[6].hp, 3);
    let slash3 = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    assert!(
        validate_action(
            runner.state(),
            &p_exhaust,
            &Action::UseCard {
                cards: vec![slash3],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            }
        )
        .is_err()
    );
    // End turn -> TurnEnd clears Tianyi state cleanly!
    runner.act(Seat(0), Action::EndPlayPhase);
    let next_turn = runner.expect_prompt(Seat(1));
    assert!(matches!(next_turn.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner.state().players[0].tianyi_state,
        sgs_core::TianyiState::None
    );

    // Sub-case B: Tianyi win stacks with Halberd (3 + 1 = 4 targets on last hand card Slash!)
    let mut runner_halberd = ScenarioBuilder::new(26020)
        .seat_general(Seat(0), GEN_TAISHICI)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_hp(Seat(4), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Halberd))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank::KING),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::THREE)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let hk = find_hand_card(runner_halberd.state(), Seat(0), CardKind::Jink);
    let h3 = find_hand_card(runner_halberd.state(), Seat(1), CardKind::Peach);
    runner_halberd.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Tianyi,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_halberd.act(Seat(0), Action::ConfirmCards { cards: vec![hk] });
    runner_halberd.act(Seat(1), Action::ConfirmCards { cards: vec![h3] });

    let p_h = runner_halberd.expect_prompt(Seat(0));
    let last_slash = find_hand_card(runner_halberd.state(), Seat(0), CardKind::Slash);
    match &p_h.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            let hint = playable_cards
                .iter()
                .find(|h| h.card_id == last_slash)
                .expect("last Slash playable");
            assert_eq!(
                hint.max_targets, 4,
                "Halberd (3) + Tianyi win (+1) must allow 4 targets"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    runner_halberd
        .apply(Action::UseCard {
            cards: vec![last_slash],
            targets: vec![Seat(1), Seat(2), Seat(3), Seat(4)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("4-target Halberd + Tianyi Slash must succeed");
    runner_halberd.act(Seat(1), Action::Pass);
    runner_halberd.act(Seat(2), Action::Pass);
    runner_halberd.act(Seat(3), Action::Pass);
    runner_halberd.act(Seat(4), Action::Pass);
    let _ = runner_halberd.expect_prompt(Seat(0));
    assert_eq!(runner_halberd.state().players[1].hp, 3);
    assert_eq!(runner_halberd.state().players[2].hp, 3);
    assert_eq!(runner_halberd.state().players[3].hp, 3);
    assert_eq!(runner_halberd.state().players[4].hp, 3);
    assert!(
        runner_halberd.events().iter().any(|e| matches!(
            e,
            sgs_core::GameEvent::SkillTriggered {
                seat: Seat(0),
                skill_id: SkillId::Halberd,
                ..
            }
        )),
        "4-target Slash using last hand card with Halberd + Tianyi must emit SkillTriggered(Halberd)"
    );
}

#[test]
fn t2_31b_taishici_tianyi_halberd_not_emitted_when_not_last_hand_card() {
    // Taishici (Seat 0) equipped with Halberd wins Tianyi while still holding 2 hand cards
    // (Slash + Peach), then uses a 2-target Slash via Tianyi's +1 target.
    // Halberd is NOT active (not last hand card), so SkillTriggered(Halberd) MUST NOT be emitted!
    let mut runner = ScenarioBuilder::new(26029)
        .seat_general(Seat(0), GEN_TAISHICI)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Halberd))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank::KING),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::THREE)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let hk = find_hand_card(runner.state(), Seat(0), CardKind::Jink);
    let h3 = find_hand_card(runner.state(), Seat(1), CardKind::Peach);
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Tianyi,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![hk] });
    runner.act(Seat(1), Action::ConfirmCards { cards: vec![h3] });

    let p_play = runner.expect_prompt(Seat(0));
    let slash = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    assert_eq!(
        runner.state().zones.hand(Seat(0)).len(),
        2,
        "Taishici still holds 2 hand cards (Slash + Peach), so Halberd is inactive"
    );
    match &p_play.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            let hint = playable_cards
                .iter()
                .find(|h| h.card_id == slash)
                .expect("Slash playable");
            assert_eq!(hint.max_targets, 2, "Only Tianyi (+1) applies, not Halberd");
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1), Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass);
    runner.act(Seat(2), Action::Pass);
    let _ = runner.expect_prompt(Seat(0));

    assert_eq!(runner.state().players[1].hp, 3);
    assert_eq!(runner.state().players[2].hp, 3);
    assert!(
        !runner.events().iter().any(|e| matches!(
            e,
            sgs_core::GameEvent::SkillTriggered {
                skill_id: SkillId::Halberd,
                ..
            }
        )),
        "SkillTriggered(Halberd) MUST NOT be emitted when Taishici has >1 hand cards and only uses Tianyi's +1 target"
    );
}

#[test]
fn t2_32_taishici_tianyi_lose_and_tie_ban_use_slash_still_respond_duel_and_negatives() {
    // Sub-case A: Lose Pindian (TWO < KING) -> Slash Use banned EVEN WITH ZhugeCrossbow,
    // yet Taishi Ci CAN still Respond (打出) Slash inside Duel!
    let mut runner = ScenarioBuilder::new(26021)
        .seat_general(Seat(0), GEN_TAISHICI)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank::TWO),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Duel),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank::KING),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let p0 = runner.expect_prompt(Seat(0));
    // Negative validations before activating:
    // 1. 0-hand target Seat(2) rejected
    assert!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Tianyi,
                cards: vec![],
                targets: vec![Seat(2)],
                option: None,
            }
        )
        .is_err()
    );
    // 2. Self target rejected
    assert!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Tianyi,
                cards: vec![],
                targets: vec![Seat(0)],
                option: None,
            }
        )
        .is_err()
    );
    // 3. Non-empty cards rejected (Pindian card is chosen secretly in PindianFrame)
    let jink2 = find_hand_card(runner.state(), Seat(0), CardKind::Jink);
    assert!(
        validate_action(
            runner.state(),
            &p0,
            &Action::UseActiveSkill {
                skill_id: SkillId::Tianyi,
                cards: vec![jink2],
                targets: vec![Seat(1)],
                option: None,
            }
        )
        .is_err()
    );

    let king1 = find_hand_card(runner.state(), Seat(1), CardKind::Jink);
    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Tianyi,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner.act(Seat(0), Action::ConfirmCards { cards: vec![jink2] });
    runner.act(Seat(1), Action::ConfirmCards { cards: vec![king1] });

    // Lost Tianyi -> Slash MUST NOT be playable even with ZhugeCrossbow!
    let p_lost = runner.expect_prompt(Seat(0));
    let slash0 = find_hand_card(runner.state(), Seat(0), CardKind::Slash);
    let duel0 = find_hand_card(runner.state(), Seat(0), CardKind::Duel);
    let slash1 = find_hand_card(runner.state(), Seat(1), CardKind::Slash);
    match &p_lost.kind {
        PromptKind::PlayPhase { playable_cards, .. } => {
            assert!(
                !playable_cards.iter().any(|h| h.card_id == slash0),
                "Slash Use must be banned after losing Tianyi even with ZhugeCrossbow"
            );
        }
        other => panic!("expected PlayPhase, got {other:?}"),
    }
    assert!(
        validate_action(
            runner.state(),
            &p_lost,
            &Action::UseCard {
                cards: vec![slash0],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            }
        )
        .is_err()
    );

    // Use Duel on Seat(1) -> Seat(1) responds Slash -> Taishi Ci CAN Respond (打出) Slash!
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel0],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Pass Nullify window
    let duel_s1 = runner.pass_until(|p| {
        !matches!(
            p.kind,
            PromptKind::RespondCard {
                nullify_ctx: Some(_),
                ..
            }
        )
    });
    assert_eq!(duel_s1.seat, Seat(1));
    runner
        .apply(Action::SubmitResponse {
            cards: vec![slash1],
            as_card: None,
            skill_id: None,
        })
        .expect("Seat(1) responds Slash to Duel");

    let duel_s0 = runner.expect_prompt(Seat(0));
    assert!(matches!(
        duel_s0.kind,
        PromptKind::RespondCard {
            respond_kind: sgs_core::RespondKind::Respond,
            ..
        }
    ));
    runner
        .apply(Action::SubmitResponse {
            cards: vec![slash0],
            as_card: None,
            skill_id: None,
        })
        .expect(
            "Taishi Ci must still be able to Respond (打出) Slash in Duel after losing Tianyi!",
        );
    runner.act(Seat(1), Action::Pass); // Seat(1) has no more Slash -> takes 1 Duel damage!
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, 3);

    // Sub-case B: Tie Pindian (SEVEN == SEVEN) counts as loss -> Slash Use banned!
    let mut runner_tie = ScenarioBuilder::new(26022)
        .seat_general(Seat(0), GEN_TAISHICI)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Peach, Suit::Heart, Rank::SEVEN)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let s0_7 = runner_tie.state().zones.hand(Seat(0))[0];
    let s0_other = runner_tie.state().zones.hand(Seat(0))[1];
    let s1_7 = runner_tie.state().zones.hand(Seat(1))[0];
    runner_tie.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Tianyi,
            cards: vec![],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    runner_tie.act(Seat(0), Action::ConfirmCards { cards: vec![s0_7] });
    runner_tie.act(Seat(1), Action::ConfirmCards { cards: vec![s1_7] });

    let p_tie = runner_tie.expect_prompt(Seat(0));
    assert!(
        validate_action(
            runner_tie.state(),
            &p_tie,
            &Action::UseCard {
                cards: vec![s0_other],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            }
        )
        .is_err(),
        "Pindian tie must count as loss and ban Using Slash this turn"
    );
}
