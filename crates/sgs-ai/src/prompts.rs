//! Zero-cheat heuristic handlers for the remaining 7 `PromptKind` variants:
//! `ChooseZoneCard`, `GuanxingArrange`, `DistributeCards`, `SelectCards`,
//! `SelectTargets`, `ChooseTriggerSkill`, and `ChooseOption`.

use sgs_core::{
    Action, CardAssignment, CardId, CardKind, CardView, ChooseOptionReason, EquipSlot,
    EquipZoneCardView, HiddenHandSlot, JudgeCardView, Phase, PlayerView, PromptOption,
    PromptOptionKey, Seat, SelectCardsReason, SelectTargetsReason, SkillId, Suit,
    TriggerSkillOption, ZoneCardPick, card_def,
};

use crate::eval::{
    card_id_keep_value, card_keep_value, equip_quality, is_masochism_general, mix_seed, my_seat,
    role_hostility, seat_view,
};

pub(crate) struct ChooseZonePromptCtx<'a> {
    pub target: Seat,
    pub hand_slots: &'a [HiddenHandSlot],
    pub equips: &'a [EquipZoneCardView],
    pub judge_zone: &'a [JudgeCardView],
    pub allow_hand: bool,
    pub allow_equip: bool,
    pub allow_judge: bool,
    pub seed: u64,
}

pub(crate) fn choose_zone_card(view: &PlayerView, ctx: &ChooseZonePromptCtx<'_>) -> Action {
    let target = ctx.target;
    let hand_slots = ctx.hand_slots;
    let equips = ctx.equips;
    let judge_zone = ctx.judge_zone;
    let allow_hand = ctx.allow_hand;
    let allow_equip = ctx.allow_equip;
    let allow_judge = ctx.allow_judge;
    let seed = ctx.seed;
    let h = role_hostility(view, target);
    let tv = seat_view(view, target);

    // 1. Friendly target with delayed tricks -> strip Indulgence / Lightning / SupplyShortage first!
    if h < 0 && allow_judge && !judge_zone.is_empty() {
        let best_idx = judge_zone
            .iter()
            .enumerate()
            .max_by_key(|&(_, jc)| match jc.virtual_as {
                CardKind::Indulgence => 30,
                CardKind::Lightning => 25,
                CardKind::SupplyShortage => 20,
                _ => 10,
            })
            .map_or(0, |(idx, _)| idx as u8);
        return Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: best_idx },
        };
    }

    // 2. Hostile target -> strip valuable equipment (avoid stripping SilverLion from a wounded enemy!)
    if h >= 0 && allow_equip && !equips.is_empty() {
        let best_equip = equips
            .iter()
            .map(|eq| {
                let mut q = equip_quality(eq.card.kind);
                if eq.card.kind == CardKind::SilverLion && tv.hp < tv.max_hp {
                    // Stripping SilverLion heals the wounded enemy! Avoid if hand pick is available.
                    q = -100;
                }
                if eq.slot == EquipSlot::Armor || eq.slot == EquipSlot::DefensiveHorse {
                    q += 12;
                }
                (q, eq.slot)
            })
            .max_by_key(|&(q, _)| q);

        if let Some((q, slot)) = best_equip
            && (q > 0 || !allow_hand || hand_slots.is_empty())
        {
            return Action::PickZoneCard {
                pick: ZoneCardPick::Equip { slot },
            };
        }
    }

    // 3. Blind hand pick using opaque `HiddenHandSlot`
    if allow_hand && !hand_slots.is_empty() {
        let idx = (mix_seed(seed, u64::from(target.0)) as usize) % hand_slots.len();
        return Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: hand_slots[idx],
            },
        };
    }

    // 4. Fallback to any legal equip or judge card
    if allow_equip && let Some(eq) = equips.first() {
        return Action::PickZoneCard {
            pick: ZoneCardPick::Equip { slot: eq.slot },
        };
    }
    if allow_judge && !judge_zone.is_empty() {
        return Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: 0 },
        };
    }

    Action::Pass
}

pub(crate) fn choose_guanxing(view: &PlayerView, cards: &[CardView]) -> Action {
    let Some(me) = my_seat(view) else {
        return Action::SubmitGuanxing {
            top: cards.iter().map(|c| c.id).collect(),
            bottom: Vec::new(),
        };
    };
    let my_sv = seat_view(view, me);
    let mut remaining: Vec<CardView> = cards.to_vec();
    let mut top: Vec<CardId> = Vec::with_capacity(cards.len());
    let mut bottom: Vec<CardId> = Vec::with_capacity(cards.len());

    // 1. If we have delayed tricks in judge_zone (LIFO: last entry judges first!), rig the judge card!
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

    // 2. Sort remaining cards by descending keep value; put top <= 2 good cards on top to draw!
    remaining.sort_by(|a, b| {
        card_keep_value(view, *b)
            .cmp(&card_keep_value(view, *a))
            .then_with(|| a.id.0.cmp(&b.id.0))
    });

    let mut draw_slots = 2usize;
    for card in remaining {
        let val = card_keep_value(view, card);
        if draw_slots > 0 && val >= 52 {
            top.push(card.id);
            draw_slots -= 1;
        } else {
            bottom.push(card.id);
        }
    }

    Action::SubmitGuanxing { top, bottom }
}

pub(crate) fn choose_distribute_cards(
    view: &PlayerView,
    cards: &[CardView],
    eligible_targets: &[Seat],
    min_assign: u8,
    max_assign: u8,
) -> Action {
    let alive_targets: Vec<Seat> = eligible_targets
        .iter()
        .copied()
        .filter(|&s| seat_view(view, s).alive)
        .collect();

    let min_n = usize::from(min_assign).min(cards.len());
    let max_n = usize::from(max_assign).min(cards.len());
    if alive_targets.is_empty() || max_n == 0 {
        return Action::SubmitDistribution {
            assignments: Vec::new(),
        };
    }

    // Find the friendliest eligible target (lowest hostility; tie-break by lowest HP).
    let best_target = alive_targets
        .iter()
        .copied()
        .min_by_key(|&s| {
            let sv = seat_view(view, s);
            (role_hostility(view, s), sv.hp, sv.hand_count, s.0)
        })
        .expect("non-empty alive_targets");
    let best_h = role_hostility(view, best_target);

    if min_n == 0 {
        // Optional distribution (e.g. Yiji): feed a strong ally!
        if best_h <= -30 {
            let mut ranked = cards.to_vec();
            ranked.sort_by(|a, b| {
                card_keep_value(view, *b)
                    .cmp(&card_keep_value(view, *a))
                    .then_with(|| a.id.0.cmp(&b.id.0))
            });
            let count = max_n.min(ranked.len());
            let assignments = ranked
                .iter()
                .take(count)
                .map(|c| CardAssignment {
                    card_id: c.id,
                    target: best_target,
                })
                .collect();
            return Action::SubmitDistribution { assignments };
        }
        return Action::SubmitDistribution {
            assignments: Vec::new(),
        };
    }

    // Mandatory distribution (e.g. Haoshi): assign `min_n` cards to 1 target (always satisfies max_targets >= 1).
    let mut ranked = cards.to_vec();
    if best_h <= 0 {
        // Ally: give higher-value cards.
        ranked.sort_by(|a, b| {
            card_keep_value(view, *b)
                .cmp(&card_keep_value(view, *a))
                .then_with(|| a.id.0.cmp(&b.id.0))
        });
    } else {
        // Forced to give to a non-ally: give lowest-value cards!
        ranked.sort_by(|a, b| {
            card_keep_value(view, *a)
                .cmp(&card_keep_value(view, *b))
                .then_with(|| a.id.0.cmp(&b.id.0))
        });
    }
    let assignments = ranked
        .iter()
        .take(min_n)
        .map(|c| CardAssignment {
            card_id: c.id,
            target: best_target,
        })
        .collect();
    Action::SubmitDistribution { assignments }
}

pub(crate) struct SelectCardsPromptCtx<'a> {
    pub min_count: u8,
    pub allow_pass: bool,
    pub selectable_cards: &'a [CardId],
    pub reason: SelectCardsReason,
}

pub(crate) fn choose_select_cards(view: &PlayerView, ctx: &SelectCardsPromptCtx<'_>) -> Action {
    let min_n = usize::from(ctx.min_count);
    let allow_pass = ctx.allow_pass;
    let selectable_cards = ctx.selectable_cards;
    let reason = ctx.reason;
    if selectable_cards.len() < min_n {
        return if allow_pass {
            Action::Pass
        } else {
            Action::ConfirmCards {
                cards: selectable_cards.to_vec(),
            }
        };
    }

    let me = my_seat(view);
    let my_sv = me.map(|s| seat_view(view, s));

    match reason {
        SelectCardsReason::DiscardPhase => {
            // Preserve Peach / Jink / Nullification / ExNihilo; discard lowest keep-value cards!
            let mut ranked: Vec<(i32, CardId)> = selectable_cards
                .iter()
                .copied()
                .map(|id| (card_id_keep_value(view, id), id))
                .collect();
            ranked.sort_by_key(|&(v, id)| (v, id.0));
            Action::ConfirmCards {
                cards: ranked.into_iter().take(min_n).map(|(_, id)| id).collect(),
            }
        }
        SelectCardsReason::AmazingGrace => {
            // Pick the highest-value revealed card!
            let best = selectable_cards
                .iter()
                .copied()
                .max_by_key(|&id| (card_id_keep_value(view, id), u8::MAX - id.0))
                .expect("non-empty");
            Action::ConfirmCards { cards: vec![best] }
        }
        SelectCardsReason::Pindian => {
            // Pick high rank while avoiding wasting Peach/Nullification when another high card exists.
            let best = selectable_cards
                .iter()
                .copied()
                .max_by_key(|&id| {
                    let def = card_def(id);
                    let rank_score = i32::from(def.rank.value()) * 14;
                    let keep_penalty = card_id_keep_value(view, id) / 2;
                    (rank_score - keep_penalty, def.rank.value())
                })
                .expect("non-empty");
            Action::ConfirmCards { cards: vec![best] }
        }
        SelectCardsReason::FireAttackShow | SelectCardsReason::DoubleSwordsDiscard => {
            let lowest = selectable_cards
                .iter()
                .copied()
                .min_by_key(|&id| (card_id_keep_value(view, id), id.0))
                .expect("non-empty");
            Action::ConfirmCards {
                cards: vec![lowest],
            }
        }
        SelectCardsReason::FireAttackDiscard => {
            let lowest = selectable_cards
                .iter()
                .copied()
                .min_by_key(|&id| (card_id_keep_value(view, id), id.0))
                .expect("non-empty");
            let val = card_id_keep_value(view, lowest);
            let low_hp = my_sv.is_some_and(|s| s.hp <= 1);
            if allow_pass && low_hp && val >= 100 {
                Action::Pass
            } else {
                Action::ConfirmCards {
                    cards: vec![lowest],
                }
            }
        }
        SelectCardsReason::AxeForceHit => {
            let mut ranked: Vec<(i32, CardId)> = selectable_cards
                .iter()
                .copied()
                .map(|id| (card_id_keep_value(view, id), id))
                .collect();
            ranked.sort_by_key(|&(v, id)| (v, id.0));
            if ranked.len() >= min_n && (ranked[0].0 + ranked[1].0) < 110 {
                Action::ConfirmCards {
                    cards: ranked.into_iter().take(min_n).map(|(_, id)| id).collect(),
                }
            } else if allow_pass {
                Action::Pass
            } else {
                Action::ConfirmCards {
                    cards: ranked.into_iter().take(min_n).map(|(_, id)| id).collect(),
                }
            }
        }
        SelectCardsReason::Retrial => {
            // Check if we can meaningfully influence an active JudgePhase delayed trick!
            if view.active_phase == Some(Phase::Judge) {
                let judge_seat = view.active_turn_seat;
                let jv = seat_view(view, judge_seat);
                let h = role_hostility(view, judge_seat);
                if let Some(top_j) = jv.judge_zone.last() {
                    let cur_card = view.processing_zone.last().map(|p| p.card);
                    match top_j.virtual_as {
                        CardKind::Indulgence => {
                            if h <= -30 {
                                // Ally: retrial to Heart if current isn't Heart!
                                if cur_card.is_none_or(|c| c.suit != Suit::Heart)
                                    && let Some(&heart) = selectable_cards
                                        .iter()
                                        .find(|&&id| card_def(id).suit == Suit::Heart)
                                {
                                    return Action::ConfirmCards { cards: vec![heart] };
                                }
                            } else if h >= 30
                                && cur_card.is_some_and(|c| c.suit == Suit::Heart)
                                && let Some(&non_heart) = selectable_cards
                                    .iter()
                                    .filter(|&&id| card_def(id).suit != Suit::Heart)
                                    .min_by_key(|&&id| card_id_keep_value(view, id))
                                && card_id_keep_value(view, non_heart) < 85
                            {
                                return Action::ConfirmCards {
                                    cards: vec![non_heart],
                                };
                            }
                        }
                        CardKind::Lightning => {
                            let is_boom = |id: CardId| {
                                let d = card_def(id);
                                d.suit == Suit::Spade && (2..=9).contains(&d.rank.value())
                            };
                            if h >= 30
                                && let Some(&boom) =
                                    selectable_cards.iter().find(|&&id| is_boom(id))
                            {
                                return Action::ConfirmCards { cards: vec![boom] };
                            }
                            if h <= -30
                                && cur_card.is_some_and(|c| {
                                    c.suit == Suit::Spade && (2..=9).contains(&c.rank.value())
                                })
                                && let Some(&safe) =
                                    selectable_cards.iter().find(|&&id| !is_boom(id))
                            {
                                return Action::ConfirmCards { cards: vec![safe] };
                            }
                        }
                        _ => {}
                    }
                }
            }
            if allow_pass {
                Action::Pass
            } else {
                Action::ConfirmCards {
                    cards: selectable_cards[..min_n].to_vec(),
                }
            }
        }
        SelectCardsReason::QiaobianSkip => {
            let should_skip = match view.active_phase {
                Some(Phase::Judge) => my_sv.is_some_and(|s| !s.judge_zone.is_empty()),
                Some(Phase::Discard) => {
                    my_sv.is_some_and(|s| view.my_hand.len() > usize::from(s.max_hand_size) + 1)
                }
                _ => false,
            };
            if should_skip {
                let lowest = selectable_cards
                    .iter()
                    .copied()
                    .min_by_key(|&id| (card_id_keep_value(view, id), id.0))
                    .expect("non-empty");
                if card_id_keep_value(view, lowest) < 85 {
                    return Action::ConfirmCards {
                        cards: vec![lowest],
                    };
                }
            }
            if allow_pass {
                Action::Pass
            } else {
                Action::ConfirmCards {
                    cards: selectable_cards[..min_n].to_vec(),
                }
            }
        }
        SelectCardsReason::YijueShow => {
            // Show lowest-value card (slightly prefer Black when healthy to deny Guan Yu the card + heal).
            let chosen = selectable_cards
                .iter()
                .copied()
                .min_by_key(|&id| {
                    let mut sc = card_id_keep_value(view, id);
                    if card_def(id).suit.color() == sgs_core::CardColor::Black {
                        sc -= 10;
                    }
                    (sc, id.0)
                })
                .expect("non-empty");
            Action::ConfirmCards {
                cards: vec![chosen],
            }
        }
        SelectCardsReason::TieqiDiscard | SelectCardsReason::LiuliDiscard => {
            let lowest = selectable_cards
                .iter()
                .copied()
                .min_by_key(|&id| (card_id_keep_value(view, id), id.0))
                .expect("non-empty");
            let val = card_id_keep_value(view, lowest);
            let low_hp = my_sv.is_some_and(|s| s.hp <= 2);
            if !allow_pass || low_hp || val < 72 {
                Action::ConfirmCards {
                    cards: vec![lowest],
                }
            } else {
                Action::Pass
            }
        }
        SelectCardsReason::JizhiDiscard => {
            let lowest = selectable_cards
                .iter()
                .copied()
                .min_by_key(|&id| (card_id_keep_value(view, id), id.0))
                .expect("non-empty");
            if allow_pass && card_id_keep_value(view, lowest) >= 45 {
                Action::Pass
            } else {
                Action::ConfirmCards {
                    cards: vec![lowest],
                }
            }
        }
    }
}

pub(crate) fn choose_select_targets(
    view: &PlayerView,
    min_count: u8,
    max_count: u8,
    allow_pass: bool,
    eligible_targets: &[Seat],
    reason: SelectTargetsReason,
) -> Action {
    let min_n = usize::from(min_count);
    let max_n = usize::from(max_count).min(eligible_targets.len());
    if eligible_targets.len() < min_n || max_n == 0 {
        return Action::Pass;
    }

    let me = my_seat(view);
    let my_sv = me.map(|s| seat_view(view, s));

    // Score each eligible target: higher score = more desirable to select!
    let mut scored: Vec<(i32, Seat)> = eligible_targets
        .iter()
        .copied()
        .map(|t| {
            let h = role_hostility(view, t);
            let tv = seat_view(view, t);
            let sc = match reason {
                // Offensive / disruptive skills: prefer highest hostility
                SelectTargetsReason::Tuxi
                | SelectTargetsReason::QiaobianDraw
                | SelectTargetsReason::QuhuDamage
                | SelectTargetsReason::LiyuDuel
                | SelectTargetsReason::Leiji
                | SelectTargetsReason::LuanwuSlash
                | SelectTargetsReason::TransferTarget
                | SelectTargetsReason::SkillTarget => h,

                // Beneficial / draw skills: prefer self & strongest allies
                SelectTargetsReason::Jieming => {
                    let missing = i32::from((tv.max_hp as i16 - tv.hand_count as i16).max(0));
                    if h <= 0 { -h + missing * 15 } else { -h - 60 }
                }
                SelectTargetsReason::YajiaoGive | SelectTargetsReason::Lianying => -h,

                // Fangzhu: flip enemy face-down (or unflip a turned-over ally!)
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

                // Fenwei (CancelTarget): protect allies from harmful multi-tricks, or block enemies
                SelectTargetsReason::CancelTarget => {
                    let trick = view.processing_zone.last().map(|p| p.card.kind);
                    let beneficial =
                        matches!(trick, Some(CardKind::AmazingGrace | CardKind::PeachGarden));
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
            };
            (sc, t)
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

    let positive: Vec<Seat> = scored
        .iter()
        .filter(|&&(sc, _)| sc > 0)
        .take(max_n)
        .map(|&(_, t)| t)
        .collect();

    if positive.len() >= min_n && !positive.is_empty() {
        return Action::ConfirmTargets { targets: positive };
    }
    if allow_pass {
        return Action::Pass;
    }
    Action::ConfirmTargets {
        targets: scored
            .into_iter()
            .take(min_n.max(1).min(max_n))
            .map(|(_, t)| t)
            .collect(),
    }
}

pub(crate) fn choose_trigger_skill(view: &PlayerView, options: &[TriggerSkillOption]) -> Action {
    let Some(me) = my_seat(view) else {
        return Action::Pass;
    };
    let my_sv = seat_view(view, me);

    let mut best: Option<(i32, SkillId)> = None;
    for opt in options {
        let score = match opt.skill_id {
            // Strictly positive / core survival triggers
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
                // Trigger Haoshi when resulting hand < 6 (no forced split) OR we have a strong ally!
                let has_strong_ally = (0..sgs_core::SEAT_COUNT).any(|s| {
                    let seat = Seat(s);
                    seat != me
                        && view.seats[usize::from(s)].alive
                        && role_hostility(view, seat) <= -30
                });
                if view.my_hand.len() <= 1 || has_strong_ally {
                    78
                } else {
                    -10
                }
            }
            SkillId::Songwei => {
                // Only donate card to Cao Pi Lord if friendly to Lord!
                if role_hostility(view, Seat::LORD) <= -20 {
                    75
                } else {
                    -20
                }
            }
            SkillId::Qianxun => {
                // Protect hand from hostile tricks when hand is non-empty.
                if view.active_turn_seat != me { 74 } else { -10 }
            }
            SkillId::IceSword => {
                // Use IceSword to avoid feeding masochism enemies (Guo Jia, Cao Cao, Sima Yi, Xun Yu, Cao Pi).
                let victim_is_masochism = (0..sgs_core::SEAT_COUNT).any(|s| {
                    let sv = &view.seats[usize::from(s)];
                    sv.alive
                        && Seat(s) != me
                        && role_hostility(view, Seat(s)) > 0
                        && is_masochism_general(sv.general)
                });
                if victim_is_masochism { 70 } else { -10 }
            }
            SkillId::Blade => {
                // Follow-up Slash if we have another Slash in hand.
                if view.my_hand.iter().any(|c| c.kind.is_slash()) {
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
                // Enter Retrial prompt only during JudgePhase (we can still Pass inside SelectCards).
                if view.active_phase == Some(Phase::Judge) {
                    50
                } else {
                    -10
                }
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
                // Limited skill: trigger when allies or self are threatened by AOE.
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
        };
        if score > 0 && best.is_none_or(|b| score > b.0) {
            best = Some((score, opt.skill_id));
        }
    }

    match best {
        Some((_, skill_id)) => Action::TriggerSkill { skill_id },
        None => Action::Pass,
    }
}

pub(crate) fn choose_option(
    view: &PlayerView,
    reason: ChooseOptionReason,
    options: &[PromptOption],
) -> Action {
    let Some(first) = options.first() else {
        return Action::Pass;
    };
    let me = my_seat(view);
    let my_sv = me.map(|s| seat_view(view, s));

    let find_key = |key: PromptOptionKey| options.iter().find(|o| o.key == key).map(|o| o.index);

    let chosen_index = match reason {
        ChooseOptionReason::FanjianChoice => {
            // NEVER suicide at 1 HP!
            let hp = my_sv.map_or(1, |s| s.hp);
            if hp <= 1 || view.my_hand.len() <= 2 {
                find_key(PromptOptionKey::ShowAndDiscardSuit).unwrap_or(first.index)
            } else if hp >= 3
                && view.my_hand.len() >= 4
                && let Some(idx) = find_key(PromptOptionKey::LoseHp)
            {
                idx
            } else {
                find_key(PromptOptionKey::ShowAndDiscardSuit).unwrap_or(first.index)
            }
        }
        ChooseOptionReason::DoubleSwordsChoice => {
            let min_val = view
                .my_hand
                .iter()
                .map(|c| card_keep_value(view, *c))
                .min()
                .unwrap_or(100);
            if min_val < 42
                && let Some(idx) = find_key(PromptOptionKey::DiscardHandCard)
            {
                idx
            } else {
                find_key(PromptOptionKey::AttackerDrawCard).unwrap_or(first.index)
            }
        }
        ChooseOptionReason::RendeVirtualBasic => {
            // Prefer Peach when wounded, then Slash variants, then Pass.
            if my_sv.is_some_and(|s| s.hp < s.max_hp)
                && let Some(idx) = find_key(PromptOptionKey::Peach)
            {
                idx
            } else if let Some(idx) = find_key(PromptOptionKey::FireSlash)
                .or_else(|| find_key(PromptOptionKey::ThunderSlash))
                .or_else(|| find_key(PromptOptionKey::Slash))
            {
                idx
            } else if let Some(idx) = find_key(PromptOptionKey::Pass) {
                idx
            } else {
                first.index
            }
        }
        ChooseOptionReason::YijueHeal => {
            // Guan Yu targets enemies with Yijue -> decline!
            find_key(PromptOptionKey::Decline).unwrap_or(first.index)
        }
        ChooseOptionReason::YajiaoDiscard => {
            find_key(PromptOptionKey::Discard).unwrap_or(first.index)
        }
    };

    Action::SelectOption {
        option_index: chosen_index,
    }
}
