//! M2-4 Shu strategy 4 generals stub (Zhugeliang, Huangyueying, Wolong Zhuge, Pangtong).

use crate::engine::FrameReturn;
use crate::events::EventSink;
use crate::protocol::{Action, ActionError, PromptKind, RespondKind, UsableSkillHint};
use crate::skills::{SkillId, Timing};
use crate::state::{GameState, SkillActionFrame};
use crate::types::{CardId, CardKind, CardPlay, EquipSlot, Seat};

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

pub(crate) fn trick_ignores_distance(_state: &GameState, _user: Seat) -> bool {
    false
}

pub(crate) fn is_card_target_immune(
    _state: &GameState,
    _user: Seat,
    _play: &CardPlay,
    _target: Seat,
) -> bool {
    false
}

pub(crate) fn equip_protected_from_other_discard(
    _state: &GameState,
    _chooser: Seat,
    _target: Seat,
    _slot: EquipSlot,
) -> bool {
    false
}

pub(crate) fn virtual_armor(
    _state: &GameState,
    _seat: Seat,
    _ignore_armor: bool,
) -> Option<CardKind> {
    None
}
