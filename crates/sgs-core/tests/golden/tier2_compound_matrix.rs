//! Tier 2 High-Risk OL Cross-General Compound Matrix (#39 / M2-8).
//!
//! Locks the 6+ cross-faction high-risk OL compound interactions through the public
//! `ScenarioBuilder` / `ScenarioRunner` seam (every step implicitly verifies 160-card
//! conservation, stack invariants, and 8-seat + PublicObserver zero-leakage):
//! 1. 【鬼才】+【鬼道】+【天妒】+【颂威】 same-window retrial & payoff chain
//! 2. 界曹操【奸雄】 recovering 【丈八蛇矛】/【武圣】 converted cards vs 【仁德】 pure virtual cards
//! 3. 【铁索连环】+【白银狮子】+【藤甲】+ multi-masochist generals (【遗计】/【反馈】/【奸雄】/【放逐】)
//! 4. 界黄盖【苦肉】 causing `Dying` -> rescued first -> 【诈降】 (and unrescued death skips 【诈降】)
//! 5. 界陆逊【谦逊】 mid-turn active-seat death LIFO cascade returning `Qianxun` cards safely
//! 6. 贾诩【完杀】 vs 标华佗【急救】 & 庞统【涅槃】
//! 7. 标诸葛亮【空城】 4-way target immunity vs 【流离】/【界离间】/【利驭】/【乱武】

use sgs_core::engine::legal_actions;
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardAssignment, CardId, CardKind, ChooseOptionReason, ChooseZoneReason,
    DamageElement, EquipSlot, GENERAL_COUNT, GameEvent, GameState, Gender, GeneralId, Phase,
    PromptKind, RespondKind, Role, Seat, SelectCardsReason, SelectTargetsReason, SkillId,
    SpecialPileKind, Suit, Timing, Zone, ZoneCardPick, card_def, general_def, validate_action,
};

const GEN_JIE_CAOCAO: GeneralId = GeneralId(0);
const GEN_JIE_SIMAYI: GeneralId = GeneralId(1);
const GEN_JIE_GUOJIA: GeneralId = GeneralId(2);
const GEN_CAOPI: GeneralId = GeneralId(6);
const GEN_JIE_LIUBEI: GeneralId = GeneralId(8);
const GEN_JIE_GUANYU: GeneralId = GeneralId(9);
const GEN_JIE_ZHAOYUN: GeneralId = GeneralId(11);
const GEN_ZHUGELIANG: GeneralId = GeneralId(13);
const GEN_WOLONG_ZHUGE: GeneralId = GeneralId(15);
const GEN_PANGTONG: GeneralId = GeneralId(16);
const GEN_JIE_GANNING: GeneralId = GeneralId(18);
const GEN_JIE_HUANGGAI: GeneralId = GeneralId(19);
const GEN_JIE_DAQIAO: GeneralId = GeneralId(21);
const GEN_JIE_LUXUN: GeneralId = GeneralId(22);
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

fn find_hand_card_suit(state: &GameState, seat: Seat, kind: CardKind, suit: Suit) -> CardId {
    state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == kind && card_def(c).suit == suit)
        .unwrap_or_else(|| panic!("expected ({kind:?}, {suit:?}) in {seat:?}'s hand"))
}

// =============================================================================
// 1. 【鬼才】+【鬼道】+【天妒】+【颂威】 same-window retrial & payoff chain
// =============================================================================

#[test]
fn t2_compound_01_guicai_guidao_tiandu_songwei_same_window_retrial_and_payoff_chain() {
    // Part A: Seat(0) is Lord 曹丕 (Songwei), Seat(1) is 界郭嘉 (Wei, Tiandu) judging Indulgence,
    // Seat(2) is 界司马懿 (Guicai), Seat(3) is 张角 (Guidao).
    // Active turn Seat(1) -> Seat Order in JudgeRetrial: Seat(2) Guicai FIRST (replaces original
    // Club card with Heart card -> original to DiscardPile), then Seat(3) Guidao SECOND (replaces
    // Simayi's Heart card with Black Spade Equipment card -> obtains Simayi's Heart card to hand!).
    // Single-pass rule: Simayi is NOT asked a second time even though he still holds cards!
    // JudgeResolved (Spade / Black) -> 界郭嘉 triggers BOTH Tiandu (obtains Zhangjiao's Spade equip)
    // AND Songwei (Lord 曹丕 draws 1), and non-Heart Indulgence skips 界郭嘉's PlayPhase!
    let mut runner = ScenarioBuilder::new(28001)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_CAOPI)
        .seat_general(Seat(1), GEN_JIE_GUOJIA)
        .seat_general(Seat(2), GEN_JIE_SIMAYI)
        .seat_general(Seat(3), GEN_ZHANGJIAO)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(
            Seat(2),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .seat_equip(
            Seat(3),
            CardSpec::with_suit(CardKind::QinggangSword, Suit::Spade),
        )
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Club), // original judge card
            CardSpec::kind(CardKind::Jink),                   // Songwei draw for Lord Caopi
        ])
        .start_at(Seat(1), Phase::Judge)
        .build();

    let orig_judge = runner.state().zones.draw_pile()[0];
    let songwei_draw = runner.state().zones.draw_pile()[1];
    let simayi_heart = find_hand_card_suit(runner.state(), Seat(2), CardKind::Peach, Suit::Heart);
    let zhangjiao_black_eq = runner
        .state()
        .zones
        .equip(Seat(3), EquipSlot::Weapon)
        .expect("QinggangSword equipped on Zhangjiao");

    // Indulgence Nullify window -> all pass
    runner.all_pass_current_window();

    // 1. JudgeRetrial asks Seat(2) 界司马懿 first -> Guicai with Heart Peach
    let p_gc = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_gc.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::JudgeRetrial,
            ..
        }
    ));
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    let p_gc_sel = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_gc_sel.kind,
        PromptKind::SelectCards {
            reason: SelectCardsReason::Retrial,
            ..
        }
    ));
    runner.act(
        Seat(2),
        Action::ConfirmCards {
            cards: vec![simayi_heart],
        },
    );

    // 2. JudgeRetrial asks Seat(3) 张角 next -> Guidao with Black Spade Equipment card
    let p_gd = runner.expect_prompt(Seat(3));
    assert!(matches!(
        p_gd.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::JudgeRetrial,
            ..
        }
    ));
    runner.act(
        Seat(3),
        Action::TriggerSkill {
            skill_id: SkillId::Guidao,
        },
    );
    let p_gd_sel = runner.expect_prompt(Seat(3));
    match &p_gd_sel.kind {
        PromptKind::SelectCards {
            selectable_cards,
            reason: SelectCardsReason::Retrial,
            ..
        } => {
            assert!(selectable_cards.contains(&zhangjiao_black_eq));
        }
        other => panic!("expected Guidao SelectCards(Retrial), got {other:?}"),
    }
    runner.act(
        Seat(3),
        Action::ConfirmCards {
            cards: vec![zhangjiao_black_eq],
        },
    );

    // 3. Single-pass once-per-seat invariant: Simayi (Seat 2) is NOT asked again!
    // Next prompt goes straight to JudgeResolved for Seat(1) 界郭嘉 offering BOTH Tiandu & Songwei.
    let p_resolved = runner.expect_prompt(Seat(1));
    match &p_resolved.kind {
        PromptKind::ChooseTriggerSkill {
            timing: Timing::JudgeResolved,
            options,
        } => {
            assert!(options.iter().any(|o| o.skill_id == SkillId::Tiandu));
            assert!(options.iter().any(|o| o.skill_id == SkillId::Songwei));
        }
        other => panic!("expected JudgeResolved offering Tiandu+Songwei, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Tiandu,
        },
    );

    // Still in JudgeResolved for Seat(1) -> Songwei remains offered!
    let p_sw = runner.expect_prompt(Seat(1));
    match &p_sw.kind {
        PromptKind::ChooseTriggerSkill {
            timing: Timing::JudgeResolved,
            options,
        } => {
            assert!(options.iter().any(|o| o.skill_id == SkillId::Songwei));
            assert!(!options.iter().any(|o| o.skill_id == SkillId::Tiandu));
        }
        other => panic!("expected JudgeResolved offering Songwei, got {other:?}"),
    }
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Songwei,
        },
    );

    // Indulgence resolved as Spade (non-Heart) -> Seat(1) skips PlayPhase -> DiscardPhase (or next seat PlayPhase).
    // Seat(1) has 3 cards (1 from Tiandu + 2 from DrawPhase) and HP=3, so no discard needed -> Seat(2) PlayPhase!
    let next = runner.expect_prompt(Seat(2));
    assert!(matches!(next.kind, PromptKind::PlayPhase { .. }));

    // Verify exact final card locations & payoff chain
    assert_eq!(runner.state().zones.zone_of(orig_judge), Zone::DiscardPile);
    assert_eq!(
        runner.state().zones.zone_of(simayi_heart),
        Zone::Hand(Seat(3)),
        "Guidao must obtain Simayi's replaced judge card into Zhangjiao's hand"
    );
    assert_eq!(
        runner.state().zones.zone_of(zhangjiao_black_eq),
        Zone::Hand(Seat(1)),
        "Tiandu must obtain Zhangjiao's Black Equipment judge card into Guojia's hand"
    );
    assert_eq!(
        runner.state().zones.zone_of(songwei_draw),
        Zone::Hand(Seat(0)),
        "Songwei must let Lord Caopi draw 1 card"
    );

    // Verify event subsequence ordering
    let events = runner.take_events();
    let idx_started = events
        .iter()
        .position(|e| matches!(e, GameEvent::JudgeStarted { seat: Seat(1), .. }))
        .expect("JudgeStarted");
    let idx_gc = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::JudgeRetried {
                    retrier: Seat(2),
                    new_card,
                    ..
                } if *new_card == simayi_heart
            )
        })
        .expect("Guicai JudgeRetried");
    let idx_gd = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::JudgeRetried {
                    retrier: Seat(3),
                    new_card,
                    ..
                } if *new_card == zhangjiao_black_eq
            )
        })
        .expect("Guidao JudgeRetried");
    let idx_resolved = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::JudgeResolved {
                    seat: Seat(1),
                    card_id,
                    suit: Suit::Spade,
                    ..
                } if *card_id == zhangjiao_black_eq
            )
        })
        .expect("JudgeResolved(Spade)");
    let idx_tiandu = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    seat: Seat(1),
                    skill_id: SkillId::Tiandu,
                    ..
                }
            )
        })
        .expect("Tiandu triggered");
    let idx_songwei = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    seat: Seat(1),
                    skill_id: SkillId::Songwei,
                    ..
                }
            )
        })
        .expect("Songwei triggered");
    assert!(idx_started < idx_gc);
    assert!(idx_gc < idx_gd);
    assert!(idx_gd < idx_resolved);
    assert!(idx_resolved < idx_tiandu);
    assert!(idx_tiandu < idx_songwei);

    // Part B: Reverse order — Zhangjiao (Seat 2) retries to Black, then Simayi (Seat 3) retries
    // final judge to Red Heart -> Songwei MUST NOT trigger, Tiandu still obtains the Heart card,
    // and Indulgence does NOT skip PlayPhase!
    let mut runner_red = ScenarioBuilder::new(28002)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GEN_CAOPI)
        .seat_general(Seat(1), GEN_JIE_GUOJIA)
        .seat_general(Seat(2), GEN_ZHANGJIAO)
        .seat_general(Seat(3), GEN_JIE_SIMAYI)
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(
            Seat(2),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(
            Seat(3),
            &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .start_at(Seat(1), Phase::Judge)
        .build();

    let zj_spade = find_hand_card_suit(runner_red.state(), Seat(2), CardKind::Slash, Suit::Spade);
    let sm_heart = find_hand_card_suit(runner_red.state(), Seat(3), CardKind::Peach, Suit::Heart);
    let caopi_hand_before = runner_red.state().zones.hand(Seat(0)).len();

    runner_red.all_pass_current_window(); // Nullify
    runner_red.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Guidao,
        },
    );
    runner_red.act(
        Seat(2),
        Action::ConfirmCards {
            cards: vec![zj_spade],
        },
    );
    runner_red.act(
        Seat(3),
        Action::TriggerSkill {
            skill_id: SkillId::Guicai,
        },
    );
    runner_red.act(
        Seat(3),
        Action::ConfirmCards {
            cards: vec![sm_heart],
        },
    );

    // JudgeResolved(Heart) -> ONLY Tiandu is offered (NO Songwei!)
    let p_res_red = runner_red.expect_prompt(Seat(1));
    match &p_res_red.kind {
        PromptKind::ChooseTriggerSkill {
            timing: Timing::JudgeResolved,
            options,
        } => {
            assert!(options.iter().any(|o| o.skill_id == SkillId::Tiandu));
            assert!(
                !options.iter().any(|o| o.skill_id == SkillId::Songwei),
                "Songwei must NOT trigger on final Red judge card"
            );
        }
        other => panic!("expected Tiandu-only JudgeResolved, got {other:?}"),
    }
    runner_red.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Tiandu,
        },
    );

    // Heart Indulgence does NOT skip Seat(1)'s PlayPhase!
    let play_p = runner_red.expect_prompt(Seat(1));
    assert!(matches!(play_p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_red.state().zones.zone_of(sm_heart),
        Zone::Hand(Seat(1))
    );
    assert_eq!(
        runner_red.state().zones.hand(Seat(0)).len(),
        caopi_hand_before
    );
}

// =============================================================================
// 2. 界曹操【奸雄】 recovering 【丈八蛇矛】/【武圣】 converted cards vs 【仁德】 pure virtual cards
// =============================================================================

#[test]
fn t2_compound_02_jie_caocao_jianxiong_wusheng_spear_converted_vs_rende_pure_virtual() {
    // Part A: 界关羽 【武圣】 converts a RED EquipmentZone card (Heart Chitu) into Slash ->
    // 界曹操【奸雄】 recovers the exact physical Equipment card from ProcessingZone + draws 1.
    let mut runner_ws = ScenarioBuilder::new(28003)
        .seat_general(Seat(0), GEN_JIE_GUANYU)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let red_horse = runner_ws
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("Chitu equipped");
    let draw_ws = runner_ws.state().zones.draw_pile()[0];

    runner_ws.act(
        Seat(0),
        Action::UseCard {
            cards: vec![red_horse],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Wusheng),
        },
    );
    runner_ws.act(Seat(1), Action::Pass); // pass Jink -> 1 Damage
    runner_ws.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );
    let back_ws = runner_ws.expect_prompt(Seat(0));
    assert!(matches!(back_ws.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_ws.state().players[1].hp, 3);
    assert_eq!(
        runner_ws.state().zones.zone_of(red_horse),
        Zone::Hand(Seat(1))
    );
    assert_eq!(
        runner_ws.state().zones.zone_of(draw_ws),
        Zone::Hand(Seat(1))
    );
    assert_eq!(runner_ws.state().zones.hand(Seat(1)).len(), 2);

    // Part B: 【丈八蛇矛】 2-card converted Slash -> 界曹操【奸雄】 recovers BOTH physical cards + draws 1.
    let mut runner_sp = ScenarioBuilder::new(28004)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .draw_pile_top(&[CardSpec::kind(CardKind::ExNihilo)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let sp_c1 = find_hand_card(runner_sp.state(), Seat(0), CardKind::Jink);
    let sp_c2 = find_hand_card(runner_sp.state(), Seat(0), CardKind::Peach);
    let draw_sp = runner_sp.state().zones.draw_pile()[0];

    runner_sp.act(
        Seat(0),
        Action::UseCard {
            cards: vec![sp_c1, sp_c2],
            targets: vec![Seat(1)],
            as_card: Some(CardKind::Slash),
            recast: false,
            skill_id: Some(SkillId::Spear),
        },
    );
    runner_sp.act(Seat(1), Action::Pass); // pass Jink
    runner_sp.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );
    let back_sp = runner_sp.expect_prompt(Seat(0));
    assert!(matches!(back_sp.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_sp.state().zones.zone_of(sp_c1), Zone::Hand(Seat(1)));
    assert_eq!(runner_sp.state().zones.zone_of(sp_c2), Zone::Hand(Seat(1)));
    assert_eq!(
        runner_sp.state().zones.zone_of(draw_sp),
        Zone::Hand(Seat(1))
    );
    assert_eq!(runner_sp.state().zones.hand(Seat(1)).len(), 3);

    // Part C: 界刘备 【仁德】 pure virtual Slash (0 physical cards) -> 界曹操【奸雄】 STILL triggers,
    // recovers 0 physical cards (the 2 given cards remain in Seat(2)'s hand!), and draws 1 card!
    let mut runner_rd = ScenarioBuilder::new(28005)
        .seat_general(Seat(0), GEN_JIE_LIUBEI)
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_hp(Seat(1), 4, 4)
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

    let rd_c1 = find_hand_card(runner_rd.state(), Seat(0), CardKind::Jink);
    let rd_c2 = find_hand_card(runner_rd.state(), Seat(0), CardKind::Peach);
    let draw_rd = runner_rd.state().zones.draw_pile()[0];

    runner_rd.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Rende,
            cards: vec![rd_c1, rd_c2],
            targets: vec![Seat(2)],
            option: None,
        },
    );
    // Rende virtual basic option -> choose Slash (option index 0)
    let p_opt = runner_rd.expect_prompt(Seat(0));
    let slash_idx = match &p_opt.kind {
        PromptKind::ChooseOption {
            reason: ChooseOptionReason::RendeVirtualBasic,
            options,
        } => {
            options
                .iter()
                .find(|o| o.key == sgs_core::PromptOptionKey::Slash)
                .expect("Rende virtual slash option")
                .index
        }
        other => panic!("expected RendeVirtualBasic prompt, got {other:?}"),
    };
    runner_rd.act(
        Seat(0),
        Action::SelectOption {
            option_index: slash_idx,
        },
    );
    runner_rd.act(
        Seat(0),
        Action::ConfirmTargets {
            targets: vec![Seat(1)],
        },
    );
    runner_rd.act(Seat(1), Action::Pass); // pass Jink -> 1 Damage from pure virtual Slash

    // Jianxiong MUST still be offered and draw 1 card with 0 physical cards recovered!
    let p_jx = runner_rd.expect_prompt(Seat(1));
    match &p_jx.kind {
        PromptKind::ChooseTriggerSkill {
            timing: Timing::Damaged,
            options,
        } => assert!(options.iter().any(|o| o.skill_id == SkillId::Jianxiong)),
        other => panic!("expected Jianxiong trigger on pure virtual Rende Slash, got {other:?}"),
    }
    runner_rd.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );

    let back_rd = runner_rd.expect_prompt(Seat(0));
    assert!(matches!(back_rd.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_rd.state().players[1].hp, 3);
    assert_eq!(
        runner_rd.state().zones.hand(Seat(1)).len(),
        1,
        "pure virtual Rende Slash must yield 0 recovered physical cards + 1 drawn card"
    );
    assert_eq!(
        runner_rd.state().zones.zone_of(draw_rd),
        Zone::Hand(Seat(1))
    );
    assert_eq!(runner_rd.state().zones.zone_of(rd_c1), Zone::Hand(Seat(2)));
    assert_eq!(runner_rd.state().zones.zone_of(rd_c2), Zone::Hand(Seat(2)));
}

// =============================================================================
// 3. 【铁索连环】+【白银狮子】+【藤甲】+ multi-masochist (【奸雄】/【遗计】/【反馈】/【放逐】)
// =============================================================================

#[test]
fn t2_compound_03_iron_chain_silver_lion_vine_armor_multi_masochist_linkage() {
    // Attacker Seat(0) uses Alcohol + FireSlash on chained Seat(1):
    // - Seat(1) 界曹操 (SilverLion, chained): 2 Fire clamped -> 1 Fire, unchains, triggers Jianxiong 1x (recovers FireSlash + draws 1)
    // - Seat(2) 界郭嘉 (VineArmor, chained): conducted 1 Fire + VineArmor(+1) -> 2 Fire, unchains, triggers Yiji 2x (per damage point!)
    // - Seat(3) 界司马懿 (unarmored, chained): conducted 1 Fire -> 1 Fire, unchains, triggers Fankui 1x (Hand/Equip only, NOT JudgeZone!)
    // - Seat(4) 曹丕 (VineArmor, chained): conducted 1 Fire + VineArmor(+1) -> 2 Fire, unchains, triggers Fangzhu STRICTLY 1x (per damage event, NOT 2x!), flipping Seat(0) and drawing 2!
    let mut runner = ScenarioBuilder::new(28006)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_general(Seat(1), GEN_JIE_CAOCAO)
        .seat_general(Seat(2), GEN_JIE_GUOJIA)
        .seat_general(Seat(3), GEN_JIE_SIMAYI)
        .seat_general(Seat(4), GEN_CAOPI)
        .seat_hp(Seat(0), 5, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 3, 3)
        .seat_hp(Seat(3), 3, 3)
        .seat_hp(Seat(4), 3, 3)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_chained(Seat(4))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_equip(Seat(4), CardSpec::kind(CardKind::VineArmor))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu))
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alcohol = find_hand_card(runner.state(), Seat(0), CardKind::Alcohol);
    let fire_slash = find_hand_card(runner.state(), Seat(0), CardKind::FireSlash);
    let seat0_horse = runner
        .state()
        .zones
        .equip(Seat(0), EquipSlot::OffensiveHorse)
        .expect("Chitu on Seat(0)");

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![alcohol],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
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
    runner.act(Seat(1), Action::Pass); // pass Jink

    // 1. Seat(1) 界曹操 takes 1 Fire (clamped by SilverLion) -> Jianxiong 1x
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Jianxiong,
        },
    );
    assert_eq!(runner.state().players[1].hp, 3);
    assert!(!runner.state().players[1].chained);

    // 2. Seat(2) 界郭嘉 takes 2 Fire (conducted 1 + VineArmor 1) -> Yiji 1st time
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );
    let p_yiji1 = runner.expect_prompt(Seat(2));
    assert!(matches!(p_yiji1.kind, PromptKind::DistributeCards { .. }));
    let yiji1_card = runner.state().zones.hand(Seat(2))[0];
    runner.act(
        Seat(2),
        Action::SubmitDistribution {
            assignments: vec![CardAssignment {
                card_id: yiji1_card,
                target: Seat(3),
            }],
        },
    );
    // Yiji 2nd time (per damage point!) -> keep all (0 assignments)
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );
    runner.act(
        Seat(2),
        Action::SubmitDistribution {
            assignments: vec![],
        },
    );
    assert_eq!(runner.state().players[2].hp, 1);
    assert!(!runner.state().players[2].chained);

    // 3. Seat(3) 界司马懿 takes 1 Fire -> Fankui 1x (Hand/Equip only, NOT JudgeZone!)
    runner.act(
        Seat(3),
        Action::TriggerSkill {
            skill_id: SkillId::Fankui,
        },
    );
    let p_fk = runner.expect_prompt(Seat(3));
    match &p_fk.kind {
        PromptKind::ChooseZoneCard {
            reason: ChooseZoneReason::Fankui,
            equips,
            judge_zone,
            allow_judge,
            ..
        } => {
            assert!(
                !allow_judge && judge_zone.is_empty(),
                "Fankui must NEVER expose JudgeZone cards"
            );
            assert!(equips.iter().any(|c| c.card.id == seat0_horse));
        }
        other => panic!("expected Fankui ChooseZoneCard, got {other:?}"),
    }
    runner.act(
        Seat(3),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::OffensiveHorse,
            },
        },
    );
    // 4. Seat(4) 曹丕 takes 2 Fire (conducted 1 + VineArmor 1) -> Fangzhu STRICTLY 1x!
    let p_fz = runner.expect_prompt(Seat(4));
    assert!(matches!(
        p_fz.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::Damaged,
            ..
        }
    ));
    assert_eq!(runner.state().players[3].hp, 2);
    assert!(!runner.state().players[3].chained);
    assert_eq!(
        runner.state().zones.zone_of(seat0_horse),
        Zone::Hand(Seat(3))
    );
    let seat0_hand_before_fangzhu = runner.state().zones.hand(Seat(0)).len();
    runner.act(
        Seat(4),
        Action::TriggerSkill {
            skill_id: SkillId::Fangzhu,
        },
    );
    runner.act(
        Seat(4),
        Action::ConfirmTargets {
            targets: vec![Seat(0)],
        },
    );

    // Returns directly to Seat(0) PlayPhase (Fangzhu MUST NOT trigger a 2nd time for 2-pt damage!)
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[4].hp, 1);
    assert!(!runner.state().players[4].chained);
    assert!(runner.state().players[0].turned_over);
    assert_eq!(
        runner.state().zones.hand(Seat(0)).len(),
        seat0_hand_before_fangzhu + 2,
        "Fangzhu draws Caopi's missing HP (3 - 1 = 2)"
    );
    assert_eq!(
        runner.state().zones.zone_of(fire_slash),
        Zone::Hand(Seat(1))
    );

    // Verify exact per-skill trigger counts and damage events
    let events = runner.take_events();
    let count_skill = |seat: Seat, skill: SkillId| {
        events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    GameEvent::SkillTriggered {
                        seat: s,
                        skill_id: sk,
                        ..
                    } if *s == seat && *sk == skill
                )
            })
            .count()
    };
    assert_eq!(count_skill(Seat(1), SkillId::Jianxiong), 1);
    assert_eq!(count_skill(Seat(2), SkillId::Yiji), 2);
    assert_eq!(count_skill(Seat(3), SkillId::Fankui), 1);
    assert_eq!(count_skill(Seat(4), SkillId::Fangzhu), 1);
    assert!(events.iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            target: Seat(4),
            amount: 2,
            element: DamageElement::Fire,
            ..
        }
    )));
}

// =============================================================================
// 4. 界黄盖【苦肉】致濒死先救回再【诈降】（未救回阵亡不触发【诈降】）
// =============================================================================

#[test]
fn t2_compound_04_jie_huanggai_kurou_dying_rescued_before_zhaxiang_and_death_blocks_zhaxiang() {
    // Part A: 1-HP 界黄盖 uses Kurou -> LoseHp(1) -> Dying -> rescued by Seat(1) Peach FIRST ->
    // THEN Locked Zhaxiang triggers (draws 3 cards, +1 Play-phase Slash quota, Red Slash ignores
    // distance & cannot be Jinked).
    let mut runner = ScenarioBuilder::new(28007)
        .seat_general(Seat(0), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(0), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Jink)]) // distance 4 from Seat(0)
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let kurou_cost = find_hand_card_suit(runner.state(), Seat(0), CardKind::Slash, Suit::Club);
    let red_slash = find_hand_card_suit(runner.state(), Seat(0), CardKind::Slash, Suit::Heart);
    let rescue_peach = find_hand_card(runner.state(), Seat(1), CardKind::Peach);

    runner.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![kurou_cost],
            targets: vec![],
            option: None,
        },
    );

    // Dying prompt MUST arrive BEFORE Zhaxiang triggers!
    let p_dying_0 = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_dying_0.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    assert_eq!(runner.state().players[0].hp, 0);
    assert_eq!(
        runner.state().players[0].zhaxiang_slash_bonus,
        0,
        "Zhaxiang must NOT trigger before Dying rescue completes"
    );
    assert!(
        !runner.events().iter().any(|e| matches!(
            e,
            GameEvent::SkillTriggered {
                skill_id: SkillId::Zhaxiang,
                ..
            }
        )),
        "no Zhaxiang event may appear prior to Dying rescue"
    );

    runner.act(Seat(0), Action::Pass); // self pass
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![rescue_peach],
            as_card: None,
            skill_id: None,
        },
    );

    // Rescued to 1 HP -> Zhaxiang auto-triggers (Locked) -> draws 3 -> back to PlayPhase!
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[0].hp, 1);
    assert_eq!(runner.state().players[0].zhaxiang_slash_bonus, 1);
    assert_eq!(
        runner.state().zones.hand(Seat(0)).len(),
        4, // 1 remaining red Slash + 3 drawn by Zhaxiang
    );

    // Verify Zhaxiang ordering: HpRecovered < SkillTriggered(Zhaxiang)
    let events = runner.take_events();
    let idx_heal = events
        .iter()
        .position(|e| matches!(e, GameEvent::HpRecovered { seat: Seat(0), .. }))
        .expect("HpRecovered");
    let idx_zx = events
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    seat: Seat(0),
                    skill_id: SkillId::Zhaxiang,
                    ..
                }
            )
        })
        .expect("Zhaxiang triggered after rescue");
    assert!(idx_heal < idx_zx);

    // Red Slash after Zhaxiang ignores distance (hits Seat(4) at distance 4) AND cannot be Jinked!
    let seat4_hp_before = runner.state().players[4].hp;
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
    // Goes straight back to Seat(0) PlayPhase without ever prompting Seat(4) for Jink!
    let back2 = runner.expect_prompt(Seat(0));
    assert!(matches!(back2.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().players[4].hp, seat4_hp_before - 1);

    // Part B (Negative): Unrescued Kurou -> Death -> Zhaxiang MUST NOT trigger!
    let mut runner_dead = ScenarioBuilder::new(28008)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(1), GEN_JIE_HUANGGAI)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(1), Phase::Play)
        .build();

    let cost_dead = find_hand_card(runner_dead.state(), Seat(1), CardKind::Jink);
    runner_dead.act(
        Seat(1),
        Action::UseActiveSkill {
            skill_id: SkillId::Kurou,
            cards: vec![cost_dead],
            targets: vec![],
            option: None,
        },
    );
    runner_dead.all_pass_current_window(); // all pass Dying -> Seat(1) dies

    let next_p = runner_dead.expect_prompt(Seat(2));
    assert!(matches!(next_p.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner_dead.state().players[1].alive);
    assert!(
        !runner_dead.take_events().iter().any(|e| matches!(
            e,
            GameEvent::SkillTriggered {
                seat: Seat(1),
                skill_id: SkillId::Zhaxiang,
                ..
            }
        )),
        "dead Huanggai must NEVER trigger Zhaxiang"
    );
}

// =============================================================================
// 5. 界陆逊【谦逊】遇回合中途阵亡 LIFO 级联归还
// =============================================================================

#[test]
fn t2_compound_05_jie_luxun_qianxun_mid_turn_active_seat_death_lifo_cascade_return() {
    // Seat(1) (Rebel, 1 HP) uses Dismantlement on Seat(2) (real 界陆逊 holding 3 cards).
    // 界陆逊 triggers Qianxun (tucking all 3 cards into SpecialPile(Qianxun)) and passes Lianying.
    // Later in the SAME Seat(1) PlayPhase, Seat(1) kills himself via self-FireAttack -> LIFO turn
    // interruption cascade MUST safely return all 3 Qianxun cards to 界陆逊's Hand!
    let mut runner = ScenarioBuilder::new(28009)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(2), GEN_JIE_LUXUN)
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(2), 3, 3)
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();

    let dismant = find_hand_card(runner.state(), Seat(1), CardKind::Dismantlement);
    let fire_attack = find_hand_card(runner.state(), Seat(1), CardKind::FireAttack);
    let h_slash = find_hand_card_suit(runner.state(), Seat(1), CardKind::Slash, Suit::Heart);
    let h_jink = find_hand_card_suit(runner.state(), Seat(1), CardKind::Jink, Suit::Heart);
    let luxun_orig_hand = runner.state().zones.hand(Seat(2)).to_vec();
    assert_eq!(luxun_orig_hand.len(), 3);

    // 1. Seat(1) uses Dismantlement on Seat(2) -> Nullify passes -> BeforeTrickEffect -> Qianxun!
    runner.act(
        Seat(1),
        Action::UseCard {
            cards: vec![dismant],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.all_pass_current_window(); // Nullify
    let p_qx = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_qx.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::BeforeTrickEffect,
            ..
        }
    ));
    runner.act(
        Seat(2),
        Action::TriggerSkill {
            skill_id: SkillId::Qianxun,
        },
    );
    // Losing all 3 hand cards immediately offers Lianying -> Seat(2) passes to keep hand clean
    let p_ly = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_ly.kind,
        PromptKind::ChooseTriggerSkill {
            timing: Timing::AfterCardsMove,
            ..
        }
    ));
    runner.act(Seat(2), Action::Pass);

    // Dismantlement has no target cards left -> returns to Seat(1) PlayPhase.
    let p_back = runner.expect_prompt(Seat(1));
    assert!(matches!(p_back.kind, PromptKind::PlayPhase { .. }));
    assert!(runner.state().zones.hand(Seat(2)).is_empty());
    for &c in &luxun_orig_hand {
        assert_eq!(
            runner.state().zones.zone_of(c),
            Zone::SpecialPile(Seat(2), SpecialPileKind::Qianxun)
        );
    }

    // 2. Active seat Seat(1) kills himself mid-turn via self-FireAttack -> LIFO cascade unwind!
    runner.act(
        Seat(1),
        Action::UseCard {
            cards: vec![fire_attack],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.all_pass_current_window(); // Nullify
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![h_slash],
        },
    );
    runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![h_jink],
        },
    );
    runner.all_pass_current_window(); // Dying -> Seat(1) dies mid-turn

    // Seat(2) enters PlayPhase (after Prepare/Judge/Draw) with ALL 3 Qianxun cards safely returned!
    let p2 = runner.expect_prompt(Seat(2));
    assert!(matches!(p2.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner.state().players[1].alive);
    assert_eq!(
        runner
            .state()
            .zones
            .special_pile_iter(Seat(2), SpecialPileKind::Qianxun)
            .count(),
        0,
        "Qianxun SpecialPile must be completely emptied on mid-turn active-seat death"
    );
    for &c in &luxun_orig_hand {
        assert_eq!(
            runner.state().zones.zone_of(c),
            Zone::Hand(Seat(2)),
            "Qianxun card {c:?} must return to 界陆逊's Hand on LIFO turn-interruption cascade"
        );
    }
}

// =============================================================================
// 6. 贾诩【完杀】 vs 标华佗【急救】 & 庞统【涅槃】
// =============================================================================

#[test]
fn t2_compound_06_jiaxu_wansha_vs_huatuo_jijiu_and_pangtong_niepan() {
    // Part A: In 贾诩's turn (Seat 0), third-party Seat(2) becomes Dying.
    // Out-of-turn 标华佗 (Seat 1) holds a Red Equip + Red Hand card, yet Wansha MUST block him
    // (skip Seat 1 completely in Dying!), allowing ONLY Seat(0) (Jiaxu) and Seat(2) (dying).
    let mut runner_a = ScenarioBuilder::new(28010)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_general(Seat(1), GEN_HUATUO)
        .seat_hp(Seat(2), 1, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Dayuan)) // range 2 to hit Seat(2)
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_a = find_hand_card(runner_a.state(), Seat(0), CardKind::Slash);
    let peach_2 = find_hand_card(runner_a.state(), Seat(2), CardKind::Peach);

    runner_a.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_a],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_a.act(Seat(2), Action::Pass); // pass Jink -> Dying!

    // Dying asks Seat(0) (Jiaxu) first -> passes -> SKIPS Seat(1) (Huatuo!) -> asks Seat(2) directly!
    let p_d0 = runner_a.expect_prompt(Seat(0));
    assert!(matches!(
        p_d0.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(_),
            ..
        }
    ));
    runner_a.act(Seat(0), Action::Pass);

    let p_d2 = runner_a.expect_prompt(Seat(2));
    assert!(
        matches!(
            p_d2.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(_),
                ..
            }
        ),
        "Wansha must skip third-party Huatuo (Seat 1) and ask dying Seat(2) directly"
    );
    runner_a.act(
        Seat(2),
        Action::SubmitResponse {
            cards: vec![peach_2],
            as_card: None,
            skill_id: None,
        },
    );
    let back_a = runner_a.expect_prompt(Seat(0));
    assert!(matches!(back_a.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_a.state().players[2].hp, 1);

    // Part B: Dying 标华佗 (Seat 1) HIMSELF in 贾诩's turn IS allowed to use 【急救】!
    let mut runner_b = ScenarioBuilder::new(28011)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_general(Seat(1), GEN_HUATUO)
        .seat_hp(Seat(1), 1, 3)
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_b = find_hand_card(runner_b.state(), Seat(0), CardKind::Slash);
    let huatuo_red_eq = runner_b
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu on Huatuo");

    runner_b.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_b],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_b.act(Seat(1), Action::Pass); // pass Jink -> Dying
    runner_b.act(Seat(0), Action::Pass); // Jiaxu passes

    let p_ht = runner_b.expect_prompt(Seat(1));
    assert!(matches!(
        p_ht.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            dying_ctx: Some(_),
            ..
        }
    ));
    let jijiu_action = Action::SubmitResponse {
        cards: vec![huatuo_red_eq],
        as_card: Some(CardKind::Peach),
        skill_id: Some(SkillId::Jijiu),
    };
    assert!(validate_action(runner_b.state(), &p_ht, &jijiu_action).is_ok());
    runner_b
        .apply(jijiu_action)
        .expect("dying Huatuo self-Jijiu under Wansha");

    let back_b = runner_b.expect_prompt(Seat(0));
    assert!(matches!(back_b.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_b.state().players[1].hp, 1);
    assert_eq!(
        runner_b.state().zones.zone_of(huatuo_red_eq),
        Zone::DiscardPile
    );

    // Part C: Dying 庞统 (Seat 1) in 贾诩's turn IS allowed to trigger 【涅槃】 under 【完杀】!
    let mut runner_c = ScenarioBuilder::new(28012)
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_general(Seat(1), GEN_PANGTONG)
        .seat_hp(Seat(1), 1, 3)
        .seat_chained(Seat(1))
        .seat_turned_over(Seat(1))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_judge(Seat(1), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_c = find_hand_card(runner_c.state(), Seat(0), CardKind::Slash);
    let pt_hand = runner_c.state().zones.hand(Seat(1))[0];
    let pt_eq = runner_c
        .state()
        .zones
        .equip(Seat(1), EquipSlot::OffensiveHorse)
        .expect("Chitu");
    let pt_judge = runner_c.state().zones.judge_zone(Seat(1))[0].card_id;

    runner_c.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_c],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_c.act(Seat(1), Action::Pass); // pass Jink -> Dying

    // Timing::Dying fires BEFORE Peach ask and offers Niepan to Seat(1) even under Wansha!
    let p_np = runner_c.expect_prompt(Seat(1));
    match &p_np.kind {
        PromptKind::ChooseTriggerSkill {
            timing: Timing::Dying,
            options,
        } => assert!(options.iter().any(|o| o.skill_id == SkillId::Niepan)),
        other => panic!("expected Niepan trigger under Wansha, got {other:?}"),
    }
    runner_c.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Niepan,
        },
    );

    let back_c = runner_c.expect_prompt(Seat(0));
    assert!(matches!(back_c.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner_c.state().players[1].hp, 3);
    assert!(!runner_c.state().players[1].chained);
    assert!(!runner_c.state().players[1].turned_over);
    assert_eq!(runner_c.state().zones.zone_of(pt_hand), Zone::DiscardPile);
    assert_eq!(runner_c.state().zones.zone_of(pt_eq), Zone::DiscardPile);
    assert_eq!(runner_c.state().zones.zone_of(pt_judge), Zone::DiscardPile);
    assert_eq!(runner_c.state().zones.hand(Seat(1)).len(), 3);
}

// =============================================================================
// 7. 标诸葛亮【空城】 4-way target immunity vs 【流离】/【界离间】/【利驭】/【乱武】
// =============================================================================

#[test]
fn t2_compound_07_zhugeliang_kongcheng_four_way_immunity_liuli_lijian_liyu_luanwu() {
    // Way 1 (【流离】): 界大乔 (Seat 1, equipped with QinggangSword range 2) is targeted by Slash
    // from Seat(0). Seat(2) is empty-hand 标诸葛亮 (distance 1), Seat(3) is valid in-range target (distance 2).
    // Liuli MUST exclude Seat(2) from eligible_targets and reject ConfirmTargets([Seat(2)]),
    // while allowing transfer to Seat(3)!
    let mut r_liuli = ScenarioBuilder::new(28013)
        .seat_general(Seat(1), GEN_JIE_DAQIAO)
        .seat_general(Seat(2), GEN_ZHUGELIANG)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::QinggangSword))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hp(Seat(3), 4, 4)
        .start_at(Seat(0), Phase::Play)
        .build();

    let slash_1 = find_hand_card(r_liuli.state(), Seat(0), CardKind::Slash);
    let dq_cost = find_hand_card(r_liuli.state(), Seat(1), CardKind::Jink);
    assert!(r_liuli.state().zones.hand(Seat(2)).is_empty());

    r_liuli.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_1],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    r_liuli.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Liuli,
        },
    );
    let p_ll = r_liuli.expect_prompt(Seat(1));
    match &p_ll.kind {
        PromptKind::SelectTargets {
            eligible_targets,
            reason: SelectTargetsReason::TransferTarget,
            ..
        } => {
            assert!(
                !eligible_targets.contains(&Seat(2)),
                "Liuli must exclude empty-hand Kongcheng Zhugeliang"
            );
            assert!(eligible_targets.contains(&Seat(3)));
        }
        other => panic!("expected Liuli SelectTargets(TransferTarget), got {other:?}"),
    }
    assert!(matches!(
        validate_action(
            r_liuli.state(),
            &p_ll,
            &Action::ConfirmTargets {
                targets: vec![Seat(2)],
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    r_liuli.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(3)],
        },
    );
    r_liuli.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![dq_cost],
        },
    );
    r_liuli.act(Seat(3), Action::Pass); // Seat(3) takes transferred Slash damage
    let back_ll = r_liuli.expect_prompt(Seat(0));
    assert!(matches!(back_ll.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_liuli.state().players[3].hp, 3);
    assert_eq!(r_liuli.state().players[2].hp, 3);

    // Way 2 (【界离间】): 界貂蝉 (Seat 0) activates Lijian with empty-hand 标诸葛亮 (Seat 1, Male)
    // and Male Seat(2).
    // - targets = [Seat(1), Seat(2)] (t1 = Kongcheng Zhugeliang -> Duel target) MUST be rejected!
    // - targets = [Seat(2), Seat(1)] (t1 = Seat(2), t2 = Kongcheng Zhugeliang as initiator) MUST be accepted!
    let mut r_lijian = ScenarioBuilder::new(28014)
        .seat_general(Seat(0), GEN_JIE_DIAOCHAN)
        .seat_general(Seat(1), GEN_ZHUGELIANG)
        .seat_gender(Seat(2), Gender::Male)
        .seat_hp(Seat(2), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let lj_cost = find_hand_card(r_lijian.state(), Seat(0), CardKind::Jink);
    let p_play_dc = r_lijian.expect_prompt(Seat(0));
    assert!(matches!(
        validate_action(
            r_lijian.state(),
            &p_play_dc,
            &Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![lj_cost],
                targets: vec![Seat(1), Seat(2)],
                option: None,
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    let valid_lj = Action::UseActiveSkill {
        skill_id: SkillId::Lijian,
        cards: vec![lj_cost],
        targets: vec![Seat(2), Seat(1)],
        option: None,
    };
    assert!(validate_action(r_lijian.state(), &p_play_dc, &valid_lj).is_ok());
    r_lijian
        .apply(valid_lj)
        .expect("valid Lijian with Kongcheng as initiator t2");
    // Unnullifiable Duel asks t1 = Seat(2) for Slash first -> passes -> takes 1 Damage from Seat(1)
    r_lijian.act(Seat(2), Action::Pass);
    let back_lj = r_lijian.expect_prompt(Seat(0));
    assert!(matches!(back_lj.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_lijian.state().players[2].hp, 3);

    // Way 3 (【利驭】): 界吕布 (Seat 0) deals Slash damage to Seat(1) (holding Chitu equip),
    // takes Chitu via Liyu -> Seat(1)'s LiyuDuel SelectTargets MUST exclude empty-hand 标诸葛亮
    // (Seat 2) and reject ConfirmTargets([Seat(2)]), while allowing Seat(3)!
    let mut r_liyu = ScenarioBuilder::new(28015)
        .seat_general(Seat(0), GEN_JIE_LVBU)
        .seat_general(Seat(2), GEN_ZHUGELIANG)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let lb_slash = find_hand_card(r_liyu.state(), Seat(0), CardKind::Slash);
    r_liyu.act(
        Seat(0),
        Action::UseCard {
            cards: vec![lb_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    r_liyu.act(Seat(1), Action::Pass); // pass Wushuang Jink -> 1 Damage -> DamageDealt Liyu
    r_liyu.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Liyu,
        },
    );
    r_liyu.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::OffensiveHorse,
            },
        },
    );

    let p_liyu_duel = r_liyu.expect_prompt(Seat(1));
    match &p_liyu_duel.kind {
        PromptKind::SelectTargets {
            eligible_targets,
            reason: SelectTargetsReason::LiyuDuel,
            ..
        } => {
            assert!(
                !eligible_targets.contains(&Seat(2)),
                "LiyuDuel must exclude empty-hand Kongcheng Zhugeliang"
            );
            assert!(eligible_targets.contains(&Seat(3)));
        }
        other => panic!("expected LiyuDuel SelectTargets, got {other:?}"),
    }
    assert!(matches!(
        validate_action(
            r_liyu.state(),
            &p_liyu_duel,
            &Action::ConfirmTargets {
                targets: vec![Seat(2)],
            }
        ),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    r_liyu.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(3)],
        },
    );
    let p_duel_slash = r_liyu.pass_until(|p| {
        p.seat == Seat(3)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    assert!(matches!(p_duel_slash.kind, PromptKind::RespondCard { .. }));
    r_liyu.act(Seat(3), Action::Pass); // Seat(3) passes Wushuang Duel -> 1 Damage from Lvbu
    let back_ly = r_liyu.expect_prompt(Seat(0));
    assert!(matches!(back_ly.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_liyu.state().players[3].hp, 3);

    // Way 4 (【乱武】): 贾诩 (Seat 0, wearing +1 Dilu so distance from Seat 1 is 2) uses Luanwu.
    // Alive seats: 0, 1, 2 (empty-hand 标诸葛亮). From Seat(1): distance to Seat(2) = 1,
    // distance to Seat(0) = 2 -> sole nearest seat is empty-hand 标诸葛亮!
    // Even though Seat(1) holds Slash, Seat(1) has NO legal nearest target and MUST LoseHp(1)!
    let mut r_luanwu = ScenarioBuilder::new(28016)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_general(Seat(0), GEN_JIAXU)
        .seat_general(Seat(2), GEN_ZHUGELIANG)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 3, 3)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Dilu)) // +1 distance -> Seat(1) to Seat(0) = 2
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let s1_slash = find_hand_card(r_luanwu.state(), Seat(1), CardKind::Slash);
    r_luanwu.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Luanwu,
            cards: vec![],
            targets: vec![],
            option: None,
        },
    );
    // Seat(1) cannot Slash sole nearest Kongcheng Seat(2) -> automatically loses 1 HP!
    // Next prompt is Seat(2) (choosing Slash target Seat(1) or passing to LoseHp 1).
    let p_lw2 = r_luanwu.expect_prompt(Seat(2));
    assert!(matches!(
        p_lw2.kind,
        PromptKind::SelectTargets {
            reason: SelectTargetsReason::LuanwuSlash,
            ..
        }
    ));
    assert_eq!(
        r_luanwu.state().players[1].hp,
        3,
        "Seat(1) whose sole nearest neighbor is Kongcheng Zhugeliang must LoseHp(1)"
    );
    assert_eq!(
        r_luanwu.state().zones.zone_of(s1_slash),
        Zone::Hand(Seat(1)),
        "Seat(1)'s Slash must remain unused"
    );
    r_luanwu.act(Seat(2), Action::Pass); // empty-hand Zhugeliang also loses 1 HP
    let back_lw = r_luanwu.expect_prompt(Seat(0));
    assert!(matches!(back_lw.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_luanwu.state().players[2].hp, 2);
}

// =============================================================================
// 8. 32-General Static Roster & Legal-Action Sanity Verification
// =============================================================================

#[test]
fn t2_compound_08_all_32_generals_instantiate_with_active_skills_and_bounded_legal_actions() {
    assert_eq!(GENERAL_COUNT, 32);
    for id in 0..GENERAL_COUNT {
        let gen_id = GeneralId(id as u8);
        let def = general_def(gen_id);
        assert!(
            !def.skills.is_empty(),
            "general {:?} ({}) must declare at least 1 skill",
            gen_id,
            def.code
        );
        let mut runner = ScenarioBuilder::new(28100 + id as u64)
            .seat_role(Seat(0), Role::Lord)
            .seat_general(Seat(0), gen_id)
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                    CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                    CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                    CardSpec::with_suit(CardKind::IronChain, Suit::Club),
                ],
            )
            .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
            .start_at(Seat(0), Phase::Play)
            .build();
        let prompt = runner
            .pass_until(|p| p.seat == Seat(0) && matches!(p.kind, PromptKind::PlayPhase { .. }));
        let mut actions = Vec::new();
        legal_actions(runner.state(), &prompt, &mut actions);
        assert!(!actions.is_empty());
        assert!(
            actions.len() <= 256,
            "PlayPhase legal_actions for general {} must remain bounded, got {}",
            def.code,
            actions.len()
        );
        for action in &actions {
            assert!(
                validate_action(runner.state(), &prompt, action).is_ok(),
                "enumerated legal action {action:?} for {} rejected by validate_action",
                def.code
            );
        }
    }
}

// =============================================================================
// 9. Unified VIRTUAL_CONVERSIONS Public-Seam Regression Suite (#44)
// =============================================================================

#[test]
fn t2_compound_09_virtual_conversions_use_active_skill_parity_and_rules() {
    use sgs_core::{NoopSink, apply_action, current_prompt, step_until_decision};

    // Helper: verify Action::UseCard and Action::UseActiveSkill produce identical state_hash()
    // from the same PlayPhase snapshot!
    let assert_play_conversion_parity =
        |base_state: GameState,
         skill_id: SkillId,
         cards: Vec<CardId>,
         targets: Vec<Seat>,
         as_card: CardKind| {
            let prompt = current_prompt(&base_state).expect("expected PlayPhase prompt");
            assert_eq!(prompt.seat, Seat(0));
            let use_card = Action::UseCard {
                cards: cards.clone(),
                targets: targets.clone(),
                as_card: Some(as_card),
                recast: false,
                skill_id: Some(skill_id),
            };
            let use_active = Action::UseActiveSkill {
                skill_id,
                cards: cards.clone(),
                targets: targets.clone(),
                option: None,
            };
            validate_action(&base_state, &prompt, &use_card)
                .unwrap_or_else(|e| panic!("{skill_id:?} UseCard should be valid: {e:?}"));
            validate_action(&base_state, &prompt, &use_active)
                .unwrap_or_else(|e| panic!("{skill_id:?} UseActiveSkill should be valid: {e:?}"));

            // Option must be None for pure conversion UseActiveSkill
            let bad_opt = Action::UseActiveSkill {
                skill_id,
                cards,
                targets,
                option: Some(0),
            };
            assert!(
                matches!(
                    validate_action(&base_state, &prompt, &bad_opt),
                    Err(ActionError::InvalidSkillChoice(_))
                ),
                "{skill_id:?} UseActiveSkill must reject non-None option"
            );

            let mut s1 = base_state;
            apply_action(&mut s1, use_card, &mut NoopSink).expect("apply UseCard");
            let _ = step_until_decision(&mut s1, &mut NoopSink);

            let mut s2 = base_state;
            apply_action(&mut s2, use_active, &mut NoopSink).expect("apply UseActiveSkill");
            let _ = step_until_decision(&mut s2, &mut NoopSink);

            assert_eq!(
                s1.state_hash(),
                s2.state_hash(),
                "{skill_id:?} UseCard and UseActiveSkill must produce identical state transitions"
            );
        };

    // 1. Spear (2 Hand -> Slash)
    {
        let mut r = ScenarioBuilder::new(28201)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                    CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                ],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let hand = r.state().zones.hand(Seat(0)).to_vec();
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Spear,
            hand,
            vec![Seat(1)],
            CardKind::Slash,
        );
    }

    // 2. Wusheng (Red Hand or EquipmentZone -> Slash)
    {
        let mut r = ScenarioBuilder::new(28202)
            .seat_general(Seat(0), GEN_JIE_GUANYU)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu)) // Heart Horse
            .seat_hand(
                Seat(0),
                &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let hand_card = r.state().zones.hand(Seat(0))[0];
        let equip_card = r
            .state()
            .zones
            .equip(Seat(0), EquipSlot::OffensiveHorse)
            .unwrap();
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Wusheng,
            vec![hand_card],
            vec![Seat(1)],
            CardKind::Slash,
        );
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Wusheng,
            vec![equip_card],
            vec![Seat(1)],
            CardKind::Slash,
        );
    }

    // 3. Longdan (unambiguous Jink -> Slash in PlayPhase; Slash -> Jink rejected in PlayPhase)
    {
        let mut r = ScenarioBuilder::new(28203)
            .seat_general(Seat(0), GEN_JIE_ZHAOYUN)
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                    CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                ],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let jink = find_hand_card(r.state(), Seat(0), CardKind::Jink);
        let slash = find_hand_card(r.state(), Seat(0), CardKind::Slash);
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Longdan,
            vec![jink],
            vec![Seat(1)],
            CardKind::Slash,
        );
        let prompt = current_prompt(r.state()).unwrap();
        assert!(
            validate_action(
                r.state(),
                &prompt,
                &Action::UseActiveSkill {
                    skill_id: SkillId::Longdan,
                    cards: vec![slash],
                    targets: vec![Seat(1)],
                    option: None,
                }
            )
            .is_err(),
            "Longdan in PlayPhase must reject Slash as input (only Jink->Slash is PlayPhase)"
        );
    }

    // 4. Huoji (Red Hand -> FireAttack)
    {
        let mut r = ScenarioBuilder::new(28204)
            .seat_general(Seat(0), GEN_WOLONG_ZHUGE)
            .seat_hand(
                Seat(0),
                &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
            )
            .seat_hand(
                Seat(1),
                &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let red_card = r.state().zones.hand(Seat(0))[0];
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Huoji,
            vec![red_card],
            vec![Seat(1)],
            CardKind::FireAttack,
        );
    }

    // 5. Lianhuan (Club Hand -> IronChain 1 & 2 targets via UseActiveSkill + Recast via UseCard)
    {
        let mut r = ScenarioBuilder::new(28205)
            .seat_general(Seat(0), GEN_PANGTONG)
            .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let club = r.state().zones.hand(Seat(0))[0];
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Lianhuan,
            vec![club],
            vec![Seat(1), Seat(2)],
            CardKind::IronChain,
        );

        // Verify legal_actions includes both Recast and 2-target IronChain
        let prompt = r.expect_prompt(Seat(0));
        let mut actions = Vec::new();
        legal_actions(r.state(), &prompt, &mut actions);
        assert!(actions.contains(&Action::UseCard {
            cards: vec![club],
            targets: vec![],
            as_card: Some(CardKind::IronChain),
            recast: true,
            skill_id: Some(SkillId::Lianhuan),
        }));
        assert!(actions.iter().any(|a| matches!(
            a,
            Action::UseCard {
                skill_id: Some(SkillId::Lianhuan),
                recast: false,
                targets,
                ..
            } if targets.len() == 2
        )));

        // Apply Lianhuan Recast: discards Club card and draws 1 without chaining anyone!
        r.act(
            Seat(0),
            Action::UseCard {
                cards: vec![club],
                targets: vec![],
                as_card: Some(CardKind::IronChain),
                recast: true,
                skill_id: Some(SkillId::Lianhuan),
            },
        );
        let _ = r.expect_prompt(Seat(0));
        assert_eq!(r.state().zones.zone_of(club), Zone::DiscardPile);
        assert_eq!(r.state().zones.hand(Seat(0)).len(), 1);
        assert!(!r.state().players[1].chained);
    }

    // 6. Qixi (Black Hand or EquipmentZone -> Dismantlement)
    {
        let mut r = ScenarioBuilder::new(28206)
            .seat_general(Seat(0), GEN_JIE_GANNING)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::QinggangSword)) // Spade Weapon
            .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
            .seat_hand(
                Seat(1),
                &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let black_hand = r.state().zones.hand(Seat(0))[0];
        let black_equip = r.state().zones.equip(Seat(0), EquipSlot::Weapon).unwrap();
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Qixi,
            vec![black_hand],
            vec![Seat(1)],
            CardKind::Dismantlement,
        );
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Qixi,
            vec![black_equip],
            vec![Seat(1)],
            CardKind::Dismantlement,
        );
    }

    // 7. Luanji (2 same-suit Hand -> ArcheryAttack; mixed-suit pair rejected on both UseCard & UseActiveSkill)
    {
        let mut r = ScenarioBuilder::new(28207)
            .seat_general(Seat(0), GEN_YUANSHAO)
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::with_suit(CardKind::Slash, Suit::Heart),
                    CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                    CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                ],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let h1 = find_hand_card_suit(r.state(), Seat(0), CardKind::Slash, Suit::Heart);
        let h2 = find_hand_card_suit(r.state(), Seat(0), CardKind::Peach, Suit::Heart);
        let d1 = find_hand_card_suit(r.state(), Seat(0), CardKind::Jink, Suit::Diamond);
        assert_play_conversion_parity(
            *r.state(),
            SkillId::Luanji,
            vec![h1, h2],
            vec![],
            CardKind::ArcheryAttack,
        );
        let prompt = current_prompt(r.state()).unwrap();
        for bad in [
            Action::UseCard {
                cards: vec![h1, d1],
                targets: vec![],
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            },
            Action::UseActiveSkill {
                skill_id: SkillId::Luanji,
                cards: vec![h1, d1],
                targets: vec![],
                option: None,
            },
        ] {
            assert!(
                matches!(
                    validate_action(r.state(), &prompt, &bad),
                    Err(ActionError::InvalidCardSelection(_))
                ),
                "Luanji must reject mixed-suit pair: {bad:?}"
            );
        }
    }

    // 8. Jijiu outside-own-Turn restriction:
    //    (a) Own turn: Hua Tuo takes self-FireAttack damage to 0 HP -> Dying -> Jijiu MUST be rejected!
    //    (b) Other's turn: Seat(0) Slashes 1-HP Hua Tuo -> Dying -> Jijiu with Red Equip succeeds!
    {
        let mut r_own = ScenarioBuilder::new(28208)
            .seat_general(Seat(0), GEN_HUATUO)
            .seat_hp(Seat(0), 1, 3)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu)) // Red equip
            .seat_hand(
                Seat(0),
                &[
                    CardSpec::kind(CardKind::FireAttack),
                    CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                ],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let fa = find_hand_card(r_own.state(), Seat(0), CardKind::FireAttack);
        let jink = find_hand_card(r_own.state(), Seat(0), CardKind::Jink);
        let chitu = r_own
            .state()
            .zones
            .equip(Seat(0), EquipSlot::OffensiveHorse)
            .unwrap();
        r_own.act(
            Seat(0),
            Action::UseCard {
                cards: vec![fa],
                targets: vec![Seat(0)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
        let p_show = r_own.pass_until(|p| {
            p.seat == Seat(0)
                && matches!(
                    p.kind,
                    PromptKind::SelectCards {
                        reason: SelectCardsReason::FireAttackShow,
                        ..
                    }
                )
        });
        assert_eq!(p_show.seat, Seat(0));
        r_own.act(Seat(0), Action::ConfirmCards { cards: vec![jink] });
        r_own.act(Seat(0), Action::ConfirmCards { cards: vec![jink] }); // self-damage -> Dying!
        let p_dying = r_own.expect_prompt(Seat(0));
        assert!(matches!(p_dying.kind, PromptKind::RespondCard { .. }));
        assert!(
            matches!(
                validate_action(
                    r_own.state(),
                    &p_dying,
                    &Action::SubmitResponse {
                        cards: vec![chitu],
                        as_card: Some(CardKind::Peach),
                        skill_id: Some(SkillId::Jijiu),
                    }
                ),
                Err(ActionError::InvalidSkillChoice(SkillId::Jijiu))
            ),
            "Jijiu must be rejected during Hua Tuo's own Turn"
        );
        let mut actions = Vec::new();
        legal_actions(r_own.state(), &p_dying, &mut actions);
        assert!(
            !actions.iter().any(|a| matches!(
                a,
                Action::SubmitResponse {
                    skill_id: Some(SkillId::Jijiu),
                    ..
                }
            )),
            "Jijiu must not be enumerated during Hua Tuo's own Turn"
        );

        // Outside own turn: Seat(0) Slashes 1-HP Hua Tuo (Seat 1) -> Hua Tuo rescues with Red Equip!
        let mut r_other = ScenarioBuilder::new(28209)
            .seat_general(Seat(1), GEN_HUATUO)
            .seat_hp(Seat(1), 1, 3)
            .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu)) // Red equip
            .seat_hand(
                Seat(0),
                &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let slash = find_hand_card(r_other.state(), Seat(0), CardKind::Slash);
        let chitu = r_other
            .state()
            .zones
            .equip(Seat(1), EquipSlot::OffensiveHorse)
            .unwrap();
        r_other.act(
            Seat(0),
            Action::UseCard {
                cards: vec![slash],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
        let p_dying = r_other.pass_until(|p| {
            p.seat == Seat(1)
                && matches!(
                    p.kind,
                    PromptKind::RespondCard {
                        dying_ctx: Some(_),
                        ..
                    }
                )
        });
        assert!(matches!(p_dying.kind, PromptKind::RespondCard { .. }));
        r_other.act(
            Seat(1),
            Action::SubmitResponse {
                cards: vec![chitu],
                as_card: Some(CardKind::Peach),
                skill_id: Some(SkillId::Jijiu),
            },
        );
        let _ = r_other.expect_prompt(Seat(0));
        assert_eq!(r_other.state().players[1].hp, 1);
        assert_eq!(r_other.state().zones.zone_of(chitu), Zone::DiscardPile);
    }

    // 9. Guose dual-mode + thin UseCard Indulgence bridge preserved intact
    {
        let mut r_use = ScenarioBuilder::new(28210)
            .seat_general(Seat(0), GEN_JIE_DAQIAO)
            .seat_hand(
                Seat(0),
                &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
            )
            .seat_judge(Seat(2), CardSpec::kind(CardKind::Indulgence), None)
            .start_at(Seat(0), Phase::Play)
            .build();
        let diamond = r_use.state().zones.hand(Seat(0))[0];
        let mut r_mode1 = ScenarioBuilder::new(28210)
            .seat_general(Seat(0), GEN_JIE_DAQIAO)
            .seat_hand(
                Seat(0),
                &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
            )
            .seat_judge(Seat(2), CardSpec::kind(CardKind::Indulgence), None)
            .start_at(Seat(0), Phase::Play)
            .build();

        // Thin UseCard bridge -> Mode 0 Indulgence + Draw 1
        r_use.act(
            Seat(0),
            Action::UseCard {
                cards: vec![diamond],
                targets: vec![Seat(1)],
                as_card: Some(CardKind::Indulgence),
                recast: false,
                skill_id: Some(SkillId::Guose),
            },
        );
        let _ = r_use.expect_prompt(Seat(0));
        assert_eq!(r_use.state().zones.judge_zone(Seat(1)).len(), 1);
        assert_eq!(r_use.state().zones.hand(Seat(0)).len(), 1); // drew 1

        // Active-skill Mode 1 -> discards Seat(2)'s Indulgence + Draw 1
        r_mode1.act(
            Seat(0),
            Action::UseActiveSkill {
                skill_id: SkillId::Guose,
                cards: vec![diamond],
                targets: vec![Seat(2)],
                option: Some(1),
            },
        );
        let _ = r_mode1.expect_prompt(Seat(0));
        assert!(r_mode1.state().zones.judge_zone(Seat(2)).is_empty());
        assert_eq!(r_mode1.state().zones.hand(Seat(0)).len(), 1); // drew 1
    }
}

#[test]
fn t2_compound_10_virtual_conversions_yijue_hand_ban_blocks_hand_allows_equip() {
    use sgs_core::{NoopSink, apply_action, current_prompt, step_until_decision};

    // Part A: Live Yijue (Black) from 界关羽 (Seat 0) onto Seat(1) equipped with Spear + 2 Hand cards.
    // Equipment skill Spear is NOT sealed by Yijue's Skill Seal, yet Yijue's Hand-ban MUST block
    // Spear's 2-Hand-card conversion during a Duel!
    let mut r_yijue = ScenarioBuilder::new(28220)
        .seat_general(Seat(0), GEN_JIE_GUANYU)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Spear))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart), // Yijue discard cost
                CardSpec::with_suit(CardKind::Duel, Suit::Spade),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Dismantlement, Suit::Spade), // Black card shown to Yijue
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let yijue_cost = find_hand_card(r_yijue.state(), Seat(0), CardKind::Peach);
    let duel = find_hand_card(r_yijue.state(), Seat(0), CardKind::Duel);
    let s1_cards = r_yijue.state().zones.hand(Seat(1)).to_vec();
    let s1_black = find_hand_card(r_yijue.state(), Seat(1), CardKind::Dismantlement);

    r_yijue.act(
        Seat(0),
        Action::UseActiveSkill {
            skill_id: SkillId::Yijue,
            cards: vec![yijue_cost],
            targets: vec![Seat(1)],
            option: None,
        },
    );
    r_yijue.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![s1_black],
        },
    );
    assert!(r_yijue.state().players[1].hand_cards_banned_until_turn_end);

    r_yijue.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let p_duel = r_yijue.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    assert!(
        matches!(
            validate_action(
                r_yijue.state(),
                &p_duel,
                &Action::SubmitResponse {
                    cards: s1_cards,
                    as_card: Some(CardKind::Slash),
                    skill_id: Some(SkillId::Spear),
                }
            ),
            Err(ActionError::InvalidCardSelection(_))
        ),
        "Yijue Hand-ban must block Spear Hand conversion even though Equipment skills are unsealed"
    );

    // Part B: Hand-ban (without Skill Seal) blocks Hand conversions while ALLOWING EquipmentZone
    // conversions for HandOrEquip skills (Wusheng, Qixi, Jijiu)!
    // B1: Wusheng (Red Hand blocked, Red EquipmentZone allowed)
    {
        let mut r = ScenarioBuilder::new(28221)
            .seat_general(Seat(0), GEN_JIE_GUANYU)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu)) // Heart equip
            .seat_hand(
                Seat(0),
                &[CardSpec::with_suit(CardKind::Jink, Suit::Diamond)],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let mut st = *r.state();
        st.players[0].hand_cards_banned_until_turn_end = true;
        let hand_red = st.zones.hand(Seat(0))[0];
        let equip_red = st.zones.equip(Seat(0), EquipSlot::OffensiveHorse).unwrap();
        let prompt = current_prompt(&st).unwrap();

        assert!(
            matches!(
                validate_action(
                    &st,
                    &prompt,
                    &Action::UseCard {
                        cards: vec![hand_red],
                        targets: vec![Seat(1)],
                        as_card: Some(CardKind::Slash),
                        recast: false,
                        skill_id: Some(SkillId::Wusheng),
                    }
                ),
                Err(ActionError::InvalidCardSelection(_))
            ),
            "Wusheng must reject Hand card under Hand-ban"
        );
        let equip_action = Action::UseActiveSkill {
            skill_id: SkillId::Wusheng,
            cards: vec![equip_red],
            targets: vec![Seat(1)],
            option: None,
        };
        validate_action(&st, &prompt, &equip_action)
            .expect("Wusheng must allow Red EquipmentZone card under Hand-ban");
        apply_action(&mut st, equip_action, &mut NoopSink).expect("apply Wusheng equip");
        let _ = step_until_decision(&mut st, &mut NoopSink);
        assert_eq!(st.zones.zone_of(equip_red), Zone::ProcessingZone);
    }

    // B2: Qixi (Black Hand blocked, Black EquipmentZone allowed)
    {
        let mut r = ScenarioBuilder::new(28222)
            .seat_general(Seat(0), GEN_JIE_GANNING)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::QinggangSword)) // Spade equip
            .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
            .seat_hand(
                Seat(1),
                &[CardSpec::with_suit(CardKind::Peach, Suit::Heart)],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let _ = r.expect_prompt(Seat(0));
        let mut st = *r.state();
        st.players[0].hand_cards_banned_until_turn_end = true;
        let hand_blk = st.zones.hand(Seat(0))[0];
        let equip_blk = st.zones.equip(Seat(0), EquipSlot::Weapon).unwrap();
        let prompt = current_prompt(&st).unwrap();

        assert!(
            matches!(
                validate_action(
                    &st,
                    &prompt,
                    &Action::UseCard {
                        cards: vec![hand_blk],
                        targets: vec![Seat(1)],
                        as_card: Some(CardKind::Dismantlement),
                        recast: false,
                        skill_id: Some(SkillId::Qixi),
                    }
                ),
                Err(ActionError::InvalidCardSelection(_))
            ),
            "Qixi must reject Hand card under Hand-ban"
        );
        validate_action(
            &st,
            &prompt,
            &Action::UseActiveSkill {
                skill_id: SkillId::Qixi,
                cards: vec![equip_blk],
                targets: vec![Seat(1)],
                option: None,
            },
        )
        .expect("Qixi must allow Black EquipmentZone card under Hand-ban");
    }

    // B3: Jijiu outside own turn (Red Hand blocked, Red EquipmentZone allowed under Hand-ban)
    {
        let mut r = ScenarioBuilder::new(28223)
            .seat_general(Seat(1), GEN_HUATUO)
            .seat_hp(Seat(1), 1, 3)
            .seat_equip(Seat(1), CardSpec::kind(CardKind::Chitu)) // Red equip
            .seat_hand(
                Seat(1),
                &[CardSpec::with_suit(CardKind::Slash, Suit::Heart)],
            )
            .seat_hand(
                Seat(0),
                &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
            )
            .start_at(Seat(0), Phase::Play)
            .build();
        let slash = find_hand_card(r.state(), Seat(0), CardKind::Slash);
        r.act(
            Seat(0),
            Action::UseCard {
                cards: vec![slash],
                targets: vec![Seat(1)],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
        let _ = r.pass_until(|p| {
            p.seat == Seat(1)
                && matches!(
                    p.kind,
                    PromptKind::RespondCard {
                        dying_ctx: Some(_),
                        ..
                    }
                )
        });
        let mut st = *r.state();
        st.players[1].hand_cards_banned_until_turn_end = true;
        let hand_red = st.zones.hand(Seat(1))[0];
        let equip_red = st.zones.equip(Seat(1), EquipSlot::OffensiveHorse).unwrap();
        let prompt = current_prompt(&st).unwrap();

        assert!(
            matches!(
                validate_action(
                    &st,
                    &prompt,
                    &Action::SubmitResponse {
                        cards: vec![hand_red],
                        as_card: Some(CardKind::Peach),
                        skill_id: Some(SkillId::Jijiu),
                    }
                ),
                Err(ActionError::InvalidCardSelection(_))
            ),
            "Jijiu must reject Red Hand card under Hand-ban"
        );
        let equip_rescue = Action::SubmitResponse {
            cards: vec![equip_red],
            as_card: Some(CardKind::Peach),
            skill_id: Some(SkillId::Jijiu),
        };
        validate_action(&st, &prompt, &equip_rescue)
            .expect("Jijiu must allow Red EquipmentZone card under Hand-ban");
        apply_action(&mut st, equip_rescue, &mut NoopSink).expect("apply Jijiu equip rescue");
        let _ = step_until_decision(&mut st, &mut NoopSink);
        assert_eq!(st.players[1].hp, 1);
    }
}
