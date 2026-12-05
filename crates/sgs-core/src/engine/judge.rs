//! Generic Nullification nesting, Judge & single-pass Retrial, and LIFO Judge Zone
//! delayed tricks (Indulgence, SupplyShortage, Lightning) (M1-3 / #23).

use crate::deck::card_def;
use crate::engine::combat::{push_damage, push_processing_cards_to_discard};
use crate::engine::movement::{push_move_cards, reshuffle_discard_into_draw_pile};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{ActionError, PlayableCardHint};
use crate::queries::{alive_seats_in_order, has_delayed_trick, is_valid_card_target};
use crate::skills::Timing;
use crate::state::{
    DelayedTrickFrame, DelayedTrickStage, Frame, GameState, JudgeFrame, JudgeResult, JudgeStage,
    NullifyFrame, NullifyOutcome, PendingDecision, PendingDecisionKind, RetrialFrame, RetrialMode,
    StackEntry, TriggerStage, TriggerWindowFrame,
};
use crate::types::{
    CardColor, CardId, CardKind, CardPlay, DamageElement, FixedVec, JudgeCard, MoveReason, Phase,
    SEAT_COUNT, Seat, Suit, Zone,
};

/// Push a reusable arbitrary-depth sequential `NullifyFrame` onto the continuation stack.
///
/// Queries every alive seat sequentially in `Seat Order` starting from `state.active_turn_seat`
/// (ADR-0001 & ADR-0002). Each `Use` of a `Nullification` flips `currently_effective`, increments
/// `depth`, and immediately restarts a fresh `Seat Order` round from `state.active_turn_seat`.
/// On completion, records `state.last_nullify_outcome` and delivers the result to the caller frame.
pub fn push_nullify_window(
    state: &mut GameState,
    trick_kind: CardKind,
    source_seat: Option<Seat>,
    target_seat: Option<Seat>,
) {
    state
        .stack
        .push(StackEntry::new(Frame::Nullify(NullifyFrame {
            trick_kind,
            source_seat,
            target_seat,
            origin_seat: state.active_turn_seat,
            seat_offset: 0,
            depth: 0,
            currently_effective: true,
            in_flight_cards: FixedVec::new(),
        })));
}

/// Advance the top `NullifyFrame`. Returns `true` when awaiting a `RespondNullify` decision.
pub(crate) fn step_nullify<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Nullify(mut frame) = top.frame else {
        return false;
    };

    while frame.seat_offset < SEAT_COUNT {
        let asking_seat = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
        if !state.players[asking_seat.index()].alive {
            frame.seat_offset += 1;
            continue;
        }
        if let Some(slot) = state.stack.last_mut() {
            slot.frame = Frame::Nullify(frame);
        }
        let prompt_id = state.alloc_prompt_id();
        state.pending = PendingDecision {
            prompt_id,
            seat: asking_seat,
            kind: PendingDecisionKind::RespondNullify {
                trick_kind: frame.trick_kind,
                source_seat: frame.source_seat,
                target_seat: frame.target_seat,
                depth: frame.depth,
                currently_effective: frame.currently_effective,
            },
        };
        return true;
    }

    // Full Seat Order round passed with no further Nullifications -> resolve window.
    let was_nullified = !frame.currently_effective;
    let outcome = NullifyOutcome {
        was_nullified,
        depth: frame.depth,
    };
    state.last_nullify_outcome = Some(outcome);
    sink.emit(GameEvent::NullifyResolved {
        trick_kind: frame.trick_kind,
        target_seat: frame.target_seat,
        depth: frame.depth,
        was_nullified,
    });

    let in_flight = frame.in_flight_cards;
    state.stack.pop();
    deliver_nullify_outcome(state, outcome);
    push_processing_cards_to_discard(state, in_flight.as_slice());
    false
}

/// Deliver a completed `NullifyOutcome` directly to the nearest non-interrupted parent frame
/// expecting a nullify result (preserving nested isolation).
fn deliver_nullify_outcome(state: &mut GameState, outcome: NullifyOutcome) {
    for entry in state.stack.iter_mut().rev() {
        if entry.interrupted {
            continue;
        }
        match &mut entry.frame {
            Frame::DelayedTrick(frame) => {
                frame.nullified = outcome.was_nullified;
                return;
            }
            Frame::MultiTrick(frame) => {
                frame.current_target_nullified = outcome.was_nullified;
                return;
            }
            Frame::SingleTrick(frame) => {
                frame.nullified = outcome.was_nullified;
                return;
            }
            _ => {}
        }
    }
}

/// Apply `Action::Pass` or `Action::SubmitResponse` (`CardKind::Nullification`) to `NullifyFrame`.
pub(crate) fn apply_nullify_response<S: EventSink>(
    state: &mut GameState,
    asking_seat: Seat,
    cards: Option<Vec<CardId>>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::Nullify(mut frame) = top.frame else {
        return;
    };

    match cards {
        None => {
            frame.seat_offset = frame.seat_offset.saturating_add(1);
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Nullify(frame);
            }
        }
        Some(nullify_cards) => {
            sink.emit_with(|| GameEvent::CardUsed {
                seat: asking_seat,
                kind: CardKind::Nullification,
                cards: nullify_cards.clone(),
                targets: Vec::new(),
            });

            // Flush older in-flight Nullification cards if buffer is full (prevents panic at depth > 16).
            let mut flush_old = FixedVec::<CardId, 16>::new();
            if frame.in_flight_cards.len() + nullify_cards.len() > 16 {
                flush_old = frame.in_flight_cards;
                frame.in_flight_cards.clear();
            }
            for &c in &nullify_cards {
                let _ = frame.in_flight_cards.try_push(c);
            }

            frame.depth = frame.depth.saturating_add(1);
            frame.currently_effective = !frame.currently_effective;
            frame.origin_seat = state.active_turn_seat;
            frame.seat_offset = 0;

            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Nullify(frame);
            }

            // Stack LIFO order:
            // 1. MoveCards (top, runs first): move used Nullification into ProcessingZone
            // 2. TriggerWindow(CardUsing) (runs second): hooks such as Jie Huangyueying's Jizhi
            // 3. Optional flush of overflowed older Nullification cards
            if !flush_old.is_empty() {
                push_processing_cards_to_discard(state, flush_old.as_slice());
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::CardUsing,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
            let moves: Vec<(CardId, Zone, Option<CardKind>)> = nullify_cards
                .into_iter()
                .map(|c| (c, Zone::ProcessingZone, None))
                .collect();
            push_move_cards(state, &moves, MoveReason::Use, Some(asking_seat));
        }
    }
}

// =============================================================================
// Generic Judge & Same-Window Once-Per-Seat Retrial Framework
// =============================================================================

/// Push a generic `JudgeFrame` onto the continuation stack (reused by delayed tricks,
/// EightDiagram in #26, and M2 skills such as Tieqi, Luoshen, and Leiji).
pub fn push_judge(state: &mut GameState, seat: Seat) {
    state.stack.push(StackEntry::new(Frame::Judge(JudgeFrame {
        seat,
        stage: JudgeStage::FlipCard,
        card_id: None,
        retried_seats: 0,
        result: None,
    })));
}

/// Inspect the active (topmost non-interrupted) `JudgeFrame` on the continuation stack.
pub fn active_judge_frame(state: &GameState) -> Option<&JudgeFrame> {
    for entry in state.stack.iter().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::Judge(frame) = &entry.frame {
            return Some(frame);
        }
    }
    None
}

/// Mutably access the active (topmost non-interrupted) `JudgeFrame` on the continuation stack.
pub fn active_judge_frame_mut(state: &mut GameState) -> Option<&mut JudgeFrame> {
    for entry in state.stack.iter_mut().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::Judge(frame) = &mut entry.frame {
            return Some(frame);
        }
    }
    None
}

/// Pure check enforcing the OL single-pass once-per-seat retrial rule:
/// returns `true` iff there is an active judge card AND `seat` has not already retried
/// during this judge window.
pub fn can_seat_retrial(state: &GameState, seat: Seat) -> bool {
    active_judge_frame(state)
        .is_some_and(|j| j.card_id.is_some() && (j.retried_seats & (1u8 << seat.0)) == 0)
}

/// Push an interactive `RetrialFrame` for `retrier` to choose a replacement card from `Hand`.
pub fn push_retrial_select(
    state: &mut GameState,
    retrier: Seat,
    mode: RetrialMode,
    black_only: bool,
) {
    state
        .stack
        .push(StackEntry::new(Frame::Retrial(RetrialFrame {
            retrier,
            mode,
            black_only,
        })));
}

/// Apply a single retrial replacement on the active `JudgeFrame`, enforcing at most 1 retrial
/// per seat per judge window (`retried_seats` bitmask).
///
/// Moves `replacement_card` into `ProcessingZone` and moves the old judge card to
/// `old_card_destination` (`Zone::DiscardPile` for Guicai-style or `Zone::Hand(retrier)` for Guidao-style).
pub fn apply_judge_retrial<S: EventSink>(
    state: &mut GameState,
    retrier: Seat,
    replacement_card: CardId,
    old_card_destination: Zone,
    sink: &mut S,
) -> bool {
    let Some(judge) = active_judge_frame_mut(state) else {
        return false;
    };
    let bit = 1u8 << retrier.0;
    if (judge.retried_seats & bit) != 0 {
        return false;
    }
    let Some(old_card) = judge.card_id else {
        return false;
    };
    let judge_seat = judge.seat;
    judge.retried_seats |= bit;
    judge.card_id = Some(replacement_card);

    let new_def = card_def(replacement_card);
    sink.emit(GameEvent::JudgeRetried {
        judge_seat,
        retrier,
        old_card,
        new_card: replacement_card,
        new_suit: new_def.suit,
        new_rank: new_def.rank,
    });

    // Stack LIFO: push old_card move first (runs second), then replacement_card move (runs first).
    let old_reason = if matches!(old_card_destination, Zone::Hand(_)) {
        MoveReason::Obtain
    } else {
        MoveReason::Judge
    };
    if state.zones.zone_of(old_card) == Zone::ProcessingZone {
        push_move_cards(
            state,
            &[(old_card, old_card_destination, None)],
            old_reason,
            Some(retrier),
        );
    }
    push_move_cards(
        state,
        &[(replacement_card, Zone::ProcessingZone, None)],
        MoveReason::Respond,
        Some(retrier),
    );
    true
}

/// Advance the top `JudgeFrame`.
pub(crate) fn step_judge<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::Judge(mut frame) = top.frame else {
        return;
    };

    match frame.stage {
        JudgeStage::FlipCard => {
            if state.zones.draw_pile.is_empty() && !state.zones.discard_pile.is_empty() {
                reshuffle_discard_into_draw_pile(state, sink);
            }
            let Some(&top_card) = state.zones.draw_pile.first() else {
                // Both DrawPile and DiscardPile are empty -> safe degradation without panic.
                sink.emit(GameEvent::DrawSkippedEmptyDeck {
                    seat: frame.seat,
                    requested: 1,
                    actual: 0,
                });
                state.last_judge_result = None;
                state.stack.pop();
                deliver_judge_result(state, None);
                return;
            };
            frame.card_id = Some(top_card);
            frame.stage = JudgeStage::EmitStartedAndRetrial;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Judge(frame);
            }
            push_move_cards(
                state,
                &[(top_card, Zone::ProcessingZone, None)],
                MoveReason::Judge,
                Some(frame.seat),
            );
        }
        JudgeStage::EmitStartedAndRetrial => {
            let Some(card_id) = frame.card_id else {
                state.last_judge_result = None;
                state.stack.pop();
                deliver_judge_result(state, None);
                return;
            };
            let def = card_def(card_id);
            sink.emit(GameEvent::JudgeStarted {
                seat: frame.seat,
                card_id,
                suit: def.suit,
                rank: def.rank,
            });
            frame.stage = JudgeStage::Resolve;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Judge(frame);
            }
            // Single-pass TriggerWindow in Seat Order starting from active_turn_seat.
            // Combined with `retried_seats` bitmask, guarantees at most 1 retrial per seat per judge.
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::JudgeRetrial,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
        }
        JudgeStage::Resolve => {
            let Some(card_id) = frame.card_id else {
                state.last_judge_result = None;
                state.stack.pop();
                deliver_judge_result(state, None);
                return;
            };
            let def = card_def(card_id);
            let result = JudgeResult {
                card_id,
                suit: def.suit,
                rank: def.rank,
            };
            frame.result = Some(result);
            frame.stage = JudgeStage::Cleanup;
            state.last_judge_result = Some(result);
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Judge(frame);
            }
            sink.emit(GameEvent::JudgeResolved {
                seat: frame.seat,
                card_id,
                suit: def.suit,
                rank: def.rank,
            });
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::JudgeResolved,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
        }
        JudgeStage::Cleanup => {
            let card_id = frame.card_id;
            let result = frame.result;
            state.stack.pop();
            deliver_judge_result(state, result);
            // Move resolved judge card to DiscardPile unless already captured (e.g. Tiandu).
            if let Some(c) = card_id
                && state.zones.zone_of(c) == Zone::ProcessingZone
            {
                push_move_cards(
                    state,
                    &[(c, Zone::DiscardPile, None)],
                    MoveReason::Judge,
                    None,
                );
            }
        }
    }
}

/// Deliver a completed `JudgeResult` directly to the nearest non-interrupted parent frame
/// expecting a judge result.
fn deliver_judge_result(state: &mut GameState, result: Option<JudgeResult>) {
    for entry in state.stack.iter_mut().rev() {
        if entry.interrupted {
            continue;
        }
        match &mut entry.frame {
            Frame::DelayedTrick(frame) => {
                frame.judge_result = result;
                return;
            }
            Frame::EightDiagram(frame) => {
                frame.judge_result = result;
                return;
            }
            _ => {}
        }
    }
}

/// Eligible retrial hand cards for `seat` (respecting `black_only`).
pub(crate) fn eligible_retrial_cards(
    state: &GameState,
    seat: Seat,
    black_only: bool,
) -> Vec<CardId> {
    state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .filter(|&c| !black_only || card_def(c).suit.color() == CardColor::Black)
        .collect()
}

/// Advance the top `RetrialFrame`. Returns `true` when awaiting a `SelectRetrialCard` decision.
pub(crate) fn step_retrial(state: &mut GameState) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Retrial(frame) = top.frame else {
        return false;
    };

    if !can_seat_retrial(state, frame.retrier)
        || eligible_retrial_cards(state, frame.retrier, frame.black_only).is_empty()
    {
        state.stack.pop();
        return false;
    }

    let prompt_id = state.alloc_prompt_id();
    state.pending = PendingDecision {
        prompt_id,
        seat: frame.retrier,
        kind: PendingDecisionKind::SelectRetrialCard {
            black_only: frame.black_only,
        },
    };
    true
}

/// Apply `Action::Pass` or `Action::ConfirmCards` to the awaiting `RetrialFrame`.
pub(crate) fn apply_retrial_selection<S: EventSink>(
    state: &mut GameState,
    retrier: Seat,
    selected_card: Option<CardId>,
    sink: &mut S,
) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::Retrial(frame) = entry.frame else {
        return;
    };
    let Some(replacement_card) = selected_card else {
        // Cancelled without retrial -> do NOT mark `retried_seats`!
        return;
    };
    let old_dest = match frame.mode {
        RetrialMode::ReplaceToDiscard => Zone::DiscardPile,
        RetrialMode::ReplaceAndObtainOld => Zone::Hand(retrier),
    };
    let _ = apply_judge_retrial(state, retrier, replacement_card, old_dest, sink);
}

// =============================================================================
// Delayed Tricks (Indulgence, SupplyShortage, Lightning) PlayPhase & LIFO Judge
// =============================================================================

/// Pure uncached computation of playable delayed tricks (`Indulgence`, `SupplyShortage`, `Lightning`)
/// for `seat` during `Phase::Play`.
pub(crate) fn compute_playable_delayed_tricks(
    state: &GameState,
    seat: Seat,
) -> Vec<PlayableCardHint> {
    let mut hints = Vec::new();
    if !state.players[seat.index()].alive {
        return hints;
    }

    for &card_id in state.zones.hand(seat) {
        let def = card_def(card_id);
        match def.kind {
            CardKind::Indulgence | CardKind::SupplyShortage => {
                let play = CardPlay::from_physical(card_id);
                let valid_targets: Vec<Seat> = alive_seats_in_order(state, seat)
                    .iter()
                    .copied()
                    .filter(|&t| is_valid_card_target(state, seat, &play, t))
                    .collect();
                if !valid_targets.is_empty() {
                    hints.push(PlayableCardHint {
                        card_id,
                        min_targets: 1,
                        max_targets: 1,
                        valid_targets,
                        secondary_targets: Vec::new(),
                        can_recast: false,
                    });
                }
            }
            CardKind::Lightning => {
                let play = CardPlay::from_physical(card_id);
                if is_valid_card_target(state, seat, &play, seat) {
                    hints.push(PlayableCardHint {
                        card_id,
                        min_targets: 0,
                        max_targets: 0,
                        valid_targets: Vec::new(),
                        secondary_targets: Vec::new(),
                        can_recast: false,
                    });
                }
            }
            _ => {}
        }
    }

    hints
}

/// Validate a delayed trick (`Indulgence`, `SupplyShortage`, `Lightning`) used in `Phase::Play`.
pub(crate) fn validate_play_phase_delayed_trick(
    state: &GameState,
    actor: Seat,
    card_id: CardId,
    targets: &[Seat],
) -> Result<(), ActionError> {
    let def = card_def(card_id);
    let play = CardPlay::from_physical(card_id);
    match def.kind {
        CardKind::Indulgence | CardKind::SupplyShortage => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} requires exactly 1 target",
                    def.kind
                )));
            }
            let target = targets[0];
            if !is_valid_card_target(state, actor, &play, target) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{target:?} is not a valid {:?} target for {actor:?}",
                    def.kind
                )));
            }
            Ok(())
        }
        CardKind::Lightning => {
            if !(targets.is_empty() || targets == [actor]) {
                return Err(ActionError::InvalidTargetSelection(
                    "Lightning in PlayPhase only targets self".into(),
                ));
            }
            if !is_valid_card_target(state, actor, &play, actor) {
                return Err(ActionError::InvalidTargetSelection(
                    "actor already has Lightning in JudgeZone".into(),
                ));
            }
            Ok(())
        }
        _ => Err(ActionError::InvalidCardSelection(format!(
            "card {:?} is not a delayed trick",
            def.kind
        ))),
    }
}

/// Apply a validated delayed trick `UseCard` in `Phase::Play`: place card into target's `JudgeZone`.
pub(crate) fn apply_play_phase_delayed_trick<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    card_id: CardId,
    targets: &[Seat],
    sink: &mut S,
) {
    let kind = card_def(card_id).kind;
    let target = match kind {
        CardKind::Lightning => actor,
        _ => targets[0],
    };
    sink.emit_with(|| GameEvent::CardUsed {
        seat: actor,
        kind,
        cards: vec![card_id],
        targets: vec![target],
    });
    push_move_cards(
        state,
        &[(card_id, Zone::JudgeZone(target), Some(kind))],
        MoveReason::Use,
        Some(actor),
    );
}

/// Find the next alive seat in `Seat Order` strictly after `from` whose `JudgeZone` does not
/// already contain a `Lightning` (wrapping around to `from` itself if all other alive seats
/// already hold a `Lightning`).
fn next_lightning_recipient(state: &GameState, from: Seat) -> Option<Seat> {
    for offset in 1..=SEAT_COUNT {
        let candidate = Seat((from.0 + offset) % SEAT_COUNT);
        if state.players[candidate.index()].alive
            && !has_delayed_trick(state, candidate, CardKind::Lightning)
        {
            return Some(candidate);
        }
    }
    None
}

/// Move a Lightning card from `ProcessingZone` to the next alive seat without Lightning
/// (or `DiscardPile` fallback if no alive seat lacks Lightning).
fn pass_lightning_onward(state: &mut GameState, from: Seat, card_id: CardId) {
    if state.zones.zone_of(card_id) != Zone::ProcessingZone {
        return;
    }
    match next_lightning_recipient(state, from) {
        Some(next_seat) => {
            push_move_cards(
                state,
                &[(
                    card_id,
                    Zone::JudgeZone(next_seat),
                    Some(CardKind::Lightning),
                )],
                MoveReason::Judge,
                None,
            );
        }
        None => {
            push_move_cards(
                state,
                &[(card_id, Zone::DiscardPile, None)],
                MoveReason::Judge,
                None,
            );
        }
    }
}

/// Push a `DelayedTrickFrame` to resolve `jc` popped LIFO from `seat`'s `JudgeZone`.
pub(crate) fn push_delayed_trick_resolve(state: &mut GameState, seat: Seat, jc: JudgeCard) {
    state
        .stack
        .push(StackEntry::new(Frame::DelayedTrick(DelayedTrickFrame {
            seat,
            card_id: jc.card_id,
            virtual_as: jc.virtual_as,
            stage: DelayedTrickStage::Nullify,
            nullified: false,
            judge_result: None,
        })));
    push_move_cards(
        state,
        &[(jc.card_id, Zone::ProcessingZone, None)],
        MoveReason::Judge,
        Some(seat),
    );
}

/// Advance the top `DelayedTrickFrame`.
pub(crate) fn step_delayed_trick<S: EventSink>(state: &mut GameState, _sink: &mut S) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::DelayedTrick(mut frame) = top.frame else {
        return;
    };

    match frame.stage {
        DelayedTrickStage::Nullify => {
            frame.stage = DelayedTrickStage::Judge;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::DelayedTrick(frame);
            }
            push_nullify_window(state, frame.virtual_as, None, Some(frame.seat));
        }
        DelayedTrickStage::Judge => {
            if frame.nullified {
                let seat = frame.seat;
                let card_id = frame.card_id;
                let virtual_as = frame.virtual_as;
                state.stack.pop();
                match virtual_as {
                    CardKind::Lightning => pass_lightning_onward(state, seat, card_id),
                    _ => {
                        if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                            push_move_cards(
                                state,
                                &[(card_id, Zone::DiscardPile, None)],
                                MoveReason::Judge,
                                None,
                            );
                        }
                    }
                }
                return;
            }

            frame.stage = DelayedTrickStage::Resolve;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::DelayedTrick(frame);
            }
            push_judge(state, frame.seat);
        }
        DelayedTrickStage::Resolve => {
            let seat = frame.seat;
            let card_id = frame.card_id;
            let virtual_as = frame.virtual_as;
            let result = frame.judge_result;

            match virtual_as {
                CardKind::Indulgence => {
                    if result.is_some_and(|r| r.suit != Suit::Heart) {
                        state.players[seat.index()].skip_phases_mask |= Phase::Play.bit();
                    }
                    state.stack.pop();
                    if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                        push_move_cards(
                            state,
                            &[(card_id, Zone::DiscardPile, None)],
                            MoveReason::Judge,
                            None,
                        );
                    }
                }
                CardKind::SupplyShortage => {
                    if result.is_some_and(|r| r.suit != Suit::Club) {
                        state.players[seat.index()].skip_phases_mask |= Phase::Draw.bit();
                    }
                    state.stack.pop();
                    if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                        push_move_cards(
                            state,
                            &[(card_id, Zone::DiscardPile, None)],
                            MoveReason::Judge,
                            None,
                        );
                    }
                }
                CardKind::Lightning => {
                    let hit = result.is_some_and(|r| {
                        r.suit == Suit::Spade && (2..=9).contains(&r.rank.value())
                    });
                    if hit {
                        // Keep Lightning in ProcessingZone during Damage (Cleanup flushes it to
                        // DiscardPile on normal completion, death interruption, or match finish).
                        frame.stage = DelayedTrickStage::Cleanup;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::DelayedTrick(frame);
                        }
                        push_damage(
                            state,
                            None,
                            seat,
                            3,
                            DamageElement::Thunder,
                            false,
                            Some(CardPlay::from_physical(card_id)),
                        );
                    } else {
                        state.stack.pop();
                        pass_lightning_onward(state, seat, card_id);
                    }
                }
                _ => {
                    state.stack.pop();
                    if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                        push_move_cards(
                            state,
                            &[(card_id, Zone::DiscardPile, None)],
                            MoveReason::Judge,
                            None,
                        );
                    }
                }
            }
        }
        DelayedTrickStage::Cleanup => {
            let card_id = frame.card_id;
            state.stack.pop();
            if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                push_move_cards(
                    state,
                    &[(card_id, Zone::DiscardPile, None)],
                    MoveReason::Judge,
                    None,
                );
            }
        }
    }
}
