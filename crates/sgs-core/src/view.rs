use crate::engine::judge::eligible_retrial_cards;
use crate::engine::tricks_multi::remaining_amazing_grace_cards;
use crate::engine::{compute_playable_cards, compute_usable_skills};
use crate::protocol::{
    ActiveDecisionView, CardView, ChooseOptionReason, DyingContext, EquipSlotsView, GodView,
    JudgeCardView, NullifyContext, PlayerView, ProcessingCardView, Prompt, PromptKind,
    PromptOption, RespondKind, SeatGodView, SeatPublicView, SelectCardsReason, SkillSource,
    SpecialPileView, TriggerSkillOption, ViewerScope,
};
use crate::queries::{distance, in_attack_range};
use crate::skills::{SkillBucket, skill_meta};
use crate::state::{GameState, PendingDecisionKind};
use crate::types::{
    CardId, CardKind, EquipSlot, HiddenHandSlot, MatchStatus, SEAT_COUNT, Seat, SpecialPileKind,
};

/// Deterministically shuffle `target`'s hidden hand cards using `state.rng`,
/// persist the slot -> `CardId` mapping on `state.pending_blind_map`, and return
/// opaque `HiddenHandSlot(0..len)` indices.
pub fn build_blind_hand_slots(state: &mut GameState, target: Seat) -> Vec<HiddenHandSlot> {
    state.pending_blind_map.clear();
    let hand = state.zones.hand(target);
    let mut shuffled = [CardId(0); crate::CARD_COUNT];
    let len = hand.len();
    shuffled[..len].copy_from_slice(hand);
    state.rng.shuffle(&mut shuffled[..len]);
    for &card_id in &shuffled[..len] {
        state.pending_blind_map.push(card_id);
    }
    (0..len).map(|i| HiddenHandSlot(i as u8)).collect()
}

/// Safely resolve an opaque `HiddenHandSlot` submitted in `Action::PickZoneCard`
/// back into the real physical `CardId` from `state.pending_blind_map`.
pub fn resolve_blind_hand_slot(state: &GameState, slot: HiddenHandSlot) -> Option<CardId> {
    state.pending_blind_map.get(usize::from(slot.0)).copied()
}

/// Reconstruct the current active `Prompt` DTO from `GameState`'s compact `PendingDecision`.
pub fn current_prompt(state: &GameState) -> Option<Prompt> {
    let pending = &state.pending;
    let kind = match pending.kind {
        PendingDecisionKind::None => return None,
        PendingDecisionKind::DraftLord { candidates } => PromptKind::DraftLord {
            candidates: candidates.to_vec(),
        },
        PendingDecisionKind::DraftOther {
            candidates,
            lord_general,
        } => PromptKind::DraftOther {
            candidates: candidates.to_vec(),
            lord_general,
        },
        PendingDecisionKind::PlayPhase => PromptKind::PlayPhase {
            playable_cards: compute_playable_cards(state, pending.seat),
            usable_skills: compute_usable_skills(state, pending.seat),
        },
        PendingDecisionKind::DiscardPhase { required_count } => {
            let exempt = state.players[pending.seat.index()].exempt_from_hand_limit;
            let selectable_cards: Vec<CardId> = state
                .zones
                .hand(pending.seat)
                .iter()
                .copied()
                .filter(|&c| !exempt.contains(c))
                .collect();
            let is_combinatorial = selectable_cards.len() > usize::from(required_count)
                && required_count > 1
                && selectable_cards.len() >= 5;
            PromptKind::SelectCards {
                min_count: required_count,
                max_count: required_count,
                allow_pass: false,
                selectable_cards,
                reason: SelectCardsReason::DiscardPhase,
                is_combinatorial,
            }
        }
        PendingDecisionKind::ChooseTriggerSkill {
            timing,
            bucket: _,
            options,
        } => {
            let prompt_options = options
                .iter()
                .map(|&skill_id| {
                    let meta = skill_meta(skill_id);
                    let source = match meta.bucket {
                        SkillBucket::Equipment => SkillSource::Equipment,
                        SkillBucket::General | SkillBucket::Rule => SkillSource::General,
                    };
                    TriggerSkillOption {
                        skill_id,
                        source,
                        equip_slot: crate::engine::equip::skill_equip_slot(skill_id),
                    }
                })
                .collect();
            PromptKind::ChooseTriggerSkill {
                timing,
                options: prompt_options,
            }
        }
        PendingDecisionKind::ChooseZoneCard {
            target,
            allow_hand,
            allow_equip,
            allow_judge,
            equip_slot_mask,
            reason,
        } => {
            let hand_slots = if allow_hand {
                (0..state.pending_blind_map.len())
                    .map(|i| HiddenHandSlot(i as u8))
                    .collect()
            } else {
                Vec::new()
            };
            let equips = if allow_equip {
                EquipSlot::ALL
                    .iter()
                    .filter(|slot| (equip_slot_mask & (1 << slot.index())) != 0)
                    .filter_map(|&slot| state.zones.equip(target, slot).map(CardView::from_card_id))
                    .collect()
            } else {
                Vec::new()
            };
            let judge_zone = if allow_judge {
                state
                    .zones
                    .judge_zone(target)
                    .iter()
                    .map(|jc| JudgeCardView {
                        card: CardView::from_card_id(jc.card_id),
                        virtual_as: jc.virtual_as,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            PromptKind::ChooseZoneCard {
                target,
                hand_slots,
                equips,
                judge_zone,
                allow_hand,
                allow_equip,
                allow_judge,
                reason,
            }
        }
        PendingDecisionKind::ChooseOption { option_count } => {
            let options = (0..option_count)
                .map(|i| PromptOption {
                    index: i,
                    key: format!("option_{i}"),
                })
                .collect();
            PromptKind::ChooseOption {
                reason: ChooseOptionReason::GenericChoice,
                options,
            }
        }
        PendingDecisionKind::RespondSlashJink { slash_user, target } => PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            required_cards: vec![CardKind::Jink],
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: None,
            dying_ctx: None,
            source_seat: Some(slash_user),
            target_seat: Some(target),
        },
        PendingDecisionKind::RespondDying {
            dying_seat,
            allow_alcohol,
            damage_source,
        } => {
            let peaches_needed = (1 - state.players[dying_seat.index()].hp).max(0) as u8;
            let required_cards = if allow_alcohol {
                vec![CardKind::Peach, CardKind::Alcohol]
            } else {
                vec![CardKind::Peach]
            };
            PromptKind::RespondCard {
                respond_kind: RespondKind::Use,
                required_cards,
                min_count: 1,
                max_count: 1,
                allow_pass: true,
                nullify_ctx: None,
                dying_ctx: Some(DyingContext {
                    dying_seat,
                    peaches_needed,
                    allow_alcohol,
                }),
                source_seat: damage_source,
                target_seat: Some(dying_seat),
            }
        }
        PendingDecisionKind::RespondNullify {
            trick_kind,
            source_seat,
            target_seat,
            depth,
            currently_effective,
        } => PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            required_cards: vec![CardKind::Nullification],
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: Some(NullifyContext {
                trick_kind,
                target_seat,
                depth,
                currently_effective,
            }),
            dying_ctx: None,
            source_seat,
            target_seat,
        },
        PendingDecisionKind::SelectRetrialCard { black_only } => PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            selectable_cards: eligible_retrial_cards(state, pending.seat, black_only),
            reason: SelectCardsReason::SkillDiscard,
            is_combinatorial: false,
        },
        PendingDecisionKind::RespondMultiTrick {
            trick_kind,
            user,
            target,
        } => {
            let required_cards = match trick_kind {
                CardKind::SavageAssault => {
                    vec![CardKind::Slash, CardKind::FireSlash, CardKind::ThunderSlash]
                }
                CardKind::ArcheryAttack => vec![CardKind::Jink],
                _ => Vec::new(),
            };
            PromptKind::RespondCard {
                respond_kind: RespondKind::Respond,
                required_cards,
                min_count: 1,
                max_count: 1,
                allow_pass: true,
                nullify_ctx: None,
                dying_ctx: None,
                source_seat: Some(user),
                target_seat: Some(target),
            }
        }
        PendingDecisionKind::SelectAmazingGraceCard => PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            selectable_cards: remaining_amazing_grace_cards(state),
            reason: SelectCardsReason::AmazingGrace,
            is_combinatorial: false,
        },
        PendingDecisionKind::RespondDuelSlash { opponent } => PromptKind::RespondCard {
            respond_kind: RespondKind::Respond,
            required_cards: vec![CardKind::Slash, CardKind::FireSlash, CardKind::ThunderSlash],
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: None,
            dying_ctx: None,
            source_seat: Some(opponent),
            target_seat: Some(pending.seat),
        },
        PendingDecisionKind::RespondCollateralSlash {
            trick_user,
            victim_seat,
        } => PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            required_cards: vec![CardKind::Slash, CardKind::FireSlash, CardKind::ThunderSlash],
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: None,
            dying_ctx: None,
            source_seat: Some(trick_user),
            target_seat: Some(victim_seat),
        },
        PendingDecisionKind::RespondSlash {
            respond_kind,
            source_seat,
            target_seat,
        } => PromptKind::RespondCard {
            respond_kind,
            required_cards: vec![CardKind::Slash, CardKind::FireSlash, CardKind::ThunderSlash],
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: None,
            dying_ctx: None,
            source_seat,
            target_seat,
        },
        PendingDecisionKind::DoubleSwordsChoice => PromptKind::ChooseOption {
            reason: ChooseOptionReason::DoubleSwordsChoice,
            options: vec![
                PromptOption {
                    index: 0,
                    key: "discard_hand_card".to_owned(),
                },
                PromptOption {
                    index: 1,
                    key: "attacker_draw_card".to_owned(),
                },
            ],
        },
        PendingDecisionKind::DoubleSwordsDiscard => PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            selectable_cards: state.zones.hand(pending.seat).to_vec(),
            reason: SelectCardsReason::DoubleSwordsDiscard,
            is_combinatorial: false,
        },
        PendingDecisionKind::BladeSlash { target } => PromptKind::RespondCard {
            respond_kind: RespondKind::Use,
            required_cards: vec![CardKind::Slash, CardKind::FireSlash, CardKind::ThunderSlash],
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: None,
            dying_ctx: None,
            source_seat: Some(pending.seat),
            target_seat: Some(target),
        },
        PendingDecisionKind::AxeDiscard => {
            let selectable_cards = crate::engine::equip::axe_eligible_cards(state, pending.seat);
            let is_combinatorial = selectable_cards.len() >= 6;
            PromptKind::SelectCards {
                min_count: 2,
                max_count: 2,
                allow_pass: true,
                selectable_cards,
                reason: SelectCardsReason::AxeForceHit,
                is_combinatorial,
            }
        }
        PendingDecisionKind::FireAttackShow { .. } => PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            selectable_cards: state.zones.hand(pending.seat).to_vec(),
            reason: SelectCardsReason::FireAttackShow,
            is_combinatorial: false,
        },
        PendingDecisionKind::FireAttackDiscard { required_suit, .. } => {
            let selectable_cards: Vec<CardId> = state
                .zones
                .hand(pending.seat)
                .iter()
                .copied()
                .filter(|&c| crate::deck::card_def(c).suit == required_suit)
                .collect();
            PromptKind::SelectCards {
                min_count: 1,
                max_count: 1,
                allow_pass: true,
                selectable_cards,
                reason: SelectCardsReason::FireAttackDiscard,
                is_combinatorial: false,
            }
        }
        PendingDecisionKind::SelectPindianCard { .. } => PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            selectable_cards: state.zones.hand(pending.seat).to_vec(),
            reason: SelectCardsReason::Pindian,
            is_combinatorial: false,
        },
    };

    Some(Prompt {
        id: pending.prompt_id,
        seat: pending.seat,
        kind,
    })
}

fn project_equips(state: &GameState, seat: Seat) -> EquipSlotsView {
    EquipSlotsView {
        weapon: state
            .zones
            .equip(seat, EquipSlot::Weapon)
            .map(CardView::from_card_id),
        armor: state
            .zones
            .equip(seat, EquipSlot::Armor)
            .map(CardView::from_card_id),
        offensive_horse: state
            .zones
            .equip(seat, EquipSlot::OffensiveHorse)
            .map(CardView::from_card_id),
        defensive_horse: state
            .zones
            .equip(seat, EquipSlot::DefensiveHorse)
            .map(CardView::from_card_id),
    }
}

fn project_judge_zone(state: &GameState, seat: Seat) -> Vec<JudgeCardView> {
    state
        .zones
        .judge_zone(seat)
        .iter()
        .map(|jc| JudgeCardView {
            card: CardView::from_card_id(jc.card_id),
            virtual_as: jc.virtual_as,
        })
        .collect()
}

fn project_special_piles(
    state: &GameState,
    seat: Seat,
    can_see_private_of_seat: bool,
) -> Vec<SpecialPileView> {
    let mut out = Vec::new();
    for kind in [SpecialPileKind::Qianxun, SpecialPileKind::PublicPile] {
        let count = state.zones.special_pile_count(seat, kind);
        if count == 0 {
            continue;
        }
        let visible_cards = if kind.is_public() || can_see_private_of_seat {
            Some(
                state
                    .zones
                    .special_pile_iter(seat, kind)
                    .map(CardView::from_card_id)
                    .collect(),
            )
        } else {
            None
        };
        out.push(SpecialPileView {
            kind,
            count: count as u16,
            visible_cards,
        });
    }
    out
}

/// Strictly isolated per-seat projection (ADR-0002).
pub fn project_view(state: &GameState, viewer: ViewerScope) -> PlayerView {
    let viewer_seat = match viewer {
        ViewerScope::Seat(s) => Some(s),
        ViewerScope::PublicObserver => None,
    };
    let viewer_is_alive = viewer_seat.is_some_and(|s| state.players[s.index()].alive);
    let is_finished = state.status == MatchStatus::Finished;

    let active_prompt = current_prompt(state);
    let active_decision = active_prompt.as_ref().map(|p| ActiveDecisionView {
        seat: p.seat,
        prompt_id: p.id,
        prompt_label: p.label().to_owned(),
    });

    let seats = core::array::from_fn(|idx| {
        let target = Seat(idx as u8);
        let p = &state.players[idx];
        let is_self = viewer_seat == Some(target);
        let role_visible =
            is_finished || p.role_revealed || target == Seat::LORD || !p.alive || is_self;
        let general_visible = is_finished || p.general_revealed || (is_self && p.general_picked);
        let can_see_private_piles = is_finished || (is_self && p.alive);

        let (distance_from_me, in_my_attack_range) = match viewer_seat {
            Some(vs) if viewer_is_alive && p.alive && vs != target => (
                distance(state, vs, target),
                in_attack_range(state, vs, target),
            ),
            _ => (None, false),
        };

        SeatPublicView {
            seat: target,
            general: general_visible.then_some(p.general),
            kingdom: general_visible.then_some(p.kingdom),
            gender: general_visible.then_some(p.gender),
            hp: if general_visible { p.hp } else { 0 },
            max_hp: if general_visible { p.max_hp } else { 0 },
            alive: p.alive,
            hand_count: state.zones.hand(target).len() as u16,
            equips: project_equips(state, target),
            judge_zone: project_judge_zone(state, target),
            special_piles: project_special_piles(state, target, can_see_private_piles),
            chained: p.chained,
            turned_over: p.turned_over,
            drunk: p.drunk,
            skills_sealed: p.skills_sealed_until_turn_end,
            role: role_visible.then_some(p.role),
            distance_from_me,
            in_my_attack_range,
        }
    });

    let my_role = viewer_seat.map(|s| state.players[s.index()].role);
    let my_hand = match viewer_seat {
        Some(s) if state.players[s.index()].alive => state
            .zones
            .hand(s)
            .iter()
            .copied()
            .map(CardView::from_card_id)
            .collect(),
        _ => Vec::new(),
    };
    let my_prompt = match (viewer_seat, active_prompt) {
        (Some(vs), Some(prompt)) if prompt.seat == vs && state.players[vs.index()].alive => {
            Some(prompt)
        }
        _ => None,
    };

    let discard_len = state.zones.discard_pile.len();
    let top_start = discard_len.saturating_sub(3);
    let discard_pile_top = state.zones.discard_pile.as_slice()[top_start..]
        .iter()
        .copied()
        .map(CardView::from_card_id)
        .collect();

    let processing_zone = state
        .zones
        .processing_zone
        .iter()
        .copied()
        .map(|id| ProcessingCardView {
            card: CardView::from_card_id(id),
            virtual_as: state.zones.processing_virtual_as(id),
        })
        .collect();

    PlayerView {
        match_id: state.match_id,
        frame_seq: state.frame_seq,
        turn_count: state.turn_count,
        round: state.round,
        status: state.status,
        result: state.result,
        active_turn_seat: state.active_turn_seat,
        active_phase: state.active_phase,
        draw_pile_count: state.zones.draw_pile.len() as u16,
        discard_pile_count: discard_len as u16,
        discard_pile_top,
        processing_zone,
        active_decision,
        seats,
        viewer_seat,
        my_role,
        my_hand,
        my_prompt,
    }
}

/// Unredacted full-state projection for post-game replay inspection only.
pub fn project_god_view(state: &GameState) -> GodView {
    let active_decision = current_prompt(state).map(|p| ActiveDecisionView {
        seat: p.seat,
        prompt_id: p.id,
        prompt_label: p.label().to_owned(),
    });

    let seats = core::array::from_fn(|idx| {
        let target = Seat(idx as u8);
        let p = &state.players[idx];
        SeatGodView {
            seat: target,
            role: p.role,
            general: p.general,
            kingdom: p.kingdom,
            gender: p.gender,
            hp: p.hp,
            max_hp: p.max_hp,
            alive: p.alive,
            hand: state
                .zones
                .hand(target)
                .iter()
                .copied()
                .map(CardView::from_card_id)
                .collect(),
            equips: project_equips(state, target),
            judge_zone: project_judge_zone(state, target),
            special_piles: project_special_piles(state, target, true),
            chained: p.chained,
            turned_over: p.turned_over,
            drunk: p.drunk,
            skills_sealed: p.skills_sealed_until_turn_end,
        }
    });

    GodView {
        match_id: state.match_id,
        frame_seq: state.frame_seq,
        state_hash: state.state_hash(),
        turn_count: state.turn_count,
        round: state.round,
        status: state.status,
        result: state.result,
        active_turn_seat: state.active_turn_seat,
        active_phase: state.active_phase,
        draw_pile: state
            .zones
            .draw_pile
            .iter()
            .copied()
            .map(CardView::from_card_id)
            .collect(),
        discard_pile: state
            .zones
            .discard_pile
            .iter()
            .copied()
            .map(CardView::from_card_id)
            .collect(),
        processing_zone: state
            .zones
            .processing_zone
            .iter()
            .copied()
            .map(|id| ProcessingCardView {
                card: CardView::from_card_id(id),
                virtual_as: state.zones.processing_virtual_as(id),
            })
            .collect(),
        active_decision,
        seats,
    }
}

/// Information-leakage violation reported by `verify_zero_leakage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeakError {
    HiddenRoleLeaked {
        viewer: ViewerScope,
        target: Seat,
    },
    HiddenGeneralLeaked {
        viewer: ViewerScope,
        target: Seat,
    },
    HiddenHandCardLeaked {
        viewer: ViewerScope,
        card_id: CardId,
    },
    HiddenSpecialPileLeaked {
        viewer: ViewerScope,
        target: Seat,
    },
    DeadViewerReceivedPrivateData {
        viewer: Seat,
    },
    WrongPromptRecipient {
        viewer: ViewerScope,
        prompt_seat: Seat,
    },
}

/// Exhaustively verifies zero information leakage across all 8 seats + `PublicObserver`.
pub fn verify_zero_leakage(state: &GameState) -> Result<(), LeakError> {
    let is_finished = state.status == MatchStatus::Finished;

    let mut scopes = Vec::with_capacity(usize::from(SEAT_COUNT) + 1);
    for s in 0..SEAT_COUNT {
        scopes.push(ViewerScope::Seat(Seat(s)));
    }
    scopes.push(ViewerScope::PublicObserver);

    for scope in scopes {
        let view = project_view(state, scope);
        let viewer_seat = match scope {
            ViewerScope::Seat(s) => Some(s),
            ViewerScope::PublicObserver => None,
        };

        // 1. Dead viewer before Finished must not receive hand or prompt
        if let Some(vs) = viewer_seat
            && !is_finished
            && !state.players[vs.index()].alive
            && (!view.my_hand.is_empty() || view.my_prompt.is_some())
        {
            return Err(LeakError::DeadViewerReceivedPrivateData { viewer: vs });
        }

        // 2. Prompt must only be delivered to its target seat
        if let Some(prompt) = &view.my_prompt
            && viewer_seat != Some(prompt.seat)
        {
            return Err(LeakError::WrongPromptRecipient {
                viewer: scope,
                prompt_seat: prompt.seat,
            });
        }

        // 3. No hidden roles leaked
        for s in 0..SEAT_COUNT {
            let target = Seat(s);
            let p = &state.players[target.index()];
            let may_see_role = is_finished
                || p.role_revealed
                || target == Seat::LORD
                || !p.alive
                || viewer_seat == Some(target);
            if !may_see_role && view.seats[target.index()].role.is_some() {
                return Err(LeakError::HiddenRoleLeaked {
                    viewer: scope,
                    target,
                });
            }

            let may_see_general = is_finished
                || p.general_revealed
                || (viewer_seat == Some(target) && p.general_picked);
            let sv = &view.seats[target.index()];
            if !may_see_general
                && (sv.general.is_some()
                    || sv.kingdom.is_some()
                    || sv.gender.is_some()
                    || sv.hp != 0
                    || sv.max_hp != 0)
            {
                return Err(LeakError::HiddenGeneralLeaked {
                    viewer: scope,
                    target,
                });
            }

            // 4. Hidden special piles never expose cards to non-owners
            let may_see_private_pile = is_finished || (viewer_seat == Some(target) && p.alive);
            for pile in &view.seats[target.index()].special_piles {
                if !pile.kind.is_public() && !may_see_private_pile && pile.visible_cards.is_some() {
                    return Err(LeakError::HiddenSpecialPileLeaked {
                        viewer: scope,
                        target,
                    });
                }
            }
        }

        // 5. Collect every CardId present in `my_hand` and verify none belongs to another seat's Hand or DrawPile
        for cv in &view.my_hand {
            let zone = state.zones.zone_of(cv.id);
            if Some(zone) != viewer_seat.map(crate::Zone::Hand) {
                return Err(LeakError::HiddenHandCardLeaked {
                    viewer: scope,
                    card_id: cv.id,
                });
            }
        }

        // 6. Verify ChooseZoneCard prompt never leaks target's hand CardIds in equips/judge_zone
        if let Some(Prompt {
            kind:
                PromptKind::ChooseZoneCard {
                    target,
                    equips,
                    judge_zone,
                    ..
                },
            ..
        }) = &view.my_prompt
        {
            let target_hand = state.zones.hand(*target);
            for c in equips {
                if target_hand.contains(&c.id) {
                    return Err(LeakError::HiddenHandCardLeaked {
                        viewer: scope,
                        card_id: c.id,
                    });
                }
            }
            for jc in judge_zone {
                if target_hand.contains(&jc.card.id) {
                    return Err(LeakError::HiddenHandCardLeaked {
                        viewer: scope,
                        card_id: jc.card.id,
                    });
                }
            }
        }
    }

    Ok(())
}
