//! M2-1 Wei tracer-bullet generals: 界曹操 (Jianxiong, Hujia) & 界司马懿 (Fankui, Guicai).

use crate::engine::equip;
use crate::engine::judge::{can_seat_retrial, has_eligible_retrial_card, push_retrial_select};
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::skills::seat_has_active_skill;
use crate::engine::{ChooseZoneRequest, FrameReturn, push_choose_zone_card};
use crate::events::EventSink;
use crate::protocol::{Action, ActionError, ChooseZoneReason, PromptKind};
use crate::skills::{SkillId, Timing};
use crate::state::{
    DamageFrame, Frame, GameState, JudgeFrame, RequestCardFrame, RetrialMode, SkillActionFrame,
};
use crate::types::{CardId, CardKind, FixedVec, Kingdom, MoveReason, SEAT_COUNT, Seat, Zone};

#[inline]
fn subject_damage_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&DamageFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Damage(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_judge_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&JudgeFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Judge(f) => Some(f),
        _ => None,
    }
}

pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    match (skill_id, timing) {
        (SkillId::Jianxiong, Timing::Damaged) => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| dmg.target == seat)
        }
        (SkillId::Fankui, Timing::Damaged) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                dmg.target == seat
                    && dmg.source.is_some_and(|src| {
                        src != seat
                            && state.players[src.index()].alive
                            && equip::seat_has_hand_or_equip(state, src)
                    })
            }),
        (SkillId::Guicai, Timing::JudgeRetrial) => {
            subject_judge_frame(state, subject_frame_idx).is_some()
                && can_seat_retrial(state, seat)
                && has_eligible_retrial_card(state, seat, false, true)
        }
        _ => false,
    }
}

pub(crate) fn trigger_max_repeats(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> u8 {
    match (skill_id, timing) {
        (SkillId::Fankui, Timing::Damaged) => subject_damage_frame(state, subject_frame_idx)
            .filter(|dmg| dmg.target == seat)
            .map_or(1, |dmg| dmg.amount.max(1)),
        _ => 1,
    }
}

pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
    sink: &mut S,
) {
    match (skill_id, timing) {
        (SkillId::Jianxiong, Timing::Damaged) => {
            let mut obtain_moves: FixedVec<(CardId, Zone, Option<CardKind>), 4> = FixedVec::new();
            if let Some(dmg) = subject_damage_frame(state, subject_frame_idx)
                && let Some(cp) = dmg.from_card
            {
                for &card_id in cp.cards.iter() {
                    if state.zones.zone_of(card_id) == Zone::ProcessingZone {
                        let _ = obtain_moves.try_push((card_id, Zone::Hand(seat), None));
                    }
                }
            }
            // LIFO stack order: push draw first (runs second), then obtain moves (runs first).
            push_draw_cards(state, seat, 1, sink);
            if !obtain_moves.is_empty() {
                push_move_cards(
                    state,
                    obtain_moves.as_slice(),
                    MoveReason::Obtain,
                    Some(seat),
                );
            }
        }
        (SkillId::Fankui, Timing::Damaged) => {
            if let Some(dmg) = subject_damage_frame(state, subject_frame_idx)
                && let Some(src) = dmg.source
                && src != seat
                && state.players[src.index()].alive
                && equip::seat_has_hand_or_equip(state, src)
            {
                push_choose_zone_card(
                    state,
                    ChooseZoneRequest {
                        allow_hand: true,
                        allow_equip: true,
                        allow_judge: false,
                        reason: ChooseZoneReason::Fankui,
                        ..ChooseZoneRequest::new(seat, src, Zone::Hand(seat), MoveReason::Obtain)
                    },
                );
            }
        }
        (SkillId::Guicai, Timing::JudgeRetrial) => {
            push_retrial_select(state, seat, RetrialMode::ReplaceToDiscard, false, true);
        }
        _ => {}
    }
}

pub(crate) fn lord_chain_skill_for_request(
    state: &GameState,
    frame: &RequestCardFrame,
) -> Option<(SkillId, Kingdom)> {
    let lord = frame.responder;
    if !seat_has_active_skill(state, lord, SkillId::Hujia) {
        return None;
    }
    let has_wei_ally = (0..SEAT_COUNT).any(|s| {
        let seat = Seat(s);
        seat != lord
            && state.players[seat.index()].alive
            && state.players[seat.index()].kingdom == Kingdom::Wei
    });
    has_wei_ally.then_some((SkillId::Hujia, Kingdom::Wei))
}

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, _sink: &mut S) -> bool {
    state.stack.pop();
    false
}

pub(crate) fn skill_action_prompt(
    _state: &GameState,
    _frame: &SkillActionFrame,
) -> Option<PromptKind> {
    None
}

pub(crate) fn skill_action_prompt_label(_frame: &SkillActionFrame) -> Option<&'static str> {
    None
}

pub(crate) fn validate_skill_action(
    _state: &GameState,
    _frame: &SkillActionFrame,
    _action: &Action,
) -> Result<(), ActionError> {
    Err(ActionError::NoActivePrompt)
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    _actor: Seat,
    _action: Action,
    _sink: &mut S,
) {
    state.stack.pop();
}

pub(crate) fn on_skill_action_return<S: EventSink>(
    _state: &mut GameState,
    _parent_idx: usize,
    _ret: FrameReturn,
    _sink: &mut S,
) {
}
