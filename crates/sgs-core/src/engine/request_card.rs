//! Unified single-seat card-request continuation (`RequestCardFrame`).
//!
//! Absorbs physical Hand submission, `Virtual Card` conversion skills (e.g. `Spear`, future
//! `Wusheng`/`Longdan`), `EightDiagram` armor auto-check (for `Jink`), `Processing Zone` cleanup,
//! and explicit `FrameReturn::CardResponse(Option<CardPlay>)` delivery to the immediate parent frame.

use crate::engine::equip;
use crate::engine::movement::push_move_cards;
use crate::engine::{FrameReturn, SLASH_CARD_KINDS, deliver_return_to_parent};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{PromptKind, RespondKind};
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, Frame, GameState, RequestCardFrame, RequestCardKind,
    RequestCardStage, StackEntry,
};
use crate::types::{CardId, CardKind, CardPlay, FixedVec, MoveReason, Seat, Zone};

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
            stage: RequestCardStage::CheckArmor,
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
        state
            .stack
            .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                actor: responder,
                target: frame.target_seat.unwrap_or(responder),
                kind: BasicEffectKind::CleanupOnly,
                cards: f_cards,
            })));
        let mut moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
        for c in submitted_cards {
            moves.push((c, Zone::ProcessingZone, virtual_as));
        }
        push_move_cards(state, moves.as_slice(), move_reason, Some(responder));
    }
}
