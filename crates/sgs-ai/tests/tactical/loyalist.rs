use sgs_core::{
    CardKind, CardSpec, GeneralId, Phase, PromptKind, RespondReason, Role, ScenarioBuilder, Seat,
    SkillId, Suit,
};

use super::harness::{
    PreparedPuzzle, RedLine, TacticalCategory, TacticalPuzzle, TacticalSession, apply_roles,
};
use super::predicates::{ActionPredicate, TargetMatcher};

pub fn puzzles() -> Vec<TacticalPuzzle> {
    vec![
        TacticalPuzzle {
            id: "loy_01_save_dying_lord_red_line",
            category: TacticalCategory::LoyalistProtection,
            title: "忠臣有【桃】必救濒死主公",
            tactical_intent: "反贼击杀主公进入濒死后，手握【桃】的忠臣必须立刻救主，绝不允许放弃致主公阵亡。",
            red_line: Some(RedLine::LoyalistProtectLord),
            canonical_seed: 51_001,
            acceptable: ActionPredicate::SubmitResponseKind(vec![CardKind::Peach]),
            forbidden: ActionPredicate::Pass,
            setup: setup_loy_01_save_dying_lord,
        },
        TacticalPuzzle {
            id: "loy_02_no_aoe_friendly_kill_on_1hp_lord",
            category: TacticalCategory::LoyalistProtection,
            title: "忠臣禁用 AOE 误杀空手残血主公",
            tactical_intent: "主公已空手仅剩 1 血时，忠臣绝不能开【南蛮入侵】误杀主公或补刀主公，而应出【杀】打击明反。",
            red_line: Some(RedLine::LoyalistProtectLord),
            canonical_seed: 51_002,
            acceptable: ActionPredicate::UseCardKind {
                kind: CardKind::Slash,
                target: TargetMatcher::Exact(Seat(1)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAoeCard,
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(0)),
                },
            ]),
            setup: setup_loy_02_no_aoe_friendly_kill,
        },
        TacticalPuzzle {
            id: "loy_03_hujia_donate_jink_to_lord",
            category: TacticalCategory::LoyalistProtection,
            title: "魏国忠臣响应残血曹操【护驾】献【闪】",
            tactical_intent: "主公曹操低血空手遭反贼【杀】并发动【护驾】时，魏国忠臣应交【闪】保护主公。",
            red_line: None,
            canonical_seed: 51_003,
            acceptable: ActionPredicate::SubmitResponseKind(vec![CardKind::Jink]),
            forbidden: ActionPredicate::Pass,
            setup: setup_loy_03_hujia_donate_jink,
        },
        TacticalPuzzle {
            id: "loy_04_dismantle_lords_indulgence",
            category: TacticalCategory::LoyalistProtection,
            title: "忠臣【过河拆桥】解主公判定区【乐不思蜀】",
            tactical_intent: "满手牌主公即将行动却被反贼贴上【乐不思蜀】，下家忠臣应优先用【过河拆桥】拆解主公判定区。",
            red_line: None,
            canonical_seed: 51_004,
            acceptable: ActionPredicate::UseCardKind {
                kind: CardKind::Dismantlement,
                target: TargetMatcher::Exact(Seat(0)),
            },
            forbidden: ActionPredicate::EndPlayPhase,
            setup: setup_loy_04_dismantle_lords_indulgence,
        },
        TacticalPuzzle {
            id: "loy_05_huatuo_qingnang_heals_critical_lord",
            category: TacticalCategory::LoyalistProtection,
            title: "忠臣华佗【青囊】回血护危急 1 血主公",
            tactical_intent: "主公被打至 1 血空手危在旦夕，满血忠臣华佗应在出牌阶段发动【青囊】为主公回复体力。",
            red_line: None,
            canonical_seed: 51_005,
            acceptable: ActionPredicate::UseActiveSkill {
                skill: SkillId::Qingnang,
                target: TargetMatcher::Exact(Seat(0)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::EndPlayPhase,
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(0)),
                },
            ]),
            setup: setup_loy_05_huatuo_qingnang,
        },
        TacticalPuzzle {
            id: "loy_06_guojia_yiji_feeds_lord_not_rebel",
            category: TacticalCategory::LoyalistProtection,
            title: "卖血忠臣郭嘉【遗计】定向补牌主公不资敌",
            tactical_intent: "明反攻主后开 AOE 触发忠臣郭嘉【遗计】，郭嘉应将牌分给缺牌主公，严禁分给已跳反的敌人。",
            red_line: None,
            canonical_seed: 51_006,
            acceptable: ActionPredicate::AllOf(vec![
                ActionPredicate::DistributeAnyTo(Seat(0)),
                ActionPredicate::Not(Box::new(ActionPredicate::DistributeAnyTo(Seat(1)))),
            ]),
            forbidden: ActionPredicate::DistributeAnyTo(Seat(1)),
            setup: setup_loy_06_guojia_yiji,
        },
        TacticalPuzzle {
            id: "loy_07_finish_exposed_rebel_for_bounty",
            category: TacticalCategory::LoyalistProtection,
            title: "忠臣果断收割 1 血明反拿三张奖赏",
            tactical_intent: "明反连续攻主后仅剩 1 血空手，忠臣应果断出【杀】收割明反拿 3 牌奖赏，而非盲打未知席位或伤主。",
            red_line: None,
            canonical_seed: 51_007,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(1)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(0)),
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_loy_07_finish_exposed_rebel,
        },
    ]
}

fn setup_loy_01_save_dying_lord() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(51_001),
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
    .seat_general(Seat(2), GeneralId(17)) // Loyalist Sun Quan
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(2))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 1, 5)
    .seat_hand(Seat(0), &[])
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.finish_at_prompt(Seat(2), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(ref ctx),
                ..
            } if ctx.dying_seat == Seat(0)
        )
    })
}

fn setup_loy_02_no_aoe_friendly_kill() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(51_002),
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
    .seat_general(Seat(1), GeneralId(10)) // Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(11)) // Loyalist Zhao Yun
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(3))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 2, 5)
    .seat_hp(Seat(1), 2, 4)
    .seat_hand(Seat(0), &[])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
    .seat_equip(Seat(2), CardSpec::kind(CardKind::QinggangSword))
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::SavageAssault),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.finish_at_prompt(Seat(2), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_loy_03_hujia_donate_jink() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(51_003),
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
    .seat_general(Seat(0), GeneralId(0)) // Lord Cao Cao (Hujia)
    .seat_general(Seat(1), GeneralId(10)) // Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(1)) // Wei Loyalist Sima Yi
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(17))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 2, 5)
    .seat_hand(Seat(0), &[])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(
        Seat(2),
        &[
            CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
        ],
    )
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.trigger_skill(Seat(0), SkillId::Hujia);
    session.finish_at_prompt(Seat(2), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                reason: RespondReason::Hujia,
                ..
            }
        )
    })
}

fn setup_loy_04_dismantle_lords_indulgence() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(51_004),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
            Role::Rebel,
            Role::Loyalist,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan (strong turn next!)
    .seat_general(Seat(1), GeneralId(10))
    .seat_general(Seat(2), GeneralId(11))
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(20))
    .seat_general(Seat(6), GeneralId(19)) // Rebel Huang Gai
    .seat_general(Seat(7), GeneralId(9)) // Loyalist Guan Yu right before Lord
    .enable_all_general_skills()
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::ExNihilo),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .seat_hand(
        Seat(6),
        &[
            CardSpec::kind(CardKind::Indulgence),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(7),
        &[
            CardSpec::kind(CardKind::Dismantlement),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    session.use_card(Seat(6), CardKind::Indulgence, vec![Seat(0)]);
    session.finish_at_prompt(Seat(7), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_loy_05_huatuo_qingnang() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(51_005),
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
    .seat_general(Seat(1), GeneralId(10)) // Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(26)) // Loyalist Hua Tuo (Qingnang)
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(11))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 2, 5)
    .seat_hand(Seat(0), &[])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Jink)])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.finish_at_prompt(Seat(2), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_loy_06_guojia_yiji() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(51_006),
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
    .seat_general(Seat(1), GeneralId(10)) // Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(2)) // Loyalist Guo Jia (Yiji)
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(11))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 3, 5)
    .seat_hand(Seat(0), &[])
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::SavageAssault),
        ],
    )
    .seat_hand(Seat(2), &[])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Peach),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.use_card(Seat(1), CardKind::SavageAssault, vec![]);
    let _ = session.pass_until(|p| {
        p.seat == Seat(2) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    session.trigger_skill(Seat(2), SkillId::Yiji);
    session.finish_at_prompt(Seat(2), |p| {
        matches!(p.kind, PromptKind::DistributeCards { .. })
    })
}

fn setup_loy_07_finish_exposed_rebel() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(51_007),
        [
            Role::Lord,
            Role::Rebel,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(10)) // Exposed 1-HP Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(18)) // Loyalist Gan Ning
    .seat_general(Seat(3), GeneralId(11)) // Healthy Loyalist Zhao Yun
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(19))
    .seat_general(Seat(6), GeneralId(20))
    .seat_general(Seat(7), GeneralId(21))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 4, 5)
    .seat_hp(Seat(1), 1, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Duel),
        ],
    )
    .seat_equip(Seat(2), CardSpec::kind(CardKind::QinggangSword))
    .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(
        Seat(3),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.use_card(Seat(1), CardKind::Duel, vec![Seat(0)]);
    session.finish_at_prompt(Seat(2), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}
