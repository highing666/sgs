//! Single-target normal tricks (ExNihilo, Dismantlement, Snatch, Duel, Collateral, FireAttack)
//! and generic Pindian framework (M1-4 / #24).

use crate::deck::card_def;
use crate::engine::combat::{push_damage, push_processing_cards_to_discard, push_slash};
use crate::engine::judge::push_nullify_window;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::request_card::{CardRequest, push_request_card};
use crate::engine::{
    ChooseZoneRequest, FrameReturn, deliver_return_to_parent, push_choose_zone_card,
    push_trigger_window,
};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{ChooseZoneReason, PromptKind, RespondKind, SelectCardsReason};
use crate::queries::{ZoneFilter, seat_has_pickable_card};
use crate::skills::Timing;
use crate::state::{
    Frame, GameState, PindianFrame, PindianOutcome, PindianStage, RequestCardKind,
    SingleTrickFrame, SingleTrickStage, StackEntry,
};
use crate::types::{CardId, CardKind, CardPlay, DamageElement, EquipSlot, MoveReason, Seat, Zone};

/// Apply a validated single-target normal trick `CardPlay` in `Phase::Play`.
pub(crate) fn apply_play_phase_single_trick<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    play: CardPlay,
    targets: &[Seat],
    sink: &mut S,
) {
    let (target, secondary_target) = match play.kind {
        CardKind::ExNihilo => (actor, None),
        _ => (targets[0], targets.get(1).copied()),
    };

    sink.emit_with(|| GameEvent::CardUsed {
        seat: actor,
        kind: play.kind,
        cards: play.cards.as_slice().to_vec(),
        targets: match play.kind {
            CardKind::ExNihilo => vec![actor],
            _ => targets.to_vec(),
        },
    });

    let duel_req_target = crate::engine::skills::duel_slashes_required(state, actor);
    let duel_req_user = crate::engine::skills::duel_slashes_required(state, target);
    state
        .stack
        .push(StackEntry::new(Frame::SingleTrick(SingleTrickFrame {
            user: actor,
            target,
            secondary_target,
            card_play: play,
            stage: SingleTrickStage::CardUsing,
            nullified: false,
            skip_nullify: false,
            before_effect_checked: false,
            duel_slashes_required_by_target: duel_req_target,
            duel_slashes_required_by_user: duel_req_user,
        })));

    let virtual_as = play.source_skill.map(|_| play.kind);
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = play
        .cards
        .iter()
        .map(|&c| (c, Zone::ProcessingZone, virtual_as))
        .collect();
    push_move_cards(state, &moves, MoveReason::Use, Some(actor));
}

/// Advance the top `SingleTrickFrame`. Returns `true` if awaiting a player decision.
pub(crate) fn step_single_trick<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SingleTrick(mut frame) = top.frame else {
        return false;
    };

    match frame.stage {
        SingleTrickStage::CardUsing => {
            frame.stage = SingleTrickStage::TargetSpecified;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            push_trigger_window(state, Timing::CardUsing, state.active_turn_seat, None);
            false
        }
        SingleTrickStage::TargetSpecified => {
            frame.stage = SingleTrickStage::TargetConfirmed;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            push_trigger_window(state, Timing::TargetSpecified, state.active_turn_seat, None);
            false
        }
        SingleTrickStage::TargetConfirmed => {
            frame.stage = SingleTrickStage::Nullify;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            push_trigger_window(state, Timing::TargetConfirmed, state.active_turn_seat, None);
            false
        }
        SingleTrickStage::Nullify => {
            frame.stage = SingleTrickStage::Resolve;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            if !frame.skip_nullify {
                push_nullify_window(
                    state,
                    frame.card_play.kind,
                    Some(frame.user),
                    Some(frame.target),
                );
            }
            false
        }
        SingleTrickStage::Resolve => {
            if frame.nullified || !state.players[frame.target.index()].alive {
                frame.stage = SingleTrickStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
                }
                return false;
            }
            if !frame.before_effect_checked {
                frame.before_effect_checked = true;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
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
                CardKind::ExNihilo => {
                    frame.stage = SingleTrickStage::Cleanup;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SingleTrick(frame);
                    }
                    push_draw_cards(state, frame.user, 2, sink);
                    false
                }
                CardKind::Dismantlement => {
                    frame.stage = SingleTrickStage::Cleanup;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SingleTrick(frame);
                    }
                    if seat_has_pickable_card(
                        state,
                        frame.user,
                        frame.target,
                        ZoneFilter::ALL_AREAS,
                        MoveReason::Discard,
                    ) {
                        push_choose_zone_card(
                            state,
                            ChooseZoneRequest {
                                allow_hand: true,
                                allow_equip: true,
                                allow_judge: true,
                                reason: ChooseZoneReason::Dismantlement,
                                ..ChooseZoneRequest::new(
                                    frame.user,
                                    frame.target,
                                    Zone::DiscardPile,
                                    MoveReason::Discard,
                                )
                            },
                        );
                    }
                    false
                }
                CardKind::Snatch => {
                    frame.stage = SingleTrickStage::Cleanup;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SingleTrick(frame);
                    }
                    if state.players[frame.user.index()].alive
                        && seat_has_pickable_card(
                            state,
                            frame.user,
                            frame.target,
                            ZoneFilter::ALL_AREAS,
                            MoveReason::Obtain,
                        )
                    {
                        push_choose_zone_card(
                            state,
                            ChooseZoneRequest {
                                allow_hand: true,
                                allow_equip: true,
                                allow_judge: true,
                                reason: ChooseZoneReason::Snatch,
                                ..ChooseZoneRequest::new(
                                    frame.user,
                                    frame.target,
                                    Zone::Hand(frame.user),
                                    MoveReason::Obtain,
                                )
                            },
                        );
                    }
                    false
                }
                CardKind::Duel => {
                    if !state.players[frame.user.index()].alive {
                        frame.stage = SingleTrickStage::Cleanup;
                    } else {
                        frame.stage = SingleTrickStage::DuelAwaitSlash {
                            responder: frame.target,
                            opponent: frame.user,
                            slashes_responded: 0,
                        };
                    }
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SingleTrick(frame);
                    }
                    false
                }
                CardKind::Collateral => {
                    let Some(victim) = frame.secondary_target else {
                        frame.stage = SingleTrickStage::Cleanup;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::SingleTrick(frame);
                        }
                        return false;
                    };
                    if !state.players[victim.index()].alive {
                        // Victim already dead -> armed seat cannot Use Slash, hand over weapon if still equipped.
                        frame.stage = SingleTrickStage::Cleanup;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::SingleTrick(frame);
                        }
                        transfer_collateral_weapon(state, frame.user, frame.target);
                    } else {
                        frame.stage = SingleTrickStage::CollateralAwaitSlash;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::SingleTrick(frame);
                        }
                    }
                    false
                }
                CardKind::FireAttack => {
                    if state.zones.hand(frame.target).is_empty() {
                        frame.stage = SingleTrickStage::Cleanup;
                    } else {
                        frame.stage = SingleTrickStage::FireAttackAwaitShow;
                    }
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SingleTrick(frame);
                    }
                    false
                }
                _ => {
                    frame.stage = SingleTrickStage::Cleanup;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SingleTrick(frame);
                    }
                    false
                }
            }
        }
        SingleTrickStage::DuelAwaitSlash {
            responder,
            opponent,
            slashes_responded,
        } => {
            if !state.players[responder.index()].alive {
                frame.stage = SingleTrickStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
                }
                return false;
            }
            let required = if responder == frame.target {
                frame.duel_slashes_required_by_target.max(1)
            } else {
                frame.duel_slashes_required_by_user.max(1)
            };
            if slashes_responded >= required {
                frame.stage = SingleTrickStage::DuelAwaitSlash {
                    responder: opponent,
                    opponent: responder,
                    slashes_responded: 0,
                };
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
                }
                return false;
            }
            push_request_card(
                state,
                CardRequest {
                    responder,
                    card_kind: RequestCardKind::Slash,
                    respond_kind: RespondKind::Respond,
                    source_seat: Some(opponent),
                    target_seat: Some(responder),
                    ignore_armor: false,
                    auto_consume: true,
                    allow_lord_chain: true,
                },
            );
            false
        }
        SingleTrickStage::CollateralAwaitSlash => {
            let Some(victim_seat) = frame.secondary_target else {
                frame.stage = SingleTrickStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
                }
                return false;
            };
            if !state.players[frame.target.index()].alive {
                frame.stage = SingleTrickStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
                }
                return false;
            }
            push_request_card(
                state,
                CardRequest {
                    responder: frame.target,
                    card_kind: RequestCardKind::Slash,
                    respond_kind: RespondKind::Use,
                    source_seat: Some(frame.user),
                    target_seat: Some(victim_seat),
                    ignore_armor: false,
                    auto_consume: false,
                    allow_lord_chain: true,
                },
            );
            false
        }
        SingleTrickStage::FireAttackAwaitShow => {
            if !state.players[frame.target.index()].alive
                || state.zones.hand(frame.target).is_empty()
            {
                frame.stage = SingleTrickStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
                }
                return false;
            }
            state.open_decision(frame.target);
            true
        }
        SingleTrickStage::FireAttackAwaitDiscard { .. } => {
            if !state.players[frame.user.index()].alive
                || !state.players[frame.target.index()].alive
                || state.zones.hand(frame.user).is_empty()
            {
                frame.stage = SingleTrickStage::Cleanup;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SingleTrick(frame);
                }
                return false;
            }
            state.open_decision(frame.user);
            true
        }
        SingleTrickStage::FireAttackApplyDamage => {
            frame.stage = SingleTrickStage::Cleanup;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            if state.players[frame.target.index()].alive {
                push_damage(
                    state,
                    Some(frame.user),
                    frame.target,
                    1,
                    DamageElement::Fire,
                    false,
                    Some(frame.card_play),
                );
            }
            false
        }
        SingleTrickStage::Cleanup => {
            let cards = frame.card_play.cards;
            state.stack.pop();
            push_processing_cards_to_discard(state, cards.as_slice());
            false
        }
    }
}

/// Handle a `RequestCard` (`Slash`) return delivered to an awaiting Duel or Collateral `SingleTrickFrame`.
pub(crate) fn on_single_trick_card_response<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    response: Option<CardPlay>,
    sink: &mut S,
) {
    let Some(&entry) = state.stack.as_slice().get(parent_idx) else {
        return;
    };
    let Frame::SingleTrick(mut frame) = entry.frame else {
        return;
    };

    match frame.stage {
        SingleTrickStage::DuelAwaitSlash {
            responder,
            opponent,
            slashes_responded,
        } => match response {
            None => {
                frame.stage = SingleTrickStage::Cleanup;
                state.stack.as_mut_slice()[parent_idx].frame = Frame::SingleTrick(frame);
                push_damage(
                    state,
                    Some(opponent),
                    responder,
                    1,
                    DamageElement::Normal,
                    false,
                    Some(frame.card_play),
                );
            }
            Some(_) => {
                frame.stage = SingleTrickStage::DuelAwaitSlash {
                    responder,
                    opponent,
                    slashes_responded: slashes_responded.saturating_add(1),
                };
                state.stack.as_mut_slice()[parent_idx].frame = Frame::SingleTrick(frame);
            }
        },
        SingleTrickStage::CollateralAwaitSlash => {
            let armed_seat = frame.target;
            frame.stage = SingleTrickStage::Cleanup;
            state.stack.as_mut_slice()[parent_idx].frame = Frame::SingleTrick(frame);
            match response {
                None => transfer_collateral_weapon(state, frame.user, armed_seat),
                Some(play) => {
                    if let Some(victim) = frame.secondary_target {
                        // Does NOT increment `slash_used_in_play` (Collateral-granted Slash).
                        push_slash(state, armed_seat, play, &[victim], false, false, 1, sink);
                    }
                }
            }
        }
        _ => {}
    }
}

fn transfer_collateral_weapon(state: &mut GameState, trick_user: Seat, armed_seat: Seat) {
    if state.players[trick_user.index()].alive
        && let Some(weapon_id) = state.zones.equip(armed_seat, EquipSlot::Weapon)
    {
        push_move_cards(
            state,
            &[(weapon_id, Zone::Hand(trick_user), None)],
            MoveReason::Obtain,
            Some(trick_user),
        );
    }
}

/// Apply target's revealed hand card for FireAttack (emits `CardShown` without moving the card).
pub(crate) fn apply_fire_attack_show<S: EventSink>(
    state: &mut GameState,
    target: Seat,
    shown_card: CardId,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SingleTrick(mut frame) = top.frame else {
        return;
    };
    if frame.stage != SingleTrickStage::FireAttackAwaitShow {
        return;
    }
    debug_assert_eq!(target, frame.target);

    let def = card_def(shown_card);
    sink.emit(GameEvent::CardShown {
        seat: target,
        card_id: shown_card,
        suit: def.suit,
        rank: def.rank,
    });

    frame.stage = SingleTrickStage::FireAttackAwaitDiscard {
        shown_suit: def.suit,
    };
    if let Some(slot) = state.stack.last_mut() {
        slot.frame = Frame::SingleTrick(frame);
    }
}

/// Apply user's optional same-suit discard for FireAttack.
pub(crate) fn apply_fire_attack_discard(
    state: &mut GameState,
    user: Seat,
    discarded_card: Option<CardId>,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SingleTrick(mut frame) = top.frame else {
        return;
    };
    if !matches!(frame.stage, SingleTrickStage::FireAttackAwaitDiscard { .. }) {
        return;
    }
    debug_assert_eq!(user, frame.user);

    match discarded_card {
        None => {
            frame.stage = SingleTrickStage::Cleanup;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
        }
        Some(card_id) => {
            frame.stage = SingleTrickStage::FireAttackApplyDamage;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            push_move_cards(
                state,
                &[(card_id, Zone::DiscardPile, None)],
                MoveReason::Discard,
                Some(user),
            );
        }
    }
}

// =============================================================================
// Generic Pindian (拼点) Framework
// =============================================================================

/// Pure check whether `initiator` and `target` may legally initiate a `Pindian`:
/// distinct alive seats, each holding at least 1 card in `Hand`.
pub fn can_pindian(state: &GameState, initiator: Seat, target: Seat) -> bool {
    initiator != target
        && state.players[initiator.index()].alive
        && state.players[target.index()].alive
        && !state.zones.hand(initiator).is_empty()
        && !state.zones.hand(target).is_empty()
}

/// Push a reusable `PindianFrame` onto the continuation stack.
/// Returns `false` without mutating the stack if preconditions (`can_pindian`) are not met.
#[allow(dead_code)]
pub fn push_pindian(state: &mut GameState, initiator: Seat, target: Seat) -> bool {
    if !can_pindian(state, initiator, target) {
        return false;
    }
    state
        .stack
        .push(StackEntry::new(Frame::Pindian(PindianFrame {
            initiator,
            target,
            initiator_card: None,
            target_card: None,
            stage: PindianStage::PickInitiator,
        })));
    true
}

/// Advance the top `PindianFrame`. Returns `true` when awaiting a secret `SelectPindianCard` decision.
pub(crate) fn step_pindian<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Pindian(mut frame) = top.frame else {
        return false;
    };

    match frame.stage {
        PindianStage::PickInitiator => {
            if !can_pindian(state, frame.initiator, frame.target) {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.initiator);
            true
        }
        PindianStage::PickTarget => {
            if !state.players[frame.target.index()].alive
                || state.zones.hand(frame.target).is_empty()
                || frame.initiator_card.is_none()
            {
                state.stack.pop();
                return false;
            }
            state.open_decision(frame.target);
            true
        }
        PindianStage::RevealMove => {
            let (Some(init_card), Some(tgt_card)) = (frame.initiator_card, frame.target_card)
            else {
                state.stack.pop();
                return false;
            };
            frame.stage = PindianStage::CompareAndResolve;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Pindian(frame);
            }
            // Simultaneously move both secretly chosen cards into ProcessingZone with MoveReason::Pindian
            // (triggers BeforeCardsMove / AfterCardsMove "lost hand", NEVER MoveReason::Discard!).
            push_move_cards(
                state,
                &[
                    (init_card, Zone::ProcessingZone, None),
                    (tgt_card, Zone::ProcessingZone, None),
                ],
                MoveReason::Pindian,
                Some(frame.initiator),
            );
            false
        }
        PindianStage::CompareAndResolve => {
            let (Some(init_card), Some(tgt_card)) = (frame.initiator_card, frame.target_card)
            else {
                state.stack.pop();
                return false;
            };
            let init_rank = card_def(init_card).rank;
            let tgt_rank = card_def(tgt_card).rank;
            // K(13) > ... > A(1), ignoring suit; strict greater wins, tie counts as initiator loss.
            let initiator_won = init_rank > tgt_rank;
            sink.emit(GameEvent::PindianResult {
                initiator: frame.initiator,
                target: frame.target,
                initiator_card: init_card,
                initiator_rank: init_rank,
                target_card: tgt_card,
                target_rank: tgt_rank,
                initiator_won,
            });
            frame.stage = PindianStage::Cleanup;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Pindian(frame);
            }
            false
        }
        PindianStage::Cleanup => {
            let init_card = frame.initiator_card;
            let tgt_card = frame.target_card;
            state.stack.pop();
            if let (Some(ic), Some(tc)) = (init_card, tgt_card) {
                let init_rank = card_def(ic).rank;
                let tgt_rank = card_def(tc).rank;
                deliver_return_to_parent(
                    state,
                    FrameReturn::Pindian(PindianOutcome {
                        initiator: frame.initiator,
                        target: frame.target,
                        initiator_card: ic,
                        initiator_rank: init_rank,
                        target_card: tc,
                        target_rank: tgt_rank,
                        initiator_won: init_rank > tgt_rank,
                    }),
                    sink,
                );
            }
            let mut moves = Vec::with_capacity(2);
            if let Some(c) = init_card
                && state.zones.zone_of(c) == Zone::ProcessingZone
            {
                moves.push((c, Zone::DiscardPile, None));
            }
            if let Some(c) = tgt_card
                && state.zones.zone_of(c) == Zone::ProcessingZone
            {
                moves.push((c, Zone::DiscardPile, None));
            }
            if !moves.is_empty() {
                push_move_cards(state, &moves, MoveReason::Pindian, None);
            }
            false
        }
    }
}

/// Build the `PromptKind` owned by the awaiting `SingleTrickFrame` (`FireAttack`).
pub(crate) fn single_trick_prompt(
    state: &GameState,
    frame: &SingleTrickFrame,
) -> Option<PromptKind> {
    match frame.stage {
        SingleTrickStage::FireAttackAwaitShow => Some(PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            selectable_cards: state.zones.hand(frame.target).to_vec(),
            reason: SelectCardsReason::FireAttackShow,
            is_combinatorial: false,
        }),
        SingleTrickStage::FireAttackAwaitDiscard { shown_suit } => {
            let selectable_cards: Vec<CardId> = state
                .zones
                .hand(frame.user)
                .iter()
                .copied()
                .filter(|&c| card_def(c).suit == shown_suit)
                .collect();
            Some(PromptKind::SelectCards {
                min_count: 1,
                max_count: 1,
                allow_pass: true,
                selectable_cards,
                reason: SelectCardsReason::FireAttackDiscard,
                is_combinatorial: false,
            })
        }
        _ => None,
    }
}

pub(crate) fn single_trick_prompt_label(frame: &SingleTrickFrame) -> Option<&'static str> {
    match frame.stage {
        SingleTrickStage::FireAttackAwaitShow | SingleTrickStage::FireAttackAwaitDiscard { .. } => {
            Some("SelectCards")
        }
        _ => None,
    }
}

/// Build the `PromptKind::SelectCards` owned by the awaiting `PindianFrame`.
pub(crate) fn pindian_prompt(state: &GameState, seat: Seat) -> PromptKind {
    PromptKind::SelectCards {
        min_count: 1,
        max_count: 1,
        allow_pass: false,
        selectable_cards: state.zones.hand(seat).to_vec(),
        reason: SelectCardsReason::Pindian,
        is_combinatorial: false,
    }
}

/// Record a secret card choice on the awaiting `PindianFrame` without moving or revealing it yet.
pub(crate) fn apply_pindian_card_choice(
    state: &mut GameState,
    seat: Seat,
    is_initiator: bool,
    card_id: CardId,
) {
    let Some(top) = state.stack.last_mut() else {
        return;
    };
    let Frame::Pindian(frame) = &mut top.frame else {
        return;
    };
    if is_initiator {
        debug_assert_eq!(seat, frame.initiator);
        frame.initiator_card = Some(card_id);
        frame.stage = PindianStage::PickTarget;
    } else {
        debug_assert_eq!(seat, frame.target);
        frame.target_card = Some(card_id);
        frame.stage = PindianStage::RevealMove;
    }
}
