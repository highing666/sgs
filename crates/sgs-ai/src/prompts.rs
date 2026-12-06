//! Candidate generators and `HeuristicPrior` scorers for the remaining 7 `PromptKind` variants:
//! `ChooseZoneCard`, `GuanxingArrange`, `DistributeCards`, `SelectCards`,
//! `SelectTargets`, `ChooseTriggerSkill`, and `ChooseOption`.
//!
//! Uses precomputed `EvalContext` (O(1) hostility & card keep-value) with zero `*PromptCtx` mirrors.

use sgs_core::{
    Action, CardAssignment, CardColor, CardId, CardKind, CardView, ChooseOptionReason, EquipSlot,
    Phase, PlayerView, PromptKind, PromptOption, PromptOptionKey, Seat, SelectCardsReason,
    SelectTargetsReason, SkillId, Suit, ZoneCardPick, card_def,
};

use crate::eval::{
    EvalContext, equip_cards, equip_quality, is_masochism_general, seat_has_active_skill, seat_view,
};
use crate::observed::JudgeSource;

// =============================================================================
// 1. ChooseZoneCard
// =============================================================================

pub(crate) fn generate_choose_zone_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    max_candidates: usize,
) -> Vec<Action> {
    let Some(PromptKind::ChooseZoneCard {
        hand_slots,
        equips,
        judge_zone,
        allow_hand,
        allow_equip,
        allow_judge,
        ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };

    let mut out = Vec::with_capacity(hand_slots.len() + equips.len() + judge_zone.len());
    if *allow_judge {
        for idx in 0..judge_zone.len() {
            out.push(Action::PickZoneCard {
                pick: ZoneCardPick::Judge { index: idx as u8 },
            });
        }
    }
    if *allow_equip {
        for eq in equips {
            out.push(Action::PickZoneCard {
                pick: ZoneCardPick::Equip { slot: eq.slot },
            });
        }
    }
    if *allow_hand {
        for &slot in hand_slots {
            out.push(Action::PickZoneCard {
                pick: ZoneCardPick::Hand { slot },
            });
        }
    }
    if out.is_empty() {
        out.push(Action::Pass);
    }

    trim_candidates(out, max_candidates, |a| {
        score_choose_zone_action(ctx, view, a)
    })
}

pub(crate) fn score_choose_zone_action(
    ctx: &EvalContext,
    view: &PlayerView,
    action: &Action,
) -> i32 {
    let Some(PromptKind::ChooseZoneCard {
        target,
        equips,
        judge_zone,
        ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return 0;
    };

    let h = ctx.hostility(*target);
    let tv = seat_view(view, *target);

    match action {
        Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index },
        } => {
            let trick_prio =
                judge_zone
                    .get(usize::from(*index))
                    .map_or(10, |jc| match jc.virtual_as {
                        CardKind::Indulgence => 30,
                        CardKind::Lightning => 25,
                        CardKind::SupplyShortage => 20,
                        _ => 10,
                    });
            if h < 0 {
                200 + trick_prio
            } else {
                -50 + trick_prio
            }
        }
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip { slot },
        } => {
            let eq = equips.iter().find(|e| e.slot == *slot);
            if h < 0 {
                // Friendly target: prefer stripping SilverLion when wounded to heal them; avoid other equips.
                if eq.is_some_and(|e| e.card.kind == CardKind::SilverLion) && tv.hp < tv.max_hp {
                    180
                } else {
                    10
                }
            } else {
                let Some(eq) = eq else {
                    return -100;
                };
                if eq.card.kind == CardKind::SilverLion && tv.hp < tv.max_hp {
                    return -100;
                }
                let mut q = equip_quality(eq.card.kind);
                if eq.slot == EquipSlot::Armor || eq.slot == EquipSlot::DefensiveHorse {
                    q += 12;
                }
                100 + q
            }
        }
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand { .. },
        } => {
            // Equal score across all opaque `HiddenHandSlot`s so action-identity tie-breaking
            // selects uniformly and deterministically by `seed`.
            if h < 0 { 20 } else { 60 }
        }
        Action::Pass => -500,
        _ => -500,
    }
}

// =============================================================================
// 2. GuanxingArrange
// =============================================================================

pub(crate) fn generate_guanxing_candidates(ctx: &EvalContext, view: &PlayerView) -> Vec<Action> {
    let Some(PromptKind::GuanxingArrange { cards }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };
    let Some(me) = ctx.me() else {
        return vec![Action::SubmitGuanxing {
            top: cards.iter().map(|c| c.id).collect(),
            bottom: Vec::new(),
        }];
    };

    let my_sv = seat_view(view, me);
    let mut remaining: Vec<CardView> = cards.clone();
    let mut top: Vec<CardId> = Vec::with_capacity(cards.len());
    let mut bottom: Vec<CardId> = Vec::with_capacity(cards.len());

    // 1. If we have delayed tricks in judge_zone (LIFO: last entry judges first), rig the judge card.
    if let Some(top_judge) = my_sv.judge_zone.last() {
        let pick_pos = match top_judge.virtual_as {
            CardKind::Indulgence => remaining.iter().position(|c| c.suit == Suit::Heart),
            CardKind::SupplyShortage => remaining.iter().position(|c| c.suit == Suit::Club),
            CardKind::Lightning => remaining
                .iter()
                .position(|c| !(c.suit == Suit::Spade && (2..=9).contains(&c.rank.value()))),
            _ => None,
        };
        if let Some(pos) = pick_pos {
            let chosen = remaining.remove(pos);
            top.push(chosen.id);
        }
    }

    // 2. Sort remaining cards ONCE in O(K log K) using O(1) `ctx.card_keep_value`.
    let mut scored: Vec<(i32, CardView)> = remaining
        .into_iter()
        .map(|c| (ctx.card_keep_value(c), c))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));

    let mut draw_slots = 2usize;
    for (val, card) in scored {
        if draw_slots > 0 && val >= 52 {
            top.push(card.id);
            draw_slots -= 1;
        } else {
            bottom.push(card.id);
        }
    }

    vec![Action::SubmitGuanxing { top, bottom }]
}

// =============================================================================
// 3. DistributeCards
// =============================================================================

pub(crate) fn generate_distribute_candidates(ctx: &EvalContext, view: &PlayerView) -> Vec<Action> {
    let Some(PromptKind::DistributeCards {
        cards,
        eligible_targets,
        min_assign,
        max_assign,
        ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };

    let alive_targets: Vec<Seat> = eligible_targets
        .iter()
        .copied()
        .filter(|&s| seat_view(view, s).alive)
        .collect();
    let min_n = usize::from(*min_assign).min(cards.len());
    let max_n = usize::from(*max_assign).min(cards.len());

    let mut out = Vec::new();
    if min_n == 0 || alive_targets.is_empty() || max_n == 0 {
        out.push(Action::SubmitDistribution {
            assignments: Vec::new(),
        });
    }
    if alive_targets.is_empty() || max_n == 0 {
        return out;
    }

    let best_target = alive_targets
        .iter()
        .copied()
        .min_by_key(|&s| {
            let sv = seat_view(view, s);
            (ctx.hostility(s), sv.hp, sv.hand_count, s.0)
        })
        .expect("non-empty alive_targets");
    let best_h = ctx.hostility(best_target);

    // Precompute card keep-values ONCE before sorting.
    let mut scored: Vec<(i32, CardView)> = cards
        .iter()
        .copied()
        .map(|c| (ctx.card_keep_value(c), c))
        .collect();

    if min_n == 0 {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));
        let count = max_n.min(scored.len());
        let assignments = scored
            .iter()
            .take(count)
            .map(|&(_, c)| CardAssignment {
                card_id: c.id,
                target: best_target,
            })
            .collect();
        out.push(Action::SubmitDistribution { assignments });
        return out;
    }

    if best_h <= 0 {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));
    } else {
        scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));
    }
    let assignments = scored
        .iter()
        .take(min_n)
        .map(|&(_, c)| CardAssignment {
            card_id: c.id,
            target: best_target,
        })
        .collect();
    out.push(Action::SubmitDistribution { assignments });
    out
}

pub(crate) fn score_distribute_action(
    ctx: &EvalContext,
    _view: &PlayerView,
    action: &Action,
) -> i32 {
    match action {
        Action::SubmitDistribution { assignments } => {
            if assignments.is_empty() {
                return 0;
            }
            let mut total = 0i32;
            for a in assignments {
                let h = ctx.hostility(a.target);
                let val = ctx.card_id_keep_value(a.card_id);
                if h <= -30 {
                    total += (-h) + val / 2;
                } else if h <= 0 {
                    total += (-h) / 2 - val / 4;
                } else {
                    total -= h + val;
                }
            }
            total
        }
        _ => -500,
    }
}

// =============================================================================
// 4. SelectCards (including Retrial fix for SupplyShortage + non-Judge-phase judges)
// =============================================================================

pub(crate) fn generate_select_cards_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    max_candidates: usize,
) -> Vec<Action> {
    let Some(PromptKind::SelectCards {
        min_count,
        allow_pass,
        selectable_cards,
        ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };

    let min_n = usize::from(*min_count);
    let mut out = Vec::new();
    if selectable_cards.len() < min_n {
        if *allow_pass {
            out.push(Action::Pass);
        } else {
            out.push(Action::ConfirmCards {
                cards: selectable_cards.clone(),
            });
        }
        return out;
    }

    if min_n == 1 {
        for &id in selectable_cards {
            let act = Action::ConfirmCards { cards: vec![id] };
            if !out.contains(&act) {
                out.push(act);
            }
        }
    } else {
        // Multi-card selection (DiscardPhase, AxeForceHit): lowest keep-value `min_n` subset.
        let mut ranked: Vec<(i32, CardId)> = selectable_cards
            .iter()
            .copied()
            .map(|id| (ctx.card_id_keep_value(id), id))
            .collect();
        ranked.sort_by_key(|&(v, id)| (v, id.0));
        out.push(Action::ConfirmCards {
            cards: ranked.into_iter().take(min_n).map(|(_, id)| id).collect(),
        });
    }

    if *allow_pass {
        out.push(Action::Pass);
    }

    let cap = max_candidates.max(1);
    let mut trimmed = trim_candidates(out, cap, |a| score_select_cards_action(ctx, view, a));
    if *allow_pass && !trimmed.contains(&Action::Pass) && cap > 1 {
        trimmed.pop();
        trimmed.push(Action::Pass);
    }
    trimmed
}

pub(crate) fn score_select_cards_action(
    ctx: &EvalContext,
    view: &PlayerView,
    action: &Action,
) -> i32 {
    let Some(PromptKind::SelectCards {
        allow_pass, reason, ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return 0;
    };

    match action {
        Action::Pass => 0,
        Action::ConfirmCards { cards } => {
            if cards.is_empty() {
                return -200;
            }
            let my_sv = ctx.me().map(|s| seat_view(view, s));
            match reason {
                SelectCardsReason::DiscardPhase => {
                    let sum: i32 = cards.iter().map(|&id| ctx.card_id_keep_value(id)).sum();
                    500 - sum
                }
                SelectCardsReason::AmazingGrace => ctx.card_id_keep_value(cards[0]),
                SelectCardsReason::Pindian => {
                    let id = cards[0];
                    let def = card_def(id);
                    i32::from(def.rank.value()) * 14 - ctx.card_id_keep_value(id) / 2
                }
                SelectCardsReason::FireAttackShow | SelectCardsReason::DoubleSwordsDiscard => {
                    200 - ctx.card_id_keep_value(cards[0])
                }
                SelectCardsReason::FireAttackDiscard => {
                    let val = ctx.card_id_keep_value(cards[0]);
                    let low_hp = my_sv.is_some_and(|s| s.hp <= 1);
                    if *allow_pass && low_hp && val >= 100 {
                        -20 - val
                    } else {
                        200 - val
                    }
                }
                SelectCardsReason::AxeForceHit => {
                    let sum: i32 = cards.iter().map(|&id| ctx.card_id_keep_value(id)).sum();
                    if sum < 110 { 150 - sum } else { -20 - sum }
                }
                SelectCardsReason::Retrial => {
                    let is_guidao = my_sv.is_some_and(|sv| {
                        seat_has_active_skill(sv, SkillId::Guidao)
                            && !seat_has_active_skill(sv, SkillId::Guicai)
                    });
                    retrial_card_score(ctx, view, cards[0], is_guidao)
                }
                SelectCardsReason::QiaobianSkip => {
                    let should_skip = match view.active_phase {
                        Some(Phase::Judge) => my_sv.is_some_and(|s| !s.judge_zone.is_empty()),
                        Some(Phase::Discard) => my_sv
                            .is_some_and(|s| view.my_hand.len() > usize::from(s.max_hand_size) + 1),
                        _ => false,
                    };
                    let val = ctx.card_id_keep_value(cards[0]);
                    if should_skip && val < 85 {
                        120 - val
                    } else {
                        -20 - val
                    }
                }
                SelectCardsReason::YijueShow => {
                    let id = cards[0];
                    let mut cost = ctx.card_id_keep_value(id);
                    if card_def(id).suit.color() == CardColor::Black {
                        cost -= 10;
                    }
                    200 - cost
                }
                SelectCardsReason::TieqiDiscard | SelectCardsReason::LiuliDiscard => {
                    let val = ctx.card_id_keep_value(cards[0]);
                    let low_hp = my_sv.is_some_and(|s| s.hp <= 2);
                    if !*allow_pass || low_hp || val < 72 {
                        150 - val
                    } else {
                        -20 - val
                    }
                }
                SelectCardsReason::JizhiDiscard => {
                    let val = ctx.card_id_keep_value(cards[0]);
                    if *allow_pass && val >= 45 {
                        -20 - val
                    } else {
                        150 - val
                    }
                }
            }
        }
        _ => -500,
    }
}

/// Evaluate replacing the active judge card with `card_id` (`> 0` means worthwhile retrial,
/// `<= 0` means keep current judge card / Pass).
///
/// Covers ALL 7 judge sources:
/// - `Phase::Judge` delayed tricks: `Indulgence`, `SupplyShortage`, `Lightning`
/// - Non-`Judge`-phase skills: `EightDiagram`, `Luoshen`, `Leiji`, `Tieqi`
fn retrial_card_score(
    ctx: &EvalContext,
    view: &PlayerView,
    card_id: CardId,
    is_guidao: bool,
) -> i32 {
    let Some(aj) = ctx.active_judge() else {
        return -20;
    };

    let def = card_def(card_id);
    let cand_suit = def.suit;
    let cand_color = cand_suit.color();
    let cand_rank = def.rank.value();

    let cur_suit = aj.current_suit;
    let cur_color = cur_suit.color();
    let cur_rank = aj.current_rank.value();

    let base_cost = if view.my_hand.iter().any(|c| c.id == card_id) {
        ctx.card_id_keep_value(card_id)
    } else {
        equip_quality(def.kind) + 20
    };
    // Zhang Jiao's Guidao swaps and obtains the old judge card -> lower net card cost!
    let eff_cost = if is_guidao {
        (base_cost - ctx.card_id_keep_value(aj.current_card) / 2).max(0)
    } else {
        base_cost
    };

    let h = ctx.hostility(aj.judge_seat);
    let jv = seat_view(view, aj.judge_seat);

    match aj.source {
        JudgeSource::Indulgence => {
            // Heart = safe (keeps PlayPhase); non-Heart = skips PlayPhase.
            if h <= -30 {
                if cur_suit != Suit::Heart && cand_suit == Suit::Heart && eff_cost < 105 {
                    return 135 - eff_cost;
                }
            } else if h >= 30
                && cur_suit == Suit::Heart
                && cand_suit != Suit::Heart
                && eff_cost < 85
            {
                return 115 - eff_cost;
            }
            -20 - eff_cost
        }
        JudgeSource::SupplyShortage => {
            // Club = safe (keeps DrawPhase); non-Club = skips DrawPhase.
            if h <= -30 {
                if cur_suit != Suit::Club && cand_suit == Suit::Club && eff_cost < 95 {
                    return 125 - eff_cost;
                }
            } else if h >= 30 && cur_suit == Suit::Club && cand_suit != Suit::Club && eff_cost < 82
            {
                return 110 - eff_cost;
            }
            -20 - eff_cost
        }
        JudgeSource::Lightning => {
            let cur_boom = cur_suit == Suit::Spade && (2..=9).contains(&cur_rank);
            let cand_boom = cand_suit == Suit::Spade && (2..=9).contains(&cand_rank);
            if h >= 30 && !cur_boom && cand_boom {
                return 180 - eff_cost / 2;
            }
            if h <= -30 && cur_boom && !cand_boom {
                return 190 - eff_cost / 2;
            }
            -20 - eff_cost
        }
        JudgeSource::EightDiagram => {
            // Red = virtual Jink dodge succeeds; Black = dodge fails.
            let lethal_bonus = if jv.hp <= 1 { 30 } else { 0 };
            if h <= -30 {
                if cur_color != CardColor::Red
                    && cand_color == CardColor::Red
                    && eff_cost < 88 + lethal_bonus
                {
                    return 118 + lethal_bonus - eff_cost;
                }
            } else if h >= 30
                && cur_color == CardColor::Red
                && cand_color == CardColor::Black
                && eff_cost < 80 + lethal_bonus
            {
                return 112 + lethal_bonus - eff_cost;
            }
            -20 - eff_cost
        }
        JudgeSource::Luoshen => {
            // Black = Zhen Ji keeps card & continues drawing; Red = stops chain.
            if h <= -30 {
                if cur_color != CardColor::Black && cand_color == CardColor::Black && eff_cost < 68
                {
                    return 95 - eff_cost;
                }
            } else if h >= 30
                && cur_color == CardColor::Black
                && cand_color == CardColor::Red
                && eff_cost < 78
            {
                return 108 - eff_cost;
            }
            -20 - eff_cost
        }
        JudgeSource::Leiji { .. } => {
            // Spade = 2 Thunder damage to `aj.judge_seat`!
            if h >= 30 {
                if cur_suit != Suit::Spade && cand_suit == Suit::Spade && eff_cost < 115 {
                    return 165 - eff_cost;
                }
            } else if h <= -30 && cur_suit == Suit::Spade && cand_suit != Suit::Spade {
                return 175 - eff_cost / 2;
            }
            -20 - eff_cost
        }
        JudgeSource::Tieqi { .. } => {
            // Tieqi seals the target's non-locked skills and requires discarding a card matching
            // the judged suit to dodge the Slash. Inspect publicly visible equips of `target`!
            if let Some(target) = ctx.active_slash_target() {
                let tv = seat_view(view, target);
                let th = ctx.hostility(target);
                let target_equips = equip_cards(tv);
                let equip_has_suit = |suit: Suit| target_equips.iter().any(|(_, c)| c.suit == suit);
                if th >= 30 && tv.hand_count == 0 {
                    // Enemy with empty hand can only discard a matching equip suit:
                    // retrial away from their equip suit to guarantee an unblockable Slash!
                    if equip_has_suit(cur_suit) && !equip_has_suit(cand_suit) && eff_cost < 85 {
                        return 115 - eff_cost;
                    }
                } else if th <= -30
                    && tv.hand_count == 0
                    && !equip_has_suit(cur_suit)
                    && equip_has_suit(cand_suit)
                    && eff_cost < 85
                {
                    // Ally with empty hand lacks `cur_suit` in equips: retrial into a suit
                    // present in their Equipment Zone so they can discard & dodge!
                    return 115 - eff_cost;
                }
            }
            -20 - eff_cost
        }
        JudgeSource::Unknown => -20 - eff_cost,
    }
}

// =============================================================================
// 5. SelectTargets
// =============================================================================

pub(crate) fn generate_select_targets_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    max_candidates: usize,
) -> Vec<Action> {
    let Some(PromptKind::SelectTargets {
        min_count,
        max_count,
        allow_pass,
        eligible_targets,
        reason,
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };

    let min_n = usize::from(*min_count);
    let max_n = usize::from(*max_count).min(eligible_targets.len());
    if eligible_targets.len() < min_n || max_n == 0 {
        return vec![Action::Pass];
    }

    let mut out = Vec::new();
    if max_n == 1 {
        for &t in eligible_targets {
            out.push(Action::ConfirmTargets { targets: vec![t] });
        }
    } else {
        let mut scored: Vec<(i32, Seat)> = eligible_targets
            .iter()
            .copied()
            .map(|t| (select_target_unit_score(ctx, view, *reason, t), t))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

        let positive: Vec<Seat> = scored
            .iter()
            .filter(|&&(sc, _)| sc > 0)
            .take(max_n)
            .map(|&(_, t)| t)
            .collect();
        if positive.len() >= min_n && !positive.is_empty() {
            out.push(Action::ConfirmTargets { targets: positive });
        }
        let mandatory: Vec<Seat> = scored
            .iter()
            .take(min_n.max(1).min(max_n))
            .map(|&(_, t)| t)
            .collect();
        let mand_act = Action::ConfirmTargets { targets: mandatory };
        if !out.contains(&mand_act) {
            out.push(mand_act);
        }
    }

    if *allow_pass {
        out.push(Action::Pass);
    }

    let cap = max_candidates.max(1);
    let mut trimmed = trim_candidates(out, cap, |a| score_select_targets_action(ctx, view, a));
    if *allow_pass && !trimmed.contains(&Action::Pass) && cap > 1 {
        trimmed.pop();
        trimmed.push(Action::Pass);
    }
    trimmed
}

pub(crate) fn score_select_targets_action(
    ctx: &EvalContext,
    view: &PlayerView,
    action: &Action,
) -> i32 {
    let Some(PromptKind::SelectTargets { reason, .. }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return 0;
    };
    match action {
        Action::Pass => 0,
        Action::ConfirmTargets { targets } => targets
            .iter()
            .map(|&t| select_target_unit_score(ctx, view, *reason, t))
            .sum(),
        _ => -500,
    }
}

fn select_target_unit_score(
    ctx: &EvalContext,
    view: &PlayerView,
    reason: SelectTargetsReason,
    target: Seat,
) -> i32 {
    let my_sv = ctx.me().map(|s| seat_view(view, s));
    let h = ctx.hostility(target);
    let tv = seat_view(view, target);

    match reason {
        SelectTargetsReason::Tuxi
        | SelectTargetsReason::QiaobianDraw
        | SelectTargetsReason::QuhuDamage
        | SelectTargetsReason::LiyuDuel
        | SelectTargetsReason::Leiji
        | SelectTargetsReason::LuanwuSlash
        | SelectTargetsReason::TransferTarget
        | SelectTargetsReason::SkillTarget => h,

        SelectTargetsReason::Jieming => {
            let missing = i32::from((tv.max_hp as i16 - tv.hand_count as i16).max(0));
            if h <= 0 { -h + missing * 15 } else { -h - 60 }
        }
        SelectTargetsReason::YajiaoGive | SelectTargetsReason::Lianying => -h,

        SelectTargetsReason::Fangzhu => {
            let lost_hp = my_sv.map_or(1, |s| (s.max_hp - s.hp).max(1));
            if tv.turned_over && h <= -30 {
                160
            } else if !tv.turned_over && h > 0 {
                h + (4 - i32::from(lost_hp.min(3))) * 15
            } else if h <= -30 && lost_hp >= 3 {
                40
            } else {
                -20
            }
        }

        SelectTargetsReason::CancelTarget => {
            let trick = view.processing_zone.last().map(|p| p.card.kind);
            let beneficial = matches!(trick, Some(CardKind::AmazingGrace | CardKind::PeachGarden));
            if beneficial { h } else { -h }
        }

        SelectTargetsReason::QiaobianMoveSource => {
            if h <= -30 && !tv.judge_zone.is_empty() {
                120
            } else if h > 0
                && (tv.equips.armor.is_some()
                    || tv.equips.defensive_horse.is_some()
                    || tv.equips.weapon.is_some())
            {
                h + 25
            } else {
                -10
            }
        }
        SelectTargetsReason::QiaobianMoveDest => -h,
    }
}

// =============================================================================
// 6. ChooseTriggerSkill (including IceSword & Retrial trigger fixes)
// =============================================================================

pub(crate) fn generate_trigger_skill_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    max_candidates: usize,
) -> Vec<Action> {
    let Some(PromptKind::ChooseTriggerSkill { options, .. }) =
        view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };

    let mut out = Vec::with_capacity(options.len() + 1);
    for opt in options {
        let act = Action::TriggerSkill {
            skill_id: opt.skill_id,
        };
        if !out.contains(&act) {
            out.push(act);
        }
    }
    out.push(Action::Pass);

    let cap = max_candidates.max(1);
    let mut trimmed = trim_candidates(out, cap, |a| score_trigger_skill_action(ctx, view, a));
    if !trimmed.contains(&Action::Pass) && cap > 1 {
        trimmed.pop();
        trimmed.push(Action::Pass);
    }
    trimmed
}

pub(crate) fn score_trigger_skill_action(
    ctx: &EvalContext,
    view: &PlayerView,
    action: &Action,
) -> i32 {
    let Some(me) = ctx.me() else {
        return 0;
    };
    let my_sv = seat_view(view, me);

    match action {
        Action::Pass => 0,
        Action::TriggerSkill { skill_id } => match skill_id {
            SkillId::Niepan => 120,
            SkillId::EightDiagram | SkillId::SilverLion => 105,
            SkillId::Jianxiong
            | SkillId::Tiandu
            | SkillId::Yiji
            | SkillId::Luoshen
            | SkillId::Jieming
            | SkillId::Xingshang
            | SkillId::Guanxing
            | SkillId::Jizhi
            | SkillId::Yajiao
            | SkillId::Yingzi
            | SkillId::Lianying
            | SkillId::Xiaoji
            | SkillId::Biyue
            | SkillId::Tieqi
            | SkillId::QinggangSword
            | SkillId::KylinBow
            | SkillId::DoubleSwords
            | SkillId::Fan
            | SkillId::Leiji
            | SkillId::Hujia
            | SkillId::Jijiang => 90,

            SkillId::Fangzhu | SkillId::Fankui | SkillId::Tuxi | SkillId::Liyu => 82,

            SkillId::Haoshi => {
                if view.my_hand.len() <= 1 || ctx.has_strong_ally() {
                    78
                } else {
                    -10
                }
            }
            SkillId::Songwei => {
                if ctx.hostility(Seat::LORD) <= -20 {
                    75
                } else {
                    -20
                }
            }
            SkillId::Qianxun => {
                if view.active_turn_seat != me {
                    74
                } else {
                    -10
                }
            }
            SkillId::IceSword => {
                // Evaluate the ACTUAL current `Slash` target (tracked via `ObservedState`),
                // NOT arbitrary unrelated seats on the table!
                let Some(target) = ctx.active_slash_target() else {
                    return -10;
                };
                let tv = seat_view(view, target);
                let h = ctx.hostility(target);
                if h <= -30 && tv.hp <= 2 {
                    // Forced Slash on a low-HP ally (e.g. Collateral): prevent damage!
                    85
                } else if h > 0 {
                    // Never prevent lethal damage on a hostile target!
                    let lethal = tv.hp <= 1 || (my_sv.drunk && tv.hp <= 2);
                    if lethal {
                        -20
                    } else if is_masochism_general(tv.general) {
                        72
                    } else {
                        -10
                    }
                } else {
                    -10
                }
            }
            SkillId::Blade => {
                if ctx.hand_slash_count() > 0 {
                    65
                } else {
                    -10
                }
            }
            SkillId::Axe => {
                if view.my_hand.len() >= 3 {
                    55
                } else {
                    -10
                }
            }
            SkillId::Guicai | SkillId::Guidao => {
                // Trigger whenever ANY active judge (`Phase::Judge` delayed trick OR non-Judge-phase
                // `EightDiagram`/`Luoshen`/`Leiji`/`Tieqi`) has a strictly beneficial retrial card!
                let is_guidao = *skill_id == SkillId::Guidao;
                let mut best_score = -10;
                if !my_sv.hand_cards_banned {
                    for c in &view.my_hand {
                        if !is_guidao || c.color == CardColor::Black {
                            best_score =
                                best_score.max(retrial_card_score(ctx, view, c.id, is_guidao));
                        }
                    }
                }
                for (_, eq) in equip_cards(my_sv) {
                    if !is_guidao || eq.color == CardColor::Black {
                        best_score =
                            best_score.max(retrial_card_score(ctx, view, eq.id, is_guidao));
                    }
                }
                best_score
            }
            SkillId::Liuli => {
                if my_sv.hp <= 2 || view.my_hand.len() >= 3 {
                    68
                } else {
                    -10
                }
            }
            SkillId::Qiaobian => match view.active_phase {
                Some(Phase::Judge) if !my_sv.judge_zone.is_empty() => 75,
                Some(Phase::Discard)
                    if view.my_hand.len() > usize::from(my_sv.max_hand_size) + 1 =>
                {
                    68
                }
                _ => -10,
            },
            SkillId::Fenwei => {
                let trick = view.processing_zone.last().map(|p| p.card.kind);
                if matches!(
                    trick,
                    Some(CardKind::SavageAssault | CardKind::ArcheryAttack)
                ) {
                    60
                } else {
                    -10
                }
            }
            _ => 40,
        },
        _ => -500,
    }
}

// =============================================================================
// 7. ChooseOption
// =============================================================================

pub(crate) fn generate_choose_option_candidates(view: &PlayerView) -> Vec<Action> {
    let Some(PromptKind::ChooseOption { options, .. }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };
    if options.is_empty() {
        return vec![Action::Pass];
    }
    options
        .iter()
        .map(|o| Action::SelectOption {
            option_index: o.index,
        })
        .collect()
}

pub(crate) fn score_choose_option_action(
    ctx: &EvalContext,
    view: &PlayerView,
    action: &Action,
) -> i32 {
    let Some(PromptKind::ChooseOption { reason, options }) =
        view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return 0;
    };
    let Action::SelectOption { option_index } = action else {
        return -500;
    };
    let Some(opt) = options.iter().find(|o| o.index == *option_index) else {
        return -500;
    };
    score_prompt_option(ctx, view, *reason, *opt)
}

fn score_prompt_option(
    ctx: &EvalContext,
    view: &PlayerView,
    reason: ChooseOptionReason,
    opt: PromptOption,
) -> i32 {
    let my_sv = ctx.me().map(|s| seat_view(view, s));
    match reason {
        ChooseOptionReason::FanjianChoice => {
            let hp = my_sv.map_or(1, |s| s.hp);
            let prefer_lose_hp = hp >= 3 && view.my_hand.len() >= 4;
            match opt.key {
                PromptOptionKey::LoseHp if prefer_lose_hp => 100,
                PromptOptionKey::ShowAndDiscardSuit if !prefer_lose_hp => 100,
                PromptOptionKey::ShowAndDiscardSuit => 50,
                PromptOptionKey::LoseHp => 10,
                _ => 0,
            }
        }
        ChooseOptionReason::DoubleSwordsChoice => {
            let min_val = ctx.sorted_hand_asc().first().map_or(100, |&(v, _)| v);
            let prefer_discard = min_val < 42;
            match opt.key {
                PromptOptionKey::DiscardHandCard if prefer_discard => 100,
                PromptOptionKey::AttackerDrawCard if !prefer_discard => 100,
                _ => 20,
            }
        }
        ChooseOptionReason::RendeVirtualBasic => {
            let wounded = my_sv.is_some_and(|s| s.hp < s.max_hp);
            match opt.key {
                PromptOptionKey::Peach if wounded => 120,
                PromptOptionKey::FireSlash => 90,
                PromptOptionKey::ThunderSlash => 85,
                PromptOptionKey::Slash => 80,
                PromptOptionKey::Alcohol => 60,
                PromptOptionKey::Peach => 50,
                PromptOptionKey::Pass => 10,
                _ => 0,
            }
        }
        ChooseOptionReason::YijueHeal => match opt.key {
            PromptOptionKey::Decline => 100,
            PromptOptionKey::HealTarget => 10,
            _ => 0,
        },
        ChooseOptionReason::YajiaoDiscard => match opt.key {
            PromptOptionKey::Discard => 100,
            PromptOptionKey::KeepOnTop => 20,
            _ => 0,
        },
    }
}

fn trim_candidates(
    out: Vec<Action>,
    max_candidates: usize,
    scorer: impl Fn(&Action) -> i32,
) -> Vec<Action> {
    let cap = max_candidates.max(1);
    if out.len() <= cap {
        return out;
    }
    let mut ranked: Vec<(i32, usize, Action)> = out
        .into_iter()
        .enumerate()
        .map(|(idx, a)| (scorer(&a), idx, a))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked.into_iter().take(cap).map(|(_, _, a)| a).collect()
}
