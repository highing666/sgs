//! Single-target normal tricks (ExNihilo, Dismantlement, Snatch, Duel, Collateral, FireAttack)
//! and generic Pindian framework (M1-4 / #24).

use crate::deck::card_def;
use crate::engine::combat::{push_damage, push_processing_cards_to_discard, push_slash};
use crate::engine::judge::push_nullify_window;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::push_choose_zone_card_with_reason;
use crate::events::{EventSink, GameEvent};
use crate::protocol::{ActionError, ChooseZoneReason, CollateralTargetHint, PlayableCardHint};
use crate::queries::{
    alive_seats_in_order, in_attack_range, is_valid_card_target, seat_has_any_area_card,
};
use crate::skills::Timing;
use crate::state::{
    BasicEffectFrame, BasicEffectKind, Frame, GameState, PendingDecision, PendingDecisionKind,
    PindianFrame, PindianOutcome, PindianStage, SingleTrickFrame, SingleTrickStage, StackEntry,
    TriggerStage, TriggerWindowFrame,
};
use crate::types::{
    CardId, CardKind, CardPlay, DamageElement, EquipSlot, FixedVec, MoveReason, Seat, Zone,
};

pub(crate) fn is_single_target_trick(kind: CardKind) -> bool {
    matches!(
        kind,
        CardKind::ExNihilo
            | CardKind::Dismantlement
            | CardKind::Snatch
            | CardKind::Duel
            | CardKind::Collateral
            | CardKind::FireAttack
    )
}

/// Pure uncached computation of playable single-target normal tricks for `seat` during `Phase::Play`.
pub(crate) fn compute_playable_single_tricks(
    state: &GameState,
    seat: Seat,
) -> Vec<PlayableCardHint> {
    let mut hints = Vec::new();
    if !state.players[seat.index()].alive {
        return hints;
    }

    for &card_id in state.zones.hand(seat) {
        let def = card_def(card_id);
        let play = CardPlay::from_physical(card_id);
        match def.kind {
            CardKind::ExNihilo => {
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
            CardKind::Dismantlement | CardKind::Snatch | CardKind::Duel | CardKind::FireAttack => {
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
            CardKind::Collateral => {
                let mut valid_targets = Vec::new();
                let mut secondary_targets = Vec::new();
                for &armed in alive_seats_in_order(state, seat).iter() {
                    if !is_valid_card_target(state, seat, &play, armed) {
                        continue;
                    }
                    let slash_targets: Vec<Seat> = alive_seats_in_order(state, seat)
                        .iter()
                        .copied()
                        .filter(|&victim| in_attack_range(state, armed, victim))
                        .collect();
                    if !slash_targets.is_empty() {
                        valid_targets.push(armed);
                        secondary_targets.push(CollateralTargetHint {
                            weapon_holder: armed,
                            valid_slash_targets: slash_targets,
                        });
                    }
                }
                if !secondary_targets.is_empty() {
                    hints.push(PlayableCardHint {
                        card_id,
                        min_targets: 2,
                        max_targets: 2,
                        valid_targets,
                        secondary_targets,
                        can_recast: false,
                    });
                }
            }
            _ => {}
        }
    }

    hints
}

/// Validate a single-target normal trick used in `Phase::Play`.
pub(crate) fn validate_play_phase_single_trick(
    state: &GameState,
    actor: Seat,
    card_id: CardId,
    targets: &[Seat],
) -> Result<(), ActionError> {
    let def = card_def(card_id);
    let play = CardPlay::from_physical(card_id);
    match def.kind {
        CardKind::ExNihilo => {
            if !(targets.is_empty() || targets == [actor]) {
                return Err(ActionError::InvalidTargetSelection(
                    "ExNihilo only targets self".into(),
                ));
            }
            if !is_valid_card_target(state, actor, &play, actor) {
                return Err(ActionError::InvalidTargetSelection(
                    "actor cannot use ExNihilo".into(),
                ));
            }
            Ok(())
        }
        CardKind::Dismantlement | CardKind::Snatch | CardKind::Duel | CardKind::FireAttack => {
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
        CardKind::Collateral => {
            if targets.len() != 2 {
                return Err(ActionError::InvalidTargetSelection(
                    "Collateral requires 2 ordered targets [armed_seat, victim_seat]".into(),
                ));
            }
            let armed = targets[0];
            let victim = targets[1];
            if !is_valid_card_target(state, actor, &play, armed) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{armed:?} is not a valid armed Collateral target for {actor:?}"
                )));
            }
            if !in_attack_range(state, armed, victim) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{victim:?} is not in {armed:?}'s attack range"
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::InvalidCardSelection(format!(
            "card {:?} is not yet supported as a single-target trick",
            def.kind
        ))),
    }
}

/// Apply a validated single-target normal trick `UseCard` in `Phase::Play`.
pub(crate) fn apply_play_phase_single_trick<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    card_id: CardId,
    targets: &[Seat],
    sink: &mut S,
) {
    let play = CardPlay::from_physical(card_id);
    let (target, secondary_target, event_targets) = match play.kind {
        CardKind::ExNihilo => (actor, None, vec![actor]),
        _ => (targets[0], targets.get(1).copied(), targets.to_vec()),
    };

    sink.emit(GameEvent::CardUsed {
        seat: actor,
        kind: play.kind,
        cards: play.cards.as_slice().to_vec(),
        targets: event_targets,
    });

    state
        .stack
        .push(StackEntry::new(Frame::SingleTrick(SingleTrickFrame {
            user: actor,
            target,
            secondary_target,
            card_play: play,
            stage: SingleTrickStage::CardUsing,
            nullified: false,
            duel_slashes_required_by_target: 1,
            duel_slashes_required_by_user: 1,
        })));

    push_move_cards(
        state,
        &[(card_id, Zone::ProcessingZone, None)],
        MoveReason::Use,
        Some(actor),
    );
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
            false
        }
        SingleTrickStage::TargetSpecified => {
            frame.stage = SingleTrickStage::TargetConfirmed;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::TargetSpecified,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
            false
        }
        SingleTrickStage::TargetConfirmed => {
            frame.stage = SingleTrickStage::Nullify;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            state
                .stack
                .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
                    timing: Timing::TargetConfirmed,
                    origin_seat: state.active_turn_seat,
                    stage: TriggerStage::PreRefresh,
                    bucket_idx: 0,
                    seat_offset: 0,
                    resolved_mask: 0,
                    move_batch_idx: None,
                })));
            false
        }
        SingleTrickStage::Nullify => {
            frame.stage = SingleTrickStage::Resolve;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
            push_nullify_window(
                state,
                frame.card_play.kind,
                Some(frame.user),
                Some(frame.target),
            );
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
                    if seat_has_any_area_card(state, frame.target) {
                        push_choose_zone_card_with_reason(
                            state,
                            frame.user,
                            frame.target,
                            true,
                            true,
                            true,
                            Zone::DiscardPile,
                            MoveReason::Discard,
                            ChooseZoneReason::Dismantlement,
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
                        && seat_has_any_area_card(state, frame.target)
                    {
                        push_choose_zone_card_with_reason(
                            state,
                            frame.user,
                            frame.target,
                            true,
                            true,
                            true,
                            Zone::Hand(frame.user),
                            MoveReason::Obtain,
                            ChooseZoneReason::Snatch,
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
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: responder,
                kind: PendingDecisionKind::RespondDuelSlash { opponent },
            };
            true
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
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.target,
                kind: PendingDecisionKind::RespondCollateralSlash {
                    trick_user: frame.user,
                    victim_seat,
                },
            };
            true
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
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.target,
                kind: PendingDecisionKind::FireAttackShow {
                    trick_user: frame.user,
                },
            };
            true
        }
        SingleTrickStage::FireAttackAwaitDiscard { shown_suit } => {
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
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.user,
                kind: PendingDecisionKind::FireAttackDiscard {
                    target: frame.target,
                    required_suit: shown_suit,
                },
            };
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

/// Apply `Action::Pass` or `Action::SubmitResponse` (Slash) to an awaiting Duel `SingleTrickFrame`.
pub(crate) fn apply_duel_slash_response<S: EventSink>(
    state: &mut GameState,
    responder: Seat,
    cards: Option<Vec<CardId>>,
    skill_id: Option<crate::SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SingleTrick(mut frame) = top.frame else {
        return;
    };
    let SingleTrickStage::DuelAwaitSlash {
        responder: expected_responder,
        opponent,
        slashes_responded,
    } = frame.stage
    else {
        return;
    };
    debug_assert_eq!(responder, expected_responder);

    match cards {
        None => {
            frame.stage = SingleTrickStage::Cleanup;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }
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
        Some(slash_cards) => {
            let kind = if skill_id == Some(crate::SkillId::Spear) {
                sink.emit(GameEvent::SkillTriggered {
                    seat: responder,
                    skill_id: crate::SkillId::Spear,
                    timing: Timing::CardUsing,
                });
                CardKind::Slash
            } else {
                card_def(slash_cards[0]).kind
            };
            sink.emit(GameEvent::CardResponded {
                seat: responder,
                kind,
                cards: slash_cards.clone(),
            });
            frame.stage = SingleTrickStage::DuelAwaitSlash {
                responder,
                opponent,
                slashes_responded: slashes_responded.saturating_add(1),
            };
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SingleTrick(frame);
            }

            let mut f_cards = FixedVec::new();
            for &c in &slash_cards {
                f_cards.push(c);
            }
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor: responder,
                    target: responder,
                    kind: BasicEffectKind::CleanupOnly,
                    cards: f_cards,
                })));
            let moves: Vec<(CardId, Zone, Option<CardKind>)> = slash_cards
                .into_iter()
                .map(|c| (c, Zone::ProcessingZone, None))
                .collect();
            push_move_cards(state, &moves, MoveReason::Respond, Some(responder));
        }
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

/// Apply `Action::Pass` or `Action::SubmitResponse` (Use Slash) to an awaiting Collateral `SingleTrickFrame`.
pub(crate) fn apply_collateral_slash_response<S: EventSink>(
    state: &mut GameState,
    armed_seat: Seat,
    cards: Option<Vec<CardId>>,
    skill_id: Option<crate::SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SingleTrick(mut frame) = top.frame else {
        return;
    };
    if frame.stage != SingleTrickStage::CollateralAwaitSlash {
        return;
    }
    debug_assert_eq!(armed_seat, frame.target);

    frame.stage = SingleTrickStage::Cleanup;
    if let Some(slot) = state.stack.last_mut() {
        slot.frame = Frame::SingleTrick(frame);
    }

    match cards {
        None => {
            transfer_collateral_weapon(state, frame.user, armed_seat);
        }
        Some(slash_cards) => {
            if let Some(victim) = frame.secondary_target {
                let play = if skill_id == Some(crate::SkillId::Spear) {
                    sink.emit(GameEvent::SkillTriggered {
                        seat: armed_seat,
                        skill_id: crate::SkillId::Spear,
                        timing: Timing::CardUsing,
                    });
                    CardPlay::from_virtual(
                        CardKind::Slash,
                        &slash_cards,
                        Some(crate::SkillId::Spear),
                    )
                } else {
                    CardPlay::from_physical(slash_cards[0])
                };
                // Does NOT increment `slash_used_in_play` (Collateral-granted Slash).
                push_slash(state, armed_seat, play, &[victim], false, false, 1, sink);
            }
        }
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
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.initiator,
                kind: PendingDecisionKind::SelectPindianCard {
                    opponent: frame.target,
                    is_initiator: true,
                },
            };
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
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.target,
                kind: PendingDecisionKind::SelectPindianCard {
                    opponent: frame.initiator,
                    is_initiator: false,
                },
            };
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
            let outcome = PindianOutcome {
                initiator: frame.initiator,
                target: frame.target,
                initiator_card: init_card,
                initiator_rank: init_rank,
                target_card: tgt_card,
                target_rank: tgt_rank,
                initiator_won,
            };
            state.last_pindian_result = Some(outcome);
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
