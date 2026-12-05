//! M2-3 Shu combat 5 generals stub (Liubei, Guanyu, Zhangfei, Zhaoyun, Machao).

use crate::engine::FrameReturn;
use crate::events::EventSink;
use crate::protocol::{Action, ActionError, PromptKind, RespondKind, UsableSkillHint};
use crate::skills::{SkillId, Timing};
use crate::state::{GameState, RequestCardFrame, SkillActionFrame};
use crate::types::{CardId, CardKind, CardPlay, Kingdom, Seat};

pub(crate) fn trigger_condition_met(
    _state: &GameState,
    _seat: Seat,
    _skill_id: SkillId,
    _timing: Timing,
    _move_batch_idx: Option<u8>,
    _subject_frame_idx: Option<u8>,
) -> bool {
    false
}

pub(crate) fn trigger_max_repeats(
    _state: &GameState,
    _seat: Seat,
    _skill_id: SkillId,
    _timing: Timing,
    _move_batch_idx: Option<u8>,
    _subject_frame_idx: Option<u8>,
) -> u8 {
    1
}

pub(crate) fn execute_trigger_skill<S: EventSink>(
    _state: &mut GameState,
    _seat: Seat,
    _skill_id: SkillId,
    _timing: Timing,
    _move_batch_idx: Option<u8>,
    _subject_frame_idx: Option<u8>,
    _sink: &mut S,
) {
}

pub(crate) fn lord_chain_skill_for_request(
    _state: &GameState,
    _frame: &RequestCardFrame,
) -> Option<(SkillId, Kingdom)> {
    None
}

pub(crate) fn collect_conversion_hints(
    _state: &GameState,
    _seat: Seat,
    _hints: &mut Vec<UsableSkillHint>,
) {
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_conversion_use(
    _state: &GameState,
    _actor: Seat,
    _skill_id: SkillId,
    _cards: &[CardId],
    _targets: &[Seat],
    _as_card: Option<CardKind>,
    _recast: bool,
) -> Option<Result<(), ActionError>> {
    None
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_conversion_use<S: EventSink>(
    _state: &mut GameState,
    _actor: Seat,
    _skill_id: SkillId,
    _cards: Vec<CardId>,
    _targets: Vec<Seat>,
    _recast: bool,
    _sink: &mut S,
) -> bool {
    false
}

pub(crate) fn enumerate_conversion_play(_state: &GameState, _seat: Seat, _out: &mut Vec<Action>) {}

pub(crate) fn validate_conversion_response(
    _state: &GameState,
    _seat: Seat,
    _skill_id: SkillId,
    _respond_kind: RespondKind,
    _required_cards: &[CardKind],
    _cards: &[CardId],
    _as_card: Option<CardKind>,
) -> Option<Result<(), ActionError>> {
    None
}

pub(crate) fn enumerate_conversion_response(
    _state: &GameState,
    _seat: Seat,
    _respond_kind: RespondKind,
    _required_cards: &[CardKind],
    _out: &mut Vec<Action>,
) {
}

pub(crate) fn collect_active_skill_hints(
    _state: &GameState,
    _seat: Seat,
    _hints: &mut Vec<UsableSkillHint>,
) {
}

pub(crate) fn validate_active_skill(
    _state: &GameState,
    _actor: Seat,
    _skill_id: SkillId,
    _cards: &[CardId],
    _targets: &[Seat],
    _option: Option<u8>,
) -> Option<Result<(), ActionError>> {
    None
}

pub(crate) fn apply_active_skill<S: EventSink>(
    _state: &mut GameState,
    _actor: Seat,
    _skill_id: SkillId,
    _cards: Vec<CardId>,
    _targets: Vec<Seat>,
    _option: Option<u8>,
    _sink: &mut S,
) -> bool {
    false
}

pub(crate) fn enumerate_active_skill_actions(
    _state: &GameState,
    _seat: Seat,
    _out: &mut Vec<Action>,
) {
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

pub(crate) fn cleanup_skill_action<S: EventSink>(
    _state: &mut GameState,
    _frame: SkillActionFrame,
    _sink: &mut S,
) {
}

pub(crate) fn distance_modifier(_state: &GameState, _from: Seat, _to: Seat) -> i16 {
    0
}

pub(crate) fn has_unlimited_slash(_state: &GameState, _seat: Seat) -> bool {
    false
}

pub(crate) fn slash_ignores_distance(_state: &GameState, _user: Seat, _play: &CardPlay) -> bool {
    false
}

pub(crate) fn on_slash_dodged(_state: &mut GameState, _user: Seat) {}

pub(crate) fn consume_slash_damage_bonus(
    _state: &mut GameState,
    _user: Seat,
    _target: Seat,
    _play: &CardPlay,
) -> u8 {
    0
}
