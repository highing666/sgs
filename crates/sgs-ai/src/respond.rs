//! `PromptKind::RespondCard` candidate generator and `HeuristicPrior` action scorer,
//! consuming authoritative server-computed `selectable_cards`, `usable_skills`, and `RespondReason`.

use sgs_core::{
    Action, CardColor, CardId, CardKind, CardView, NullifyContext, PlayerView, PromptKind,
    RespondReason, Seat, SkillId,
};

use crate::candidates::{CandidateBreadth, canonicalize_cards, trim_top_k_candidates};
use crate::eval::{EvalContext, equip_quality, is_masochism_general, seat_view};

/// Generate bounded legal candidate `Action`s for `PromptKind::RespondCard`.
pub(crate) fn generate_respond_candidates(
    ctx: &EvalContext,
    view: &PlayerView,
    breadth: CandidateBreadth,
) -> Vec<Action> {
    let max_candidates = breadth.max_candidates();
    let Some(PromptKind::RespondCard {
        selectable_cards,
        usable_skills,
        min_count,
        max_count,
        allow_pass,
        ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return vec![Action::Pass];
    };

    let mut out = Vec::with_capacity(selectable_cards.len() + usable_skills.len() + 1);

    // 1. Authoritative physical hand cards computed by `sgs-core`.
    if *min_count == 1 && *max_count == 1 {
        for &card_id in selectable_cards {
            let act = Action::SubmitResponse {
                cards: vec![card_id],
                as_card: None,
                skill_id: None,
            };
            if !out.contains(&act) {
                out.push(act);
            }
        }
    }

    // 2. Authoritative `Virtual Card` response conversion hints computed by `sgs-core`.
    for hint in usable_skills {
        match hint.card_count {
            1 => {
                for &card_id in &hint.eligible_cards {
                    let act = Action::SubmitResponse {
                        cards: vec![card_id],
                        as_card: Some(hint.output_kind),
                        skill_id: Some(hint.skill_id),
                    };
                    if !out.contains(&act) {
                        out.push(act);
                    }
                }
            }
            2 if hint.eligible_cards.len() >= 2 => {
                // Medium Window 1: 【丈八蛇矛】 (`RespondCard`) explicit Red+Red, Black+Black, and Colorless pairs.
                let mut ranked: Vec<(i32, CardView)> = hint
                    .eligible_cards
                    .iter()
                    .copied()
                    .map(|id| {
                        let cv = CardView::from_card_id(id);
                        (ctx.card_keep_value(cv), cv)
                    })
                    .collect();
                ranked.sort_by_key(|&(v, c)| (v, c.id.0));

                let reds: Vec<(i32, CardView)> = ranked
                    .iter()
                    .copied()
                    .filter(|&(_, c)| c.color == CardColor::Red)
                    .collect();
                let blacks: Vec<(i32, CardView)> = ranked
                    .iter()
                    .copied()
                    .filter(|&(_, c)| c.color == CardColor::Black)
                    .collect();

                let mut push_pair = |a: CardView, b: CardView| {
                    if a.id == b.id {
                        return;
                    }
                    let act = Action::SubmitResponse {
                        cards: canonicalize_cards(vec![a.id, b.id]),
                        as_card: Some(hint.output_kind),
                        skill_id: Some(hint.skill_id),
                    };
                    if !out.contains(&act) {
                        out.push(act);
                    }
                };

                // 1. Cheapest overall pair
                push_pair(ranked[0].1, ranked[1].1);
                // 2. Explicit Red+Red, Black+Black, and Colorless (Red+Black) pairs
                if reds.len() >= 2 {
                    push_pair(reds[0].1, reds[1].1);
                }
                if blacks.len() >= 2 {
                    push_pair(blacks[0].1, blacks[1].1);
                }
                if !reds.is_empty() && !blacks.is_empty() {
                    push_pair(reds[0].1, blacks[0].1);
                    if !breadth.is_tree() {
                        if reds.len() >= 2 {
                            push_pair(reds[1].1, blacks[0].1);
                        }
                        if blacks.len() >= 2 {
                            push_pair(reds[0].1, blacks[1].1);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if *allow_pass || out.is_empty() {
        out.push(Action::Pass);
    }

    trim_top_k_candidates(
        out,
        max_candidates,
        allow_pass.then_some(Action::Pass),
        |a| score_respond_action(ctx, view, a),
    )
}

/// Score a candidate `Action` for `PromptKind::RespondCard` under `HeuristicPrior`.
/// `Action::Pass` scores `0`; responses score positive when desirable, negative when undesirable.
pub(crate) fn score_respond_action(ctx: &EvalContext, view: &PlayerView, action: &Action) -> i32 {
    let Some(PromptKind::RespondCard {
        reason,
        required_cards,
        allow_pass,
        nullify_ctx,
        dying_ctx,
        source_seat,
        target_seat,
        ..
    }) = view.my_prompt.as_ref().map(|p| &p.kind)
    else {
        return 0;
    };
    let Some(me) = ctx.me() else {
        return 0;
    };

    match action {
        Action::Pass => 0,
        Action::SubmitResponse {
            cards,
            as_card,
            skill_id,
        } => {
            let cost = response_cost(ctx, view, cards, *as_card, *skill_id, dying_ctx.is_some());

            // 1. Dying window: MUST save self; save strong allies; never save enemies!
            if let Some(dying) = dying_ctx {
                if dying.dying_seat == me || ctx.hostility(dying.dying_seat) <= -30 {
                    return 300 - cost;
                }
                return -100 - cost;
            }

            // 2. Nullification window
            if let Some(nullify) = nullify_ctx {
                if should_use_nullification(ctx, view, me, nullify, *source_seat) {
                    return 300 - cost;
                }
                return -100 - cost;
            }

            // 3. Faction Lord chain response (`Hujia` / `Jijiang` asking allies on behalf of Lord)
            if matches!(reason, RespondReason::Hujia | RespondReason::Jijiang) {
                return if ctx.hostility(Seat::LORD) <= -30 {
                    300 - cost
                } else {
                    -100 - cost
                };
            }

            // 4. Collateral: source forces us to Slash `target_seat` or surrender our weapon.
            if *reason == RespondReason::Collateral
                && let Some(victim) = *target_seat
                && victim != me
                && ctx.hostility(victim) <= -60
                && seat_view(view, victim).hp <= 2
            {
                return -100 - cost;
            }

            // 5. General Jink / Slash response
            let my_sv = seat_view(view, me);
            let source_drunk = source_seat.is_some_and(|s| seat_view(view, s).drunk);
            if my_sv.hp <= 1 || source_drunk || !*allow_pass {
                return 300 - cost;
            }

            let asking_jink = required_cards.contains(&CardKind::Jink);
            if asking_jink && is_masochism_general(my_sv.general) && my_sv.hp >= 3 && cost >= 95 {
                return -50 - cost;
            }

            if cost >= 140 && my_sv.hp >= 3 {
                return -50 - cost;
            }

            260 - cost
        }
        _ => -500,
    }
}

fn response_cost(
    ctx: &EvalContext,
    view: &PlayerView,
    cards: &[CardId],
    as_card: Option<CardKind>,
    skill_id: Option<SkillId>,
    is_dying: bool,
) -> i32 {
    match (skill_id, cards.len()) {
        (None, 1) => {
            let c = CardView::from_card_id(cards[0]);
            match c.kind {
                CardKind::Alcohol if is_dying => 20,
                CardKind::Peach => 50,
                CardKind::Jink => 40,
                CardKind::Nullification => 45,
                CardKind::Slash => 35,
                CardKind::FireSlash | CardKind::ThunderSlash => 48,
                _ => ctx.card_keep_value(c),
            }
        }
        (Some(sid), 1) => {
            let card_id = cards[0];
            let c = CardView::from_card_id(card_id);
            let in_hand = view.my_hand.iter().any(|hc| hc.id == card_id);
            let (hand_penalty, equip_penalty) = match (sid, as_card) {
                (SkillId::Jijiu, _) => (5, 25),
                (SkillId::Qingguo, _) => (4, 25),
                (SkillId::Longdan, Some(CardKind::Jink)) => (0, 25),
                (SkillId::Longdan, _) => (6, 25),
                (SkillId::Wusheng, _) => (6, 30),
                (SkillId::Kanpo, _) => (8, 25),
                _ => (8, 30),
            };
            if in_hand {
                ctx.card_keep_value(c) + hand_penalty
            } else {
                equip_quality(c.kind) + equip_penalty
            }
        }
        (Some(_), 2) => ctx.card_id_keep_value(cards[0]) + ctx.card_id_keep_value(cards[1]) + 15,
        _ => cards.iter().map(|&id| ctx.card_id_keep_value(id)).sum(),
    }
}

fn should_use_nullification(
    ctx: &EvalContext,
    view: &PlayerView,
    me: Seat,
    nullify: &NullifyContext,
    source_seat: Option<Seat>,
) -> bool {
    let is_beneficial = matches!(
        nullify.trick_kind,
        CardKind::ExNihilo | CardKind::AmazingGrace | CardKind::PeachGarden
    );
    let target = nullify.target_seat.or(source_seat);
    let target_hostility = target.map_or(0, |t| ctx.hostility(t));

    if nullify.currently_effective {
        if is_beneficial {
            nullify.trick_kind == CardKind::ExNihilo && target_hostility >= 30
        } else {
            let protect = target == Some(me) || target_hostility <= -30;
            if !protect {
                return false;
            }
            match nullify.trick_kind {
                CardKind::Indulgence
                | CardKind::SupplyShortage
                | CardKind::Lightning
                | CardKind::Duel
                | CardKind::FireAttack => true,
                CardKind::Snatch | CardKind::Dismantlement => target.is_some_and(|t| {
                    let sv = seat_view(view, t);
                    sv.hand_count <= 2 || sv.equips.armor.is_some()
                }),
                CardKind::SavageAssault | CardKind::ArcheryAttack => {
                    target.is_some_and(|t| seat_view(view, t).hp <= 2)
                }
                _ => false,
            }
        }
    } else if is_beneficial {
        nullify.trick_kind == CardKind::ExNihilo && (target == Some(me) || target_hostility <= -30)
    } else {
        matches!(nullify.trick_kind, CardKind::Indulgence | CardKind::Duel)
            && target_hostility >= 60
    }
}
