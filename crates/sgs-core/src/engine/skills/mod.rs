//! Static declarative `General` skill dispatch across the 6 faction modules and consolidated
//! passive rule queries (ADR-0004).
//!
//! All `SkillId`-keyed hooks route directly via exhaustive static `match` (no `SkillSlice`
//! indirection, no wildcard catch-alls, and no dead no-op stubs in faction modules).

pub(crate) mod passive;
pub(crate) mod qun;
pub(crate) mod shu_combat;
pub(crate) mod shu_strategy;
pub(crate) mod wei;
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
    Frame, GameState, RequestCardFrame, RequestCardKind, SkillActionFrame, SkillActionState,
    StackEntry,
};
use crate::types::{CardId, FixedVec, Kingdom, Role, SEAT_COUNT, Seat, Zone};

pub(crate) use crate::engine::subject::{
    subject_basic_effect_frame, subject_damage_frame, subject_death_frame, subject_dying_frame,
    subject_frame, subject_judge_frame, subject_lose_hp_frame, subject_multi_trick_frame,
    subject_multi_trick_frame_mut, subject_phase_frame, subject_phase_frame_mut,
    subject_slash_frame, subject_slash_frame_mut,
};
pub(crate) use passive::{
    SlashLimitMod, can_use_peach_in_dying, consume_paoxiao_damage_bonus, distance_modifier,
    duel_slashes_required, equip_protected_from_other_discard, hand_limit_base_override,
    hand_limit_bonus, is_card_target_immune, is_slash_undodgeable, on_slash_dodged,
    peach_heal_bonus, slash_damage_bonus, slash_extra_targets, slash_ignores_distance,
    slash_jink_required, slash_limit_modifier, trick_ignores_distance, virtual_armor,
};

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

pub(crate) fn mark_limited_skill_used(state: &mut GameState, seat: Seat, skill_id: SkillId) {
    if let Some(bit) = limited_skill_bit(skill_id) {
        state.players[seat.index()].limited_used_mask |= bit;
    }
}

pub(crate) fn is_phase_once_used(state: &GameState, seat: Seat, skill_id: SkillId) -> bool {
    phase_once_skill_bit(skill_id)
        .is_some_and(|bit| (state.players[seat.index()].phase_skill_used_mask & bit) != 0)
}

pub(crate) fn mark_phase_once_used(state: &mut GameState, seat: Seat, skill_id: SkillId) {
    if let Some(bit) = phase_once_skill_bit(skill_id) {
        state.players[seat.index()].phase_skill_used_mask |= bit;
    }
}

pub(crate) fn push_skill_action(state: &mut GameState, frame: SkillActionFrame) {
    state.stack.push(StackEntry::new(Frame::SkillAction(frame)));
}

pub(crate) fn replace_top_skill_action(state: &mut GameState, frame: SkillActionFrame) {
    if let Some(slot) = state.stack.last_mut() {
        slot.frame = Frame::SkillAction(frame);
    }
}

#[inline]
pub(crate) fn is_hand_or_equip(state: &GameState, seat: Seat, card_id: CardId) -> bool {
    matches!(
        state.zones.zone_of(card_id),
        Zone::Hand(s) | Zone::EquipmentZone(s, _) if s == seat
    )
}

// =============================================================================
// Exhaustive Single-Hop Static `SkillId` Dispatch
// =============================================================================

/// Direct exhaustive static `match` over every `SkillId` variant (ADR-0004).
///
/// No intermediate enum and no `_ =>` wildcard: adding any `SkillId` variant or wiring any hook
/// forces explicit handling of every faction module at compile time.
macro_rules! dispatch_faction_skill {
    (
        $skill_id:expr,
        wei => $wei:expr,
        shu_combat => $shu_combat:expr,
        shu_strategy => $shu_strategy:expr,
        wu_offense => $wu_offense:expr,
        wu_economy => $wu_economy:expr,
        qun => $qun:expr,
        non_general => $non_general:expr $(,)?
    ) => {
        match $skill_id {
            SkillId::Jianxiong
            | SkillId::Hujia
            | SkillId::Fankui
            | SkillId::Guicai
            | SkillId::Tiandu
            | SkillId::Yiji
            | SkillId::Tuxi
            | SkillId::Qingguo
            | SkillId::Luoshen
            | SkillId::Quhu
            | SkillId::Jieming
            | SkillId::Xingshang
            | SkillId::Fangzhu
            | SkillId::Songwei
            | SkillId::Qiaobian => $wei,
            SkillId::Rende
            | SkillId::Jijiang
            | SkillId::Wusheng
            | SkillId::Yijue
            | SkillId::Paoxiao
            | SkillId::Longdan
            | SkillId::Yajiao
            | SkillId::Mashu
            | SkillId::Tieqi => $shu_combat,
            SkillId::Guanxing
            | SkillId::Kongcheng
            | SkillId::Jizhi
            | SkillId::Qicai
            | SkillId::Bazhen
            | SkillId::Huoji
            | SkillId::Kanpo
            | SkillId::Lianhuan
            | SkillId::Niepan => $shu_strategy,
            SkillId::Zhiheng
            | SkillId::Jiuyuan
            | SkillId::Qixi
            | SkillId::Fenwei
            | SkillId::Kurou
            | SkillId::Zhaxiang
            | SkillId::Yingzi
            | SkillId::Fanjian
            | SkillId::Guose
            | SkillId::Liuli => $wu_offense,
            SkillId::Qianxun
            | SkillId::Lianying
            | SkillId::Jieyin
            | SkillId::Xiaoji
            | SkillId::Haoshi
            | SkillId::Dimeng
            | SkillId::Tianyi => $wu_economy,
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
            | SkillId::Weimu => $qun,
            SkillId::None
            | SkillId::ZhugeCrossbow
            | SkillId::DoubleSwords
            | SkillId::QinggangSword
            | SkillId::Blade
            | SkillId::Spear
            | SkillId::Axe
            | SkillId::Halberd
            | SkillId::KylinBow
            | SkillId::IceSword
            | SkillId::GudingBlade
            | SkillId::Fan
            | SkillId::EightDiagram
            | SkillId::RenwangShield
            | SkillId::VineArmor
            | SkillId::SilverLion => $non_general,
            #[cfg(any(test, feature = "test-hooks"))]
            SkillId::HookInterceptBeforeMove
            | SkillId::HookLockedGeneralPrepare
            | SkillId::HookOptionalGeneralPrepare
            | SkillId::HookOptionalGeneralPrepareAlt
            | SkillId::HookOptionalEquipPrepare
            | SkillId::HookOptionalRulePrepare
            | SkillId::HookBeforeDamagePrevent
            | SkillId::HookDamageModifyPlusOne
            | SkillId::HookDamagedDrawOne
            | SkillId::HookBeforeDeathCaptureAll
            | SkillId::HookOptionalRetrialDiscard
            | SkillId::HookOptionalRetrialSwap
            | SkillId::HookOptionalJudgeResolvedCapture => $non_general,
        }
    };
}

// =============================================================================
// 1. TriggerWindow Dispatch
// =============================================================================

/// Collect cross-seat `General` trigger candidates available to `seat` at `timing`
/// (e.g., Wei seats triggering Cao Pi's `Lord Skill` `Songwei` on `Timing::JudgeResolved`).
pub(crate) fn collect_cross_seat_trigger_candidates(
    state: &GameState,
    seat: Seat,
    timing: Timing,
) -> FixedVec<SkillId, 3> {
    let mut out = FixedVec::new();
    wei::collect_cross_seat_trigger_candidates(state, seat, timing, &mut out);
    out
}

pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    dispatch_faction_skill!(
        skill_id,
        wei => wei::trigger_condition_met(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        shu_combat => shu_combat::trigger_condition_met(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        shu_strategy => shu_strategy::trigger_condition_met(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        wu_offense => wu_offense::trigger_condition_met(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        wu_economy => wu_economy::trigger_condition_met(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        qun => qun::trigger_condition_met(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        non_general => false,
    )
}

pub(crate) fn trigger_max_repeats(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> u8 {
    dispatch_faction_skill!(
        skill_id,
        wei => wei::trigger_max_repeats(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        shu_combat => 1,
        shu_strategy => 1,
        wu_offense => wu_offense::trigger_max_repeats(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        wu_economy => wu_economy::trigger_max_repeats(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx),
        qun => 1,
        non_general => 1,
    )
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
    dispatch_faction_skill!(
        skill_id,
        wei => wei::execute_trigger_skill(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx, sink),
        shu_combat => shu_combat::execute_trigger_skill(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx, sink),
        shu_strategy => shu_strategy::execute_trigger_skill(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx, sink),
        wu_offense => wu_offense::execute_trigger_skill(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx, sink),
        wu_economy => wu_economy::execute_trigger_skill(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx, sink),
        qun => qun::execute_trigger_skill(state, seat, skill_id, timing, move_batch_idx, subject_frame_idx, sink),
        non_general => {},
    )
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
// 3. PlayPhase Active Skills (`Action::UseActiveSkill`)
// =============================================================================

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    // All 5 factions with PlayPhase active skills (`shu_strategy` has only VIRTUAL_CONVERSIONS / triggers).
    wei::collect_active_skill_hints(state, seat, hints);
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
    dispatch_faction_skill!(
        skill_id,
        wei => wei::validate_active_skill(state, actor, skill_id, cards, targets, option),
        shu_combat => shu_combat::validate_active_skill(state, actor, skill_id, cards, targets, option),
        shu_strategy => None,
        wu_offense => wu_offense::validate_active_skill(state, actor, skill_id, cards, targets, option),
        wu_economy => wu_economy::validate_active_skill(state, actor, skill_id, cards, targets, option),
        qun => qun::validate_active_skill(state, actor, skill_id, cards, targets, option),
        non_general => None,
    )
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
    dispatch_faction_skill!(
        skill_id,
        wei => wei::apply_active_skill(state, actor, skill_id, cards, targets, option, sink),
        shu_combat => shu_combat::apply_active_skill(state, actor, skill_id, cards, targets, option, sink),
        shu_strategy => false,
        wu_offense => wu_offense::apply_active_skill(state, actor, skill_id, cards, targets, option, sink),
        wu_economy => wu_economy::apply_active_skill(state, actor, skill_id, cards, targets, option, sink),
        qun => qun::apply_active_skill(state, actor, skill_id, cards, targets, option, sink),
        non_general => false,
    )
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    // All 5 factions with PlayPhase active skills (`shu_strategy` has only VIRTUAL_CONVERSIONS / triggers).
    wei::enumerate_active_skill_actions(state, seat, out);
    shu_combat::enumerate_active_skill_actions(state, seat, out);
    wu_offense::enumerate_active_skill_actions(state, seat, out);
    wu_economy::enumerate_active_skill_actions(state, seat, out);
    qun::enumerate_active_skill_actions(state, seat, out);
}

// =============================================================================
// 4. `SkillActionFrame` Multi-Step Continuation Dispatch
// =============================================================================

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SkillAction(frame) = top.frame else {
        return false;
    };
    match frame.state {
        SkillActionState::Wei(st) => wei::step_skill_action(state, frame.owner, st),
        SkillActionState::ShuCombat(st) => shu_combat::step_skill_action(state, frame.owner, st),
        SkillActionState::ShuStrategy(st) => {
            shu_strategy::step_skill_action(state, frame.owner, st, sink)
        }
        SkillActionState::WuOffense(st) => wu_offense::step_skill_action(state, frame.owner, st),
        SkillActionState::WuEconomy(st) => {
            wu_economy::step_skill_action(state, frame.owner, st, sink)
        }
        SkillActionState::Qun(st) => qun::step_skill_action(state, frame.owner, st, sink),
    }
}

pub(crate) fn skill_action_prompt(
    state: &GameState,
    frame: &SkillActionFrame,
) -> Option<PromptKind> {
    match &frame.state {
        SkillActionState::Wei(st) => wei::skill_action_prompt(state, frame.owner, st),
        SkillActionState::ShuCombat(st) => shu_combat::skill_action_prompt(state, frame.owner, st),
        SkillActionState::ShuStrategy(st) => shu_strategy::skill_action_prompt(st),
        SkillActionState::WuOffense(st) => wu_offense::skill_action_prompt(state, frame.owner, st),
        SkillActionState::WuEconomy(st) => wu_economy::skill_action_prompt(state, frame.owner, st),
        SkillActionState::Qun(st) => qun::skill_action_prompt(state, frame.owner, st),
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match &frame.state {
        SkillActionState::Wei(st) => wei::skill_action_prompt_label(st),
        SkillActionState::ShuCombat(st) => shu_combat::skill_action_prompt_label(st),
        SkillActionState::ShuStrategy(st) => shu_strategy::skill_action_prompt_label(st),
        SkillActionState::WuOffense(st) => wu_offense::skill_action_prompt_label(st),
        SkillActionState::WuEconomy(st) => wu_economy::skill_action_prompt_label(st),
        SkillActionState::Qun(st) => qun::skill_action_prompt_label(st),
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match &frame.state {
        SkillActionState::Wei(st) => wei::validate_skill_action(state, frame.owner, st, action),
        SkillActionState::ShuCombat(st) => {
            shu_combat::validate_skill_action(state, frame.owner, st, action)
        }
        SkillActionState::ShuStrategy(st) => {
            shu_strategy::validate_skill_action(state, frame.owner, st, action)
        }
        SkillActionState::WuOffense(st) => {
            wu_offense::validate_skill_action(state, frame.owner, st, action)
        }
        SkillActionState::WuEconomy(st) => {
            wu_economy::validate_skill_action(state, frame.owner, st, action)
        }
        SkillActionState::Qun(st) => qun::validate_skill_action(state, frame.owner, st, action),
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
    match frame.state {
        SkillActionState::Wei(st) => {
            wei::apply_skill_action(state, actor, frame.owner, st, action, sink)
        }
        SkillActionState::ShuCombat(st) => {
            shu_combat::apply_skill_action(state, frame.owner, st, action, sink)
        }
        SkillActionState::ShuStrategy(st) => {
            shu_strategy::apply_skill_action(state, frame.owner, st, action, sink)
        }
        SkillActionState::WuOffense(st) => {
            wu_offense::apply_skill_action(state, frame.owner, st, action, sink)
        }
        SkillActionState::WuEconomy(st) => {
            wu_economy::apply_skill_action(state, frame.owner, st, action)
        }
        SkillActionState::Qun(st) => qun::apply_skill_action(state, frame.owner, st, action, sink),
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
    match frame.state {
        SkillActionState::Wei(st) => {
            wei::on_skill_action_return(state, parent_idx, frame.owner, st, ret)
        }
        SkillActionState::ShuCombat(st) => {
            shu_combat::on_skill_action_return(state, parent_idx, frame.owner, st, ret)
        }
        SkillActionState::ShuStrategy(_) | SkillActionState::WuOffense(_) => {}
        SkillActionState::WuEconomy(st) => {
            wu_economy::on_skill_action_return(state, frame.owner, st, ret)
        }
        SkillActionState::Qun(st) => {
            qun::on_skill_action_return(state, parent_idx, frame.owner, st, ret, sink)
        }
    }
}

pub(crate) fn cleanup_skill_action<S: EventSink>(
    state: &mut GameState,
    frame: SkillActionFrame,
    sink: &mut S,
) {
    if let SkillActionState::ShuCombat(st) = frame.state {
        shu_combat::cleanup_skill_action(state, st, sink);
    }
}
