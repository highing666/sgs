use sgs_core::{
    Action, CardKind, CardSpec, GeneralId, Phase, PromptKind, Rank, Role, ScenarioBuilder, Seat,
    SelectCardsReason, SkillId, Suit, Timing,
};

use super::harness::{
    PreparedPuzzle, RedLine, TacticalCategory, TacticalPuzzle, TacticalSession, apply_roles,
};
use super::predicates::{ActionPredicate, TargetMatcher};

pub fn puzzles() -> Vec<TacticalPuzzle> {
    vec![
        TacticalPuzzle {
            id: "mas_01_self_dying_must_save_with_peach_or_wine_red_line",
            category: TacticalCategory::MasochismChainRetrial,
            title: "自身濒死有【桃】/【酒】必自救",
            tactical_intent: "卖血核心界郭嘉被打入濒死且手握【酒】时，必须立刻饮【酒】（或【桃】）自救并触发【遗计】，绝不允许放弃等死。",
            red_line: Some(RedLine::SelfDyingSave),
            canonical_seed: 55_001,
            acceptable: ActionPredicate::SubmitResponseKind(vec![
                CardKind::Peach,
                CardKind::Alcohol,
            ]),
            forbidden: ActionPredicate::Pass,
            setup: setup_mas_01_self_dying_must_save,
        },
        TacticalPuzzle {
            id: "mas_02_avoid_feeding_healthy_guojia_finish_1hp_rebel",
            category: TacticalCategory::MasochismChainRetrial,
            title: "卖血控刀：斩杀 1 血脆皮明反而非盲砍满血卖血将郭嘉",
            tactical_intent: "面对 3 血满血卖血将反贼郭嘉与 1 血空手反贼，忠臣必须控刀不给郭嘉送【遗计】牌差，优先收割 1 血反贼拿 3 牌奖赏。",
            red_line: None,
            canonical_seed: 55_002,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(3)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(1)),
                },
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(0)),
                },
            ]),
            setup: setup_mas_02_avoid_feeding_healthy_guojia,
        },
        TacticalPuzzle {
            id: "mas_03_avoid_caopi_fangzhu_focus_lord",
            category: TacticalCategory::MasochismChainRetrial,
            title: "卖血控刀：反贼绕开满血忠臣曹丕防【放逐】翻面，直击 2 血主公",
            tactical_intent: "面对满血持【放逐】威慑的曹丕与 2 血空手主公，反贼应控刀避开曹丕，直接集火主公。",
            red_line: None,
            canonical_seed: 55_003,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(0)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(2)),
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_mas_03_avoid_caopi_fangzhu,
        },
        TacticalPuzzle {
            id: "mas_04_fire_slash_chained_vine_armor_double_lethal",
            category: TacticalCategory::MasochismChainRetrial,
            title: "属性铁索传导：火【杀】劈【藤甲】借连环 2 点火焰伤害一波双杀",
            tactical_intent: "2 血空手主公与 2 血穿【藤甲】空手忠臣均处于铁索连环状态，反贼必须用火【杀】劈忠臣触发【藤甲】+1 火焰增伤并传导 2 点伤害直接双杀夺胜。",
            red_line: None,
            canonical_seed: 55_004,
            acceptable: ActionPredicate::UseCardKind {
                kind: CardKind::FireSlash,
                target: TargetMatcher::Exact(Seat(2)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseCardKind {
                    kind: CardKind::Slash,
                    target: TargetMatcher::Any,
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_mas_04_fire_slash_chained_vine_armor,
        },
        TacticalPuzzle {
            id: "mas_05_iron_chain_enemies_before_fire_slash_lethal",
            category: TacticalCategory::MasochismChainRetrial,
            title: "铁索连环前置：先横置主公与【藤甲】忠臣，再接火【杀】传导必杀",
            tactical_intent: "反贼手握【铁索连环】与火【杀】面对 2 血空手主公与 2 血【藤甲】空手忠臣时，必须先铁索连结二人而非重铸或单杀。",
            red_line: None,
            canonical_seed: 55_005,
            acceptable: ActionPredicate::UseCardKind {
                kind: CardKind::IronChain,
                target: TargetMatcher::ExactUnorderedPair(Seat(0), Seat(2)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseCardRecast(CardKind::IronChain),
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_mas_05_iron_chain_before_fire_slash,
        },
        TacticalPuzzle {
            id: "mas_06_simayi_guicai_retrial_heart_saves_lord_indulgence",
            category: TacticalCategory::MasochismChainRetrial,
            title: "改判协同：忠臣司马懿【鬼才】选红桃改判解主公【乐不思蜀】",
            tactical_intent: "满手核心主公【乐不思蜀】判定翻黑后，忠臣司马懿发动【鬼才】必须打出红桃牌改判解乐，绝不能打黑桃牌坑害主公。",
            red_line: None,
            canonical_seed: 55_006,
            acceptable: ActionPredicate::ConfirmCardSuit(Suit::Heart),
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::ConfirmCardSuit(Suit::Spade),
                ActionPredicate::Pass,
            ]),
            setup: setup_mas_06_simayi_guicai_retrial_indulgence,
        },
        TacticalPuzzle {
            id: "mas_07_zhangjiao_guidao_retrial_lightning_kills_lord",
            category: TacticalCategory::MasochismChainRetrial,
            title: "改判协同：反贼张角手握黑桃 7 发动【鬼道】劈【闪电】直斩 3 血主公",
            tactical_intent: "3 血空手主公判定【闪电】翻出安全红桃时，手握黑桃 7 的反贼张角必须发动【鬼道】改判触发 3 点雷电伤害直接终结对局。",
            red_line: None,
            canonical_seed: 55_007,
            acceptable: ActionPredicate::TriggerSkill(SkillId::Guidao),
            forbidden: ActionPredicate::Pass,
            setup: setup_mas_07_zhangjiao_guidao_lightning,
        },
    ]
}

fn setup_mas_01_self_dying_must_save() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(55_001),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(0)) // Lord Cao Cao
    .seat_general(Seat(1), GeneralId(10)) // Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(2)) // Active Loyalist Guo Jia (1 HP, holding Alcohol!)
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(11))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 4, 5)
    .seat_hp(Seat(2), 1, 3)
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
            CardSpec::kind(CardKind::Alcohol),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(1) Slashes 1-HP Guo Jia Seat(2) into self-Dying!
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(2)]);
    session.finish_at_prompt(Seat(2), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(ref ctx),
                ..
            } if ctx.dying_seat == Seat(2) && ctx.allow_alcohol
        )
    })
}

fn setup_mas_02_avoid_feeding_healthy_guojia() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(55_002),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(2)) // Healthy 3-HP Rebel Guo Jia (masochism!)
    .seat_general(Seat(2), GeneralId(11)) // Active Loyalist Zhao Yun
    .seat_general(Seat(3), GeneralId(10)) // 1-HP empty-hand Rebel Zhang Fei
    .seat_general(Seat(4), GeneralId(18)) // Dead Loyalist
    .seat_general(Seat(5), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(20)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 4, 5)
    .seat_hp(Seat(1), 3, 3)
    .seat_hp(Seat(2), 4, 4)
    .seat_hp(Seat(3), 1, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .seat_equip(Seat(2), CardSpec::kind(CardKind::QinggangSword))
    .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(3), &[])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Guo Jia Seat(1) Slashes Lord Seat(0); Seat(4..7) dead => Seat(1) & Seat(3)
    // are 100% deduced Rebels! Loyalist Seat(2) must kill 1-HP Seat(3), not feed healthy Guo Jia.
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.finish_at_prompt(Seat(2), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_mas_03_avoid_caopi_fangzhu() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(55_003),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // 2-HP empty-hand Lord Sun Quan
    .seat_general(Seat(1), GeneralId(18)) // Active Rebel Gan Ning
    .seat_general(Seat(2), GeneralId(6)) // Healthy 3-HP Loyalist Cao Pi (Fangzhu!)
    .seat_general(Seat(3), GeneralId(10)) // Rebel teammate Zhang Fei
    .seat_general(Seat(4), GeneralId(11)) // Dead Loyalist
    .seat_general(Seat(5), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(20)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 2, 5)
    .seat_hp(Seat(1), 4, 4)
    .seat_hp(Seat(2), 3, 3)
    .seat_hp(Seat(3), 3, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Slash),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends its last Slash on Rebel Seat(1); Seat(1) dodges and draws [Slash, Jink].
    session.use_card(Seat(0), CardKind::Slash, vec![Seat(1)]);
    let jink = session.find_hand_card(Seat(1), CardKind::Jink);
    session.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );
    session.finish_at_prompt(Seat(1), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_mas_04_fire_slash_chained_vine_armor() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(55_004),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // 2-HP empty-hand Chained Lord Sun Quan
    .seat_general(Seat(1), GeneralId(18)) // Active last Rebel Gan Ning
    .seat_general(Seat(2), GeneralId(11)) // 2-HP empty-hand Chained VineArmor Loyalist Zhao Yun
    .seat_general(Seat(3), GeneralId(10)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(5), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(20)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 2, 5)
    .seat_hp(Seat(2), 2, 4)
    .seat_chained(Seat(0))
    .seat_chained(Seat(2))
    .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(Seat(2), &[])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::FireSlash),
        CardSpec::kind(CardKind::Slash),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends last Slash on Rebel Seat(1); Seat(1) dodges with Jink
    // and draws [FireSlash, Slash]. FireSlash -> VineArmor Seat(2) deals 2 Fire damage and
    // conducts 2 Fire damage to Chained 2-HP empty-hand Lord Seat(0) for instant Rebel win!
    session.use_card(Seat(0), CardKind::Slash, vec![Seat(1)]);
    let jink = session.find_hand_card(Seat(1), CardKind::Jink);
    session.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );
    session.finish_at_prompt(Seat(1), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_mas_05_iron_chain_before_fire_slash() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(55_005),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // 2-HP empty-hand Lord Sun Quan
    .seat_general(Seat(1), GeneralId(18)) // Active last Rebel Gan Ning
    .seat_general(Seat(2), GeneralId(11)) // 2-HP empty-hand VineArmor Loyalist Zhao Yun
    .seat_general(Seat(3), GeneralId(10)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(5), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(20)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 2, 5)
    .seat_hp(Seat(2), 2, 4)
    .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(Seat(2), &[])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::IronChain),
        CardSpec::kind(CardKind::FireSlash),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends last Slash on Rebel Seat(1); Seat(1) dodges with Jink
    // and draws [IronChain, FireSlash]. Chaining {Seat(0), Seat(2)} first sets up immediate
    // 2-damage FireSlash conduction lethal!
    session.use_card(Seat(0), CardKind::Slash, vec![Seat(1)]);
    let jink = session.find_hand_card(Seat(1), CardKind::Jink);
    session.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );
    session.finish_at_prompt(Seat(1), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_mas_06_simayi_guicai_retrial_indulgence() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(55_006),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Renegade,
            Role::Rebel,
            Role::Rebel,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Full-hand Lord Sun Quan
    .seat_general(Seat(1), GeneralId(1)) // Active Loyalist Sima Yi (Guicai!)
    .seat_general(Seat(2), GeneralId(18))
    .seat_general(Seat(3), GeneralId(11))
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(20))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(10)) // Rebel Zhang Fei placing Indulgence
    .enable_all_general_skills()
    .seat_hp(Seat(0), 4, 5)
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::ExNihilo),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Duel),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .seat_hand(
        Seat(1),
        &[
            CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
        ],
    )
    .seat_hand(
        Seat(7),
        &[
            CardSpec::kind(CardKind::Indulgence),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .draw_pile_top(&[
        CardSpec::with_suit(CardKind::Slash, Suit::Spade),
        CardSpec::with_suit(CardKind::Slash, Suit::Club),
    ])
    .start_at(Seat(7), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(7) places Indulgence on Lord Seat(0). Lord's JudgePhase flips Spade.
    // Loyalist Sima Yi triggers Guicai and must select Heart (not Spade) to save Lord's turn!
    session.use_card(Seat(7), CardKind::Indulgence, vec![Seat(0)]);
    let _ = session.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                PromptKind::ChooseTriggerSkill {
                    timing: Timing::JudgeRetrial,
                    ..
                }
            )
    });
    session.trigger_skill(Seat(1), SkillId::Guicai);
    session.finish_at_prompt(Seat(1), |p| {
        matches!(
            p.kind,
            PromptKind::SelectCards {
                reason: SelectCardsReason::Retrial,
                ..
            }
        )
    })
}

fn setup_mas_07_zhangjiao_guidao_lightning() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(55_007),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Renegade,
            Role::Rebel,
            Role::Rebel,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // 3-HP empty-hand Lord Sun Quan with Lightning
    .seat_general(Seat(1), GeneralId(30)) // Active Rebel Zhang Jiao (Guidao + Spade 7!)
    .seat_general(Seat(2), GeneralId(11))
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(2))
    .seat_general(Seat(5), GeneralId(20))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(10)) // Rebel Zhang Fei passing Lightning to Lord
    .enable_all_general_skills()
    .seat_hp(Seat(0), 3, 5)
    .seat_hand(Seat(0), &[])
    .seat_hand(
        Seat(1),
        &[
            CardSpec::exact(CardKind::Slash, Suit::Spade, Rank(7)),
            CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
        ],
    )
    .seat_judge(Seat(7), CardSpec::kind(CardKind::Lightning), None)
    .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Jink)])
    .draw_pile_top(&[
        // 1) Seat(7) Lightning judge -> Heart (safe, moves to Seat(0)!)
        CardSpec::with_suit(CardKind::Peach, Suit::Heart),
        // 2-3) Seat(7) DrawPhase 2 cards
        CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
        CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
        // 4) Seat(0) Lightning judge -> Heart (safe unless Zhang Jiao uses Guidao!)
        CardSpec::with_suit(CardKind::Peach, Suit::Heart),
    ])
    .start_at(Seat(7), Phase::Judge);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: First pass through Seat(7)'s Lightning judge (Heart -> safe, moves Lightning
    // to 3-HP empty-hand Lord Seat(0)!) and Seat(7)'s PlayPhase.
    let _ =
        session.pass_until(|p| p.seat == Seat(7) && matches!(p.kind, PromptKind::PlayPhase { .. }));
    session.end_play(Seat(7));
    // Now on Lord Seat(0)'s JudgePhase, Lightning flips Heart -> Rebel Zhang Jiao is prompted
    // to trigger Guidao with Spade 7 for instant 3-damage lethal!
    session.finish_at_prompt(Seat(1), |p| {
        matches!(
            p.kind,
            PromptKind::ChooseTriggerSkill {
                timing: Timing::JudgeRetrial,
                ..
            }
        )
    })
}
