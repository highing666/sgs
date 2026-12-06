use crate::deck::{card_def, general_def};
use crate::engine::equip::equip_skill_id;
#[cfg(any(test, feature = "test-hooks"))]
use crate::engine::judge::{can_seat_retrial, has_eligible_retrial_card, push_retrial_select};
#[cfg(any(test, feature = "test-hooks"))]
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{PromptKind, SkillSource, TriggerSkillOption};
use crate::skills::{SkillBucket, SkillId, Timing, limited_skill_bit, skill_meta};
#[cfg(any(test, feature = "test-hooks"))]
use crate::state::RetrialMode;
use crate::state::{
    DamageFrame, Frame, GameState, SlashFrame, StackEntry, TriggerStage, TriggerWindowFrame,
};
#[cfg(any(test, feature = "test-hooks"))]
use crate::state::{DeathFrame, JudgeFrame};
use crate::types::{
    CardId, CardKind, DamageElement, EquipSlot, FixedVec, Kingdom, MoveReason, Role, SEAT_COUNT,
    Seat, Zone,
};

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
fn subject_slash_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&SlashFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Slash(f)) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_slash_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut SlashFrame> {
    match subject_frame_mut(state, subject_frame_idx) {
        Some(Frame::Slash(f)) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_damage_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&DamageFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Damage(f)) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_damage_frame_mut(
    state: &mut GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&mut DamageFrame> {
    match subject_frame_mut(state, subject_frame_idx) {
        Some(Frame::Damage(f)) => Some(f),
        _ => None,
    }
}

#[cfg(any(test, feature = "test-hooks"))]
#[inline]
fn subject_death_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&DeathFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Death(f)) => Some(f),
        _ => None,
    }
}

#[cfg(any(test, feature = "test-hooks"))]
#[inline]
fn subject_judge_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&JudgeFrame> {
    match subject_frame(state, subject_frame_idx) {
        Some(Frame::Judge(f)) => Some(f),
        _ => None,
    }
}

/// Collect matching active skills for `(seat, timing, bucket)` that have not yet been resolved
/// in this `(bucket, seat)` scan:
/// - slots `0..4`: static `GENERALS[i].skills` (when `general_skills_enabled(seat) && general_picked`)
/// - slots `4..8`: `player.extra_skills`
/// - slots `8..12`: `EquipmentZone` slots
/// - slot `12`: `SilverLion` lost-equip in `AfterCardsMove`
/// - slot `13`: cross-seat Lord trigger (`Songwei` for other Wei seats)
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
            if idx < 4 {
                try_add(idx, skill_id, true);
            }
        }
    }

    for (idx, &skill_id) in player.extra_skills.iter().enumerate() {
        try_add(4 + idx, skill_id, true);
    }

    if bucket == SkillBucket::General
        && timing == Timing::JudgeResolved
        && player.kingdom == Kingdom::Wei
        && let Some(lord_seat) =
            crate::engine::skills::find_lord_with_skill(state, SkillId::Songwei)
        && lord_seat != seat
    {
        try_add(13, SkillId::Songwei, false);
    }

    if bucket == SkillBucket::Equipment {
        for slot in EquipSlot::ALL {
            if let Some(card_id) = state.zones.equip(seat, slot)
                && let Some(skill_id) = equip_skill_id(card_def(card_id).kind)
            {
                try_add(8 + slot.index(), skill_id, true);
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
                        && e.expected_from() == Zone::EquipmentZone(seat, EquipSlot::Armor)
                        && e.to() != Zone::EquipmentZone(seat, EquipSlot::Armor)
                })
        {
            try_add(12, SkillId::SilverLion, true);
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
    subject_frame_idx: Option<u8>,
) -> bool {
    match (skill_id, timing) {
        (SkillId::Fan, Timing::CardUsing) => subject_slash_frame(state, subject_frame_idx)
            .is_some_and(|slash| slash.user == seat && slash.card_play.kind == CardKind::Slash),
        (SkillId::DoubleSwords, Timing::TargetSpecified) => {
            subject_slash_frame(state, subject_frame_idx).is_some_and(|slash| {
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
            subject_slash_frame(state, subject_frame_idx).is_some_and(|slash| slash.user == seat)
        }
        (SkillId::IceSword, Timing::BeforeDamage) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.source == Some(seat)
                    && !dmg.is_chained_propagation
                    && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                    && state.players[dmg.target.index()].alive
                    && crate::engine::equip::seat_has_discardable_hand_or_equip(
                        state, seat, dmg.target,
                    )
            }),
        (SkillId::KylinBow, Timing::DamageTaken) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.source == Some(seat)
                    && !dmg.is_chained_propagation
                    && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                    && state.players[dmg.target.index()].alive
                    && crate::engine::equip::seat_has_discardable_horse(state, seat, dmg.target)
            }),
        (SkillId::GudingBlade, Timing::DamageModify) => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.source == Some(seat)
                    && !dmg.is_chained_propagation
                    && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                    && state.zones.hand(dmg.target).is_empty()
            })
        }
        (SkillId::VineArmor, Timing::DamageModify) => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.target == seat
                    && dmg.element == DamageElement::Fire
                    && !dmg.ignore_armor
            })
        }
        (SkillId::SilverLion, Timing::DamageTaken) => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| {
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
                                && e.expected_from() == Zone::EquipmentZone(seat, EquipSlot::Armor)
                                && e.to() != Zone::EquipmentZone(seat, EquipSlot::Armor)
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
                e.to() != Zone::Hand(seat) && state.zones.zone_of(e.card_id) == e.expected_from()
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
            subject_damage_frame(state, subject_frame_idx)
                .is_some_and(|dmg| !dmg.prevented && dmg.amount > 0 && dmg.target == seat)
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookDamagedDrawOne, _) => {
            subject_damage_frame(state, subject_frame_idx).is_some_and(|dmg| dmg.target == seat)
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookBeforeDeathCaptureAll, _) => subject_death_frame(state, subject_frame_idx)
            .is_some_and(|death| {
                death.dead_seat != seat
                    && (!state.zones.hand(death.dead_seat).is_empty()
                        || EquipSlot::ALL
                            .iter()
                            .any(|&slot| state.zones.equip(death.dead_seat, slot).is_some())
                        || !state.zones.judge_zone(death.dead_seat).is_empty())
            }),
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookOptionalRetrialDiscard | SkillId::HookOptionalRetrialSwap, _) => {
            subject_judge_frame(state, subject_frame_idx).is_some()
                && can_seat_retrial(state, seat)
                && has_eligible_retrial_card(state, seat, false, false)
        }
        #[cfg(any(test, feature = "test-hooks"))]
        (SkillId::HookOptionalJudgeResolvedCapture, _) => {
            subject_judge_frame(state, subject_frame_idx).is_some_and(|j| {
                j.seat == seat
                    && j.card_id
                        .is_some_and(|c| state.zones.zone_of(c) == Zone::ProcessingZone)
            })
        }
        _ => crate::engine::skills::trigger_condition_met(
            state,
            seat,
            skill_id,
            timing,
            move_batch_idx,
            subject_frame_idx,
        ),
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
    let _ = move_batch_idx;
    sink.emit(GameEvent::SkillTriggered {
        seat,
        skill_id,
        timing,
    });

    match skill_id {
        SkillId::Fan => {
            let mut converted_cards = FixedVec::<CardId, 4>::new();
            if let Some(slash) = subject_slash_frame_mut(state, subject_frame_idx)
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
            if let Some(slash) = subject_slash_frame(state, subject_frame_idx)
                && let Some(&target) = slash.targets.get(usize::from(slash.target_idx))
                && state.players[target.index()].alive
            {
                crate::engine::equip::push_double_swords(state, seat, target);
            }
        }
        SkillId::QinggangSword => {
            if let Some(slash) = subject_slash_frame_mut(state, subject_frame_idx) {
                slash.ignore_armor = true;
            }
        }
        SkillId::IceSword => {
            if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx) {
                let target = dmg.target;
                dmg.prevented = true;
                crate::engine::equip::push_ice_sword(state, seat, target);
            }
        }
        SkillId::KylinBow => {
            if let Some(dmg) = subject_damage_frame(state, subject_frame_idx)
                && state.players[dmg.target.index()].alive
                && crate::engine::equip::seat_has_discardable_horse(state, seat, dmg.target)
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
            if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx) {
                dmg.amount = dmg.amount.saturating_add(1);
            }
        }
        SkillId::VineArmor => {
            if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx) {
                dmg.amount = dmg.amount.saturating_add(1);
            }
        }
        SkillId::SilverLion => match timing {
            Timing::DamageTaken => {
                if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx)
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
            if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx) {
                dmg.prevented = true;
            }
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookDamageModifyPlusOne => {
            if let Some(dmg) = subject_damage_frame_mut(state, subject_frame_idx) {
                dmg.amount = dmg.amount.saturating_add(1);
            }
        }
        #[cfg(any(test, feature = "test-hooks"))]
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
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalRetrialDiscard => {
            push_retrial_select(state, seat, RetrialMode::ReplaceToDiscard, false, false);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalRetrialSwap => {
            push_retrial_select(state, seat, RetrialMode::ReplaceAndObtainOld, false, false);
        }
        #[cfg(any(test, feature = "test-hooks"))]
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
        }
        _ => {
            crate::engine::skills::execute_trigger_skill(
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
    let max_repeats = crate::engine::skills::trigger_max_repeats(
        state,
        seat,
        skill_id,
        frame.timing,
        frame.move_batch_idx,
        frame.subject_frame_idx,
    )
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
