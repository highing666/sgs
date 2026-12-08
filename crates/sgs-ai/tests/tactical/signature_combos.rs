use sgs_core::{
    Action, CardKind, CardSpec, GeneralId, Phase, PromptKind, Role, ScenarioBuilder, Seat, SkillId,
    Suit, Timing,
};

use super::harness::{
    PreparedPuzzle, TacticalCategory, TacticalPuzzle, TacticalSession, apply_roles,
};
use super::predicates::{ActionPredicate, TargetMatcher};

pub fn puzzles() -> Vec<TacticalPuzzle> {
    vec![
        TacticalPuzzle {
            id: "sig_01_diaochan_lijian_finishes_1hp_lord",
            category: TacticalCategory::SignatureCombos,
            title: "界貂蝉【离间】无视距离令 1 血空手主公先出【杀】直接斩杀",
            tactical_intent: "反贼界貂蝉无【杀】且距离主公为 2 时，必须发动【离间】令 1 血空手主公作为先响应方承受【决斗】直接终结对局。",
            red_line: false,
            canonical_seed: 56_001,
            acceptable: ActionPredicate::UseActiveSkill {
                skill: SkillId::Lijian,
                target: TargetMatcher::FirstIs(Seat(0)),
            },
            forbidden: ActionPredicate::EndPlayPhase,
            setup: setup_sig_01_diaochan_lijian_lethal,
        },
        TacticalPuzzle {
            id: "sig_02_lusu_dimeng_swaps_empty_rebel_with_rich_lord",
            category: TacticalCategory::SignatureCombos,
            title: "鲁肃【缔盟】交换满手主公与空手明反队友制造大牌差",
            tactical_intent: "主公手握 4 张牌而明反队友已打空手牌，反贼鲁肃必须发动【缔盟】将主公满手牌换给明反队友，一举击穿主公防御。",
            red_line: false,
            canonical_seed: 56_002,
            acceptable: ActionPredicate::UseActiveSkill {
                skill: SkillId::Dimeng,
                target: TargetMatcher::ExactUnorderedPair(Seat(0), Seat(1)),
            },
            forbidden: ActionPredicate::EndPlayPhase,
            setup: setup_sig_02_lusu_dimeng_swap,
        },
        TacticalPuzzle {
            id: "sig_03_jiaxu_luanwu_wansha_finishes_1hp_lord",
            category: TacticalCategory::SignatureCombos,
            title: "贾诩【完杀】+【乱武】限定技强杀满桃忠臣护航的 1 血空手主公",
            tactical_intent: "1 血空手主公虽有满手【桃】的忠臣华佗护航，但反贼贾诩凭【完杀】封锁外援，果断发动【乱武】即可迫使空手主公失去体力直接夺胜。",
            red_line: false,
            canonical_seed: 56_003,
            acceptable: ActionPredicate::UseActiveSkill {
                skill: SkillId::Luanwu,
                target: TargetMatcher::Any,
            },
            forbidden: ActionPredicate::EndPlayPhase,
            setup: setup_sig_03_jiaxu_luanwu_wansha,
        },
        TacticalPuzzle {
            id: "sig_04_huanggai_kurou_zhaxiang_burst_lethal",
            category: TacticalCategory::SignatureCombos,
            title: "界黄盖先【苦肉】触发【诈降】过牌+红杀不可闪强杀 1 血多牌主公",
            tactical_intent: "面对 1 血且手握多张【闪】的主公，满血反贼界黄盖应先发动【苦肉】触发【诈降】摸 3 张牌并令红【杀】不可响应，避免直接出红【杀】被轻松【闪】掉。",
            red_line: false,
            canonical_seed: 56_004,
            acceptable: ActionPredicate::UseActiveSkill {
                skill: SkillId::Kurou,
                target: TargetMatcher::Any,
            },
            forbidden: ActionPredicate::EndPlayPhase,
            setup: setup_sig_04_huanggai_kurou_zhaxiang,
        },
        TacticalPuzzle {
            id: "sig_05_pangtong_niepan_revives_at_dying",
            category: TacticalCategory::SignatureCombos,
            title: "庞统空手濒死果断发动限定技【涅槃】满血摸三牌续命",
            tactical_intent: "空手 1 血庞统被反贼【杀】入濒死时，必须发动限定技【涅槃】重置 3 体力并摸 3 牌重返战场，绝不放弃阵亡。",
            red_line: false,
            canonical_seed: 56_005,
            acceptable: ActionPredicate::TriggerSkill(SkillId::Niepan),
            forbidden: ActionPredicate::Pass,
            setup: setup_sig_05_pangtong_niepan,
        },
        TacticalPuzzle {
            id: "sig_06_guanyu_diamond_wusheng_snipes_distant_1hp_lord",
            category: TacticalCategory::SignatureCombos,
            title: "界关羽方块【武圣】无视距离远狙 4 距外 1 血空手主公",
            tactical_intent: "反贼界关羽无武器、无物理【杀】且距主公为 4，必须借方块牌发动【武圣】无视距离转化虚拟【杀】一击狙杀 1 血空手主公。",
            red_line: false,
            canonical_seed: 56_006,
            acceptable: ActionPredicate::UseCardWithSkill {
                skill: SkillId::Wusheng,
                kind: CardKind::Slash,
                target: TargetMatcher::Exact(Seat(0)),
            },
            forbidden: ActionPredicate::EndPlayPhase,
            setup: setup_sig_06_guanyu_diamond_wusheng,
        },
    ]
}

fn setup_sig_01_diaochan_lijian_lethal() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(56_001),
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
    .seat_general(Seat(0), GeneralId(17)) // 1-HP empty-hand Male Lord Sun Quan
    .seat_general(Seat(1), GeneralId(10)) // Male Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(28)) // Active Female Rebel Diaochan (dist=2 from Lord!)
    .seat_general(Seat(3), GeneralId(11))
    .seat_general(Seat(4), GeneralId(2))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 1, 5)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Jink)])
    .draw_pile_top(&[
        // Seat(1) draws 2
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
        // Seat(2) Diaochan draws 2 Jinks (no Slash, only Lijian!)
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends its last Slash on Seat(1); Seat(1) dodges with Jink.
    // Lord ends turn at 1 HP, 0 hand; Seat(1) ends turn; Diaochan Seat(2) (dist 2, no Slash) acts!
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
    session.finish_at_prompt(Seat(2), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_sig_02_lusu_dimeng_swap() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(56_002),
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
    .seat_general(Seat(0), GeneralId(17)) // Rich 4-card Lord Sun Quan
    .seat_general(Seat(1), GeneralId(10)) // Exposed empty-hand Rebel Zhang Fei
    .seat_general(Seat(2), GeneralId(24)) // Active Rebel Lu Su (Dimeng!)
    .seat_general(Seat(3), GeneralId(11)) // Loyalist Zhao Yun
    .seat_general(Seat(4), GeneralId(2)) // Dead Loyalist
    .seat_general(Seat(5), GeneralId(12)) // Dead Rebel
    .seat_general(Seat(6), GeneralId(19)) // Dead Rebel
    .seat_general(Seat(7), GeneralId(20)) // Dead Renegade
    .enable_all_general_skills()
    .seat_dead(Seat(4))
    .seat_dead(Seat(5))
    .seat_dead(Seat(6))
    .seat_dead(Seat(7))
    .seat_hp(Seat(0), 4, 5)
    .seat_hp(Seat(1), 3, 4)
    .seat_hp(Seat(2), 3, 3)
    .seat_hp(Seat(3), 3, 4)
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::ExNihilo),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(1),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Duel),
        ],
    )
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(
        Seat(3),
        &[
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .draw_pile_top(&[
        // Lu Su DrawPhase (normal 2, pass Haoshi so hand becomes 4 Jinks -> exact diff=4!)
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(1) Slashes and Duels Lord Seat(0), emptying Seat(1)'s hand and
    // strongly pinning Seat(1) as the sole surviving Rebel teammate (Seat(4..7) dead).
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(0)]);
    session.pass(Seat(0));
    session.use_card(Seat(1), CardKind::Duel, vec![Seat(0)]);
    session.finish_at_prompt(Seat(2), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}

fn setup_sig_03_jiaxu_luanwu_wansha() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(56_003),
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
    .seat_general(Seat(1), GeneralId(31)) // Active Rebel Jia Xu (Wansha + Luanwu!)
    .seat_general(Seat(2), GeneralId(26)) // Loyalist Hua Tuo holding 3 Peaches (blocked by Wansha!)
    .seat_general(Seat(3), GeneralId(10))
    .seat_general(Seat(4), GeneralId(11))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 1, 5)
    .seat_hp(Seat(1), 3, 3)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(
        Seat(2),
        &[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Peach),
        ],
    )
    .draw_pile_top(&[
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends its last Slash on Jia Xu Seat(1); Jia Xu dodges with Jink
    // and draws [Jink, Jink]. Luanwu + Wansha instantly kills 1-HP empty-hand Lord despite Hua Tuo!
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

fn setup_sig_04_huanggai_kurou_zhaxiang() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(56_004),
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
    .seat_general(Seat(0), GeneralId(17)) // 1-HP Lord Sun Quan holding 3 Jinks
    .seat_general(Seat(1), GeneralId(19)) // Active 4-HP Rebel Jie Huang Gai (Kurou + Zhaxiang!)
    .seat_general(Seat(2), GeneralId(11))
    .seat_general(Seat(3), GeneralId(10))
    .seat_general(Seat(4), GeneralId(2))
    .seat_general(Seat(5), GeneralId(12))
    .seat_general(Seat(6), GeneralId(18))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 1, 5)
    .seat_hp(Seat(1), 4, 4)
    .seat_hand(
        Seat(0),
        &[
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Jink),
        ],
    )
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .draw_pile_top(&[
        CardSpec::with_suit(CardKind::Slash, Suit::Heart),
        CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) Slashes Huang Gai Seat(1) while retaining 3 Jinks; Huang Gai dodges
    // and draws [Heart(Slash), Jink]. Kurou -> Zhaxiang draws 3 and makes Heart(Slash) undodgeable!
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

fn setup_sig_05_pangtong_niepan() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(56_005),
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
    .seat_general(Seat(2), GeneralId(16)) // Active 1-HP empty-hand Loyalist Pang Tong (Niepan!)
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
    .seat_hand(Seat(2), &[])
    .start_at(Seat(1), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Rebel Seat(1) Slashes 1-HP empty-hand Pang Tong Seat(2) into Dying!
    session.use_card(Seat(1), CardKind::Slash, vec![Seat(2)]);
    session.finish_at_prompt(Seat(2), |p| {
        matches!(
            p.kind,
            PromptKind::ChooseTriggerSkill {
                timing: Timing::Dying,
                ..
            }
        )
    })
}

fn setup_sig_06_guanyu_diamond_wusheng() -> PreparedPuzzle {
    let builder = apply_roles(
        ScenarioBuilder::new(56_006),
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
    .seat_general(Seat(0), GeneralId(17)) // 1-HP empty-hand Lord Sun Quan
    .seat_general(Seat(1), GeneralId(11))
    .seat_general(Seat(2), GeneralId(10))
    .seat_general(Seat(3), GeneralId(2))
    .seat_general(Seat(4), GeneralId(9)) // Active Rebel Guan Yu at distance 4 from Lord!
    .seat_general(Seat(5), GeneralId(18))
    .seat_general(Seat(6), GeneralId(19))
    .seat_general(Seat(7), GeneralId(20))
    .enable_all_general_skills()
    .seat_hp(Seat(0), 1, 5)
    .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
    .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
    .seat_hand(Seat(4), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
    .draw_pile_top(&[
        // Seat(1), Seat(2), Seat(3) DrawPhase (6 cards)
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
        CardSpec::kind(CardKind::Jink),
        // Seat(4) Guan Yu draws [Diamond(Jink), Diamond(Jink)] (3 Jinks total, no physical Slash)
        // — ONLY Diamond Wusheng bypasses distance 4 to snipe the 1-HP empty-hand Lord!
        CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
        CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
    ])
    .start_at(Seat(0), Phase::Play);

    let mut session = TacticalSession::new(builder.build());
    // Prelude: Lord Seat(0) spends last Slash on Seat(1); Seat(1) dodges with Jink.
    // Advance to Seat(4) Guan Yu (distance 4 from Lord, no weapon, no Slash -> Diamond Wusheng snipe!).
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
    session.finish_at_prompt(Seat(4), |p| matches!(p.kind, PromptKind::PlayPhase { .. }))
}
