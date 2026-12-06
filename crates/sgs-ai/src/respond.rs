//! `PromptKind::RespondCard` zero-cheat heuristic policy (Dying, Nullification, Jink/Slash,
//! Yijue hand-ban guard, and all 6 response `Virtual Card` conversions).

use sgs_core::{
    Action, CardColor, CardId, CardKind, CardView, DyingContext, NullifyContext, PlayerView,
    RespondKind, Seat, SkillId,
};

use crate::eval::{
    GEN_HUATUO, GEN_JIE_GUANYU, GEN_JIE_ZHAOYUN, GEN_JIE_ZHENJI, GEN_WOLONG_ZHUGE, card_keep_value,
    equip_cards, equip_quality, hand_might_be_banned_by_yijue, is_masochism_general, my_seat,
    role_hostility, seat_view,
};

pub(crate) struct RespondPromptCtx<'a> {
    pub respond_kind: RespondKind,
    pub required_cards: &'a [CardKind],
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

    // Guard against Jie Guan Yu's `Yijue` black-card hand ban (`hand_cards_banned_until_turn_end`).
    // When active, hand cards & non-locked General skills cannot be submitted; Pass is always legal.
    if hand_might_be_banned_by_yijue(view, me) && ctx.allow_pass {
        return Action::Pass;
    }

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
    if view.active_turn_seat == Seat::LORD
        && me != Seat::LORD
        && ctx.source_seat == Some(Seat::LORD)
    {
        // PlayPhase Jijiang asking Shu allies
        if ctx.respond_kind == RespondKind::Respond
            && ctx.required_cards.iter().any(|k| k.is_slash())
            && ctx.target_seat != Some(me)
        {
            return if role_hostility(view, Seat::LORD) <= -30 {
                pick_cheapest(options)
            } else {
                Action::Pass
            };
        }
    }

    // 4. Collateral: source forces us to Slash `target_seat` or surrender our weapon.
    if ctx.respond_kind == RespondKind::Use
        && ctx.required_cards.iter().any(|k| k.is_slash())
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
    let respond_kind = ctx.respond_kind;
    let required_cards = ctx.required_cards;
    let min_count = ctx.min_count;
    let max_count = ctx.max_count;
    let dying_ctx = ctx.dying_ctx;
    let mut out = Vec::new();
    let my_sv = seat_view(view, me);

    // 1. Physical hand cards
    if min_count == 1 && max_count == 1 {
        for &c in &view.my_hand {
            if !required_cards.contains(&c.kind) {
                continue;
            }
            if let Some(dying) = dying_ctx
                && c.kind == CardKind::Alcohol
                && !dying.allow_alcohol
            {
                continue;
            }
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

    // 2. Virtual conversion skills (strictly matching `VIRTUAL_CONVERSIONS` in sgs-core)
    if respond_kind == RespondKind::Discard {
        return out;
    }

    let general_unsealed = !my_sv.skills_sealed;

    // 2a. Jijiu (Huatuo): 1 Red Hand/Equip -> Peach (Use only, outside own turn)
    if general_unsealed
        && my_sv.general == Some(GEN_HUATUO)
        && respond_kind == RespondKind::Use
        && view.active_turn_seat != me
        && required_cards.contains(&CardKind::Peach)
    {
        for &c in &view.my_hand {
            if c.color == CardColor::Red {
                out.push(ResponseOption {
                    cost: card_keep_value(view, c) + 5,
                    action: Action::SubmitResponse {
                        cards: vec![c.id],
                        as_card: Some(CardKind::Peach),
                        skill_id: Some(SkillId::Jijiu),
                    },
                });
            }
        }
        for (_, eq) in equip_cards(my_sv) {
            if eq.color == CardColor::Red {
                out.push(ResponseOption {
                    cost: equip_quality(eq.kind) + 25,
                    action: Action::SubmitResponse {
                        cards: vec![eq.id],
                        as_card: Some(CardKind::Peach),
                        skill_id: Some(SkillId::Jijiu),
                    },
                });
            }
        }
    }

    // 2b. Qingguo (Jie Zhenji): 1 Black Hand -> Jink
    if general_unsealed
        && my_sv.general == Some(GEN_JIE_ZHENJI)
        && required_cards.contains(&CardKind::Jink)
    {
        for &c in &view.my_hand {
            if c.color == CardColor::Black {
                out.push(ResponseOption {
                    cost: card_keep_value(view, c) + 4,
                    action: Action::SubmitResponse {
                        cards: vec![c.id],
                        as_card: Some(CardKind::Jink),
                        skill_id: Some(SkillId::Qingguo),
                    },
                });
            }
        }
    }

    // 2c. Longdan (Jie Zhaoyun): 1 Hand Slash -> Jink OR 1 Hand Jink -> Slash
    if general_unsealed && my_sv.general == Some(GEN_JIE_ZHAOYUN) {
        if required_cards.contains(&CardKind::Jink) {
            for &c in &view.my_hand {
                if c.kind.is_slash() {
                    out.push(ResponseOption {
                        cost: card_keep_value(view, c),
                        action: Action::SubmitResponse {
                            cards: vec![c.id],
                            as_card: Some(CardKind::Jink),
                            skill_id: Some(SkillId::Longdan),
                        },
                    });
                }
            }
        }
        if required_cards.contains(&CardKind::Slash) {
            for &c in &view.my_hand {
                if c.kind == CardKind::Jink {
                    out.push(ResponseOption {
                        cost: card_keep_value(view, c) + 6,
                        action: Action::SubmitResponse {
                            cards: vec![c.id],
                            as_card: Some(CardKind::Slash),
                            skill_id: Some(SkillId::Longdan),
                        },
                    });
                }
            }
        }
    }

    // 2d. Wusheng (Jie Guanyu): 1 Red Hand/Equip -> Slash
    if general_unsealed
        && my_sv.general == Some(GEN_JIE_GUANYU)
        && required_cards.contains(&CardKind::Slash)
    {
        for &c in &view.my_hand {
            if c.color == CardColor::Red {
                out.push(ResponseOption {
                    cost: card_keep_value(view, c) + 6,
                    action: Action::SubmitResponse {
                        cards: vec![c.id],
                        as_card: Some(CardKind::Slash),
                        skill_id: Some(SkillId::Wusheng),
                    },
                });
            }
        }
        for (_, eq) in equip_cards(my_sv) {
            if eq.color == CardColor::Red {
                out.push(ResponseOption {
                    cost: equip_quality(eq.kind) + 30,
                    action: Action::SubmitResponse {
                        cards: vec![eq.id],
                        as_card: Some(CardKind::Slash),
                        skill_id: Some(SkillId::Wusheng),
                    },
                });
            }
        }
    }

    // 2e. Kanpo (Wolong Zhuge): 1 Black Hand -> Nullification (Use only)
    if general_unsealed
        && my_sv.general == Some(GEN_WOLONG_ZHUGE)
        && respond_kind == RespondKind::Use
        && required_cards.contains(&CardKind::Nullification)
    {
        for &c in &view.my_hand {
            if c.color == CardColor::Black {
                out.push(ResponseOption {
                    cost: card_keep_value(view, c) + 8,
                    action: Action::SubmitResponse {
                        cards: vec![c.id],
                        as_card: Some(CardKind::Nullification),
                        skill_id: Some(SkillId::Kanpo),
                    },
                });
            }
        }
    }

    // 2f. Spear (Weapon): 2 Hand -> Slash
    if my_sv
        .equips
        .weapon
        .is_some_and(|w| w.kind == CardKind::Spear)
        && required_cards.contains(&CardKind::Slash)
        && view.my_hand.len() >= 2
    {
        let mut ranked: Vec<(i32, CardView)> = view
            .my_hand
            .iter()
            .copied()
            .map(|c| (card_keep_value(view, c), c))
            .collect();
        ranked.sort_by_key(|&(v, c)| (v, c.id.0));
        let c0: CardId = ranked[0].1.id;
        let c1: CardId = ranked[1].1.id;
        out.push(ResponseOption {
            cost: ranked[0].0 + ranked[1].0 + 15,
            action: Action::SubmitResponse {
                cards: vec![c0, c1],
                as_card: Some(CardKind::Slash),
                skill_id: Some(SkillId::Spear),
            },
        });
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
