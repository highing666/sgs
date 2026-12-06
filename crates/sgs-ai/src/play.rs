//! `PromptKind::PlayPhase` Top-K candidate generator and `HeuristicPrior` action scorer,
//! using precomputed `EvalContext` (O(1) hostility & card valuation).

use sgs_core::{
    Action, CardColor, CardId, CardKind, CardView, EquipSlot, PlayableCardHint, PlayerView,
    RangeBypassRule, SEAT_COUNT, Seat, SkillId, Suit, UsableSkillHint, card_def,
};

use crate::eval::{
    EvalContext, equip_quality, general_has_skill, seat_has_active_skill, seat_view,
};

/// Push a deduplicated candidate `Action` into `out`.
#[inline]
fn push_unique(out: &mut Vec<Action>, action: Action) {
    if !out.contains(&action) {
        out.push(action);
    }
}

/// Generate bounded legal candidate `Action`s for `PromptKind::PlayPhase`.
pub(crate) fn generate_play_phase_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    playable_cards: &[PlayableCardHint],
    usable_skills: &[UsableSkillHint],
    max_candidates: usize,
) -> Vec<Action> {
    let Some(me) = ctx.me() else {
        return vec![Action::EndPlayPhase];
    };
    let mut out = Vec::with_capacity(playable_cards.len() + usable_skills.len() + 2);

    // 1. Physical playable cards (guaranteed legal by server `PlayableCardHint`).
    for hint in playable_cards {
        collect_card_candidates(ctx, view, me, hint, &mut out);
    }

    // 2. Active & conversion skills from server `UsableSkillHint`.
    for skill in usable_skills {
        collect_skill_candidates(ctx, view, skill, &mut out);
    }

    // Always include `EndPlayPhase` so `PolicyPrior` can choose to stop playing.
    push_unique(&mut out, Action::EndPlayPhase);

    if out.len() > max_candidates.max(1) {
        // Keep highest heuristic-priority candidates plus `EndPlayPhase` within the Top-K cap.
        let mut ranked: Vec<(i32, usize, Action)> = out
            .into_iter()
            .enumerate()
            .map(|(idx, act)| {
                let sc = score_play_phase_action(ctx, view, playable_cards, usable_skills, &act);
                (sc, idx, act)
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let cap = max_candidates.max(1);
        let mut trimmed: Vec<Action> = ranked.into_iter().take(cap).map(|(_, _, a)| a).collect();
        if !trimmed.contains(&Action::EndPlayPhase) && cap > 1 {
            trimmed.pop();
            trimmed.push(Action::EndPlayPhase);
        }
        return trimmed;
    }

    out
}

fn collect_card_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    hint: &PlayableCardHint,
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
                // If single-target Slash has a close runner-up target, also expose it to Top-K!
                if max_t == 1 && scored.len() >= 2 && scored[0].0 - scored[1].0 <= 12 {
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
            if let Some((_, target)) = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| (delayed_trick_target_score(ctx, view, t), t))
                .filter(|&(sc, _)| sc > 15)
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
        CardKind::Snatch | CardKind::Dismantlement => {
            if let Some((_, target)) = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| (control_trick_target_score(ctx, view, t), t))
                .filter(|&(sc, _)| sc > 15)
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
        CardKind::Duel => {
            let my_sv = seat_view(view, me);
            if let Some((_, target)) = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| (duel_target_score(ctx, view, my_sv, t), t))
                .filter(|&(sc, _)| sc > 20)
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
            let chain_candidates = rank_iron_chain_targets(ctx, view, &hint.valid_targets);
            let max_t = usize::from(hint.max_targets);
            if ctx.has_elemental_damage() && chain_candidates.len() >= 2 && max_t >= 2 {
                push_unique(
                    out,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: vec![chain_candidates[0].1, chain_candidates[1].1],
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
            if hint.can_recast {
                push_unique(
                    out,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: true,
                        skill_id: None,
                    },
                );
            }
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
    out: &mut Vec<Action>,
) {
    let Some(me) = ctx.me() else {
        return;
    };
    let my_sv = seat_view(view, me);

    match skill.skill_id {
        SkillId::Zhiheng => {
            let ranked: Vec<(i32, CardView)> = ctx
                .sorted_hand_asc()
                .iter()
                .copied()
                .filter(|&(_, c)| skill.eligible_cards.contains(&c.id))
                .collect();
            let low: Vec<CardId> = ranked
                .iter()
                .filter(|&&(v, _)| v < 68)
                .map(|&(_, c)| c.id)
                .collect();
            let chosen = if !low.is_empty() {
                low
            } else if ranked.len() <= 2 && !ranked.is_empty() {
                if ranked.iter().all(|&(_, c)| c.kind != CardKind::Peach) {
                    ranked.iter().map(|&(_, c)| c.id).collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if !chosen.is_empty() {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Zhiheng,
                        cards: chosen,
                        targets: Vec::new(),
                        option: None,
                    },
                );
            }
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
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if ranked.len() >= 2 {
                let target = skill
                    .valid_targets
                    .iter()
                    .copied()
                    .filter(|&s| ctx.hostility(s) <= 0 || my_sv.hp < my_sv.max_hp)
                    .min_by_key(|&s| (ctx.hostility(s), seat_view(view, s).hp));
                if let Some(t) = target {
                    push_unique(
                        out,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Jieyin,
                            cards: vec![ranked[0].1.id, ranked[1].1.id],
                            targets: vec![t],
                            option: None,
                        },
                    );
                }
            }
        }
        SkillId::Lijian => {
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if let Some(&(_, cost)) = ranked.first() {
                let slot2 = if skill.secondary_valid_targets.is_empty() {
                    &skill.valid_targets
                } else {
                    &skill.secondary_valid_targets
                };
                let mut best_pair: Option<(i32, Seat, Seat)> = None;
                for &t1 in &skill.valid_targets {
                    let h1 = ctx.hostility(t1);
                    for &t2 in slot2 {
                        if t1 == t2 {
                            continue;
                        }
                        let h2 = ctx.hostility(t2);
                        if h1 > 0 && h2 > -20 {
                            let sc = h1 * 2 + h2;
                            if best_pair.is_none_or(|b| sc > b.0) {
                                best_pair = Some((sc, t1, t2));
                            }
                        }
                    }
                }
                if let Some((sc, t1, t2)) = best_pair
                    && sc > 40
                {
                    push_unique(
                        out,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Lijian,
                            cards: vec![cost.id],
                            targets: vec![t1, t2],
                            option: None,
                        },
                    );
                }
            }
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
            if let Some(target) = best_hostile_in(ctx, &skill.valid_targets, |_| true) {
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Quhu,
                        cards: Vec::new(),
                        targets: vec![target],
                        option: None,
                    },
                );
            }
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
            let pool = ctx.rank_eligible_cards(view, &skill.eligible_cards, 15);
            let mut best_swap: Option<(i32, Seat, Seat, usize)> = None;
            let targets = &skill.valid_targets;
            for i in 0..targets.len() {
                for j in (i + 1)..targets.len() {
                    let a = targets[i];
                    let b = targets[j];
                    let ha = usize::from(seat_view(view, a).hand_count);
                    let hb = usize::from(seat_view(view, b).hand_count);
                    if ha + hb == 0 {
                        continue;
                    }
                    let diff = ha.abs_diff(hb);
                    if diff > pool.len() || diff > 3 {
                        continue;
                    }
                    let host_a = ctx.hostility(a);
                    let host_b = ctx.hostility(b);
                    let net_gain = if ha > hb && host_a > 20 && host_b <= -20 {
                        (ha - hb) as i32 * 25 - (diff as i32) * 14
                    } else if hb > ha && host_b > 20 && host_a <= -20 {
                        (hb - ha) as i32 * 25 - (diff as i32) * 14
                    } else {
                        0
                    };
                    if net_gain > 10 && best_swap.is_none_or(|cur| net_gain > cur.0) {
                        best_swap = Some((net_gain, a, b, diff));
                    }
                }
            }
            if let Some((_, a, b, diff)) = best_swap {
                let discard_cards: Vec<CardId> =
                    pool.iter().take(diff).map(|&(_, c)| c.id).collect();
                push_unique(
                    out,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Dimeng,
                        cards: discard_cards,
                        targets: vec![a, b],
                        option: None,
                    },
                );
            }
        }
        SkillId::Rende => {
            let ranked = ctx.rank_eligible_cards(view, &skill.eligible_cards, 25);
            if ranked.len() >= 2 {
                let target = skill
                    .valid_targets
                    .iter()
                    .copied()
                    .filter(|&s| ctx.hostility(s) <= 0 || my_sv.hp <= 1)
                    .min_by_key(|&s| (ctx.hostility(s), seat_view(view, s).hand_count));
                if let Some(t) = target {
                    let give_count = (ranked.len() - 1).max(2).min(ranked.len());
                    let cards: Vec<CardId> =
                        ranked.iter().take(give_count).map(|&(_, c)| c.id).collect();
                    push_unique(
                        out,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Rende,
                            cards,
                            targets: vec![t],
                            option: None,
                        },
                    );
                }
            }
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
            let low: Vec<(i32, CardView)> = ctx
                .rank_eligible_cards(view, &skill.eligible_cards, 30)
                .into_iter()
                .filter(|&(_, c)| !matches!(c.kind, CardKind::Peach | CardKind::Nullification))
                .collect();
            if low.len() >= 2 {
                let mut pair_candidates: Vec<(CardView, CardView, i32)> =
                    vec![(low[0].1, low[1].1, low[0].0 + low[1].0)];
                if skill.range_bypass == RangeBypassRule::AllCardsRed {
                    let reds: Vec<(i32, CardView)> = low
                        .iter()
                        .copied()
                        .filter(|&(_, c)| c.color == CardColor::Red)
                        .collect();
                    if reds.len() >= 2 {
                        pair_candidates.push((reds[0].1, reds[1].1, reds[0].0 + reds[1].0));
                    }
                }
                for (c0, c1, cost_sum) in pair_candidates {
                    let targets = effective_skill_targets(skill, &[c0.id, c1.id]);
                    let vcolor = match (c0.color, c1.color) {
                        (CardColor::Red, CardColor::Red) => CardColor::Red,
                        (CardColor::Black, CardColor::Black) => CardColor::Black,
                        _ => CardColor::Colorless,
                    };
                    let worth_spending = cost_sum < 95
                        || view.my_hand.len() > usize::from(my_sv.max_hand_size).max(1);
                    if worth_spending
                        && let Some(target) = best_hostile_in(ctx, &targets, |s| {
                            slash_target_score(ctx, view, me, CardKind::Slash, vcolor, s) > 0
                        })
                    {
                        push_unique(
                            out,
                            Action::UseCard {
                                cards: vec![c0.id, c1.id],
                                targets: vec![target],
                                as_card: skill.output_kind,
                                recast: false,
                                skill_id: Some(SkillId::Spear),
                            },
                        );
                        break;
                    }
                }
            }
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
            if let Some(&(val, card)) = clubs.first() {
                let chain_candidates = rank_iron_chain_targets(ctx, view, &skill.valid_targets);
                let max_t = usize::from(skill.max_targets);
                if val < 72
                    && ctx.has_elemental_damage()
                    && chain_candidates.len() >= 2
                    && max_t >= 2
                {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![card.id],
                            targets: vec![chain_candidates[0].1, chain_candidates[1].1],
                            as_card: skill.output_kind,
                            recast: false,
                            skill_id: Some(SkillId::Lianhuan),
                        },
                    );
                } else if val < 72
                    && max_t >= 1
                    && let Some(&(_, ally)) = chain_candidates
                        .iter()
                        .find(|&&(_, s)| seat_view(view, s).chained && ctx.hostility(s) <= -40)
                {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![card.id],
                            targets: vec![ally],
                            as_card: skill.output_kind,
                            recast: false,
                            skill_id: Some(SkillId::Lianhuan),
                        },
                    );
                }
                if skill.can_recast && val < 60 {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![card.id],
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
            let mut by_suit: [Vec<(i32, CardView)>; 4] = Default::default();
            for (v, c) in ctx.rank_eligible_cards(view, &skill.eligible_cards, 25) {
                if c.kind == CardKind::Peach {
                    continue;
                }
                by_suit[c.suit as usize].push((v, c));
            }
            for bucket in &mut by_suit {
                if bucket.len() < 2 {
                    continue;
                }
                bucket.sort_by_key(|&(v, c)| (v, c.id.0));
                if bucket[0].0 + bucket[1].0 > 130 {
                    continue;
                }
                let color = bucket[0].1.color;
                if luanji_net_score(ctx, view, me, color) > 25 {
                    push_unique(
                        out,
                        Action::UseCard {
                            cards: vec![bucket[0].1.id, bucket[1].1.id],
                            targets: Vec::new(),
                            as_card: skill.output_kind,
                            recast: false,
                            skill_id: Some(SkillId::Luanji),
                        },
                    );
                    break;
                }
            }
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
                        if my_sv.hp <= 1 { 115 } else { 96 }
                    } else {
                        -20
                    }
                }
                CardKind::ExNihilo => 104,
                CardKind::Alcohol => {
                    let has_playable_slash = playable_cards.iter().any(|h| {
                        card_def(h.card_id).kind.is_slash()
                            && h.valid_targets.iter().any(|&t| ctx.hostility(t) > 0)
                    }) || usable_skills.iter().any(|s| {
                        matches!(
                            s.skill_id,
                            SkillId::Wusheng | SkillId::Longdan | SkillId::Spear | SkillId::Jijiang
                        )
                    });
                    if has_playable_slash && !my_sv.drunk {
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
                        if color == CardColor::Black
                            && general_has_skill(sv.general, SkillId::Weimu)
                        {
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
                            net += (h * (weight + 10)) / 70;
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
                    if *recast {
                        68
                    } else if ctx.has_elemental_damage() && targets.len() >= 2 {
                        72
                    } else if targets
                        .iter()
                        .any(|&t| seat_view(view, t).chained && ctx.hostility(t) <= -40)
                    {
                        70
                    } else {
                        -10
                    }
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
            SkillId::Spear => 44,
            SkillId::Qixi => 66,
            SkillId::Huoji => 58,
            SkillId::Lianhuan => {
                if *recast {
                    64
                } else if targets.len() >= 2 && ctx.has_elemental_damage() {
                    70
                } else if targets
                    .iter()
                    .any(|&t| seat_view(view, t).chained && ctx.hostility(t) <= -40)
                {
                    69
                } else if !cards.is_empty() {
                    -10
                } else {
                    -50
                }
            }
            SkillId::Luanji => 62,
            _ => -10,
        },
        Action::UseActiveSkill {
            skill_id,
            targets,
            option,
            ..
        } => match skill_id {
            SkillId::Zhiheng => 86,
            SkillId::Kurou => {
                let safe_hp = my_sv.hp >= 3
                    || (my_sv.hp == 2
                        && seat_has_active_skill(my_sv, SkillId::Zhaxiang)
                        && ctx.has_peach_in_hand());
                if safe_hp { 88 } else { -20 }
            }
            SkillId::Qingnang => 95,
            SkillId::Jieyin => {
                if targets
                    .first()
                    .is_some_and(|&t| ctx.hostility(t) <= -20 || my_sv.hp <= 2)
                {
                    84
                } else {
                    -10
                }
            }
            SkillId::Lijian => 80,
            SkillId::Fanjian => 72,
            SkillId::Yijue => 76,
            SkillId::Quhu => {
                if ctx.my_max_hand_rank() >= 9 {
                    74
                } else {
                    -10
                }
            }
            SkillId::Tianyi => {
                if ctx.my_max_hand_rank() >= 9 && ctx.hand_slash_count() > 0 {
                    75
                } else {
                    -10
                }
            }
            SkillId::Dimeng => 85,
            SkillId::Rende => {
                if my_sv.hp < my_sv.max_hp {
                    24
                } else {
                    -10
                }
            }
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
            EquipSlot::Armor => 94,
            EquipSlot::DefensiveHorse => 90,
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

fn rank_iron_chain_targets(
    ctx: &EvalContext,
    view: &PlayerView,
    valid_targets: &[Seat],
) -> Vec<(i32, Seat)> {
    let mut chain_candidates: Vec<(i32, Seat)> = valid_targets
        .iter()
        .copied()
        .filter_map(|t| {
            let tv = seat_view(view, t);
            let h = ctx.hostility(t);
            if !tv.chained && h >= 40 && ctx.has_elemental_damage() {
                Some((h, t))
            } else if tv.chained && h <= -40 {
                Some((-h + 20, t))
            } else {
                None
            }
        })
        .collect();
    chain_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));
    chain_candidates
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
            || (color == CardColor::Black && general_has_skill(sv.general, SkillId::Weimu))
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
