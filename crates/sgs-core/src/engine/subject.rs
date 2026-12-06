//! Shared subject-frame stack-lookup helpers used by trigger scheduling, equipment triggers,
//! `General` skills, and `test-hooks`.

use crate::state::{
    BasicEffectFrame, DamageFrame, DeathFrame, DyingFrame, Frame, GameState, JudgeFrame,
    LoseHpFrame, MultiTrickFrame, PhaseFrame, SlashFrame,
};

#[inline]
pub(crate) fn subject_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&Frame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    (!entry.interrupted).then_some(&entry.frame)
}

#[inline]
pub(crate) fn subject_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut Frame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.as_mut_slice().get_mut(idx)?;
    (!entry.interrupted).then_some(&mut entry.frame)
}

#[inline]
pub(crate) fn subject_damage_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&DamageFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Damage(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_damage_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut DamageFrame> {
    match subject_frame_mut(state, subject_frame_idx) {
        Some(Frame::Damage(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_judge_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&JudgeFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Judge(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_death_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&DeathFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Death(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_phase_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&PhaseFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Phase(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_phase_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut PhaseFrame> {
    match subject_frame_mut(state, subject_frame_idx) {
        Some(Frame::Phase(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_slash_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&SlashFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Slash(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_slash_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut SlashFrame> {
    match subject_frame_mut(state, subject_frame_idx) {
        Some(Frame::Slash(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_multi_trick_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&MultiTrickFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::MultiTrick(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_multi_trick_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut MultiTrickFrame> {
    match subject_frame_mut(state, subject_frame_idx) {
        Some(Frame::MultiTrick(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_lose_hp_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&LoseHpFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::LoseHp(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_basic_effect_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&BasicEffectFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::BasicEffect(f)) => Some(f),
        _ => None,
    }
}

#[inline]
pub(crate) fn subject_dying_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&DyingFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Dying(f)) => Some(f),
        _ => None,
    }
}
