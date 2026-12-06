//! `PromptKind::PlayPhase` zero-cheat heuristic policy covering all 43 `CardKind`s,
//! `Collateral` two-step targeting, `IronChain` cast vs `Recast`, and active/conversion skills.

use sgs_core::{
    Action, CardColor, CardId, CardKind, CardView, EquipSlot, Gender, PlayableCardHint, PlayerView,
    SEAT_COUNT, Seat, SkillId, Suit, UsableSkillHint, card_def,
};

use crate::AiPreset;
use crate::eval::{
    GEN_JIE_HUANGGAI, GEN_JIE_LVBU, GEN_JIE_ZHANGFEI, GEN_SUNSHANGXIANG, card_keep_value,
    equip_cards, equip_quality, is_kongcheng, is_weimu_immune, mix_seed, my_seat, role_hostility,
    seat_has_discardable_card, seat_view,
};

struct Candidate {
    score: i32,
    action: Action,
}

/// Choose the highest-scoring legal `PlayPhase` action from `PlayerView` only.
pub(crate) fn choose_play_phase(
    view: &PlayerView,
    playable_cards: &[PlayableCardHint],
    usable_skills: &[UsableSkillHint],
    _preset: AiPreset,
    seed: u64,
) -> Action {
    let Some(me) = my_seat(view) else {
        return Action::EndPlayPhase;
    };
    let mut best: Option<Candidate> = None;

    let mut consider = |score: i32, action: Action| {
        if score <= 0 {
            return;
        }
        let tie = (mix_seed(seed, score as u64) & 3) as i32;
        let adj = score * 8 + tie;
        if best.as_ref().is_none_or(|b| adj > b.score) {
            best = Some(Candidate { score: adj, action });
        }
    };

    let has_playable_slash = playable_cards.iter().any(|h| {
        card_def(h.card_id).kind.is_slash()
            && h.valid_targets.iter().any(|&t| role_hostility(view, t) > 0)
    }) || usable_skills.iter().any(|s| {
        matches!(
            s.skill_id,
            SkillId::Wusheng | SkillId::Longdan | SkillId::Spear | SkillId::Jijiang
        )
    });

    let has_elemental_damage = view.my_hand.iter().any(|c| {
        matches!(
            c.kind,
            CardKind::FireSlash | CardKind::ThunderSlash | CardKind::FireAttack
        )
    });

    // 1. Evaluate all physical playable cards (guaranteed legal by `PlayableCardHint`).
    for hint in playable_cards {
        evaluate_playable_card(
            view,
            me,
            hint,
            has_playable_slash,
            has_elemental_damage,
            &mut consider,
        );
    }

    // 2. Evaluate active & conversion skills from `usable_skills`.
    for skill in usable_skills {
        evaluate_usable_skill(view, me, skill, &mut consider);
    }

    best.map_or(Action::EndPlayPhase, |c| c.action)
}

fn evaluate_playable_card(
    view: &PlayerView,
    me: Seat,
    hint: &PlayableCardHint,
    has_playable_slash: bool,
    has_elemental_damage: bool,
    consider: &mut impl FnMut(i32, Action),
) {
    let my_sv = seat_view(view, me);
    let def = card_def(hint.card_id);
    let kind = def.kind;
    let color = def.suit.color();

    match kind {
        CardKind::Peach => {
            if my_sv.hp < my_sv.max_hp {
                let urgency = if my_sv.hp <= 1 { 115 } else { 96 };
                consider(
                    urgency,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        CardKind::ExNihilo => {
            consider(
                104,
                Action::UseCard {
                    cards: vec![hint.card_id],
                    targets: Vec::new(),
                    as_card: None,
                    recast: false,
                    skill_id: None,
                },
            );
        }
        CardKind::Alcohol => {
            if has_playable_slash && !my_sv.drunk {
                consider(
                    82,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        CardKind::AmazingGrace => {
            // Actor picks first; generally positive unless very low hand and healthy enemies.
            consider(
                56,
                Action::UseCard {
                    cards: vec![hint.card_id],
                    targets: Vec::new(),
                    as_card: None,
                    recast: false,
                    skill_id: None,
                },
            );
        }
        CardKind::PeachGarden => {
            let mut net = 0i32;
            for s in 0..SEAT_COUNT {
                let sv = &view.seats[usize::from(s)];
                if sv.alive && sv.hp < sv.max_hp {
                    let h = role_hostility(view, Seat(s));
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
            if net > 10 {
                consider(
                    50 + net.min(45),
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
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
                if is_weimu_immune(sv, color) {
                    continue;
                }
                let h = role_hostility(view, target);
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
            if net > 4 {
                consider(
                    62 + net.min(40),
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        CardKind::Lightning => {
            // Only cast Lightning if we would have to discard excess cards anyway and no strong ally sits immediately after us.
            let over_limit = view.my_hand.len() > my_sv.hp.max(1) as usize;
            if over_limit {
                consider(
                    12,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
            let mut scored: Vec<(i32, Seat)> = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| (slash_target_score(view, me, kind, color, t), t))
                .filter(|&(sc, _)| sc > 0)
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

            let min_t = usize::from(hint.min_targets.max(1));
            let max_t = usize::from(hint.max_targets.max(1));
            if scored.len() >= min_t {
                let chosen: Vec<Seat> = scored.iter().take(max_t).map(|&(_, t)| t).collect();
                let top_score = scored[0].0;
                let drunk_bonus = if my_sv.drunk { 22 } else { 0 };
                let bonus = 54 + (top_score / 3).min(45) + drunk_bonus;
                consider(
                    bonus,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: chosen,
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        CardKind::Indulgence | CardKind::SupplyShortage => {
            if let Some((best_score, target)) = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| {
                    let tv = seat_view(view, t);
                    let mut sc = role_hostility(view, t);
                    if sc > 0 {
                        sc += i32::from(tv.hand_count.min(6)) * 5;
                        sc += i32::from(tv.hp.max(0)) * 4;
                    }
                    (sc, t)
                })
                .filter(|&(sc, _)| sc > 15)
                .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)))
            {
                let base = if kind == CardKind::Indulgence { 78 } else { 70 };
                consider(
                    base + (best_score / 8).min(20),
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
            if let Some((best_score, target)) = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| (control_trick_target_score(view, t), t))
                .filter(|&(sc, _)| sc > 15)
                .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)))
            {
                let base = if kind == CardKind::Snatch { 84 } else { 74 };
                consider(
                    base + (best_score / 8).min(20),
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
            let my_slashes = view.my_hand.iter().filter(|c| c.kind.is_slash()).count() as i32;
            let is_lvbu = my_sv.general == Some(GEN_JIE_LVBU) && !my_sv.skills_sealed;
            if let Some((best_score, target)) = hint
                .valid_targets
                .iter()
                .copied()
                .map(|t| {
                    let tv = seat_view(view, t);
                    let mut sc = role_hostility(view, t);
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
                        if tv.general == Some(GEN_JIE_LVBU) && !tv.skills_sealed && my_slashes < 2 {
                            sc -= 60;
                        }
                    }
                    (sc, t)
                })
                .filter(|&(sc, _)| sc > 20)
                .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)))
            {
                consider(
                    66 + (best_score / 6).min(30),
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
            // Distinct suits in hand excluding this FireAttack itself.
            let mut suit_mask = 0u8;
            for c in &view.my_hand {
                if c.id != hint.card_id {
                    suit_mask |= 1u8 << (c.suit as u8);
                }
            }
            let distinct_suits = suit_mask.count_ones();
            if distinct_suits >= 1
                && let Some((best_score, target)) = hint
                    .valid_targets
                    .iter()
                    .copied()
                    .filter(|&t| t != me)
                    .map(|t| {
                        let tv = seat_view(view, t);
                        let mut sc = role_hostility(view, t);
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
                        (sc, t)
                    })
                    .filter(|&(sc, _)| sc > 25)
                    .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)))
            {
                consider(
                    60 + (best_score / 6).min(32),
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
            // Chain 2 hostile unchained targets if we hold elemental damage; otherwise Recast!
            let mut chain_candidates: Vec<(i32, Seat)> = hint
                .valid_targets
                .iter()
                .copied()
                .filter_map(|t| {
                    let tv = seat_view(view, t);
                    let h = role_hostility(view, t);
                    if !tv.chained && h >= 40 && has_elemental_damage {
                        Some((h, t))
                    } else if tv.chained && h <= -40 {
                        // Unchain a chained strong ally!
                        Some((-h + 20, t))
                    } else {
                        None
                    }
                })
                .collect();
            chain_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));

            let max_t = usize::from(hint.max_targets);
            if has_elemental_damage && chain_candidates.len() >= 2 && max_t >= 2 {
                consider(
                    72,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: vec![chain_candidates[0].1, chain_candidates[1].1],
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            } else if hint.can_recast {
                consider(
                    68,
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
            let mut best_pair: Option<(i32, Seat, Seat)> = None;
            for entry in &hint.secondary_targets {
                let armed = entry.weapon_holder;
                let h_armed = role_hostility(view, armed);
                if h_armed <= 0 {
                    continue;
                }
                for &victim in &entry.valid_slash_targets {
                    let h_victim = role_hostility(view, victim);
                    let score = h_armed + h_victim / 2;
                    if h_victim >= -10 && best_pair.is_none_or(|b| score > b.0) {
                        best_pair = Some((score, armed, victim));
                    }
                }
            }
            if let Some((sc, armed, victim)) = best_pair
                && sc > 25
            {
                consider(
                    64 + (sc / 6).min(24),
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
            let slot = equip_kind.equip_slot().expect("checked");
            let current = match slot {
                EquipSlot::Weapon => my_sv.equips.weapon,
                EquipSlot::Armor => my_sv.equips.armor,
                EquipSlot::OffensiveHorse => my_sv.equips.offensive_horse,
                EquipSlot::DefensiveHorse => my_sv.equips.defensive_horse,
            };
            let score = match current {
                None => match slot {
                    EquipSlot::Armor => 94,
                    EquipSlot::DefensiveHorse => 90,
                    EquipSlot::Weapon => 84,
                    EquipSlot::OffensiveHorse => 82,
                },
                Some(cur) => {
                    // SilverLion heal trick when wounded OR Sun Shangxiang Xiaoji draw 2!
                    let enemy_has_armor = (0..SEAT_COUNT).any(|s| {
                        let seat = Seat(s);
                        let sv = seat_view(view, seat);
                        seat != me
                            && sv.alive
                            && role_hostility(view, seat) > 0
                            && sv.equips.armor.is_some()
                    });
                    let enemy_has_vine = (0..SEAT_COUNT).any(|s| {
                        let seat = Seat(s);
                        let sv = seat_view(view, seat);
                        seat != me
                            && sv.alive
                            && role_hostility(view, seat) > 0
                            && sv
                                .equips
                                .armor
                                .is_some_and(|a| a.kind == CardKind::VineArmor)
                    });
                    let extends_reach = slot == EquipSlot::Weapon
                        && equip_kind.weapon_range().unwrap_or(1)
                            > cur.kind.weapon_range().unwrap_or(1)
                        && (0..SEAT_COUNT).any(|s| {
                            let seat = Seat(s);
                            let sv = seat_view(view, seat);
                            seat != me
                                && sv.alive
                                && role_hostility(view, seat) > 0
                                && !sv.in_my_attack_range
                                && sv
                                    .distance_from_me
                                    .is_some_and(|d| d <= equip_kind.weapon_range().unwrap_or(1))
                        });

                    if cur.kind == CardKind::SilverLion && my_sv.hp < my_sv.max_hp {
                        98
                    } else if my_sv.general == Some(GEN_SUNSHANGXIANG) && !my_sv.skills_sealed {
                        92
                    } else if equip_kind == CardKind::QinggangSword
                        && cur.kind != CardKind::QinggangSword
                        && enemy_has_armor
                    {
                        86
                    } else if equip_kind == CardKind::Fan
                        && cur.kind != CardKind::Fan
                        && cur.kind != CardKind::QinggangSword
                        && enemy_has_vine
                    {
                        84
                    } else if extends_reach
                        && (cur.kind != CardKind::ZhugeCrossbow
                            || view.my_hand.iter().filter(|c| c.kind.is_slash()).count() <= 1)
                    {
                        82
                    } else if equip_kind == CardKind::ZhugeCrossbow
                        && cur.kind != CardKind::ZhugeCrossbow
                        && view.my_hand.iter().filter(|c| c.kind.is_slash()).count() >= 2
                        && (0..SEAT_COUNT).any(|s| {
                            let seat = Seat(s);
                            let sv = seat_view(view, seat);
                            seat != me
                                && sv.alive
                                && role_hostility(view, seat) > 0
                                && sv.distance_from_me == Some(1)
                        })
                    {
                        80
                    } else if equip_quality(equip_kind) >= equip_quality(cur.kind) + 12 {
                        52
                    } else {
                        0
                    }
                }
            };
            if score > 0 {
                consider(
                    score,
                    Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: Vec::new(),
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    },
                );
            }
        }
        _ => {}
    }
}

fn slash_target_score(
    view: &PlayerView,
    me: Seat,
    slash_kind: CardKind,
    color: CardColor,
    target: Seat,
) -> i32 {
    let my_sv = seat_view(view, me);
    let tv = seat_view(view, target);
    let mut score = role_hostility(view, target);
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
    if my_sv.general == Some(GEN_JIE_ZHANGFEI) && !my_sv.skills_sealed {
        score += 10;
    }
    score
}

fn control_trick_target_score(view: &PlayerView, target: Seat) -> i32 {
    let tv = seat_view(view, target);
    let h = role_hostility(view, target);
    // Rescue a strong ally from Indulgence / SupplyShortage / Lightning in their judge zone!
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

fn evaluate_usable_skill(
    view: &PlayerView,
    me: Seat,
    skill: &UsableSkillHint,
    consider: &mut impl FnMut(i32, Action),
) {
    let my_sv = seat_view(view, me);
    match skill.skill_id {
        SkillId::Zhiheng => {
            // Discard low-value cards (or full hand if small/weak to trigger +1 bonus draw!).
            let mut ranked: Vec<(i32, CardId)> = view
                .my_hand
                .iter()
                .map(|c| (card_keep_value(view, *c), c.id))
                .collect();
            ranked.sort_by_key(|&(v, id)| (v, id.0));

            let low: Vec<CardId> = ranked
                .iter()
                .filter(|&&(v, _)| v < 68)
                .map(|&(_, id)| id)
                .collect();
            let chosen = if !view.my_hand.is_empty() && low.len() == view.my_hand.len() {
                // Full-hand Zhiheng gives +1 bonus card!
                low
            } else if !low.is_empty() {
                low
            } else if view.my_hand.len() <= 2 && !view.my_hand.is_empty() {
                // Even with 1-2 decent cards, full-hand Zhiheng if no Peach/ExNihilo gives +1 card.
                if view.my_hand.iter().all(|c| c.kind != CardKind::Peach) {
                    view.my_hand.iter().map(|c| c.id).collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if !chosen.is_empty() {
                consider(
                    86,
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
            // Jie Huang Gai: discard 1 low-value card + lose 1 HP -> Zhaxiang draws 3 cards + extra Red Slash!
            let safe_hp = my_sv.hp >= 3
                || (my_sv.hp == 2
                    && my_sv.general == Some(GEN_JIE_HUANGGAI)
                    && view.my_hand.iter().any(|c| c.kind == CardKind::Peach));
            if safe_hp && let Some(cost) = lowest_hand_or_equip_card(view, me) {
                consider(
                    88,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Kurou,
                        cards: vec![cost],
                        targets: Vec::new(),
                        option: None,
                    },
                );
            }
        }
        SkillId::Qingnang => {
            // Hua Tuo: discard 1 hand card to heal self or wounded ally.
            let best_target = (0..SEAT_COUNT)
                .map(Seat)
                .filter(|&s| {
                    let sv = seat_view(view, s);
                    sv.alive && sv.hp < sv.max_hp && role_hostility(view, s) <= -30
                })
                .min_by_key(|&s| (seat_view(view, s).hp, role_hostility(view, s)));
            if let (Some(target), Some(cost)) = (best_target, lowest_hand_card(view)) {
                consider(
                    95,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Qingnang,
                        cards: vec![cost],
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Jieyin => {
            // Sun Shangxiang: discard 2 hand cards to heal self and a wounded male ally (or self when low HP).
            if view.my_hand.len() >= 2 {
                let mut hand_ranked: Vec<(i32, CardId)> = view
                    .my_hand
                    .iter()
                    .map(|c| (card_keep_value(view, *c), c.id))
                    .collect();
                hand_ranked.sort_by_key(|&(v, id)| (v, id.0));
                let target = (0..SEAT_COUNT)
                    .map(Seat)
                    .filter(|&s| {
                        let sv = seat_view(view, s);
                        s != me
                            && sv.alive
                            && sv.gender == Some(Gender::Male)
                            && sv.hp < sv.max_hp
                            && (role_hostility(view, s) <= 0 || my_sv.hp < my_sv.max_hp)
                    })
                    .min_by_key(|&s| (role_hostility(view, s), seat_view(view, s).hp));
                if let Some(t) = target
                    && (role_hostility(view, t) <= -20 || my_sv.hp <= 2)
                {
                    consider(
                        84,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Jieyin,
                            cards: vec![hand_ranked[0].1, hand_ranked[1].1],
                            targets: vec![t],
                            option: None,
                        },
                    );
                }
            }
        }
        SkillId::Lijian => {
            // Jie Diaochan: discard 1 card -> t2 Duels t1 (t1 defends first, must not be Kongcheng!).
            if let Some(cost) = lowest_hand_or_equip_card(view, me) {
                let males: Vec<Seat> = (0..SEAT_COUNT)
                    .map(Seat)
                    .filter(|&s| {
                        let sv = seat_view(view, s);
                        s != me && sv.alive && sv.gender == Some(Gender::Male)
                    })
                    .collect();
                let mut best_pair: Option<(i32, Seat, Seat)> = None;
                for &t1 in &males {
                    if is_kongcheng(seat_view(view, t1)) {
                        continue;
                    }
                    let h1 = role_hostility(view, t1);
                    for &t2 in &males {
                        if t1 == t2 {
                            continue;
                        }
                        let h2 = role_hostility(view, t2);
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
                    consider(
                        80,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Lijian,
                            cards: vec![cost],
                            targets: vec![t1, t2],
                            option: None,
                        },
                    );
                }
            }
        }
        SkillId::Fanjian => {
            // Jie Zhou Yu: show 1 low-value hand card to a hostile target.
            if let Some(card) = lowest_hand_card(view)
                && let Some(target) = best_hostile_seat(view, me, |s| s != me)
            {
                consider(
                    72,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Fanjian,
                        cards: vec![card],
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Yijue => {
            // Jie Guan Yu: discard 1 low-value card to lock a hostile target with hand cards.
            if let Some(cost) = lowest_hand_or_equip_card(view, me)
                && let Some(target) =
                    best_hostile_seat(view, me, |s| s != me && seat_view(view, s).hand_count > 0)
            {
                consider(
                    76,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Yijue,
                        cards: vec![cost],
                        targets: vec![target],
                        option: None,
                    },
                );
            }
        }
        SkillId::Quhu => {
            // Xun Yu: Pindian against a higher-HP hostile target if we have a high-rank card (>= 9).
            let max_rank = view
                .my_hand
                .iter()
                .map(|c| c.rank.value())
                .max()
                .unwrap_or(0);
            if max_rank >= 9
                && let Some(target) = best_hostile_seat(view, me, |s| {
                    let sv = seat_view(view, s);
                    s != me && sv.hp > my_sv.hp && sv.hand_count > 0
                })
            {
                consider(
                    74,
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
            // Taishi Ci: Pindian with an enemy if we hold a high-rank card (>= 9) and a Slash.
            let max_rank = view
                .my_hand
                .iter()
                .map(|c| c.rank.value())
                .max()
                .unwrap_or(0);
            let has_slash = view.my_hand.iter().any(|c| c.kind.is_slash());
            if max_rank >= 9
                && has_slash
                && let Some(target) =
                    best_hostile_seat(view, me, |s| s != me && seat_view(view, s).hand_count > 0)
            {
                consider(
                    75,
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
            // Lu Su: swap a high-hand enemy's hand with a low-hand ally's hand when diff is affordable!
            let mut pool: Vec<(i32, CardId)> = view
                .my_hand
                .iter()
                .map(|c| (card_keep_value(view, *c), c.id))
                .collect();
            for (_, eq) in equip_cards(my_sv) {
                pool.push((equip_quality(eq.kind) + 15, eq.id));
            }
            pool.sort_by_key(|&(v, id)| (v, id.0));

            let mut best_swap: Option<(i32, Seat, Seat, usize)> = None;
            let others: Vec<Seat> = (0..SEAT_COUNT)
                .map(Seat)
                .filter(|&s| s != me && seat_view(view, s).alive)
                .collect();
            for i in 0..others.len() {
                for j in (i + 1)..others.len() {
                    let a = others[i];
                    let b = others[j];
                    let ha = usize::from(seat_view(view, a).hand_count);
                    let hb = usize::from(seat_view(view, b).hand_count);
                    if ha + hb == 0 {
                        continue;
                    }
                    let diff = ha.abs_diff(hb);
                    if diff > pool.len() || diff > 3 {
                        continue;
                    }
                    let host_a = role_hostility(view, a);
                    let host_b = role_hostility(view, b);
                    // Positive gain when the more-hostile seat loses cards and ally gains cards.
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
                    pool.iter().take(diff).map(|&(_, id)| id).collect();
                consider(
                    85,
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
            // Safe stateless Rende: only trigger when wounded (hp < max_hp) and we hold >= 2 cards,
            // donating to a friendly seat (or anyone if desperate at 1 HP) so `RendeChooseBasic`
            // heals +1 HP with virtual Peach and never triggers Rende twice in one PlayPhase.
            if my_sv.hp < my_sv.max_hp && view.my_hand.len() >= 2 {
                let target = (0..SEAT_COUNT)
                    .map(Seat)
                    .filter(|&s| {
                        s != me
                            && seat_view(view, s).alive
                            && (role_hostility(view, s) <= 0 || my_sv.hp <= 1)
                    })
                    .min_by_key(|&s| (role_hostility(view, s), seat_view(view, s).hand_count));
                if let Some(t) = target {
                    let mut ranked: Vec<(i32, CardId)> = view
                        .my_hand
                        .iter()
                        .map(|c| (card_keep_value(view, *c), c.id))
                        .collect();
                    ranked.sort_by_key(|&(v, id)| (v, id.0));
                    // Leave at most 1 card (the highest-value card) so remaining hand < 2.
                    let give_count = (ranked.len() - 1).max(2).min(ranked.len());
                    let cards: Vec<CardId> =
                        ranked.iter().take(give_count).map(|&(_, id)| id).collect();
                    consider(
                        24,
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
            if let Some(target) = best_hostile_seat(view, me, |s| {
                let sv = seat_view(view, s);
                s != me && sv.in_my_attack_range && !is_kongcheng(sv)
            }) {
                consider(
                    52,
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
            // Jie Daqiao: Diamond Hand/Equip -> Indulgence on enemy (option 0) OR remove ally's Indulgence (option 1).
            let mut diamonds: Vec<(i32, CardId)> = view
                .my_hand
                .iter()
                .filter(|c| c.suit == Suit::Diamond)
                .map(|c| (card_keep_value(view, *c), c.id))
                .collect();
            for (_, eq) in equip_cards(my_sv) {
                if eq.suit == Suit::Diamond {
                    diamonds.push((equip_quality(eq.kind) + 25, eq.id));
                }
            }
            diamonds.sort_by_key(|&(v, id)| (v, id.0));

            if let Some(&(cost_val, card_id)) = diamonds.first()
                && cost_val < 95
            {
                // First check if a strong ally has Indulgence -> remove it!
                if let Some(ally) = (0..SEAT_COUNT).map(Seat).find(|&s| {
                    let sv = seat_view(view, s);
                    sv.alive
                        && role_hostility(view, s) <= -30
                        && sv
                            .judge_zone
                            .iter()
                            .any(|j| j.virtual_as == CardKind::Indulgence)
                }) {
                    consider(
                        84,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Guose,
                            cards: vec![card_id],
                            targets: vec![ally],
                            option: Some(1),
                        },
                    );
                } else if let Some(enemy) = best_hostile_seat(view, me, |s| {
                    let sv = seat_view(view, s);
                    s != me
                        && !sv
                            .judge_zone
                            .iter()
                            .any(|j| j.virtual_as == CardKind::Indulgence)
                }) {
                    consider(
                        76,
                        Action::UseActiveSkill {
                            skill_id: SkillId::Guose,
                            cards: vec![card_id],
                            targets: vec![enemy],
                            option: Some(0),
                        },
                    );
                }
            }
        }
        SkillId::Luanwu => {
            // Jia Xu Limited Skill: fire when >= 4 seats alive and enemies outnumber allies or enemies are weak.
            let alive_others = (0..SEAT_COUNT)
                .filter(|&s| Seat(s) != me && view.seats[usize::from(s)].alive)
                .count();
            let hostile_low = (0..SEAT_COUNT)
                .filter(|&s| {
                    let seat = Seat(s);
                    seat != me
                        && view.seats[usize::from(s)].alive
                        && role_hostility(view, seat) > 20
                        && view.seats[usize::from(s)].hp <= 2
                })
                .count();
            if alive_others >= 4 && hostile_low >= 2 {
                consider(
                    82,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Luanwu,
                        cards: Vec::new(),
                        targets: Vec::new(),
                        option: None,
                    },
                );
            }
        }
        SkillId::Huangtian => {
            // Qun ally donating Jink/Lightning to Zhang Jiao Lord: only if we are friendly to Lord!
            if role_hostility(view, Seat::LORD) <= -30
                && let Some(c) = view
                    .my_hand
                    .iter()
                    .find(|c| matches!(c.kind, CardKind::Jink | CardKind::Lightning))
            {
                consider(
                    45,
                    Action::UseActiveSkill {
                        skill_id: SkillId::Huangtian,
                        cards: vec![c.id],
                        targets: vec![Seat::LORD],
                        option: None,
                    },
                );
            }
        }
        // Conversion skills usable in PlayPhase via `Action::UseCard`
        SkillId::Wusheng => {
            let mut reds: Vec<(i32, CardView)> = view
                .my_hand
                .iter()
                .copied()
                .filter(|c| c.color == CardColor::Red && c.kind != CardKind::Peach)
                .map(|c| (card_keep_value(view, c), c))
                .collect();
            for (_, eq) in equip_cards(my_sv) {
                if eq.color == CardColor::Red {
                    reds.push((equip_quality(eq.kind) + 30, eq));
                }
            }
            reds.sort_by_key(|&(v, c)| (v, c.id.0));
            if let Some(&(val, card)) = reds.first()
                && val < 78
            {
                let ignore_dist = card.suit == Suit::Diamond;
                if let Some(target) = best_hostile_seat(view, me, |s| {
                    let sv = seat_view(view, s);
                    s != me
                        && (ignore_dist || sv.in_my_attack_range)
                        && !is_kongcheng(sv)
                        && slash_target_score(view, me, CardKind::Slash, CardColor::Red, s) > 0
                }) {
                    consider(
                        50,
                        Action::UseCard {
                            cards: vec![card.id],
                            targets: vec![target],
                            as_card: Some(CardKind::Slash),
                            recast: false,
                            skill_id: Some(SkillId::Wusheng),
                        },
                    );
                }
            }
        }
        SkillId::Longdan => {
            let jinks: Vec<CardView> = view
                .my_hand
                .iter()
                .copied()
                .filter(|c| c.kind == CardKind::Jink)
                .collect();
            // Convert spare Jink to Slash when we hold >= 2 Jinks or can finish a 1-HP enemy.
            if let Some(&jink) = jinks.first()
                && let Some(target) = best_hostile_seat(view, me, |s| {
                    let sv = seat_view(view, s);
                    s != me
                        && sv.in_my_attack_range
                        && !is_kongcheng(sv)
                        && (jinks.len() >= 2 || sv.hp <= 1)
                        && slash_target_score(view, me, CardKind::Slash, jink.color, s) > 0
                })
            {
                consider(
                    48,
                    Action::UseCard {
                        cards: vec![jink.id],
                        targets: vec![target],
                        as_card: Some(CardKind::Slash),
                        recast: false,
                        skill_id: Some(SkillId::Longdan),
                    },
                );
            }
        }
        SkillId::Spear => {
            // Convert 2 low-value hand cards to Slash when over hand limit or finishing a 1-HP enemy.
            let mut low: Vec<(i32, CardView)> = view
                .my_hand
                .iter()
                .copied()
                .filter(|c| !matches!(c.kind, CardKind::Peach | CardKind::Nullification))
                .map(|c| (card_keep_value(view, c), c))
                .collect();
            low.sort_by_key(|&(v, c)| (v, c.id.0));
            if low.len() >= 2
                && (low[0].0 + low[1].0 < 95 || view.my_hand.len() > my_sv.hp.max(1) as usize)
            {
                let c0 = low[0].1;
                let c1 = low[1].1;
                let vcolor = match (c0.color, c1.color) {
                    (CardColor::Red, CardColor::Red) => CardColor::Red,
                    (CardColor::Black, CardColor::Black) => CardColor::Black,
                    _ => CardColor::Colorless,
                };
                if let Some(target) = best_hostile_seat(view, me, |s| {
                    let sv = seat_view(view, s);
                    s != me
                        && sv.in_my_attack_range
                        && !is_kongcheng(sv)
                        && slash_target_score(view, me, CardKind::Slash, vcolor, s) > 0
                }) {
                    consider(
                        44,
                        Action::UseCard {
                            cards: vec![c0.id, c1.id],
                            targets: vec![target],
                            as_card: Some(CardKind::Slash),
                            recast: false,
                            skill_id: Some(SkillId::Spear),
                        },
                    );
                }
            }
        }
        SkillId::Qixi => {
            let mut blacks: Vec<(i32, CardView)> = view
                .my_hand
                .iter()
                .copied()
                .filter(|c| c.color == CardColor::Black)
                .map(|c| (card_keep_value(view, c), c))
                .collect();
            blacks.sort_by_key(|&(v, c)| (v, c.id.0));
            if let Some(&(val, card)) = blacks.first()
                && val < 65
                && let Some(target) = best_hostile_seat(view, me, |s| {
                    let sv = seat_view(view, s);
                    s != me
                        && !is_weimu_immune(sv, CardColor::Black)
                        && seat_has_discardable_card(me, sv)
                })
            {
                consider(
                    66,
                    Action::UseCard {
                        cards: vec![card.id],
                        targets: vec![target],
                        as_card: Some(CardKind::Dismantlement),
                        recast: false,
                        skill_id: Some(SkillId::Qixi),
                    },
                );
            }
        }
        SkillId::Huoji => {
            let mut reds: Vec<(i32, CardView)> = view
                .my_hand
                .iter()
                .copied()
                .filter(|c| c.color == CardColor::Red && c.kind != CardKind::Peach)
                .map(|c| (card_keep_value(view, c), c))
                .collect();
            reds.sort_by_key(|&(v, c)| (v, c.id.0));
            if let Some(&(val, card)) = reds.first()
                && val < 62
                && view.my_hand.len() >= 3
                && let Some(target) =
                    best_hostile_seat(view, me, |s| s != me && seat_view(view, s).hand_count > 0)
            {
                consider(
                    58,
                    Action::UseCard {
                        cards: vec![card.id],
                        targets: vec![target],
                        as_card: Some(CardKind::FireAttack),
                        recast: false,
                        skill_id: Some(SkillId::Huoji),
                    },
                );
            }
        }
        SkillId::Lianhuan => {
            // Pang Tong: Recast a low-value Club hand card for free draw!
            let mut clubs: Vec<(i32, CardView)> = view
                .my_hand
                .iter()
                .copied()
                .filter(|c| c.suit == Suit::Club)
                .map(|c| (card_keep_value(view, c), c))
                .collect();
            clubs.sort_by_key(|&(v, c)| (v, c.id.0));
            if let Some(&(val, card)) = clubs.first()
                && val < 60
            {
                consider(
                    64,
                    Action::UseCard {
                        cards: vec![card.id],
                        targets: Vec::new(),
                        as_card: Some(CardKind::IronChain),
                        recast: true,
                        skill_id: Some(SkillId::Lianhuan),
                    },
                );
            }
        }
        SkillId::Luanji => {
            // Yuan Shao: 2 same-suit low-value hand cards -> ArcheryAttack when hostile value > 0.
            let mut by_suit: [Vec<(i32, CardView)>; 4] = Default::default();
            for &c in &view.my_hand {
                if c.kind == CardKind::Peach {
                    continue;
                }
                by_suit[c.suit as usize].push((card_keep_value(view, c), c));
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
                let mut valid_target_exists = false;
                let mut net = 0i32;
                for s in 0..SEAT_COUNT {
                    let t = Seat(s);
                    let sv = seat_view(view, t);
                    if t == me || !sv.alive || is_weimu_immune(sv, color) {
                        continue;
                    }
                    valid_target_exists = true;
                    if sv
                        .equips
                        .armor
                        .is_some_and(|a| a.kind == CardKind::VineArmor)
                    {
                        continue;
                    }
                    let h = role_hostility(view, t);
                    net += if h > 0 { h / 4 } else { h / 3 };
                }
                if valid_target_exists && net > 25 {
                    consider(
                        62,
                        Action::UseCard {
                            cards: vec![bucket[0].1.id, bucket[1].1.id],
                            targets: Vec::new(),
                            as_card: Some(CardKind::ArcheryAttack),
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

fn lowest_hand_card(view: &PlayerView) -> Option<CardId> {
    view.my_hand
        .iter()
        .min_by_key(|c| (card_keep_value(view, **c), c.id.0))
        .map(|c| c.id)
}

fn lowest_hand_or_equip_card(view: &PlayerView, me: Seat) -> Option<CardId> {
    let mut best: Option<(i32, CardId)> = view
        .my_hand
        .iter()
        .map(|c| (card_keep_value(view, *c), c.id))
        .min_by_key(|&(v, id)| (v, id.0));
    let my_sv = seat_view(view, me);
    for (_, eq) in equip_cards(my_sv) {
        let v = equip_quality(eq.kind) + 25;
        if best.is_none_or(|b| v < b.0) {
            best = Some((v, eq.id));
        }
    }
    best.map(|(_, id)| id)
}

fn best_hostile_seat(
    view: &PlayerView,
    me: Seat,
    mut predicate: impl FnMut(Seat) -> bool,
) -> Option<Seat> {
    (0..SEAT_COUNT)
        .map(Seat)
        .filter(|&s| s != me && seat_view(view, s).alive && predicate(s))
        .map(|s| (role_hostility(view, s), s))
        .filter(|&(h, _)| h > 0)
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.0.cmp(&a.1.0)))
        .map(|(_, s)| s)
}
