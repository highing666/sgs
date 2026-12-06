//! Test-only trigger hook implementations isolated behind `cfg(any(test, feature = "test-hooks"))`.
//!
//! Keeps production `Timing` scheduling in `engine/triggers.rs` free of test-only branches while
//! preserving all `Hook*` Golden and invariant tests.

use crate::engine::judge::{can_seat_retrial, has_eligible_retrial_card, push_retrial_select};
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::subject::{
    subject_damage_frame, subject_damage_frame_mut, subject_death_frame, subject_judge_frame,
};
use crate::events::{EventSink, GameEvent};
use crate::queries::{ZoneFilter, seat_has_pickable_card};
use crate::skills::{SkillId, Timing};
use crate::state::{GameState, RetrialMode};
use crate::types::{CardId, CardKind, EquipSlot, MoveReason, Seat, Zone};

/// Evaluate the trigger condition for a `Hook*` skill.
/// Returns `Some(met)` when `skill_id` is a test hook, or `None` for non-hook production skills.
pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    _timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> Option<bool> {
    let met = match skill_id {
        SkillId::HookInterceptBeforeMove => {
            let Some(idx) = move_batch_idx else {
                return Some(false);
            };
            let batch = &state.move_batches[usize::from(idx)];
            batch.entries.first().is_some_and(|e| {
                e.to() != Zone::Hand(seat) && state.zones.zone_of(e.card_id) == e.expected_from()
            })
        }
        SkillId::HookLockedGeneralPrepare
        | SkillId::HookOptionalGeneralPrepare
        | SkillId::HookOptionalGeneralPrepareAlt
        | SkillId::HookOptionalEquipPrepare
        | SkillId::HookOptionalRulePrepare => true,
        SkillId::HookBeforeDamagePrevent | SkillId::HookDamageModifyPlusOne => {
            subject_damage_frame(state, subject_frame_idx)
                .is_some_and(|dmg| !dmg.prevented && dmg.amount > 0 && dmg.target == seat)
        }
        SkillId::HookDamagedDrawOne => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| dmg.target == seat)
        }
        SkillId::HookBeforeDeathCaptureAll => subject_death_frame(state, subject_frame_idx)
            .is_some_and(|death| {
                death.dead_seat != seat
                    && seat_has_pickable_card(
                        state,
                        seat,
                        death.dead_seat,
                        ZoneFilter::ALL_AREAS,
                        MoveReason::Obtain,
                    )
            }),
        SkillId::HookOptionalRetrialDiscard | SkillId::HookOptionalRetrialSwap => {
            subject_judge_frame(state, subject_frame_idx).is_some()
                && can_seat_retrial(state, seat)
                && has_eligible_retrial_card(state, seat, false, false)
        }
        SkillId::HookOptionalJudgeResolvedCapture => subject_judge_frame(state, subject_frame_idx)
            .is_some_and(|j| {
                j.seat == seat
                    && j.card_id
                        .is_some_and(|c| state.zones.zone_of(c) == Zone::ProcessingZone)
            }),
        _ => return None,
    };
    Some(met)
}

/// Execute a `Hook*` trigger skill.
/// Returns `true` if `skill_id` was a test hook and was handled, or `false` for production skills.
pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    _timing: Timing,
    move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::HookInterceptBeforeMove => {
            if let Some(idx) = move_batch_idx
                && let Some(first) = state.move_batches[usize::from(idx)]
                    .entries
                    .first()
                    .copied()
                && state.zones.zone_of(first.card_id) == first.expected_from()
            {
                // Directly relocate the intercepted card to `seat`'s hand so the outer MoveCards
                // re-validation step detects the changed zone and skips it safely.
                state
                    .zones
                    .relocate_card_raw(first.card_id, Zone::Hand(seat), None);
                sink.emit_with(|| GameEvent::CardsMoved {
                    cards: vec![first.card_id],
                    from: first.expected_from(),
                    to: Zone::Hand(seat),
                    reason: MoveReason::Obtain,
                });
            }
            true
        }
        SkillId::HookLockedGeneralPrepare
        | SkillId::HookOptionalGeneralPrepare
        | SkillId::HookOptionalGeneralPrepareAlt
        | SkillId::HookOptionalEquipPrepare
        | SkillId::HookOptionalRulePrepare
        | SkillId::HookDamagedDrawOne => {
            push_draw_cards(state, seat, 1, sink);
            true
        }
        SkillId::HookBeforeDamagePrevent => {
            if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx) {
                dmg.prevented = true;
            }
            true
        }
        SkillId::HookDamageModifyPlusOne => {
            if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx) {
                dmg.amount = dmg.amount.saturating_add(1);
            }
            true
        }
        SkillId::HookBeforeDeathCaptureAll => {
            if let Some(death) = subject_death_frame(state, subject_frame_idx) {
                let dead_seat = death.dead_seat;
                let mut moves: Vec<(CardId, Zone, Option<CardKind>)> = Vec::new();
                for &c in state.zones.hand(dead_seat) {
                    moves.push((c, Zone::Hand(seat), None));
                }
                for slot in EquipSlot::ALL {
                    if let Some(c) = state.zones.equip(dead_seat, slot) {
                        moves.push((c, Zone::Hand(seat), None));
                    }
                }
                for jc in state.zones.judge_zone(dead_seat) {
                    moves.push((jc.card_id, Zone::Hand(seat), None));
                }
                if !moves.is_empty() {
                    push_move_cards(state, &moves, MoveReason::Obtain, Some(seat));
                }
            }
            true
        }
        SkillId::HookOptionalRetrialDiscard => {
            push_retrial_select(state, seat, RetrialMode::ReplaceToDiscard, false, false);
            true
        }
        SkillId::HookOptionalRetrialSwap => {
            push_retrial_select(state, seat, RetrialMode::ReplaceAndObtainOld, false, false);
            true
        }
        SkillId::HookOptionalJudgeResolvedCapture => {
            if let Some(j) = subject_judge_frame(state, subject_frame_idx)
                && let Some(c) = j.card_id
                && state.zones.zone_of(c) == Zone::ProcessingZone
            {
                push_move_cards(
                    state,
                    &[(c, Zone::Hand(seat), None)],
                    MoveReason::Obtain,
                    Some(seat),
                );
            }
            true
        }
        _ => false,
    }
}
