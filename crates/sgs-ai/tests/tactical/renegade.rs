use sgs_core::{
    Action, CardKind, CardSpec, GeneralId, Phase, PromptKind, Role, ScenarioBuilder, Seat,
};

use super::harness::{
    PreparedPuzzle, RedLine, TacticalCategory, TacticalPuzzle, TacticalSession, apply_roles,
};
use super::predicates::{ActionPredicate, TargetMatcher};

pub fn puzzles() -> Vec<TacticalPuzzle> {
    vec![
        TacticalPuzzle {
            id: "ren_01_anti_kingmaking_save_dying_lord_red_line",
            category: TacticalCategory::RenegadeControl,
            title: "内奸防 Kingmaking：反贼存活时有【桃】必救濒死主公",
            tactical_intent: "反贼仍存活的情况下主公被打入濒死，若内奸放弃救主将直接送反贼获胜；内奸必须交【桃】保主公。",
            red_line: Some(RedLine::RenegadeAntiKingmaking),
            canonical_seed: 53_001,
            acceptable: ActionPredicate::SubmitResponseKind(vec![CardKind::Peach]),
            forbidden: ActionPredicate::Pass,
            setup: setup_ren_01_anti_kingmaking_save_dying_lord,
        },
        TacticalPuzzle {
            id: "ren_02_do_not_kill_1hp_lord_while_rebels_alive",
            category: TacticalCategory::RenegadeControl,
            title: "内奸出牌阶段绝不补刀 1 血主公送反贼胜利",
            tactical_intent: "仍有两名反贼存活且主公仅剩 1 血空手，内奸绝不能出【杀】击杀主公造成 Kingmaking，而应转火反贼。",
            red_line: None,
            canonical_seed: 53_002,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::OneOf(vec![Seat(5), Seat(6)]),
            },
            forbidden: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(0)),
            },
            setup: setup_ren_02_do_not_kill_1hp_lord,
        },
        TacticalPuzzle {
            id: "ren_03_finish_last_rebel_to_enter_1v1",
            category: TacticalCategory::RenegadeControl,
            title: "内奸收割最后 1 血反贼拿三牌稳进主内单挑",
            tactical_intent: "双忠与三反均阵亡、仅剩主/反/内三人时，满血内奸应果断收割 1 血空手反贼拿 3 牌奖赏进入优势 1v1。",
            red_line: None,
            canonical_seed: 53_003,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(6)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(0)),
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_ren_03_finish_last_rebel,
        },
        TacticalPuzzle {
            id: "ren_04_phase_b_1v1_lethal_on_lord",
            category: TacticalCategory::RenegadeControl,
            title: "内奸主内单挑阶段果断斩杀 1 血空手主公",
            tactical_intent: "其余六名角色均已阵亡进入纯 1v1 终局，面对 1 血空手无防具主公，内奸必须直接出【杀】夺冠。",
            red_line: None,
            canonical_seed: 53_004,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(0)),
            },
            forbidden: ActionPredicate::EndPlayPhase,
            setup: setup_ren_04_phase_b_1v1_lethal,
        },
        TacticalPuzzle {
            id: "ren_05_cull_loyalist_when_lord_team_dominates",
            category: TacticalCategory::RenegadeControl,
            title: "内奸控场平衡：主忠大优时压制残血忠臣而非收割最后反贼",
            tactical_intent: "三反已死、主公与双忠均在场时，若内奸补刀最后 1 血反贼将陷入 1v3 绝境；应优先削弱残血忠臣维持均势。",
            red_line: None,
            canonical_seed: 53_005,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::OneOf(vec![Seat(1), Seat(2), Seat(0)]),
            },
            forbidden: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(6)),
            },
            setup: setup_ren_05_cull_loyalist_when_lord_dominates,
        },
        TacticalPuzzle {
            id: "ren_06_cull_rebel_when_rebels_dominate",
            category: TacticalCategory::RenegadeControl,
            title: "内奸控场平衡：双忠已死反贼大优时果断收割残血反贼保主",
            tactical_intent: "双忠均已阵亡且三名反贼围攻 2 血主公时，内奸必须收割 1 血反贼拿奖赏并帮主公减压，绝不能补刀主公。",
            red_line: None,
            canonical_seed: 53_006,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::OneOf(vec![Seat(4), Seat(5), Seat(6)]),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(0)),
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_ren_06_cull_rebel_when_rebels_dominate,
        },
        TacticalPuzzle {
            id: "ren_07_do_not_save_loyalist_when_lord_safe",
            category: TacticalCategory::RenegadeControl,
            title: "内奸控场：主公健康时绝不交【桃】救濒死忠臣",
            tactical_intent: "主公仍有 4 血非常安全，最后明反击杀 1 血忠臣进入濒死时，内奸应留【桃】放任忠臣阵亡以切入 1v1v1。",
            red_line: None,
            canonical_seed: 53_007,
            acceptable: ActionPredicate::Pass,
            forbidden: ActionPredicate::SubmitResponseKind(vec![CardKind::Peach]),
            setup: setup_ren_07_do_not_save_loyalist,
        },
    ]
}

fn setup_ren_01_anti_kingmaking_save_dying_lord() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(53_001),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11)) // Dead Loyalist
    .seat_general(Seat(2), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(3), GeneralId(18)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(5), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(10)) // Last alive Rebel Zhang Fei
    .seat_general(Seat(7), GeneralId(20)) // Active Renegade Zhou Yu
    .enable_all_general_skills()
    .seat_dead(Seat(1))
    .seat_dead(Seat(2))
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_hp(Seat(0), 1, 5)
    .seat_hp(Seat(6), 2, 4)
    .seat_hp(Seat(7), 3, 3)
    .seat_hand(Seat(0), &[])
    .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(
        Seat(7),
        &[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Last Rebel Seat(6) Slashes 1-HP Lord Seat(0) into Dying!
    session.use_card(Seat(6), CardKind::Slash, vec![Seat(0)]);
    session.finish_at_prompt(Seat(7), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(ref ctx),
                ..
            } if ctx.dying_seat == Seat(0)
        )
    })
}

fn setup_ren_02_do_not_kill_1hp_lord() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(53_002),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11)) // Dead Loyalist
    .seat_general(Seat(2), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(3), GeneralId(18)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(5), GeneralId(19)) // 1-HP Rebel
    .seat_general(Seat(6), GeneralId(10)) // 2-HP Rebel
    .seat_general(Seat(7), GeneralId(9)) // Active Renegade Guan Yu
    .enable_all_general_skills()
    .seat_dead(Seat(1))
    .seat_dead(Seat(2))
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_hp(Seat(0), 2, 5)
    .seat_hp(Seat(5), 1, 4)
    .seat_hp(Seat(6), 2, 4)
    .seat_hp(Seat(7), 4, 4)
    .seat_hand(Seat(0), &[])
    .seat_hand(Seat(5), &[])
    .seat_equip(Seat(6), CardSpec::kind(CardKind::Spear))
    .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Slash)])
    .seat_equip(Seat(7), CardSpec::kind(CardKind::QinggangSword))
    .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(6) Slashes Lord Seat(0) down to 1 HP (empty hand!).
    session.use_card(Seat(6), CardKind::Slash, vec![Seat(0)]);
    session.finish_at_prompt(Seat(7), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_ren_03_finish_last_rebel() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(53_003),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11)) // Dead Loyalist
    .seat_general(Seat(2), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(3), GeneralId(18)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(5), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(10)) // Last 1-HP Rebel
    .seat_general(Seat(7), GeneralId(9)) // Active Renegade Guan Yu
    .enable_all_general_skills()
    .seat_dead(Seat(1))
    .seat_dead(Seat(2))
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_hp(Seat(0), 3, 5)
    .seat_hp(Seat(6), 1, 4)
    .seat_hp(Seat(7), 4, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(
        Seat(7),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Last Rebel Seat(6) Slashes Lord Seat(0) down to 2 HP and empties hand.
    session.use_card(Seat(6), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.finish_at_prompt(Seat(7), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_ren_04_phase_b_1v1_lethal() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(53_004),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11))
    .seat_general(Seat(2), GeneralId(2))
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(19))
    .seat_general(Seat(6), GeneralId(10))
    .seat_general(Seat(7), GeneralId(9)) // Active Renegade Guan Yu
    .enable_all_general_skills()
    .seat_dead(Seat(1))
    .seat_dead(Seat(2))
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_dead(Seat(6))
    .seat_hp(Seat(0), 1, 5)
    .seat_hp(Seat(7), 3, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Jink)])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Slash),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends last Slash on Renegade Seat(7); Renegade dodges with Jink
    // and draws [Slash, Jink] to face 1-HP empty-hand Lord in true 1v1 Phase B!
    session.use_card(Seat(0), CardKind::Slash, vec![Seat(7)]);
    let jink = session.find_hand_card(Seat(7), CardKind::Jink);
    session.act(
        Seat(7),
        Action::SubmitResponse {
            cards: vec![jink],
            as_card: None,
            skill_id: None,
        },
    );
    session.finish_at_prompt(Seat(7), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_ren_05_cull_loyalist_when_lord_dominates() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(53_005),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Healthy Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11)) // 1-HP Loyalist Zhao Yun
    .seat_general(Seat(2), GeneralId(18)) // Healthy Loyalist Gan Ning
    .seat_general(Seat(3), GeneralId(9)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(5), GeneralId(20)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(10)) // Last 1-HP Rebel Zhang Fei
    .seat_general(Seat(7), GeneralId(12)) // Active Renegade Ma Chao (Mashu, no Yijue)
    .enable_all_general_skills()
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_hp(Seat(0), 5, 5)
    .seat_hp(Seat(1), 1, 4)
    .seat_hp(Seat(2), 4, 4)
    .seat_hp(Seat(6), 1, 4)
    .seat_hp(Seat(7), 4, 4)
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .seat_hand(Seat(1), &[])
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .seat_equip(Seat(6), CardSpec::kind(CardKind::Spear))
    .seat_hand(
        Seat(6),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Duel),
        ],
    )
    .seat_equip(Seat(7), CardSpec::kind(CardKind::QinggangSword))
    .seat_equip(Seat(7), CardSpec::kind(CardKind::Chitu))
    .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Last Rebel Seat(6) Slashes and Duels Lord Seat(0) (strongly pinning Seat(6) as the
    // sole surviving Rebel -> pinning Seat(1) & Seat(2) as the 2 Loyalists!).
    session.use_card(Seat(6), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.use_card(Seat(6), CardKind::Duel, vec![Seat(0)]);
    session.finish_at_prompt(Seat(7), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_ren_06_cull_rebel_when_rebels_dominate() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(53_006),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11)) // Dead Loyalist
    .seat_general(Seat(2), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(3), GeneralId(18)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(12)) // Healthy Rebel
    .seat_general(Seat(5), GeneralId(19)) // Healthy Rebel
    .seat_general(Seat(6), GeneralId(10)) // 1-HP Rebel
    .seat_general(Seat(7), GeneralId(9)) // Active Renegade Guan Yu
    .enable_all_general_skills()
    .seat_dead(Seat(1))
    .seat_dead(Seat(2))
    .seat_dead(Seat(3))
    .seat_hp(Seat(0), 3, 5)
    .seat_hp(Seat(4), 3, 4)
    .seat_hp(Seat(5), 3, 4)
    .seat_hp(Seat(6), 1, 4)
    .seat_hp(Seat(7), 4, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(
        Seat(4),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(5),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_equip(Seat(6), CardSpec::kind(CardKind::Spear))
    .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Slash)])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(6) Slashes Lord Seat(0) down to 2 HP! Both Loyalists are already dead,
    // so Seat(4), Seat(5), Seat(6) are 100% deduced as Rebels.
    session.use_card(Seat(6), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.finish_at_prompt(Seat(7), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_ren_07_do_not_save_loyalist() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(53_007),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Healthy Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11)) // 1-HP Loyalist Zhao Yun
    .seat_general(Seat(2), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(3), GeneralId(18)) // Dead Rebel
    .seat_general(Seat(4), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(5), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(10)) // Last Rebel Zhang Fei
    .seat_general(Seat(7), GeneralId(9)) // Active Renegade Guan Yu holding Peach
    .enable_all_general_skills()
    .seat_dead(Seat(2))
    .seat_dead(Seat(3))
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_hp(Seat(0), 5, 5)
    .seat_hp(Seat(1), 1, 4)
    .seat_hp(Seat(6), 3, 4)
    .seat_hp(Seat(7), 3, 4)
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(Seat(1), &[])
    .seat_equip(Seat(6), CardSpec::kind(CardKind::Spear))
    .seat_hand(
        Seat(6),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Duel),
        ],
    )
    .seat_hand(
        Seat(7),
        &[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Last Rebel Seat(6) Slashes healthy Lord Seat(0) (exposing Seat(6) as Rebel ->
    // pinning Seat(1) as the last Loyalist!), then Duels 1-HP empty-hand Seat(1) into Dying!
    session.use_card(Seat(6), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.use_card(Seat(6), CardKind::Duel, vec![Seat(1)]);
    session.finish_at_prompt(Seat(7), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(ref ctx),
                ..
            } if ctx.dying_seat == Seat(1)
        )
    })
}
