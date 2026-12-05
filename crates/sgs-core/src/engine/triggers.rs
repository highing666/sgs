use crate::deck::card_def;
#[cfg(any(test, feature = "test-hooks"))]
use crate::engine::combat::active_death_frame;
use crate::engine::combat::{
    active_damage_frame, active_damage_frame_mut, active_slash_frame, active_slash_frame_mut,
};
use crate::engine::equip::equip_skill_id;
#[cfg(any(test, feature = "test-hooks"))]
use crate::engine::judge::{
    active_judge_frame, can_seat_retrial, eligible_retrial_cards, push_retrial_select,
};
#[cfg(any(test, feature = "test-hooks"))]
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::events::{EventSink, GameEvent};
use crate::skills::{SkillBucket, SkillId, Timing, skill_meta};
#[cfg(any(test, feature = "test-hooks"))]
use crate::state::RetrialMode;
use crate::state::{
    Frame, GameState, PendingDecision, PendingDecisionKind, TriggerStage, TriggerWindowFrame,
};
use crate::types::{
    CardId, CardKind, DamageElement, EquipSlot, FixedVec, MoveReason, SEAT_COUNT, Seat, Zone,
};

/// Collect matching active skills for `(seat, timing, bucket)` that have not yet been resolved
/// in this `(bucket, seat)` scan. Dynamically queries both `extra_skills` (indices 0..4) and
/// currently equipped items in `EquipmentZone` (indices 4..8).
/// Respects `skills_sealed_until_turn_end` (seals non-locked General skills only).
fn collect_matching_skills(
    state: &GameState,
    seat: Seat,
    timing: Timing,
    bucket: SkillBucket,
    resolved_mask: u16,
    move_batch_idx: Option<u8>,
) -> FixedVec<(usize, SkillId), 8> {
    let mut out = FixedVec::new();
    let player = &state.players[seat.index()];
    if !player.alive {
        return out;
    }

    let mut try_add = |slot_idx: usize, skill_id: SkillId| {
        if slot_idx >= 16 || (resolved_mask & (1u16 << slot_idx)) != 0 {
            return;
        }
        let meta = skill_meta(skill_id);
        if meta.bucket != bucket || !meta.timings.contains(timing) {
            return;
        }
        if player.skills_sealed_until_turn_end
            && meta.bucket == SkillBucket::General
            && !meta.is_locked
        {
            return;
        }
        if !skill_condition_met(state, seat, skill_id, timing, move_batch_idx) {
            return;
        }
        let _ = out.try_push((slot_idx, skill_id));
    };

    for (slot_idx, &skill_id) in player.extra_skills.iter().enumerate() {
        try_add(slot_idx, skill_id);
    }

    if bucket == SkillBucket::Equipment {
        for slot in EquipSlot::ALL {
            if let Some(card_id) = state.zones.equip(seat, slot)
                && let Some(skill_id) = equip_skill_id(card_def(card_id).kind)
            {
                try_add(4 + slot.index(), skill_id);
            }
        }
        // SilverLion leaves EquipmentZone before AfterCardsMove fires, so detect it from the move batch.
        if timing == Timing::AfterCardsMove
            && let Some(idx) = move_batch_idx
            && state.move_batches[usize::from(idx)]
                .entries
                .iter()
                .any(|e| {
                    card_def(e.card_id).kind == CardKind::SilverLion
                        && e.expected_from == Zone::EquipmentZone(seat, EquipSlot::Armor)
                        && e.to != Zone::EquipmentZone(seat, EquipSlot::Armor)
                })
        {
            try_add(8, SkillId::SilverLion);
        }
    }

    out
}

fn skill_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
) -> bool {
    match (skill_id, timing) {
        (SkillId::Fan, Timing::CardUsing) => active_slash_frame(state)
            .is_some_and(|slash| slash.user == seat && slash.card_play.kind == CardKind::Slash),
        (SkillId::DoubleSwords, Timing::TargetSpecified) => {
            active_slash_frame(state).is_some_and(|slash| {
                slash.user == seat
                    && slash
                        .targets
                        .get(usize::from(slash.target_idx))
                        .is_some_and(|&t| {
                            state.players[t.index()].alive
                                && state.players[seat.index()].gender
                                    != state.players[t.index()].gender
                        })
            })
        }
        (SkillId::QinggangSword, Timing::TargetSpecified) => {
            active_slash_frame(state).is_some_and(|slash| slash.user == seat)
        }
        (SkillId::IceSword, Timing::BeforeDamage) => {
            active_damage_frame(state).is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.source == Some(seat)
                    && !dmg.is_chained_propagation
                    && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                    && state.players[dmg.target.index()].alive
                    && crate::engine::equip::seat_has_hand_or_equip(state, dmg.target)
            })
        }
        (SkillId::KylinBow, Timing::DamageTaken) => active_damage_frame(state).is_some_and(|dmg| {
            !dmg.prevented
                && dmg.amount > 0
                && dmg.source == Some(seat)
                && !dmg.is_chained_propagation
                && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                && state.players[dmg.target.index()].alive
                && crate::engine::equip::seat_has_horse(state, dmg.target)
        }),
        (SkillId::GudingBlade, Timing::DamageModify) => {
            active_damage_frame(state).is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.source == Some(seat)
                    && !dmg.is_chained_propagation
                    && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                    && state.zones.hand(dmg.target).is_empty()
            })
        }
        (SkillId::VineArmor, Timing::DamageModify) => {
            active_damage_frame(state).is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.target == seat
                    && dmg.element == DamageElement::Fire
                    && !dmg.ignore_armor
            })
        }
        (SkillId::SilverLion, Timing::DamageTaken) => {
            active_damage_frame(state).is_some_and(|dmg| {
                !dmg.prevented && dmg.amount > 1 && dmg.target == seat && !dmg.ignore_armor
            })
        }
        (SkillId::SilverLion, Timing::AfterCardsMove) => {
            let p = &state.players[seat.index()];
            p.alive
                && p.hp < p.max_hp
                && move_batch_idx.is_some_and(|idx| {
                    state.move_batches[usize::from(idx)]
                        .entries
                        .iter()
                        .any(|e| {
                            card_def(e.card_id).kind == CardKind::SilverLion
                                && e.expected_from == Zone::EquipmentZone(seat, EquipSlot::Armor)
                                && e.to != Zone::EquipmentZone(seat, EquipSlot::Armor)
                        })
                })
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookInterceptBeforeMove, _) => {
            let Some(idx) = move_batch_idx else {
                return false;
            };
            let batch = &state.move_batches[usize::from(idx)];
            batch.entries.first().is_some_and(|e| {
                e.to != Zone::Hand(seat) && state.zones.zone_of(e.card_id) == e.expected_from
            })
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (
            SkillId::HookLockedGeneralPrepare
            | SkillId::HookOptionalGeneralPrepare
            | SkillId::HookOptionalGeneralPrepareAlt
            | SkillId::HookOptionalEquipPrepare
            | SkillId::HookOptionalRulePrepare,
            _,
        ) => true,
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookBeforeDamagePrevent | SkillId::HookDamageModifyPlusOne, _) => {
            active_damage_frame(state)
                .is_some_and(|dmg| !dmg.prevented && dmg.amount > 0 && dmg.target == seat)
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookDamagedDrawOne, _) => {
            active_damage_frame(state).is_some_and(|dmg| dmg.target == seat)
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookBeforeDeathCaptureAll, _) => active_death_frame(state).is_some_and(|death| {
            death.dead_seat != seat
                && (!state.zones.hand(death.dead_seat).is_empty()
                    || EquipSlot::ALL
                        .iter()
                        .any(|&slot| state.zones.equip(death.dead_seat, slot).is_some())
                    || !state.zones.judge_zone(death.dead_seat).is_empty())
        }),
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookOptionalRetrialDiscard | SkillId::HookOptionalRetrialSwap, _) => {
            can_seat_retrial(state, seat) && !eligible_retrial_cards(state, seat, false).is_empty()
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookOptionalJudgeResolvedCapture, _) => {
            active_judge_frame(state).is_some_and(|j| {
                j.seat == seat
                    && j.card_id
                        .is_some_and(|c| state.zones.zone_of(c) == Zone::ProcessingZone)
            })
        }
        _ => false,
    }
}

/// Static exhaustive skill effect dispatch (ADR-0004: no trait objects).
pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    move_batch_idx: Option<u8>,
    sink: &mut S,
) {
    let _ = move_batch_idx;
    sink.emit(GameEvent::SkillTriggered {
        seat,
        skill_id,
        timing,
    });

    match skill_id {
        SkillId::Fan => {
            let mut converted_cards = FixedVec::<CardId, 4>::new();
            if let Some(slash) = active_slash_frame_mut(state)
                && slash.card_play.kind == CardKind::Slash
            {
                slash.card_play.kind = CardKind::FireSlash;
                converted_cards = slash.card_play.cards;
            }
            for &c in converted_cards.iter() {
                state
                    .zones
                    .set_processing_virtual_as(c, Some(CardKind::FireSlash));
            }
        }
        SkillId::DoubleSwords => {
            if let Some(slash) = active_slash_frame(state)
                && let Some(&target) = slash.targets.get(usize::from(slash.target_idx))
                && state.players[target.index()].alive
            {
                crate::engine::equip::push_double_swords(state, seat, target);
            }
        }
        SkillId::QinggangSword => {
            if let Some(slash) = active_slash_frame_mut(state) {
                slash.ignore_armor = true;
            }
        }
        SkillId::IceSword => {
            if let Some(dmg) = active_damage_frame_mut(state) {
                let target = dmg.target;
                dmg.prevented = true;
                crate::engine::equip::push_ice_sword(state, seat, target);
            }
        }
        SkillId::KylinBow => {
            if let Some(dmg) = active_damage_frame(state)
                && state.players[dmg.target.index()].alive
                && crate::engine::equip::seat_has_horse(state, dmg.target)
            {
                crate::engine::push_choose_zone_card(
                    state,
                    crate::engine::ChooseZoneRequest {
                        chooser: seat,
                        target: dmg.target,
                        allow_hand: false,
                        allow_equip: true,
                        allow_judge: false,
                        equip_slot_mask: crate::state::EQUIP_SLOT_HORSES_MASK,
                        reason: crate::protocol::ChooseZoneReason::KylinBow,
                        destination: Zone::DiscardPile,
                        move_reason: MoveReason::Discard,
                    },
                );
            }
        }
        SkillId::GudingBlade => {
            if let Some(dmg) = active_damage_frame_mut(state) {
                dmg.amount = dmg.amount.saturating_add(1);
            }
        }
        SkillId::VineArmor => {
            if let Some(dmg) = active_damage_frame_mut(state) {
                dmg.amount = dmg.amount.saturating_add(1);
            }
        }
        SkillId::SilverLion => match timing {
            Timing::DamageTaken => {
                if let Some(dmg) = active_damage_frame_mut(state)
                    && dmg.amount > 1
                {
                    dmg.amount = 1;
                }
            }
            Timing::AfterCardsMove => {
                let p = &mut state.players[seat.index()];
                if p.alive && p.hp < p.max_hp {
                    p.hp += 1;
                    sink.emit(GameEvent::HpRecovered { seat, amount: 1 });
                }
            }
            _ => {}
        },
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookInterceptBeforeMove => {
            if let Some(idx) = move_batch_idx
                && let Some(first) = state.move_batches[usize::from(idx)]
                    .entries
                    .first()
                    .copied()
                && state.zones.zone_of(first.card_id) == first.expected_from
            {
                // Directly relocate the intercepted card to `seat`'s hand so the outer MoveCards
                // re-validation step detects the changed zone and skips it safely.
                state
                    .zones
                    .relocate_card_raw(first.card_id, Zone::Hand(seat), None);
                sink.emit_with(|| GameEvent::CardsMoved {
                    cards: vec![first.card_id],
                    from: first.expected_from,
                    to: Zone::Hand(seat),
                    reason: MoveReason::Obtain,
                });
            }
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookLockedGeneralPrepare
        | SkillId::HookOptionalGeneralPrepare
        | SkillId::HookOptionalGeneralPrepareAlt
        | SkillId::HookOptionalEquipPrepare
        | SkillId::HookOptionalRulePrepare
        | SkillId::HookDamagedDrawOne => {
            push_draw_cards(state, seat, 1, sink);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookBeforeDamagePrevent => {
            if let Some(dmg) = active_damage_frame_mut(state) {
                dmg.prevented = true;
            }
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookDamageModifyPlusOne => {
            if let Some(dmg) = active_damage_frame_mut(state) {
                dmg.amount = dmg.amount.saturating_add(1);
            }
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookBeforeDeathCaptureAll => {
            if let Some(death) = active_death_frame(state) {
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
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalRetrialDiscard => {
            push_retrial_select(state, seat, RetrialMode::ReplaceToDiscard, false);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalRetrialSwap => {
            push_retrial_select(state, seat, RetrialMode::ReplaceAndObtainOld, false);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalJudgeResolvedCapture => {
            if let Some(j) = active_judge_frame(state)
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
        }
        _ => {}
    }
}

fn advance_cursor(frame: &mut TriggerWindowFrame) {
    frame.resolved_mask = 0;
    frame.seat_offset += 1;
    if frame.seat_offset >= SEAT_COUNT {
        frame.seat_offset = 0;
        frame.bucket_idx += 1;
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

                let matching = collect_matching_skills(
                    state,
                    seat,
                    timing,
                    bucket,
                    resolved_mask,
                    move_batch_idx,
                );

                if matching.is_empty() {
                    advance_cursor(&mut frame);
                    continue;
                }

                // Auto-run Locked Skills first without emitting any Prompt
                if let Some(&(slot_idx, locked_skill)) =
                    matching.iter().find(|&&(_, sid)| skill_meta(sid).is_locked)
                {
                    frame.resolved_mask |= 1u16 << slot_idx;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::TriggerWindow(frame);
                    }
                    execute_trigger_skill(state, seat, locked_skill, timing, move_batch_idx, sink);
                    return false;
                }

                // Otherwise present all remaining optional skills in this (seat, bucket) via ChooseTriggerSkill
                let mut options = FixedVec::new();
                for &(_, sid) in matching.iter() {
                    options.push(sid);
                }
                let prompt_id = state.alloc_prompt_id();
                frame.stage = TriggerStage::AwaitChoice;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::TriggerWindow(frame);
                }
                state.pending = PendingDecision {
                    prompt_id,
                    seat,
                    kind: PendingDecisionKind::ChooseTriggerSkill {
                        timing,
                        bucket,
                        options,
                    },
                };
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
            );
            if let Some(&(slot_idx, _)) = matching.iter().find(|&&(_, sid)| sid == skill_id) {
                frame.resolved_mask |= 1u16 << slot_idx;
            }
            frame.stage = TriggerStage::MainScan;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::TriggerWindow(frame);
            }
            execute_trigger_skill(state, seat, skill_id, timing, move_batch_idx, sink);
        }
    }
}
