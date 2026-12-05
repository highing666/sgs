//! Unified single-seat card-request continuation (`RequestCardFrame`).
//!
//! Absorbs physical Hand submission, `Virtual Card` conversion skills (e.g. `Spear`, future
//! `Wusheng`/`Longdan`), `EightDiagram` armor auto-check (for `Jink`), `Processing Zone` cleanup,
//! and explicit `FrameReturn::CardResponse(Option<CardPlay>)` delivery to the immediate parent frame.

use crate::engine::combat::push_slash;
use crate::engine::equip;
use crate::engine::movement::push_move_cards;
use crate::engine::{
    FrameReturn, SLASH_CARD_KINDS, deliver_return_to_parent, push_trigger_window_for,
};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{PromptKind, RespondKind};
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, Frame, GameState, LordChainFrame, LordChainStage,
    RequestCardFrame, RequestCardKind, RequestCardStage, StackEntry,
};
use crate::types::{
    CardId, CardKind, CardPlay, FixedVec, Kingdom, MoveReason, SEAT_COUNT, Seat, Zone,
};

/// Configuration for pushing a unified `RequestCardFrame`.
#[derive(Copy, Clone, Debug)]
pub(crate) struct CardRequest {
    pub responder: Seat,
    pub card_kind: RequestCardKind,
    pub respond_kind: RespondKind,
    pub source_seat: Option<Seat>,
    pub target_seat: Option<Seat>,
    pub ignore_armor: bool,
    pub auto_consume: bool,
    pub allow_lord_chain: bool,
}

/// Push a unified `RequestCardFrame` onto the continuation stack.
pub(crate) fn push_request_card(state: &mut GameState, req: CardRequest) {
    state
        .stack
        .push(StackEntry::new(Frame::RequestCard(RequestCardFrame {
            responder: req.responder,
            card_kind: req.card_kind,
            respond_kind: req.respond_kind,
            source_seat: req.source_seat,
            target_seat: req.target_seat,
            ignore_armor: req.ignore_armor,
            auto_consume: req.auto_consume,
            allow_lord_chain: req.allow_lord_chain,
            lord_chain_tried: false,
            stage: if req.allow_lord_chain {
                RequestCardStage::CheckLordChain
            } else {
                RequestCardStage::CheckArmor
            },
        })));
}

/// Push a reusable `LordChainFrame` (shared by `Hujia` and `Jijiang`, both reactive and PlayPhase).
#[allow(clippy::too_many_arguments)]
pub(crate) fn push_lord_chain(
    state: &mut GameState,
    skill_id: SkillId,
    lord: Seat,
    kingdom: Kingdom,
    card_kind: RequestCardKind,
    respond_kind: RespondKind,
    source_seat: Option<Seat>,
    target_seat: Option<Seat>,
    from_play_phase: bool,
    play_targets: &[Seat],
) {
    let mut targets = FixedVec::<Seat, 8>::new();
    for &t in play_targets {
        let _ = targets.try_push(t);
    }
    state
        .stack
        .push(StackEntry::new(Frame::LordChain(LordChainFrame {
            skill_id,
            lord,
            kingdom,
            card_kind,
            respond_kind,
            source_seat,
            target_seat,
            seat_offset: 1,
            from_play_phase,
            play_targets: targets,
            stage: if from_play_phase {
                LordChainStage::AskNext
            } else {
                LordChainStage::AskTrigger
            },
        })));
}

#[inline]
pub(crate) fn required_cards_slice(kind: RequestCardKind) -> &'static [CardKind] {
    match kind {
        RequestCardKind::Slash => &SLASH_CARD_KINDS,
        RequestCardKind::Jink => &[CardKind::Jink],
    }
}

/// Build the `PromptKind::RespondCard` owned by the awaiting `RequestCardFrame`.
pub(crate) fn request_card_prompt(frame: &RequestCardFrame) -> PromptKind {
    PromptKind::RespondCard {
        respond_kind: frame.respond_kind,
        required_cards: required_cards_slice(frame.card_kind).to_vec(),
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        nullify_ctx: None,
        dying_ctx: None,
        source_seat: frame.source_seat,
        target_seat: frame.target_seat,
    }
}

/// Advance the top `RequestCardFrame`. Returns `true` if awaiting a `RespondCard` decision.
pub(crate) fn step_request_card<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::RequestCard(mut frame) = top.frame else {
        return false;
    };

    if !state.players[frame.responder.index()].alive {
        state.stack.pop();
        deliver_return_to_parent(state, FrameReturn::CardResponse(None), sink);
        return false;
    }

    match frame.stage {
        RequestCardStage::CheckLordChain => {
            frame.stage = RequestCardStage::CheckArmor;
            if let Some((skill_id, kingdom)) =
                crate::engine::skills::lord_chain_skill_for_request(state, &frame)
            {
                frame.lord_chain_tried = true;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::RequestCard(frame);
                }
                push_lord_chain(
                    state,
                    skill_id,
                    frame.responder,
                    kingdom,
                    frame.card_kind,
                    frame.respond_kind,
                    frame.source_seat,
                    frame.target_seat,
                    false,
                    &[],
                );
                return false;
            }
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::RequestCard(frame);
            }
            false
        }
        RequestCardStage::CheckArmor => {
            frame.stage = RequestCardStage::AwaitCard;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::RequestCard(frame);
            }
            if frame.card_kind == RequestCardKind::Jink
                && matches!(frame.respond_kind, RespondKind::Use | RespondKind::Respond)
                && equip::active_armor(state, frame.responder, frame.ignore_armor)
                    == Some(CardKind::EightDiagram)
            {
                equip::push_eight_diagram(state, frame.responder, frame.respond_kind);
                return false;
            }
            state.open_decision(frame.responder);
            true
        }
        RequestCardStage::AwaitCard => {
            state.open_decision(frame.responder);
            true
        }
    }
}

/// Handle `FrameReturn::CardResponse` delivered from a child `LordChainFrame` to `RequestCardFrame`.
pub(crate) fn on_request_card_lord_chain<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    response: Option<CardPlay>,
    sink: &mut S,
) {
    let Some(play) = response else {
        // Lord declined or all allies passed -> stay on `RequestCardStage::CheckArmor` for fallback.
        return;
    };
    if !matches!(
        state.stack.as_slice().get(parent_idx).map(|e| &e.frame),
        Some(Frame::RequestCard(_))
    ) {
        return;
    }
    if parent_idx + 1 == state.stack.len() {
        state.stack.pop();
    } else {
        state.stack.as_mut_slice()[parent_idx].interrupted = true;
    }
    deliver_return_to_parent(state, FrameReturn::CardResponse(Some(play)), sink);
}

/// Advance the top `LordChainFrame`. Returns `true` if awaiting Lord's `ChooseTriggerSkill`.
pub(crate) fn step_lord_chain<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::LordChain(mut frame) = top.frame else {
        return false;
    };

    if !state.players[frame.lord.index()].alive {
        state.stack.pop();
        deliver_return_to_parent(state, FrameReturn::CardResponse(None), sink);
        return false;
    }

    match frame.stage {
        LordChainStage::AskTrigger => {
            state.open_decision(frame.lord);
            true
        }
        LordChainStage::AskNext => {
            while frame.seat_offset < SEAT_COUNT {
                let candidate = Seat((frame.lord.0 + frame.seat_offset) % SEAT_COUNT);
                frame.seat_offset += 1;
                if candidate == frame.lord {
                    continue;
                }
                let p = &state.players[candidate.index()];
                if p.alive && p.kingdom == frame.kingdom {
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::LordChain(frame);
                    }
                    let slash_use_chain = frame.card_kind == RequestCardKind::Slash
                        && (frame.from_play_phase || frame.respond_kind == RespondKind::Use);
                    push_request_card(
                        state,
                        CardRequest {
                            responder: candidate,
                            card_kind: frame.card_kind,
                            respond_kind: if slash_use_chain {
                                RespondKind::Respond
                            } else {
                                frame.respond_kind
                            },
                            source_seat: frame.source_seat,
                            target_seat: frame.target_seat,
                            ignore_armor: false,
                            auto_consume: !slash_use_chain,
                            allow_lord_chain: false,
                        },
                    );
                    return false;
                }
            }

            // All matching-kingdom allies passed.
            if frame.from_play_phase {
                state.players[frame.lord.index()].jijiang_locked_in_play = true;
            }
            state.stack.pop();
            deliver_return_to_parent(state, FrameReturn::CardResponse(None), sink);
            false
        }
    }
}

pub(crate) fn lord_chain_prompt(frame: &LordChainFrame) -> PromptKind {
    PromptKind::ChooseTriggerSkill {
        timing: Timing::CardUsing,
        options: vec![crate::engine::triggers::trigger_skill_option(
            frame.skill_id,
        )],
    }
}

pub(crate) fn apply_lord_chain_choice<S: EventSink>(
    state: &mut GameState,
    chosen: Option<SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::LordChain(mut frame) = top.frame else {
        return;
    };
    match chosen {
        Some(sid) if sid == frame.skill_id => {
            sink.emit(GameEvent::SkillTriggered {
                seat: frame.lord,
                skill_id: sid,
                timing: Timing::CardUsing,
            });
            frame.stage = LordChainStage::AskNext;
            frame.seat_offset = 1;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::LordChain(frame);
            }
        }
        _ => {
            state.stack.pop();
            deliver_return_to_parent(state, FrameReturn::CardResponse(None), sink);
        }
    }
}

/// Handle `FrameReturn::CardResponse` delivered from a child ally `RequestCardFrame` to `LordChainFrame`.
pub(crate) fn on_lord_chain_card_response<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    response: Option<CardPlay>,
    sink: &mut S,
) {
    let Some(play) = response else {
        // Ally passed -> stay in `LordChainStage::AskNext` to query remaining faction allies.
        return;
    };
    let Some(&entry) = state.stack.as_slice().get(parent_idx) else {
        return;
    };
    let Frame::LordChain(frame) = entry.frame else {
        return;
    };
    if parent_idx + 1 == state.stack.len() {
        state.stack.pop();
    } else {
        state.stack.as_mut_slice()[parent_idx].interrupted = true;
    }
    if frame.from_play_phase {
        state.players[frame.lord.index()].slash_used_in_play = state.players[frame.lord.index()]
            .slash_used_in_play
            .saturating_add(1);
        push_slash(
            state,
            frame.lord,
            play,
            frame.play_targets.as_slice(),
            false,
            false,
            1,
            sink,
        );
    } else {
        deliver_return_to_parent(state, FrameReturn::CardResponse(Some(play)), sink);
    }
}

/// Handle `FrameReturn::EightDiagram(succeeded)` delivered to an awaiting `RequestCardFrame`.
pub(crate) fn on_request_card_eight_diagram<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    succeeded: bool,
    sink: &mut S,
) {
    if !succeeded {
        // Stay on `RequestCardStage::AwaitCard` so the responder may play a physical/virtual Jink.
        return;
    }
    if !matches!(
        state.stack.as_slice().get(parent_idx).map(|e| &e.frame),
        Some(Frame::RequestCard(_))
    ) {
        return;
    }
    if parent_idx + 1 == state.stack.len() {
        state.stack.pop();
    } else {
        state.stack.as_mut_slice()[parent_idx].interrupted = true;
    }
    let play = CardPlay::from_virtual(CardKind::Jink, &[], Some(SkillId::EightDiagram));
    deliver_return_to_parent(state, FrameReturn::CardResponse(Some(play)), sink);
}

/// Apply `Action::Pass` or `Action::SubmitResponse` to the awaiting `RequestCardFrame`.
pub(crate) fn apply_request_card<S: EventSink>(
    state: &mut GameState,
    responder: Seat,
    cards: Option<Vec<CardId>>,
    skill_id: Option<SkillId>,
    sink: &mut S,
) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::RequestCard(frame) = entry.frame else {
        return;
    };

    let Some(submitted_cards) = cards else {
        deliver_return_to_parent(state, FrameReturn::CardResponse(None), sink);
        return;
    };

    let from_hand = submitted_cards
        .iter()
        .any(|&c| state.zones.zone_of(c) == Zone::Hand(responder));
    let (play, virtual_as) = if let Some(sid) = skill_id {
        sink.emit(GameEvent::SkillTriggered {
            seat: responder,
            skill_id: sid,
            timing: Timing::CardUsing,
        });
        let virtual_kind = match frame.card_kind {
            RequestCardKind::Slash => CardKind::Slash,
            RequestCardKind::Jink => CardKind::Jink,
        };
        (
            CardPlay::from_virtual(virtual_kind, &submitted_cards, Some(sid)),
            Some(virtual_kind),
        )
    } else {
        (CardPlay::from_physical(submitted_cards[0]), None)
    };

    if frame.auto_consume {
        match frame.respond_kind {
            RespondKind::Use => {
                let card_kind = frame.card_kind;
                let target_seat = frame.target_seat;
                sink.emit_with(|| {
                    let targets = match card_kind {
                        RequestCardKind::Slash => target_seat.into_iter().collect(),
                        RequestCardKind::Jink => Vec::new(),
                    };
                    GameEvent::CardUsed {
                        seat: responder,
                        kind: play.kind,
                        cards: submitted_cards.clone(),
                        targets,
                    }
                });
            }
            RespondKind::Respond | RespondKind::Discard => {
                sink.emit_with(|| GameEvent::CardResponded {
                    seat: responder,
                    kind: play.kind,
                    cards: submitted_cards.clone(),
                });
            }
        }
    } else if frame.respond_kind == RespondKind::Respond {
        sink.emit_with(|| GameEvent::CardResponded {
            seat: responder,
            kind: play.kind,
            cards: submitted_cards.clone(),
        });
    }

    deliver_return_to_parent(state, FrameReturn::CardResponse(Some(play)), sink);

    if frame.auto_consume {
        let mut f_cards = FixedVec::new();
        for &c in &submitted_cards {
            f_cards.push(c);
        }
        let move_reason = match frame.respond_kind {
            RespondKind::Use => MoveReason::Use,
            RespondKind::Respond => MoveReason::Respond,
            RespondKind::Discard => MoveReason::Discard,
        };
        let timing = match frame.respond_kind {
            RespondKind::Use => Timing::CardUsing,
            RespondKind::Respond | RespondKind::Discard => Timing::CardResponded,
        };
        state
            .stack
            .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                actor: responder,
                target: frame.target_seat.unwrap_or(responder),
                kind: BasicEffectKind::CleanupOnly,
                cards: f_cards,
                card_play: play,
                from_hand,
            })));
        let effect_idx = state.stack.len().checked_sub(1).map(|i| i as u8);
        push_trigger_window_for(state, timing, state.active_turn_seat, None, effect_idx);
        let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
        for c in submitted_cards {
            moves.push((c, Zone::ProcessingZone, virtual_as));
        }
        push_move_cards(state, moves.as_slice(), move_reason, Some(responder));
    } else if frame.respond_kind == RespondKind::Respond {
        // Non-auto-consume Respond (e.g. PlayPhase Jijiang Shu ally): fire `Timing::CardResponded`
        // for the responder without discarding the card that the parent `SlashFrame` will consume.
        state
            .stack
            .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                actor: responder,
                target: frame.target_seat.unwrap_or(responder),
                kind: BasicEffectKind::CleanupOnly,
                cards: FixedVec::new(),
                card_play: play,
                from_hand,
            })));
        let effect_idx = state.stack.len().checked_sub(1).map(|i| i as u8);
        push_trigger_window_for(
            state,
            Timing::CardResponded,
            state.active_turn_seat,
            None,
            effect_idx,
        );
    }
}
