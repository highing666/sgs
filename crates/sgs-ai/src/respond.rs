//! `PromptKind::RespondCard` zero-cheat heuristic policy consuming authoritative server-computed
//! `selectable_cards`, `usable_skills`, and `RespondReason`.

use sgs_core::{
    Action, CardId, CardKind, CardView, DyingContext, NullifyContext, PlayerView, RespondKind,
    RespondReason, RespondSkillHint, Seat, SkillId,
};

use crate::eval::{
    card_keep_value, equip_quality, is_masochism_general, my_seat, role_hostility, seat_view,
};

pub(crate) struct RespondPromptCtx<'a> {
    pub respond_kind: RespondKind,
    pub reason: RespondReason,
    pub required_cards: &'a [CardKind],
    pub selectable_cards: &'a [CardId],
    pub usable_skills: &'a [RespondSkillHint],
    pub min_count: u8,
    pub max_count: u8,
    pub allow_pass: bool,
    pub nullify_ctx: Option<&'a NullifyContext>,
    pub dying_ctx: Option<&'a DyingContext>,
    pub source_seat: Option<Seat>,
    pub target_seat: Option<Seat>,
}

#[derive(Clone)]
struct ResponseOption {
    cost: i32,
    action: Action,
}

pub(crate) fn choose_respond_card(view: &PlayerView, ctx: &RespondPromptCtx<'_>) -> Action {
    let Some(me) = my_seat(view) else {
        return Action::Pass;
    };

    let options = collect_legal_responses(view, me, ctx);
    if options.is_empty() {
        return Action::Pass;
    }

    // 1. Dying window: MUST save self; save strong allies; never save enemies!
    if let Some(dying) = ctx.dying_ctx {
        if dying.dying_seat == me {
            return pick_cheapest(options);
        }
        let h = role_hostility(view, dying.dying_seat);
        if h <= -30 {
            return pick_cheapest(options);
        }
        return if ctx.allow_pass {
            Action::Pass
        } else {
            pick_cheapest(options)
        };
    }

    // 2. Nullification window
    if let Some(nullify) = ctx.nullify_ctx {
        let should_nullify = should_use_nullification(view, me, nullify, ctx.source_seat);
        if should_nullify {
            return pick_cheapest(options);
        }
        return if ctx.allow_pass {
            Action::Pass
        } else {
            pick_cheapest(options)
        };
    }

    // 3. Faction Lord chain response (`Hujia` / `Jijiang` asking allies on behalf of Lord)
    if matches!(ctx.reason, RespondReason::Hujia | RespondReason::Jijiang) {
        return if role_hostility(view, Seat::LORD) <= -30 {
            pick_cheapest(options)
        } else {
            Action::Pass
        };
    }

    // 4. Collateral: source forces us to Slash `target_seat` or surrender our weapon.
    if ctx.reason == RespondReason::Collateral
        && let Some(victim) = ctx.target_seat
        && victim != me
        && role_hostility(view, victim) <= -60
    {
        // Don't Slash our own Lord if we're Loyalist, unless our weapon is top-tier and Lord is healthy!
        if seat_view(view, victim).hp <= 2 {
            return if ctx.allow_pass {
                Action::Pass
            } else {
                pick_cheapest(options)
            };
        }
    }

    // 5. General Jink / Slash response
    let my_sv = seat_view(view, me);
    let cheapest = pick_cheapest_option(&options);

    // Always respond when at lethal HP (<= 1) or facing a drunk attacker.
    let source_drunk = ctx.source_seat.is_some_and(|s| seat_view(view, s).drunk);
    if my_sv.hp <= 1 || source_drunk || !ctx.allow_pass {
        return cheapest.action.clone();
    }

    // Masochism generals at high HP (>= 3) may skip expensive 2-card Spear conversions,
    // while still using normal Jink/Slash responses.
    let asking_jink = ctx.required_cards.contains(&CardKind::Jink);
    if asking_jink && is_masochism_general(my_sv.general) && my_sv.hp >= 3 && cheapest.cost >= 95 {
        return Action::Pass;
    }

    // Avoid burning 2 high-value cards via Spear when healthy unless lethal.
    if cheapest.cost >= 140 && my_sv.hp >= 3 {
        return Action::Pass;
    }

    cheapest.action.clone()
}

fn should_use_nullification(
    view: &PlayerView,
    me: Seat,
    ctx: &NullifyContext,
    source_seat: Option<Seat>,
) -> bool {
    let is_beneficial = matches!(
        ctx.trick_kind,
        CardKind::ExNihilo | CardKind::AmazingGrace | CardKind::PeachGarden
    );
    let target = ctx.target_seat.or(source_seat);
    let target_hostility = target.map_or(0, |t| role_hostility(view, t));

    if ctx.currently_effective {
        if is_beneficial {
            // Cancel high-value beneficial trick (especially ExNihilo) for a hostile seat!
            ctx.trick_kind == CardKind::ExNihilo && target_hostility >= 30
        } else {
            // Protect self or strong ally from harmful tricks!
            let protect = target == Some(me) || target_hostility <= -30;
            if !protect {
                return false;
            }
            match ctx.trick_kind {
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
    } else {
        // Currently nullified: counter-nullify only to protect our own/ally's ExNihilo
        // or push through a critical Indulgence/Duel on a key enemy.
        if is_beneficial {
            ctx.trick_kind == CardKind::ExNihilo && (target == Some(me) || target_hostility <= -30)
        } else {
            matches!(ctx.trick_kind, CardKind::Indulgence | CardKind::Duel)
                && target_hostility >= 60
        }
    }
}

fn collect_legal_responses(
    view: &PlayerView,
    me: Seat,
    ctx: &RespondPromptCtx<'_>,
) -> Vec<ResponseOption> {
    let _ = ctx.respond_kind;
    let dying_ctx = ctx.dying_ctx;
    let mut out = Vec::new();

    // 1. Authoritative physical hand cards computed by `sgs-core`
    if ctx.min_count == 1 && ctx.max_count == 1 {
        for &card_id in ctx.selectable_cards {
            let c = CardView::from_card_id(card_id);
            // Prefer Alcohol over Peach when saving self; prefer normal Slash over elemental Slash.
            let cost = match c.kind {
                CardKind::Alcohol if dying_ctx.is_some() => 20,
                CardKind::Peach => 50,
                CardKind::Jink => 40,
                CardKind::Nullification => 45,
                CardKind::Slash => 35,
                CardKind::FireSlash | CardKind::ThunderSlash => 48,
                _ => card_keep_value(view, c),
            };
            out.push(ResponseOption {
                cost,
                action: Action::SubmitResponse {
                    cards: vec![c.id],
                    as_card: None,
                    skill_id: None,
                },
            });
        }
    }

    // 2. Authoritative `Virtual Card` response conversion hints computed by `sgs-core`
    let in_hand = |id: CardId| view.my_hand.iter().any(|c| c.id == id);
    let _ = seat_view(view, me);
    for hint in ctx.usable_skills {
        match hint.card_count {
            1 => {
                let (hand_penalty, equip_penalty) = match (hint.skill_id, hint.output_kind) {
                    (SkillId::Jijiu, _) => (5, 25),
                    (SkillId::Qingguo, _) => (4, 25),
                    (SkillId::Longdan, CardKind::Jink) => (0, 25),
                    (SkillId::Longdan, _) => (6, 25),
                    (SkillId::Wusheng, _) => (6, 30),
                    (SkillId::Kanpo, _) => (8, 25),
                    _ => (8, 30),
                };
                for &card_id in &hint.eligible_cards {
                    let c = CardView::from_card_id(card_id);
                    let cost = if in_hand(card_id) {
                        card_keep_value(view, c) + hand_penalty
                    } else {
                        equip_quality(c.kind) + equip_penalty
                    };
                    out.push(ResponseOption {
                        cost,
                        action: Action::SubmitResponse {
                            cards: vec![card_id],
                            as_card: Some(hint.output_kind),
                            skill_id: Some(hint.skill_id),
                        },
                    });
                }
            }
            2 if hint.eligible_cards.len() >= 2 => {
                let mut ranked: Vec<(i32, CardId)> = hint
                    .eligible_cards
                    .iter()
                    .copied()
                    .map(|id| (card_keep_value(view, CardView::from_card_id(id)), id))
                    .collect();
                ranked.sort_by_key(|&(v, id)| (v, id.0));
                out.push(ResponseOption {
                    cost: ranked[0].0 + ranked[1].0 + 15,
                    action: Action::SubmitResponse {
                        cards: vec![ranked[0].1, ranked[1].1],
                        as_card: Some(hint.output_kind),
                        skill_id: Some(hint.skill_id),
                    },
                });
            }
            _ => {}
        }
    }

    out
}

fn pick_cheapest_option(options: &[ResponseOption]) -> &ResponseOption {
    options
        .iter()
        .min_by_key(|o| o.cost)
        .expect("non-empty options")
}

fn pick_cheapest(options: Vec<ResponseOption>) -> Action {
    options
        .into_iter()
        .min_by_key(|o| o.cost)
        .map_or(Action::Pass, |o| o.action)
}
