//! Multi-target normal tricks (SavageAssault, ArcheryAttack, PeachGarden, AmazingGrace),
//! IronChain Use/Recast, and elemental Chained damage propagation (implemented in M1-5 / #25).

use crate::deck::card_def;
use crate::engine::combat::{
    push_damage, push_processing_cards_to_discard, push_propagated_damage,
};
use crate::engine::equip;
use crate::engine::judge::push_nullify_window;
use crate::engine::movement::{push_move_cards, reshuffle_discard_into_draw_pile};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{ActionError, PlayableCardHint, RespondKind};
use crate::queries::{alive_seats_in_order, is_valid_card_target};
use crate::skills::Timing;
use crate::state::{
    BasicEffectFrame, BasicEffectKind, ChainPropagateFrame, Frame, GameState, MultiTrickFrame,
    MultiTrickStage, PendingDecision, PendingDecisionKind, StackEntry, TriggerStage,
    TriggerWindowFrame,
};
use crate::types::{
    CardId, CardKind, CardPlay, DamageElement, FixedVec, MoveReason, SEAT_COUNT, Seat, Zone,
};

/// Returns `true` if `kind` is handled by `engine::tricks_multi`.
pub(crate) const fn is_multi_trick_kind(kind: CardKind) -> bool {
    matches!(
        kind,
        CardKind::SavageAssault
            | CardKind::ArcheryAttack
            | CardKind::PeachGarden
            | CardKind::AmazingGrace
            | CardKind::IronChain
    )
}

/// Pure uncached computation of playable multi-target tricks for `seat` during `Phase::Play`.
pub(crate) fn compute_playable_multi_tricks(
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
            CardKind::SavageAssault
            | CardKind::ArcheryAttack
            | CardKind::PeachGarden
            | CardKind::AmazingGrace => {
                let play = CardPlay::from_physical(card_id);
                let has_target = alive_seats_in_order(state, seat)
                    .iter()
                    .copied()
                    .any(|t| is_valid_card_target(state, seat, &play, t));
                if has_target {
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
            CardKind::IronChain => {
                let play = CardPlay::from_physical(card_id);
                let valid_targets: Vec<Seat> = alive_seats_in_order(state, seat)
                    .iter()
                    .copied()
                    .filter(|&t| is_valid_card_target(state, seat, &play, t))
                    .collect();
                let max_targets = valid_targets.len().min(2) as u8;
                hints.push(PlayableCardHint {
                    card_id,
                    min_targets: if max_targets > 0 { 1 } else { 0 },
                    max_targets,
                    valid_targets,
                    secondary_targets: Vec::new(),
                    can_recast: true,
                });
            }
            _ => {}
        }
    }

    hints
}

/// Validate a multi-target trick `Action::UseCard` submitted during `Phase::Play`.
pub(crate) fn validate_play_phase_multi_trick(
    state: &GameState,
    actor: Seat,
    card_id: CardId,
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
) -> Result<(), ActionError> {
    let def = card_def(card_id);
    if let Some(k) = as_card
        && k != def.kind
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "cannot treat {:?} as {k:?} without a conversion skill",
            def.kind
        )));
    }

    if recast {
        if def.kind != CardKind::IronChain {
            return Err(ActionError::InvalidCardSelection(
                "recast is only allowed for IronChain".into(),
            ));
        }
        if !targets.is_empty() {
            return Err(ActionError::InvalidTargetSelection(
                "IronChain Recast takes no targets".into(),
            ));
        }
        return Ok(());
    }

    let play = CardPlay::from_physical(card_id);
    match def.kind {
        CardKind::SavageAssault
        | CardKind::ArcheryAttack
        | CardKind::PeachGarden
        | CardKind::AmazingGrace => {
            if !targets.is_empty() {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} automatically determines its targets",
                    def.kind
                )));
            }
            let has_target = alive_seats_in_order(state, actor)
                .iter()
                .copied()
                .any(|t| is_valid_card_target(state, actor, &play, t));
            if !has_target {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "no valid targets for {:?}",
                    def.kind
                )));
            }
            Ok(())
        }
        CardKind::IronChain => {
            if targets.is_empty() || targets.len() > 2 {
                return Err(ActionError::InvalidTargetSelection(
                    "IronChain Use requires 1 or 2 targets".into(),
                ));
            }
            if targets.len() == 2 && targets[0] == targets[1] {
                return Err(ActionError::InvalidTargetSelection(
                    "IronChain targets must be distinct".into(),
                ));
            }
            for &t in targets {
                if !is_valid_card_target(state, actor, &play, t) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{t:?} is not a valid IronChain target"
                    )));
                }
            }
            Ok(())
        }
        _ => Err(ActionError::InvalidCardSelection(format!(
            "card {:?} is not a multi-target trick",
            def.kind
        ))),
    }
}

/// Apply a validated multi-target trick `Action::UseCard` in `Phase::Play`.
pub(crate) fn apply_play_phase_multi_trick<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    card_id: CardId,
    targets: &[Seat],
    recast: bool,
    sink: &mut S,
) {
    let play = CardPlay::from_physical(card_id);
    if recast && play.kind == CardKind::IronChain {
        apply_iron_chain_recast(state, actor, card_id, sink);
        return;
    }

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

    sink.emit(GameEvent::CardUsed {
        seat: user,
        kind: card_play.kind,
        cards: card_play.cards.as_slice().to_vec(),
        targets: ordered.as_slice().to_vec(),
    });

    state
        .stack
        .push(StackEntry::new(Frame::MultiTrick(MultiTrickFrame {
            user,
            card_play,
            targets: ordered,
            target_idx: 0,
            stage: MultiTrickStage::MoveToProcessing,
            current_target_nullified: false,
            cancel_current_target: false,
            eight_diagram_checked: false,
            amazing_grace_pool: FixedVec::new(),
        })));

    let moves: Vec<(CardId, Zone, Option<CardKind>)> = card_play
        .cards
        .iter()
        .copied()
        .filter(|&c| state.zones.zone_of(c) != Zone::ProcessingZone)
        .map(|c| (c, Zone::ProcessingZone, None))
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

/// Mutably access the active (topmost non-interrupted) `MultiTrickFrame` on the continuation stack.
pub fn active_multi_trick_frame_mut(state: &mut GameState) -> Option<&mut MultiTrickFrame> {
    for entry in state.stack.iter_mut().rev() {
        if entry.interrupted {
            continue;
        }
        if let Frame::MultiTrick(frame) = &mut entry.frame {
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
            frame.stage = if frame.card_play.kind == CardKind::AmazingGrace {
                MultiTrickStage::RevealAmazingGrace
            } else {
                MultiTrickStage::TargetConfirmed
            };
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::MultiTrick(frame);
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
            frame.eight_diagram_checked = false;
            frame.stage = MultiTrickStage::Nullify;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::MultiTrick(frame);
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
                    if frame.card_play.kind == CardKind::ArcheryAttack
                        && !frame.eight_diagram_checked
                        && equip::active_armor(state, target, false) == Some(CardKind::EightDiagram)
                    {
                        frame.eight_diagram_checked = true;
                        if let Some(slot) = state.stack.last_mut() {
                            slot.frame = Frame::MultiTrick(frame);
                        }
                        equip::push_eight_diagram(state, target, RespondKind::Respond);
                        return false;
                    }
                    let prompt_id = state.alloc_prompt_id();
                    state.pending = PendingDecision {
                        prompt_id,
                        seat: target,
                        kind: PendingDecisionKind::RespondMultiTrick {
                            trick_kind: frame.card_play.kind,
                            user: frame.user,
                            target,
                        },
                    };
                    true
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
                    let prompt_id = state.alloc_prompt_id();
                    state.pending = PendingDecision {
                        prompt_id,
                        seat: target,
                        kind: PendingDecisionKind::SelectAmazingGraceCard,
                    };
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

/// Apply `Action::Pass` or `Action::SubmitResponse` to an awaiting `SavageAssault` / `ArcheryAttack`.
pub(crate) fn apply_multi_trick_response<S: EventSink>(
    state: &mut GameState,
    target: Seat,
    cards: Option<Vec<CardId>>,
    skill_id: Option<crate::SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::MultiTrick(mut frame) = top.frame else {
        return;
    };

    let user = frame.user;
    let card_play = frame.card_play;

    // Advance to next target before pushing any child frame (Damage or Respond card cleanup).
    frame.target_idx = frame.target_idx.saturating_add(1);
    frame.stage = MultiTrickStage::TargetConfirmed;
    if let Some(slot) = state.stack.last_mut() {
        slot.frame = Frame::MultiTrick(frame);
    }

    match cards {
        None => {
            if state.players[target.index()].alive {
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
        Some(resp_cards) => {
            let resp_kind = if skill_id == Some(crate::SkillId::Spear) {
                sink.emit(GameEvent::SkillTriggered {
                    seat: target,
                    skill_id: crate::SkillId::Spear,
                    timing: Timing::CardUsing,
                });
                CardKind::Slash
            } else {
                card_def(resp_cards[0]).kind
            };
            sink.emit(GameEvent::CardResponded {
                seat: target,
                kind: resp_kind,
                cards: resp_cards.clone(),
            });
            let mut f_cards = FixedVec::new();
            for &c in &resp_cards {
                f_cards.push(c);
            }
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor: target,
                    target,
                    kind: BasicEffectKind::CleanupOnly,
                    cards: f_cards,
                })));
            let moves: Vec<(CardId, Zone, Option<CardKind>)> = resp_cards
                .into_iter()
                .map(|c| (c, Zone::ProcessingZone, None))
                .collect();
            push_move_cards(state, &moves, MoveReason::Respond, Some(target));
        }
    }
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
