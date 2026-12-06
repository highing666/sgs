//! Pure `Timing` trigger scheduler orchestrating `General > Equipment > Rule` bucket priority
//! across `Seat Order`.
//!
//! All `General` skill rules live in `engine/skills`, all `Equipment Zone` triggers live in
//! `engine/equip`, and all `Hook*` test implementations are isolated in `engine/test_hooks`.

use crate::deck::general_def;
use crate::events::{EventSink, GameEvent};
use crate::protocol::{PromptKind, SkillSource, TriggerSkillOption};
use crate::skills::{SkillBucket, SkillId, Timing, limited_skill_bit, skill_meta};
use crate::state::{Frame, GameState, StackEntry, TriggerStage, TriggerWindowFrame};
use crate::types::{FixedVec, Role, SEAT_COUNT, Seat};

const EXTRA_SKILL_SLOT_BASE: usize = 4;
const EQUIP_SLOT_BASE: usize = 8;
const CROSS_SEAT_SLOT_BASE: usize = 13;

/// Push a `TriggerWindowFrame` bound to the current top frame on `state.stack`.
pub(crate) fn push_trigger_window(
    state: &mut GameState,
    timing: Timing,
    origin_seat: Seat,
    move_batch_idx: Option<u8>,
) {
    let subject_frame_idx = state.stack.len().checked_sub(1).map(|i| i as u8);
    push_trigger_window_for(
        state,
        timing,
        origin_seat,
        move_batch_idx,
        subject_frame_idx,
    );
}

/// Push a `TriggerWindowFrame` explicitly bound to `subject_frame_idx`.
pub(crate) fn push_trigger_window_for(
    state: &mut GameState,
    timing: Timing,
    origin_seat: Seat,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) {
    state
        .stack
        .push(StackEntry::new(Frame::TriggerWindow(TriggerWindowFrame {
            timing,
            origin_seat,
            stage: TriggerStage::PreRefresh,
            bucket_idx: 0,
            seat_offset: 0,
            resolved_mask: 0,
            repeat_count: 0,
            move_batch_idx,
            subject_frame_idx,
        })));
}

/// Collect matching active skills for `(seat, timing, bucket)` that have not yet been resolved
/// in this `(bucket, seat)` scan:
/// - slots `0..4`: static `GENERALS[i].skills` (when `general_skills_enabled(seat) && general_picked`)
/// - slots `4..8`: `player.extra_skills`
/// - slots `8..13`: `Equipment Zone` candidates delegated to `engine::equip`
/// - slots `13..16`: cross-seat `General` trigger candidates delegated to `engine::skills`
///
/// Respects `Role::Lord` for `is_lord`, `limited_used_mask` for `is_limited`, and
/// `skills_sealed_until_turn_end` (seals non-locked General skills only).
fn collect_matching_skills(
    state: &GameState,
    seat: Seat,
    timing: Timing,
    bucket: SkillBucket,
    resolved_mask: u16,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> FixedVec<(usize, SkillId), 8> {
    let mut out = FixedVec::new();
    let player = &state.players[seat.index()];
    if !player.alive {
        return out;
    }

    let mut try_add = |slot_idx: usize, skill_id: SkillId, check_lord_owner: bool| {
        if slot_idx >= 16 || (resolved_mask & (1u16 << slot_idx)) != 0 {
            return;
        }
        let meta = skill_meta(skill_id);
        if meta.bucket != bucket || !meta.timings.contains(timing) {
            return;
        }
        if check_lord_owner && meta.is_lord && player.role != Role::Lord {
            return;
        }
        if meta.is_limited
            && let Some(bit) = limited_skill_bit(skill_id)
            && (player.limited_used_mask & bit) != 0
        {
            return;
        }
        if check_lord_owner
            && player.skills_sealed_until_turn_end
            && meta.bucket == SkillBucket::General
            && !meta.is_locked
        {
            return;
        }
        if !skill_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ) {
            return;
        }
        let _ = out.try_push((slot_idx, skill_id));
    };

    if state.general_skills_enabled(seat) && player.general_picked {
        for (idx, &skill_id) in general_def(player.general).skills.iter().enumerate() {
            if idx < EXTRA_SKILL_SLOT_BASE {
                try_add(idx, skill_id, true);
            }
        }
    }

    for (idx, &skill_id) in player.extra_skills.iter().enumerate() {
        try_add(EXTRA_SKILL_SLOT_BASE + idx, skill_id, true);
    }

    match bucket {
        SkillBucket::General => {
            for (idx, &skill_id) in
                crate::engine::skills::collect_cross_seat_trigger_candidates(state, seat, timing)
                    .iter()
                    .enumerate()
            {
                try_add(CROSS_SEAT_SLOT_BASE + idx, skill_id, false);
            }
        }
        SkillBucket::Equipment => {
            for &(local_slot, skill_id) in crate::engine::equip::collect_trigger_candidates(
                state,
                seat,
                timing,
                move_batch_idx,
            )
            .iter()
            {
                try_add(EQUIP_SLOT_BASE + local_slot, skill_id, true);
            }
        }
        SkillBucket::Rule => {}
    }

    out
}

fn skill_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(met) = crate::engine::test_hooks::trigger_condition_met(
        state,
        seat,
        skill_id,
        timing,
        move_batch_idx,
        subject_frame_idx,
    ) {
        return met;
    }

    match skill_meta(skill_id).bucket {
        SkillBucket::General => crate::engine::skills::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillBucket::Equipment => crate::engine::equip::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
        SkillBucket::Rule => false,
    }
}

/// Static exhaustive skill effect dispatch (ADR-0004: no trait objects).
pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
    sink: &mut S,
) {
    sink.emit(GameEvent::SkillTriggered {
        seat,
        skill_id,
        timing,
    });

    #[cfg(any(test, feature = "test-hooks"))]
    if crate::engine::test_hooks::execute_trigger_skill(
        state,
        seat,
        skill_id,
        timing,
        move_batch_idx,
        subject_frame_idx,
        sink,
    ) {
        return;
    }

    match skill_meta(skill_id).bucket {
        SkillBucket::General => crate::engine::skills::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillBucket::Equipment => crate::engine::equip::execute_trigger_skill(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
            sink,
        ),
        SkillBucket::Rule => {}
    }
}

fn advance_cursor(frame: &mut TriggerWindowFrame) {
    frame.resolved_mask = 0;
    frame.repeat_count = 0;
    frame.seat_offset += 1;
    if frame.seat_offset >= SEAT_COUNT {
        frame.seat_offset = 0;
        frame.bucket_idx += 1;
    }
}

fn mark_trigger_slot_used(
    state: &GameState,
    frame: &mut TriggerWindowFrame,
    seat: Seat,
    slot_idx: usize,
    skill_id: SkillId,
) {
    let max_repeats = match skill_meta(skill_id).bucket {
        SkillBucket::General => crate::engine::skills::trigger_max_repeats(
            state,
            seat,
            skill_id,
            frame.timing,
            frame.move_batch_idx,
            frame.subject_frame_idx,
        ),
        SkillBucket::Equipment | SkillBucket::Rule => 1,
    }
    .max(1);
    if max_repeats <= 1 {
        frame.resolved_mask |= 1u16 << slot_idx;
    } else {
        frame.repeat_count = frame.repeat_count.saturating_add(1);
        if frame.repeat_count >= max_repeats {
            frame.resolved_mask |= 1u16 << slot_idx;
            frame.repeat_count = 0;
        }
    }
}

/// Advance the top `TriggerWindowFrame` through its 3 stages:
/// 1. PreRefresh -> 2. MainScan (`General > Equipment > Rule` x `Seat Order`) -> 3. PostCleanup.
///
/// Returns `true` if execution yielded waiting for a `ChooseTriggerSkill` decision.
pub(crate) fn step_trigger_window<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::TriggerWindow(mut frame) = top.frame else {
        return false;
    };

    match frame.stage {
        TriggerStage::PreRefresh => {
            frame.stage = TriggerStage::MainScan;
            frame.bucket_idx = 0;
            frame.seat_offset = 0;
            frame.resolved_mask = 0;
            frame.repeat_count = 0;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::TriggerWindow(frame);
            }
            false
        }
        TriggerStage::MainScan => {
            loop {
                if usize::from(frame.bucket_idx) >= SkillBucket::ORDER.len() {
                    frame.stage = TriggerStage::PostCleanup;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::TriggerWindow(frame);
                    }
                    return false;
                }

                let timing = frame.timing;
                let bucket = SkillBucket::ORDER[usize::from(frame.bucket_idx)];
                let seat = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
                let resolved_mask = frame.resolved_mask;
                let move_batch_idx = frame.move_batch_idx;
                let subject_frame_idx = frame.subject_frame_idx;

                let matching = collect_matching_skills(
                    state,
                    seat,
                    timing,
                    bucket,
                    resolved_mask,
                    move_batch_idx,
                    subject_frame_idx,
                );

                if matching.is_empty() {
                    advance_cursor(&mut frame);
                    continue;
                }

                // Auto-run Locked Skills first without emitting any Prompt
                if let Some(&(slot_idx, locked_skill)) =
                    matching.iter().find(|&&(_, sid)| skill_meta(sid).is_locked)
                {
                    mark_trigger_slot_used(state, &mut frame, seat, slot_idx, locked_skill);
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::TriggerWindow(frame);
                    }
                    execute_trigger_skill(
                        state,
                        seat,
                        locked_skill,
                        timing,
                        move_batch_idx,
                        subject_frame_idx,
                        sink,
                    );
                    return false;
                }

                // Otherwise present all remaining optional skills in this (seat, bucket) via ChooseTriggerSkill
                frame.stage = TriggerStage::AwaitChoice;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::TriggerWindow(frame);
                }
                state.open_decision(seat);
                return true;
            }
        }
        TriggerStage::AwaitChoice => true,
        TriggerStage::PostCleanup => {
            state.stack.pop();
            false
        }
    }
}

/// Helper to build a single `TriggerSkillOption` DTO from a `SkillId`.
pub(crate) fn trigger_skill_option(skill_id: SkillId) -> TriggerSkillOption {
    let meta = skill_meta(skill_id);
    let source = match meta.bucket {
        SkillBucket::Equipment => SkillSource::Equipment,
        SkillBucket::General | SkillBucket::Rule => SkillSource::General,
    };
    TriggerSkillOption {
        skill_id,
        source,
        equip_slot: crate::engine::equip::skill_equip_slot(skill_id),
    }
}

/// Build the `PromptKind::ChooseTriggerSkill` owned by the awaiting `TriggerWindowFrame`.
pub(crate) fn trigger_window_prompt(state: &GameState, frame: &TriggerWindowFrame) -> PromptKind {
    let bucket = SkillBucket::ORDER[usize::from(frame.bucket_idx)];
    let seat = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
    let matching = collect_matching_skills(
        state,
        seat,
        frame.timing,
        bucket,
        frame.resolved_mask,
        frame.move_batch_idx,
        frame.subject_frame_idx,
    );
    let options = matching
        .iter()
        .map(|&(_, sid)| trigger_skill_option(sid))
        .collect();
    PromptKind::ChooseTriggerSkill {
        timing: frame.timing,
        options,
    }
}

/// Zero-allocation membership check for `Action::TriggerSkill` against the awaiting `TriggerWindowFrame`.
pub(crate) fn trigger_window_has_option(
    state: &GameState,
    frame: &TriggerWindowFrame,
    skill_id: SkillId,
) -> bool {
    let bucket = SkillBucket::ORDER[usize::from(frame.bucket_idx)];
    let seat = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
    collect_matching_skills(
        state,
        seat,
        frame.timing,
        bucket,
        frame.resolved_mask,
        frame.move_batch_idx,
        frame.subject_frame_idx,
    )
    .iter()
    .any(|&(_, sid)| sid == skill_id)
}

/// Apply `Action::Pass` or `Action::TriggerSkill` to the awaiting `TriggerWindowFrame`.
pub(crate) fn apply_trigger_choice<S: EventSink>(
    state: &mut GameState,
    chosen: Option<SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::TriggerWindow(mut frame) = top.frame else {
        return;
    };
    let timing = frame.timing;
    let bucket = SkillBucket::ORDER[usize::from(frame.bucket_idx)];
    let seat = Seat((frame.origin_seat.0 + frame.seat_offset) % SEAT_COUNT);
    let move_batch_idx = frame.move_batch_idx;
    let subject_frame_idx = frame.subject_frame_idx;

    match chosen {
        None => {
            advance_cursor(&mut frame);
            frame.stage = TriggerStage::MainScan;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::TriggerWindow(frame);
            }
        }
        Some(skill_id) => {
            let matching = collect_matching_skills(
                state,
                seat,
                timing,
                bucket,
                frame.resolved_mask,
                move_batch_idx,
                subject_frame_idx,
            );
            if let Some(&(slot_idx, _)) = matching.iter().find(|&&(_, sid)| sid == skill_id) {
                mark_trigger_slot_used(state, &mut frame, seat, slot_idx, skill_id);
            }
            frame.stage = TriggerStage::MainScan;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::TriggerWindow(frame);
            }
            execute_trigger_skill(
                state,
                seat,
                skill_id,
                timing,
                move_batch_idx,
                subject_frame_idx,
                sink,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NoopSink;
    use crate::scenario::{CardSpec, ScenarioBuilder};
    use crate::state::{SlashFrame, SlashStage};
    use crate::types::{CardKind, CardPlay, Phase, Seat};

    #[test]
    fn nested_card_using_window_does_not_clobber_outer_slash_frame() {
        let mut runner = ScenarioBuilder::new(91001)
            .seat_equip(Seat(0), CardSpec::kind(CardKind::Fan))
            .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
            .start_at(Seat(0), Phase::Play)
            .build();
        let state = runner.state_mut();
        let slash_card = state.zones.hand(Seat(0))[0];

        // Push an outer Normal Slash frame (already past its own CardUsing stage).
        let mut targets = crate::types::FixedVec::new();
        targets.push(Seat(1));
        state.stack.push(StackEntry::new(Frame::Slash(SlashFrame {
            user: Seat(0),
            targets,
            target_idx: 0,
            card_play: CardPlay::from_physical(slash_card),
            stage: SlashStage::AwaitJink,
            drunk_bonus: false,
            ignore_armor: false,
            is_followup: false,
            jink_required: 1,
            jinks_used: 0,
            dodged: false,
            cancel_current_target: false,
            offset_checked: false,
            cannot_jink: false,
            target_transferred: false,
        })));
        let outer_slash_idx = state.stack.len() - 1;

        let drive_window = |state: &mut GameState| -> bool {
            state.clear_decision();
            let mut sink = NoopSink;
            while matches!(
                state.stack.last().map(|e| &e.frame),
                Some(Frame::TriggerWindow(_))
            ) {
                if step_trigger_window(state, &mut sink) {
                    return true;
                }
            }
            false
        };

        // 1. Push a nested non-Slash frame (e.g. Peach BasicEffect) on top of the outer SlashFrame
        // and fire Timing::CardUsing via `push_trigger_window` (which binds to the nested frame).
        let peach_card = state.zones.draw_pile()[0];
        let mut peach_cards = crate::types::FixedVec::new();
        peach_cards.push(peach_card);
        state.stack.push(StackEntry::new(Frame::BasicEffect(
            crate::state::BasicEffectFrame {
                actor: Seat(0),
                target: Seat(0),
                kind: crate::state::BasicEffectKind::Heal { amount: 1 },
                cards: peach_cards,
                card_play: CardPlay::from_physical(peach_card),
                from_hand: true,
            },
        )));
        push_trigger_window(state, Timing::CardUsing, Seat(0), None);
        let awaiting_nested = drive_window(state);
        assert!(
            !awaiting_nested,
            "Fan must not trigger for a nested CardUsing window whose subject is BasicEffect, not Slash"
        );
        state.stack.pop(); // pop nested BasicEffect
        match state.stack.as_slice()[outer_slash_idx].frame {
            Frame::Slash(ref sf) => assert_eq!(sf.card_play.kind, CardKind::Slash),
            _ => panic!("expected outer SlashFrame"),
        }

        // 2. Contrast: when subject_frame_idx points directly at the outer SlashFrame,
        // Fan DOES prompt to convert Normal Slash into FireSlash.
        push_trigger_window_for(
            state,
            Timing::CardUsing,
            Seat(0),
            None,
            Some(outer_slash_idx as u8),
        );
        let awaiting_direct = drive_window(state);
        assert!(
            awaiting_direct,
            "Fan must prompt when subject_frame_idx targets the Normal SlashFrame"
        );
    }
}
