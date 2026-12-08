use crate::events::{GameEvent, ViewEvent};
use crate::protocol::{
    ActiveDecisionView, CardView, EquipSlotsView, GodView, JudgeCardView, PlayerView,
    ProcessingCardView, Prompt, PromptKind, SeatGodView, SeatPublicView, SpecialPileView,
    ViewerScope,
};
use crate::queries::{distance, in_attack_range};
use crate::state::GameState;
use crate::types::{
    CardId, EquipSlot, HiddenHandSlot, MatchStatus, MoveReason, SEAT_COUNT, Seat, SpecialPileKind,
    Zone,
};
use crate::visibility;

/// Deterministically shuffle `target`'s hidden hand cards using `state.rng`,
/// persist the slot -> `CardId` mapping on `state.pending_blind_map`, and return
/// Deterministically populate `state.pending_blind_map` for `target`'s hand without allocating.
pub(crate) fn populate_blind_hand_map(state: &mut GameState, target: Seat) -> usize {
    let zones = &state.zones;
    let map = &mut state.pending_blind_map;
    state
        .rng
        .with_rng(|rng| visibility::shuffle_blind_hand_slots(zones, target, rng, map))
}

/// Deterministically shuffle `target`'s hidden hand into `state.pending_blind_map` and return
/// opaque `HiddenHandSlot(0..len)` indices.
pub fn build_blind_hand_slots(state: &mut GameState, target: Seat) -> Vec<HiddenHandSlot> {
    let len = populate_blind_hand_map(state, target);
    (0..len).map(|i| HiddenHandSlot(i as u8)).collect()
}

/// Safely resolve an opaque `HiddenHandSlot` submitted in `Action::PickZoneCard`
/// back into the real physical `CardId` from `state.pending_blind_map`.
pub fn resolve_blind_hand_slot(state: &GameState, slot: HiddenHandSlot) -> Option<CardId> {
    state.pending_blind_map.get(usize::from(slot.0)).copied()
}

/// Reconstruct the current active `Prompt` DTO from the top continuation `Frame` on `state.stack`.
pub fn current_prompt(state: &GameState) -> Option<Prompt> {
    crate::engine::decision::inspect(state).map(|active| active.materialize_prompt(state))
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
    for kind in SpecialPileKind::ALL {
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
    let viewer_seat = visibility::viewer_seat(viewer);
    let viewer_is_alive = viewer_seat.is_some_and(|s| state.players[s.index()].alive);

    let inspected = crate::engine::decision::inspect(state);
    let active_decision = inspected.map(|active| ActiveDecisionView {
        seat: active.seat,
        prompt_id: active.prompt_id,
        prompt_label: active.prompt_label.to_owned(),
    });

    let seats = core::array::from_fn(|idx| {
        let target = Seat(idx as u8);
        let p = &state.players[idx];
        let role_visible = visibility::can_see_role(state, viewer, target);
        let general_visible = visibility::can_see_general(state, viewer, target);
        let can_see_private_piles = visibility::can_see_private_piles(state, viewer, target);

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
            hand_cards_banned: p.hand_cards_banned_until_turn_end,
            max_hand_size: if general_visible {
                crate::queries::max_hand_size(state, target) as u16
            } else {
                0
            },
            role: role_visible.then_some(p.role),
            distance_from_me,
            in_my_attack_range,
        }
    });

    let my_role = viewer_seat.map(|s| state.players[s.index()].role);
    let my_hand = match viewer_seat {
        Some(s) if visibility::can_see_hand(state, viewer, s) => state
            .zones
            .hand(s)
            .iter()
            .copied()
            .map(CardView::from_card_id)
            .collect(),
        _ => Vec::new(),
    };
    let my_prompt = match (viewer_seat, inspected) {
        (Some(vs), Some(active)) if active.seat == vs && state.players[vs.index()].alive => {
            Some(active.materialize_prompt(state))
        }
        _ => None,
    };

    if let (Some(ad), Some(p)) = (&active_decision, &my_prompt) {
        debug_assert_eq!(
            ad.prompt_label,
            p.label(),
            "Decision::label() must stay in lockstep with Prompt::label()"
        );
    }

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
    let active_decision =
        crate::engine::decision::inspect(state).map(|active| ActiveDecisionView {
            seat: active.seat,
            prompt_id: active.prompt_id,
            prompt_label: active.prompt_label.to_owned(),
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
            hand_cards_banned: p.hand_cards_banned_until_turn_end,
            max_hand_size: if p.max_hp == 0 {
                0
            } else {
                crate::queries::max_hand_size(state, target) as u16
            },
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

/// Convert a single `GameEvent` into a viewer-scoped `ViewEvent`, redacting `CardId`s
/// whenever neither source nor destination `Zone` is visible to `viewer` (ADR-0002).
pub fn project_event(state: &GameState, viewer: ViewerScope, event: &GameEvent) -> ViewEvent {
    let reveal_move = |a: Zone, b: Zone| {
        visibility::can_see_zone(state, viewer, a) || visibility::can_see_zone(state, viewer, b)
    };
    project_event_with_policy(event, reveal_move)
}

/// Project a slice of `GameEvent`s into viewer-scoped `ViewEvent`s in order.
pub fn project_events(
    state: &GameState,
    viewer: ViewerScope,
    events: &[GameEvent],
) -> Vec<ViewEvent> {
    events
        .iter()
        .map(|ev| project_event(state, viewer, ev))
        .collect()
}

/// Unredacted `ViewEvent` projection for post-game `GodView` replay inspection only.
pub fn project_god_event(event: &GameEvent) -> ViewEvent {
    project_event_with_policy(event, |_, _| true)
}

/// Unredacted `ViewEvent` slice projection for post-game `GodView` replay inspection only.
pub fn project_god_events(events: &[GameEvent]) -> Vec<ViewEvent> {
    events.iter().map(project_god_event).collect()
}

fn project_event_with_policy(
    event: &GameEvent,
    mut reveal_move: impl FnMut(Zone, Zone) -> bool,
) -> ViewEvent {
    match event {
        GameEvent::GeneralsRevealed { generals, max_hps } => ViewEvent::GeneralsRevealed {
            generals: *generals,
            max_hps: *max_hps,
        },
        GameEvent::RoundStarted { round } => ViewEvent::RoundStarted { round: *round },
        GameEvent::TurnStarted { seat, turn_count } => ViewEvent::TurnStarted {
            seat: *seat,
            turn_count: *turn_count,
        },
        GameEvent::TurnSkippedByTurnedOver { seat } => {
            ViewEvent::TurnSkippedByTurnedOver { seat: *seat }
        }
        GameEvent::TurnEnded { seat } => ViewEvent::TurnEnded { seat: *seat },
        GameEvent::PhaseStarted { seat, phase } => ViewEvent::PhaseStarted {
            seat: *seat,
            phase: *phase,
        },
        GameEvent::PhaseSkipped { seat, phase } => ViewEvent::PhaseSkipped {
            seat: *seat,
            phase: *phase,
        },
        GameEvent::PhaseEnded { seat, phase } => ViewEvent::PhaseEnded {
            seat: *seat,
            phase: *phase,
        },
        GameEvent::CardsMoved {
            cards,
            from,
            to,
            reason,
        } => {
            let visible = reveal_move(*from, *to);
            ViewEvent::CardsMoved {
                card_count: cards.len() as u16,
                cards: visible.then(|| cards.clone()),
                from: *from,
                to: *to,
                reason: *reason,
            }
        }
        GameEvent::CardMoveSkipped {
            card_id,
            expected_from,
            actual_zone,
            reason,
        } => {
            let visible = reveal_move(*expected_from, *actual_zone);
            ViewEvent::CardMoveSkipped {
                card_id: visible.then_some(*card_id),
                expected_from: *expected_from,
                actual_zone: *actual_zone,
                reason: *reason,
            }
        }
        GameEvent::DeckReshuffled { card_count } => ViewEvent::DeckReshuffled {
            card_count: *card_count,
        },
        GameEvent::DrawSkippedEmptyDeck {
            seat,
            requested,
            actual,
        } => ViewEvent::DrawSkippedEmptyDeck {
            seat: *seat,
            requested: *requested,
            actual: *actual,
        },
        GameEvent::SkillTriggered {
            seat,
            skill_id,
            timing,
        } => ViewEvent::SkillTriggered {
            seat: *seat,
            skill_id: *skill_id,
            timing: *timing,
        },
        GameEvent::CardUsed {
            seat,
            kind,
            cards,
            targets,
        } => ViewEvent::CardUsed {
            seat: *seat,
            kind: *kind,
            cards: cards.clone(),
            targets: targets.clone(),
        },
        GameEvent::CardResponded { seat, kind, cards } => ViewEvent::CardResponded {
            seat: *seat,
            kind: *kind,
            cards: cards.clone(),
        },
        GameEvent::ResponsePassed {
            seat,
            reason,
            target_seat,
            trick_kind,
        } => ViewEvent::ResponsePassed {
            seat: *seat,
            reason: *reason,
            target_seat: *target_seat,
            trick_kind: *trick_kind,
        },
        GameEvent::CardRecast { seat, card_id } => ViewEvent::CardRecast {
            seat: *seat,
            card_id: *card_id,
        },
        GameEvent::CardShown {
            seat,
            card_id,
            suit,
            rank,
        } => ViewEvent::CardShown {
            seat: *seat,
            card_id: *card_id,
            suit: *suit,
            rank: *rank,
        },
        GameEvent::PindianResult {
            initiator,
            target,
            initiator_card,
            initiator_rank,
            target_card,
            target_rank,
            initiator_won,
        } => ViewEvent::PindianResult {
            initiator: *initiator,
            target: *target,
            initiator_card: *initiator_card,
            initiator_rank: *initiator_rank,
            target_card: *target_card,
            target_rank: *target_rank,
            initiator_won: *initiator_won,
        },
        GameEvent::NullifyResolved {
            trick_kind,
            target_seat,
            depth,
            was_nullified,
        } => ViewEvent::NullifyResolved {
            trick_kind: *trick_kind,
            target_seat: *target_seat,
            depth: *depth,
            was_nullified: *was_nullified,
        },
        GameEvent::JudgeStarted {
            seat,
            card_id,
            suit,
            rank,
        } => ViewEvent::JudgeStarted {
            seat: *seat,
            card_id: *card_id,
            suit: *suit,
            rank: *rank,
        },
        GameEvent::JudgeRetried {
            judge_seat,
            retrier,
            old_card,
            new_card,
            new_suit,
            new_rank,
        } => ViewEvent::JudgeRetried {
            judge_seat: *judge_seat,
            retrier: *retrier,
            old_card: *old_card,
            new_card: *new_card,
            new_suit: *new_suit,
            new_rank: *new_rank,
        },
        GameEvent::JudgeResolved {
            seat,
            card_id,
            suit,
            rank,
        } => ViewEvent::JudgeResolved {
            seat: *seat,
            card_id: *card_id,
            suit: *suit,
            rank: *rank,
        },
        GameEvent::DamageDealt {
            source,
            target,
            amount,
            element,
        } => ViewEvent::DamageDealt {
            source: *source,
            target: *target,
            amount: *amount,
            element: *element,
        },
        GameEvent::HpLost { seat, amount } => ViewEvent::HpLost {
            seat: *seat,
            amount: *amount,
        },
        GameEvent::HpRecovered { seat, amount } => ViewEvent::HpRecovered {
            seat: *seat,
            amount: *amount,
        },
        GameEvent::PlayerChainedChanged { seat, chained } => ViewEvent::PlayerChainedChanged {
            seat: *seat,
            chained: *chained,
        },
        GameEvent::PlayerTurnedOverChanged { seat, turned_over } => {
            ViewEvent::PlayerTurnedOverChanged {
                seat: *seat,
                turned_over: *turned_over,
            }
        }
        GameEvent::PlayerDied { seat, killer, role } => ViewEvent::PlayerDied {
            seat: *seat,
            killer: *killer,
            role: *role,
        },
        GameEvent::CascadeCleanupExecuted { frame_label } => ViewEvent::CascadeCleanupExecuted {
            frame_label: frame_label.clone(),
        },
        GameEvent::MatchFinished { result } => ViewEvent::MatchFinished { result: *result },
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
    HiddenEventCardLeaked {
        viewer: ViewerScope,
        card_id: CardId,
    },
}

/// Audit a single projected `ViewEvent` against `state` and `scope` to guarantee zero hidden
/// `CardId` leakage (covering all 8 seats, dead pre-finish seats, and `PublicObserver`).
fn audit_projected_event(
    state: &GameState,
    scope: ViewerScope,
    event: &ViewEvent,
) -> Result<(), LeakError> {
    let is_finished = state.status == MatchStatus::Finished;
    let viewer_seat = visibility::viewer_seat(scope);
    let viewer_is_dead_pre_finish =
        viewer_seat.is_some_and(|vs| !is_finished && !state.players[vs.index()].alive);

    match event {
        ViewEvent::GeneralsRevealed { .. } => {
            for s in 0..SEAT_COUNT {
                let target = Seat(s);
                if !visibility::can_see_general(state, scope, target) {
                    return Err(LeakError::HiddenGeneralLeaked {
                        viewer: scope,
                        target,
                    });
                }
            }
        }
        ViewEvent::PlayerDied { seat, .. } => {
            if !visibility::can_see_role(state, scope, *seat) {
                return Err(LeakError::HiddenRoleLeaked {
                    viewer: scope,
                    target: *seat,
                });
            }
        }
        ViewEvent::CardsMoved {
            card_count,
            cards,
            from,
            to,
            ..
        } => {
            let may_see = visibility::can_see_zone(state, scope, *from)
                || visibility::can_see_zone(state, scope, *to);
            if let Some(exposed) = cards {
                if !may_see || exposed.len() != usize::from(*card_count) {
                    return Err(LeakError::HiddenEventCardLeaked {
                        viewer: scope,
                        card_id: exposed.first().copied().unwrap_or(CardId(0)),
                    });
                }
                if viewer_is_dead_pre_finish && !(is_public_zone(*from) || is_public_zone(*to)) {
                    return Err(LeakError::DeadViewerReceivedPrivateData {
                        viewer: viewer_seat.expect("dead viewer has seat"),
                    });
                }
            }
        }
        ViewEvent::CardMoveSkipped {
            card_id,
            expected_from,
            actual_zone,
            ..
        } => {
            let may_see = visibility::can_see_zone(state, scope, *expected_from)
                || visibility::can_see_zone(state, scope, *actual_zone);
            if let Some(exposed_id) = card_id {
                if !may_see {
                    return Err(LeakError::HiddenEventCardLeaked {
                        viewer: scope,
                        card_id: *exposed_id,
                    });
                }
                if viewer_is_dead_pre_finish
                    && !(is_public_zone(*expected_from) || is_public_zone(*actual_zone))
                {
                    return Err(LeakError::DeadViewerReceivedPrivateData {
                        viewer: viewer_seat.expect("dead viewer has seat"),
                    });
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[inline]
fn is_public_zone(zone: Zone) -> bool {
    match zone {
        Zone::DiscardPile
        | Zone::ProcessingZone
        | Zone::EquipmentZone(_, _)
        | Zone::JudgeZone(_) => true,
        Zone::SpecialPile(_, kind) => kind.is_public(),
        Zone::DrawPile | Zone::Hand(_) => false,
    }
}

/// Exhaustively verifies zero event-stream information leakage across all 8 seats + `PublicObserver`.
pub fn verify_events_zero_leakage(
    state: &GameState,
    events: &[GameEvent],
) -> Result<(), LeakError> {
    let mut scopes = Vec::with_capacity(usize::from(SEAT_COUNT) + 1);
    for s in 0..SEAT_COUNT {
        scopes.push(ViewerScope::Seat(Seat(s)));
    }
    scopes.push(ViewerScope::PublicObserver);

    for scope in scopes {
        for raw in events {
            let projected = project_event(state, scope, raw);
            audit_projected_event(state, scope, &projected)?;
        }
    }
    Ok(())
}

/// Exhaustively verifies zero leakage for both `PlayerView` snapshots and projected `ViewEvent`s
/// across all 8 seats, dead pre-finish seats, and `PublicObserver`.
pub fn verify_zero_leakage_with_events(
    state: &GameState,
    events: &[GameEvent],
) -> Result<(), LeakError> {
    verify_zero_leakage(state)?;
    verify_events_zero_leakage(state, events)
}

/// Build representative hidden-zone `GameEvent` probes against `state` so `verify_zero_leakage`
/// always audits event projection even when called without an external event slice.
fn synthetic_hidden_event_probes(state: &GameState) -> Vec<GameEvent> {
    let probe_card = state
        .zones
        .draw_pile()
        .first()
        .copied()
        .unwrap_or(CardId(0));
    let mut probes = Vec::with_capacity(usize::from(SEAT_COUNT) * 3 + 2);
    probes.push(GameEvent::CardsMoved {
        cards: vec![probe_card],
        from: Zone::DrawPile,
        to: Zone::DrawPile,
        reason: MoveReason::Rule,
    });
    for s in 0..SEAT_COUNT {
        let seat = Seat(s);
        let next = Seat((s + 1) % SEAT_COUNT);
        probes.push(GameEvent::CardsMoved {
            cards: vec![probe_card],
            from: Zone::DrawPile,
            to: Zone::Hand(seat),
            reason: MoveReason::Draw,
        });
        probes.push(GameEvent::CardsMoved {
            cards: vec![probe_card],
            from: Zone::Hand(seat),
            to: Zone::Hand(next),
            reason: MoveReason::Obtain,
        });
        probes.push(GameEvent::CardsMoved {
            cards: vec![probe_card],
            from: Zone::Hand(seat),
            to: Zone::SpecialPile(seat, SpecialPileKind::Qianxun),
            reason: MoveReason::Rule,
        });
    }
    probes.push(GameEvent::CardMoveSkipped {
        card_id: probe_card,
        expected_from: Zone::DrawPile,
        actual_zone: Zone::Hand(Seat::LORD),
        reason: MoveReason::Draw,
    });
    probes.push(GameEvent::ResponsePassed {
        seat: Seat::LORD,
        reason: crate::protocol::RespondReason::Nullification,
        target_seat: Some(Seat::LORD),
        trick_kind: Some(crate::types::CardKind::ExNihilo),
    });
    if state.players.iter().all(|p| p.general_revealed) {
        probes.push(GameEvent::GeneralsRevealed {
            generals: core::array::from_fn(|i| state.players[i].general),
            max_hps: core::array::from_fn(|i| state.players[i].max_hp),
        });
    }
    for p in &state.players {
        if !p.alive && p.role_revealed {
            probes.push(GameEvent::PlayerDied {
                seat: p.seat,
                killer: None,
                role: p.role,
            });
        }
    }
    probes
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
        let viewer_seat = visibility::viewer_seat(scope);

        // 0. `my_role` must never leak to PublicObserver or mismatch viewer's own seat.
        match viewer_seat {
            None => {
                if view.my_role.is_some() {
                    return Err(LeakError::HiddenRoleLeaked {
                        viewer: scope,
                        target: Seat::LORD,
                    });
                }
            }
            Some(vs) => {
                if view.my_role != Some(state.players[vs.index()].role) {
                    return Err(LeakError::HiddenRoleLeaked {
                        viewer: scope,
                        target: vs,
                    });
                }
            }
        }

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

        // 3. No hidden roles, generals, or private special piles leaked
        for s in 0..SEAT_COUNT {
            let target = Seat(s);
            let may_see_role = visibility::can_see_role(state, scope, target);
            if !may_see_role && view.seats[target.index()].role.is_some() {
                return Err(LeakError::HiddenRoleLeaked {
                    viewer: scope,
                    target,
                });
            }

            let may_see_general = visibility::can_see_general(state, scope, target);
            let sv = &view.seats[target.index()];
            if !may_see_general
                && (sv.general.is_some()
                    || sv.kingdom.is_some()
                    || sv.gender.is_some()
                    || sv.hp != 0
                    || sv.max_hp != 0
                    || sv.max_hand_size != 0)
            {
                return Err(LeakError::HiddenGeneralLeaked {
                    viewer: scope,
                    target,
                });
            }

            // 4. Hidden special piles never expose cards to non-owners
            for pile in &view.seats[target.index()].special_piles {
                if !visibility::can_see_special_pile(state, scope, target, pile.kind)
                    && pile.visible_cards.is_some()
                {
                    return Err(LeakError::HiddenSpecialPileLeaked {
                        viewer: scope,
                        target,
                    });
                }
            }
        }

        // 5. Collect every CardId present in `my_hand` and verify it belongs to viewer's own alive Hand
        for cv in &view.my_hand {
            let zone = state.zones.zone_of(cv.id);
            if Some(zone) != viewer_seat.map(crate::Zone::Hand) {
                return Err(LeakError::HiddenHandCardLeaked {
                    viewer: scope,
                    card_id: cv.id,
                });
            }
        }

        // 6. Exhaustively inspect all 11 `PromptKind` variants so no hidden CardId leaks in prompts
        if let Some(prompt) = &view.my_prompt {
            match &prompt.kind {
                PromptKind::ChooseZoneCard {
                    equips, judge_zone, ..
                } => {
                    for eq in equips {
                        if !matches!(
                            state.zones.zone_of(eq.card.id),
                            crate::Zone::EquipmentZone(_, slot) if slot == eq.slot
                        ) {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id: eq.card.id,
                            });
                        }
                    }
                    for jc in judge_zone {
                        if !matches!(state.zones.zone_of(jc.card.id), crate::Zone::JudgeZone(_)) {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id: jc.card.id,
                            });
                        }
                    }
                }
                PromptKind::SelectCards {
                    selectable_cards, ..
                } => {
                    for &card_id in selectable_cards {
                        if !visibility::can_see_card(state, scope, card_id) {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id,
                            });
                        }
                    }
                }
                PromptKind::DistributeCards { cards, .. } => {
                    for c in cards {
                        if !visibility::can_see_card(state, scope, c.id) {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id: c.id,
                            });
                        }
                    }
                }
                PromptKind::PlayPhase {
                    playable_cards,
                    usable_skills,
                } => {
                    for hint in playable_cards {
                        if !visibility::can_see_card(state, scope, hint.card_id) {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id: hint.card_id,
                            });
                        }
                    }
                    for skill in usable_skills {
                        for &card_id in &skill.eligible_cards {
                            if !visibility::can_see_card(state, scope, card_id) {
                                return Err(LeakError::HiddenHandCardLeaked {
                                    viewer: scope,
                                    card_id,
                                });
                            }
                        }
                        if let Some(ov) = skill.card_target_cap_override
                            && !visibility::can_see_card(state, scope, ov.card_id)
                        {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id: ov.card_id,
                            });
                        }
                        for opt in &skill.options {
                            for &card_id in &opt.eligible_cards {
                                if !visibility::can_see_card(state, scope, card_id) {
                                    return Err(LeakError::HiddenHandCardLeaked {
                                        viewer: scope,
                                        card_id,
                                    });
                                }
                            }
                        }
                    }
                }
                PromptKind::GuanxingArrange { cards } => {
                    for c in cards {
                        if !visibility::can_see_card(state, scope, c.id) {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id: c.id,
                            });
                        }
                    }
                }
                PromptKind::RespondCard {
                    selectable_cards,
                    usable_skills,
                    ..
                } => {
                    for &card_id in selectable_cards {
                        if !visibility::can_see_card(state, scope, card_id) {
                            return Err(LeakError::HiddenHandCardLeaked {
                                viewer: scope,
                                card_id,
                            });
                        }
                    }
                    for skill in usable_skills {
                        for &card_id in &skill.eligible_cards {
                            if !visibility::can_see_card(state, scope, card_id) {
                                return Err(LeakError::HiddenHandCardLeaked {
                                    viewer: scope,
                                    card_id,
                                });
                            }
                        }
                    }
                }
                PromptKind::DraftLord { .. }
                | PromptKind::DraftOther { .. }
                | PromptKind::ChooseTriggerSkill { .. }
                | PromptKind::SelectTargets { .. }
                | PromptKind::ChooseOption { .. } => {}
            }
        }
    }

    // 7. Audit projected event streams across all 8 seats, dead pre-finish seats, and PublicObserver
    let probes = synthetic_hidden_event_probes(state);
    verify_events_zero_leakage(state, &probes)?;

    Ok(())
}

#[cfg(test)]
mod event_leak_guard_tests {
    use super::*;
    use crate::types::MatchConfig;

    #[test]
    fn audit_projected_event_rejects_unredacted_hidden_moves_and_dead_private_moves() {
        let mut state = GameState::new_match(MatchConfig::standard_eight_player(), 9001);
        state.status = MatchStatus::Playing;
        state.players[3].alive = false;

        let leaked_draw = ViewEvent::CardsMoved {
            card_count: 1,
            cards: Some(vec![CardId(7)]),
            from: Zone::DrawPile,
            to: Zone::Hand(Seat(1)),
            reason: MoveReason::Draw,
        };
        assert_eq!(
            audit_projected_event(&state, ViewerScope::Seat(Seat(2)), &leaked_draw),
            Err(LeakError::HiddenEventCardLeaked {
                viewer: ViewerScope::Seat(Seat(2)),
                card_id: CardId(7),
            })
        );
        assert_eq!(
            audit_projected_event(&state, ViewerScope::PublicObserver, &leaked_draw),
            Err(LeakError::HiddenEventCardLeaked {
                viewer: ViewerScope::PublicObserver,
                card_id: CardId(7),
            })
        );
        assert_eq!(
            audit_projected_event(&state, ViewerScope::Seat(Seat(3)), &leaked_draw),
            Err(LeakError::HiddenEventCardLeaked {
                viewer: ViewerScope::Seat(Seat(3)),
                card_id: CardId(7),
            })
        );
        // Alive recipient may see its own draw
        assert!(audit_projected_event(&state, ViewerScope::Seat(Seat(1)), &leaked_draw).is_ok());

        let leaked_skip = ViewEvent::CardMoveSkipped {
            card_id: Some(CardId(9)),
            expected_from: Zone::DrawPile,
            actual_zone: Zone::Hand(Seat(1)),
            reason: MoveReason::Draw,
        };
        assert_eq!(
            audit_projected_event(&state, ViewerScope::PublicObserver, &leaked_skip),
            Err(LeakError::HiddenEventCardLeaked {
                viewer: ViewerScope::PublicObserver,
                card_id: CardId(9),
            })
        );
    }
}
