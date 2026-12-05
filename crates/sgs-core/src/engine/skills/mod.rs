//! Static declarative general skill dispatch across faction slice modules (ADR-0004).
//!
//! Pre-wired in M2-1 so parallel slices M2-2..M2-7 implement their assigned generals inside their
//! own module without colliding on core engine files.

pub(crate) mod qun;
pub(crate) mod shu_combat;
pub(crate) mod shu_strategy;
pub(crate) mod wei;
pub(crate) mod wei_rest;
pub(crate) mod wu_economy;
pub(crate) mod wu_offense;

use crate::deck::general_def;
use crate::engine::FrameReturn;
use crate::events::EventSink;
use crate::protocol::{Action, ActionError, PromptKind, RespondKind, UsableSkillHint};
use crate::skills::{
    SkillBucket, SkillId, Timing, limited_skill_bit, phase_once_skill_bit, skill_meta,
};
use crate::state::{
    BasicEffectFrame, DamageFrame, DeathFrame, DyingFrame, Frame, GameState, JudgeFrame,
    LoseHpFrame, MultiTrickFrame, PhaseFrame, RequestCardFrame, RequestCardKind, SkillActionFrame,
    SlashFrame, StackEntry,
};
use crate::types::{CardId, CardKind, CardPlay, EquipSlot, Kingdom, Role, SEAT_COUNT, Seat, Zone};

// =============================================================================
// Shared Skill Ownership & State Helpers
// =============================================================================

/// Pure check whether `seat` currently owns and may activate `skill_id`:
/// - `seat` is alive
/// - `skill_id` is either attached in `extra_skills` or bound to `seat`'s picked `General`
///   with `state.general_skills_enabled(seat)`
/// - `is_lord` requires `Role::Lord`
/// - `is_limited` requires unused bit in `limited_used_mask`
/// - non-`is_locked` General skills are blocked while `skills_sealed_until_turn_end` is true
pub(crate) fn seat_has_active_skill(state: &GameState, seat: Seat, skill_id: SkillId) -> bool {
    let p = &state.players[seat.index()];
    if !p.alive {
        return false;
    }
    let meta = skill_meta(skill_id);
    if meta.is_lord && p.role != Role::Lord {
        return false;
    }
    if meta.is_limited
        && let Some(bit) = limited_skill_bit(skill_id)
        && (p.limited_used_mask & bit) != 0
    {
        return false;
    }
    if p.skills_sealed_until_turn_end && meta.bucket == SkillBucket::General && !meta.is_locked {
        return false;
    }
    if p.extra_skills.contains(&skill_id) {
        return true;
    }
    state.general_skills_enabled(seat)
        && p.general_picked
        && general_def(p.general).skills.contains(&skill_id)
}

/// Find the alive `Role::Lord` seat currently possessing an active `skill_id` (for cross-seat Lord skills).
#[allow(dead_code)]
pub(crate) fn find_lord_with_skill(state: &GameState, skill_id: SkillId) -> Option<Seat> {
    for s in 0..SEAT_COUNT {
        let seat = Seat(s);
        if state.players[seat.index()].role == Role::Lord
            && seat_has_active_skill(state, seat, skill_id)
        {
            return Some(seat);
        }
    }
    None
}

#[allow(dead_code)]
pub(crate) fn mark_limited_skill_used(state: &mut GameState, seat: Seat, skill_id: SkillId) {
    if let Some(bit) = limited_skill_bit(skill_id) {
        state.players[seat.index()].limited_used_mask |= bit;
    }
}

#[allow(dead_code)]
pub(crate) fn is_phase_once_used(state: &GameState, seat: Seat, skill_id: SkillId) -> bool {
    phase_once_skill_bit(skill_id)
        .is_some_and(|bit| (state.players[seat.index()].phase_skill_used_mask & bit) != 0)
}

#[allow(dead_code)]
pub(crate) fn mark_phase_once_used(state: &mut GameState, seat: Seat, skill_id: SkillId) {
    if let Some(bit) = phase_once_skill_bit(skill_id) {
        state.players[seat.index()].phase_skill_used_mask |= bit;
    }
}

#[allow(dead_code)]
pub(crate) fn push_skill_action(state: &mut GameState, frame: SkillActionFrame) {
    state.stack.push(StackEntry::new(Frame::SkillAction(frame)));
}

#[inline]
pub(crate) fn is_hand_or_equip(state: &GameState, seat: Seat, card_id: CardId) -> bool {
    matches!(
        state.zones.zone_of(card_id),
        Zone::Hand(s) | Zone::EquipmentZone(s, _) if s == seat
    )
}

#[inline]
pub(crate) fn seat_has_hand_or_equip(state: &GameState, seat: Seat) -> bool {
    crate::engine::equip::seat_has_hand_or_equip(state, seat)
}

#[inline]
fn subject_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&Frame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    (!entry.interrupted).then_some(&entry.frame)
}

#[inline]
fn subject_frame_mut(state: &mut GameState, subject_frame_idx: Option<u8>) -> Option<&mut Frame> {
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

// =============================================================================
// Slice Ownership Routing
// =============================================================================

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SkillSlice {
    Wei,
    WeiRest,
    ShuCombat,
    ShuStrategy,
    WuOffense,
    WuEconomy,
    Qun,
    Other,
}

const fn skill_slice(skill_id: SkillId) -> SkillSlice {
    match skill_id {
        SkillId::Jianxiong | SkillId::Hujia | SkillId::Fankui | SkillId::Guicai => SkillSlice::Wei,
        SkillId::Tiandu
        | SkillId::Yiji
        | SkillId::Tuxi
        | SkillId::Qingguo
        | SkillId::Luoshen
        | SkillId::Quhu
        | SkillId::Jieming
        | SkillId::Xingshang
        | SkillId::Fangzhu
        | SkillId::Songwei
        | SkillId::Qiaobian => SkillSlice::WeiRest,
        SkillId::Rende
        | SkillId::Jijiang
        | SkillId::Wusheng
        | SkillId::Yijue
        | SkillId::Paoxiao
        | SkillId::Longdan
        | SkillId::Yajiao
        | SkillId::Mashu
        | SkillId::Tieqi => SkillSlice::ShuCombat,
        SkillId::Guanxing
        | SkillId::Kongcheng
        | SkillId::Jizhi
        | SkillId::Qicai
        | SkillId::Bazhen
        | SkillId::Huoji
        | SkillId::Kanpo
        | SkillId::Lianhuan
        | SkillId::Niepan => SkillSlice::ShuStrategy,
        SkillId::Zhiheng
        | SkillId::Jiuyuan
        | SkillId::Qixi
        | SkillId::Fenwei
        | SkillId::Kurou
        | SkillId::Zhaxiang
        | SkillId::Yingzi
        | SkillId::Fanjian
        | SkillId::Guose
        | SkillId::Liuli => SkillSlice::WuOffense,
        SkillId::Qianxun
        | SkillId::Lianying
        | SkillId::Jieyin
        | SkillId::Xiaoji
        | SkillId::Haoshi
        | SkillId::Dimeng
        | SkillId::Tianyi => SkillSlice::WuEconomy,
        SkillId::Jijiu
        | SkillId::Qingnang
        | SkillId::Wushuang
        | SkillId::Liyu
        | SkillId::Lijian
        | SkillId::Biyue
        | SkillId::Luanji
        | SkillId::Xueyi
        | SkillId::Leiji
        | SkillId::Guidao
        | SkillId::Huangtian
        | SkillId::Wansha
        | SkillId::Luanwu
        | SkillId::Weimu => SkillSlice::Qun,
        _ => SkillSlice::Other,
    }
}

// =============================================================================
// 1. TriggerWindow Dispatch
// =============================================================================

pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    match skill_slice(skill_id) {
        SkillSlice::Wei => wei::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::WeiRest => wei_rest::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::ShuCombat => shu_combat::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::ShuStrategy => shu_strategy::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::WuOffense => wu_offense::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::WuEconomy => wu_economy::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::Qun => qun::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::Other => false,
    }
}

pub(crate) fn trigger_max_repeats(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> u8 {
    match skill_slice(skill_id) {
        SkillSlice::Wei => wei::trigger_max_repeats(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::WeiRest => wei_rest::trigger_max_repeats(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::ShuCombat => shu_combat::trigger_max_repeats(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::ShuStrategy => shu_strategy::trigger_max_repeats(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::WuOffense => wu_offense::trigger_max_repeats(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::WuEconomy => wu_economy::trigger_max_repeats(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::Qun => qun::trigger_max_repeats(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillSlice::Other => 1,
    }
}

pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
    sink: &mut S,
) {
    match skill_slice(skill_id) {
        SkillSlice::Wei => wei::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillSlice::WeiRest => wei_rest::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillSlice::ShuCombat => shu_combat::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillSlice::ShuStrategy => shu_strategy::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillSlice::WuOffense => wu_offense::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillSlice::WuEconomy => wu_economy::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillSlice::Qun => qun::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillSlice::Other => {}
    }
}

// =============================================================================
// 2. Lord Faction Response Chain Discovery (`Hujia` / `Jijiang`)
// =============================================================================

pub(crate) fn lord_chain_skill_for_request(
    state: &GameState,
    frame: &RequestCardFrame,
) -> Option<(SkillId, Kingdom)> {
    if !frame.allow_lord_chain || frame.lord_chain_tried {
        return None;
    }
    if !matches!(frame.respond_kind, RespondKind::Use | RespondKind::Respond) {
        return None;
    }
    match frame.card_kind {
        RequestCardKind::Jink => wei::lord_chain_skill_for_request(state, frame),
        RequestCardKind::Slash => shu_combat::lord_chain_skill_for_request(state, frame),
    }
}

// =============================================================================
// 3. General Virtual Card Conversions (`PlayPhase` & `RespondCard`)
// =============================================================================

pub(crate) fn collect_general_conversion_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    wei_rest::collect_conversion_hints(state, seat, hints);
    shu_combat::collect_conversion_hints(state, seat, hints);
    shu_strategy::collect_conversion_hints(state, seat, hints);
    wu_offense::collect_conversion_hints(state, seat, hints);
    qun::collect_conversion_hints(state, seat, hints);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_general_conversion_use(
    state: &GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
) -> Option<Result<(), ActionError>> {
    match skill_slice(skill_id) {
        SkillSlice::WeiRest => wei_rest::validate_conversion_use(
            state, actor, skill_id, cards, targets, as_card, recast,
        ),
        SkillSlice::ShuCombat => shu_combat::validate_conversion_use(
            state, actor, skill_id, cards, targets, as_card, recast,
        ),
        SkillSlice::ShuStrategy => shu_strategy::validate_conversion_use(
            state, actor, skill_id, cards, targets, as_card, recast,
        ),
        SkillSlice::WuOffense => wu_offense::validate_conversion_use(
            state, actor, skill_id, cards, targets, as_card, recast,
        ),
        SkillSlice::Qun => {
            qun::validate_conversion_use(state, actor, skill_id, cards, targets, as_card, recast)
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_general_conversion_use<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    recast: bool,
    sink: &mut S,
) -> bool {
    match skill_slice(skill_id) {
        SkillSlice::WeiRest => {
            wei_rest::apply_conversion_use(state, actor, skill_id, cards, targets, recast, sink)
        }
        SkillSlice::ShuCombat => {
            shu_combat::apply_conversion_use(state, actor, skill_id, cards, targets, recast, sink)
        }
        SkillSlice::ShuStrategy => {
            shu_strategy::apply_conversion_use(state, actor, skill_id, cards, targets, recast, sink)
        }
        SkillSlice::WuOffense => {
            wu_offense::apply_conversion_use(state, actor, skill_id, cards, targets, recast, sink)
        }
        SkillSlice::Qun => {
            qun::apply_conversion_use(state, actor, skill_id, cards, targets, recast, sink)
        }
        _ => false,
    }
}

pub(crate) fn enumerate_general_conversion_play(
    state: &GameState,
    seat: Seat,
    out: &mut Vec<Action>,
) {
    wei_rest::enumerate_conversion_play(state, seat, out);
    shu_combat::enumerate_conversion_play(state, seat, out);
    shu_strategy::enumerate_conversion_play(state, seat, out);
    wu_offense::enumerate_conversion_play(state, seat, out);
    qun::enumerate_conversion_play(state, seat, out);
}

pub(crate) fn validate_general_conversion_response(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    cards: &[CardId],
    as_card: Option<CardKind>,
) -> Option<Result<(), ActionError>> {
    match skill_slice(skill_id) {
        SkillSlice::WeiRest => wei_rest::validate_conversion_response(
            state,
            seat,
            skill_id,
            respond_kind,
            required_cards,
            cards,
            as_card,
        ),
        SkillSlice::ShuCombat => shu_combat::validate_conversion_response(
            state,
            seat,
            skill_id,
            respond_kind,
            required_cards,
            cards,
            as_card,
        ),
        SkillSlice::ShuStrategy => shu_strategy::validate_conversion_response(
            state,
            seat,
            skill_id,
            respond_kind,
            required_cards,
            cards,
            as_card,
        ),
        SkillSlice::WuOffense => wu_offense::validate_conversion_response(
            state,
            seat,
            skill_id,
            respond_kind,
            required_cards,
            cards,
            as_card,
        ),
        SkillSlice::Qun => qun::validate_conversion_response(
            state,
            seat,
            skill_id,
            respond_kind,
            required_cards,
            cards,
            as_card,
        ),
        _ => None,
    }
}

pub(crate) fn enumerate_general_conversion_response(
    state: &GameState,
    seat: Seat,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    out: &mut Vec<Action>,
) {
    wei_rest::enumerate_conversion_response(state, seat, respond_kind, required_cards, out);
    shu_combat::enumerate_conversion_response(state, seat, respond_kind, required_cards, out);
    shu_strategy::enumerate_conversion_response(state, seat, respond_kind, required_cards, out);
    wu_offense::enumerate_conversion_response(state, seat, respond_kind, required_cards, out);
    qun::enumerate_conversion_response(state, seat, respond_kind, required_cards, out);
}

// =============================================================================
// 4. PlayPhase Active Skills (`Action::UseActiveSkill`)
// =============================================================================

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    wei_rest::collect_active_skill_hints(state, seat, hints);
    shu_combat::collect_active_skill_hints(state, seat, hints);
    wu_offense::collect_active_skill_hints(state, seat, hints);
    wu_economy::collect_active_skill_hints(state, seat, hints);
    qun::collect_active_skill_hints(state, seat, hints);
}

pub(crate) fn validate_active_skill(
    state: &GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Option<Result<(), ActionError>> {
    match skill_slice(skill_id) {
        SkillSlice::WeiRest => {
            wei_rest::validate_active_skill(state, actor, skill_id, cards, targets, option)
        }
        SkillSlice::ShuCombat => {
            shu_combat::validate_active_skill(state, actor, skill_id, cards, targets, option)
        }
        SkillSlice::WuOffense => {
            wu_offense::validate_active_skill(state, actor, skill_id, cards, targets, option)
        }
        SkillSlice::WuEconomy => {
            wu_economy::validate_active_skill(state, actor, skill_id, cards, targets, option)
        }
        SkillSlice::Qun => {
            qun::validate_active_skill(state, actor, skill_id, cards, targets, option)
        }
        _ => None,
    }
}

pub(crate) fn apply_active_skill<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_slice(skill_id) {
        SkillSlice::WeiRest => {
            wei_rest::apply_active_skill(state, actor, skill_id, cards, targets, option, sink)
        }
        SkillSlice::ShuCombat => {
            shu_combat::apply_active_skill(state, actor, skill_id, cards, targets, option, sink)
        }
        SkillSlice::WuOffense => {
            wu_offense::apply_active_skill(state, actor, skill_id, cards, targets, option, sink)
        }
        SkillSlice::WuEconomy => {
            wu_economy::apply_active_skill(state, actor, skill_id, cards, targets, option, sink)
        }
        SkillSlice::Qun => {
            qun::apply_active_skill(state, actor, skill_id, cards, targets, option, sink)
        }
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    wei_rest::enumerate_active_skill_actions(state, seat, out);
    shu_combat::enumerate_active_skill_actions(state, seat, out);
    wu_offense::enumerate_active_skill_actions(state, seat, out);
    wu_economy::enumerate_active_skill_actions(state, seat, out);
    qun::enumerate_active_skill_actions(state, seat, out);
}

// =============================================================================
// 5. `SkillActionFrame` Multi-Step Continuation Dispatch
// =============================================================================

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SkillAction(frame) = top.frame else {
        return false;
    };
    match skill_slice(frame.skill_id) {
        SkillSlice::Wei => wei::step_skill_action(state, sink),
        SkillSlice::WeiRest => wei_rest::step_skill_action(state, sink),
        SkillSlice::ShuCombat => shu_combat::step_skill_action(state, sink),
        SkillSlice::ShuStrategy => shu_strategy::step_skill_action(state, sink),
        SkillSlice::WuOffense => wu_offense::step_skill_action(state, sink),
        SkillSlice::WuEconomy => wu_economy::step_skill_action(state, sink),
        SkillSlice::Qun => qun::step_skill_action(state, sink),
        SkillSlice::Other => {
            state.stack.pop();
            false
        }
    }
}

pub(crate) fn skill_action_prompt(
    state: &GameState,
    frame: &SkillActionFrame,
) -> Option<PromptKind> {
    match skill_slice(frame.skill_id) {
        SkillSlice::Wei => wei::skill_action_prompt(state, frame),
        SkillSlice::WeiRest => wei_rest::skill_action_prompt(state, frame),
        SkillSlice::ShuCombat => shu_combat::skill_action_prompt(state, frame),
        SkillSlice::ShuStrategy => shu_strategy::skill_action_prompt(state, frame),
        SkillSlice::WuOffense => wu_offense::skill_action_prompt(state, frame),
        SkillSlice::WuEconomy => wu_economy::skill_action_prompt(state, frame),
        SkillSlice::Qun => qun::skill_action_prompt(state, frame),
        SkillSlice::Other => None,
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match skill_slice(frame.skill_id) {
        SkillSlice::Wei => wei::skill_action_prompt_label(frame),
        SkillSlice::WeiRest => wei_rest::skill_action_prompt_label(frame),
        SkillSlice::ShuCombat => shu_combat::skill_action_prompt_label(frame),
        SkillSlice::ShuStrategy => shu_strategy::skill_action_prompt_label(frame),
        SkillSlice::WuOffense => wu_offense::skill_action_prompt_label(frame),
        SkillSlice::WuEconomy => wu_economy::skill_action_prompt_label(frame),
        SkillSlice::Qun => qun::skill_action_prompt_label(frame),
        SkillSlice::Other => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match skill_slice(frame.skill_id) {
        SkillSlice::Wei => wei::validate_skill_action(state, frame, action),
        SkillSlice::WeiRest => wei_rest::validate_skill_action(state, frame, action),
        SkillSlice::ShuCombat => shu_combat::validate_skill_action(state, frame, action),
        SkillSlice::ShuStrategy => shu_strategy::validate_skill_action(state, frame, action),
        SkillSlice::WuOffense => wu_offense::validate_skill_action(state, frame, action),
        SkillSlice::WuEconomy => wu_economy::validate_skill_action(state, frame, action),
        SkillSlice::Qun => qun::validate_skill_action(state, frame, action),
        SkillSlice::Other => Err(ActionError::NoActivePrompt),
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    action: Action,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SkillAction(frame) = top.frame else {
        return;
    };
    match skill_slice(frame.skill_id) {
        SkillSlice::Wei => wei::apply_skill_action(state, actor, action, sink),
        SkillSlice::WeiRest => wei_rest::apply_skill_action(state, actor, action, sink),
        SkillSlice::ShuCombat => shu_combat::apply_skill_action(state, actor, action, sink),
        SkillSlice::ShuStrategy => shu_strategy::apply_skill_action(state, actor, action, sink),
        SkillSlice::WuOffense => wu_offense::apply_skill_action(state, actor, action, sink),
        SkillSlice::WuEconomy => wu_economy::apply_skill_action(state, actor, action, sink),
        SkillSlice::Qun => qun::apply_skill_action(state, actor, action, sink),
        SkillSlice::Other => {
            state.stack.pop();
        }
    }
}

pub(crate) fn on_skill_action_return<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    ret: FrameReturn,
    sink: &mut S,
) {
    let Some(Frame::SkillAction(frame)) = state.stack.as_slice().get(parent_idx).map(|e| e.frame)
    else {
        return;
    };
    match skill_slice(frame.skill_id) {
        SkillSlice::Wei => wei::on_skill_action_return(state, parent_idx, ret, sink),
        SkillSlice::WeiRest => wei_rest::on_skill_action_return(state, parent_idx, ret, sink),
        SkillSlice::ShuCombat => shu_combat::on_skill_action_return(state, parent_idx, ret, sink),
        SkillSlice::ShuStrategy => {
            shu_strategy::on_skill_action_return(state, parent_idx, ret, sink)
        }
        SkillSlice::WuOffense => wu_offense::on_skill_action_return(state, parent_idx, ret, sink),
        SkillSlice::WuEconomy => wu_economy::on_skill_action_return(state, parent_idx, ret, sink),
        SkillSlice::Qun => qun::on_skill_action_return(state, parent_idx, ret, sink),
        SkillSlice::Other => {}
    }
}

pub(crate) fn cleanup_skill_action<S: EventSink>(
    state: &mut GameState,
    frame: SkillActionFrame,
    sink: &mut S,
) {
    match skill_slice(frame.skill_id) {
        SkillSlice::WeiRest => wei_rest::cleanup_skill_action(state, frame, sink),
        SkillSlice::ShuCombat => shu_combat::cleanup_skill_action(state, frame, sink),
        SkillSlice::ShuStrategy => shu_strategy::cleanup_skill_action(state, frame, sink),
        SkillSlice::WuOffense => wu_offense::cleanup_skill_action(state, frame, sink),
        SkillSlice::WuEconomy => wu_economy::cleanup_skill_action(state, frame, sink),
        SkillSlice::Qun => qun::cleanup_skill_action(state, frame, sink),
        _ => {}
    }
}

// =============================================================================
// 6. Passive Query & Rule Modifiers
// =============================================================================

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SlashLimitMod {
    Normal(u8),
    Unlimited,
    Banned,
}

pub(crate) fn distance_modifier(state: &GameState, from: Seat, to: Seat) -> i16 {
    shu_combat::distance_modifier(state, from, to)
}

pub(crate) fn hand_limit_base_override(state: &GameState, seat: Seat) -> Option<i16> {
    wu_offense::hand_limit_base_override(state, seat)
}

pub(crate) fn hand_limit_bonus(state: &GameState, seat: Seat) -> i16 {
    qun::hand_limit_bonus(state, seat)
}

pub(crate) fn slash_limit_modifier(state: &GameState, seat: Seat) -> SlashLimitMod {
    if wu_economy::is_slash_banned_this_turn(state, seat) {
        return SlashLimitMod::Banned;
    }
    if shu_combat::has_unlimited_slash(state, seat) {
        return SlashLimitMod::Unlimited;
    }
    let bonus = wu_offense::slash_quota_bonus(state, seat)
        .saturating_add(wu_economy::slash_quota_bonus(state, seat));
    SlashLimitMod::Normal(bonus)
}

pub(crate) fn slash_ignores_distance(state: &GameState, user: Seat, play: &CardPlay) -> bool {
    shu_combat::slash_ignores_distance(state, user, play)
        || wu_offense::slash_ignores_distance(state, user, play)
        || wu_economy::slash_ignores_distance(state, user, play)
}

pub(crate) fn slash_extra_targets(state: &GameState, user: Seat, play: &CardPlay) -> u8 {
    wu_economy::slash_extra_targets(state, user, play)
}

pub(crate) fn trick_ignores_distance(state: &GameState, user: Seat) -> bool {
    shu_strategy::trick_ignores_distance(state, user)
}

pub(crate) fn is_card_target_immune(
    state: &GameState,
    user: Seat,
    play: &CardPlay,
    target: Seat,
) -> bool {
    shu_strategy::is_card_target_immune(state, user, play, target)
        || qun::is_card_target_immune(state, user, play, target)
}

pub(crate) fn equip_protected_from_other_discard(
    state: &GameState,
    chooser: Seat,
    target: Seat,
    slot: EquipSlot,
) -> bool {
    shu_strategy::equip_protected_from_other_discard(state, chooser, target, slot)
}

pub(crate) fn virtual_armor(state: &GameState, seat: Seat, ignore_armor: bool) -> Option<CardKind> {
    shu_strategy::virtual_armor(state, seat, ignore_armor)
}

pub(crate) fn can_use_peach_in_dying(state: &GameState, actor: Seat, dying_seat: Seat) -> bool {
    qun::can_use_peach_in_dying(state, actor, dying_seat)
}

pub(crate) fn peach_heal_bonus(state: &GameState, actor: Seat, target: Seat) -> u8 {
    wu_offense::peach_heal_bonus(state, actor, target)
}

pub(crate) fn is_slash_undodgeable(
    state: &GameState,
    user: Seat,
    target: Seat,
    play: &CardPlay,
) -> bool {
    wu_offense::is_slash_undodgeable(state, user, target, play)
}

pub(crate) fn slash_jink_required(state: &GameState, user: Seat) -> u8 {
    qun::slash_jink_required(state, user)
}

pub(crate) fn duel_slashes_required(state: &GameState, opponent: Seat) -> u8 {
    qun::duel_slashes_required(state, opponent)
}

pub(crate) fn on_slash_dodged(state: &mut GameState, user: Seat) {
    shu_combat::on_slash_dodged(state, user);
}

pub(crate) fn slash_damage_bonus(
    state: &GameState,
    user: Seat,
    target: Seat,
    play: &CardPlay,
) -> u8 {
    shu_combat::slash_damage_bonus(state, user, target, play)
}

pub(crate) fn consume_paoxiao_damage_bonus(state: &mut GameState, source: Seat) -> u8 {
    shu_combat::consume_paoxiao_damage_bonus(state, source)
}
