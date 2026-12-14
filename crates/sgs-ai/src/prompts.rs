//! Candidate generators and `HeuristicPrior` scorers for the remaining 7 `PromptKind` variants:
//! `ChooseZoneCard`, `GuanxingArrange`, `DistributeCards`, `SelectCards`,
//! `SelectTargets`, `ChooseTriggerSkill`, and `ChooseOption`.
//!
//! Uses precomputed `EvalContext` (O(1) hostility & card keep-value) with zero `*PromptCtx` mirrors.

use sgs_core::{
    Action, CardAssignment, CardColor, CardId, CardKind, CardView, ChooseOptionReason, EquipSlot,
    Phase, PlayerView, PromptKind, PromptOption, PromptOptionKey, Role, SEAT_COUNT, Seat,
    SelectCardsReason, SelectTargetsReason, SkillId, Suit, ZoneCardPick, card_def,
};

use crate::candidates::{CandidateBreadth, canonicalize_cards, trim_top_k_candidates};
use crate::eval::{
    EvalContext, equip_cards, equip_quality, is_masochism_general,
    jieming_post_pindian_refill_draw, quhu_damage_victim_score, quhu_jieming_safe_hp,
    seat_has_active_skill, seat_view,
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

    trim_top_k_candidates(out, max_candidates, None, |a| {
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
// 2. GuanxingArrange (Core Combinatorial Window 2)
// =============================================================================

#[inline]
fn judge_card_passes_delayed_trick(trick_kind: CardKind, card: CardView) -> bool {
    match trick_kind {
        CardKind::Indulgence => card.suit == Suit::Heart,
        CardKind::SupplyShortage => card.suit == Suit::Club,
        CardKind::Lightning => !(card.suit == Suit::Spade && (2..=9).contains(&card.rank.value())),
        _ => true,
    }
}

/// First alive seat after `me` in `Seat Order` that will actually act (preferring non-`Turned Over`).
fn next_acting_seat(view: &PlayerView, me: Seat) -> Option<Seat> {
    let mut fallback = None;
    for offset in 1..SEAT_COUNT {
        let s = Seat((me.0 + offset) % SEAT_COUNT);
        let sv = seat_view(view, s);
        if sv.alive {
            if !sv.turned_over {
                return Some(s);
            }
            if fallback.is_none() {
                fallback = Some(s);
            }
        }
    }
    fallback
}

/// Score a `SubmitGuanxing` permutation by simulating LIFO `Judge Zone` resolution and draw slots
/// for both `me` and the next acting `Seat` in `Seat Order`.
pub(crate) fn score_guanxing_action(ctx: &EvalContext, view: &PlayerView, action: &Action) -> i32 {
    let Some(PromptKind::GuanxingArrange { cards }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return 0;
    };
    let Action::SubmitGuanxing { top, bottom } = action else {
        return -500;
    };
    if top.len() + bottom.len() != cards.len() {
        return -500;
    }
    let Some(me) = ctx.me() else {
        return 100;
    };

    const DECK_AVG_VALUE: i32 = 56;
    let my_sv = seat_view(view, me);
    let mut cursor = 0usize;
    let mut score = 0i32;

    // 1. Own `Judge Zone` in LIFO order (last entry resolves first).
    let mut self_draw_slots = 2usize;
    for jc in my_sv.judge_zone.iter().rev() {
        if let Some(&cid) = top.get(cursor) {
            cursor += 1;
            let cv = CardView::from_card_id(cid);
            let passes = judge_card_passes_delayed_trick(jc.virtual_as, cv);
            match jc.virtual_as {
                CardKind::Indulgence => score += if passes { 145 } else { -135 },
                CardKind::SupplyShortage => {
                    if passes {
                        score += 125;
                    } else {
                        score -= 115;
                        self_draw_slots = 0;
                    }
                }
                CardKind::Lightning => score += if passes { 110 } else { -210 },
                _ => {}
            }
        } else {
            // Unrigged judge draws randomly from the deck.
            match jc.virtual_as {
                CardKind::Indulgence => score -= 45,
                CardKind::SupplyShortage => score -= 35,
                CardKind::Lightning => score -= 12,
                _ => {}
            }
        }
    }

    // 2. Own Draw Phase slots.
    for _ in 0..self_draw_slots {
        if let Some(&cid) = top.get(cursor) {
            cursor += 1;
            score += ctx.card_id_keep_value(cid);
        } else {
            score += DECK_AVG_VALUE;
        }
    }

    // 3. Next acting seat's `Judge Zone` (LIFO) & draw cards.
    if let Some(next_seat) = next_acting_seat(view, me) {
        let next_sv = seat_view(view, next_seat);
        let h = ctx.hostility(next_seat);
        let next_is_foe = h > 0;
        let next_is_friend = h <= -20;

        let mut next_draw_slots = 2usize;
        for jc in next_sv.judge_zone.iter().rev() {
            if let Some(&cid) = top.get(cursor) {
                cursor += 1;
                let cv = CardView::from_card_id(cid);
                let passes = judge_card_passes_delayed_trick(jc.virtual_as, cv);
                let delta = match jc.virtual_as {
                    CardKind::Indulgence => 105,
                    CardKind::SupplyShortage => {
                        if !passes {
                            next_draw_slots = 0;
                        }
                        90
                    }
                    CardKind::Lightning => 155,
                    _ => 0,
                };
                if next_is_foe {
                    score += if passes { -delta } else { delta };
                } else if next_is_friend {
                    score += if passes { delta } else { -delta };
                }
            }
        }

        for _ in 0..next_draw_slots {
            let Some(&cid) = top.get(cursor) else {
                break;
            };
            cursor += 1;
            let val = ctx.card_id_keep_value(cid);
            if next_is_foe {
                score += ((DECK_AVG_VALUE - val) * 2) / 3;
            } else if next_is_friend {
                score += ((val - DECK_AVG_VALUE) * 2) / 3;
            }
        }
    }

    score
}

pub(crate) fn generate_guanxing_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    breadth: CandidateBreadth,
) -> Vec<Action> {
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

    let cap = breadth.window_cap(12);
    let my_sv = seat_view(view, me);
    let next_seat = next_acting_seat(view, me);
    let next_sv = next_seat.map(|s| seat_view(view, s));
    let next_hostility = next_seat.map_or(0, |s| ctx.hostility(s));
    let next_is_foe = next_hostility > 0;
    let next_is_friend = next_hostility <= -20;

    // Precompute card keep values once.
    let mut by_value_asc: Vec<(i32, CardView)> = cards
        .iter()
        .copied()
        .map(|c| (ctx.card_keep_value(c), c))
        .collect();
    by_value_asc.sort_by_key(|&(v, c)| (v, c.id.0));
    let mut by_value_desc = by_value_asc.clone();
    by_value_desc.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));

    let mut out: Vec<Action> = Vec::new();
    let push_perm = |out: &mut Vec<Action>, top: Vec<CardId>, bottom: Vec<CardId>| {
        if top.len() + bottom.len() == cards.len() {
            let act = Action::SubmitGuanxing { top, bottom };
            if !out.contains(&act) {
                out.push(act);
            }
        }
    };

    // Helper: pick cards from `pool` (ordered by preference) to rig a seat's LIFO judge_zone.
    let rig_judge_zone = |pool: &mut Vec<CardView>,
                          judges: &[sgs_core::JudgeCardView],
                          want_pass: bool,
                          out_top: &mut Vec<CardId>| {
        for jc in judges.iter().rev() {
            let pos = pool
                .iter()
                .position(|&c| judge_card_passes_delayed_trick(jc.virtual_as, c) == want_pass);
            if let Some(idx) = pos {
                out_top.push(pool.remove(idx).id);
            } else {
                // No matching card available: stop rigging further judges (or let deck handle it).
                break;
            }
        }
    };

    // Build own LIFO judge rig prefix (preferring lowest-value matching card so strong cards stay for draw).
    let mut own_rig_top: Vec<CardId> = Vec::new();
    let mut rem_after_own_rig: Vec<CardView> = by_value_asc.iter().map(|&(_, c)| c).collect();
    rig_judge_zone(
        &mut rem_after_own_rig,
        &my_sv.judge_zone,
        true,
        &mut own_rig_top,
    );

    let mut rem_desc: Vec<CardView> = rem_after_own_rig.clone();
    rem_desc.sort_by(|a, b| {
        ctx.card_keep_value(*b)
            .cmp(&ctx.card_keep_value(*a))
            .then_with(|| a.id.0.cmp(&b.id.0))
    });
    let mut rem_asc: Vec<CardView> = rem_after_own_rig.clone();
    rem_asc.sort_by_key(|c| (ctx.card_keep_value(*c), c.id.0));

    // Anchor family A: vary self draw count `k in 0..=2` on top after own judge rig,
    // combined with (1) bury rest, (2) rig next seat's judge + bury rest,
    // (3) rig next seat's judge + feed weak/strong cards to next seat, (4) stack all on top.
    let max_self_keep = 2usize.min(rem_desc.len());
    for self_keep in 0..=max_self_keep {
        let mut base_top = own_rig_top.clone();
        let mut rest: Vec<CardView> = Vec::with_capacity(rem_desc.len());
        for (idx, &c) in rem_desc.iter().enumerate() {
            if idx < self_keep {
                base_top.push(c.id);
            } else {
                rest.push(c);
            }
        }

        // A1: bury all remaining cards to bottom
        push_perm(
            &mut out,
            base_top.clone(),
            rest.iter().map(|c| c.id).collect(),
        );

        // A2 & A3: rig next seat's Judge Zone and/or feed draw cards
        if !rest.is_empty() && (next_is_foe || next_is_friend) {
            let mut next_pool = rest.clone();
            if next_is_foe {
                next_pool.sort_by_key(|c| (ctx.card_keep_value(*c), c.id.0));
            } else {
                next_pool.sort_by(|a, b| {
                    ctx.card_keep_value(*b)
                        .cmp(&ctx.card_keep_value(*a))
                        .then_with(|| a.id.0.cmp(&b.id.0))
                });
            }

            let mut rig_next_top = base_top.clone();
            if let Some(nsv) = next_sv
                && !nsv.judge_zone.is_empty()
            {
                rig_judge_zone(
                    &mut next_pool,
                    &nsv.judge_zone,
                    next_is_friend,
                    &mut rig_next_top,
                );
                // A2: rig next judge, bury the rest
                push_perm(
                    &mut out,
                    rig_next_top.clone(),
                    next_pool.iter().map(|c| c.id).collect(),
                );
            }

            // A3: feed 1 or 2 weak cards (foe) / strong cards (friend) on top, bury rest
            for feed_n in 1..=next_pool.len().min(2) {
                let mut t = rig_next_top.clone();
                for c in next_pool.iter().take(feed_n) {
                    t.push(c.id);
                }
                let b: Vec<CardId> = next_pool.iter().skip(feed_n).map(|c| c.id).collect();
                push_perm(&mut out, t, b);
            }
        }

        // A4: stack all remaining on top (in foe-weak-first or friend-strong-first order)
        if !rest.is_empty() {
            let mut stacked = base_top.clone();
            if next_is_foe {
                let mut weak_first = rest.clone();
                weak_first.sort_by_key(|c| (ctx.card_keep_value(*c), c.id.0));
                stacked.extend(weak_first.iter().map(|c| c.id));
            } else {
                stacked.extend(rest.iter().map(|c| c.id));
            }
            push_perm(&mut out, stacked, Vec::new());
        }
    }

    // Anchor family B: Bury all to bottom (fresh 2 draws from deck) & all on top (sorted desc).
    push_perm(
        &mut out,
        Vec::new(),
        by_value_asc.iter().map(|&(_, c)| c.id).collect(),
    );
    push_perm(
        &mut out,
        by_value_desc.iter().map(|&(_, c)| c.id).collect(),
        Vec::new(),
    );

    // Anchor family C: Alternative self-draw top-2 selections (defensive vs offensive / 2nd-best combos).
    if rem_desc.len() >= 3 {
        let alt_pairs = [(0usize, 2usize), (1, 2)];
        for (i, j) in alt_pairs {
            let mut t = own_rig_top.clone();
            t.push(rem_desc[i].id);
            t.push(rem_desc[j].id);
            let b: Vec<CardId> = rem_desc
                .iter()
                .enumerate()
                .filter(|&(idx, _)| idx != i && idx != j)
                .map(|(_, c)| c.id)
                .collect();
            push_perm(&mut out, t, b);
        }
    }

    // Defensive-first top-2 variant (protect Peach / Jink / Nullification / Armor).
    if rem_desc.len() >= 2 {
        let mut def_sorted = rem_after_own_rig.clone();
        def_sorted.sort_by(|a, b| {
            let da = ctx.card_keep_value(*a)
                + if matches!(
                    a.kind,
                    CardKind::Peach | CardKind::Jink | CardKind::Nullification | CardKind::Alcohol
                ) {
                    45
                } else {
                    0
                };
            let db = ctx.card_keep_value(*b)
                + if matches!(
                    b.kind,
                    CardKind::Peach | CardKind::Jink | CardKind::Nullification | CardKind::Alcohol
                ) {
                    45
                } else {
                    0
                };
            db.cmp(&da).then_with(|| a.id.0.cmp(&b.id.0))
        });
        let mut t = own_rig_top.clone();
        t.push(def_sorted[0].id);
        t.push(def_sorted[1].id);
        let b: Vec<CardId> = def_sorted.iter().skip(2).map(|c| c.id).collect();
        push_perm(&mut out, t, b);
    }

    // Offensive-first top-2 variant (prioritize Slash / ExNihilo / Snatch / Dismantlement / Duel).
    if rem_desc.len() >= 2 {
        let mut off_sorted = rem_after_own_rig;
        off_sorted.sort_by(|a, b| {
            let oa = ctx.card_keep_value(*a)
                + if a.kind.is_slash()
                    || matches!(
                        a.kind,
                        CardKind::Duel
                            | CardKind::ExNihilo
                            | CardKind::Snatch
                            | CardKind::Dismantlement
                            | CardKind::Indulgence
                    )
                {
                    45
                } else {
                    0
                };
            let ob = ctx.card_keep_value(*b)
                + if b.kind.is_slash()
                    || matches!(
                        b.kind,
                        CardKind::Duel
                            | CardKind::ExNihilo
                            | CardKind::Snatch
                            | CardKind::Dismantlement
                            | CardKind::Indulgence
                    )
                {
                    45
                } else {
                    0
                };
            ob.cmp(&oa).then_with(|| a.id.0.cmp(&b.id.0))
        });
        let mut t = own_rig_top;
        t.push(off_sorted[0].id);
        t.push(off_sorted[1].id);
        let b: Vec<CardId> = off_sorted.iter().skip(2).map(|c| c.id).collect();
        push_perm(&mut out, t, b);
    }

    // Also include single-card top variants from `rem_asc` if pool is still small (e.g. 2-3 cards).
    if out.len() < cap {
        for &c in &rem_asc {
            let mut b: Vec<CardId> = cards
                .iter()
                .filter(|other| other.id != c.id)
                .map(|other| other.id)
                .collect();
            b.sort_unstable_by_key(|id| id.0);
            push_perm(&mut out, vec![c.id], b);
        }
    }

    trim_top_k_candidates(out, cap, None, |a| score_guanxing_action(ctx, view, a))
}

// =============================================================================
// 3. DistributeCards
// =============================================================================

fn canonicalize_assignments(mut assignments: Vec<CardAssignment>) -> Vec<CardAssignment> {
    assignments.sort_unstable_by_key(|a| (a.target.0, a.card_id.0));
    assignments
}

pub(crate) fn generate_distribute_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let Some(PromptKind::DistributeCards {
        cards,
        eligible_targets,
        max_targets,
        min_assign,
        max_assign,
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

    // Core Window 5b: 鲁肃【好施】 (mandatory exact `min_n` split to ONE lowest-hand target).
    if min_n > 0 {
        let cap = breadth.window_cap(10);
        let mut sorted_targets = alive_targets;
        sorted_targets.sort_by_key(|&s| {
            let sv = seat_view(view, s);
            (ctx.hostility(s), sv.hp, sv.hand_count, s.0)
        });

        let mut scored_desc: Vec<(i32, CardView)> = cards
            .iter()
            .copied()
            .map(|c| (ctx.card_keep_value(c), c))
            .collect();
        scored_desc.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));
        let mut scored_asc = scored_desc.clone();
        scored_asc.sort_by_key(|&(v, c)| (v, c.id.0));

        let mut def_keep: Vec<(i32, CardView)> = cards
            .iter()
            .copied()
            .map(|c| {
                let def_pen = if matches!(
                    c.kind,
                    CardKind::Peach | CardKind::Jink | CardKind::Nullification | CardKind::Alcohol
                ) {
                    -60
                } else {
                    0
                };
                (ctx.card_keep_value(c) + def_pen, c)
            })
            .collect();
        def_keep.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));

        let mut off_gift: Vec<(i32, CardView)> = cards
            .iter()
            .copied()
            .map(|c| {
                let off_bonus = if c.kind.is_slash()
                    || matches!(
                        c.kind,
                        CardKind::Duel
                            | CardKind::ExNihilo
                            | CardKind::Snatch
                            | CardKind::Dismantlement
                    ) {
                    55
                } else {
                    0
                };
                (ctx.card_keep_value(c) + off_bonus, c)
            })
            .collect();
        off_gift.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));

        let push_haoshi = |out: &mut Vec<Action>, chosen: &[CardId], target: Seat| {
            let assignments = canonicalize_assignments(
                chosen
                    .iter()
                    .map(|&card_id| CardAssignment { card_id, target })
                    .collect(),
            );
            let act = Action::SubmitDistribution { assignments };
            if !out.contains(&act) {
                out.push(act);
            }
        };

        for &target in &sorted_targets {
            let best_half: Vec<CardId> =
                scored_desc.iter().take(min_n).map(|&(_, c)| c.id).collect();
            let worst_half: Vec<CardId> =
                scored_asc.iter().take(min_n).map(|&(_, c)| c.id).collect();
            let def_keep_gift: Vec<CardId> =
                def_keep.iter().take(min_n).map(|&(_, c)| c.id).collect();
            let off_gift_ids: Vec<CardId> =
                off_gift.iter().take(min_n).map(|&(_, c)| c.id).collect();

            if ctx.hostility(target) <= 0 {
                push_haoshi(&mut out, &best_half, target);
                push_haoshi(&mut out, &off_gift_ids, target);
                push_haoshi(&mut out, &def_keep_gift, target);
                push_haoshi(&mut out, &worst_half, target);
            } else {
                push_haoshi(&mut out, &worst_half, target);
                push_haoshi(&mut out, &def_keep_gift, target);
                push_haoshi(&mut out, &best_half, target);
            }

            // Boundary single-card swap variations around the preferred half for Root diversity.
            if !breadth.is_tree() && cards.len() > min_n && out.len() < cap {
                let primary_order = if ctx.hostility(target) <= 0 {
                    &scored_desc
                } else {
                    &scored_asc
                };
                let given: Vec<CardId> = primary_order
                    .iter()
                    .take(min_n)
                    .map(|&(_, c)| c.id)
                    .collect();
                let kept: Vec<CardId> = primary_order
                    .iter()
                    .skip(min_n)
                    .map(|&(_, c)| c.id)
                    .collect();
                'swaps: for g_off in 0..given.len() {
                    let g_idx = given.len() - 1 - g_off;
                    for &k_id in &kept {
                        let mut variant = given.clone();
                        variant[g_idx] = k_id;
                        push_haoshi(&mut out, &variant, target);
                        if out.len() >= cap {
                            break 'swaps;
                        }
                    }
                }
            }
        }

        return trim_top_k_candidates(out, cap, None, |a| score_distribute_action(ctx, view, a));
    }

    // Core Window 6: 界郭嘉【遗计】 (`min_assign == 0`, `max_assign <= 2`, up to `max_targets` recipients).
    let cap = breadth.window_cap(10);
    let keep_all = Action::SubmitDistribution {
        assignments: Vec::new(),
    };
    let mut sorted_targets = alive_targets;
    sorted_targets.sort_by_key(|&s| {
        let sv = seat_view(view, s);
        let burst_bonus: i32 = if seat_has_active_skill(sv, SkillId::Paoxiao)
            || seat_has_active_skill(sv, SkillId::Wushuang)
            || seat_has_active_skill(sv, SkillId::Jizhi)
            || seat_has_active_skill(sv, SkillId::Zhiheng)
        {
            -6
        } else {
            0
        };
        (ctx.hostility(s) + burst_bonus, sv.hp, sv.hand_count, s.0)
    });
    let target_limit = if breadth.is_tree() { 2 } else { 3 };
    let selected_targets: Vec<Seat> = sorted_targets.into_iter().take(target_limit).collect();

    let mut scored_desc: Vec<(i32, CardView)> = cards
        .iter()
        .copied()
        .map(|c| (ctx.card_keep_value(c), c))
        .collect();
    scored_desc.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));
    let mut scored_asc = scored_desc.clone();
    scored_asc.sort_by_key(|&(v, c)| (v, c.id.0));

    let best_def = scored_desc
        .iter()
        .find(|&&(_, c)| {
            matches!(
                c.kind,
                CardKind::Peach | CardKind::Jink | CardKind::Nullification | CardKind::Alcohol
            )
        })
        .map(|&(_, c)| c.id)
        .unwrap_or(scored_desc[0].1.id);
    let best_off = scored_desc
        .iter()
        .find(|&&(_, c)| {
            c.id != best_def
                && (c.kind.is_slash()
                    || matches!(
                        c.kind,
                        CardKind::Duel
                            | CardKind::ExNihilo
                            | CardKind::Snatch
                            | CardKind::Dismantlement
                            | CardKind::Indulgence
                            | CardKind::SupplyShortage
                    ))
        })
        .or_else(|| scored_desc.iter().find(|&&(_, c)| c.id != best_def))
        .map(|&(_, c)| c.id);

    let max_distinct_targets = if *max_targets == 0 {
        usize::MAX
    } else {
        usize::from(*max_targets)
    };
    let push_dist = |out: &mut Vec<Action>, raw: Vec<CardAssignment>| {
        if raw.len() > max_n {
            return;
        }
        let assignments = canonicalize_assignments(raw);
        let act = Action::SubmitDistribution { assignments };
        if !out.contains(&act) {
            out.push(act);
        }
    };

    // 1. Survival-aware gift candidates + top/surplus bundles for each selected ally.
    for (idx, &t) in selected_targets.iter().enumerate() {
        let mut gift_ranked: Vec<(i32, CardView)> = cards
            .iter()
            .copied()
            .map(|c| {
                let single = Action::SubmitDistribution {
                    assignments: vec![CardAssignment {
                        card_id: c.id,
                        target: t,
                    }],
                };
                (score_distribute_action(ctx, view, &single), c)
            })
            .collect();
        gift_ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.0.cmp(&b.1.id.0)));

        let best_gift_bundle: Vec<CardAssignment> = gift_ranked
            .iter()
            .filter(|&&(sc, _)| sc > 0)
            .take(max_n)
            .map(|&(_, c)| CardAssignment {
                card_id: c.id,
                target: t,
            })
            .collect();
        if !best_gift_bundle.is_empty() {
            push_dist(&mut out, best_gift_bundle);
        }
        if let Some(&(sc, c)) = gift_ranked.first()
            && sc > 0
        {
            push_dist(
                &mut out,
                vec![CardAssignment {
                    card_id: c.id,
                    target: t,
                }],
            );
        }

        let top_assign: Vec<CardAssignment> = scored_desc
            .iter()
            .take(max_n)
            .map(|&(_, c)| CardAssignment {
                card_id: c.id,
                target: t,
            })
            .collect();
        push_dist(&mut out, top_assign);

        if idx == 0 && scored_asc.len() > max_n {
            let low_assign: Vec<CardAssignment> = scored_asc
                .iter()
                .take(max_n)
                .map(|&(_, c)| CardAssignment {
                    card_id: c.id,
                    target: t,
                })
                .collect();
            push_dist(&mut out, low_assign);
        }
        if idx == 0 && scored_desc.len() >= 3 && max_n == 2 {
            push_dist(
                &mut out,
                vec![
                    CardAssignment {
                        card_id: scored_desc[0].1.id,
                        target: t,
                    },
                    CardAssignment {
                        card_id: scored_desc[2].1.id,
                        target: t,
                    },
                ],
            );
        }
    }

    // 2. Single-card partial distributions (give 1 key card, keep the rest).
    for (idx, &t) in selected_targets.iter().take(2).enumerate() {
        push_dist(
            &mut out,
            vec![CardAssignment {
                card_id: scored_desc[0].1.id,
                target: t,
            }],
        );
        if idx == 0
            && let Some(off_id) = best_off
        {
            push_dist(
                &mut out,
                vec![CardAssignment {
                    card_id: off_id,
                    target: t,
                }],
            );
        }
    }

    // 3. Offensive/defensive 2-target splits when allowed by `max_targets` & `max_n`.
    if max_n >= 2
        && max_distinct_targets >= 2
        && selected_targets.len() >= 2
        && scored_desc.len() >= 2
    {
        let t0 = selected_targets[0];
        let t1 = selected_targets[1];
        if let Some(off_id) = best_off {
            // Defensive card to lowest-HP of (t0, t1), offensive card to the other.
            let (def_t, off_t) = if seat_view(view, t0).hp <= seat_view(view, t1).hp {
                (t0, t1)
            } else {
                (t1, t0)
            };
            push_dist(
                &mut out,
                vec![
                    CardAssignment {
                        card_id: best_def,
                        target: def_t,
                    },
                    CardAssignment {
                        card_id: off_id,
                        target: off_t,
                    },
                ],
            );
            push_dist(
                &mut out,
                vec![
                    CardAssignment {
                        card_id: off_id,
                        target: def_t,
                    },
                    CardAssignment {
                        card_id: best_def,
                        target: off_t,
                    },
                ],
            );
        }

        // Top-2 split across `(t0, t1)` and `(t0, t2)` for root diversity.
        let c0 = scored_desc[0].1.id;
        let c1 = scored_desc[1].1.id;
        push_dist(
            &mut out,
            vec![
                CardAssignment {
                    card_id: c0,
                    target: t0,
                },
                CardAssignment {
                    card_id: c1,
                    target: t1,
                },
            ],
        );
        if !breadth.is_tree() && selected_targets.len() >= 3 {
            let t2 = selected_targets[2];
            push_dist(
                &mut out,
                vec![
                    CardAssignment {
                        card_id: c0,
                        target: t0,
                    },
                    CardAssignment {
                        card_id: c1,
                        target: t2,
                    },
                ],
            );
        }
    }

    trim_top_k_candidates(out, cap, Some(keep_all), |a| {
        score_distribute_action(ctx, view, a)
    })
}

pub(crate) fn score_distribute_action(
    ctx: &EvalContext,
    view: &PlayerView,
    action: &Action,
) -> i32 {
    let min_assign = match view.my_prompt.as_ref().map(|p| &p.kind) {
        Some(PromptKind::DistributeCards { min_assign, .. }) => *min_assign,
        _ => 0,
    };

    match action {
        Action::SubmitDistribution { assignments } => {
            if assignments.is_empty() {
                return 0;
            }
            if min_assign > 0 {
                // Mandatory give-away (e.g. `Haoshi`): compare relative value of gifted cards.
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
                return total;
            }

            // Optional distribution (`min_assign == 0`, e.g. `Yiji`): baseline `keep_all` is `0`.
            // Weigh recipient benefit against the actor's own survival need to retain key defense
            // (`Peach` / `Alcohol` / `Jink` / unequipped `Armor`), avoiding suicidal giveaways at low HP.
            let my_sv = ctx.me().map(|s| seat_view(view, s));
            let my_hp = my_sv.map_or(3, |s| s.hp);
            let my_has_armor = my_sv.is_some_and(|s| s.equips.armor.is_some());
            let my_hand_len = view.my_hand.len();
            let hand_overflow = my_hand_len > usize::try_from(my_hp.max(0)).unwrap_or(0);

            let mut total_peaches = 0usize;
            let mut total_alcohols = 0usize;
            let mut total_jinks = 0usize;
            let mut total_armors = 0usize;
            for c in &view.my_hand {
                match c.kind {
                    CardKind::Peach => total_peaches += 1,
                    CardKind::Alcohol => total_alcohols += 1,
                    CardKind::Jink => total_jinks += 1,
                    k if k.equip_slot() == Some(EquipSlot::Armor) => total_armors += 1,
                    _ => {}
                }
            }

            let mut given_peaches = 0usize;
            let mut given_alcohols = 0usize;
            let mut given_jinks = 0usize;
            let mut given_armors = 0usize;
            for a in assignments {
                match card_def(a.card_id).kind {
                    CardKind::Peach => given_peaches += 1,
                    CardKind::Alcohol => given_alcohols += 1,
                    CardKind::Jink => given_jinks += 1,
                    k if k.equip_slot() == Some(EquipSlot::Armor) => given_armors += 1,
                    _ => {}
                }
            }
            let kept_peaches = total_peaches.saturating_sub(given_peaches);
            let kept_alcohols = total_alcohols.saturating_sub(given_alcohols);
            let kept_jinks = total_jinks.saturating_sub(given_jinks);
            let kept_armors = total_armors.saturating_sub(given_armors);

            let mut total = 0i32;
            for a in assignments {
                let h = ctx.hostility(a.target);
                let val = ctx.card_id_keep_value(a.card_id);
                if h > 0 {
                    total -= h + val;
                    continue;
                }
                if h > -30 {
                    // Uncertain seat: prefer keeping optional cards rather than risking feeding enemies.
                    total -= 25 + val / 2;
                    continue;
                }

                let tv = seat_view(view, a.target);
                let kind = card_def(a.card_id).kind;
                let loy_saving_lord = ctx.my_role() == Role::Loyalist
                    && a.target == Seat::LORD
                    && (tv.hp <= 2 || tv.hand_count == 0);
                let target_endangered = tv.hp <= 1 || loy_saving_lord;

                let delta = match kind {
                    CardKind::Peach => {
                        if target_endangered
                            && (my_hp >= 2 || kept_peaches >= 1 || (loy_saving_lord && tv.hp <= 1))
                        {
                            (-h) + 55
                        } else if my_hp <= 1 && kept_peaches == 0 {
                            -140
                        } else if my_hp <= 2 && tv.hp > my_hp && kept_peaches == 0 {
                            -50
                        } else {
                            (-h) / 2 + 15
                        }
                    }
                    CardKind::Alcohol => {
                        if my_hp <= 1 && kept_peaches == 0 && kept_alcohols == 0 {
                            -120
                        } else if my_hp <= 1 && tv.hp > my_hp && !loy_saving_lord {
                            -45
                        } else if my_hp <= 2
                            && tv.hp > my_hp
                            && !loy_saving_lord
                            && kept_peaches == 0
                        {
                            -35
                        } else {
                            (-h) / 2 + 20
                        }
                    }
                    CardKind::Jink | CardKind::Nullification => {
                        if target_endangered
                            && (my_hp >= 2 || (loy_saving_lord && tv.hand_count == 0))
                        {
                            (-h) + 35
                        } else if my_hp <= 1 && tv.hp > my_hp {
                            -110
                        } else if my_hp <= 2
                            && tv.hp > my_hp
                            && kind == CardKind::Jink
                            && kept_jinks == 0
                        {
                            -55
                        } else {
                            (-h) / 2 + 15
                        }
                    }
                    k if k.equip_slot() == Some(EquipSlot::Armor) && !my_has_armor => {
                        if target_endangered && (my_hp >= 2 || kept_armors >= 1) {
                            (-h) + 30
                        } else if my_hp <= 1 && tv.hp > my_hp && kept_armors == 0 {
                            -105
                        } else if my_hp <= 2 && tv.hp > my_hp && kept_armors == 0 {
                            -50
                        } else {
                            (-h) / 2 + 20
                        }
                    }
                    _ => {
                        let overflow_bonus = if hand_overflow { 25 } else { 0 };
                        let need_bonus = if tv.hand_count <= 2 { 20 } else { 0 };
                        let off_bonus = if kind.is_slash()
                            || matches!(
                                kind,
                                CardKind::Duel
                                    | CardKind::ExNihilo
                                    | CardKind::Snatch
                                    | CardKind::Dismantlement
                                    | CardKind::Indulgence
                                    | CardKind::SupplyShortage
                            ) {
                            20
                        } else {
                            10
                        };
                        (-h) / 2 + off_bonus + overflow_bonus + need_bonus
                    }
                };
                total += delta;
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
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let Some(PromptKind::SelectCards {
        min_count,
        allow_pass,
        selectable_cards,
        reason,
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
                cards: canonicalize_cards(selectable_cards.clone()),
            });
        }
        return out;
    }

    if *reason == SelectCardsReason::DiscardPhase && min_n >= 1 {
        return generate_discard_phase_candidates(ctx, view, selectable_cards, min_n, breadth);
    }
    if *reason == SelectCardsReason::Pindian && min_n == 1 {
        return generate_pindian_candidates(ctx, view, selectable_cards, breadth);
    }
    if *reason == SelectCardsReason::AxeForceHit && min_n == 2 {
        return generate_axe_force_hit_candidates(
            ctx,
            view,
            selectable_cards,
            *allow_pass,
            breadth,
        );
    }

    let max_candidates = breadth.max_candidates();
    if min_n == 1 {
        for &id in selectable_cards {
            let act = Action::ConfirmCards { cards: vec![id] };
            if !out.contains(&act) {
                out.push(act);
            }
        }
    } else {
        // Multi-card selection (e.g. AxeForceHit): lowest keep-value `min_n` subset.
        let mut ranked: Vec<(i32, CardId)> = selectable_cards
            .iter()
            .copied()
            .map(|id| (ctx.card_id_keep_value(id), id))
            .collect();
        ranked.sort_by_key(|&(v, id)| (v, id.0));
        out.push(Action::ConfirmCards {
            cards: canonicalize_cards(ranked.into_iter().take(min_n).map(|(_, id)| id).collect()),
        });
    }

    if *allow_pass {
        out.push(Action::Pass);
    }

    trim_top_k_candidates(
        out,
        max_candidates,
        allow_pass.then_some(Action::Pass),
        |a| score_select_cards_action(ctx, view, a),
    )
}

#[inline]
fn pindian_win_score(ctx: &EvalContext, id: CardId) -> i32 {
    let def = card_def(id);
    i32::from(def.rank.value()) * 14 - ctx.card_id_keep_value(id) / 2
}

#[inline]
fn pindian_lose_score(ctx: &EvalContext, id: CardId) -> i32 {
    let def = card_def(id);
    i32::from(14u8.saturating_sub(def.rank.value())) * 14 - ctx.card_id_keep_value(id) / 2
}

/// Whether `my_sv` is initiating `Quhu` on its own turn with low-rank cards and safe HP so
/// intentionally losing `Pindian` into `Jieming` card refill is the primary tactical intent.
fn quhu_prefers_intentional_loss(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: Option<&sgs_core::SeatPublicView>,
) -> bool {
    let Some(sv) = my_sv else {
        return false;
    };
    ctx.me() == Some(view.active_turn_seat)
        && seat_has_active_skill(sv, SkillId::Quhu)
        && seat_has_active_skill(sv, SkillId::Jieming)
        && quhu_jieming_safe_hp(ctx.my_role(), sv.hp)
        && ctx.my_max_hand_rank() <= 8
        && jieming_post_pindian_refill_draw(ctx, view, sv, None) >= 2
}

fn score_pindian_card(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: Option<&sgs_core::SeatPublicView>,
    id: CardId,
) -> i32 {
    if quhu_prefers_intentional_loss(ctx, view, my_sv) {
        return pindian_lose_score(ctx, id);
    }
    if my_sv.is_some_and(|sv| {
        ctx.me() == Some(view.active_turn_seat)
            && seat_has_active_skill(sv, SkillId::Quhu)
            && sv.hp <= 1
    }) {
        let def = card_def(id);
        return i32::from(def.rank.value()) * 20 - ctx.card_id_keep_value(id) / 6;
    }
    pindian_win_score(ctx, id)
}

/// Depth-aware `SelectCardsReason::Pindian` candidate generator preserving BOTH high-rank win
/// anchors and low-rank lose/cheap-concede anchors even under tight `Tree(2..=3)` caps so
/// SO-ISMCTS can compare high-rank damage redirects against intentional `Quhu` -> `Jieming` lines.
fn generate_pindian_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    selectable_cards: &[CardId],
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let cap = breadth.max_candidates();
    let my_sv = ctx.me().map(|s| seat_view(view, s));
    let mut unique: Vec<CardId> = Vec::with_capacity(selectable_cards.len());
    for &id in selectable_cards {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        return vec![Action::Pass];
    }

    let mut by_prior: Vec<(i32, CardId)> = unique
        .iter()
        .copied()
        .map(|id| (score_pindian_card(ctx, view, my_sv, id), id))
        .collect();
    by_prior.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

    if unique.len() <= cap || cap == 1 {
        return by_prior
            .into_iter()
            .take(cap)
            .map(|(_, id)| Action::ConfirmCards { cards: vec![id] })
            .collect();
    }

    let best_win = unique
        .iter()
        .copied()
        .max_by(|&a, &b| {
            pindian_win_score(ctx, a)
                .cmp(&pindian_win_score(ctx, b))
                .then_with(|| b.0.cmp(&a.0))
        })
        .expect("unique non-empty");
    let best_lose = unique
        .iter()
        .copied()
        .max_by(|&a, &b| {
            pindian_lose_score(ctx, a)
                .cmp(&pindian_lose_score(ctx, b))
                .then_with(|| b.0.cmp(&a.0))
        })
        .expect("unique non-empty");
    let pure_high = unique
        .iter()
        .copied()
        .max_by(|&a, &b| {
            card_def(a)
                .rank
                .value()
                .cmp(&card_def(b).rank.value())
                .then_with(|| ctx.card_id_keep_value(b).cmp(&ctx.card_id_keep_value(a)))
                .then_with(|| b.0.cmp(&a.0))
        })
        .expect("unique non-empty");
    let pure_low = unique
        .iter()
        .copied()
        .min_by(|&a, &b| {
            card_def(a)
                .rank
                .value()
                .cmp(&card_def(b).rank.value())
                .then_with(|| ctx.card_id_keep_value(a).cmp(&ctx.card_id_keep_value(b)))
                .then_with(|| a.0.cmp(&b.0))
        })
        .expect("unique non-empty");

    let mut chosen: Vec<CardId> = Vec::with_capacity(cap);
    let prefer_lose = quhu_prefers_intentional_loss(ctx, view, my_sv);
    let anchors = if prefer_lose {
        [best_lose, best_win, pure_low, pure_high]
    } else {
        [best_win, best_lose, pure_high, pure_low]
    };
    for id in anchors {
        if chosen.len() >= cap {
            break;
        }
        if !chosen.contains(&id) {
            chosen.push(id);
        }
    }
    for &(_, id) in &by_prior {
        if chosen.len() >= cap {
            break;
        }
        if !chosen.contains(&id) {
            chosen.push(id);
        }
    }

    chosen.sort_by(|&a, &b| {
        score_pindian_card(ctx, view, my_sv, b)
            .cmp(&score_pindian_card(ctx, view, my_sv, a))
            .then_with(|| a.0.cmp(&b.0))
    });
    chosen
        .into_iter()
        .map(|id| Action::ConfirmCards { cards: vec![id] })
        .collect()
}

/// Core Window 3: Generic `Discard` `Phase` Top-6..8 tactical anchor generator.
fn generate_discard_phase_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    selectable_cards: &[CardId],
    discard_n: usize,
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let cap = breadth.window_cap(8);
    if selectable_cards.len() <= discard_n {
        return vec![Action::ConfirmCards {
            cards: canonicalize_cards(selectable_cards.to_vec()),
        }];
    }

    let my_sv = ctx.me().map(|s| seat_view(view, s));
    let cards: Vec<CardView> = selectable_cards
        .iter()
        .copied()
        .map(CardView::from_card_id)
        .collect();

    let mut out: Vec<Action> = Vec::new();
    let push_by_profile = |out: &mut Vec<Action>, keep_scorer: &dyn Fn(CardView) -> i32| {
        let mut ranked: Vec<(i32, CardId)> =
            cards.iter().map(|&c| (keep_scorer(c), c.id)).collect();
        ranked.sort_by_key(|&(v, id)| (v, id.0));
        let chosen = canonicalize_cards(
            ranked
                .into_iter()
                .take(discard_n)
                .map(|(_, id)| id)
                .collect(),
        );
        let act = Action::ConfirmCards { cards: chosen };
        if !out.contains(&act) {
            out.push(act);
        }
    };

    // 1. Baseline balanced profile (current default, preserves Peach/Jink/Nullification & skills).
    push_by_profile(&mut out, &|c| ctx.card_keep_value(c));

    // 2. Conservative / defensive profile (protect Peach, Jink, Nullification, Alcohol, Armor, +1 Horse).
    push_by_profile(&mut out, &|c| {
        let mut v = ctx.card_keep_value(c);
        match c.kind {
            CardKind::Peach | CardKind::Nullification => v += 55,
            CardKind::Jink | CardKind::Alcohol => v += 42,
            k if matches!(
                k.equip_slot(),
                Some(EquipSlot::Armor | EquipSlot::DefensiveHorse)
            ) =>
            {
                v += 36
            }
            k if k.is_slash() => v -= 22,
            CardKind::Duel | CardKind::FireAttack | CardKind::Lightning => v -= 20,
            _ => {}
        }
        v
    });

    // 3. Offensive / burst profile (protect Slash, Duel, ExNihilo, control tricks, weapons; shed excess Jink).
    push_by_profile(&mut out, &|c| {
        let mut v = ctx.card_keep_value(c);
        match c.kind {
            k if k.is_slash() => v += 48,
            CardKind::Duel
            | CardKind::ExNihilo
            | CardKind::Snatch
            | CardKind::Dismantlement
            | CardKind::Indulgence
            | CardKind::SupplyShortage
            | CardKind::Alcohol => v += 40,
            k if matches!(
                k.equip_slot(),
                Some(EquipSlot::Weapon | EquipSlot::OffensiveHorse)
            ) =>
            {
                v += 32
            }
            CardKind::Jink => v -= 32,
            _ => {}
        }
        v
    });

    // 4. General-specific suit-preserving profile (respects `Skill Seal` via `seat_has_active_skill`).
    if let Some(sv) = my_sv {
        let keep_diamond = seat_has_active_skill(sv, SkillId::Guose);
        let keep_black = seat_has_active_skill(sv, SkillId::Qixi)
            || seat_has_active_skill(sv, SkillId::Kanpo)
            || seat_has_active_skill(sv, SkillId::Qingguo)
            || seat_has_active_skill(sv, SkillId::Guicai)
            || seat_has_active_skill(sv, SkillId::Guidao);
        let keep_red = seat_has_active_skill(sv, SkillId::Jijiu)
            || seat_has_active_skill(sv, SkillId::Wusheng)
            || seat_has_active_skill(sv, SkillId::Huoji);
        let keep_club = seat_has_active_skill(sv, SkillId::Lianhuan);

        if keep_diamond || keep_black || keep_red || keep_club {
            push_by_profile(&mut out, &|c| {
                let mut v = ctx.card_keep_value(c);
                if keep_diamond && c.suit == Suit::Diamond {
                    v += 55;
                }
                if keep_black && c.color == CardColor::Black {
                    v += 55;
                }
                if keep_red && c.color == CardColor::Red {
                    v += 55;
                }
                if keep_club && c.suit == Suit::Club {
                    v += 55;
                }
                v
            });
        }
    }

    // 5. High-rank retention profile (Pindian generals & high-rank preservation).
    push_by_profile(&mut out, &|c| {
        ctx.card_keep_value(c) + i32::from(c.rank.value()) * 7
    });

    // 6. Equipment-slot-aware profile (strongly protect equips for empty Equipment Zone slots).
    push_by_profile(&mut out, &|c| {
        let mut v = ctx.card_keep_value(c);
        if let Some(slot) = c.kind.equip_slot() {
            let empty = my_sv.is_some_and(|sv| match slot {
                EquipSlot::Weapon => sv.equips.weapon.is_none(),
                EquipSlot::Armor => sv.equips.armor.is_none(),
                EquipSlot::OffensiveHorse => sv.equips.offensive_horse.is_none(),
                EquipSlot::DefensiveHorse => sv.equips.defensive_horse.is_none(),
            });
            v += if empty { 55 } else { -28 };
        }
        v
    });

    // 7. Generic color-preserving profiles (Red-heavy & Black-heavy) for tactical flexibility.
    push_by_profile(&mut out, &|c| {
        ctx.card_keep_value(c) + if c.color == CardColor::Red { 38 } else { 0 }
    });
    push_by_profile(&mut out, &|c| {
        ctx.card_keep_value(c) + if c.color == CardColor::Black { 38 } else { 0 }
    });

    // 8. Boundary single-card swap variations around the baseline partition to fill up to `cap`.
    if out.len() < cap {
        let mut base_ranked: Vec<(i32, CardId)> = cards
            .iter()
            .map(|&c| (ctx.card_keep_value(c), c.id))
            .collect();
        base_ranked.sort_by_key(|&(v, id)| (v, id.0));
        let base_disc: Vec<CardId> = base_ranked
            .iter()
            .take(discard_n)
            .map(|&(_, id)| id)
            .collect();
        let base_kept: Vec<CardId> = base_ranked
            .iter()
            .skip(discard_n)
            .map(|&(_, id)| id)
            .collect();

        'swaps: for d_off in 0..base_disc.len() {
            let d_idx = base_disc.len() - 1 - d_off;
            for &keep_id in &base_kept {
                let mut variant = base_disc.clone();
                variant[d_idx] = keep_id;
                let act = Action::ConfirmCards {
                    cards: canonicalize_cards(variant),
                };
                if !out.contains(&act) {
                    out.push(act);
                    if out.len() >= cap {
                        break 'swaps;
                    }
                }
            }
        }
    }

    trim_top_k_candidates(out, cap, None, |a| score_select_cards_action(ctx, view, a))
}

fn axe_card_discard_cost(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: Option<&sgs_core::SeatPublicView>,
    id: CardId,
) -> i32 {
    let cv = CardView::from_card_id(id);
    if view.my_hand.iter().any(|hc| hc.id == id) {
        ctx.card_keep_value(cv)
    } else {
        let mut cost = equip_quality(cv.kind) + 18;
        if let Some(sv) = my_sv {
            if cv.kind == CardKind::SilverLion && sv.hp < sv.max_hp {
                cost -= 85;
            } else if seat_has_active_skill(sv, SkillId::Xiaoji) {
                cost -= 50;
            }
        }
        cost
    }
}

/// Medium Window 7: 【贯石斧】 (`SelectCardsReason::AxeForceHit`) Top-K `hand+hand`, `hand+equip`,
/// and `equip+equip` 2-card discard bundles + `Pass`.
fn generate_axe_force_hit_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    selectable_cards: &[CardId],
    allow_pass: bool,
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let cap = breadth.window_cap(8);
    let my_sv = ctx.me().map(|s| seat_view(view, s));

    let mut all_ranked: Vec<(i32, CardId, bool)> = selectable_cards
        .iter()
        .copied()
        .map(|id| {
            let in_hand = view.my_hand.iter().any(|hc| hc.id == id);
            (axe_card_discard_cost(ctx, view, my_sv, id), id, in_hand)
        })
        .collect();
    all_ranked.sort_by_key(|&(v, id, _)| (v, id.0));

    let hand_ranked: Vec<(i32, CardId)> = all_ranked
        .iter()
        .filter(|&&(_, _, in_hand)| in_hand)
        .map(|&(v, id, _)| (v, id))
        .collect();
    let equip_ranked: Vec<(i32, CardId)> = all_ranked
        .iter()
        .filter(|&&(_, _, in_hand)| !in_hand)
        .map(|&(v, id, _)| (v, id))
        .collect();

    let mut out: Vec<Action> = Vec::new();
    let mut push_pair = |a: CardId, b: CardId| {
        if a == b {
            return;
        }
        let act = Action::ConfirmCards {
            cards: canonicalize_cards(vec![a, b]),
        };
        if !out.contains(&act) {
            out.push(act);
        }
    };

    // 1. Cheapest overall pairs.
    let overall_pairs: &[(usize, usize)] = if breadth.is_tree() {
        &[(0, 1), (0, 2)]
    } else {
        &[(0, 1), (0, 2), (1, 2), (0, 3)]
    };
    for &(i, j) in overall_pairs {
        if j < all_ranked.len() {
            push_pair(all_ranked[i].1, all_ranked[j].1);
        }
    }

    // 2. Explicit hand+hand pairs (preserving equips).
    if hand_ranked.len() >= 2 {
        push_pair(hand_ranked[0].1, hand_ranked[1].1);
        if !breadth.is_tree() && hand_ranked.len() >= 3 {
            push_pair(hand_ranked[0].1, hand_ranked[2].1);
        }
    }

    // 3. Explicit hand+equip pairs (e.g. cheap hand + wounded SilverLion / Xiaoji equip).
    if !hand_ranked.is_empty() && !equip_ranked.is_empty() {
        push_pair(hand_ranked[0].1, equip_ranked[0].1);
        if !breadth.is_tree() {
            if hand_ranked.len() >= 2 {
                push_pair(hand_ranked[1].1, equip_ranked[0].1);
            }
            if equip_ranked.len() >= 2 {
                push_pair(hand_ranked[0].1, equip_ranked[1].1);
            }
        }
    }

    // 4. Explicit equip+equip pair (preserving hand).
    if equip_ranked.len() >= 2 {
        push_pair(equip_ranked[0].1, equip_ranked[1].1);
    }

    if allow_pass {
        out.push(Action::Pass);
    }

    trim_top_k_candidates(out, cap, allow_pass.then_some(Action::Pass), |a| {
        score_select_cards_action(ctx, view, a)
    })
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
                SelectCardsReason::Pindian => score_pindian_card(ctx, view, my_sv, cards[0]),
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
                    let sum: i32 = cards
                        .iter()
                        .map(|&id| axe_card_discard_cost(ctx, view, my_sv, id))
                        .sum();
                    let target_low = ctx
                        .active_slash_target()
                        .is_some_and(|t| ctx.hostility(t) > 0 && seat_view(view, t).hp <= 1);
                    let threshold = if target_low { 165 } else { 115 };
                    if sum < threshold {
                        155 - sum
                    } else {
                        -20 - sum
                    }
                }
                SelectCardsReason::Retrial => {
                    let is_guidao = my_sv.is_some_and(|sv| {
                        seat_has_active_skill(sv, SkillId::Guidao)
                            && !seat_has_active_skill(sv, SkillId::Guicai)
                    });
                    retrial_card_score(ctx, view, cards[0], is_guidao)
                }
                SelectCardsReason::QiaobianSkip => {
                    let should_skip =
                        my_sv.is_some_and(|s| qiaobian_should_skip_phase(ctx, view, s));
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
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let max_candidates = breadth.max_candidates();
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

    let cap = breadth.window_cap(8);
    let mut out = Vec::new();
    if max_n == 1 {
        let mut scored: Vec<(i32, Seat)> = eligible_targets
            .iter()
            .copied()
            .map(|t| {
                (
                    select_target_unit_score(ctx, view, *reason, eligible_targets, t),
                    t,
                )
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

        let is_beneficial_gift = matches!(
            *reason,
            SelectTargetsReason::Jieming
                | SelectTargetsReason::YajiaoGive
                | SelectTargetsReason::Lianying
        );
        if breadth.is_tree() && !*allow_pass && is_beneficial_gift {
            // Inside `depth > 0` interior search / rollouts for beneficial gift/draw prompts,
            // avoid polluting UCB1 with strictly harmful negative-score targets (e.g., feeding
            // cards to an enemy Lord via `Jieming`) when at least one non-negative target exists;
            // if every eligible target is hostile, keep only the least-harmful option.
            let has_non_neg = scored.iter().any(|&(sc, _)| sc >= 0);
            if has_non_neg {
                for &(sc, t) in &scored {
                    if sc >= 0 {
                        out.push(Action::ConfirmTargets { targets: vec![t] });
                    }
                }
            } else if let Some(&(_, best_t)) = scored.first() {
                out.push(Action::ConfirmTargets {
                    targets: vec![best_t],
                });
            }
        } else {
            for &(_, t) in &scored {
                out.push(Action::ConfirmTargets { targets: vec![t] });
            }
        }
    } else {
        let mut scored: Vec<(i32, Seat)> = eligible_targets
            .iter()
            .copied()
            .map(|t| {
                (
                    select_target_unit_score(ctx, view, *reason, eligible_targets, t),
                    t,
                )
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

        let push_targets = |out: &mut Vec<Action>, mut tgts: Vec<Seat>| {
            tgts.sort_unstable_by_key(|s| s.0);
            tgts.dedup();
            if tgts.len() >= min_n && tgts.len() <= max_n {
                let act = Action::ConfirmTargets { targets: tgts };
                if !out.contains(&act) {
                    out.push(act);
                }
            }
        };

        // 1. All positive-scoring targets (up to max_n) and mandatory top `min_n`.
        let positive: Vec<Seat> = scored
            .iter()
            .filter(|&&(sc, _)| sc > 0)
            .take(max_n)
            .map(|&(_, t)| t)
            .collect();
        if !positive.is_empty() {
            push_targets(&mut out, positive);
        }
        let mandatory: Vec<Seat> = scored
            .iter()
            .take(min_n.max(1).min(max_n))
            .map(|&(_, t)| t)
            .collect();
        push_targets(&mut out, mandatory);

        // 2. Value-ranked pairs `(t_i, t_j)` for 2-target windows (`QiaobianDraw`, `Tuxi`, etc.).
        if max_n >= 2 {
            let pool_len = scored.len().min(if breadth.is_tree() { 3 } else { 5 });
            for i in 0..pool_len {
                for j in (i + 1)..pool_len {
                    push_targets(&mut out, vec![scored[i].1, scored[j].1]);
                }
            }
        }

        // 3. Top single targets when `min_n <= 1` (allows opting for 1 target over 2).
        if min_n <= 1 {
            let single_limit = if breadth.is_tree() { 2 } else { 4 };
            for &(_, t) in scored.iter().take(single_limit) {
                push_targets(&mut out, vec![t]);
            }
        }
    }

    if *allow_pass {
        out.push(Action::Pass);
    }

    trim_top_k_candidates(
        out,
        cap.min(max_candidates),
        allow_pass.then_some(Action::Pass),
        |a| score_select_targets_action(ctx, view, a),
    )
}

pub(crate) fn score_select_targets_action(
    ctx: &EvalContext,
    view: &PlayerView,
    action: &Action,
) -> i32 {
    let Some(PromptKind::SelectTargets {
        eligible_targets,
        reason,
        ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return 0;
    };
    match action {
        Action::Pass => 0,
        Action::ConfirmTargets { targets } => targets
            .iter()
            .map(|&t| select_target_unit_score(ctx, view, *reason, eligible_targets, t))
            .sum(),
        _ => -500,
    }
}

/// Minimum hostility required before `SkillId::Tuxi` steals from a target instead of drawing
/// a fresh card from the draw pile (prevents stripping an uncertain/cooperative `Renegade`).
const TUXI_HOSTILE_THRESHOLD: i32 = 18;

fn select_target_unit_score(
    ctx: &EvalContext,
    view: &PlayerView,
    reason: SelectTargetsReason,
    eligible_targets: &[Seat],
    target: Seat,
) -> i32 {
    let my_sv = ctx.me().map(|s| seat_view(view, s));
    let h = ctx.hostility(target);
    let tv = seat_view(view, target);

    match reason {
        // `Tuxi` replaces drawing from the deck card-for-card, so stealing from a barely-positive
        // uncertain/cooperative seat (e.g., likely Renegade counterbalancing LordTeam) is worse
        // than drawing fresh from the deck; preserve full `h` for genuinely hostile seats.
        SelectTargetsReason::Tuxi => {
            if h > TUXI_HOSTILE_THRESHOLD {
                h
            } else {
                h - TUXI_HOSTILE_THRESHOLD
            }
        }
        SelectTargetsReason::QiaobianDraw
        | SelectTargetsReason::LiyuDuel
        | SelectTargetsReason::Leiji
        | SelectTargetsReason::LuanwuSlash
        | SelectTargetsReason::TransferTarget
        | SelectTargetsReason::SkillTarget => h,

        SelectTargetsReason::QuhuDamage => quhu_damage_victim_score(ctx, view, target),

        SelectTargetsReason::Jieming => {
            let cap = tv.max_hp.min(5);
            let missing = i32::from((cap as i16 - tv.hand_count as i16).max(0));
            if h <= 0 {
                -h + missing * 18
            } else {
                -h - 60 - missing * 25
            }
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
            } else if h <= -30
                && tv
                    .equips
                    .armor
                    .is_some_and(|a| a.kind == CardKind::SilverLion)
                && tv.hp < tv.max_hp
            {
                95
            } else if h > 0
                && (tv.equips.armor.is_some()
                    || tv.equips.defensive_horse.is_some()
                    || tv.equips.weapon.is_some()
                    || tv.equips.offensive_horse.is_some())
            {
                h + 25
            } else {
                -10
            }
        }
        SelectTargetsReason::QiaobianMoveDest => {
            if is_qiaobian_moving_judge_card(ctx, view, eligible_targets) {
                h
            } else {
                -h
            }
        }
    }
}

/// Shared tactical skip decision for Zhang He's 【巧变】 (`Qiaobian`), used consistently across
/// both `ChooseTriggerSkill(Qiaobian)` and `SelectCardsReason::QiaobianSkip`.
fn qiaobian_should_skip_phase(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &sgs_core::SeatPublicView,
) -> bool {
    match view.active_phase {
        Some(Phase::Judge) => !my_sv.judge_zone.is_empty(),
        Some(Phase::Discard) => view.my_hand.len() > usize::from(my_sv.max_hand_size) + 1,
        Some(Phase::Draw) => {
            let hostile_with_hand = (0..SEAT_COUNT)
                .filter(|&s| {
                    let seat = Seat(s);
                    Some(seat) != ctx.me()
                        && seat_view(view, seat).alive
                        && seat_view(view, seat).hand_count > 0
                        && ctx.hostility(seat) > 0
                })
                .count();
            hostile_with_hand >= 2
        }
        Some(Phase::Play) => (0..SEAT_COUNT).any(|s| {
            let seat = Seat(s);
            let sv = seat_view(view, seat);
            sv.alive
                && ((ctx.hostility(seat) <= -30 && !sv.judge_zone.is_empty())
                    || (ctx.hostility(seat) > 0
                        && (sv.equips.armor.is_some() || sv.equips.defensive_horse.is_some())))
        }),
        _ => false,
    }
}

/// Infer whether `SelectTargetsReason::QiaobianMoveDest` is relocating a `Judge Zone` delayed trick
/// (hostile destination `+h`) vs an `Equipment Zone` card (allied destination `-h`) from the exact
/// `eligible_targets` exclusion signature in `view`.
fn is_qiaobian_moving_judge_card(
    ctx: &EvalContext,
    view: &PlayerView,
    eligible_targets: &[Seat],
) -> bool {
    let seat_has_equip_slot = |sv: &sgs_core::SeatPublicView, slot: EquipSlot| match slot {
        EquipSlot::Weapon => sv.equips.weapon.is_some(),
        EquipSlot::Armor => sv.equips.armor.is_some(),
        EquipSlot::OffensiveHorse => sv.equips.offensive_horse.is_some(),
        EquipSlot::DefensiveHorse => sv.equips.defensive_horse.is_some(),
    };

    let mut judge_match = false;
    let mut judge_from_ally = false;
    let mut equip_match = false;
    let mut equip_from_enemy = false;

    for s in 0..SEAT_COUNT {
        let src = Seat(s);
        let sv = seat_view(view, src);
        if !sv.alive || eligible_targets.contains(&src) {
            continue;
        }
        let h_src = ctx.hostility(src);

        // Check if moving one of `src`'s `JudgeZone` cards produces the exact `eligible_targets` set.
        for jc in &sv.judge_zone {
            let matches_all = (0..SEAT_COUNT).all(|d| {
                let dst = Seat(d);
                let dv = seat_view(view, dst);
                if !dv.alive || dst == src {
                    return true;
                }
                let expected_eligible =
                    !dv.judge_zone.iter().any(|j| j.virtual_as == jc.virtual_as);
                eligible_targets.contains(&dst) == expected_eligible
            });
            if matches_all {
                judge_match = true;
                if h_src <= -30 || Some(src) == ctx.me() {
                    judge_from_ally = true;
                }
            }
        }

        // Check if moving one of `src`'s `EquipmentZone` cards produces the exact `eligible_targets` set.
        for slot in EquipSlot::ALL {
            if !seat_has_equip_slot(sv, slot) {
                continue;
            }
            let matches_all = (0..SEAT_COUNT).all(|d| {
                let dst = Seat(d);
                let dv = seat_view(view, dst);
                if !dv.alive || dst == src {
                    return true;
                }
                let expected_eligible = !seat_has_equip_slot(dv, slot);
                eligible_targets.contains(&dst) == expected_eligible
            });
            if matches_all {
                equip_match = true;
                if h_src > 0 {
                    equip_from_enemy = true;
                }
            }
        }
    }

    if judge_match && !equip_match {
        true
    } else if equip_match && !judge_match {
        false
    } else if judge_match && equip_match {
        // Ambiguous excluded source having both a delayed trick and an uncontested equip:
        // rescuing an ally's delayed trick prefers Judge; stripping an enemy prefers Equip.
        judge_from_ally && !equip_from_enemy
    } else {
        false
    }
}

// =============================================================================
// 6. ChooseTriggerSkill (including IceSword & Retrial trigger fixes)
// =============================================================================

fn jieming_has_provably_friendly_target(ctx: &EvalContext, view: &PlayerView) -> bool {
    let me = ctx.me();
    let my_role = ctx.my_role();
    view.seats.iter().any(|sv| {
        if !sv.alive {
            return false;
        }
        let cap = usize::from(sv.max_hp.clamp(0, 5) as u8);
        if usize::from(sv.hand_count) >= cap {
            return false;
        }
        if Some(sv.seat) == me {
            return true;
        }
        sv.role.is_some_and(|r| {
            matches!(
                (my_role, r),
                (Role::Lord | Role::Loyalist, Role::Lord | Role::Loyalist)
                    | (Role::Rebel, Role::Rebel)
            )
        })
    })
}

/// Whether triggering `skill_id` has provably zero downside across all continuations from `view`,
/// making `Action::Pass` strictly dominated.
fn is_provably_zero_downside_trigger(
    ctx: &EvalContext,
    view: &PlayerView,
    skill_id: SkillId,
) -> bool {
    match skill_id {
        SkillId::Yiji
        | SkillId::Tiandu
        | SkillId::Jizhi
        | SkillId::Yingzi
        | SkillId::Biyue
        | SkillId::Xiaoji
        | SkillId::Xingshang
        | SkillId::Jianxiong
        | SkillId::SilverLion => true,
        SkillId::Jieming => jieming_has_provably_friendly_target(ctx, view),
        _ => false,
    }
}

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
    let pass_strictly_dominated = !options.is_empty()
        && options
            .iter()
            .all(|opt| is_provably_zero_downside_trigger(ctx, view, opt.skill_id));
    if !pass_strictly_dominated {
        out.push(Action::Pass);
    }

    trim_top_k_candidates(
        out,
        max_candidates,
        (!pass_strictly_dominated).then_some(Action::Pass),
        |a| score_trigger_skill_action(ctx, view, a),
    )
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

            SkillId::Jieming => {
                if jieming_has_provably_friendly_target(ctx, view) {
                    return 90;
                }
                let has_non_hostile_target = view.seats.iter().any(|sv| {
                    sv.alive
                        && usize::from(sv.hand_count) < usize::from(sv.max_hp.clamp(0, 5) as u8)
                        && ctx.hostility(sv.seat) <= 15
                });
                if has_non_hostile_target { 90 } else { -40 }
            }

            SkillId::Tuxi => {
                let has_hostile_hand = view.seats.iter().any(|sv| {
                    sv.alive
                        && sv.seat != me
                        && sv.hand_count > 0
                        && ctx.hostility(sv.seat) > TUXI_HOSTILE_THRESHOLD
                });
                if has_hostile_hand { 82 } else { -20 }
            }

            SkillId::Fangzhu | SkillId::Fankui | SkillId::Liyu => 82,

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
            SkillId::Qiaobian => {
                let has_expendable = view.my_hand.iter().any(|&c| ctx.card_keep_value(c) < 85);
                if has_expendable && qiaobian_should_skip_phase(ctx, view, my_sv) {
                    match view.active_phase {
                        Some(Phase::Judge) => 75,
                        Some(Phase::Discard) => 68,
                        Some(Phase::Play) => 62,
                        Some(Phase::Draw) => 58,
                        _ => -10,
                    }
                } else {
                    -10
                }
            }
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
