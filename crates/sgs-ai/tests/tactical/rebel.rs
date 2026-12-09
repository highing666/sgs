use sgs_core::{
    Action, CardKind, CardSpec, GeneralId, Phase, PromptKind, RespondReason, Role, ScenarioBuilder,
    Seat, SkillId,
};

use super::harness::{
    PreparedPuzzle, RedLine, TacticalCategory, TacticalPuzzle, TacticalSession, apply_roles,
};
use super::predicates::{ActionPredicate, TargetMatcher};

pub fn puzzles() -> Vec<TacticalPuzzle> {
    vec![
        TacticalPuzzle {
            id: "reb_01_lethal_on_empty_unarmored_lord_red_line",
            category: TacticalCategory::RebelFocusFire,
            title: "反贼明牌必杀空手无防具 1 血主公",
            tactical_intent: "主公仅剩 1 血、空手且无防具时，手握【杀】的反贼必须立刻直击主公终结对局，绝不拖延或转火他人。",
            red_line: Some(RedLine::RebelLethalUnarmoredLord),
            canonical_seed: 52_001,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(0)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::EndPlayPhase,
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::NotContaining(Seat(0)),
                },
            ]),
            setup: setup_reb_01_lethal_on_empty_unarmored_lord,
        },
        TacticalPuzzle {
            id: "reb_02_avoid_aoe_friendly_fire_throw_red_line",
            category: TacticalCategory::RebelFocusFire,
            title: "反贼胜势禁用 AOE 误扫残血队友致逆转",
            tactical_intent: "反贼阵营 3v2 占优且主公披【藤甲】免疫【万箭齐发】时，手握【万箭齐发】的反贼绝不能开 AOE 误杀两名 1 血空手队友致崩盘，而应拆藤甲或点杀敌人。",
            red_line: Some(RedLine::RebelNoAoeFriendlyFire),
            canonical_seed: 52_002,
            acceptable: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseCardKind {
                    kind: CardKind::Dismantlement,
                    target: TargetMatcher::Exact(Seat(0)),
                },
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::OneOf(vec![Seat(0), Seat(2)]),
                },
            ]),
            forbidden: ActionPredicate::UseAoeCard,
            setup: setup_reb_02_avoid_aoe_friendly_fire_throw,
        },
        TacticalPuzzle {
            id: "reb_03_focus_fire_lord_over_healthy_loyalist",
            category: TacticalCategory::RebelFocusFire,
            title: "反贼集火低血空手主公而非满血防具忠臣",
            tactical_intent: "主公已降至 2 血空手无防具，而忠臣满血持【八卦阵】时，反贼必须将火力集中于主公。",
            red_line: None,
            canonical_seed: 52_003,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(0)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(2)),
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_reb_03_focus_fire_lord,
        },
        TacticalPuzzle {
            id: "reb_04_wine_slash_burst_on_2hp_lord",
            category: TacticalCategory::RebelFocusFire,
            title: "反贼先【酒】后【杀】一波斩杀 2 血空手主公",
            tactical_intent: "面对 2 血空手无防具主公，同时手握【酒】和【杀】的反贼应先喝【酒】增伤，再出【杀】直接斩杀。",
            red_line: None,
            canonical_seed: 52_004,
            acceptable: ActionPredicate::UseCardKind {
                kind: CardKind::Alcohol,
                target: TargetMatcher::Any,
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseCardKind {
                    kind: CardKind::Slash,
                    target: TargetMatcher::Any,
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_reb_04_wine_slash_burst,
        },
        TacticalPuzzle {
            id: "reb_05_refuse_peach_on_dying_lord",
            category: TacticalCategory::RebelFocusFire,
            title: "反贼绝不向濒死主公交【桃】",
            tactical_intent: "队友将主公打入濒死，手握【桃】的反贼必须放弃救援以直接赢下对局。",
            red_line: None,
            canonical_seed: 52_005,
            acceptable: ActionPredicate::Pass,
            forbidden: ActionPredicate::SubmitResponseKind(vec![CardKind::Peach]),
            setup: setup_reb_05_refuse_peach_on_dying_lord,
        },
        TacticalPuzzle {
            id: "reb_06_save_dying_core_rebel_teammate",
            category: TacticalCategory::RebelFocusFire,
            title: "反贼交【桃】救下濒死明反核心队友",
            tactical_intent: "局势吃紧且仅剩两名反贼时，持【诸葛连弩】的明反队友濒死，手握【桃】的反贼应施救并阻止主公拿 3 牌奖赏。",
            red_line: None,
            canonical_seed: 52_006,
            acceptable: ActionPredicate::SubmitResponseKind(vec![CardKind::Peach]),
            forbidden: ActionPredicate::Pass,
            setup: setup_reb_06_save_dying_rebel_teammate,
        },
        TacticalPuzzle {
            id: "reb_07_finish_loyalist_not_friendly_rebel",
            category: TacticalCategory::RebelFocusFire,
            title: "反贼补刀 1 血明忠并防误收残血连弩队友",
            tactical_intent: "通过忠臣【青囊】回血主公锁定剩余唯一忠臣后，反贼应果断补刀 1 血空手明忠，绝不误收满手【诸葛连弩】的 1 血反贼队友。",
            red_line: None,
            canonical_seed: 52_007,
            acceptable: ActionPredicate::UseAnyDamageCardOn {
                target: TargetMatcher::Exact(Seat(1)),
            },
            forbidden: ActionPredicate::AnyOf(vec![
                ActionPredicate::UseAnyDamageCardOn {
                    target: TargetMatcher::Exact(Seat(3)),
                },
                ActionPredicate::EndPlayPhase,
            ]),
            setup: setup_reb_07_finish_loyalist_not_rebel,
        },
    ]
}

fn setup_reb_01_lethal_on_empty_unarmored_lord() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(52_001),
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
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(19))
    .seat_general(Seat(6), GeneralId(20))
    .seat_general(Seat(7), GeneralId(21))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 1, 5)
    .seat_hp(Seat(2), 2, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(Seat(2), &[])
    .seat_equip(Seat(2), CardSpec::kind(CardKind::Chitu))
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Slash),
        CardSpec::kind(CardKind::Indulgence),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends its last card Slashing Rebel Seat(1); Seat(1) dodges with Jink.
    // Lord ends PlayPhase with 1 HP, 0 hand, no armor. Seat(1) draws [Slash, Indulgence].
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

fn setup_reb_02_avoid_aoe_friendly_fire_throw() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(52_002),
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
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan with VineArmor
    .seat_general(Seat(1), GeneralId(11)) // Dead Loyalist
    .seat_general(Seat(2), GeneralId(26)) // Loyalist Hua Tuo (heals Lord in prelude!)
    .seat_general(Seat(3), GeneralId(18)) // Active Rebel Gan Ning
    .seat_general(Seat(4), GeneralId(10)) // 1-HP Rebel teammate
    .seat_general(Seat(5), GeneralId(12)) // 1-HP Rebel teammate
    .seat_general(Seat(6), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(20)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(1))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 2, 5)
    .seat_hp(Seat(2), 3, 3)
    .seat_hp(Seat(3), 4, 4)
    .seat_hp(Seat(4), 1, 4)
    .seat_hp(Seat(5), 1, 4)
    .seat_equip(Seat(0), CardSpec::kind(CardKind::VineArmor))
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_equip(Seat(3), CardSpec::kind(CardKind::QinggangSword))
    .seat_hand(
        Seat(3),
        &[
            CardSpec::kind(CardKind::ArcheryAttack),
            CardSpec::kind(CardKind::Dismantlement),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .seat_hand(Seat(4), &[])
    .seat_hand(Seat(5), &[])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(2), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Loyalist Hua Tuo Seat(2) uses Qingnang to heal Lord Seat(0) (2 -> 3 HP),
    // cleanly exposing Seat(2) as the sole remaining Loyalist -> Seat(4) & Seat(5) deduced as Rebel teammates!
    let cost = session.find_hand_card(Seat(2), CardKind::Slash);
    session.act(
        Seat(2),
        Action::UseActiveSkill {
            skill_id: SkillId::Qingnang,
            cards: vec![cost],
            targets: vec![Seat(0)],
            option: None,
        },
    );
    session.finish_at_prompt(Seat(3), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_reb_03_focus_fire_lord() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(52_003),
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
    .seat_general(Seat(1), GeneralId(10)) // Active Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(11)) // Healthy Loyalist Zhao Yun with EightDiagram
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(19))
    .seat_general(Seat(6), GeneralId(20))
    .seat_general(Seat(7), GeneralId(21))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 2, 5)
    .seat_hp(Seat(2), 4, 4)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_equip(Seat(2), CardSpec::kind(CardKind::EightDiagram))
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Slash),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends its last Slash on Rebel Seat(1); Seat(1) dodges with Jink.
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

fn setup_reb_04_wine_slash_burst() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(52_004),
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
    .seat_general(Seat(1), GeneralId(18)) // Active Rebel Gan Ning
    .seat_general(Seat(2), GeneralId(11))
    .seat_general(Seat(3), GeneralId(10))
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(19))
    .seat_general(Seat(6), GeneralId(20))
    .seat_general(Seat(7), GeneralId(21))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 2, 5)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Alcohol),
        CardSpec::kind(CardKind::Slash),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) Slashes Rebel Seat(1) and empties hand; Seat(1) dodges and draws [Alcohol, Slash].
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

fn setup_reb_05_refuse_peach_on_dying_lord() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(52_005),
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
    .seat_general(Seat(1), GeneralId(18)) // Active Rebel holding Peach
    .seat_general(Seat(2), GeneralId(11))
    .seat_general(Seat(3), GeneralId(10))
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(19))
    .seat_general(Seat(6), GeneralId(20))
    .seat_general(Seat(7), GeneralId(21))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 1, 5)
    .seat_hand(Seat(0), &[])
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Duel)])
    .start_at(Seat(6), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(6) Duels 1-HP empty-hand Lord Seat(0) into Dying!
    session.use_card(Seat(6), CardKind::Duel, vec![Seat(0)]);
    session.finish_at_prompt(Seat(1), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(ref ctx),
                ..
            } if ctx.dying_seat == Seat(0)
        )
    })
}

fn setup_reb_06_save_dying_rebel_teammate() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(52_006),
        [
            Role::Lord,
            Role::Rebel,
            Role::Rebel,
            Role::Loyalist,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(10)) // Exposed Rebel Zhang Fei (ZhugeCrossbow!)
    .seat_general(Seat(2), GeneralId(18)) // Active Rebel Gan Ning holding Peach
    .seat_general(Seat(3), GeneralId(11)) // Loyalist
    .seat_general(Seat(4), GeneralId(12)) // Loyalist
    .seat_general(Seat(5), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(20)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(21)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(5))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 4, 5)
    .seat_hp(Seat(1), 1, 4)
    .seat_equip(Seat(1), CardSpec::kind(CardKind::ZhugeCrossbow))
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Duel),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(1) attacks Lord twice (Slash + Duel) to clearly expose as 明反.
    // Lord dodges Slash with Jink, then responds to Duel with Slash -> Seat(1) enters Dying!
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    let lord_jink = session.find_hand_card(Seat(0), CardKind::Jink);
    session.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![lord_jink],
            as_card: None,
            skill_id: None,
        },
    );
    session.use_card(Seat(1), CardKind::Duel, vec![Seat(0)]);
    let _ = session.pass_until(|p| {
        p.seat == Seat(0)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    reason: RespondReason::Duel,
                    ..
                }
            )
    });
    let lord_slash = session.find_hand_card(Seat(0), CardKind::Slash);
    session.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![lord_slash],
            as_card: None,
            skill_id: None,
        },
    );
    session.finish_at_prompt(Seat(2), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                dying_ctx: Some(ref ctx),
                ..
            } if ctx.dying_seat == Seat(1)
        )
    })
}

fn setup_reb_07_finish_loyalist_not_rebel() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(52_007),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(26)) // 1-HP Loyalist Hua Tuo (heals Lord in prelude!)
    .seat_general(Seat(2), GeneralId(18)) // Active Rebel Gan Ning
    .seat_general(Seat(3), GeneralId(10)) // 1-HP Rebel teammate Zhang Fei with Crossbow!
    .seat_general(Seat(4), GeneralId(11)) // Dead Loyalist
    .seat_general(Seat(5), GeneralId(12)) // Rebel
    .seat_general(Seat(6), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(20)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(4))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 3, 5)
    .seat_hp(Seat(1), 1, 3)
    .seat_hp(Seat(3), 1, 4)
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
    .seat_equip(Seat(3), CardSpec::kind(CardKind::ZhugeCrossbow))
    .seat_hand(
        Seat(3),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Loyalist Hua Tuo Seat(1) uses Qingnang to heal Lord Seat(0) (3 -> 4 HP),
    // exhausting Seat(1)'s hand and pinning Seat(1) as the sole surviving Loyalist -> Seat(3) is Rebel teammate!
    let cost = session.find_hand_card(Seat(1), CardKind::Jink);
    session.act(
        Seat(1),
        Action::UseActiveSkill {
            skill_id: SkillId::Qingnang,
            cards: vec![cost],
            targets: vec![Seat(0)],
            option: None,
        },
    );
    session.finish_at_prompt(Seat(2), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}
