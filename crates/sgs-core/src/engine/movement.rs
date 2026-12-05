use crate::engine::push_trigger_window;
use crate::events::{EventSink, GameEvent};
use crate::skills::Timing;
use crate::state::{
    Frame, GameState, MOVE_BATCH_MAX_CARDS, MoveCardsFrame, MoveEntry, MoveStage, StackEntry,
};
use crate::types::{CardId, CardKind, FixedVec, MoveReason, Seat, Zone};

/// Push a unified `MoveCards` continuation frame onto the stack.
/// Every card's `expected_from` is snapshotted now, `BeforeCardsMove` runs before execution,
/// and each card's current zone is re-validated right before relocation.
pub fn push_move_cards(
    state: &mut GameState,
    moves: &[(CardId, Zone, Option<CardKind>)],
    reason: MoveReason,
    actor: Option<Seat>,
) {
    push_move_cards_inner(state, moves, reason, actor, false);
}

/// Push a unified `MoveCards` continuation frame that places any `Zone::DrawPile` destinations
/// at the TOP of `DrawPile` (`draw_pile[0]`) instead of the bottom, without bypassing
/// `BeforeCardsMove`, per-card zone re-validation, or `AfterCardsMove`.
pub(crate) fn push_move_cards_to_draw_top(
    state: &mut GameState,
    moves: &[(CardId, Zone, Option<CardKind>)],
    reason: MoveReason,
    actor: Option<Seat>,
) {
    push_move_cards_inner(state, moves, reason, actor, true);
}

fn push_move_cards_inner(
    state: &mut GameState,
    moves: &[(CardId, Zone, Option<CardKind>)],
    reason: MoveReason,
    actor: Option<Seat>,
    to_draw_pile_top: bool,
) {
    if moves.is_empty() {
        return;
    }
    // Chunk into batches of MOVE_BATCH_MAX_CARDS in reverse order so LIFO stack executes in order.
    for chunk in moves.chunks(MOVE_BATCH_MAX_CARDS).rev() {
        let batch_idx = state.alloc_move_batch(reason, actor);
        state.move_batches[usize::from(batch_idx)].to_draw_pile_top = to_draw_pile_top;
        for &(card_id, to, judge_virtual_as) in chunk {
            let expected_from = state.zones.zone_of(card_id);
            state.move_batches[usize::from(batch_idx)]
                .entries
                .push(MoveEntry::new(card_id, expected_from, to, judge_virtual_as));
        }
        state
            .stack
            .push(StackEntry::new(Frame::MoveCards(MoveCardsFrame {
                batch_idx,
                stage: MoveStage::BeforeTrigger,
            })));
    }
}

/// Draw `count` cards from `DrawPile` into `Zone::Hand(seat)` via unified `MoveCards`.
/// If `DrawPile` has fewer than `count` cards and `DiscardPile` is non-empty, deterministically
/// reshuffles `DiscardPile` via `state.rng` and appends it below remaining draw pile cards.
/// If both piles are exhausted, safely skips missing cards without panic.
pub fn push_draw_cards<S: EventSink>(state: &mut GameState, seat: Seat, count: u8, sink: &mut S) {
    if count == 0 {
        return;
    }

    let needed = usize::from(count);
    if state.zones.draw_pile.len() < needed && !state.zones.discard_pile.is_empty() {
        reshuffle_discard_into_draw_pile(state, sink);
    }

    let available = state.zones.draw_pile.len();
    let actual = needed.min(available);
    if actual < needed {
        sink.emit(GameEvent::DrawSkippedEmptyDeck {
            seat,
            requested: count,
            actual: actual as u8,
        });
    }
    if actual == 0 {
        return;
    }

    let mut moves = Vec::with_capacity(actual);
    for &card_id in &state.zones.draw_pile.as_slice()[..actual] {
        moves.push((card_id, Zone::Hand(seat), None));
    }
    push_move_cards(state, &moves, MoveReason::Draw, Some(seat));
}

/// Deterministically reshuffle `DiscardPile` via `state.rng` and append to the bottom of `DrawPile`.
pub fn reshuffle_discard_into_draw_pile<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let count = state.zones.discard_pile.len();
    if count == 0 {
        return;
    }
    let mut cards = [CardId(0); crate::CARD_COUNT];
    cards[..count].copy_from_slice(state.zones.discard_pile.as_slice());
    state.rng.shuffle(&mut cards[..count]);
    for &card_id in &cards[..count] {
        state.zones.relocate_card_raw(card_id, Zone::DrawPile, None);
    }
    sink.emit(GameEvent::DeckReshuffled {
        card_count: count as u16,
    });
}

/// Advance the top `MoveCardsFrame`.
pub(crate) fn step_move_cards<S: EventSink>(state: &mut GameState, sink: &mut S) {
    let Some(top) = state.stack.last_mut() else {
        return;
    };
    let Frame::MoveCards(frame) = &mut top.frame else {
        return;
    };
    let batch_idx = frame.batch_idx;

    match frame.stage {
        MoveStage::BeforeTrigger => {
            frame.stage = MoveStage::ExecuteMove;
            let origin = state.active_turn_seat;
            push_trigger_window(state, Timing::BeforeCardsMove, origin, Some(batch_idx));
        }
        MoveStage::ExecuteMove => {
            frame.stage = MoveStage::AfterTrigger;
            let batch = state.move_batches[usize::from(batch_idx)];
            let reason = batch.reason;

            // Group consecutive moved cards by (from, to) for clean GameEvent emission while
            // strictly re-validating every card's current zone right before relocation.
            // Guarded by `S::ENABLED` so `NoopSink` monomorphization performs ZERO heap allocations.
            let mut moved_cards: Vec<CardId> = Vec::new();
            let mut last_pair: Option<(Zone, Zone)> = None;
            let mut executed: FixedVec<MoveEntry, MOVE_BATCH_MAX_CARDS> = FixedVec::new();

            for entry in batch.entries.iter() {
                let expected_from = entry.expected_from();
                let to = entry.to();
                let actual_zone = state.zones.zone_of(entry.card_id);
                if actual_zone != expected_from {
                    sink.emit(GameEvent::CardMoveSkipped {
                        card_id: entry.card_id,
                        expected_from,
                        actual_zone,
                        reason,
                    });
                    continue;
                }
                if expected_from == to {
                    continue;
                }

                // If moving into an occupied equipment slot, discard existing equip first
                if let Zone::EquipmentZone(seat, slot) = to
                    && let Some(old_equip) = state.zones.equip(seat, slot)
                    && old_equip != entry.card_id
                {
                    if S::ENABLED
                        && let Some((prev_from, prev_to)) = last_pair.take()
                        && !moved_cards.is_empty()
                    {
                        sink.emit(GameEvent::CardsMoved {
                            cards: core::mem::take(&mut moved_cards),
                            from: prev_from,
                            to: prev_to,
                            reason,
                        });
                    }
                    state
                        .zones
                        .relocate_card_raw(old_equip, Zone::DiscardPile, None);
                    let _ = executed.try_push(MoveEntry::new(
                        old_equip,
                        Zone::EquipmentZone(seat, slot),
                        Zone::DiscardPile,
                        None,
                    ));
                    sink.emit_with(|| GameEvent::CardsMoved {
                        cards: vec![old_equip],
                        from: Zone::EquipmentZone(seat, slot),
                        to: Zone::DiscardPile,
                        reason: MoveReason::Rule,
                    });
                }

                if to == Zone::DrawPile && batch.to_draw_pile_top {
                    state.zones.pin_to_draw_pile_top(entry.card_id);
                } else {
                    state
                        .zones
                        .relocate_card_raw(entry.card_id, to, entry.judge_virtual_as);
                }
                let _ = executed.try_push(*entry);

                if S::ENABLED {
                    let pair = (expected_from, to);
                    if last_pair == Some(pair) {
                        moved_cards.push(entry.card_id);
                    } else {
                        if let Some((prev_from, prev_to)) = last_pair
                            && !moved_cards.is_empty()
                        {
                            sink.emit(GameEvent::CardsMoved {
                                cards: core::mem::take(&mut moved_cards),
                                from: prev_from,
                                to: prev_to,
                                reason,
                            });
                        }
                        last_pair = Some(pair);
                        moved_cards.push(entry.card_id);
                    }
                }
            }

            if S::ENABLED
                && let Some((prev_from, prev_to)) = last_pair
                && !moved_cards.is_empty()
            {
                sink.emit(GameEvent::CardsMoved {
                    cards: moved_cards,
                    from: prev_from,
                    to: prev_to,
                    reason,
                });
            }

            state.move_batches[usize::from(batch_idx)].entries = executed;
        }
        MoveStage::AfterTrigger => {
            if state.move_batches[usize::from(batch_idx)]
                .entries
                .is_empty()
            {
                state.stack.pop();
                state.free_move_batch(batch_idx);
                return;
            }
            frame.stage = MoveStage::Cleanup;
            let origin = state.active_turn_seat;
            push_trigger_window(state, Timing::AfterCardsMove, origin, Some(batch_idx));
        }
        MoveStage::Cleanup => {
            state.stack.pop();
            state.free_move_batch(batch_idx);
        }
    }
}
