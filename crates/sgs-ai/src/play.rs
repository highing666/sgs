//! `PromptKind::PlayPhase` Top-K candidate generator and `HeuristicPrior` action scorer,
//! using precomputed `EvalContext` (O(1) hostility & card valuation).

use sgs_core::{
    Action, CardColor, CardId, CardKind, CardView, EquipSlot, PlayableCardHint, PlayerView,
    RangeBypassRule, SEAT_COUNT, Seat, SkillId, Suit, UsableSkillHint, card_def,
};

use crate::candidates::{
    CandidateBreadth, canonicalize_cards, generate_spear_color_pairs, trim_top_k_candidates,
};
use crate::eval::{
    EvalContext, equip_cards, equip_quality, jieming_post_pindian_refill_draw,
    quhu_damage_victim_score, quhu_jieming_safe_hp, seat_has_active_skill, seat_view,
    view_in_attack_range,
};

/// Push a deduplicated candidate `Action` into `out`.
#[inline]
fn push_unique(out: &mut Vec<Action>, action: Action) {
    if !out.contains(&action) {
        out.push(action);
    }
}

/// Score valid single-target seats for a physical card, filter by `> min_score`, sort descending
/// (breaking ties by ascending seat index), and push the top 1 (`Tree`) or 2 (`Root`) candidates.
fn collect_top_single_target_card_candidates(
    card_id: CardId,
    valid_targets: &[Seat],
    min_score: i32,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
    mut score_target: impl FnMut(Seat) -> i32,
) {
    let mut scored: Vec<(i32, Seat)> = valid_targets
        .iter()
        .copied()
        .map(|t| (score_target(t), t))
        .filter(|&(sc, _)| sc > min_score)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));
    let target_cap = if breadth.is_tree() { 1 } else { 2 };
    for &(_, target) in scored.iter().take(target_cap) {
        push_unique(
            out,
            Action::UseCard {
                cards: vec![card_id],
                targets: vec![target],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        );
    }
}

/// Generate bounded legal candidate `Action`s for `PromptKind::PlayPhase`.
pub(crate) fn generate_play_phase_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    playable_cards: &[PlayableCardHint],
    usable_skills: &[UsableSkillHint],
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let Some(me) = ctx.me() else {
        return vec![Action::EndPlayPhase];
    };
    let max_candidates = breadth.max_candidates();
    let mut out = Vec::with_capacity(playable_cards.len() + usable_skills.len() + 2);

    // 1. Physical playable cards (guaranteed legal by server `PlayableCardHint`).
    for hint in playable_cards {
        collect_card_candidates(ctx, view, me, hint, breadth, &mut out);
    }

    // 2. Active & conversion skills from server `UsableSkillHint`.
    for skill in usable_skills {
        collect_skill_candidates(ctx, view, skill, breadth, &mut out);
    }

    // Always include `EndPlayPhase` so `PolicyPrior` can choose to stop playing.
    push_unique(&mut out, Action::EndPlayPhase);

    trim_top_k_candidates(out, max_candidates, Some(Action::EndPlayPhase), |act| {
        score_play_phase_action(ctx, view, playable_cards, usable_skills, act)
    })
}

fn collect_card_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    hint: &PlayableCardHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let def = card_def(hint.card_id);
    let kind = def.kind;
    let color = def.suit.color();

    match kind {
        CardKind::Peach
        | CardKind::ExNihilo
        | CardKind::Alcohol
        | CardKind::AmazingGrace
        | CardKind::PeachGarden
        | CardKind::SavageAssault
        | CardKind::ArcheryAttack
        | CardKind::Lightning => {
            push_unique(
                out,
                Action::UseCard {
                    cards: vec![hint.card_id],
                    targets: Vec::new(),
                    as_card: None,
                    recast: false,
                    skill_id: None,
                },
            );
        }
        CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
            let mut scored: Vec<(i32, Seat)> = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| (slash_target_score(ctx, view, me, kind, color, t), t))
                .filter(|&(sc, _)| sc > 0)
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

            let min_t = usize::from(hint.min_targets.max(1));
            let max_t = usize::from(hint.max_targets.max(1));
            if scored.len() >= min_t {
                let chosen: Vec<Seat> = scored.iter().take(max_t).map(|&(_, t)| t).collect();
                push_unique(
                    out,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: chosen,
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
                // Expose runner-up target at Root so SO-ISMCTS can compare across factions/roles,
                // or inside tree when scores are close.
                if max_t == 1
                    && scored.len() >= 2
                    && (!breadth.is_tree() || scored[0].0 - scored[1].0 <= 12)
                {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![hint.card_id],
                            targets: vec![scored[1].1],
                            as_card: None,
                            recast: false,
                            skill_id: None,
                        },
                    );
                }
            }
        }
        CardKind::Indulgence | CardKind::SupplyShortage => {
            collect_top_single_target_card_candidates(
                hint.card_id,
                &hint.valid_targets,
                15,
                breadth,
                out,
                |t| delayed_trick_target_score(ctx, view, t),
            );
        }
        CardKind::Snatch | CardKind::Dismantlement => {
            collect_top_single_target_card_candidates(
                hint.card_id,
                &hint.valid_targets,
                15,
                breadth,
                out,
                |t| control_trick_target_score(ctx, view, t),
            );
        }
        CardKind::Duel => {
            let my_sv = seat_view(view, me);
            collect_top_single_target_card_candidates(
                hint.card_id,
                &hint.valid_targets,
                20,
                breadth,
                out,
                |t| duel_target_score(ctx, view, my_sv, t),
            );
        }
        CardKind::FireAttack => {
            let distinct_suits = distinct_suits_excluding(view, hint.card_id);
            if distinct_suits >= 1
                && let Some((_, target)) = hint
                    .valid_targets
                    .iter()
                    .copied()
                    .filter(|&t| t != me)
                    .map(|t| (fire_attack_target_score(ctx, view, t, distinct_suits), t))
                    .filter(|&(sc, _)| sc > 25)
                    .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)))
            {
                push_unique(
                    out,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: vec![target],
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        CardKind::IronChain => {
            collect_iron_chain_candidates(
                ctx,
                view,
                IronChainParams {
                    card_id: hint.card_id,
                    valid_targets: &hint.valid_targets,
                    max_targets: usize::from(hint.max_targets),
                    can_recast: hint.can_recast,
                    as_card: None,
                    skill_id: None,
                    breadth,
                },
                out,
            );
        }
        CardKind::Collateral => {
            if let Some((_, armed, victim)) = best_collateral_pair(ctx, &hint.secondary_targets) {
                push_unique(
                    out,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: vec![armed, victim],
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        equip_kind if equip_kind.equip_slot().is_some() => {
            push_unique(
                out,
                Action::UseCard {
                    cards: vec![hint.card_id],
                    targets: Vec::new(),
                    as_card: None,
                    recast: false,
                    skill_id: None,
                },
            );
        }
        _ => {}
    }
}

fn collect_skill_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let Some(me) = ctx.me() else {
        return;
    };
    let my_sv = seat_view(view, me);

    match skill.skill_id {
        SkillId::Zhiheng => {
            collect_zhiheng_candidates(ctx, view, my_sv, skill, breadth, out);
        }
        SkillId::Kurou => {
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if let Some(&(_, cost)) = ranked.first() {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Kurou,
                        cards: vec![cost.id],
                        targets: Vec::new(),
                        option: None,
                    },
                );
                if !breadth.is_tree()
                    && let Some(&(_, alt)) = ranked
                        .iter()
                        .skip(1)
                        .find(|&&(_, c)| c.kind != cost.kind || c.color != cost.color)
                {
                    push_unique(
                        out,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Kurou,
                            cards: vec![alt.id],
                            targets: Vec::new(),
                            option: None,
                        },
                    );
                }
            }
        }
        SkillId::Qingnang => {
            let best_target = skill
                .valid_targets
                .iter()
                .copied()
                .filter(|&s| ctx.hostility(s) <= -30)
                .min_by_key(|&s| (seat_view(view, s).hp, ctx.hostility(s)));
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if let (Some(target), Some(&(_, cost))) = (best_target, ranked.first()) {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Qingnang,
                        cards: vec![cost.id],
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Jieyin => {
            collect_jieyin_candidates(ctx, view, my_sv, skill, breadth, out);
        }
        SkillId::Lijian => {
            collect_lijian_candidates(ctx, view, my_sv, skill, breadth, out);
        }
        SkillId::Fanjian => {
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if let Some(&(_, card)) = ranked.first()
                && let Some(target) = best_hostile_in(ctx, &skill.valid_targets, |_| true)
            {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Fanjian,
                        cards: vec![card.id],
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Yijue => {
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if let Some(&(_, cost)) = ranked.first()
                && let Some(target) = best_hostile_in(ctx, &skill.valid_targets, |_| true)
            {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Yijue,
                        cards: vec![cost.id],
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Quhu => {
            collect_quhu_candidates(ctx, view, my_sv, skill, breadth, out);
        }
        SkillId::Tianyi => {
            if let Some(target) = best_hostile_in(ctx, &skill.valid_targets, |_| true) {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Tianyi,
                        cards: Vec::new(),
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Dimeng => {
            collect_dimeng_candidates(ctx, view, my_sv, skill, breadth, out);
        }
        SkillId::Rende => {
            collect_rende_candidates(ctx, view, my_sv, skill, breadth, out);
        }
        SkillId::Jijiang => {
            let targets = effective_skill_targets(skill, &[]);
            if let Some(target) = best_hostile_in(ctx, &targets, |_| true) {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Jijiang,
                        cards: Vec::new(),
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Guose => {
            if let Some(opt1) = skill.options.iter().find(|o| o.option == 1) {
                let ranked = ctx.rank_eligible_cards(view, &opt1.eligible_cards, 25);
                if let Some(&(cost_val, card)) = ranked.first()
                    && cost_val < 95
                    && let Some(&ally) = opt1
                        .valid_targets
                        .iter()
                        .find(|&&s| ctx.hostility(s) <= -30)
                {
                    push_unique(
                        out,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Guose,
                            cards: vec![card.id],
                            targets: vec![ally],
                            option: Some(1),
                        },
                    );
                }
            }
            if let Some(opt0) = skill.options.iter().find(|o| o.option == 0) {
                let ranked = ctx.rank_eligible_cards(view, &opt0.eligible_cards, 25);
                if let Some(&(cost_val, card)) = ranked.first()
                    && cost_val < 95
                    && let Some(enemy) = best_hostile_in(ctx, &opt0.valid_targets, |_| true)
                {
                    push_unique(
                        out,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Guose,
                            cards: vec![card.id],
                            targets: vec![enemy],
                            option: Some(0),
                        },
                    );
                }
            }
        }
        SkillId::Luanwu => {
            push_unique(
                out,
                Action::UseActiveSkill {
                    skill_id: SkillId::Luanwu,
                    cards: Vec::new(),
                    targets: Vec::new(),
                    option: None,
                },
            );
        }
        SkillId::Huangtian => {
            if let Some(&lord) = skill.valid_targets.first()
                && let Some(&card_id) = skill.eligible_cards.first()
            {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Huangtian,
                        cards: vec![card_id],
                        targets: vec![lord],
                        option: None,
                    },
                );
            }
        }
        SkillId::Wusheng => {
            let reds: Vec<(i32, CardView)> = ctx
                .rank_eligible_cards(view, &skill.eligible_cards, 30)
                .into_iter()
                .filter(|&(_, c)| c.kind != CardKind::Peach)
                .collect();
            for &(val, card) in &reds {
                if val >= 78 {
                    break;
                }
                let targets = effective_skill_targets(skill, &[card.id]);
                if let Some(target) = best_hostile_in(ctx, &targets, |s| {
                    slash_target_score(ctx, view, me, CardKind::Slash, CardColor::Red, s) > 0
                }) {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![card.id],
                            targets: vec![target],
                            as_card: skill.output_kind,
                            recast: false,
                            skill_id: Some(SkillId::Wusheng),
                        },
                    );
                    break;
                }
            }
        }
        SkillId::Longdan => {
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 30);
            if let Some(&(_, jink)) = ranked.first() {
                let targets = effective_skill_targets(skill, &[jink.id]);
                if let Some(target) = best_hostile_in(ctx, &targets, |s| {
                    let sv = seat_view(view, s);
                    (ranked.len() >= 2 || sv.hp <= 1)
                        && slash_target_score(ctx, view, me, CardKind::Slash, jink.color, s) > 0
                }) {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![jink.id],
                            targets: vec![target],
                            as_card: skill.output_kind,
                            recast: false,
                            skill_id: Some(SkillId::Longdan),
                        },
                    );
                }
            }
        }
        SkillId::Spear => {
            collect_spear_candidates(ctx, view, me, my_sv, skill, breadth, out);
        }
        SkillId::Qixi => {
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 20);
            if let Some(&(val, card)) = ranked.first()
                && val < 65
                && let Some(target) = best_hostile_in(ctx, &skill.valid_targets, |_| true)
            {
                push_unique(
                    out,
                    Action::UseCard {
                        cards: vec![card.id],
                        targets: vec![target],
                        as_card: skill.output_kind,
                        recast: false,
                        skill_id: Some(SkillId::Qixi),
                    },
                );
            }
        }
        SkillId::Huoji => {
            let reds: Vec<(i32, CardView)> = ctx
                .rank_eligible_cards(view, &skill.eligible_cards, 25)
                .into_iter()
                .filter(|&(_, c)| c.kind != CardKind::Peach)
                .collect();
            if let Some(&(val, card)) = reds.first()
                && val < 62
                && view.my_hand.len() >= 3
                && let Some(target) = best_hostile_in(ctx, &skill.valid_targets, |_| true)
            {
                push_unique(
                    out,
                    Action::UseCard {
                        cards: vec![card.id],
                        targets: vec![target],
                        as_card: skill.output_kind,
                        recast: false,
                        skill_id: Some(SkillId::Huoji),
                    },
                );
            }
        }
        SkillId::Lianhuan => {
            let clubs = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if let Some(&(_, card)) = clubs.first() {
                collect_iron_chain_candidates(
                    ctx,
                    view,
                    IronChainParams {
                        card_id: card.id,
                        valid_targets: &skill.valid_targets,
                        max_targets: usize::from(skill.max_targets),
                        can_recast: skill.can_recast,
                        as_card: skill.output_kind,
                        skill_id: Some(SkillId::Lianhuan),
                        breadth,
                    },
                    out,
                );
                if !breadth.is_tree()
                    && skill.can_recast
                    && let Some(&(_, card2)) = clubs.get(1)
                {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![card2.id],
                            targets: Vec::new(),
                            as_card: skill.output_kind,
                            recast: true,
                            skill_id: Some(SkillId::Lianhuan),
                        },
                    );
                }
            }
        }
        SkillId::Luanji => {
            collect_luanji_candidates(ctx, view, me, skill, breadth, out);
        }
        _ => {}
    }
}

/// Score any legal `PlayPhase` `Action` under `HeuristicPrior` using precomputed `EvalContext`.
/// `Action::EndPlayPhase` scores `0`; plays with positive score are taken over ending the phase.
pub(crate) fn score_play_phase_action(
    ctx: &EvalContext,
    view: &PlayerView,
    playable_cards: &[PlayableCardHint],
    usable_skills: &[UsableSkillHint],
    action: &Action,
) -> i32 {
    let Some(me) = ctx.me() else {
        return 0;
    };
    let my_sv = seat_view(view, me);

    match action {
        Action::EndPlayPhase => 0,
        Action::UseCard {
            cards,
            targets,
            recast,
            skill_id: None,
            ..
        } => {
            let Some(&card_id) = cards.first() else {
                return -50;
            };
            let def = card_def(card_id);
            let kind = def.kind;
            let color = def.suit.color();

            match kind {
                CardKind::Peach => {
                    if my_sv.hp < my_sv.max_hp {
                        let hold_for_critical_lord = ctx.my_role() == sgs_core::Role::Loyalist
                            && seat_view(view, Seat::LORD).hp <= 2
                            && my_sv.hp >= 3
                            && view.my_hand.len() <= usize::from(my_sv.max_hand_size);
                        if hold_for_critical_lord {
                            -10
                        } else if my_sv.hp <= 1 {
                            115
                        } else {
                            96
                        }
                    } else {
                        -20
                    }
                }
                CardKind::ExNihilo => 104,
                CardKind::Alcohol => {
                    let save_for_dying = matches!(
                        ctx.my_role(),
                        sgs_core::Role::Lord | sgs_core::Role::Renegade
                    ) && my_sv.hp <= 2
                        && ctx.hostile_low_count() == 0
                        && view.my_hand.len() <= usize::from(my_sv.max_hand_size);
                    let has_playable_slash = playable_cards.iter().any(|h| {
                        card_def(h.card_id).kind.is_slash()
                            && h.valid_targets.iter().any(|&t| ctx.hostility(t) > 0)
                    }) || usable_skills.iter().any(|s| {
                        matches!(
                            s.skill_id,
                            SkillId::Wusheng | SkillId::Longdan | SkillId::Spear | SkillId::Jijiang
                        )
                    });
                    if !save_for_dying && has_playable_slash && !my_sv.drunk {
                        82
                    } else {
                        -10
                    }
                }
                CardKind::AmazingGrace => 56,
                CardKind::PeachGarden => {
                    let mut net = 0i32;
                    for s in 0..SEAT_COUNT {
                        let sv = &view.seats[usize::from(s)];
                        if sv.alive && sv.hp < sv.max_hp {
                            let h = ctx.hostility(Seat(s));
                            if h < 0 {
                                net += if sv.hp <= 1 { 45 } else { 30 };
                            } else if h > 0 {
                                net -= if sv.hp <= 1 { 40 } else { 25 };
                            }
                        }
                    }
                    if my_sv.hp <= 1 && my_sv.hp < my_sv.max_hp {
                        net += 50;
                    }
                    if net > 10 { 50 + net.min(45) } else { -10 }
                }
                CardKind::SavageAssault | CardKind::ArcheryAttack => {
                    let mut net = 0i32;
                    for s in 0..SEAT_COUNT {
                        let target = Seat(s);
                        if target == me {
                            continue;
                        }
                        let sv = &view.seats[usize::from(s)];
                        if !sv.alive {
                            continue;
                        }
                        if sv
                            .equips
                            .armor
                            .is_some_and(|a| a.kind == CardKind::VineArmor)
                        {
                            continue;
                        }
                        if color == CardColor::Black && seat_has_active_skill(sv, SkillId::Weimu) {
                            continue;
                        }
                        let h = ctx.hostility(target);
                        let weight = if sv.hp <= 1 {
                            35
                        } else if sv.hand_count <= 1 {
                            24
                        } else {
                            15
                        };
                        if h > 0 {
                            net += (h * weight) / 80;
                        } else if h < 0 {
                            let ally_extra = if target == Seat::LORD && sv.hp <= 2 {
                                28
                            } else if sv.hp <= 1 {
                                22
                            } else {
                                10
                            };
                            net += (h * (weight + ally_extra)) / 70;
                        }
                    }
                    if net > 4 { 62 + net.min(40) } else { -10 }
                }
                CardKind::Lightning => {
                    if view.my_hand.len() > usize::from(my_sv.max_hand_size).max(1) {
                        12
                    } else {
                        -20
                    }
                }
                CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
                    let Some(&primary) = targets.first() else {
                        return -50;
                    };
                    let top_score = slash_target_score(ctx, view, me, kind, color, primary);
                    if top_score <= 0 {
                        return -50;
                    }
                    let drunk_bonus = if my_sv.drunk { 22 } else { 0 };
                    54 + (top_score / 3).min(45) + drunk_bonus
                }
                CardKind::Indulgence | CardKind::SupplyShortage => {
                    let Some(&target) = targets.first() else {
                        return -50;
                    };
                    let sc = delayed_trick_target_score(ctx, view, target);
                    if sc <= 15 {
                        return -20;
                    }
                    let base = if kind == CardKind::Indulgence { 78 } else { 70 };
                    base + (sc / 8).min(20)
                }
                CardKind::Snatch | CardKind::Dismantlement => {
                    let Some(&target) = targets.first() else {
                        return -50;
                    };
                    let sc = control_trick_target_score(ctx, view, target);
                    if sc <= 15 {
                        return -20;
                    }
                    let base = if kind == CardKind::Snatch { 84 } else { 74 };
                    base + (sc / 8).min(20)
                }
                CardKind::Duel => {
                    let Some(&target) = targets.first() else {
                        return -50;
                    };
                    let sc = duel_target_score(ctx, view, my_sv, target);
                    if sc <= 20 {
                        return -20;
                    }
                    66 + (sc / 6).min(30)
                }
                CardKind::FireAttack => {
                    let Some(&target) = targets.first() else {
                        return -50;
                    };
                    let distinct_suits = distinct_suits_excluding(view, card_id);
                    if distinct_suits == 0 || target == me {
                        return -20;
                    }
                    let sc = fire_attack_target_score(ctx, view, target, distinct_suits);
                    if sc <= 25 {
                        return -20;
                    }
                    60 + (sc / 6).min(32)
                }
                CardKind::IronChain => {
                    score_iron_chain_action(ctx, view, targets, *recast, 0, false)
                }
                CardKind::Collateral => {
                    if targets.len() < 2 {
                        return -50;
                    }
                    let h_armed = ctx.hostility(targets[0]);
                    let h_victim = ctx.hostility(targets[1]);
                    let sc = h_armed + h_victim / 2;
                    if h_armed > 0 && h_victim >= -10 && sc > 25 {
                        64 + (sc / 6).min(24)
                    } else {
                        -20
                    }
                }
                equip_kind if equip_kind.equip_slot().is_some() => {
                    let slot = equip_kind.equip_slot().expect("checked");
                    score_equip_play(ctx, view, me, my_sv, equip_kind, slot)
                }
                _ => -20,
            }
        }
        Action::UseCard {
            cards,
            targets,
            recast,
            skill_id: Some(skill_id),
            ..
        } => match skill_id {
            SkillId::Wusheng => 50,
            SkillId::Longdan => 48,
            SkillId::Spear => score_spear_action(ctx, view, me, my_sv, cards, targets),
            SkillId::Qixi => 66,
            SkillId::Huoji => 58,
            SkillId::Lianhuan => {
                if let Some(&cid) = cards.first() {
                    let cost = ctx.card_id_keep_value(cid);
                    score_iron_chain_action(ctx, view, targets, *recast, cost, true)
                } else {
                    -50
                }
            }
            SkillId::Luanji => score_luanji_action(ctx, view, me, cards),
            _ => -10,
        },
        Action::UseActiveSkill {
            skill_id,
            cards,
            targets,
            option,
        } => match skill_id {
            SkillId::Zhiheng => score_zhiheng_action(ctx, view, my_sv, cards),
            SkillId::Kurou => {
                let has_zhaxiang = seat_has_active_skill(my_sv, SkillId::Zhaxiang);
                let safe_hp =
                    my_sv.hp >= 3 || (my_sv.hp == 2 && has_zhaxiang && ctx.has_peach_in_hand());
                if !safe_hp {
                    -20
                } else {
                    let discarding_red_slash = cards.first().is_some_and(|&cid| {
                        let def = card_def(cid);
                        def.kind.is_slash() && def.suit.color() == CardColor::Red
                    });
                    if has_zhaxiang && !discarding_red_slash {
                        102
                    } else if has_zhaxiang {
                        84
                    } else {
                        88
                    }
                }
            }
            SkillId::Qingnang => 95,
            SkillId::Jieyin => score_jieyin_action(ctx, view, my_sv, cards, targets),
            SkillId::Lijian => score_lijian_action(ctx, view, my_sv, cards, targets),
            SkillId::Fanjian => 72,
            SkillId::Yijue => {
                let cost = cards.first().map_or(60, |&id| ctx.card_id_keep_value(id));
                (108 - cost).clamp(18, 82)
            }
            SkillId::Quhu => score_quhu_action(ctx, view, my_sv, targets),
            SkillId::Tianyi => {
                if ctx.my_max_hand_rank() >= 9 && ctx.hand_slash_count() > 0 {
                    75
                } else {
                    -10
                }
            }
            SkillId::Dimeng => score_dimeng_action(ctx, view, my_sv, cards, targets),
            SkillId::Rende => score_rende_action(ctx, view, my_sv, cards, targets),
            SkillId::Jijiang => 52,
            SkillId::Guose => match option {
                Some(1) => 84,
                _ => 76,
            },
            SkillId::Luanwu => {
                if ctx.alive_others() >= 4 && ctx.hostile_low_count() >= 2 {
                    82
                } else {
                    -20
                }
            }
            SkillId::Huangtian => {
                if targets
                    .first()
                    .is_some_and(|&lord| ctx.hostility(lord) <= -30)
                {
                    45
                } else {
                    -20
                }
            }
            _ => -10,
        },
        _ => -50,
    }
}

fn score_equip_play(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    my_sv: &sgs_core::SeatPublicView,
    equip_kind: CardKind,
    slot: EquipSlot,
) -> i32 {
    let current = match slot {
        EquipSlot::Weapon => my_sv.equips.weapon,
        EquipSlot::Armor => my_sv.equips.armor,
        EquipSlot::OffensiveHorse => my_sv.equips.offensive_horse,
        EquipSlot::DefensiveHorse => my_sv.equips.defensive_horse,
    };
    match current {
        None => match slot {
            EquipSlot::Armor => {
                if ctx.my_role() == sgs_core::Role::Lord {
                    100
                } else {
                    94
                }
            }
            EquipSlot::DefensiveHorse => {
                if ctx.my_role() == sgs_core::Role::Lord {
                    96
                } else {
                    90
                }
            }
            EquipSlot::Weapon => 84,
            EquipSlot::OffensiveHorse => 82,
        },
        Some(cur) => {
            let extends_reach = slot == EquipSlot::Weapon
                && equip_kind.weapon_range().unwrap_or(1) > cur.kind.weapon_range().unwrap_or(1)
                && (0..SEAT_COUNT).any(|s| {
                    let seat = Seat(s);
                    let sv = seat_view(view, seat);
                    seat != me
                        && sv.alive
                        && ctx.hostility(seat) > 0
                        && !sv.in_my_attack_range
                        && sv
                            .distance_from_me
                            .is_some_and(|d| d <= equip_kind.weapon_range().unwrap_or(1))
                });

            if cur.kind == CardKind::SilverLion && my_sv.hp < my_sv.max_hp {
                98
            } else if seat_has_active_skill(my_sv, SkillId::Xiaoji) {
                92
            } else if equip_kind == CardKind::QinggangSword
                && cur.kind != CardKind::QinggangSword
                && ctx.enemy_has_armor()
            {
                86
            } else if equip_kind == CardKind::Fan
                && cur.kind != CardKind::Fan
                && cur.kind != CardKind::QinggangSword
                && ctx.enemy_has_vine()
            {
                84
            } else if extends_reach
                && (cur.kind != CardKind::ZhugeCrossbow || ctx.hand_slash_count() <= 1)
            {
                82
            } else if equip_kind == CardKind::ZhugeCrossbow
                && cur.kind != CardKind::ZhugeCrossbow
                && ctx.hand_slash_count() >= 2
                && ctx.enemy_at_dist_one()
            {
                80
            } else if equip_quality(equip_kind) >= equip_quality(cur.kind) + 12 {
                52
            } else {
                -10
            }
        }
    }
}

fn slash_target_score(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    slash_kind: CardKind,
    color: CardColor,
    target: Seat,
) -> i32 {
    let my_sv = seat_view(view, me);
    let tv = seat_view(view, target);
    let mut score = ctx.hostility(target);
    if score <= 0 {
        return -100;
    }

    let has_qinggang = my_sv
        .equips
        .weapon
        .is_some_and(|w| w.kind == CardKind::QinggangSword);
    if !has_qinggang && let Some(armor) = tv.equips.armor {
        match armor.kind {
            CardKind::VineArmor if slash_kind == CardKind::Slash => return -50,
            CardKind::VineArmor if slash_kind == CardKind::FireSlash => score += 65,
            CardKind::RenwangShield if color == CardColor::Black => return -50,
            CardKind::EightDiagram => score -= 18,
            _ => {}
        }
    }

    if matches!(slash_kind, CardKind::FireSlash | CardKind::ThunderSlash) && tv.chained {
        score += 35;
    }
    if seat_has_active_skill(my_sv, SkillId::Paoxiao) {
        score += 10;
    }
    score
}

fn delayed_trick_target_score(ctx: &EvalContext, view: &PlayerView, target: Seat) -> i32 {
    let tv = seat_view(view, target);
    let mut sc = ctx.hostility(target);
    if sc > 0 {
        sc += i32::from(tv.hand_count.min(6)) * 5;
        sc += i32::from(tv.hp.max(0)) * 4;
    }
    sc
}

fn control_trick_target_score(ctx: &EvalContext, view: &PlayerView, target: Seat) -> i32 {
    let tv = seat_view(view, target);
    let h = ctx.hostility(target);
    if h <= -30 && !tv.judge_zone.is_empty() {
        return -h + 40;
    }
    if h <= 0 {
        return -50;
    }
    let mut sc = h;
    if tv
        .equips
        .armor
        .is_some_and(|a| a.kind != CardKind::SilverLion || tv.hp >= tv.max_hp)
    {
        sc += 28;
    }
    if tv.equips.defensive_horse.is_some() {
        sc += 24;
    }
    if tv.equips.weapon.is_some() {
        sc += 14;
    }
    if tv.hand_count > 0 {
        sc += 10;
    }
    sc
}

fn duel_target_score(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    target: Seat,
) -> i32 {
    let tv = seat_view(view, target);
    let my_slashes = i32::from(ctx.hand_slash_count());
    let is_lvbu = seat_has_active_skill(my_sv, SkillId::Wushuang);
    let mut sc = ctx.hostility(target);
    if sc > 0 {
        if tv.hand_count == 0 {
            sc += 55;
        } else if tv.hand_count == 1 {
            sc += 25;
        } else if tv.hand_count >= 4 && my_slashes == 0 && !is_lvbu {
            sc -= 45;
        }
        if is_lvbu {
            sc += 25;
        }
        if seat_has_active_skill(tv, SkillId::Wushuang) && my_slashes < 2 {
            sc -= 60;
        }
    }
    sc
}

fn distinct_suits_excluding(view: &PlayerView, exclude: CardId) -> u32 {
    let mut suit_mask = 0u8;
    for c in &view.my_hand {
        if c.id != exclude {
            suit_mask |= 1u8 << (c.suit as u8);
        }
    }
    suit_mask.count_ones()
}

fn fire_attack_target_score(
    ctx: &EvalContext,
    view: &PlayerView,
    target: Seat,
    distinct_suits: u32,
) -> i32 {
    let tv = seat_view(view, target);
    let mut sc = ctx.hostility(target);
    if sc > 0 {
        if tv
            .equips
            .armor
            .is_some_and(|a| a.kind == CardKind::VineArmor)
        {
            sc += 55;
        }
        if tv.chained {
            sc += 25;
        }
        if distinct_suits == 1 {
            sc -= 20;
        }
    }
    sc
}

fn best_collateral_pair(
    ctx: &EvalContext,
    secondary_targets: &[sgs_core::CollateralTargetHint],
) -> Option<(i32, Seat, Seat)> {
    let mut best_pair: Option<(i32, Seat, Seat)> = None;
    for entry in secondary_targets {
        let armed = entry.weapon_holder;
        let h_armed = ctx.hostility(armed);
        if h_armed <= 0 {
            continue;
        }
        for &victim in &entry.valid_slash_targets {
            let h_victim = ctx.hostility(victim);
            let score = h_armed + h_victim / 2;
            if h_victim >= -10 && best_pair.is_none_or(|b| score > b.0) {
                best_pair = Some((score, armed, victim));
            }
        }
    }
    best_pair.filter(|&(sc, _, _)| sc > 25)
}

fn effective_skill_targets(skill: &UsableSkillHint, selected_cards: &[CardId]) -> Vec<Seat> {
    let bypass = match skill.range_bypass {
        RangeBypassRule::Never => false,
        RangeBypassRule::Always => true,
        RangeBypassRule::AllCardsRed => {
            !selected_cards.is_empty()
                && selected_cards
                    .iter()
                    .all(|&id| card_def(id).suit.color() == CardColor::Red)
        }
        RangeBypassRule::AnyCardDiamond => selected_cards
            .iter()
            .any(|&id| card_def(id).suit == Suit::Diamond),
    };
    let mut out = skill.valid_targets.clone();
    if bypass {
        for &t in &skill.range_bypass_targets {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

fn best_hostile_in(
    ctx: &EvalContext,
    targets: &[Seat],
    mut predicate: impl FnMut(Seat) -> bool,
) -> Option<Seat> {
    targets
        .iter()
        .copied()
        .filter(|&s| predicate(s))
        .map(|s| (ctx.hostility(s), s))
        .filter(|&(h, _)| h > 0)
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)))
        .map(|(_, s)| s)
}

fn luanji_net_score(ctx: &EvalContext, view: &PlayerView, me: Seat, color: CardColor) -> i32 {
    let mut net = 0i32;
    for s in 0..SEAT_COUNT {
        let t = Seat(s);
        let sv = seat_view(view, t);
        if t == me
            || !sv.alive
            || (color == CardColor::Black && seat_has_active_skill(sv, SkillId::Weimu))
            || sv
                .equips
                .armor
                .is_some_and(|a| a.kind == CardKind::VineArmor)
        {
            continue;
        }
        let h = ctx.hostility(t);
        net += if h > 0 { h / 4 } else { h / 3 };
    }
    net
}

/// Effective discard cost of a card in `Hand` or `Equipment Zone`, accounting for wounded
/// `SilverLion` heal bonus and `Xiaoji` equipment draw synergy.
fn effective_discard_cost(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    card: CardView,
) -> i32 {
    if view.my_hand.iter().any(|hc| hc.id == card.id) {
        ctx.card_keep_value(card)
    } else {
        let mut cost = equip_quality(card.kind) + 18;
        if card.kind == CardKind::SilverLion && my_sv.hp < my_sv.max_hp {
            cost -= 85;
        } else if seat_has_active_skill(my_sv, SkillId::Xiaoji) {
            cost -= 50;
        }
        cost
    }
}

/// Core Window 1: 界孙权【制衡】 depth-aware Top-K anchor generator.
fn collect_zhiheng_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let min_c = usize::from(skill.min_cards.max(1));
    let max_c = usize::from(skill.max_cards).min(skill.eligible_cards.len());
    if max_c < min_c {
        return;
    }

    let cap = breadth.window_cap(14);
    let hand_ranked: Vec<(i32, CardView)> = ctx
        .sorted_hand_asc()
        .iter()
        .copied()
        .filter(|&(_, c)| skill.eligible_cards.contains(&c.id))
        .collect();
    let mut equip_ranked: Vec<(i32, CardView)> = equip_cards(my_sv)
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| skill.eligible_cards.contains(&c.id))
        .map(|c| (effective_discard_cost(ctx, view, my_sv, c), c))
        .collect();
    equip_ranked.sort_by_key(|&(v, c)| (v, c.id.0));

    let mut local: Vec<Action> = Vec::new();
    let push_zhiheng = |local: &mut Vec<Action>, raw: Vec<CardId>| {
        let cards = canonicalize_cards(raw);
        if cards.len() >= min_c && cards.len() <= max_c {
            push_unique(
                local,
                Action::UseActiveSkill {
                    skill_id: SkillId::Zhiheng,
                    cards,
                    targets: Vec::new(),
                    option: None,
                },
            );
        }
    };

    // 1. Graduated weakest 1..=m discard tiers from hand (also includes full-hand swap for +1 draw).
    for k in 1..=hand_ranked.len() {
        push_zhiheng(
            &mut local,
            hand_ranked.iter().take(k).map(|&(_, c)| c.id).collect(),
        );
    }

    // 2. Keep core (`Peach` / `Nullification`) and swap rest of hand.
    let non_core_hand: Vec<CardId> = hand_ranked
        .iter()
        .filter(|&&(_, c)| !matches!(c.kind, CardKind::Peach | CardKind::Nullification))
        .map(|&(_, c)| c.id)
        .collect();
    push_zhiheng(&mut local, non_core_hand.clone());

    // 3. Keep core (`Peach` / `Nullification` / `Jink`) and swap rest of hand.
    let non_def_hand: Vec<CardId> = hand_ranked
        .iter()
        .filter(|&&(_, c)| {
            !matches!(
                c.kind,
                CardKind::Peach | CardKind::Nullification | CardKind::Jink
            )
        })
        .map(|&(_, c)| c.id)
        .collect();
    push_zhiheng(&mut local, non_def_hand.clone());

    // 4. Empty-hand full swap + replaceable equips (e.g. wounded SilverLion, cheap weapon/horse).
    let all_hand_ids: Vec<CardId> = hand_ranked.iter().map(|&(_, c)| c.id).collect();
    if !equip_ranked.is_empty() {
        // Wounded SilverLion or cheapest equip alone
        push_zhiheng(&mut local, vec![equip_ranked[0].1.id]);

        // Keep core hand + cheapest equip
        if !non_core_hand.is_empty() {
            let mut combo = non_core_hand.clone();
            combo.push(equip_ranked[0].1.id);
            push_zhiheng(&mut local, combo);
        }
        if !non_def_hand.is_empty() {
            let mut combo = non_def_hand.clone();
            combo.push(equip_ranked[0].1.id);
            push_zhiheng(&mut local, combo);
        }

        // Full hand (+1 draw!) + cheapest equip
        if !all_hand_ids.is_empty() {
            let mut combo = all_hand_ids.clone();
            combo.push(equip_ranked[0].1.id);
            push_zhiheng(&mut local, combo);
        }

        // Weakest hand cards + all replaceable equips (cost <= 62)
        let cheap_equips: Vec<CardId> = equip_ranked
            .iter()
            .filter(|&&(v, _)| v <= 62)
            .map(|&(_, c)| c.id)
            .collect();
        if !cheap_equips.is_empty() {
            let mut combo = non_core_hand.clone();
            combo.extend_from_slice(&cheap_equips);
            push_zhiheng(&mut local, combo);

            if !all_hand_ids.is_empty() {
                let mut full_plus = all_hand_ids.clone();
                full_plus.extend_from_slice(&cheap_equips);
                push_zhiheng(&mut local, full_plus);
            }
        }

        // Full swap: all eligible hand + all eligible equips
        let mut all_eligible = all_hand_ids.clone();
        all_eligible.extend(equip_ranked.iter().map(|&(_, c)| c.id));
        push_zhiheng(&mut local, all_eligible);
    }

    // 5. Boundary swap variations on hand tiers to ensure rich diversity up to `cap`.
    if hand_ranked.len() >= 3 && local.len() < cap {
        for pivot in 1..hand_ranked.len().saturating_sub(1) {
            let mut variant: Vec<CardId> =
                hand_ranked.iter().take(pivot).map(|&(_, c)| c.id).collect();
            variant.push(hand_ranked[pivot + 1].1.id);
            push_zhiheng(&mut local, variant);
            if local.len() >= cap + 4 {
                break;
            }
        }
    }

    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseActiveSkill { cards, .. } => score_zhiheng_action(ctx, view, my_sv, cards),
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn score_zhiheng_action(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    cards: &[CardId],
) -> i32 {
    if cards.is_empty() {
        return -50;
    }
    let mut total_cost = 0i32;
    let mut discarded_hand = 0usize;
    for &id in cards {
        let c = CardView::from_card_id(id);
        if view.my_hand.iter().any(|hc| hc.id == id) {
            discarded_hand += 1;
        }
        total_cost += effective_discard_cost(ctx, view, my_sv, c);
    }
    let empty_hand_bonus = !view.my_hand.is_empty() && discarded_hand == view.my_hand.len();
    let expected_draw = cards.len() as i32 + i32::from(empty_hand_bonus);
    let expected_gain = expected_draw * 60 + if empty_hand_bonus { 18 } else { 0 };
    let net = expected_gain - total_cost;
    if net >= -10 {
        (64 + net / 5).clamp(36, 86)
    } else {
        (net / 3).max(-60)
    }
}

/// Core Window 4: 界刘备【仁德】 depth-aware Top-12 anchor generator.
fn collect_rende_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let min_c = usize::from(skill.min_cards.max(1));
    let max_c = usize::from(skill.max_cards).min(skill.eligible_cards.len());
    if max_c < min_c || skill.valid_targets.is_empty() {
        return;
    }

    let cap = breadth.window_cap(12);
    let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
    if ranked.len() < min_c {
        return;
    }

    // Select top 2-3 high-confidence allies (preferring lowest hostility, burst/low-hand allies).
    let mut candidate_targets: Vec<Seat> = skill.valid_targets.clone();
    candidate_targets.sort_by_key(|&s| {
        let sv = seat_view(view, s);
        let burst_bonus: i32 = if seat_has_active_skill(sv, SkillId::Paoxiao)
            || seat_has_active_skill(sv, SkillId::Wushuang)
            || seat_has_active_skill(sv, SkillId::Jizhi)
            || seat_has_active_skill(sv, SkillId::Zhiheng)
        {
            -8
        } else {
            0
        };
        (ctx.hostility(s) + burst_bonus, sv.hand_count, sv.hp, s.0)
    });
    let target_limit = if breadth.is_tree() { 2 } else { 3 };
    let selected_targets: Vec<Seat> = candidate_targets.into_iter().take(target_limit).collect();

    let overflow = ranked
        .len()
        .saturating_sub(usize::from(my_sv.max_hand_size));
    let non_core: Vec<CardId> = ranked
        .iter()
        .filter(|&&(_, c)| {
            !matches!(
                c.kind,
                CardKind::Peach | CardKind::Nullification | CardKind::Jink
            )
        })
        .map(|&(_, c)| c.id)
        .collect();
    let all_ids: Vec<CardId> = ranked.iter().map(|&(_, c)| c.id).collect();

    let mut local: Vec<Action> = Vec::new();
    let push_rende = |local: &mut Vec<Action>, raw: Vec<CardId>, target: Seat| {
        let cards = canonicalize_cards(raw);
        if cards.len() >= min_c && cards.len() <= max_c {
            push_unique(
                local,
                Action::UseActiveSkill {
                    skill_id: SkillId::Rende,
                    cards,
                    targets: vec![target],
                    option: None,
                },
            );
        }
    };

    for (t_idx, &target) in selected_targets.iter().enumerate() {
        let tv = seat_view(view, target);

        // 1. Exact 2 low-keep cards -> triggers Virtual Card basic use cleanly.
        if ranked.len() >= 2 {
            push_rende(&mut local, vec![ranked[0].1.id, ranked[1].1.id], target);
        }

        // 2. Synergy 2-card gift (e.g. Slash to burst ally, Jink to Leiji ally, Peach to 1-HP ally).
        let synergy_card = if seat_has_active_skill(tv, SkillId::Paoxiao)
            || seat_has_active_skill(tv, SkillId::Wushuang)
        {
            ranked
                .iter()
                .find(|&&(_, c)| c.kind.is_slash())
                .map(|&(_, c)| c.id)
        } else if seat_has_active_skill(tv, SkillId::Leiji) {
            ranked
                .iter()
                .find(|&&(_, c)| c.kind == CardKind::Jink)
                .map(|&(_, c)| c.id)
        } else if tv.hp <= 1 && ctx.hostility(target) <= -30 {
            ranked
                .iter()
                .find(|&&(_, c)| c.kind == CardKind::Peach)
                .map(|&(_, c)| c.id)
        } else {
            None
        };
        if let Some(syn_id) = synergy_card {
            push_rende(&mut local, vec![syn_id], target);
            if let Some(&(_, other)) = ranked.iter().find(|&&(_, c)| c.id != syn_id) {
                push_rende(&mut local, vec![syn_id, other.id], target);
            }
        }

        // 3. Single-card low-keep gift (allows 1+1 split across 2 allies or incremental Rende).
        push_rende(&mut local, vec![ranked[0].1.id], target);

        // 4. Overflow hand gift (shedding cards above max_hand_size).
        if overflow >= 1 && overflow <= ranked.len() {
            push_rende(
                &mut local,
                ranked.iter().take(overflow).map(|&(_, c)| c.id).collect(),
                target,
            );
            let overflow_trigger = overflow.max(2).min(ranked.len());
            push_rende(
                &mut local,
                ranked
                    .iter()
                    .take(overflow_trigger)
                    .map(|&(_, c)| c.id)
                    .collect(),
                target,
            );
        }

        // 5. Defensive keep-core gift (keep Peach/Nullification/Jink, give rest).
        if !non_core.is_empty() {
            push_rende(&mut local, non_core.clone(), target);
        }

        // 6. Full-hand distribution (especially for primary ally or when emptying hand).
        if t_idx == 0 || ctx.hostility(target) <= -30 {
            push_rende(&mut local, all_ids.clone(), target);
        }

        // 7. Alternative 2-card pair `(0, 2)` for primary ally.
        if t_idx == 0 && ranked.len() >= 3 {
            push_rende(&mut local, vec![ranked[0].1.id, ranked[2].1.id], target);
        }
    }

    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseActiveSkill { cards, targets, .. } => {
            score_rende_action(ctx, view, my_sv, cards, targets)
        }
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn score_rende_action(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    cards: &[CardId],
    targets: &[Seat],
) -> i32 {
    let Some(&target) = targets.first() else {
        return -50;
    };
    if cards.is_empty() {
        return -50;
    }
    let h = ctx.hostility(target);
    let cost_sum: i32 = cards.iter().map(|&id| ctx.card_id_keep_value(id)).sum();
    let avg_cost = cost_sum / (cards.len() as i32);
    let triggers_virtual = cards.len() >= 2;
    let wounded = my_sv.hp < my_sv.max_hp;
    let overflow = view
        .my_hand
        .len()
        .saturating_sub(usize::from(my_sv.max_hand_size));
    let overflow_relief = cards.len().min(overflow) as i32 * 18;
    let virtual_bonus = if triggers_virtual {
        if wounded { 42 } else { 22 }
    } else {
        0
    };

    if h <= -30 {
        let ally_bonus = (-h) / 3;
        let full_hand_penalty = if cards.len() == view.my_hand.len()
            && (my_sv.hp <= 2 || ctx.my_role() == sgs_core::Role::Lord)
        {
            30
        } else {
            0
        };
        (24 + ally_bonus + virtual_bonus + overflow_relief - avg_cost / 2 - full_hand_penalty)
            .clamp(-40, 88)
    } else if h <= 0 {
        if wounded && triggers_virtual && avg_cost < 68 {
            (22 + overflow_relief / 2 - avg_cost / 3).clamp(-30, 50)
        } else {
            (-12 - avg_cost / 4 + overflow_relief / 3).min(-2)
        }
    } else if my_sv.hp <= 1 && triggers_virtual && avg_cost < 65 {
        16 - h / 5
    } else {
        -45 - h / 3 - avg_cost / 4
    }
}

/// Core Window 5a: 鲁肃【缔盟】 depth-aware Top-K anchor generator (top 4-6 pairs x minimal-loss bundles).
fn collect_dimeng_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let cap = breadth.window_cap(12);
    let mut pool: Vec<(i32, CardView, bool)> = Vec::with_capacity(skill.eligible_cards.len());
    let equips = equip_cards(my_sv);
    for &id in &skill.eligible_cards {
        if let Some(&hc) = view.my_hand.iter().find(|c| c.id == id) {
            pool.push((effective_discard_cost(ctx, view, my_sv, hc), hc, true));
        } else if let Some(&(_, eq)) = equips.iter().find(|(_, c)| c.id == id) {
            pool.push((effective_discard_cost(ctx, view, my_sv, eq), eq, false));
        }
    }
    pool.sort_by_key(|&(v, c, _)| (v, c.id.0));

    let hand_pool: Vec<(i32, CardView)> = pool
        .iter()
        .filter(|&&(_, _, is_hand)| is_hand)
        .map(|&(v, c, _)| (v, c))
        .collect();
    let equip_pool: Vec<(i32, CardView)> = pool
        .iter()
        .filter(|&&(_, _, is_hand)| !is_hand)
        .map(|&(v, c, _)| (v, c))
        .collect();

    let targets = &skill.valid_targets;
    let mut ranked_pairs: Vec<(i32, Seat, Seat, usize)> = Vec::new();
    for i in 0..targets.len() {
        for j in (i + 1)..targets.len() {
            let (a, b) = if targets[i].0 < targets[j].0 {
                (targets[i], targets[j])
            } else {
                (targets[j], targets[i])
            };
            let ha = usize::from(seat_view(view, a).hand_count);
            let hb = usize::from(seat_view(view, b).hand_count);
            if ha + hb == 0 {
                continue;
            }
            let diff = ha.abs_diff(hb);
            if diff > pool.len() {
                continue;
            }
            let min_cost: i32 = pool.iter().take(diff).map(|&(v, _, _)| v).sum();
            let sc = dimeng_pair_score(ctx, view, a, b, min_cost);
            ranked_pairs.push((sc, a, b, diff));
        }
    }
    ranked_pairs.sort_by(|x, y| {
        y.0.cmp(&x.0)
            .then_with(|| x.1.0.cmp(&y.1.0))
            .then_with(|| x.2.0.cmp(&y.2.0))
    });

    let pair_limit = if breadth.is_tree() { 2 } else { 6 };
    let mut local: Vec<Action> = Vec::new();
    let push_dimeng = |local: &mut Vec<Action>, raw: Vec<CardId>, a: Seat, b: Seat| {
        let cards = canonicalize_cards(raw);
        let pair = if a.0 < b.0 { vec![a, b] } else { vec![b, a] };
        push_unique(
            local,
            Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards,
                targets: pair,
                option: None,
            },
        );
    };

    for (pair_idx, &(sc, a, b, diff)) in ranked_pairs.iter().take(pair_limit).enumerate() {
        // Keep beneficial pairs and top exploration pairs at root; avoid pure griefing in tree.
        if breadth.is_tree() && sc <= 0 && pair_idx > 0 {
            continue;
        }
        if sc <= -60 && pair_idx > 0 {
            continue;
        }

        if diff == 0 {
            push_dimeng(&mut local, Vec::new(), a, b);
            continue;
        }

        // Bundle 1: minimal-loss bundle across hand + equips.
        let bundle1: Vec<CardId> = pool.iter().take(diff).map(|&(_, c, _)| c.id).collect();
        let used_equip = pool.iter().take(diff).any(|&(_, _, is_hand)| !is_hand);
        push_dimeng(&mut local, bundle1.clone(), a, b);

        // Bundle 2: hand-only vs equip-inclusive vs boundary-swap alternative.
        if !breadth.is_tree() {
            if used_equip && hand_pool.len() >= diff {
                push_dimeng(
                    &mut local,
                    hand_pool.iter().take(diff).map(|&(_, c)| c.id).collect(),
                    a,
                    b,
                );
            } else if !used_equip && !equip_pool.is_empty() {
                let mut alt: Vec<CardId> = hand_pool
                    .iter()
                    .take(diff - 1)
                    .map(|&(_, c)| c.id)
                    .collect();
                alt.push(equip_pool[0].1.id);
                if alt.len() == diff {
                    push_dimeng(&mut local, alt, a, b);
                }
            }
            if pool.len() > diff {
                let mut swap_alt: Vec<CardId> =
                    pool.iter().take(diff - 1).map(|&(_, c, _)| c.id).collect();
                swap_alt.push(pool[diff].1.id);
                push_dimeng(&mut local, swap_alt, a, b);
            }
        }
    }

    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseActiveSkill { cards, targets, .. } => {
            score_dimeng_action(ctx, view, my_sv, cards, targets)
        }
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn dimeng_pair_score(
    ctx: &EvalContext,
    view: &PlayerView,
    a: Seat,
    b: Seat,
    discard_cost: i32,
) -> i32 {
    let ha = usize::from(seat_view(view, a).hand_count);
    let hb = usize::from(seat_view(view, b).hand_count);
    let host_a = ctx.hostility(a);
    let host_b = ctx.hostility(b);
    let swing = if ha > hb {
        ((ha - hb) as i32 * (host_a - host_b)) / 3
    } else if hb > ha {
        ((hb - ha) as i32 * (host_b - host_a)) / 3
    } else {
        // Equal hand swap: slight negative unless disrupting known ally/enemy structure.
        -12
    };
    swing - discard_cost / 2
}

fn score_dimeng_action(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    cards: &[CardId],
    targets: &[Seat],
) -> i32 {
    if targets.len() < 2 {
        return -50;
    }
    let discard_cost: i32 = cards
        .iter()
        .map(|&id| effective_discard_cost(ctx, view, my_sv, CardView::from_card_id(id)))
        .sum();
    let net = dimeng_pair_score(ctx, view, targets[0], targets[1], discard_cost);
    if net > 0 {
        (58 + net / 4).clamp(20, 118)
    } else {
        (net / 2 - 10).max(-80)
    }
}

#[inline]
fn virtual_pair_color(c0: CardColor, c1: CardColor) -> CardColor {
    match (c0, c1) {
        (CardColor::Red, CardColor::Red) => CardColor::Red,
        (CardColor::Black, CardColor::Black) => CardColor::Black,
        _ => CardColor::Colorless,
    }
}

/// Medium Window 1: 【丈八蛇矛】 (`PlayPhase`) explicit Red+Red, Black+Black, and Colorless pairs.
fn collect_spear_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    my_sv: &sgs_core::SeatPublicView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let all_ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 30);
    if all_ranked.len() < 2 {
        return;
    }

    let cap = breadth.window_cap(9);
    let pairs = generate_spear_color_pairs(&all_ranked, !breadth.is_tree());

    let target_limit = if breadth.is_tree() { 1 } else { 2 };
    let max_t = usize::from(skill.max_targets.max(1));
    let mut local: Vec<Action> = Vec::new();

    for (c0, c1) in pairs {
        let cards = canonicalize_cards(vec![c0.id, c1.id]);
        let vcolor = virtual_pair_color(c0.color, c1.color);
        let targets = effective_skill_targets(skill, &cards);
        let mut scored_targets: Vec<(i32, Seat)> = targets
            .into_iter()
            .map(|t| {
                (
                    slash_target_score(ctx, view, me, CardKind::Slash, vcolor, t),
                    t,
                )
            })
            .filter(|&(sc, _)| sc > 0)
            .collect();
        scored_targets.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

        // Single-target Spear candidates (top 1..=2 hostile targets)
        for &(_, t) in scored_targets.iter().take(target_limit) {
            push_unique(
                &mut local,
                Action::UseCard {
                    cards: cards.clone(),
                    targets: vec![t],
                    as_card: skill.output_kind,
                    recast: false,
                    skill_id: Some(SkillId::Spear),
                },
            );
        }

        // Multi-target Spear candidate when `max_targets >= 2` (e.g. Tianyi::Won)
        if max_t >= 2 && scored_targets.len() >= 2 {
            let multi: Vec<Seat> = scored_targets.iter().take(max_t).map(|&(_, t)| t).collect();
            push_unique(
                &mut local,
                Action::UseCard {
                    cards,
                    targets: multi,
                    as_card: skill.output_kind,
                    recast: false,
                    skill_id: Some(SkillId::Spear),
                },
            );
        }
    }

    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseCard { cards, targets, .. } => {
            score_spear_action(ctx, view, me, my_sv, cards, targets)
        }
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn score_spear_action(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    my_sv: &sgs_core::SeatPublicView,
    cards: &[CardId],
    targets: &[Seat],
) -> i32 {
    if cards.len() != 2 || targets.is_empty() {
        return -50;
    }
    let c0 = CardView::from_card_id(cards[0]);
    let c1 = CardView::from_card_id(cards[1]);
    let vcolor = virtual_pair_color(c0.color, c1.color);
    let cost_sum = ctx.card_keep_value(c0) + ctx.card_keep_value(c1);

    let mut target_sum = 0i32;
    let mut lethal_bonus = 0i32;
    for &t in targets {
        let sc = slash_target_score(ctx, view, me, CardKind::Slash, vcolor, t);
        if sc <= 0 {
            return -60;
        }
        target_sum += sc;
        if seat_view(view, t).hp <= 1 {
            lethal_bonus += 35;
        }
    }

    let overflow_bonus = if view.my_hand.len() > usize::from(my_sv.max_hand_size).max(1) {
        48
    } else {
        0
    };
    let drunk_bonus = if my_sv.drunk { 24 } else { 0 };
    let core_penalty = if matches!(c0.kind, CardKind::Peach | CardKind::Nullification)
        || matches!(c1.kind, CardKind::Peach | CardKind::Nullification)
    {
        35
    } else {
        0
    };

    let raw = 38 + target_sum / 3 + lethal_bonus + overflow_bonus + drunk_bonus
        - cost_sum / 2
        - core_penalty;
    if cost_sum < 105 || overflow_bonus > 0 || lethal_bonus > 0 || drunk_bonus > 0 {
        raw.clamp(-40, 108)
    } else {
        raw.min(-5)
    }
}

/// Medium Window 2: 【乱击】 (`PlayPhase`) Top-K same-suit pairs across all legal suits.
fn collect_luanji_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let cap = breadth.window_cap(8);
    let mut by_suit: [Vec<(i32, CardView)>; 4] = Default::default();
    for (v, c) in ctx.rank_eligible_cards(view, &skill.eligible_cards, 25) {
        by_suit[c.suit as usize].push((v, c));
    }

    let mut local: Vec<Action> = Vec::new();
    for bucket in &mut by_suit {
        if bucket.len() < 2 {
            continue;
        }
        bucket.sort_by_key(|&(v, c)| (v, c.id.0));
        let pair_indices: &[(usize, usize)] = if breadth.is_tree() {
            &[(0, 1)]
        } else {
            &[(0, 1), (0, 2), (1, 2)]
        };
        for &(i, j) in pair_indices {
            if j < bucket.len() {
                let cards = canonicalize_cards(vec![bucket[i].1.id, bucket[j].1.id]);
                push_unique(
                    &mut local,
                    Action::UseCard {
                        cards,
                        targets: Vec::new(),
                        as_card: skill.output_kind,
                        recast: false,
                        skill_id: Some(SkillId::Luanji),
                    },
                );
            }
        }
    }

    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseCard { cards, .. } => score_luanji_action(ctx, view, me, cards),
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn score_luanji_action(ctx: &EvalContext, view: &PlayerView, me: Seat, cards: &[CardId]) -> i32 {
    if cards.len() != 2 {
        return -50;
    }
    let c0 = CardView::from_card_id(cards[0]);
    let c1 = CardView::from_card_id(cards[1]);
    if c0.suit != c1.suit {
        return -100;
    }
    let net = luanji_net_score(ctx, view, me, c0.color);
    let cost_sum = ctx.card_keep_value(c0) + ctx.card_keep_value(c1);
    let peach_penalty = if c0.kind == CardKind::Peach || c1.kind == CardKind::Peach {
        45
    } else {
        0
    };
    if net > 15 && cost_sum <= 165 {
        (52 + net - cost_sum / 4 - peach_penalty).clamp(-50, 112)
    } else {
        (net - cost_sum / 3 - peach_penalty - 20).min(-10)
    }
}

/// Medium Window 3: 【结姻】 (`PlayPhase`) Top-K `(target, 2-card discard)` anchors.
fn collect_jieyin_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
    if ranked.len() < 2 || skill.valid_targets.is_empty() {
        return;
    }

    let cap = breadth.window_cap(8);
    let mut targets: Vec<Seat> = skill
        .valid_targets
        .iter()
        .copied()
        .filter(|&s| ctx.hostility(s) <= 0 || my_sv.hp < my_sv.max_hp)
        .collect();
    if targets.is_empty() {
        return;
    }
    targets.sort_by_key(|&s| (ctx.hostility(s), seat_view(view, s).hp, s.0));
    let target_limit = if breadth.is_tree() { 2 } else { 3 };

    let mut pairs: Vec<Vec<CardId>> = Vec::new();
    let mut push_pair = |a: CardId, b: CardId| {
        if a == b {
            return;
        }
        let c = canonicalize_cards(vec![a, b]);
        if !pairs.contains(&c) {
            pairs.push(c);
        }
    };
    push_pair(ranked[0].1.id, ranked[1].1.id);
    if !breadth.is_tree() && ranked.len() >= 3 {
        push_pair(ranked[0].1.id, ranked[2].1.id);
        push_pair(ranked[1].1.id, ranked[2].1.id);
        // Defensive-preserving pair avoiding Peach/Jink/Nullification if available.
        let non_def: Vec<CardId> = ranked
            .iter()
            .filter(|&&(_, c)| {
                !matches!(
                    c.kind,
                    CardKind::Peach | CardKind::Jink | CardKind::Nullification
                )
            })
            .map(|&(_, c)| c.id)
            .collect();
        if non_def.len() >= 2 {
            push_pair(non_def[0], non_def[1]);
        }
    }

    let mut local: Vec<Action> = Vec::new();
    for &t in targets.iter().take(target_limit) {
        for pair in &pairs {
            push_unique(
                &mut local,
                Action::UseActiveSkill {
                    skill_id: SkillId::Jieyin,
                    cards: pair.clone(),
                    targets: vec![t],
                    option: None,
                },
            );
        }
    }

    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseActiveSkill { cards, targets, .. } => {
            score_jieyin_action(ctx, view, my_sv, cards, targets)
        }
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn score_jieyin_action(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    cards: &[CardId],
    targets: &[Seat],
) -> i32 {
    if cards.len() != 2 {
        return -50;
    }
    let Some(&target) = targets.first() else {
        return -50;
    };
    let h = ctx.hostility(target);
    let tv = seat_view(view, target);
    let self_heal = if my_sv.hp < my_sv.max_hp {
        if my_sv.hp <= 1 {
            72
        } else if my_sv.hp == 2 {
            48
        } else {
            34
        }
    } else {
        0
    };
    let target_val = if h <= -20 {
        (-h) / 2 + if tv.hp <= 1 { 25 } else { 10 }
    } else if h <= 0 {
        10
    } else {
        -h / 2 - 15
    };
    let cost_sum = ctx.card_id_keep_value(cards[0]) + ctx.card_id_keep_value(cards[1]);
    let net = self_heal + target_val - cost_sum / 3;
    if h <= -20 || my_sv.hp <= 2 {
        (42 + net).clamp(-30, 108)
    } else {
        (net - 15).min(20)
    }
}

/// Medium Window 5: 【离间】 (`PlayPhase`, `ordered_targets == true`) Top-K ordered `(t1, t2)` pairs.
fn collect_lijian_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    let mut ranked_cards: Vec<(i32, CardView, bool)> =
        Vec::with_capacity(skill.eligible_cards.len());
    let equips = equip_cards(my_sv);
    for &id in &skill.eligible_cards {
        if let Some(&hc) = view.my_hand.iter().find(|c| c.id == id) {
            ranked_cards.push((effective_discard_cost(ctx, view, my_sv, hc), hc, true));
        } else if let Some(&(_, eq)) = equips.iter().find(|(_, c)| c.id == id) {
            ranked_cards.push((effective_discard_cost(ctx, view, my_sv, eq), eq, false));
        }
    }
    ranked_cards.sort_by_key(|&(v, c, _)| (v, c.id.0));
    if ranked_cards.is_empty() {
        return;
    }

    let slot2 = if skill.secondary_valid_targets.is_empty() {
        &skill.valid_targets
    } else {
        &skill.secondary_valid_targets
    };

    let mut pairs: Vec<(i32, Seat, Seat)> = Vec::new();
    for &t1 in &skill.valid_targets {
        for &t2 in slot2 {
            if t1 == t2 {
                continue;
            }
            let sc = lijian_pair_score(ctx, view, t1, t2);
            if sc > 20 {
                pairs.push((sc, t1, t2));
            }
        }
    }
    pairs.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.0.cmp(&b.1.0))
            .then_with(|| a.2.0.cmp(&b.2.0))
    });
    if pairs.is_empty() {
        return;
    }

    let cap = breadth.window_cap(10);
    let pair_limit = if breadth.is_tree() { 2 } else { 6 };
    let cheapest_id = ranked_cards[0].1.id;
    let alt_cost_id = ranked_cards
        .iter()
        .skip(1)
        .find(|&&(_, _, is_hand)| is_hand != ranked_cards[0].2)
        .or_else(|| ranked_cards.get(1))
        .map(|&(_, c, _)| c.id);

    let mut local: Vec<Action> = Vec::new();
    for (idx, &(_, t1, t2)) in pairs.iter().take(pair_limit).enumerate() {
        push_unique(
            &mut local,
            Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                cards: vec![cheapest_id],
                targets: vec![t1, t2],
                option: None,
            },
        );
        if !breadth.is_tree()
            && idx < 2
            && let Some(alt_id) = alt_cost_id
        {
            push_unique(
                &mut local,
                Action::UseActiveSkill {
                    skill_id: SkillId::Lijian,
                    cards: vec![alt_id],
                    targets: vec![t1, t2],
                    option: None,
                },
            );
        }
    }

    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseActiveSkill { cards, targets, .. } => {
            score_lijian_action(ctx, view, my_sv, cards, targets)
        }
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn lijian_pair_score(ctx: &EvalContext, view: &PlayerView, t1: Seat, t2: Seat) -> i32 {
    let h1 = ctx.hostility(t1);
    let h2 = ctx.hostility(t2);
    if h1 <= 0 && h2 <= 0 {
        return -100;
    }
    let sv1 = seat_view(view, t1);
    let sv2 = seat_view(view, t2);
    // `t2` uses virtual Duel on `t1`; `t1` must respond Slash first!
    let mut sc = h1 * 2 + h2;
    if h1 > 0 {
        if sv1.hand_count == 0 {
            sc += 45;
        } else if sv1.hand_count == 1 {
            sc += 20;
        }
        if sv1.hp <= 1 {
            sc += 35;
        }
        if seat_has_active_skill(sv2, SkillId::Wushuang) {
            sc += 28;
        }
        if sv2.hand_count > sv1.hand_count {
            sc += i32::from((sv2.hand_count - sv1.hand_count).min(3)) * 10;
        }
    }
    if h2 < -20 && sv2.hp <= 2 && sv1.hand_count >= 2 {
        sc -= 60;
    }
    sc
}

fn score_lijian_action(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    cards: &[CardId],
    targets: &[Seat],
) -> i32 {
    if cards.len() != 1 || targets.len() != 2 {
        return -50;
    }
    let pair_sc = lijian_pair_score(ctx, view, targets[0], targets[1]);
    let cost = effective_discard_cost(ctx, view, my_sv, CardView::from_card_id(cards[0]));
    if pair_sc > 40 {
        (56 + pair_sc / 6 - cost / 4).clamp(15, 108)
    } else {
        (pair_sc / 4 - cost / 3 - 20).min(-10)
    }
}

struct IronChainParams<'a> {
    card_id: CardId,
    valid_targets: &'a [Seat],
    max_targets: usize,
    can_recast: bool,
    as_card: Option<CardKind>,
    skill_id: Option<SkillId>,
    breadth: CandidateBreadth,
}

/// Medium Window 6: 【铁索连环】 & 【连环】 Top-K (`Recast`, 2-enemy chain, 1-ally unchain, mixed).
fn collect_iron_chain_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    params: IronChainParams<'_>,
    out: &mut Vec<Action>,
) {
    let IronChainParams {
        card_id,
        valid_targets,
        max_targets,
        can_recast,
        as_card,
        skill_id,
        breadth,
    } = params;
    let cap = breadth.window_cap(8);
    let mut unchained_enemies: Vec<(i32, Seat)> = valid_targets
        .iter()
        .copied()
        .filter_map(|t| {
            let tv = seat_view(view, t);
            let h = ctx.hostility(t);
            (!tv.chained && h > 0).then_some((h, t))
        })
        .collect();
    unchained_enemies.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

    let mut chained_allies: Vec<(i32, Seat)> = valid_targets
        .iter()
        .copied()
        .filter_map(|t| {
            let tv = seat_view(view, t);
            let h = ctx.hostility(t);
            (tv.chained && h <= -30).then_some((-h, t))
        })
        .collect();
    chained_allies.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

    let any_enemy_chained = (0..SEAT_COUNT).any(|s| {
        let seat = Seat(s);
        let sv = seat_view(view, seat);
        sv.alive && sv.chained && ctx.hostility(seat) > 0
    });

    let mut local: Vec<Action> = Vec::new();
    let push_ic = |local: &mut Vec<Action>, mut targets: Vec<Seat>, recast: bool| {
        targets.sort_unstable_by_key(|s| s.0);
        targets.dedup();
        push_unique(
            local,
            Action::UseCard {
                cards: vec![card_id],
                targets,
                as_card,
                recast,
                skill_id,
            },
        );
    };

    // 1. Recast (`GLOSSARY.md`: independent play-phase action, cannot be nullified).
    if can_recast {
        push_ic(&mut local, Vec::new(), true);
    }

    // 2. 1-ally unchain & 2-ally unchain.
    if max_targets >= 1 {
        let ally_lim = if breadth.is_tree() { 1 } else { 2 };
        for &(_, ally) in chained_allies.iter().take(ally_lim) {
            push_ic(&mut local, vec![ally], false);
        }
    }
    if max_targets >= 2 && chained_allies.len() >= 2 {
        push_ic(
            &mut local,
            vec![chained_allies[0].1, chained_allies[1].1],
            false,
        );
    }

    // 3. Mixed 1-enemy chain + 1-ally unchain pairs.
    if max_targets >= 2 && !chained_allies.is_empty() && !unchained_enemies.is_empty() {
        let enemy_lim = if breadth.is_tree() { 1 } else { 2 };
        for &(_, enemy) in unchained_enemies.iter().take(enemy_lim) {
            push_ic(&mut local, vec![chained_allies[0].1, enemy], false);
        }
    }

    // 4. 2-enemy chain pairs (exposed even without own elemental damage for MCTS exploration).
    if max_targets >= 2 && unchained_enemies.len() >= 2 {
        let pool_len = unchained_enemies
            .len()
            .min(if breadth.is_tree() { 2 } else { 4 });
        for i in 0..pool_len {
            for j in (i + 1)..pool_len {
                push_ic(
                    &mut local,
                    vec![unchained_enemies[i].1, unchained_enemies[j].1],
                    false,
                );
            }
        }
    }

    // 5. Single-enemy chain when another enemy is already chained.
    if max_targets >= 1 && any_enemy_chained && !unchained_enemies.is_empty() {
        push_ic(&mut local, vec![unchained_enemies[0].1], false);
    }

    let card_cost = if skill_id.is_some() {
        ctx.card_id_keep_value(card_id)
    } else {
        0
    };
    let trimmed = trim_top_k_candidates(local, cap, None, |a| match a {
        Action::UseCard {
            targets, recast, ..
        } => score_iron_chain_action(ctx, view, targets, *recast, card_cost, skill_id.is_some()),
        _ => -500,
    });
    for act in trimmed {
        push_unique(out, act);
    }
}

fn score_iron_chain_action(
    ctx: &EvalContext,
    view: &PlayerView,
    targets: &[Seat],
    recast: bool,
    card_cost: i32,
    is_lianhuan: bool,
) -> i32 {
    if recast {
        if is_lianhuan {
            return if card_cost < 60 {
                64
            } else {
                32 - card_cost / 2
            };
        }
        return 68;
    }
    if targets.is_empty() {
        return -50;
    }
    if is_lianhuan && card_cost >= 72 {
        return -20;
    }

    let mut unchained_ally_count = 0i32;
    let mut chained_enemy_count = 0i32;
    let mut hostility_sum = 0i32;
    for &t in targets {
        let sv = seat_view(view, t);
        let h = ctx.hostility(t);
        if sv.chained && h <= -30 {
            unchained_ally_count += 1;
            hostility_sum += -h;
        } else if !sv.chained && h > 0 {
            chained_enemy_count += 1;
            hostility_sum += h;
        } else {
            hostility_sum -= 45;
        }
    }

    let base_lianhuan_offset = if is_lianhuan { -2 } else { 0 };
    if unchained_ally_count > 0 && chained_enemy_count > 0 {
        73 + base_lianhuan_offset + (hostility_sum / 40).min(8)
    } else if unchained_ally_count > 0 {
        70 + base_lianhuan_offset + unchained_ally_count * 2
    } else if chained_enemy_count >= 2 && ctx.has_elemental_damage() {
        72 + base_lianhuan_offset + (hostility_sum / 40).min(8)
    } else if chained_enemy_count >= 1 && ctx.has_elemental_damage() {
        66 + base_lianhuan_offset
    } else if chained_enemy_count >= 2 {
        // Legal tactical setup for allies, but ranked below Recast (68 / 64) when no own elemental card.
        22 + (hostility_sum / 50).min(10)
    } else {
        -10
    }
}

#[derive(Copy, Clone, Debug)]
struct QuhuTargetEval {
    combined: i32,
    win_score: i32,
    jieming_score: i32,
}

/// Inspect dying-save (`Peach`/`Alcohol`) headroom after spending 1 card in `Pindian` without
/// double-counting a single save card as both high-rank Pindian ammo and post-Pindian recovery.
fn pindian_save_profile(view: &PlayerView) -> (bool, u8) {
    let mut save_count = 0usize;
    let mut max_non_save_rank = 0u8;
    for c in &view.my_hand {
        if matches!(c.kind, CardKind::Peach | CardKind::Alcohol) {
            save_count += 1;
        } else {
            max_non_save_rank = max_non_save_rank.max(c.rank.value());
        }
    }
    if save_count >= 2 {
        let max_all = view
            .my_hand
            .iter()
            .map(|c| c.rank.value())
            .max()
            .unwrap_or(0);
        (true, max_all)
    } else if save_count == 1 && max_non_save_rank > 0 {
        (true, max_non_save_rank)
    } else {
        (false, 0)
    }
}

fn eval_quhu_target(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    target: Seat,
) -> QuhuTargetEval {
    let tv = seat_view(view, target);
    let h_t = ctx.hostility(target);
    let max_r = ctx.my_max_hand_rank();
    let min_r = ctx.my_min_hand_rank();
    let (has_save_after_lose, max_rank_keeping_save) = pindian_save_profile(view);
    // At 1 HP, only treat a save as backing our win attempt if we actually keep a save card
    // when pitching a strong card (avoid double-counting a single high-rank Peach/Alcohol).
    let has_backed_save_for_win = has_save_after_lose && max_rank_keeping_save >= max_r.min(10);
    let effective_win_rank = if my_sv.hp <= 1 && has_backed_save_for_win {
        max_rank_keeping_save
    } else {
        max_r
    };

    let mut best_victim_score: Option<i32> = None;
    let mut best_hostile_victim: Option<i32> = None;
    for s in 0..SEAT_COUNT {
        let victim = Seat(s);
        if victim == target || !view_in_attack_range(view, target, victim) {
            continue;
        }
        let v_sc = quhu_damage_victim_score(ctx, view, victim);
        best_victim_score = Some(best_victim_score.map_or(v_sc, |cur| cur.max(v_sc)));
        if ctx.hostility(victim) > 0 {
            best_hostile_victim = Some(best_hostile_victim.map_or(v_sc, |cur| cur.max(v_sc)));
        }
    }

    let jieming_draw = jieming_post_pindian_refill_draw(ctx, view, my_sv, Some(target));
    let safe_for_loss = quhu_jieming_safe_hp(ctx.my_role(), my_sv.hp);

    // 1-HP survival guard: losing Pindian at 1 HP triggers Dying before Jieming resolves.
    if my_sv.hp <= 1
        && !has_backed_save_for_win
        && (max_r < 12 || (tv.hand_count >= 2 && max_r < 13) || best_hostile_victim.is_none())
    {
        return QuhuTargetEval {
            combined: -60,
            win_score: -60,
            jieming_score: -60,
        };
    }

    // Channel A: Win Pindian -> strip 1 card from `target` + redirect 1 Normal Damage in `target`'s range.
    let win_outcome = if let Some(v_sc) = best_hostile_victim {
        let damage_val = 40 + (v_sc / 4).clamp(5, 42);
        let strip_val = if h_t > 0 {
            if tv.hand_count <= 2 { 18 } else { 12 }
        } else if h_t < -20 {
            -16
        } else {
            0
        };
        damage_val + strip_val
    } else if best_victim_score.is_none() {
        if h_t > 0 { 16 } else { -35 }
    } else if best_victim_score.is_some_and(|sc| sc > 0) {
        20 + if h_t > 0 { 10 } else { 0 }
    } else {
        -45
    };

    let rank_adj = match effective_win_rank {
        12..=13 => 16,
        10..=11 => 8,
        9 => 2,
        7..=8 => {
            if tv.hand_count >= 3 {
                -18
            } else {
                -10
            }
        }
        _ => -35,
    };
    let opp_cards_pen = -((i32::from(tv.hand_count).clamp(1, 5) - 1) * 4);
    let loss_risk = if my_sv.hp <= 1 {
        if has_backed_save_for_win { -28 } else { -55 }
    } else if safe_for_loss && jieming_draw >= 2 {
        10
    } else if effective_win_rank <= 7 {
        -22
    } else if effective_win_rank <= 9 {
        -12
    } else {
        0
    };
    let win_score = win_outcome + rank_adj + opp_cards_pen + loss_risk;

    // Channel B: Intentional Pindian loss -> 1 Normal Damage -> Jieming card refill for self or ally.
    let jieming_score = if safe_for_loss && jieming_draw >= 2 {
        let base_draw = match jieming_draw {
            2 => 42,
            3 => 62,
            _ => 74,
        };
        let target_adj = if h_t > 0 {
            12
        } else if h_t < -20 {
            let t_cap = usize::from(tv.max_hp.clamp(0, 5) as u8);
            if usize::from(tv.hand_count) < t_cap {
                6
            } else if tv.hand_count >= 3 {
                -6
            } else {
                -18
            }
        } else {
            2
        };
        let hp_adj = if my_sv.hp >= 3 {
            10
        } else if jieming_draw >= 3 || has_save_after_lose {
            -4
        } else {
            -26
        };
        let lose_rank_adj = if min_r <= 5 {
            8
        } else if min_r <= 8 {
            2
        } else if min_r >= 10 {
            -18
        } else {
            -6
        };
        let opp_beat_bonus = if tv.hand_count >= 2 { 6 } else { 0 };
        let accidental_win_pen = if best_hostile_victim.is_none()
            && best_victim_score.is_some_and(|sc| sc < 0)
            && min_r >= 6
        {
            -15
        } else {
            0
        };
        base_draw + target_adj + hp_adj + lose_rank_adj + opp_beat_bonus + accidental_win_pen
    } else {
        -60
    };

    let mut combined = win_score.max(jieming_score);
    if win_score > 20 && jieming_score > 20 {
        combined += 8;
    }
    QuhuTargetEval {
        combined: combined.clamp(-60, 92),
        win_score,
        jieming_score,
    }
}

/// Generate bounded `SkillId::Quhu` target candidates covering both high-rank damage redirects
/// (including neutral/allied higher-HP seats whose attack range covers hostile seats) and
/// safe intentional-loss `Jieming` refill targets.
fn collect_quhu_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    skill: &UsableSkillHint,
    breadth: CandidateBreadth,
    out: &mut Vec<Action>,
) {
    if skill.valid_targets.is_empty() {
        return;
    }
    let mut scored: Vec<(QuhuTargetEval, Seat)> = skill
        .valid_targets
        .iter()
        .copied()
        .map(|t| (eval_quhu_target(ctx, view, my_sv, t), t))
        .collect();
    scored.sort_by(|a, b| {
        b.0.combined
            .cmp(&a.0.combined)
            .then_with(|| a.1.0.cmp(&b.1.0))
    });

    let make_action = |t: Seat| Action::UseActiveSkill {
        skill_id: SkillId::Quhu,
        cards: Vec::new(),
        targets: vec![t],
        option: None,
    };

    if breadth.is_tree() {
        if let Some(&(ev0, t0)) = scored.first()
            && ev0.combined > 0
        {
            push_unique(out, make_action(t0));
            if breadth.max_candidates() >= 2
                && let Some(&(ev1, t1)) = scored.get(1)
                && ev1.combined > 0
                && ev0.combined - ev1.combined <= 12
            {
                push_unique(out, make_action(t1));
            }
        }
        return;
    }

    let mut chosen: Vec<Seat> = Vec::with_capacity(3);
    for &(ev, t) in scored.iter().take(2) {
        if ev.combined > -20 && !chosen.contains(&t) {
            chosen.push(t);
        }
    }
    if chosen.len() < 3
        && let Some(&(_, best_win_t)) =
            scored
                .iter()
                .filter(|&&(ev, _)| ev.win_score > 0)
                .max_by(|a, b| {
                    a.0.win_score
                        .cmp(&b.0.win_score)
                        .then_with(|| b.1.0.cmp(&a.1.0))
                })
        && !chosen.contains(&best_win_t)
    {
        chosen.push(best_win_t);
    }
    if chosen.len() < 3
        && let Some(&(_, best_jm_t)) = scored
            .iter()
            .filter(|&&(ev, _)| ev.jieming_score > 0)
            .max_by(|a, b| {
                a.0.jieming_score
                    .cmp(&b.0.jieming_score)
                    .then_with(|| b.1.0.cmp(&a.1.0))
            })
        && !chosen.contains(&best_jm_t)
    {
        chosen.push(best_jm_t);
    }

    for t in chosen {
        push_unique(out, make_action(t));
    }
}

fn score_quhu_action(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
    targets: &[Seat],
) -> i32 {
    let Some(&target) = targets.first() else {
        return -50;
    };
    eval_quhu_target(ctx, view, my_sv, target).combined
}
