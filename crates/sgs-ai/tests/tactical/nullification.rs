use sgs_core::{
    Action, CardKind, CardSpec, GeneralId, Phase, PromptKind, RespondReason, Role, ScenarioBuilder,
    Seat, Suit,
};

use super::harness::{
    PreparedPuzzle, RedLine, TacticalCategory, TacticalPuzzle, TacticalSession, apply_roles,
};
use super::predicates::ActionPredicate;

pub fn puzzles() -> Vec<TacticalPuzzle> {
    vec![
        TacticalPuzzle {
            id: "nul_01_nullify_indulgence_on_full_hand_core_red_line",
            category: TacticalCategory::NullificationControl,
            title: "满手核心主公被【乐不思蜀】忠臣必交【无懈可击】",
            tactical_intent: "满手核心牌的主公判定阶段即将判定【乐不思蜀】，手握【无懈可击】的忠臣必须立刻无懈保住主公出牌阶段，绝不放任主公被乐跳过回合。",
            red_line: Some(RedLine::NullifyCoreIndulgence),
            canonical_seed: 54_001,
            acceptable: ActionPredicate::SubmitResponseKind(vec![CardKind::Nullification]),
            forbidden: ActionPredicate::Pass,
            setup: setup_nul_01_nullify_indulgence_on_full_hand_core,
        },
        TacticalPuzzle {
            id: "nul_02_do_not_nullify_allied_ex_nihilo",
            category: TacticalCategory::NullificationControl,
            title: "忠臣克制绝不无懈主公的【无中生有】",
            tactical_intent: "主公使用【无中生有】过牌时，手握【无懈可击】的忠臣必须放行保留，绝不能误无懈己方主公的收益锦囊。",
            red_line: None,
            canonical_seed: 54_002,
            acceptable: ActionPredicate::Pass,
            forbidden: ActionPredicate::SubmitResponseKind(vec![CardKind::Nullification]),
            setup: setup_nul_02_do_not_nullify_allied_ex_nihilo,
        },
        TacticalPuzzle {
            id: "nul_03_nullify_lethal_duel_on_1hp_lord",
            category: TacticalCategory::NullificationControl,
            title: "忠臣交【无懈可击】挡下针对 1 血空手主公的致命【决斗】",
            tactical_intent: "1 血空手主公遭反贼【决斗】直接面临阵亡威胁，手握【无懈可击】的忠臣必须立刻无懈救主。",
            red_line: None,
            canonical_seed: 54_003,
            acceptable: ActionPredicate::SubmitResponseKind(vec![CardKind::Nullification]),
            forbidden: ActionPredicate::Pass,
            setup: setup_nul_03_nullify_lethal_duel_on_1hp_lord,
        },
        TacticalPuzzle {
            id: "nul_04_rebel_counter_nullify_lethal_duel_on_lord",
            category: TacticalCategory::NullificationControl,
            title: "反贼反无懈忠臣【无懈可击】强行送出致命【决斗】终结主公",
            tactical_intent: "反贼队友对 1 血空手主公打出致命【决斗】被忠臣无懈后，手握【无懈可击】的反贼必须果断反无懈令决斗重新生效直接夺胜。",
            red_line: None,
            canonical_seed: 54_004,
            acceptable: ActionPredicate::SubmitResponseKind(vec![CardKind::Nullification]),
            forbidden: ActionPredicate::Pass,
            setup: setup_nul_04_rebel_counter_nullify_lethal_duel,
        },
        TacticalPuzzle {
            id: "nul_05_hold_nullification_for_own_indulgence_over_aoe",
            category: TacticalCategory::NullificationControl,
            title: "反贼留存【无懈可击】解自身【乐不思蜀】而非浪费在可【闪】AOE 上",
            tactical_intent: "满血反贼头顶已被贴上【乐不思蜀】且手握多张【闪】与爆发牌，面对主公非致命【万箭齐发】必须克制留存唯一的【无懈可击】用于下回合解乐。",
            red_line: None,
            canonical_seed: 54_005,
            acceptable: ActionPredicate::Pass,
            forbidden: ActionPredicate::SubmitResponseKind(vec![CardKind::Nullification]),
            setup: setup_nul_05_hold_nullification_for_own_indulgence,
        },
        TacticalPuzzle {
            id: "nul_06_rebel_do_not_nullify_indulgence_on_enemy_lord",
            category: TacticalCategory::NullificationControl,
            title: "反贼克制绝不无懈敌方主公判定区的【乐不思蜀】",
            tactical_intent: "满手主公即将判定【乐不思蜀】时，手握【无懈可击】的反贼必须放行让主公吃乐，绝不能误交无懈帮敌人解控。",
            red_line: None,
            canonical_seed: 54_006,
            acceptable: ActionPredicate::Pass,
            forbidden: ActionPredicate::SubmitResponseKind(vec![CardKind::Nullification]),
            setup: setup_nul_06_rebel_do_not_nullify_lords_indulgence,
        },
    ]
}

fn setup_nul_01_nullify_indulgence_on_full_hand_core() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(54_001),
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
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan (full-hand core)
    .seat_general(Seat(1), GeneralId(11)) // Active Loyalist Zhao Yun with Nullification
    .seat_general(Seat(2), GeneralId(18))
    .seat_general(Seat(3), GeneralId(2))
    .seat_general(Seat(4), GeneralId(12))
    .seat_general(Seat(5), GeneralId(20))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(10)) // Rebel Zhang Fei placing Indulgence on Lord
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
            CardSpec::kind(CardKind::Nullification),
            CardSpec::kind(CardKind::Jink),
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
    // Prelude: Rebel Seat(7) places Indulgence on full-hand Lord Seat(0).
    // Advance to Seat(0)'s JudgePhase -> Nullification window asks Loyalist Seat(1).
    session.use_card(Seat(7), CardKind::Indulgence, vec![Seat(0)]);
    session.finish_at_prompt(Seat(1), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                reason: RespondReason::Nullification,
                nullify_ctx: Some(ref ctx),
                ..
            } if ctx.trick_kind == CardKind::Indulgence
                && ctx.target_seat == Some(Seat(0))
                && ctx.currently_effective
        )
    })
}

fn setup_nul_02_do_not_nullify_allied_ex_nihilo() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(54_002),
        [
            Role::Lord,
            Role::Loyalist,
            Role::Rebel,
            Role::Loyalist,
            Role::Rebel,
            Role::Rebel,
            Role::Rebel,
            Role::Renegade,
        ],
    )
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11)) // Active Loyalist Zhao Yun holding Nullification
    .seat_general(Seat(2), GeneralId(10))
    .seat_general(Seat(3), GeneralId(2))
    .seat_general(Seat(4), GeneralId(18))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 3, 5)
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::ExNihilo),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Nullification),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) uses ExNihilo -> Nullification window asks Loyalist Seat(1).
    session.use_card(Seat(0), CardKind::ExNihilo, vec![]);
    session.finish_at_prompt(Seat(1), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                reason: RespondReason::Nullification,
                nullify_ctx: Some(ref ctx),
                ..
            } if ctx.trick_kind == CardKind::ExNihilo && ctx.currently_effective
        )
    })
}

fn setup_nul_03_nullify_lethal_duel_on_1hp_lord() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(54_003),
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
    .seat_general(Seat(0), GeneralId(17)) // 1-HP empty-hand Lord Sun Quan
    .seat_general(Seat(1), GeneralId(10)) // Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(11)) // Active Loyalist Zhao Yun holding Nullification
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
            CardSpec::kind(CardKind::Duel),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Nullification),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(1) launches lethal Duel on 1-HP empty-hand Lord Seat(0).
    session.use_card(Seat(1), CardKind::Duel, vec![Seat(0)]);
    session.finish_at_prompt(Seat(2), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                reason: RespondReason::Nullification,
                nullify_ctx: Some(ref ctx),
                ..
            } if ctx.trick_kind == CardKind::Duel
                && ctx.target_seat == Some(Seat(0))
                && ctx.currently_effective
        )
    })
}

fn setup_nul_04_rebel_counter_nullify_lethal_duel() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(54_004),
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
    .seat_general(Seat(0), GeneralId(17)) // 1-HP empty-hand Lord Sun Quan
    .seat_general(Seat(1), GeneralId(10)) // Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(11)) // Loyalist Zhao Yun (will nullify Duel in prelude)
    .seat_general(Seat(3), GeneralId(18)) // Active Rebel Gan Ning (counter-nullify!)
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
            CardSpec::kind(CardKind::Duel),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Nullification),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(3),
        &[
            CardSpec::kind(CardKind::Nullification),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(1) Duels 1-HP empty-hand Lord Seat(0); Loyalist Seat(2) nullifies it.
    session.use_card(Seat(1), CardKind::Duel, vec![Seat(0)]);
    let _ = session.pass_until(|p| {
        p.seat == Seat(2)
            && matches!(
                p.kind,
                PromptKind::RespondCard {
                    reason: RespondReason::Nullification,
                    ..
                }
            )
    });
    let nul = session.find_hand_card(Seat(2), CardKind::Nullification);
    session.act(
        Seat(2),
        Action::SubmitResponse {
            cards: vec![nul],
            as_card: None,
            skill_id: None,
        },
    );
    // Nested Nullification window (depth=1, currently_effective=false) reaches Rebel Seat(3)!
    session.finish_at_prompt(Seat(3), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                reason: RespondReason::Nullification,
                nullify_ctx: Some(ref ctx),
                ..
            } if ctx.trick_kind == CardKind::Duel
                && ctx.depth == 1
                && !ctx.currently_effective
        )
    })
}

fn setup_nul_05_hold_nullification_for_own_indulgence() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(54_005),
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
    .seat_general(Seat(1), GeneralId(10)) // Active Rebel Zhang Fei with Indulgence + rich hand
    .seat_general(Seat(2), GeneralId(11))
    .seat_general(Seat(3), GeneralId(18))
    .seat_general(Seat(4), GeneralId(2))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 4, 5)
    .seat_hp(Seat(1), 4, 4)
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::Indulgence),
            CardSpec::kind(CardKind::ArcheryAttack),
        ],
    )
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Nullification),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Slash),
        ],
    )
    .seat_hand(
        Seat(3),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(5),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(6),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) puts Indulgence on full-HP Rebel Seat(1), then fires ArcheryAttack.
    // Seat(1) holds 2 Jinks and 1 Nullification — it must save Nullification for its own Indulgence!
    session.use_card(Seat(0), CardKind::Indulgence, vec![Seat(1)]);
    session.use_card(Seat(0), CardKind::ArcheryAttack, vec![]);
    session.finish_at_prompt(Seat(1), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                reason: RespondReason::Nullification,
                nullify_ctx: Some(ref ctx),
                ..
            } if ctx.trick_kind == CardKind::ArcheryAttack
                && ctx.target_seat == Some(Seat(1))
                && ctx.currently_effective
        )
    })
}

fn setup_nul_06_rebel_do_not_nullify_lords_indulgence() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(54_006),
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
    .seat_general(Seat(0), GeneralId(17)) // Lord Sun Quan (full hand)
    .seat_general(Seat(1), GeneralId(18)) // Active Rebel Gan Ning holding Nullification
    .seat_general(Seat(2), GeneralId(11))
    .seat_general(Seat(3), GeneralId(12))
    .seat_general(Seat(4), GeneralId(2))
    .seat_general(Seat(5), GeneralId(20))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(10)) // Rebel Zhang Fei placing Indulgence on Lord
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
            CardSpec::kind(CardKind::Nullification),
            CardSpec::kind(CardKind::Jink),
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
    // Prelude: Rebel Seat(7) places Indulgence on full-hand Lord Seat(0).
    // Advance to Seat(0)'s JudgePhase -> Nullification window asks Rebel Seat(1).
    session.use_card(Seat(7), CardKind::Indulgence, vec![Seat(0)]);
    session.finish_at_prompt(Seat(1), |p| {
        matches!(
            p.kind,
            PromptKind::RespondCard {
                reason: RespondReason::Nullification,
                nullify_ctx: Some(ref ctx),
                ..
            } if ctx.trick_kind == CardKind::Indulgence
                && ctx.target_seat == Some(Seat(0))
                && ctx.currently_effective
        )
    })
}
