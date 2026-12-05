//! Multi-target normal tricks (SavageAssault, ArcheryAttack, PeachGarden, AmazingGrace),
//! IronChain Use/Recast, and elemental Chained damage propagation (implemented in M1-5 / #25).

use crate::deck::card_def;
use crate::engine::combat::{
    push_damage, push_processing_cards_to_discard, push_propagated_damage,
};
use crate::engine::equip;
use crate::engine::judge::push_nullify_window;
use crate::engine::movement::{push_move_cards, reshuffle_discard_into_draw_pile};
use crate::engine::push_trigger_window;
use crate::engine::request_card::{CardRequest, push_request_card};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{PromptKind, RespondKind, SelectCardsReason};
use crate::queries::{alive_seats_in_order, is_valid_card_target};
use crate::skills::Timing;
use crate::state::{
    BasicEffectFrame, BasicEffectKind, ChainPropagateFrame, Frame, GameState, MultiTrickFrame,
    MultiTrickStage, RequestCardKind, StackEntry,
};
use crate::types::{
    CardId, CardKind, CardPlay, DamageElement, FixedVec, MoveReason, SEAT_COUNT, Seat, Zone,
};

/// Apply a validated multi-target trick `CardPlay` in `Phase::Play`.
pub(crate) fn apply_play_phase_multi_trick<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    play: CardPlay,
    targets: &[Seat],
    sink: &mut S,
) {
    match play.kind {
        CardKind::SavageAssault | CardKind::ArcheryAttack => {
            let targets: Vec<Seat> = alive_seats_in_order(state, actor.next())
                .iter()
                .copied()
                .filter(|&t| is_valid_card_target(state, actor, &play, t))
                .collect();
            push_multi_trick(state, actor, play, &targets, sink);
        }
        CardKind::PeachGarden | CardKind::AmazingGrace => {
            let targets: Vec<Seat> = alive_seats_in_order(state, actor)
                .iter()
                .copied()
                .filter(|&t| is_valid_card_target(state, actor, &play, t))
                .collect();
            push_multi_trick(state, actor, play, &targets, sink);
        }
        CardKind::IronChain => {
            // Canonicalize chosen 1-2 targets into strict Seat Order starting from active_turn_seat.
            let ordered: Vec<Seat> = alive_seats_in_order(state, state.active_turn_seat)
                .iter()
                .copied()
                .filter(|t| targets.contains(t))
                .collect();
            push_multi_trick(state, actor, play, &ordered, sink);
        }
        _ => {}
    }
}

/// Execute `IronChain` `Recast` (重铸): move card directly to `DiscardPile` with `MoveReason::Recast`
/// and then draw 1 card. Does NOT emit `CardUsed`, does NOT trigger `CardUsing`, and opens NO `NullifyFrame`.
pub fn apply_iron_chain_recast<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    card_id: CardId,
    sink: &mut S,
) {
    sink.emit(GameEvent::CardRecast {
        seat: actor,
        card_id,
    });
    // LIFO stack order:
    // 1. MoveCards (top, runs first): Hand -> DiscardPile with MoveReason::Recast
    // 2. BasicEffect::Draw(1) (below, runs second): draws 1 card (can reshuffle recasted card if DrawPile was empty)
    state
        .stack
        .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
            actor,
            target: actor,
            kind: BasicEffectKind::Draw { count: 1 },
            cards: FixedVec::new(),
            card_play: CardPlay::default(),
            from_hand: false,
        })));
    push_move_cards(
        state,
        &[(card_id, Zone::DiscardPile, None)],
        MoveReason::Recast,
        Some(actor),
    );
}

/// Push a `MultiTrickFrame` onto the continuation stack (reusable by PlayPhase and M2 skills).
pub fn push_multi_trick<S: EventSink>(
    state: &mut GameState,
    user: Seat,
    card_play: CardPlay,
    targets: &[Seat],
    sink: &mut S,
) {
    let mut ordered = FixedVec::<Seat, 8>::new();
    for &t in targets {
        if state.players[t.index()].alive && !ordered.contains(&t) {
            ordered.push(t);
        }
    }

    sink.emit_with(|| GameEvent::CardUsed {
        seat: user,
        kind: card_play.kind,
        cards: card_play.cards.as_slice().to_vec(),
        targets: ordered.as_slice().to_vec(),
    });

    let initial_target_count = ordered.len() as u8;
    state
        .stack
        .push(StackEntry::new(Frame::MultiTrick(MultiTrickFrame {
            user,
            card_play,
            targets: ordered,
            target_idx: 0,
            initial_target_count,
            stage: MultiTrickStage::MoveToProcessing,
            current_target_nullified: false,
            cancel_current_target: false,
            before_effect_checked: false,
            amazing_grace_pool: FixedVec::new(),
        })));

    let is_virtual = card_play.source_skill.is_some();
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = card_play
        .cards
        .iter()
        .copied()
        .filter(|&c| state.zones.zone_of(c) != Zone::ProcessingZone)
        .map(|c| {
            let virtual_as = if is_virtual || card_def(c).kind != card_play.kind {
                Some(card_play.kind)
            } else {
                None
            };
            (c, Zone::ProcessingZone, virtual_as)
        })
        .collect();
    if !moves.is_empty() {
        push_move_cards(state, &moves, MoveReason::Use, Some(user));
    }
}

/// Inspect the active (topmost non-interrupted) `MultiTrickFrame` on the continuation stack.
pub fn active_multi_trick_frame(state: &GameState) -> Option<&MultiTrickFrame> {
    for entry in state.stack.iter().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::MultiTrick(frame) = &entry.frame {
            return Some(frame);
        }
    }
    None
}

/// Remaining unclaimed `AmazingGrace` public pool cards still residing in `Zone::ProcessingZone`.
pub(crate) fn remaining_amazing_grace_cards(state: &GameState) -> Vec<CardId> {
    let Some(frame) = active_multi_trick_frame(state) else {
        return Vec::new();
    };
    frame
        .amazing_grace_pool
        .iter()
        .copied()
        .filter(|&c| state.zones.zone_of(c) == Zone::ProcessingZone)
        .collect()
}

/// Apply a `RequestCard` (`Slash` / `Jink`) return directly to the owning `MultiTrickFrame`.
pub(crate) fn on_multi_trick_card_response(
    state: &mut GameState,
    parent_idx: usize,
    response: Option<CardPlay>,
) {
    let Some(&entry) = state.stack.as_slice().get(parent_idx) else {
        return;
    };
    let Frame::MultiTrick(mut frame) = entry.frame else {
        return;
    };
    let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
    let user = frame.user;
    let card_play = frame.card_play;

    frame.target_idx = frame.target_idx.saturating_add(1);
    frame.stage = MultiTrickStage::TargetConfirmed;
    state.stack.as_mut_slice()[parent_idx].frame = Frame::MultiTrick(frame);

    if response.is_none() && state.players[target.index()].alive {
        push_damage(
            state,
            Some(user),
            target,
            1,
            DamageElement::Normal,
            false,
            Some(card_play),
        );
    }
}

/// Advance the top `MultiTrickFrame`. Returns `true` when awaiting a player decision.
pub(crate) fn step_multi_trick<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::MultiTrick(mut frame) = top.frame else {
        return false;
    };

    match frame.stage {
        MultiTrickStage::MoveToProcessing => {
            frame.stage = MultiTrickStage::TargetSpecified;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::MultiTrick(frame);
            }
            push_trigger_window(state, Timing::CardUsing, state.active_turn_seat, None);
            false
        }
        MultiTrickStage::TargetSpecified => {
            frame.stage = if frame.card_play.kind == CardKind::AmazingGrace {
                MultiTrickStage::RevealAmazingGrace
            } else {
                MultiTrickStage::TargetConfirmed
            };
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::MultiTrick(frame);
            }
            push_trigger_window(state, Timing::TargetSpecified, state.active_turn_seat, None);
            false
        }
        MultiTrickStage::RevealAmazingGrace => {
            let needed = frame
                .targets
                .iter()
                .filter(|&&t| state.players[t.index()].alive)
                .count();
            if state.zones.draw_pile.len() < needed && !state.zones.discard_pile.is_empty() {
                reshuffle_discard_into_draw_pile(state, sink);
            }
            let available = state.zones.draw_pile.len();
            let actual = needed.min(available);
            if actual < needed {
                sink.emit(GameEvent::DrawSkippedEmptyDeck {
                    seat: frame.user,
                    requested: needed as u8,
                    actual: actual as u8,
                });
            }
            let mut moves = Vec::with_capacity(actual);
            for &c in &state.zones.draw_pile.as_slice()[..actual] {
                let _ = frame.amazing_grace_pool.try_push(c);
                moves.push((c, Zone::ProcessingZone, None));
            }
            frame.stage = MultiTrickStage::TargetConfirmed;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::MultiTrick(frame);
            }
            if !moves.is_empty() {
                push_move_cards(state, &moves, MoveReason::Rule, Some(frame.user));
            }
            false
        }
        MultiTrickStage::TargetConfirmed => {
            while usize::from(frame.target_idx) < frame.targets.len() {
                let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
                if state.players[target.index()].alive {
                    break;
                }
                frame.target_idx += 1;
            }
            if usize::from(frame.target_idx) >= frame.targets.len() {
                frame.stage = MultiTrickStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::MultiTrick(frame);
                }
                return false;
            }

            frame.current_target_nullified = false;
            frame.cancel_current_target = false;
            frame.before_effect_checked = false;
            frame.stage = MultiTrickStage::Nullify;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::MultiTrick(frame);
            }
            push_trigger_window(state, Timing::TargetConfirmed, state.active_turn_seat, None);
            false
        }
        MultiTrickStage::Nullify => {
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if frame.cancel_current_target || !state.players[target.index()].alive {
                frame.target_idx += 1;
                frame.stage = MultiTrickStage::TargetConfirmed;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::MultiTrick(frame);
                }
                return false;
            }

            frame.stage = MultiTrickStage::Effect;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::MultiTrick(frame);
            }
            push_nullify_window(state, frame.card_play.kind, Some(frame.user), Some(target));
            false
        }
        MultiTrickStage::Effect => {
            let target = frame.targets.as_slice()[usize::from(frame.target_idx)];
            if frame.current_target_nullified
                || frame.cancel_current_target
                || !state.players[target.index()].alive
            {
                frame.target_idx += 1;
                frame.stage = MultiTrickStage::TargetConfirmed;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::MultiTrick(frame);
                }
                return false;
            }

            if !frame.before_effect_checked {
                frame.before_effect_checked = true;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::MultiTrick(frame);
                }
                push_trigger_window(
                    state,
                    Timing::BeforeTrickEffect,
                    state.active_turn_seat,
                    None,
                );
                return false;
            }

            match frame.card_play.kind {
                CardKind::SavageAssault | CardKind::ArcheryAttack => {
                    if let Some(armor_skill) =
                        equip::armor_blocks_trick(state, target, frame.card_play.kind, false)
                    {
                        sink.emit(GameEvent::SkillTriggered {
                            seat: target,
                            skill_id: armor_skill,
                            timing: Timing::TargetConfirmed,
                        });
                        frame.target_idx += 1;
                        frame.stage = MultiTrickStage::TargetConfirmed;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::MultiTrick(frame);
                        }
                        return false;
                    }
                    let card_kind = if frame.card_play.kind == CardKind::SavageAssault {
                        RequestCardKind::Slash
                    } else {
                        RequestCardKind::Jink
                    };
                    push_request_card(
                        state,
                        CardRequest {
                            responder: target,
                            card_kind,
                            respond_kind: RespondKind::Respond,
                            source_seat: Some(frame.user),
                            target_seat: Some(target),
                            ignore_armor: false,
                            auto_consume: true,
                            allow_lord_chain: true,
                        },
                    );
                    false
                }
                CardKind::PeachGarden => {
                    let p = &mut state.players[target.index()];
                    if p.hp < p.max_hp {
                        p.hp += 1;
                        sink.emit(GameEvent::HpRecovered {
                            seat: target,
                            amount: 1,
                        });
                    }
                    frame.target_idx += 1;
                    frame.stage = MultiTrickStage::TargetConfirmed;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::MultiTrick(frame);
                    }
                    false
                }
                CardKind::AmazingGrace => {
                    let has_remaining = frame
                        .amazing_grace_pool
                        .iter()
                        .any(|&c| state.zones.zone_of(c) == Zone::ProcessingZone);
                    if !has_remaining {
                        frame.target_idx += 1;
                        frame.stage = MultiTrickStage::TargetConfirmed;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::MultiTrick(frame);
                        }
                        return false;
                    }
                    state.open_decision(target);
                    true
                }
                CardKind::IronChain => {
                    let p = &mut state.players[target.index()];
                    p.chained = !p.chained;
                    let new_chained = p.chained;
                    sink.emit(GameEvent::PlayerChainedChanged {
                        seat: target,
                        chained: new_chained,
                    });
                    frame.target_idx += 1;
                    frame.stage = MultiTrickStage::TargetConfirmed;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::MultiTrick(frame);
                    }
                    false
                }
                _ => {
                    frame.target_idx += 1;
                    frame.stage = MultiTrickStage::TargetConfirmed;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::MultiTrick(frame);
                    }
                    false
                }
            }
        }
        MultiTrickStage::Cleanup => {
            let mut to_discard = Vec::new();
            for &c in frame.amazing_grace_pool.iter() {
                to_discard.push(c);
            }
            for &c in frame.card_play.cards.iter() {
                to_discard.push(c);
            }
            state.stack.pop();
            push_processing_cards_to_discard(state, &to_discard);
            false
        }
    }
}

/// Build the `PromptKind` owned by the awaiting `MultiTrickFrame` (`AmazingGrace`).
pub(crate) fn multi_trick_prompt(state: &GameState, frame: &MultiTrickFrame) -> Option<PromptKind> {
    match frame.card_play.kind {
        CardKind::AmazingGrace => Some(PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            selectable_cards: remaining_amazing_grace_cards(state),
            reason: SelectCardsReason::AmazingGrace,
            is_combinatorial: false,
        }),
        _ => None,
    }
}

pub(crate) fn multi_trick_prompt_label(frame: &MultiTrickFrame) -> Option<&'static str> {
    match frame.card_play.kind {
        CardKind::AmazingGrace => Some("SelectCards"),
        _ => None,
    }
}

#[inline]
pub(crate) fn is_amazing_grace_card_selectable(
    state: &GameState,
    frame: &MultiTrickFrame,
    card_id: CardId,
) -> bool {
    frame.amazing_grace_pool.contains(&card_id)
        && state.zones.zone_of(card_id) == Zone::ProcessingZone
}

/// Apply a chosen card from the `AmazingGrace` public pool to `target`'s `Hand`.
pub(crate) fn apply_amazing_grace_pick(state: &mut GameState, target: Seat, chosen: CardId) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::MultiTrick(mut frame) = top.frame else {
        return;
    };

    let _ = frame.amazing_grace_pool.remove_first(&chosen);
    frame.target_idx = frame.target_idx.saturating_add(1);
    frame.stage = MultiTrickStage::TargetConfirmed;
    if let Some(slot) = state.stack.last_mut() {
        slot.frame = Frame::MultiTrick(frame);
    }

    if state.zones.zone_of(chosen) == Zone::ProcessingZone && state.players[target.index()].alive {
        push_move_cards(
            state,
            &[(chosen, Zone::Hand(target), None)],
            MoveReason::Obtain,
            Some(target),
        );
    }
}

// =============================================================================
// Elemental Chained Damage Conduction (属性伤害铁索传导)
// =============================================================================

/// Push a `ChainPropagateFrame` scanning all seats dynamically in `Seat Order` starting from
/// `state.active_turn_seat`. Any seat currently `alive && chained` when reached receives a
/// propagated `DamageFrame` carrying the origin's final settled `(amount, element, source)`.
pub(crate) fn push_chain_propagate(
    state: &mut GameState,
    source: Option<Seat>,
    amount: u8,
    element: DamageElement,
    from_card: Option<CardPlay>,
) {
    if amount == 0 || !matches!(element, DamageElement::Fire | DamageElement::Thunder) {
        return;
    }
    state.stack.push(StackEntry::new(Frame::ChainPropagate(
        ChainPropagateFrame {
            source,
            amount,
            element,
            from_card,
            origin_seat: state.active_turn_seat,
            seat_offset: 0,
        },
    )));
}

/// Advance the top `ChainPropagateFrame` one chained target at a time in `Seat Order`.
pub(crate) fn step_chain_propagate(state: &mut GameState) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::ChainPropagate(mut frame) = top.frame else {
        return;
    };

    while frame.seat_offset < SEAT_COUNT {
        let candidate = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
        frame.seat_offset += 1;
        if state.players[candidate.index()].alive && state.players[candidate.index()].chained {
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::ChainPropagate(frame);
            }
            push_propagated_damage(
                state,
                frame.source,
                candidate,
                frame.amount,
                frame.element,
                frame.from_card,
            );
            return;
        }
    }

    state.stack.pop();
}
